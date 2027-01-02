//! The worker instances of `std/parallel`: threads that each hold an instance of the program's
//! module and run the jobs its own instance starts. A job and its result cross as images, the
//! bytes `std/parallel` lays out, so no two threads share a memory. A thread of `beside` has an
//! instance too, and a [`Line`] to the one that started it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use vyrn_frontend::hash::QuickMap;

/// A span of one instance's memory: the address it had there, and its bytes.
pub struct Image {
    pub at: usize,
    pub bytes: Vec<u8>,
}

/// A line between two threads: the values sent to each of its ends, as jobs that are done, which
/// ends are gone, and what the thread said as it trapped.
#[derive(Default)]
struct Line {
    sent: [VecDeque<i32>; 2],
    gone: [bool; 2],
    trap: Option<Vec<u8>>,
}

/// The jobs no worker took yet and the ends nobody read, by job id. An end without an image is
/// a job that trapped.
#[derive(Default)]
struct Board {
    /// The id of the last job.
    last: i32,
    /// The lines by number: the ends of line `k` are `2 * k` and `2 * k + 1`.
    lines: QuickMap<i32, Line>,
    /// The number of the last line.
    line: i32,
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

impl Board {
    /// Keeps `image` as a job that is done.
    fn keep(&mut self, image: Image) -> i32 {
        self.last += 1;
        self.ends.insert(self.last, Some(image));
        self.last
    }

    /// What a call at the program's end of line `k` answers if the thread trapped, once.
    fn trapped(&mut self, k: i32) -> Option<i32> {
        let bytes = self.lines.get_mut(&k)?.trap.take()?;
        Some(-1 - self.keep(Image { at: 0, bytes }))
    }

    /// Ends `end`: nobody receives what was sent to it.
    fn hang_up(&mut self, end: i32) {
        let Some(line) = self.lines.get_mut(&(end / 2)) else {
            return;
        };
        let side = (end & 1) as usize;
        line.gone[side] = true;
        for id in std::mem::take(&mut line.sent[side]) {
            self.ends.remove(&id);
        }
        if line.gone == [true; 2] {
            self.lines.remove(&(end / 2));
        }
    }
}

/// The life of a thread of `beside`, given its side of the line and its job: what it says if it
/// traps.
pub type Stay = Arc<dyn Fn(Crew, Image) -> Result<(), Vec<u8>> + Send + Sync>;

/// The workers of one program instance, or what a thread of `beside` has of them.
pub struct Crew {
    shared: Arc<Shared>,
    stay: Stay,
    /// The end of its line that a thread of `beside` holds, or 0.
    line: i32,
    /// Makes one worker's [`Hand`], on its thread.
    hire: Arc<dyn Fn() -> Hand + Send + Sync>,
    size: usize,
    hired: usize,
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
    pub fn new(
        size: usize,
        patient: bool,
        hire: Arc<dyn Fn() -> Hand + Send + Sync>,
        stay: Stay,
    ) -> Crew {
        Crew {
            shared: Arc::default(),
            stay,
            line: 0,
            hire,
            size,
            hired: 0,
            done: 0,
            patient,
        }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Queues a job and returns its id.
    pub fn start(&mut self, job: Image) -> i32 {
        let id = {
            let mut board = self.shared.lock();
            board.last += 1;
            let id = board.last;
            board.queue.push_back((id, job));
            id
        };
        if self.hired < self.size {
            let (shared, hire) = (self.shared.clone(), self.hire.clone());
            let thread = std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::RUN_STACK_BYTES)
                .spawn(move || work(&shared, hire()));
            // A machine that gives no thread leaves the job queued, where `join` takes it back.
            self.hired += usize::from(thread.is_ok());
        }
        self.shared.queued.notify_one();
        id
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

    /// Runs `job` on a thread of its own, and returns this side's end of the line to it, or 0
    /// where the machine gives no thread.
    pub fn beside(&self, job: Image) -> i32 {
        let end = {
            let mut board = self.shared.lock();
            board.line += 1;
            let k = board.line;
            board.lines.insert(k, Line::default());
            2 * k
        };
        let (shared, stay) = (self.shared.clone(), self.stay.clone());
        let side = Crew {
            shared: shared.clone(),
            hire: self.hire.clone(),
            stay: stay.clone(),
            line: end + 1,
            size: 1,
            hired: 0,
            done: 0,
            patient: false,
        };
        let thread = std::thread::Builder::new()
            .stack_size(vyrn_frontend::trap::RUN_STACK_BYTES)
            .spawn(move || {
                let said = stay(side, job).err();
                let mut board = shared.lock();
                if let (Some(line), Some(said)) = (board.lines.get_mut(&(end / 2)), said) {
                    line.trap = Some(said);
                }
                board.hang_up(end + 1);
                shared.ended.notify_all();
            });
        match thread {
            Ok(_) => end,
            Err(_) => {
                self.shared.lock().lines.remove(&(end / 2));
                0
            }
        }
    }

    /// The end of the line this thread was started with.
    pub fn line(&self) -> i32 {
        self.line
    }

    /// Sends `image` from `end`: 1, 0 if the other end is gone, or what [`Crew::receive`] answers
    /// for a trap.
    pub fn send(&self, end: i32, image: Image) -> i32 {
        let mut board = self.shared.lock();
        if let Some(said) = board.trapped(end / 2) {
            return said;
        }
        let other = (end & 1 ^ 1) as usize;
        let open = (board.lines.get(&(end / 2))).is_some_and(|l| !l.gone[other]);
        if !open {
            return 0;
        }
        let id = board.keep(image);
        if let Some(line) = board.lines.get_mut(&(end / 2)) {
            line.sent[other].push_back(id);
        }
        self.shared.ended.notify_all();
        1
    }

    /// The oldest value sent to `end`, as a job that is done: 0 where none has come, which a
    /// `patient` call waits out, and -1 where none will. Once `-1 - id` where the thread at the
    /// other end trapped, `id` being the job that holds its words.
    pub fn receive(&self, end: i32, patient: bool) -> i32 {
        let side = (end & 1) as usize;
        let mut board = self.shared.lock();
        loop {
            let Some(line) = board.lines.get_mut(&(end / 2)) else {
                return -1;
            };
            if let Some(id) = line.sent[side].pop_front() {
                return id;
            }
            let gone = line.gone[side ^ 1];
            if let Some(said) = board.trapped(end / 2) {
                return said;
            }
            if gone || board.closed {
                return -1;
            }
            if !patient {
                return 0;
            }
            board = (self.shared.ended.wait(board)).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn hang_up(&self, end: i32) {
        self.shared.lock().hang_up(end);
        self.shared.ended.notify_all();
    }

    /// How many jobs a worker ran to its end and the program took.
    pub fn done(&self) -> usize {
        self.done
    }
}

impl Drop for Crew {
    /// Lets the workers go with the program. One inside a job ends after it, or with the process.
    /// A thread of `beside` finds its line ended.
    fn drop(&mut self) {
        if self.line != 0 {
            return;
        }
        let mut board = self.shared.lock();
        board.closed = true;
        for line in board.lines.values_mut() {
            line.gone[0] = true;
        }
        drop(board);
        self.shared.queued.notify_all();
        self.shared.ended.notify_all();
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
