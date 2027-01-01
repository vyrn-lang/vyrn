//! The threads that run the turns of a `parallel` loop in the program's own memory. Each holds
//! an instance of the program's module whose memory is the program's, with a stack of its own in
//! it, so no turn's arrays are copied. The compiler proved that no turn writes what another reads
//! or writes, and sends here only loops that reach no allocator and no host call.

use std::cell::RefCell;
use std::sync::atomic::{AtomicI64, AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use wasmtime::{LinearMemory, MemoryCreator, MemoryRequest};

/// The size of a wasm page.
pub const PAGE: usize = 1 << 16;

/// Which loops the threads of [`Lanes`] run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Which {
    /// Those whose first turns say that threads are worth waking.
    #[default]
    Worth,
    /// Every loop they can: a test's loops are short.
    All,
    /// None, so the turns go to the workers of `std/parallel` as copies.
    None,
}

/// Where the memory of one thread's instance lies: 0 bytes long until [`Aim::at`].
#[derive(Default)]
pub struct Aim {
    base: AtomicPtr<u8>,
    size: AtomicUsize,
}

impl Aim {
    /// Points the memory at the `size` bytes from `base`, one page short: the growth by a page
    /// that follows makes the instance read both.
    pub fn at(&self, base: *mut u8, size: usize) {
        self.base.store(base, Ordering::Relaxed);
        self.size.store(size - PAGE, Ordering::Relaxed);
    }
}

thread_local! {
    /// The aim of the memory this thread made last.
    static MADE: RefCell<Option<Arc<Aim>>> = const { RefCell::new(None) };
}

/// The aim of the memory this thread made last.
pub fn made() -> Option<Arc<Aim>> {
    MADE.with(|m| m.borrow_mut().take())
}

/// Makes the memories of the threads' instances.
pub struct Aimed;

/// A memory that is its own while the engine writes the module's data to it, and the program's
/// from the first growth on.
struct AimedMemory {
    own: Vec<u8>,
    aim: Arc<Aim>,
    reserved: usize,
}

// SAFETY: before the first growth the memory is `own`, whose bytes only instantiation reads and
// writes. After it the memory is the program's, which outlives the loop (`Lanes::run` returns
// after the last thread left it) and which the engine reserved with the same tunables, so its
// size, its reservation and its guard are what the compiled code of this engine expects.
unsafe impl LinearMemory for AimedMemory {
    fn byte_size(&self) -> usize {
        self.aim.size.load(Ordering::Relaxed)
    }

    fn byte_capacity(&self) -> usize {
        self.reserved.max(self.byte_size())
    }

    fn grow_to(&mut self, new_size: usize) -> wasmtime::Result<()> {
        self.own = Vec::new();
        self.aim.size.store(new_size, Ordering::Relaxed);
        Ok(())
    }

    fn as_ptr(&self) -> *mut u8 {
        self.aim.base.load(Ordering::Relaxed)
    }
}

// SAFETY: see `AimedMemory`.
unsafe impl MemoryCreator for Aimed {
    fn new_memory(&self, request: &MemoryRequest<'_>) -> wasmtime::Result<Box<dyn LinearMemory>> {
        let mut own = vec![0; request.minimum()];
        let aim = Arc::new(Aim::default());
        aim.base.store(own.as_mut_ptr(), Ordering::Relaxed);
        aim.size.store(own.len(), Ordering::Relaxed);
        MADE.with(|m| *m.borrow_mut() = Some(aim.clone()));
        Ok(Box::new(AimedMemory {
            own,
            aim,
            reserved: request.reserved_size_in_bytes(),
        }))
    }
}

/// How a run of turns failed: what it wrote to standard error, and the engine's error.
pub struct Failure {
    pub text: Vec<u8>,
    pub error: wasmtime::Error,
}

/// One loop the threads run.
pub struct Loop {
    /// The program's memory, and the address in it of the block that holds the loop's values.
    pub base: AtomicPtr<u8>,
    pub size: usize,
    pub block: usize,
    /// The program's stack pointer, and what each thread needs below it.
    pub sp: usize,
    pub room: usize,
    /// The turns: the next none took, the end, and how many a thread takes at once.
    pub next: AtomicI64,
    pub end: i64,
    pub step: i64,
    pub halts: Arc<Halts>,
}

/// Lets one thread of a loop trap at a time: a trap is written through the runtime's own bytes.
#[derive(Default)]
pub struct Halts {
    held: Mutex<bool>,
    free: Condvar,
}

