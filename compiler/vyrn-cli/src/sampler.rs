//! Samples where a guest spends its wall time, on the module every plain run executes.
//!
//! The sampling engine ([`Sampler::engine`]) compiles the guest to look at an epoch counter at
//! each function entry and loop head. [`Ticker`] moves the counter every [`INTERVAL`]; the guest's
//! next look then calls back, and the callback walks its stack. The sample weighs the time since
//! the one before, less what the walk took. A sample lands at the first look after the tick, so
//! straight code that runs long counts at the look that ends it.
//!
//! A guest inside a host call looks at nothing. So a tick that comes in a host call is a sample
//! when the call returns, and its time is [`HOST`]'s, under the function that made the call. The
//! time between two calls into the guest counts nowhere.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vyrn_frontend::hash::QuickMap;
use wasmtime::{CallHook, Config, Engine, Store, UpdateDeadline, WasmBacktrace};

/// The time between two samples.
pub const INTERVAL: Duration = Duration::from_millis(1);

/// The function index of time in a host call the guest made.
pub const HOST: u32 = u32::MAX;

/// The deepest stack a sample walks, from the innermost call out. A deeper stack counts at the
/// frames it holds.
const DEPTH: usize = 4096;

/// One call path the samples saw. A caller comes before its callees; a recursion counts at the
/// path that entered it.
pub struct Path {
    pub func: u32,
    pub caller: Option<usize>,
    pub nanos: u64,
}

#[derive(Default)]
pub struct Samples {
    pub paths: Vec<Path>,
    /// The time per function and offset in its body, innermost frames only.
    pub at: QuickMap<(u32, usize), u64>,
    pub taken: u64,
    index: QuickMap<(Option<usize>, u32), usize>,
}

impl Samples {
    /// Adds a sample of `nanos` whose stack is `frames`, outermost first, each a function index
    /// and an offset in its body.
    fn add(&mut self, frames: &[(u32, usize)], nanos: u64) {
        let mut at: Option<usize> = None;
        for &(func, _) in frames {
            let mut above = at;
            while let Some(k) = above.filter(|&k| self.paths[k].func != func) {
                above = self.paths[k].caller;
            }
            at = above.or_else(|| {
                let next = self.paths.len();
                let k = *self.index.entry((at, func)).or_insert(next);
                if k == next {
                    self.paths.push(Path {
                        func,
                        caller: at,
                        nanos: 0,
                    });
                }
                Some(k)
            });
        }
        if let (Some(k), Some(&inner)) = (at, frames.last()) {
            self.paths[k].nanos += nanos;
            *self.at.entry(inner).or_default() += nanos;
            self.taken += 1;
        }
    }
}

/// The samples of one store, and the clock they weigh by.
pub struct Sampler {
    pub samples: Samples,
    /// Everything before this moment is counted.
    counted: Instant,
    /// When the guest last left for the host.
    left: Instant,
    /// The ticks at `counted`: a look with no tick since is no sample.
    seen: u64,
}

impl Sampler {
    /// Compiles a guest to be sampled.
    pub fn engine(cfg: &mut Config) {
        cfg.epoch_interruption(true);
        cfg.wasm_backtrace_max_frames(std::num::NonZeroUsize::new(DEPTH));
    }

    pub fn new() -> Sampler {
        let now = Instant::now();
        Sampler {
            samples: Samples::default(),
            counted: now,
            left: now,
            seen: 0,
        }
    }

    /// The host calls the guest again. The time since the guest last left was not the guest's, so
    /// it counts nowhere.
    fn resume(&mut self) {
        let now = Instant::now();
        self.counted = (self.counted + now.duration_since(self.left)).min(now);
        self.left = now;
    }

    /// Counts the time since the last sample at `frames`.
    fn take(&mut self, frames: &[(u32, usize)], now: Instant) {
        let nanos = now.duration_since(self.counted).as_nanos() as u64;
        self.samples.add(frames, nanos);
        self.counted = Instant::now();
    }
}

