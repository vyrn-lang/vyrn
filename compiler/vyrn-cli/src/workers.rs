//! The worker instances of `std/parallel`: threads that each hold an instance of the program's
//! module and run the jobs its own instance starts. A job and its result cross as images, the
//! bytes `std/parallel` lays out, so no two threads share a memory.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use vyrn_frontend::hash::QuickMap;

/// A span of one instance's memory: the address it had there, and its bytes.
pub struct Image {
    pub at: usize,
    pub bytes: Vec<u8>,
}

/// The jobs no worker took yet and the ends nobody read, by job id. An end without an image is
/// a job that trapped.
#[derive(Default)]
struct Board {
    queue: VecDeque<(i32, Image)>,
    ends: QuickMap<i32, Option<Image>>,
    /// Set when the program's instance is gone: a worker stops at its next look.
    closed: bool,
}

#[derive(Default)]
struct Shared {
    board: Mutex<Board>,
    /// A job was queued, or the board closed.
    queued: Condvar,
    /// A job ended.
    ended: Condvar,
}

impl Shared {
    /// No code panics while it holds the lock, so a poisoned board is a whole one.
    fn lock(&self) -> MutexGuard<'_, Board> {
        (self.board.lock()).unwrap_or_else(|e| e.into_inner())
    }
}

/// What runs one job on a worker's thread: the image of its result, or `None` for a trap.
pub type Hand = Box<dyn FnMut(&Image) -> Option<Image>>;

/// The workers of one program instance.
pub struct Crew {
    shared: Arc<Shared>,
    /// Makes one worker's [`Hand`], on its thread.
    hire: Arc<dyn Fn() -> Hand + Send + Sync>,
    size: usize,
    hired: usize,
    next: i32,
    /// How many ends [`Crew::take`] handed over.
    done: usize,
    /// Whether [`Crew::join`] waits for a worker to take a queued job.
    patient: bool,
}

/// How many workers a program gets: `VYRN_WORKERS`, else the machine's available parallelism.
pub fn count() -> usize {
    (std::env::var("VYRN_WORKERS").ok())
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

impl Crew {
    /// A crew of up to `size` workers, each hired when a job first needs it. A `patient` one
    /// leaves every job to them.
    pub fn new(size: usize, patient: bool, hire: Arc<dyn Fn() -> Hand + Send + Sync>) -> Crew {
        Crew {
            shared: Arc::default(),
            hire,
            size,
            hired: 0,
            next: 0,
            done: 0,
            patient,
        }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Queues a job and returns its id.
    pub fn start(&mut self, job: Image) -> i32 {
        self.next += 1;
        self.shared.lock().queue.push_back((self.next, job));
        if self.hired < self.size {
            let (shared, hire) = (self.shared.clone(), self.hire.clone());
            let thread = std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::RUN_STACK_BYTES)
                .spawn(move || work(&shared, hire()));
            // A machine that gives no thread leaves the job queued, where `join` takes it back.
            self.hired += usize::from(thread.is_ok());
        }
        self.shared.queued.notify_one();
        self.next
    }

    /// Waits for job `id` and returns its result's size. `None` for a job that trapped, and for
    /// one no worker took yet, which leaves the queue: the caller runs either itself.
    pub fn join(&mut self, id: i32) -> Option<usize> {
        let mut board = self.shared.lock();
        // Without a worker nothing would end the wait.
        if !self.patient || self.hired == 0 {
            if let Some(i) = board.queue.iter().position(|(n, _)| *n == id) {
                board.queue.remove(i);
                return None;
            }
        }
        loop {
            match board.ends.get(&id) {
                Some(Some(image)) => return Some(image.bytes.len()),
                Some(None) => {
                    board.ends.remove(&id);
                    return None;
                }
                None => {}
            }
            board = (self.shared.ended.wait(board)).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The result of job `id`, which [`Crew::join`] found; the board forgets it.
    pub fn take(&mut self, id: i32) -> Option<Image> {
        let end = self.shared.lock().ends.remove(&id).flatten();
        self.done += usize::from(end.is_some());
        end
    }

    /// How many jobs a worker ran to its end and the program took.
    pub fn done(&self) -> usize {
        self.done
    }
}

impl Drop for Crew {
    /// Lets the workers go. One inside a job ends after it, or with the process.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.queued.notify_all();
    }
}

/// A worker's life: each queued job, in order, until the board closes.
fn work(shared: &Shared, mut hand: Hand) {
    loop {
        let mut board = shared.lock();
        let (id, job) = loop {
            if board.closed {
                return;
            }
            if let Some(job) = board.queue.pop_front() {
                break job;
            }
            board = (shared.queued.wait(board)).unwrap_or_else(|e| e.into_inner());
        };
        drop(board);
        let end = hand(&job);
        shared.lock().ends.insert(id, end);
        shared.ended.notify_all();
    }
}