impl Halts {
    pub fn take(&self) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        while *held {
            held = self.free.wait(held).unwrap_or_else(|e| e.into_inner());
        }
        *held = true;
    }

    pub fn give(&self) {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) = false;
        self.free.notify_one();
    }
}

/// What runs turns `lo` to `hi` of a loop on thread `k` of it, counted from 1.
pub type Hand = Box<dyn FnMut(&Loop, i32, i64, i64) -> Result<(), Failure>>;

#[derive(Default)]
struct Board {
    task: Option<Arc<Loop>>,
    /// How many threads may still join the loop, how many did, and how many are in it.
    want: usize,
    joined: i32,
    inside: usize,
    /// The first failed run of the loop, by its first turn.
    failed: Option<(i64, Failure)>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    board: Mutex<Board>,
    posted: Condvar,
    left: Condvar,
}

impl Shared {
    /// No code panics while it holds the lock, so a poisoned board is a whole one.
    fn lock(&self) -> MutexGuard<'_, Board> {
        (self.board.lock()).unwrap_or_else(|e| e.into_inner())
    }
}

/// The threads of one program instance.
pub struct Lanes {
    shared: Arc<Shared>,
    /// Makes one thread's [`Hand`], on it; `None` where the engine gives no instance.
    hire: Arc<dyn Fn() -> Option<Hand> + Send + Sync>,
    pub which: Which,
    hired: usize,
    /// How many loops the threads ran.
    pub ran: usize,
}

impl Lanes {
    pub fn new(which: Which, hire: Arc<dyn Fn() -> Option<Hand> + Send + Sync>) -> Lanes {
        Lanes {
            shared: Arc::default(),
            hire,
            which,
            hired: 0,
            ran: 0,
        }
    }

    pub fn hired(&self) -> usize {
        self.hired
    }

    /// Runs `task` on up to `most` threads and waits for them. `Ok(false)` where there is no
    /// thread, so no turn ran; `Err` is the first failed run in the order of the turns.
    pub fn run(&mut self, task: Loop, most: usize) -> Result<bool, Failure> {
        while self.hired < most {
            let (shared, hire) = (self.shared.clone(), self.hire.clone());
            let (said, hears) = std::sync::mpsc::channel();
            let thread = std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::RUN_STACK_BYTES)
                .spawn(move || {
                    let hand = hire();
                    let _ = said.send(hand.is_some());
                    if let Some(hand) = hand {
                        work(&shared, hand);
                    }
                });
            if thread.is_err() || !hears.recv().unwrap_or(false) {
                break;
            }
            self.hired += 1;
        }
        let most = most.min(self.hired);
        if most == 0 {
            return Ok(false);
        }
        let task = Arc::new(task);
        let mut board = self.shared.lock();
        *board = Board {
            task: Some(task.clone()),
            want: most,
            ..Board::default()
        };
        self.shared.posted.notify_all();
        while board.inside > 0 || task.next.load(Ordering::Relaxed) < task.end {
            board = (self.shared.left.wait(board)).unwrap_or_else(|e| e.into_inner());
        }
        board.task = None;
        board.want = 0;
        self.ran += 1;
        match board.failed.take() {
            Some((_, failure)) => Err(failure),
            None => Ok(true),
        }
    }
}

impl Drop for Lanes {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.posted.notify_all();
    }
}

/// A thread's life: each loop it may join, until the board closes.
fn work(shared: &Shared, mut hand: Hand) {
    let mut board = shared.lock();
    loop {
        if board.closed {
            return;
        }
        let task = board.task.clone().filter(|_| board.want > 0);
        let Some(task) = task else {
            board = (shared.posted.wait(board)).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        board.want -= 1;
        board.joined += 1;
        board.inside += 1;
        let k = board.joined;
        drop(board);
        let mut failed = None;
        loop {
            let lo = task.next.fetch_add(task.step, Ordering::Relaxed);
            if lo >= task.end {
                break;
            }
            if let Err(failure) = hand(&task, k, lo, (lo + task.step).min(task.end)) {
                // Every earlier run is taken already, and ends.
                task.next.fetch_max(task.end, Ordering::Relaxed);
                failed = Some((lo, failure));
                break;
            }
        }
        board = shared.lock();
        board.inside -= 1;
        if let Some((lo, failure)) = failed {
            if board.failed.as_ref().is_none_or(|(at, _)| lo < *at) {
                board.failed = Some((lo, failure));
            }
        }
        shared.left.notify_all();
    }
}