/// Arms `store`, whose engine is a sampling one, to fill the sampler `of` finds in its data;
/// while it finds none, nothing is counted. An armed store is needed before any guest code runs,
/// instantiation included: the engine ends a guest at its first look with no deadline set. The
/// caller keeps the [`Ticker`] while the guest runs.
pub fn arm<T: 'static>(store: &mut Store<T>, of: fn(&mut T) -> Option<&mut Sampler>) -> Ticker {
    let ticker = Ticker::start(store.engine().clone());
    store.set_epoch_deadline(1);
    let ticks = ticker.ticks.clone();
    store.epoch_deadline_callback(move |mut cx| {
        let (now, count) = (Instant::now(), ticks.load(Ordering::Relaxed));
        if of(cx.data_mut()).is_some_and(|s| s.seen != count) {
            let frames = frames(&WasmBacktrace::force_capture(&cx));
            if let Some(s) = of(cx.data_mut()) {
                s.take(&frames, now);
                s.seen = count;
            }
        }
        Ok(UpdateDeadline::Continue(1))
    });
    let ticks = ticker.ticks.clone();
    // The ticks when the guest last left for the host, and how many calls into the guest are
    // open: an import may call it again.
    let (mut before, mut depth) = (0, 0usize);
    store.call_hook(move |mut cx, hook| {
        let (now, count) = (Instant::now(), ticks.load(Ordering::Relaxed));
        match hook {
            CallHook::CallingWasm => depth += 1,
            CallHook::ReturningFromWasm => depth -= 1,
            _ => {}
        }
        let Some(s) = of(cx.data_mut()) else {
            return Ok(());
        };
        if hook.entering_host() {
            (s.left, before) = (now, count);
        } else if depth == 1 && matches!(hook, CallHook::CallingWasm) {
            s.resume();
            s.seen = count;
        } else if count != before {
            let mut at = frames(&WasmBacktrace::force_capture(&cx));
            if let Some(s) = of(cx.data_mut()) {
                at.push((HOST, 0));
                s.take(&at, now);
                s.seen = count;
            }
        }
        Ok(())
    });
    ticker
}

/// The stack of `trace`, outermost first.
fn frames(trace: &WasmBacktrace) -> Vec<(u32, usize)> {
    let frame = |f: &wasmtime::FrameInfo| (f.func_index(), f.func_offset().unwrap_or(0));
    trace.frames().iter().rev().map(frame).collect()
}

/// Moves an engine's epoch every [`INTERVAL`] until dropped.
pub struct Ticker {
    ticks: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Ticker {
    pub fn start(engine: Engine) -> Ticker {
        let ticks = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (count, stopped) = (ticks.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                std::thread::sleep(INTERVAL);
                count.fetch_add(1, Ordering::Relaxed);
                engine.increment_epoch();
            }
        });
        Ticker {
            ticks,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recursion_counts_at_the_path_that_entered_it() {
        let mut s = Samples::default();
        s.add(&[(0, 0), (1, 0), (2, 0), (1, 5)], 10);
        s.add(&[(0, 0), (1, 5)], 1);
        let paths: Vec<_> = (s.paths.iter())
            .map(|p| (p.func, p.caller, p.nanos))
            .collect();
        assert_eq!(paths, [(0, None, 0), (1, Some(0), 11), (2, Some(1), 0)]);
        assert_eq!(s.at[&(1, 5)], 11);
    }

    #[test]
    fn time_between_two_calls_counts_nowhere() {
        let mut s = Sampler::new();
        let ago = |ms| Instant::now() - Duration::from_millis(ms);
        // The guest ran 10 ms no sample took, then left for 80 ms.
        (s.counted, s.left) = (ago(90), ago(80));
        s.resume();
        let pending = s.counted.elapsed();
        assert!(pending >= Duration::from_millis(10) && pending < Duration::from_millis(60));
    }

    #[test]
    fn a_sample_with_no_frame_counts_nothing() {
        let mut s = Samples::default();
        s.add(&[], 10);
        assert_eq!((s.paths.len(), s.taken), (0, 0));
    }
}
