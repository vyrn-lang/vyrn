//! How `vyrn run`, `serve` and `test` run a program's own wasm, in this process
//! by the embedded wasmtime. The WASI host is `vyrn_genwasm::wasi`'s, with the
//! working directory as the ambient root: the setup of `wasmtime run --dir .
//! --env ..`. This file adds the terminal's refusal of an `extern` import (see
//! [`open`]), the check oracle's import, and the resident instance `serve`
//! answers on.

pub mod entries;

use crate::debugger::Session;
use crate::lanes::{self, Aimed, Halts, Lanes, Loop, Which};
use crate::ops::Net;
use crate::sampler::{self, Sampler, Ticker};
use crate::workers::{self, Crew, Hand, Image};
use std::collections::BTreeSet;
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use vyrn_codegen::paths;
use vyrn_codegen::wasm::LINES_EXPORT;
use vyrn_frontend::prelude::{host_op_import, HOST_OPS};
use vyrn_frontend::trap;
use vyrn_genwasm::wasi::{self, Address};
use vyrn_lower::profile::{Func as Function, Line, Node, Profile};
use wasmtime::{Caller, Engine, Func, Global, Module, Store, Val};

/// What one run produced. The exit code is `proc_exit`'s argument, or 1 when
/// the module trapped.
pub struct Outcome {
    pub code: i32,
    /// Standard output if captured; otherwise empty and already written through.
    pub stdout: Vec<u8>,
    /// Standard error if captured; otherwise empty and already written through.
    pub stderr: Vec<u8>,
    pub meter: Option<Meter>,
    /// What a run under [`Run::sampled`] sampled, or a module built with the profile instrument
    /// counted ([`Info::profile`]).
    pub profile: Option<Profile>,
    /// Each completion the host delivered to a waiting module, in order.
    pub wakes: Vec<Wake>,
    /// How many jobs of `std/parallel` a worker ran to its end.
    pub jobs: usize,
    /// How many `parallel` loops ran on threads in the program's memory.
    pub lanes: usize,
}

/// One completion the host delivered through `__vyrn_wake`: the operation's id and its status,
/// 0 when it completed and 1 when the host cancelled it, and for a request that completed the
/// packed reply ([`crate::wire`]), which the payload is a String of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wake {
    pub id: i64,
    pub status: i32,
    pub reply: Option<Vec<u8>>,
}

impl Wake {
    /// The arguments of `__vyrn_wake`, with the address of the reply in the module.
    fn args(&self, payload: usize) -> [Val; 3] {
        [
            Val::I64(self.id),
            Val::I32(self.status),
            Val::I64(payload as i64),
        ]
    }
}

#[derive(Default)]
pub struct Run {
    /// `argv[0]` is the program's name; the rest is `args()`.
    pub argv: Vec<String>,
    /// Keeps the guest's standard output in [`Outcome::stdout`]; `vyrn routes`
    /// reads its answer out of it.
    pub capture_stdout: bool,
    /// Keeps the guest's standard error in [`Outcome::stderr`]; the test
    /// harness reads a trap's message out of it.
    pub capture_stderr: bool,
    /// Times the phases into [`Outcome::meter`], for `vyrn run --profile`.
    pub meter: bool,
    /// Samples the guest's wall time into [`Outcome::profile`].
    pub sampled: bool,
    /// Variables the environment holds before this process's own.
    pub env: Vec<(String, String)>,
    /// Keeps each file the guest opens, for [`Resident::opened`].
    pub log_opens: bool,
    /// Lets [`Resident::limit`] end a call that runs too long.
    pub limited: bool,
    /// Takes what a module that serves measured so far, again and again while it waits
    /// ([`Record`]).
    pub record: Option<Keep>,
    /// Delivers each of a waiting module's timers without waiting out its deadline, so
    /// `vyrn test` waits on nothing; otherwise each waits for its deadline in real time.
    /// The order of wakes is the same either way ([`Waits`]).
    pub virtual_clock: bool,
    /// Delivers these completions in order instead of the clock's, each to an operation the
    /// module started: a replay of [`Outcome::wakes`], or a cancellation a test asks for.
    pub replay: Option<Vec<Wake>>,
    /// DER certificates an `https://` request trusts beside `webpki-root-certs`: a test harness's
    /// root for its own server. The `vyrn` binary sets none, so no program can add one.
    pub test_roots: Vec<Vec<u8>>,
    /// How many workers `std/parallel` finds; [`workers::count`] where `None`.
    pub workers: Option<usize>,
    /// Leaves every job of `std/parallel` to the workers, where the program otherwise runs one that
    /// none has taken: a test counts [`Outcome::jobs`] on a machine that schedules them late.
    pub patient: bool,
    /// Which `parallel` loops run on threads in the program's memory.
    pub lanes: Which,
    /// The session of `vyrn debug` the module runs under.
    pub debugger: Option<Session>,
}

/// Where a server's profile goes.
pub type Keep = Arc<dyn Fn(Profile) + Send + Sync>;

/// The profile of a module that serves and so never ends: `keep` gets it before a wait of the
/// host's, once the module ran since the last time and the next is due.
struct Record {
    keep: Keep,
    /// Whether the module ran since the last time.
    ran: bool,
    /// The earliest moment of the next.
    due: std::time::Instant,
}

impl Record {
    /// A turn that took `t` is followed by at least this many `t` without one, so keeping the
    /// profile takes at most a twentieth of the server's time.
    const REST: u32 = 19;
}

impl Run {
    pub fn gauge(&self) -> Gauge {
        match (&self.debugger, self.sampled, self.limited) {
            (Some(_), ..) => Gauge::Debug,
            (None, true, _) => Gauge::Time,
            (None, false, true) => Gauge::Limit,
            (None, false, false) => Gauge::None,
        }
    }
}

/// Wall time per host phase of a run.
pub struct Meter {
    /// Cranelift compiling the module.
    pub translate: std::time::Duration,
    /// Linking, instantiating, and reading the memory export.
    pub instantiate: std::time::Duration,
    /// `_start`, from the call to the exit.
    pub run: std::time::Duration,
}

/// This host's state beside WASI's.
pub struct Extra {
    /// The check oracle's rows: line `k` of the module's `vyrn:sites` section is site `k`'s, and
    /// line 0 the table's address.
    checks: Arc<Vec<String>>,
    waits: Waits,
    /// Whether a call trapped, which leaves its heap blocks allocated.
    trapped: bool,
    /// The samples of a guest under [`Gauge::Time`], and what makes them come.
    sampler: Option<(Sampler, Ticker)>,
    /// What moves the epoch of a guest under [`Gauge::Limit`].
    limiter: Option<Ticker>,
    record: Option<Record>,
    info: Arc<Info>,
    /// The worker instances `std/parallel` starts jobs on; none in a worker, and none in a measured
    /// run ([`Compiled::crew`]).
    crew: Option<Crew>,
    /// The threads that run a loop's turns in this memory, where there is a crew.
    lanes: Option<Lanes>,
    /// In an instance of such a thread, its turn to trap, and whether it took it.
    halts: Option<(Arc<Halts>, bool)>,
    /// The library, a row of [`Compiled::foreign`], of the last foreign function the module called:
    /// the module may hold an address of its memory.
    outside: Option<usize>,
    /// Whether a function that the program lent to a library ended by a trap. The library's own
    /// functions ended with it, so the library may not go on.
    jumped: bool,
    /// Whether the instance outlives a trap ([`Resident`], [`entries::Entries`]).
    resident: bool,
    /// Whether a debugger may stop the module ([`enter`]).
    debugged: bool,
    /// Whether [`entries::stop`] ends what runs or waits here.
    stops: bool,
    /// The instance of each entry of a session, the first at 0 ([`entries::Entries`]).
    entries: Vec<wasmtime::Instance>,
}

pub type Host = wasi::Guest<Extra>;

/// The host operations a waiting module started and the host has not woken, and the clock
/// their deadlines read. The host owns the event loop ([`settle_waits`]); the module's run queue
/// orders the tasks.
///
/// The clock is logical: `now` is the deadline of the wake the module runs in, 0 before the
/// first, or the time the host began the call that runs ([`Waits::begin`]). A deadline is `now`
/// plus the sleep, so the time the module computes never moves a later deadline, and the order
/// of wakes is the same on every host and machine. A request's reply is delivered when it
/// arrives, and `now` becomes that time; on the virtual clock a request takes no time, so every
/// pending reply, in start order, comes before the next timer.
struct Waits {
    /// Whether a timer waits for its deadline in real time; `vyrn test` delivers it at once.
    wall: bool,
    /// When the module started, in real time.
    start: std::time::Instant,
    /// The logical clock, in milliseconds since `start`.
    now: u64,
    /// The id the next operation takes.
    next: i64,
    /// Each pending timer's deadline and id.
    due: std::collections::BTreeSet<(u64, i64)>,
    /// Each pending request's id, which counts up.
    fetches: BTreeSet<i64>,
    /// The requests in flight; a replay sends none.
    net: Net,
    /// The completions still to replay, last first ([`Run::replay`]).
    replay: Option<Vec<Wake>>,
    /// Each completion delivered so far.
    delivered: Vec<Wake>,
    /// Each end of a task this host started, as `vyrn_wait.done` reported it, until read.
    ended: Vec<Ended>,
    limit: Option<Limit>,
    /// How many replies came while a timer was due ([`LATE`]).
    late: u32,
}

/// How many replies may come before a timer that is due. They come first, because a reply that
/// arrived in time is no timeout. But one client that sends without a stop would hold up every
/// timer. After as many, replies and overdue timers take turns. The twin is `LATE` in
/// `wasi_host.c`.
const LATE: u32 = 128;

/// How long the call that runs may take, in real time.
#[derive(Clone, Copy)]
struct Limit {
    until: std::time::Instant,
    of: std::time::Duration,
}

impl Limit {
    /// What is left, or the error that ends the call.
    fn left(&self) -> Result<std::time::Duration, String> {
        match self.until.checked_duration_since(std::time::Instant::now()) {
            Some(left) if !left.is_zero() => Ok(left),
            _ => Err(format!("timed out after {} ms", self.of.as_millis())),
        }
    }
}

/// The end of a task the host started by calling a waiting export: the host's id for the task,
/// status 0 with the result word or 1 cancelled, as `vyrn_wait.done(task, status, result)`
/// delivers it.
struct Ended {
    task: i64,
    status: i32,
    result: i64,
}

impl Waits {
    fn new(run: &Run) -> Self {
        Waits {
            wall: !run.virtual_clock,
            start: std::time::Instant::now(),
            now: 0,
            next: 1,
            due: Default::default(),
            fetches: BTreeSet::new(),
            net: Net::new(run.test_roots.clone()),
            replay: run.replay.clone().map(|mut r| {
                r.reverse();
                r
            }),
            delivered: Vec::new(),
            ended: Vec::new(),
            limit: None,
            late: 0,
        }
    }

    /// The real time since the start, in milliseconds, which a wall-clock timer waits out.
    fn real(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// The host begins a call: on the wall clock, its task's time starts at its arrival.
    fn begin(&mut self) {
        if self.wall {
            self.now = self.real();
        }
    }

    /// `vyrn_wait.sleep(ms)`: a timer due `ms` after `now`; a negative `ms` is due now.
    fn sleep(&mut self, ms: i64) -> i64 {
        let id = self.next;
        self.next += 1;
        let at = self.now.saturating_add(ms.max(0) as u64);
        self.due.insert((at, id));
        id
    }

    /// `vyrn_wait.x(request)` for each host operation `x`: `run` starts the packed request,
    /// unless this is a replay, which delivers the recorded reply instead.
    fn start(&mut self, run: fn(&mut Net, i64, Vec<u8>), request: Vec<u8>) -> i64 {
        let id = self.next;
        self.next += 1;
        self.fetches.insert(id);
        if self.replay.is_none() {
            run(&mut self.net, id, request);
        }
        id
    }

    /// `vyrn_wait.cancel(id)`: no wait waits for operation `id`, so its timer never fires and
    /// its request is aborted.
    fn cancel(&mut self, id: i64) {
        self.due.retain(|d| d.1 != id);
        self.fetches.remove(&id);
        self.net.cancel(id);
    }

    /// Cancels every pending operation.
    fn abandon(&mut self) {
        self.due.clear();
        for id in std::mem::take(&mut self.fetches) {
            self.net.cancel(id);
        }
    }

    /// The next completion to deliver: the next one to replay, or else the earliest pending
    /// timer, ties by id, its deadline waited out on the wall clock. `now` moves to the
    /// deadline. Past a replay's end the
    /// clock delivers, because `main`'s exit waits for every task that runs.
    ///
    /// It waits at most `limit`, where one is given, in real time.
    fn fire(&mut self, limit: Option<std::time::Duration>) -> Result<Next, String> {
        let left = self.limit.map(|l| l.left()).transpose()?;
        let limit = limit.into_iter().chain(left).min();
        if let Some(w) = self.replay.as_mut().and_then(|r| r.pop()) {
            if let Some(t) = self.due.iter().copied().find(|d| d.1 == w.id) {
                self.due.remove(&t);
                self.now = t.0;
            } else if !self.fetches.remove(&w.id) {
                return Err(format!("a replayed wake names no pending wait: {}", w.id));
            }
            self.delivered.push(w.clone());
            return Ok(Next::Wake(w));
        }
        // A replay sends nothing, so past its end what still waits for a reply is cancelled.
        if let Some(id) = (self.replay.as_ref()).and_then(|_| self.fetches.pop_first()) {
            return Ok(Next::Wake(self.deliver(id, 1, None)));
        }
        let timer = self.due.first().copied();
        if !self.fetches.is_empty() {
            // A socket's peer keeps no virtual clock, so a timer takes its time beside one.
            let real = self.wall || self.net.sockets_wait();
            let began = std::time::Instant::now();
            let from = if self.wall { self.real() } else { self.now };
            let left = timer
                .filter(|_| real)
                .map(|(at, _)| std::time::Duration::from_millis(at.saturating_sub(from)));
            let short = limit.filter(|l| left.is_none_or(|t| *l < t));
            let overdue = left.is_some_and(|l| l.is_zero());
            let turn = overdue && self.late == LATE;
            self.late = match (overdue, turn) {
                (false, _) => 0,
                (true, true) => LATE - 1,
                (true, false) => self.late,
            };
            let got = (!turn).then(|| self.net.next(short.or(left), !real));
            if let Some((id, reply)) = got.flatten() {
                self.fetches.remove(&id);
                self.late += u32::from(overdue);
                if real {
                    self.now = from + began.elapsed().as_millis() as u64;
                }
                return Ok(Next::Wake(self.deliver(id, 0, Some(reply))));
            }
            if !turn && (self.net.rang() || short.is_some()) {
                self.limit.map(|l| l.left()).transpose()?;
                return Ok(Next::Paused);
            }
        }
        let Some((at, id)) = timer else {
            return Ok(Next::Nothing);
        };
        let left = match self.wall {
            true => at.saturating_sub(self.real()),
            false => 0,
        };
        let left = std::time::Duration::from_millis(left);
        if let Some(l) = limit.filter(|l| *l < left) {
            std::thread::sleep(l);
            return Ok(Next::Paused);
        }
        std::thread::sleep(left);
        self.due.pop_first();
        self.now = at;
        Ok(Next::Wake(self.deliver(id, 0, None)))
    }

    /// Records the completion of operation `id`, status 1 where it is cancelled, with a
    /// request's reply.
    fn deliver(&mut self, id: i64, status: i32, reply: Option<Vec<u8>>) -> Wake {
        let w = Wake { id, status, reply };
        // A server's completions never end, and no replay sends them.
        if !self.net.sockets.listening() {
            self.delivered.push(w.clone());
        }
        w
    }
}

/// What a wait of the host's came to.
enum Next {
    Wake(Wake),
    /// A bell rang ([`crate::ops::Bell`]) or the limit passed first.
    Paused,
    /// No operation is pending.
    Nothing,
}

/// The next completion ([`Waits::fire`]). A server's profile is kept first where that is due.
/// The error is a stop ([`entries::stop`]) or a replay's.
fn next_wake(store: &mut Store<Host>, inst: &wasmtime::Instance) -> wasmtime::Result<Next> {
    let mut limit = record(store, inst);
    if store.data().x.stops {
        if entries::stopped() {
            return Err(wasmtime::Trap::Interrupt.into());
        }
        limit = Some(limit.map_or(entries::LOOK, |l| l.min(entries::LOOK)));
    }
    (store.data_mut().x.waits.fire(limit)).map_err(wasmtime::Error::msg)
}

/// Keeps the profile of a module that listens, if it is due ([`Record`]). Returns how long until
/// the next one is, where the module ran since the last.
fn record(store: &mut Store<Host>, inst: &wasmtime::Instance) -> Option<std::time::Duration> {
    let x = &mut store.data_mut().x;
    if !x.waits.net.sockets.listening() {
        return None;
    }
    let r = x.record.as_mut().filter(|r| r.ran)?;
    let now = std::time::Instant::now();
    let left = r.due.saturating_duration_since(now);
    if !left.is_zero() {
        return Some(left);
    }
    r.ran = false;
    let keep = Arc::clone(&r.keep);
    let info = Arc::clone(&x.info);
    let requests = x.waits.net.sockets.requests();
    if let Some(mut p) = info.so_far(inst, store) {
        p.run.push(("requests".to_string(), requests));
        keep(p);
    }
    if let Some(r) = &mut store.data_mut().x.record {
        r.due = std::time::Instant::now() + now.elapsed() * Record::REST;
    }
    None
}

/// The host's event loop around a module that waits: delivers each completion to
/// `__vyrn_wake` as it comes, until none is pending. A module that exports no
/// `__vyrn_wake` waits for nothing. The error is the wake's, a `proc_exit` included.
///
/// Once the module listens, a trap ends the task it came in: the module has printed why, or
/// this does, and the rest run on. One in `main`'s task, or in the last, is the error, and so is one
/// in a function that a library calls.
fn settle_waits(store: &mut Store<Host>, inst: &wasmtime::Instance) -> wasmtime::Result<()> {
    let Some(wake) = inst.get_func(&mut *store, WAKE) else {
        return Ok(());
    };
    let entry = Entry::of(store, inst);
    // Whether a trap left tasks ready to run, which a wake of no operation runs.
    let mut ready = false;
    loop {
        let w = match ready {
            true => Wake::default(),
            false => match next_wake(store, inst)? {
                Next::Wake(w) => w,
                Next::Paused => continue,
                Next::Nothing => return Ok(()),
            },
        };
        ready = false;
        let payload = match &w.reply {
            Some(reply) if w.status == 0 => guest_string(store, inst, reply)?,
            _ => 0,
        };
        let args = w.args(payload);
        let mut out = [Val::I32(0)];
        if !store.data().x.waits.net.sockets.listening() {
            from_host(store, inst);
            enter(&mut *store, wake, &args, &mut out)?;
        } else if let Err((e, task)) = guarded(store, inst, entry, wake, &args, &mut out) {
            if task < 0 || store.data().x.jumped {
                return Err(e);
            }
            if let Some(why) = engine_trap(&e) {
                store.data_mut().wasi.write_err(trap::line(&why).as_bytes());
            }
            ready = true;
        }
    }
}

/// The stack pointer and the nesting word's address, which a module that runs on after a trap
/// exports (`vyrn_codegen::wasm::Module::export_entry_state`).
#[derive(Clone, Copy)]
struct Entry(Option<(Global, usize)>);

/// The address `n` as the guest's memory types it.
fn address(store: &Store<Host>, n: usize) -> Val {
    match store.data().wasi.mem {
        Some(m) if m.ty(store).is_64() => Val::I64(Address::of(n)),
        _ => Val::I32(Address::of(n)),
    }
}

/// The address `v` holds.
pub fn addressed(v: Val) -> Option<usize> {
    match v {
        Val::I32(n) => Some(n.at()),
        Val::I64(n) => Some(n.at()),
        _ => None,
    }
}

impl Entry {
    fn of(store: &mut Store<Host>, inst: &wasmtime::Instance) -> Entry {
        let sp = inst.get_global(&mut *store, vyrn_codegen::wasm::SP_EXPORT);
        let nesting = inst
            .get_global(&mut *store, vyrn_codegen::wasm::NESTING_EXPORT)
            .and_then(|g| addressed(g.get(&mut *store)));
        Entry(sp.zip(nesting))
    }
}

/// Calls `f`. A module a debugger may stop runs on a stack of its own, which it is stopped
/// on, so its call is a future; nothing but the module is waited for.
fn enter(
    mut store: impl wasmtime::AsContextMut<Data = Host>,
    f: Func,
    args: &[Val],
    out: &mut [Val],
) -> wasmtime::Result<()> {
    if !store.as_context().data().x.debugged {
        return f.call(&mut store, args, out);
    }
    let mut ran = std::pin::pin!(f.call_async(&mut store, args, out));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(r) = ran.as_mut().poll(&mut cx) {
            return r;
        }
    }
}

/// One call of `f` into the instance. A trap abandons the frames and regions the call took, so
/// after one this restores the stack pointer and the nesting word it read before, and in a
/// module that waits hands the task that trapped to `__vyrn_trapped`, which forgets it and its
/// waits. The error carries the host's id for that task: 0 for a task no host names, below 0
/// where the program is over. A trapped call's heap blocks stay allocated.
fn guarded(
    store: &mut Store<Host>,
    inst: &wasmtime::Instance,
    entry: Entry,
    f: Func,
    args: &[Val],
    out: &mut [Val],
) -> Result<(), (wasmtime::Error, i64)> {
    // The word lies in the statics, which memory always covers.
    let mem = store.data().wasi.mem;
    let saved = (entry.0).zip(mem).map(|((sp, at), mem)| {
        let mut nesting = [0u8; 4];
        nesting.copy_from_slice(&mem.data(&*store)[at..at + 4]);
        (sp, sp.get(&mut *store), at, mem, nesting)
    });
    let top = stack_top(store, inst);
    from_host(store, inst);
    let ran = enter(&mut *store, f, args, out);
    let ran = ran.map_err(|e| settle(e, store, inst, top));
    ran.map_err(|e| {
        if let Some((sp, top, at, mem, nesting)) = saved {
            let _ = sp.set(&mut *store, top);
            mem.data_mut(&mut *store)[at..at + 4].copy_from_slice(&nesting);
        }
        store.data_mut().x.trapped = true;
        let mut host = [Val::I64(0)];
        if let Some(trapped) = inst.get_func(&mut *store, TRAPPED) {
            let _ = enter(&mut *store, trapped, &[], &mut host);
        }
        (e, host[0].i64().unwrap_or(0))
    })
}

/// Ends the program because of `why` in a call of the host's, as a check that fails does
/// ([`vyrn_codegen::wasm::STOP_EXPORT`]). Returns what the call answers.
fn stop(c: &mut Caller<'_, Host>, why: &str) -> wasmtime::Error {
    let line = trap::line(why);
    let export = |c: &mut Caller<'_, Host>, name: &str| {
        let f = c.get_export(name).and_then(|e| e.into_func());
        f.ok_or_else(|| wasmtime::Error::msg(format!("the module exports no {name}")))
    };
    let said = (|| {
        let malloc = export(c, "__vyrn_malloc")?;
        let stop = export(c, vyrn_codegen::wasm::STOP_EXPORT)?;
        let size = (STR_HDR + line.len()) as i64;
        let mut base = [Val::I32(0)];
        enter(&mut *c, malloc, &[Val::I64(size)], &mut base)?;
        let at = addressed(base[0]).ok_or_else(|| wasmtime::Error::msg("no address"))?;
        let mem = (c.data().wasi.mem).ok_or_else(|| wasmtime::Error::msg("no memory"))?;
        place_string(mem.data_mut(&mut *c), at, line.as_bytes())
            .ok_or_else(|| wasmtime::Error::msg("no room"))?;
        enter(&mut *c, stop, &base, &mut [])
    })();
    said.err().unwrap_or_else(|| wasi::Exit(1).into())
}

/// Writes `bytes` into the guest as a String it owns: a block from its `__vyrn_malloc`, with
/// the `{ len, cap }` header. Returns the String's address, the block's.
fn guest_string(
    store: &mut Store<Host>,
    inst: &wasmtime::Instance,
    bytes: &[u8],
) -> wasmtime::Result<usize> {
    let malloc = (inst.get_func(&mut *store, "__vyrn_malloc"))
        .ok_or_else(|| wasmtime::Error::msg("the module exports no __vyrn_malloc"))?;
    from_host(store, inst);
    let size = (STR_HDR + bytes.len()) as i64;
    let mut base = [Val::I32(0)];
    enter(&mut *store, malloc, &[Val::I64(size)], &mut base)?;
    let base = addressed(base[0]).ok_or_else(|| wasmtime::Error::msg("no address"))?;
    let mem = (store.data().wasi.mem).ok_or_else(|| wasmtime::Error::msg("no memory"))?;
    place_string(mem.data_mut(&mut *store), base, bytes)
        .ok_or_else(|| wasmtime::Error::msg("the guest's memory is too small for the String"))
}

/// Lays `bytes` out as a String in the block at `base` of `data`: an `Array<UInt8>`'s `len`
/// and `cap`, then the bytes. Returns the String's address, the block's.
fn place_string(data: &mut [u8], base: usize, bytes: &[u8]) -> Option<usize> {
    let n = bytes.len() as u64;
    wasi::wr64(data, base, n)?;
    wasi::wr64(data, base + 8, n)?;
    let at = base + STR_HDR;
    data.get_mut(at..at + bytes.len())?.copy_from_slice(bytes);
    Some(base)
}

/// The export a waiting module takes each completion through.
const WAKE: &str = "__vyrn_wake";

use vyrn_codegen::direct::TRAPPED_EXPORT as TRAPPED;

/// Makes the host the caller of the next call into a module that counts its call paths: a call
/// that returned or trapped leaves its own path current.
fn from_host(store: &mut Store<Host>, inst: &wasmtime::Instance) {
    if let Some(r) = &mut store.data_mut().x.record {
        r.ran = true;
    }
    if let Some(path) = inst.get_global(&mut *store, paths::PATH_EXPORT) {
        let _ = path.set(&mut *store, paths::ROOT.into());
    }
}

/// What an engine makes a guest look at while it runs. Each costs every block or loop a check,
/// so a plain run has neither.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Gauge {
    None,
    /// The fuel counter, under `VYRN_FUEL`.
    Fuel,
    /// The epoch counter a [`Sampler`] samples at.
    Time,
    /// The epoch counter a [`Limit`] is checked at.
    Limit,
    /// The instructions a [`Session`] stops at, and the epoch counter that makes it look
    /// at what the editor asked.
    Debug,
    /// The epoch counter that ends an entry of a session ([`entries::stop`]).
    Stop,
}

/// Makes a module under [`Gauge::Debug`] look at what its [`Session`] asks.
pub fn interrupt() {
    engine(Gauge::Debug).increment_epoch();
}

/// One engine per process and gauge.
fn engine(gauge: Gauge) -> &'static Engine {
    static ENGINES: [std::sync::OnceLock<Engine>; 6] = [const { std::sync::OnceLock::new() }; 6];
    ENGINES[gauge as usize].get_or_init(|| {
        Engine::new(&config(gauge)).expect("the engine's configuration is fixed and valid")
    })
}

/// Compiles a module of one function on a thread beside the load of a program that runs
/// next. It starts the engine and its threads and brings the compiler's code into memory, which
/// the program's own module would wait for. Two tests took 22.9 ms without it and 22.3 with it,
/// the medians of 80 runs in random order on 4 cores.
pub fn warm() {
    // (module (memory 1)
    //   (func (param i32) (result i32) (i32.add (i32.load (local.get 0)) (i32.const 3))))
    const ONE: &[u8] = b"\0asm\x01\0\0\0\
        \x01\x06\x01\x60\x01\x7f\x01\x7f\
        \x03\x02\x01\0\
        \x05\x03\x01\0\x01\
        \x0a\x0c\x01\x0a\0\x20\0\x28\x02\0\x41\x03\x6a\x0b";
    std::thread::spawn(|| Module::new(engine(Gauge::None), ONE).expect("the module is valid"));
}

fn config(gauge: Gauge) -> wasmtime::Config {
    let mut cfg = wasmtime::Config::new();
    // For a region with an `else` (`Fn_::core_attempt` in vyrn-codegen).
    cfg.wasm_exceptions(true);
    cfg.consume_fuel(gauge == Gauge::Fuel);
    cfg.epoch_interruption(matches!(gauge, Gauge::Debug | Gauge::Stop | Gauge::Limit));
    cfg.guest_debug(gauge == Gauge::Debug);
    // Cranelift writes no unwind data for a breakpoint's call on Windows on ARM
    // (wasmtime issue 14939), so wasmtime's interpreter runs the program there.
    #[cfg(all(windows, target_arch = "aarch64"))]
    if gauge == Gauge::Debug {
        cfg.target("pulley64").expect("the interpreter is built in");
    }
    if gauge == Gauge::Time {
        Sampler::engine(&mut cfg);
    }
    cfg.max_wasm_stack(vyrn_frontend::trap::WASM_STACK_BYTES);
    // wasmtime refuses a wasm stack larger than the async one.
    cfg.async_stack_size(vyrn_frontend::trap::RUN_STACK_BYTES);
    cfg
}

/// What to say of `e` where the module printed nothing: the engine ended the
/// call, not the program's own exit.
pub fn engine_trap(e: &wasmtime::Error) -> Option<String> {
    (!e.is::<wasi::Exit>()).then(|| host_trap(e))
}

/// The wording of a trap the program did not spell: a stack overflow as
/// [`vyrn_frontend::trap::STACK_EXHAUSTED`], anything else as the first line of
/// its cause, which the engine wraps in a backtrace.
pub fn host_trap(e: &wasmtime::Error) -> String {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::StackOverflow) => vyrn_frontend::trap::STACK_EXHAUSTED.to_string(),
        _ => first_line(&e.root_cause().to_string()).to_string(),
    }
}

/// Hands a stack overflow back to the module: restores the stack pointer to
/// `top`, its value before the call, and calls the module's
/// [`vyrn_codegen::wasm::STOP_EXPORT`], which flushes standard output and
/// traps [`trap::STACK_EXHAUSTED`] as a check does. Returns that call's exit, or
/// `e` for any other trap.
///
/// An overflow is the engine's own, or the shadow stack's: an out-of-bounds
/// access with the stack pointer past the end of memory, where a frame push
/// that wrapped below 0 leaves it (`vyrn_codegen::wasm`). Call this before
/// anything else restores the stack pointer.
fn settle(
    e: wasmtime::Error,
    store: &mut Store<Host>,
    inst: &wasmtime::Instance,
    top: Option<Val>,
) -> wasmtime::Error {
    let sp = inst.get_global(&mut *store, vyrn_codegen::wasm::SP_EXPORT);
    let overflow = match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::StackOverflow) => true,
        Some(wasmtime::Trap::MemoryOutOfBounds) => {
            let at = sp.and_then(|g| addressed(g.get(&mut *store)));
            let end = store.data().wasi.mem.map(|m| m.data_size(&*store));
            matches!((at, end), (Some(at), Some(end)) if at >= end)
        }
        _ => false,
    };
    if !overflow {
        return e;
    }
    let export = inst.get_func(&mut *store, vyrn_codegen::wasm::STOP_EXPORT);
    match (sp, top, export) {
        (Some(sp), Some(top), Some(f)) if sp.set(&mut *store, top).is_ok() => {
            let none = match top {
                Val::I64(_) => Val::I64(0),
                _ => Val::I32(0),
            };
            enter(&mut *store, f, &[none], &mut []).err().unwrap_or(e)
        }
        _ => wasmtime::Trap::StackOverflow.into(),
    }
}

/// The stack pointer's value, read before a call [`settle`] may need it for.
fn stack_top(store: &mut Store<Host>, inst: &wasmtime::Instance) -> Option<Val> {
    inst.get_global(&mut *store, vyrn_codegen::wasm::SP_EXPORT)
        .map(|g| g.get(&mut *store))
}

/// Compiles and runs `bytes` as a WASI command.
///
/// `Err` is a failure of this host or of the module's shape: no `_start`, or a
/// trap that is not `proc_exit`. A program that traps on its own terms
/// (`error: ..` on fd 2, then `proc_exit(1)`) is `Ok` with code 1.
pub fn run(bytes: &[u8], run: Run) -> Result<Outcome, String> {
    let clock = std::time::Instant::now();
    let fuel_log = std::env::var_os("VYRN_FUEL");
    let module = compile(
        bytes,
        fuel_log.as_ref().map_or(run.gauge(), |_| Gauge::Fuel),
    )?;
    let (mut store, inst) = open(&module, &run, None, module.crew(&run))?;
    // Instantiating charges the module's data span, so `_start`'s own fuel starts here.
    let spent = |store: &Store<Host>| u64::MAX - store.get_fuel().unwrap_or(u64::MAX);
    let instantiated = spent(&store);
    let translate = module.translate;
    let instantiate = clock.elapsed().saturating_sub(translate);
    let start = (inst.get_func(&mut store, "_start")).ok_or("the module exports no _start")?;
    let clock = std::time::Instant::now();
    let top = stack_top(&mut store, &inst);
    let ran = enter(&mut store, start, &[], &mut []).and_then(|()| settle_waits(&mut store, &inst));
    let code = match wasi::exit_code(ran.map_err(|e| settle(e, &mut store, &inst, top))) {
        Ok(code) => code,
        // A trap the program did not spell (`unreachable`, an out-of-bounds
        // access): the wording is this host's.
        Err(e) => {
            let msg = trap::line(&host_trap(&e));
            store.data_mut().wasi.write_err(msg.as_bytes());
            1
        }
    };
    let profile = module.info.profile(&inst, &mut store);
    let meter = run.meter.then(|| Meter {
        translate,
        instantiate,
        run: clock.elapsed(),
    });
    if let Some(log) = fuel_log {
        let fuel = spent(&store) - instantiated;
        log_line(
            Path::new(&log),
            &format!("{}\t{fuel}\n", run.argv.first().map_or("", |a| a.as_str())),
        )?;
    }
    let host = store.into_data();
    if let (vyrn_lower::check::Mode::Count(log), Some(profile)) =
        (vyrn_lower::check::mode(), &profile)
    {
        log_checks(log, run.argv.first().map_or("", |a| a.as_str()), profile)?;
    }
    Ok(Outcome {
        code,
        stdout: host.wasi.stdout.unwrap_or_default(),
        stderr: host.wasi.stderr.unwrap_or_default(),
        meter,
        profile,
        wakes: host.x.waits.delivered,
        jobs: host.x.crew.map_or(0, |crew| crew.done()),
        lanes: host.x.lanes.map_or(0, |lanes| lanes.ran),
    })
}

/// The store of an instance. Before its memory goes, every library is done with it.
struct Opened(Option<Store<Host>>);

impl Opened {
    fn new(store: Store<Host>) -> Self {
        Opened(Some(store))
    }

    fn close(&mut self) -> Option<Host> {
        let mut store = self.0.take()?;
        store.data_mut().x.waits.net.join_libraries();
        Some(store.into_data())
    }

    fn into_data(mut self) -> Host {
        self.close().expect("an open store")
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.close();
    }
}

impl std::ops::Deref for Opened {
    type Target = Store<Host>;
    fn deref(&self) -> &Store<Host> {
        self.0.as_ref().expect("an open store")
    }
}

impl std::ops::DerefMut for Opened {
    fn deref_mut(&mut self) -> &mut Store<Host> {
        self.0.as_mut().expect("an open store")
    }
}

impl wasmtime::AsContext for Opened {
    type Data = Host;
    fn as_context(&self) -> wasmtime::StoreContext<'_, Host> {
        (**self).as_context()
    }
}

impl wasmtime::AsContextMut for Opened {
    fn as_context_mut(&mut self) -> wasmtime::StoreContextMut<'_, Host> {
        (**self).as_context_mut()
    }
}

/// Instantiates `module` under this process's environment and working
/// directory: everything before `_start`. Separate from [`run`] because a
/// [`Resident`] instance outlives `_start`.
fn open(
    module: &Compiled,
    run: &Run,
    gen: Option<vyrn_genwasm::GenState>,
    crew: Option<Crew>,
) -> Result<(Opened, wasmtime::Instance), String> {
    let foreign = module.foreign()?;
    let policy = policy(run, module.gauge)?;
    let extra = Extra {
        checks: module.checks.clone(),
        waits: Waits::new(run),
        trapped: false,
        sampler: None,
        limiter: None,
        record: run.record.clone().map(|keep| Record {
            keep,
            ran: false,
            due: std::time::Instant::now(),
        }),
        info: module.info.clone(),
        lanes: crew.is_some().then(|| module.lanes(run)),
        crew,
        halts: None,
        outside: None,
        jumped: false,
        resident: false,
        debugged: run.debugger.is_some(),
        stops: false,
        entries: Vec::new(),
    };
    let gen = gen.unwrap_or_default();
    let (mut ticker, mut limiter) = (None, None);
    let (mut store, inst) = wasi::instantiate(
        &module.module,
        &policy,
        &run.argv,
        gen,
        extra,
        |linker| link_program(linker, module, foreign.as_ref()),
        |store| {
            if module.gauge == Gauge::Time {
                ticker = Some(sampler::arm(store, sampled));
            }
            if module.gauge == Gauge::Limit {
                store.set_epoch_deadline(1);
                store.epoch_deadline_callback(|c| match c.data().x.waits.limit {
                    Some(limit) => match limit.left() {
                        Ok(_) => Ok(wasmtime::UpdateDeadline::Continue(1)),
                        Err(why) => Err(wasmtime::Error::msg(why)),
                    },
                    None => Ok(wasmtime::UpdateDeadline::Continue(1)),
                });
                limiter = Some(Ticker::start(store.engine().clone()));
            }
            if module.gauge == Gauge::Debug {
                // Nothing stops the module before it runs.
                store.set_epoch_deadline(u64::MAX / 2);
            }
        },
    )?;
    store.data_mut().x.limiter = limiter;
    if module.gauge == Gauge::Fuel || module.info.sites.is_some() {
        let width = match wasi::wide(&module.module) {
            true => vyrn_frontend::layout::Width::W64,
            false => vyrn_frontend::layout::Width::W32,
        };
        let (at, word) = vyrn_codegen::direct::known_secret(width);
        let memory = store
            .data()
            .wasi
            .mem
            .ok_or("the module exports no memory")?;
        memory
            .write(&mut store, at, &word)
            .map_err(|e| format!("the module's memory ends before its heap: {e}"))?;
    }
    if let Some(session) = &run.debugger {
        store.set_debug_handler(session.clone());
        store.epoch_deadline_async_yield_and_update(1);
        store.set_epoch_deadline(1);
        // A request may have come before the deadline was set.
        interrupt();
    }
    store.data_mut().x.sampler = ticker.map(|t| (Sampler::new(), t));
    Ok((Opened::new(store), inst))
}

/// What a program sees of this process: its environment and working directory.
fn policy(run: &Run, gauge: Gauge) -> Result<wasi::Policy, String> {
    Ok(wasi::Policy {
        ambient: Some(std::env::current_dir().map_err(|e| format!("cwd: {e}"))?),
        capture_stdout: run.capture_stdout,
        capture_stderr: run.capture_stderr,
        // A budget nothing exhausts: the counter is read, never a stop.
        fuel: (gauge == Gauge::Fuel).then_some(u64::MAX),
        console: run.debugger.clone().map(|session| -> wasi::Console {
            Arc::new(move |stream, bytes| session.wrote(stream, bytes))
        }),
        env: run.env.clone(),
        log_opens: run.log_opens,
    })
}

/// [`link_host`] at the width of the module's addresses.
fn link_program(
    linker: &mut wasmtime::Linker<Host>,
    module: &Compiled,
    foreign: Option<&Arc<crate::foreign::Loaded>>,
) -> wasmtime::Result<()> {
    match wasi::wide(&module.module) {
        true => link_host::<i64>(linker, module, foreign),
        false => link_host::<i32>(linker, module, foreign),
    }
}

/// Every import of a program but WASI's, over the C functions `foreign` loaded.
fn link_host<A: Address>(
    linker: &mut wasmtime::Linker<Host>,
    module: &Compiled,
    foreign: Option<&Arc<crate::foreign::Loaded>>,
) -> wasmtime::Result<()> {
    // The host's waits ([`Waits`]).
    linker.func_wrap(
        vyrn_codegen::direct::WAIT_IMPORTS,
        "sleep",
        |mut c: Caller<'_, Host>, ms: i64| -> i64 { c.data_mut().x.waits.sleep(ms) },
    )?;
    // Each operation takes a packed request at an address.
    for name in HOST_OPS {
        type Start = fn(&mut Waits, Vec<u8>) -> i64;
        let start: Start = match name {
            "hostFetch" => |w, request| w.start(Net::page, request),
            "hostSocket" => |w, request| w.start(Net::socket, request),
            "hostProcess" => |w, request| w.start(Net::process, request),
            "hostTls" => |w, request| w.start(Net::tls, request),
            "hostForeign" => |w, request| w.start(Net::foreign, request),
            _ => unreachable!("this host has no operation `{name}`"),
        };
        linker.func_wrap(
            vyrn_codegen::direct::WAIT_IMPORTS,
            &host_op_import(name),
            move |mut c: Caller<'_, Host>, at: A, len: i64| -> wasmtime::Result<i64> {
                let mem = (c.data().wasi.mem).ok_or_else(|| wasmtime::Error::msg("no memory"))?;
                let request = (mem.data(&c).get(at.at()..))
                    .and_then(|d| d.get(..usize::try_from(len).ok()?))
                    .ok_or_else(|| wasmtime::Error::msg("a request outside memory"))?
                    .to_vec();
                Ok(start(&mut c.data_mut().x.waits, request))
            },
        )?;
    }
    linker.func_wrap(
        vyrn_codegen::direct::WAIT_IMPORTS,
        "cancel",
        |mut c: Caller<'_, Host>, id: i64| c.data_mut().x.waits.cancel(id),
    )?;
    linker.func_wrap(
        vyrn_codegen::direct::WAIT_IMPORTS,
        "done",
        |mut c: Caller<'_, Host>, task: i64, status: i32, result: i64| {
            let end = Ended {
                task,
                status,
                result,
            };
            c.data_mut().x.waits.ended.push(end);
        },
    )?;
    link_workers::<A>(linker)?;
    link_foreign(linker, module, foreign)?;
    // After `sweep`, a `vyrn` import is an `extern fn` the program reaches.
    // Only a browser page supplies that namespace. A terminal answers each
    // name with `trap::extern_unavailable`'s sentence on fd 2, then exit 1,
    // as the interpreter and `vyrn_codegen::toolchain::wasi_host_c` do, so a
    // reached `extern` fails the same way on every engine.
    for imp in module.module.imports() {
        if imp.module() != "vyrn" {
            continue;
        }
        let Some(ty) = imp.ty().func().cloned() else {
            continue;
        };
        let why = trap::extern_unavailable(imp.name());
        linker.func_new("vyrn", imp.name(), ty, move |mut caller, _, _| {
            Err(stop(&mut caller, &why))
        })?;
    }
    // The check oracle's import ([`vyrn_lower::check::Mode::Count`]).
    linker.func_wrap(
        "vyrn_check",
        "fail",
        |mut c: Caller<'_, Host>, id: i32| -> wasmtime::Result<()> {
            let row = c
                .data()
                .x
                .checks
                .get(id as usize)
                .map_or(String::new(), |r| r.replace('\t', " "));
            let msg = trap::line(&format!("{}: {row}", trap::PROVED_CHECK_FAILED));
            c.data_mut().wasi.write_err(msg.as_bytes());
            Err(wasi::Exit(1).into())
        },
    )?;
    Ok(())
}

thread_local! {
    /// The program that is in a library on this thread, and why a function it lent ended it.
    static LENT: std::cell::Cell<Option<(*mut std::ffi::c_void, Option<wasmtime::Error>)>> =
        const { std::cell::Cell::new(None) };
}

/// [`crate::foreign::Back`] of the program in [`LENT`].
unsafe extern "C" fn call_back(number: u64, slots: *mut u64) -> std::ffi::c_int {
    let held = LENT.take();
    if number == u64::MAX {
        // SAFETY: slot 0 holds the address of a text that ends in a NUL, and the caller is as below.
        unsafe {
            let why = std::ffi::CStr::from_ptr(*slots as usize as *const std::ffi::c_char);
            match held {
                Some((caller, None)) => {
                    drop(stop(
                        &mut *caller.cast::<Caller<'_, Host>>(),
                        &why.to_string_lossy(),
                    ));
                }
                _ => eprint!("{}", trap::line(&why.to_string_lossy())),
            }
        }
        std::process::exit(1);
    }
    let Some((caller, None)) = held else {
        return 1;
    };
    // SAFETY: the call of the library that set `LENT` is still running, and uses the caller again
    // only when the library has returned. The library passes a slot for each argument.
    let ran = unsafe {
        let c = &mut *caller.cast::<Caller<'_, Host>>();
        lent(c, number as usize, slots)
    };
    let ended = ran.err();
    let failed = ended.is_some();
    LENT.set(Some((caller, ended)));
    failed.into()
}

/// Calls the function `number` of those the program lends, with `slots`.
///
/// # Safety
///
/// `slots` holds a slot for each of its arguments, and one at least.
unsafe fn lent(c: &mut Caller<'_, Host>, number: usize, slots: *mut u64) -> wasmtime::Result<()> {
    let name = vyrn_codegen::foreign::callback_export(number);
    let f = c.get_export(&name).and_then(|e| e.into_func());
    let f = f.ok_or_else(|| wasmtime::Error::msg(format!("the module exports no {name}")))?;
    let ty = f.ty(&*c);
    let args: Vec<Val> = (ty.params().enumerate())
        .map(|(k, ty)| value(&ty, unsafe { *slots.add(k) }))
        .collect();
    let mut out = vec![Val::I64(0); ty.results().len()];
    enter(&mut *c, f, &args, &mut out)?;
    if let Some(v) = out.first() {
        unsafe { *slots = slot(v) };
    }
    Ok(())
}

/// A number of the program as a library takes it.
fn slot(v: &Val) -> u64 {
    match *v {
        Val::I32(n) => u64::from(n as u32),
        Val::I64(n) => n as u64,
        Val::F32(n) => u64::from(n),
        Val::F64(n) => n,
        _ => 0,
    }
}

/// The number of type `ty` in a slot of a library.
fn value(ty: &wasmtime::ValType, slot: u64) -> Val {
    use wasmtime::ValType;
    match ty {
        ValType::I32 => Val::I32(slot as i32),
        ValType::F32 => Val::F32(slot as u32),
        ValType::F64 => Val::F64(slot),
        _ => Val::I64(slot as i64),
    }
}

/// The imports of the C functions `module` calls, over `loaded`.
fn link_foreign(
    linker: &mut wasmtime::Linker<Host>,
    module: &Compiled,
    loaded: Option<&Arc<crate::foreign::Loaded>>,
) -> wasmtime::Result<()> {
    let Some(loaded) = loaded else { return Ok(()) };
    for imp in module.module.imports() {
        if imp.module() != vyrn_codegen::foreign::IMPORTS {
            continue;
        }
        let (Some(k), Some(ty)) = (
            (module.foreign.0.iter()).position(|r| r.import == imp.name()),
            imp.ty().func().cloned(),
        ) else {
            continue;
        };
        let loaded = loaded.clone();
        let ret = ty.results().next();
        linker.func_new(imp.module(), imp.name(), ty, move |mut c, args, out| {
            let slots: Vec<u64> = args.iter().map(slot).collect();
            c.data_mut().x.outside = Some(k);
            let mem = (c.data().wasi.mem).ok_or_else(|| wasmtime::Error::msg("no memory"))?;
            let memory = mem.data_ptr(&c);
            let caller: *mut Caller<'_, Host> = &mut c;
            let before = LENT.replace(Some((caller.cast(), None)));
            let said = loaded.call(k, memory, &slots, call_back);
            let ended = LENT.replace(before).and_then(|(_, ended)| ended);
            if let Some(ended) = ended {
                c.data_mut().x.jumped = true;
                return Err(ended);
            }
            let said = match said {
                Ok(said) => said,
                Err(why) => return Err(stop(&mut c, &why)),
            };
            if let (Some(o), Some(ty)) = (out.first_mut(), &ret) {
                *o = value(ty, said);
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// The sampler of a guest under [`Gauge::Time`].
fn sampled(host: &mut Host) -> Option<&mut Sampler> {
    Some(&mut host.x.sampler.as_mut()?.0)
}

/// The image from `at` to `end` of the module's memory.
fn imaged<A: Address>(c: &Caller<'_, Host>, at: A, end: A) -> wasmtime::Result<Image> {
    let bytes = (c.data().wasi.mem)
        .and_then(|m| m.data(c).get(at.at()..end.at()))
        .ok_or_else(|| wasmtime::Error::msg("a job outside memory"))?
        .to_vec();
    Ok(Image { at: at.at(), bytes })
}

/// The host functions of `std/parallel` over [`Extra::crew`].
fn link_workers<A: Address>(linker: &mut wasmtime::Linker<Host>) -> wasmtime::Result<()> {
    let module = vyrn_codegen::direct::PAR_IMPORTS;
    let [workers, start, join, take, turns, halt, beside, line, send, receive, hang_up] =
        vyrn_codegen::direct::PAR_HOST;
    let no_job = || wasmtime::Error::msg("no such job");
    linker.func_wrap(module, turns, run_turns::<A>)?;
    linker.func_wrap(module, halt, |mut c: Caller<'_, Host>| -> i32 {
        if let Some((halts, held)) = &mut c.data_mut().x.halts {
            halts.take();
            *held = true;
        }
        0
    })?;
    linker.func_wrap(module, workers, |c: Caller<'_, Host>| -> i32 {
        let size = c.data().x.crew.as_ref().map_or(1, Crew::size);
        i32::try_from(size).unwrap_or(i32::MAX)
    })?;
    linker.func_wrap(
        module,
        start,
        move |mut c: Caller<'_, Host>, at: A, end: A| -> wasmtime::Result<i32> {
            let job = imaged(&c, at, end)?;
            let crew = c.data_mut().x.crew.as_mut();
            Ok(crew.map_or(0, |crew| crew.start(job)))
        },
    )?;
    linker.func_wrap(
        module,
        beside,
        |c: Caller<'_, Host>, at: A, end: A| -> wasmtime::Result<i32> {
            let job = imaged(&c, at, end)?;
            Ok((c.data().x.crew.as_ref()).map_or(0, |crew| crew.beside(job)))
        },
    )?;
    linker.func_wrap(module, line, |c: Caller<'_, Host>| -> i32 {
        c.data().x.crew.as_ref().map_or(0, Crew::line)
    })?;
    linker.func_wrap(
        module,
        send,
        |c: Caller<'_, Host>, line: i32, at: A, to: A| -> wasmtime::Result<i32> {
            let image = imaged(&c, at, to)?;
            Ok((c.data().x.crew.as_ref()).map_or(0, |crew| crew.send(line, image)))
        },
    )?;
    linker.func_wrap(
        module,
        receive,
        |c: Caller<'_, Host>, line: i32, patient: i32| -> i32 {
            (c.data().x.crew.as_ref()).map_or(-1, |crew| crew.receive(line, patient != 0))
        },
    )?;
    linker.func_wrap(module, hang_up, |c: Caller<'_, Host>, line: i32| -> i32 {
        if let Some(crew) = &c.data().x.crew {
            crew.hang_up(line);
        }
        0
    })?;
    linker.func_wrap(module, join, |mut c: Caller<'_, Host>, id: i32| -> A {
        let size = (c.data_mut().x.crew.as_mut()).and_then(|crew| crew.join(id));
        A::of(size.unwrap_or(usize::MAX))
    })?;
    linker.func_wrap(
        module,
        take,
        move |mut c: Caller<'_, Host>, id: i32, at: A| -> wasmtime::Result<A> {
            let image = (c.data_mut().x.crew.as_mut())
                .and_then(|crew| crew.take(id))
                .ok_or_else(no_job)?;
            let mem = (c.data().wasi.mem).ok_or_else(no_job)?;
            mem.write(&mut c, at.at(), &image.bytes)?;
            Ok(A::of(image.at))
        },
    )?;
    Ok(())
}

/// `vyrn_par.hostTurns`: the first turns run here, and say whether the rest is worth threads.
fn run_turns<A: Address>(
    mut c: Caller<'_, Host>,
    block: A,
    n: i64,
    jobs: i64,
    room: i32,
    own: i32,
) -> wasmtime::Result<i32> {
    /// Nanoseconds of work that are worth waking a thread, and making its instance.
    const WAKE: f64 = 50_000.0;
    const HIRE: f64 = 1_000_000.0;
    /// The least time of some turns that says what others take.
    const PROBE: u128 = 2_000;
    const COPIES: i32 = 2;
    let x = &c.data().x;
    let (Some(crew), Some(lanes)) = (&x.crew, &x.lanes) else {
        return Ok(0);
    };
    let (which, hired) = (lanes.which, lanes.hired());
    let most = (crew.size() as i64).min(jobs);
    if n < 2 || most < 2 {
        return Ok(0);
    }
    // What the later turns wrote before a trap would stay in an instance that goes on.
    if which == Which::None || (x.resident && room & 1 != 0) {
        return Ok(COPIES);
    }
    let sp = (c.get_export(vyrn_codegen::wasm::SP_EXPORT))
        .and_then(|e| e.into_global())
        .and_then(|g| addressed(g.get(&mut c)));
    let turns = (c.get_export(vyrn_codegen::direct::TURNS_EXPORT))
        .and_then(|e| e.into_func())
        .and_then(|f| f.typed::<(A, i64, i64), ()>(&c).ok());
    let (Some(sp), Some(turns), Some(mem)) = (sp, turns, c.data().wasi.mem) else {
        return Ok(COPIES);
    };
    let room = (room & !1).at();
    // Half of what is left of the stack may go to the threads.
    let mut most = most.min((sp / 2 / room) as i64);
    if most < 1 {
        return Ok(COPIES);
    }
    let mut some = 0;
    if which == Which::Worth {
        let (mut rest, mut more) = (0.0, n / 1024 + 1);
        while some < n {
            more = more.min(n - some);
            let clock = std::time::Instant::now();
            turns.call(&mut c, (block, some, some + more))?;
            let took = clock.elapsed().as_nanos();
            some += more;
            rest = took as f64 * (n - some) as f64 / more as f64;
            if took >= PROBE {
                break;
            }
            more *= 4;
        }
        // A thread also fills `own` bytes, and the program adds them up.
        let threads = (rest / (WAKE + f64::from(own) / 4.0)) as i64;
        if threads < 2 || (hired == 0 && rest < HIRE) {
            turns.call(&mut c, (block, some, n))?;
            return Ok(1);
        }
        most = most.min(threads);
    }
    let task = Loop {
        base: mem.data_ptr(&c).into(),
        size: mem.data_size(&c),
        block: block.at(),
        sp,
        room,
        next: some.into(),
        end: n,
        step: (n - some) / (most * 4) + 1,
        halts: Arc::default(),
    };
    let lanes = c.data_mut().x.lanes.as_mut().expect("the lanes just read");
    match lanes.run(task, most as usize) {
        Ok(true) => Ok(1),
        Ok(false) => {
            turns.call(&mut c, (block, some, n))?;
            Ok(1)
        }
        Err(failure) => {
            c.data_mut().wasi.write_err(&failure.text);
            Err(failure.error)
        }
    }
}

/// One thread's instance of `module`, which [`Lanes`] points at the program's memory.
fn lane_hand<A: Address>(module: &Compiled) -> Option<lanes::Hand> {
    let quiet = Run {
        capture_stdout: true,
        capture_stderr: true,
        ..Run::default()
    };
    let (mut store, inst) = open(&module.aimed()?, &quiet, None, None).ok()?;
    let aim = lanes::made()?;
    let mem = store.data().wasi.mem?;
    let sp = inst.get_global(&mut store, vyrn_codegen::wasm::SP_EXPORT)?;
    let turns = (inst
        .get_typed_func::<(A, i64, i64), ()>(&mut store, vyrn_codegen::direct::TURNS_EXPORT))
    .ok()?;
    Some(Box::new(move |task, k, lo, hi| {
        aim.at(
            task.base.load(std::sync::atomic::Ordering::Relaxed),
            task.size,
        );
        store.data_mut().x.halts = Some((task.halts.clone(), false));
        let ran = (mem.grow(&mut store, 1))
            .and_then(|_| sp.set(&mut store, A::of(task.sp - k as usize * task.room).into()))
            .and_then(|()| turns.call(&mut store, (A::of(task.block), lo, hi)));
        let host = store.data_mut();
        if let Some((halts, true)) = host.x.halts.take() {
            halts.give();
        }
        ran.map_err(|error| lanes::Failure {
            text: (host.wasi.stderr.as_mut()).map_or_else(Vec::new, std::mem::take),
            error,
        })
    }))
}

/// One worker's instance of `module`, made when its first job comes and again after a trap.
fn hand(module: Arc<Compiled>) -> Hand {
    let mut held: Option<(Opened, wasmtime::Instance)> = None;
    // A trap's message is the program's to print, when it runs the job itself.
    let quiet = Run {
        capture_stdout: true,
        capture_stderr: true,
        ..Run::default()
    };
    Box::new(move |job| {
        let (mut store, inst) = match held.take() {
            Some(h) => h,
            None => open(&module, &quiet, None, None).ok()?,
        };
        let end = match wasi::wide(&module.module) {
            true => run_job::<i64>(&mut store, &inst, job),
            false => run_job::<i32>(&mut store, &inst, job),
        }
        .ok()?;
        held = Some((store, inst));
        Some(end)
    })
}

/// The life of a thread of `beside`: an instance of its own runs `job`. `Err` is what the program
/// prints for a trap.
fn stay(module: &Compiled, side: Crew, job: &Image) -> Result<(), Vec<u8>> {
    let quiet = Run {
        capture_stdout: true,
        capture_stderr: true,
        ..Run::default()
    };
    let (mut store, inst) =
        open(module, &quiet, None, Some(side)).map_err(|e| trap::line(&e).into_bytes())?;
    let top = stack_top(&mut store, &inst);
    let end = match wasi::wide(&module.module) {
        true => run_job::<i64>(&mut store, &inst, job),
        false => run_job::<i32>(&mut store, &inst, job),
    };
    let Err(e) = end else { return Ok(()) };
    if let Err(e) = wasi::exit_code(Err(settle(e, &mut store, &inst, top))) {
        let why = trap::line(&host_trap(&e));
        store.data_mut().wasi.write_err(why.as_bytes());
    }
    Err(store.into_data().wasi.stderr.unwrap_or_default())
}

/// Runs one job on a worker's instance: the image of its result.
fn run_job<A: Address>(
    store: &mut Store<Host>,
    inst: &wasmtime::Instance,
    job: &Image,
) -> wasmtime::Result<Image> {
    let [room, run, end] = vyrn_codegen::direct::PAR_EXPORTS;
    let room = inst.get_typed_func::<A, A>(&mut *store, room)?;
    let run = inst.get_typed_func::<(A, A), A>(&mut *store, run)?;
    let end = inst.get_typed_func::<(), A>(&mut *store, end)?;
    let mem = (store.data().wasi.mem).ok_or_else(|| wasmtime::Error::msg("no memory"))?;
    let at = room.call(&mut *store, A::of(job.bytes.len()))?;
    mem.write(&mut *store, at.at(), &job.bytes)?;
    let by = A::of(at.at().wrapping_sub(job.at));
    let from = run.call(&mut *store, (at, by))?.at();
    let to = end.call(&mut *store, ())?.at();
    let bytes = (mem.data(&*store).get(from..to))
        .ok_or_else(|| wasmtime::Error::msg("a result outside memory"))?
        .to_vec();
    Ok(Image { at: from, bytes })
}

/// One module, translated once and instantiable many times: `--workers N`
/// costs one Cranelift compile and N instantiations.
#[derive(Clone)]
pub struct Compiled {
    module: Module,
    gauge: Gauge,
    translate: std::time::Duration,
    checks: Arc<Vec<String>>,
    info: Arc<Info>,
    /// The functions of other languages it calls, how their libraries are built, and those once an instance opened them.
    foreign: Arc<(
        Vec<vyrn_codegen::foreign::Row>,
        Vec<vyrn_codegen::foreign::Built>,
        std::sync::OnceLock<Arc<crate::foreign::Loaded>>,
    )>,
    /// Each export that waits, by name, with its declared result kind ([`waiting_exports`]).
    waiting: Arc<vyrn_frontend::hash::QuickMap<String, String>>,
    /// Its code on the engine whose memories [`Aimed`] makes, once a thread asked for it.
    aimed: Arc<std::sync::OnceLock<Option<Module>>>,
}

impl Compiled {
    /// This module on the engine whose memories [`Aimed`] makes.
    fn aimed(&self) -> Option<Compiled> {
        static ENGINE: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
        let module = self.aimed.get_or_init(|| {
            let engine = ENGINE.get_or_init(|| {
                let mut cfg = config(Gauge::None);
                cfg.with_host_memory(Arc::new(Aimed));
                Engine::new(&cfg).expect("the engine's configuration is fixed and valid")
            });
            let code = self.module.serialize().ok()?;
            // SAFETY: the bytes are what the engine of the same configuration just wrote.
            unsafe { Module::deserialize(engine, code) }.ok()
        });
        Some(Compiled {
            module: module.clone()?,
            ..self.clone()
        })
    }

    /// The threads for the loops of one instance.
    fn lanes(&self, run: &Run) -> Lanes {
        let module = self.clone();
        Lanes::new(
            run.lanes,
            Arc::new(move || match wasi::wide(&module.module) {
                true => lane_hand::<i64>(&module),
                false => lane_hand::<i32>(&module),
            }),
        )
    }

    /// The foreign libraries it calls, compiled and loaded by the first instance.
    fn foreign(&self) -> Result<Option<Arc<crate::foreign::Loaded>>, String> {
        let (rows, libraries, loaded) = &*self.foreign;
        if rows.is_empty() {
            return Ok(None);
        }
        if let Some(l) = loaded.get() {
            return Ok(Some(l.clone()));
        }
        let l = Arc::new(crate::foreign::Loaded::open(rows, libraries)?);
        Ok(Some(loaded.get_or_init(|| l).clone()))
    }

    /// The crew for one instance of a module that starts jobs. A measured run has none, because
    /// it looks at one instance: `std/parallel` then runs each job where it is started.
    fn crew(&self, run: &Run) -> Option<Crew> {
        let par = vyrn_codegen::direct::PAR_IMPORTS;
        let measured = self.gauge != Gauge::None || self.info.sites.is_some();
        if measured || !self.module.imports().any(|i| i.module() == par) {
            return None;
        }
        let module = Arc::new(self.clone());
        Some(Crew::new(
            run.workers.unwrap_or_else(workers::count),
            run.patient,
            Arc::new({
                let module = module.clone();
                move || hand(module.clone())
            }),
            Arc::new(move |side, job| stay(&module, side, &job)),
        ))
    }
}

/// Translates `bytes` for a guest that looks at `gauge`.
pub fn compile(bytes: &[u8], gauge: Gauge) -> Result<Compiled, String> {
    let clock = std::time::Instant::now();
    let sites = custom_section(bytes, "vyrn:sites");
    let module = Module::new(engine(gauge), bytes).map_err(|e| {
        // A module the engine refuses is a compiler defect, and the bytes are
        // its only evidence (#444). The counter keeps two threads' modules apart.
        static KEPT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = KEPT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kept =
            std::env::temp_dir().join(format!("vyrn-invalid-{}-{n}.wasm", std::process::id()));
        match std::fs::write(&kept, bytes) {
            Ok(()) => format!(
                "wasm: {e:?}\n  note: the module is kept at {}",
                kept.display()
            ),
            Err(_) => format!("wasm: {e:?}"),
        }
    })?;
    let foreign = Arc::new((
        crate::foreign::rows(bytes)?,
        crate::foreign::built(bytes)?,
        Default::default(),
    ));
    let info = Arc::new(Info::read(bytes, sites.clone(), &module));
    Ok(Compiled {
        module,
        gauge,
        translate: clock.elapsed(),
        checks: Arc::new(
            sites
                .as_ref()
                .map_or_else(Vec::new, |c| c.split('\n').map(str::to_string).collect()),
        ),
        info,
        foreign,
        waiting: Arc::new(waiting_exports(bytes)),
        aimed: Arc::default(),
    })
}

/// One instance that outlives `_start`, which `vyrn serve` answers requests on.
///
/// `proc_exit` unwinds the call and not the store, so the module's state
/// survives `main`. Every door is an `export extern fn` the CLI appended, with
/// the extern String ABI: an argument is the address of a block the caller
/// allocates with `__vyrn_malloc`, an `Array<UInt8>`'s `{ len, cap }` header
/// and the UTF-8 bytes, and a returned String is the caller's to `__vyrn_free`. `web/wasi-min.js` does
/// the same marshalling.
pub struct Resident {
    store: Opened,
    inst: wasmtime::Instance,
    entry: Entry,
    info: Arc<Info>,
    waiting: Arc<vyrn_frontend::hash::QuickMap<String, String>>,
    /// The id the next call this host begins takes.
    next: i64,
    /// Each task begun and not ended, by its id, with its export's declared result kind.
    open: vyrn_frontend::hash::QuickMap<i64, String>,
    /// Each end not yet taken, in the order it came ([`Resident::ended`]).
    ends: Vec<(i64, wasmtime::Result<Option<Val>>)>,
}

/// The `{ len, cap }` header of a String's block, `Array<UInt8>`'s, before its bytes.
const STR_HDR: usize = 16;

/// Compiles `bytes`, instantiates, and runs `_start`, leaving the store open.
/// A non-zero exit code from `main` aborts the serve, as under the interpreter.
pub fn start(
    bytes: &[u8],
    run: &Run,
    gen: Option<vyrn_genwasm::GenState>,
) -> Result<(Resident, i32), String> {
    start_on(&compile(bytes, run.gauge())?, run, gen)
}

/// [`start`] on a module already translated: one worker of the pool.
pub fn start_on(
    module: &Compiled,
    run: &Run,
    gen: Option<vyrn_genwasm::GenState>,
) -> Result<(Resident, i32), String> {
    let mut r = instantiate(module, run, gen)?;
    let (store, inst) = (&mut r.store, &r.inst);
    let entry = inst
        .get_typed_func::<(), ()>(&mut *store, "_start")
        .map_err(|e| format!("_start: {e}"))?;
    let top = stack_top(store, inst);
    let ran = (entry.call(&mut *store, ())).and_then(|()| settle_waits(store, inst));
    let ran = ran.map_err(|e| settle(e, store, inst, top));
    let code = wasi::exit_code(ran).map_err(|e| host_trap(&e))?;
    Ok((r, code))
}

/// An instance of `module` whose `_start` has not run: its doors answer
/// calls that need no state `main` sets up.
pub fn instantiate(
    module: &Compiled,
    run: &Run,
    gen: Option<vyrn_genwasm::GenState>,
) -> Result<Resident, String> {
    let (mut store, inst) = open(module, run, gen, module.crew(run))?;
    store.data_mut().x.resident = true;
    let entry = Entry::of(&mut store, &inst);
    Ok(Resident {
        store,
        inst,
        entry,
        info: module.info.clone(),
        waiting: module.waiting.clone(),
        next: 1,
        open: vyrn_frontend::hash::QuickMap::default(),
        ends: Vec::new(),
    })
}

/// What a module's `main` left behind: its memory, which holds all its state, and its clocks.
/// Each worker of `--workers` starts from a copy.
pub struct Left {
    bytes: Vec<u8>,
    started: std::time::Instant,
    waits: std::time::Instant,
    now: u64,
}

/// A module's memory between two calls ([`Resident::mark`]): the statics, which start at the
/// address `from`, and the heap.
pub struct Mark {
    from: usize,
    statics: Vec<u8>,
    heap: Vec<u8>,
}

/// Where the heap starts.
const HEAP: usize = vyrn_codegen::wasm::STATICS_LIMIT as usize;

/// An instance of `module` that goes on from what `left` holds, so `_start` never runs in it.
pub fn resume(module: &Compiled, run: &Run, left: &Left) -> Result<Resident, String> {
    let mut r = instantiate(module, run, None)?;
    let store = &mut r.store;
    let mem = (store.data().wasi.mem).ok_or("the module has no memory")?;
    let more = left.bytes.len().saturating_sub(mem.data_size(&*store));
    let pages = (more as u64).div_ceil(mem.page_size(&*store));
    (mem.grow(&mut *store, pages)).map_err(|e| format!("the worker's memory: {e}"))?;
    mem.data_mut(&mut *store)[..left.bytes.len()].copy_from_slice(&left.bytes);
    let host = store.data_mut();
    host.wasi.count_from(left.started);
    (host.x.waits.start, host.x.waits.now) = (left.waits, left.now);
    Ok(r)
}

impl Resident {
    /// What the module left, or why no copy of it can go on: what the module holds that is not
    /// in its memory.
    pub fn left(&self, module: &Compiled) -> Result<Left, String> {
        let host = self.store.data();
        if host.wasi.holds_files() {
            return Err("leaves a file open".to_string());
        }
        if host.x.waits.net.sockets.holds() {
            return Err("leaves a connection open".to_string());
        }
        if let Some(k) = host.x.outside {
            let library = &module.foreign.0[k].library;
            return Err(format!("calls the library `{library}`"));
        }
        let mem = host.wasi.mem.ok_or("has no memory")?;
        Ok(Left {
            bytes: mem.data(&self.store).to_vec(),
            started: host.wasi.started(),
            waits: host.x.waits.start,
            now: host.x.waits.now,
        })
    }

    /// The memory in use between two calls: the statics and the heap. `None` if the module
    /// holds a file, a connection or a C library's state, which no copy of it puts back.
    pub fn mark(&mut self) -> Option<Mark> {
        let host = self.store.data();
        let outside = host.wasi.holds_files() || host.x.waits.net.sockets.holds();
        if outside || host.x.outside.is_some() {
            return None;
        }
        let mem = host.wasi.mem?;
        let global = |r: &mut Self, name| {
            let g = r.inst.get_global(&mut r.store, name)?;
            addressed(g.get(&mut r.store))
        };
        // The stack below its pointer holds nothing between two calls.
        let from = global(self, vyrn_codegen::wasm::SP_EXPORT)?;
        let end = global(self, vyrn_codegen::wasm::STATICS_END_EXPORT)?;
        let all = mem.data(&self.store);
        Some(Mark {
            from,
            statics: all.get(from..end)?.to_vec(),
            heap: all.get(HEAP..)?.to_vec(),
        })
    }

    /// Puts the memory back to what it was at `mark`, so the next call finds no trace of those
    /// since.
    pub fn back_to(&mut self, mark: &Mark) {
        let Some(mem) = self.store.data().wasi.mem else {
            return;
        };
        let all = mem.data_mut(&mut self.store);
        all[mark.from..][..mark.statics.len()].copy_from_slice(&mark.statics);
        let (old, new) = all[HEAP..].split_at_mut(mark.heap.len());
        old.copy_from_slice(&mark.heap);
        // Memory never shrinks. What it grew by is as new again.
        new.fill(0);
    }

    /// The first `n` counters of [`Resident::line_counts`], in its order.
    pub fn line_counters(&mut self, n: usize) -> Vec<u64> {
        let mem = self.inst.get_memory(&mut self.store, LINES_EXPORT);
        let data = mem.map_or(&[][..], |m| m.data(&self.store));
        let count = |b: &[u8]| {
            let mut word = [0; 8];
            word.copy_from_slice(b);
            u64::from_le_bytes(word)
        };
        data.chunks_exact(8).take(n).map(count).collect()
    }

    /// Takes what the comparisons kept since the last call
    /// ([`vyrn_codegen::wasm::Module::keep_compared`]): the memory from byte `from` on, `len`
    /// bytes, which is as new again.
    pub fn take_compared(&mut self, from: usize, len: usize) -> Vec<u8> {
        let mem = self.inst.get_memory(&mut self.store, LINES_EXPORT);
        let data = mem.map_or(&mut [][..], |m| m.data_mut(&mut self.store));
        let Some(kept) = data.get_mut(from..from + len) else {
            return Vec::new();
        };
        let out = kept.to_vec();
        kept.fill(0);
        out
    }

    /// What the calls so far measured ([`Outcome::profile`]).
    pub fn profile(&mut self) -> Option<Profile> {
        self.info.so_far(&self.inst, &mut self.store)
    }

    /// How often each line of `rows`, the module's [`vyrn_codegen::wasm::LINES_SECTION`], ran: per function its
    /// name, then a line and its count. A function comes once for each instance of it.
    pub fn line_counts(&mut self, rows: &str) -> Vec<(String, Vec<(u32, u64)>)> {
        let mut counts = self.line_counters(usize::MAX).into_iter();
        let row = |row: &str| {
            let mut fields = row.split('\t');
            let name = fields.next().unwrap_or_default().to_string();
            let line = |l: &str| (l.parse().unwrap_or(0), counts.next().unwrap_or(0));
            (name, fields.map(line).collect())
        };
        rows.lines().map(row).collect()
    }

    /// One call of `f` into the instance ([`guarded`]), and each end the module
    /// reported during it. The tasks a trap left ready run before this returns.
    fn enter(
        &mut self,
        f: Func,
        args: &[Val],
        out: &mut [Val],
    ) -> Result<(), (wasmtime::Error, i64)> {
        let ran = guarded(&mut self.store, &self.inst, self.entry, f, args, out);
        // What `vyrn_wait.done` reported during the call.
        let ended = std::mem::take(&mut self.store.data_mut().x.waits.ended);
        for Ended {
            task,
            status,
            result,
        } in ended
        {
            let end = match (self.open.remove(&task), status) {
                (Some(kind), 0) => Ok(result_word(&kind, result)),
                (Some(_), _) => Err(wasmtime::Error::msg("the task was cancelled")),
                (None, _) => Err(wasmtime::Error::msg("a task this host never began ended")),
            };
            self.ends.push((task, end));
        }
        if ran.is_err() {
            if let Some(wake) = self.inst.get_func(&mut self.store, WAKE) {
                self.wake(wake, &Wake::default().args(0));
            }
        }
        ran
    }

    /// Begins a call of export `door` with `args` under a new id, which it
    /// returns. An export that waits takes the id first and starts a task,
    /// which may end in this call or later; any other call ends now. Each end
    /// goes to [`Resident::ended`].
    pub fn begin(&mut self, door: &str, args: &[Val]) -> Result<i64, String> {
        let f = (self.inst)
            .get_func(&mut self.store, door)
            .ok_or_else(|| format!("{door}: no such export"))?;
        let id = self.next;
        self.next += 1;
        self.store.data_mut().x.waits.begin();
        let kind = self.waiting.get(door).cloned();
        let waits = kind.is_some();
        let args: Vec<Val> = (waits.then_some(Val::I64(id)).into_iter())
            .chain(args.iter().cloned())
            .collect();
        let mut out = vec![Val::I32(0); f.ty(&self.store).results().len()];
        if let Some(kind) = kind {
            self.open.insert(id, kind);
        }
        match self.enter(f, &args, &mut out) {
            Ok(()) if !waits => self.ends.push((id, Ok(out.first().cloned()))),
            Ok(()) => {}
            Err((e, _)) => {
                self.open.remove(&id);
                self.ends.push((id, Err(e)));
            }
        }
        Ok(id)
    }

    /// Delivers the next completion [`Waits::fire`] yields, waiting for it if
    /// it is not due; false when none is pending or a bell rang. A trap ends the
    /// task that trapped.
    pub fn wake_next(&mut self) -> Result<bool, String> {
        let Next::Wake(w) = next_wake(&mut self.store, &self.inst).map_err(|e| e.to_string())?
        else {
            return Ok(false);
        };
        let wake = (self.inst)
            .get_func(&mut self.store, WAKE)
            .ok_or_else(|| format!("{WAKE}: no such export"))?;
        let payload = match &w.reply {
            Some(reply) if w.status == 0 => self.alloc(reply)?,
            _ => 0,
        };
        self.wake(wake, &w.args(payload));
        Ok(true)
    }

    /// One wake; a trap ends the task it came in.
    fn wake(&mut self, wake: Func, args: &[Val]) {
        if let Err((e, host)) = self.enter(wake, args, &mut [Val::I32(0)]) {
            self.open.remove(&host);
            self.ends.push((host, Err(e)));
        }
    }

    /// The command that runs this instance answers for its server.
    pub fn host(&mut self, hosted: crate::sockets::Hosted) {
        self.store.data_mut().x.waits.net.sockets.hosted = Some(hosted);
    }

    /// A bell that ends [`Resident::wake_next`]'s wait, from any thread.
    pub fn bell(&self) -> crate::ops::Bell {
        self.store.data().x.waits.net.bell()
    }

    /// A newer build replaces this instance ([`crate::sockets::Sockets::replaced`]).
    pub fn replaced(&mut self) {
        self.store.data_mut().x.waits.net.sockets.replaced();
    }

    /// Each end since the last call, in the order it came: the id
    /// [`Resident::begin`] gave the call, and its result at the wasm type of the
    /// declared result, or the trap or cancellation that ended it. A trap no
    /// task this host began owns ends under id 0.
    pub fn ended(&mut self) -> Vec<(i64, wasmtime::Result<Option<Val>>)> {
        std::mem::take(&mut self.ends)
    }

    /// Calls export `name` with `args` and returns its result once it ended:
    /// an export that waits has every completion delivered first, each waited
    /// out. The outer error is a missing export or a call that never ended, the
    /// inner one a trap or a cancelled task.
    fn call(&mut self, name: &str, args: &[Val]) -> Result<wasmtime::Result<Option<Val>>, String> {
        let id = self.begin(name, args)?;
        if self.open.contains_key(&id) {
            while self.wake_next()? {}
        }
        let at = (self.ends.iter().position(|e| e.0 == id))
            .ok_or_else(|| format!("`{name}` never ended"))?;
        Ok(self.ends.remove(at).1)
    }

    /// Takes what the guest wrote to standard error since the last drain. A
    /// trap inside a door writes its `error: ..` line there before it exits.
    pub fn drain_err(&mut self) -> String {
        match &mut self.store.data_mut().wasi.stderr {
            Some(buf) => String::from_utf8_lossy(&std::mem::take(buf)).into_owned(),
            None => String::new(),
        }
    }

    /// Writes `bytes` into guest memory as a String: header, then bytes. Returns
    /// the String's address, its block's.
    fn alloc(&mut self, bytes: &[u8]) -> Result<usize, String> {
        let size = (STR_HDR + bytes.len()) as i64;
        let base = self
            .call("__vyrn_malloc", &[Val::I64(size)])?
            .map_err(|e| format!("__vyrn_malloc: {e}"))?
            .and_then(addressed)
            .ok_or("__vyrn_malloc: no address")?;
        let mem = self
            .store
            .data()
            .wasi
            .mem
            .expect("memory is set before _start");
        place_string(mem.data_mut(&mut self.store), base, bytes)
            .ok_or_else(|| "the guest's memory is too small for the String".to_string())
    }

    /// Frees a String argument, its block.
    fn release(&mut self, ptr: usize) -> Result<(), String> {
        let at = address(&self.store, ptr);
        self.call("__vyrn_free", &[at])?
            .map(|_| ())
            .map_err(|e| format!("__vyrn_free: {e}"))
    }

    /// [`Resident::bytes`] as text.
    pub fn text(&mut self, ptr: Val) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.bytes(ptr)?).into_owned())
    }

    /// Reads a returned `String` or `Array<UInt8>`, its length from its
    /// header, then frees it: the result is the caller's. Address 0 is the
    /// empty array.
    pub fn bytes(&mut self, ptr: Val) -> Result<Vec<u8>, String> {
        let ptr = addressed(ptr).ok_or("the result is no address")?;
        if ptr == 0 {
            return Ok(Vec::new());
        }
        let mem = self
            .store
            .data()
            .wasi
            .mem
            .expect("memory is set before _start");
        let data = mem.data(&self.store);
        let at = ptr;
        let bytes = (data.get(at..at + 8))
            .and_then(|n| usize::try_from(u64::from_le_bytes(n.try_into().ok()?)).ok())
            .and_then(|n| data.get(at + STR_HDR..at + STR_HDR + n))
            .ok_or_else(|| "a returned String lies outside memory".to_string())?;
        let out = bytes.to_vec();
        self.release(ptr)?;
        Ok(out)
    }

    /// The message for a trap out of a door: the guest's own `error: ..` line
    /// when it wrote one before `proc_exit`, else this host's wording.
    pub fn trapped(&mut self, door: &str, e: wasmtime::Error) -> String {
        match trap::split(&self.drain_err()).1 {
            Some(msg) => msg.to_string(),
            None => format!("{door}: {}", host_trap(&e)),
        }
    }

    /// Passes a door its `String` or `Array<UInt8>` arguments and calls it for
    /// its effect.
    pub fn tell(&mut self, door: &str, args: &[&[u8]]) -> Result<(), String> {
        let mut ptrs = Vec::with_capacity(args.len());
        for a in args {
            ptrs.push(self.alloc(a)?);
        }
        let vals: Vec<Val> = ptrs.iter().map(|p| address(&self.store, *p)).collect();
        let out = self.call(door, &vals)?;
        // The caller owns a String argument, so it is freed even after a trap.
        for p in ptrs {
            let _ = self.release(p);
        }
        out.map(|_| ()).map_err(|e| self.trapped(door, e))
    }

    /// Whether a call so far trapped, so that heap blocks it held stay allocated.
    pub fn has_trapped(&self) -> bool {
        self.store.data().x.trapped
    }

    /// Each file the guest opened under [`Run::log_opens`], and whether to write.
    pub fn opened(&mut self) -> Vec<(std::path::PathBuf, bool)> {
        (self.store.data_mut().wasi.opened.as_mut()).map_or_else(Vec::new, std::mem::take)
    }

    /// Ends each later call that takes longer than `most` in real time, a wait for a reply
    /// included; `None` ends none. The run needs [`Run::limited`].
    pub fn limit(&mut self, most: Option<std::time::Duration>) {
        self.store.data_mut().x.waits.limit = most.map(|of| Limit {
            until: std::time::Instant::now() + of,
            of,
        });
    }

    /// Calls a nullary door and returns what the guest wrote to standard error
    /// before its last `error: ..` line, and that line if it refused. A test
    /// body's output passes through whether the body passed or failed.
    pub fn call_body(&mut self, door: &str) -> (String, Option<String>) {
        let outcome = match self.call(door, &[]) {
            Err(e) => {
                // The call ended and its task waits on: nothing wakes it.
                self.store.data_mut().x.waits.abandon();
                Err(e)
            }
            Ok(r) => match wasi::exit_code(r.map(|_| ())) {
                Ok(0) => Ok(()),
                Ok(code) => Err(format!("exit {code}")),
                Err(e) => Err(host_trap(&e)),
            },
        };
        let said = self.drain_err();
        let Err(host) = outcome else {
            return (said, None);
        };
        let (out, msg) = trap::split(&said);
        (out.to_string(), Some(msg.map_or(host, str::to_string)))
    }

    /// Calls door `door`, which answers nothing, with `args`.
    pub fn order(&mut self, door: &str, args: &[i64]) -> Result<(), String> {
        let args: Vec<Val> = args.iter().map(|a| Val::I64(*a)).collect();
        match self.call(door, &args)? {
            Ok(_) => Ok(()),
            Err(e) => Err(self.trapped(door, e)),
        }
    }

    /// Takes what the guest wrote to standard output since the last drain, where
    /// [`Run::capture_stdout`] keeps it.
    pub fn drain_out(&mut self) -> Vec<u8> {
        (self.store.data_mut().wasi.stdout.as_mut()).map_or(Vec::new(), std::mem::take)
    }

    /// Calls door `door` with `args` for its one result; a trap is the
    /// error, with the guest's message.
    pub fn ask(&mut self, door: &str, args: &[Val]) -> Result<Val, String> {
        match self.call(door, args)? {
            Ok(Some(v)) => Ok(v),
            Ok(None) => Err(format!("{door}: no result")),
            Err(e) => Err(self.trapped(door, e)),
        }
    }

    pub fn ask_bool(&mut self, door: &str) -> Result<bool, String> {
        let v = (self.ask(door, &[])?.i32()).ok_or_else(|| format!("{door}: not a Bool"))?;
        Ok(v != 0)
    }

    /// A door that answers an `Int64`, called with `args`.
    pub fn ask_int(&mut self, door: &str, args: &[i64]) -> Result<i64, String> {
        let args: Vec<Val> = args.iter().map(|a| Val::I64(*a)).collect();
        (self.ask(door, &args)?.i64()).ok_or_else(|| format!("{door}: not an Int64"))
    }

    /// A door that answers a `String`, called with `args`.
    pub fn ask_text(&mut self, door: &str, args: &[i64]) -> Result<String, String> {
        let args: Vec<Val> = args.iter().map(|a| Val::I64(*a)).collect();
        let p = self.ask(door, &args)?;
        self.text(p)
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

/// The text of the custom section `name`, `None` for a module without one.
pub fn custom_section(bytes: &[u8], name: &str) -> Option<String> {
    section(bytes, name).map(|b| String::from_utf8_lossy(b).into_owned())
}

/// A uleb128 at `at`, which it moves past.
fn leb(b: &[u8], at: &mut usize) -> usize {
    let (mut v, mut shift) = (0usize, 0);
    while let Some(&x) = b.get(*at) {
        *at += 1;
        v |= usize::from(x & 0x7f) << shift;
        shift += 7;
        if x & 0x80 == 0 {
            break;
        }
    }
    v
}

/// How many functions `bytes` imports, and where the body of each of its own begins. It
/// trusts the bytes as [`section`] does.
pub fn bodies(bytes: &[u8]) -> (u32, Vec<u32>) {
    let (mut imports, mut out) = (0, Vec::new());
    let mut at = 8;
    while at < bytes.len() {
        let id = bytes[at];
        at += 1;
        let size = leb(bytes, &mut at);
        let end = at + size;
        match id {
            IMPORTS => {
                for _ in 0..leb(bytes, &mut at) {
                    for _name in 0..2 {
                        at += leb(bytes, &mut at);
                    }
                    debug_assert_eq!(bytes[at], 0, "every import is a function");
                    at += 1;
                    leb(bytes, &mut at);
                    imports += 1;
                }
            }
            CODE => {
                for _ in 0..leb(bytes, &mut at) {
                    let size = leb(bytes, &mut at);
                    out.push(at as u32);
                    at += size;
                }
            }
            _ => {}
        }
        at = end;
    }
    (imports, out)
}

/// The sections [`bodies`] reads, by id.
const IMPORTS: u8 = 2;
const CODE: u8 = 10;

/// The payload of the custom section `name`. The walk trusts the bytes: the caller passes a
/// module the engine validated or the compiler wrote.
fn section<'b>(bytes: &'b [u8], name: &str) -> Option<&'b [u8]> {
    let mut at = 8;
    while at < bytes.len() {
        let id = bytes[at];
        at += 1;
        let size = leb(bytes, &mut at);
        let end = at + size;
        if id == 0 {
            let mut p = at;
            let n = leb(bytes, &mut p);
            if bytes.get(p..p + n) == Some(name.as_bytes()) {
                return bytes.get(p + n..end);
            }
        }
        at = end;
    }
    None
}

/// Each export the `vyrn:exports` section (`vyrn_codegen::direct::abi_section`) flags as
/// waiting, by name, with its declared result kind. Empty for a module without the section.
fn waiting_exports(bytes: &[u8]) -> vyrn_frontend::hash::QuickMap<String, String> {
    let mut out = vyrn_frontend::hash::QuickMap::default();
    let Some(b) = section(bytes, "vyrn:exports") else {
        return out;
    };
    let mut at = 1;
    let text = |at: &mut usize| {
        let n = leb(b, at);
        let s = String::from_utf8_lossy(b.get(*at..*at + n).unwrap_or_default()).into_owned();
        *at += n;
        s
    };
    for _ in 0..leb(b, &mut at) {
        let name = text(&mut at);
        let ret = text(&mut at);
        for _ in 0..leb(b, &mut at) {
            text(&mut at);
        }
        if b.get(at) == Some(&1) {
            out.insert(name, ret);
        }
        at += 1;
    }
    out
}

/// A task's result word, as `vyrn_wait.done` delivers it, at the wasm type of the declared
/// result `kind`: an `i32` kind is the low half, a float its bits, `unit` none.
fn result_word(kind: &str, word: i64) -> Option<Val> {
    match kind {
        "unit" => None,
        "i64" | "u64" => Some(Val::I64(word)),
        "f64" => Some(Val::F64(word as u64)),
        "f32" => Some(Val::F32(word as u32)),
        _ => Some(Val::I32(word as i32)),
    }
}

/// The fact of a run that only its exit counts.
const AT_EXIT: &str = "live blocks at exit";

/// What a module says about itself to a profile, empty for a build that carries none of it.
#[derive(Default)]
struct Info {
    /// The `vyrn:sites` section: the counter table's address, then a row per site.
    sites: Option<String>,
    /// The function names by index, in a module that names its functions.
    names: vyrn_frontend::hash::QuickMap<u32, String>,
    /// The `vyrn:lines` section: per function, where each line's code begins.
    lines: vyrn_frontend::hash::QuickMap<u32, Vec<(usize, u32)>>,
}

impl Info {
    fn read(bytes: &[u8], sites: Option<String>, module: &Module) -> Info {
        let lines = custom_section(bytes, "vyrn:lines");
        if sites.is_none() && lines.is_none() {
            return Info::default();
        }
        let named = |f: wasmtime::ModuleFunction| Some((f.index.as_u32(), f.name?));
        let row = |row: &str| {
            let mut fields = row.split('\t');
            let func = fields.next()?.parse().ok()?;
            let mark = |m: &str| {
                let (at, line) = m.split_once(' ')?;
                Some((at.parse().ok()?, line.parse().ok()?))
            };
            Some((func, fields.filter_map(mark).collect()))
        };
        Info {
            sites,
            names: module.functions().filter_map(named).collect(),
            lines: lines
                .iter()
                .flat_map(|l| l.lines())
                .filter_map(row)
                .collect(),
        }
    }

    /// The function at `index`. The caller knows the program, so it adds where the function is
    /// declared.
    fn func(&self, index: u32) -> Function {
        let name = match index {
            sampler::HOST => "(host)",
            _ => self.names.get(&index).map_or("?", String::as_str),
        };
        Function {
            name: name.to_string(),
            file: None,
            line: 0,
        }
    }

    /// The source line of the code at `offset` in function `func`'s body; 0 before the first
    /// line, where the function is entered.
    fn line(&self, func: u32, offset: usize) -> u32 {
        let Some(marks) = self.lines.get(&func) else {
            return 0;
        };
        let after = marks.partition_point(|m| m.0 <= offset);
        after.checked_sub(1).map_or(0, |k| marks[k].1)
    }

    /// What the guest measured: the samples of a sampled store, else the counters the profile
    /// instrument left in its memory. `None` when it has neither.
    fn profile(&self, inst: &wasmtime::Instance, store: &mut Store<Host>) -> Option<Profile> {
        match &store.data().x.sampler {
            Some((s, _)) => Some(self.sampled(&s.samples)),
            None => self.counted(self.sites.as_ref()?, inst, store),
        }
    }

    /// [`Info::profile`] of a module that runs on after `main`, so what `main`'s exit counted is
    /// left out.
    fn so_far(&self, inst: &wasmtime::Instance, store: &mut Store<Host>) -> Option<Profile> {
        let mut out = self.profile(inst, store)?;
        out.run.retain(|fact| fact.0 != AT_EXIT);
        Some(out)
    }

    fn sampled(&self, samples: &sampler::Samples) -> Profile {
        let mut out = Profile::new(&["time"]);
        for p in &samples.paths {
            let func = out.func(self.func(p.func));
            out.nodes.push(Node {
                func,
                caller: p.caller,
                own: vec![p.nanos],
            });
        }
        let mut lines = std::collections::BTreeMap::new();
        for (&(func, offset), nanos) in &samples.at {
            *lines.entry((func, self.line(func, offset))).or_default() += nanos;
        }
        for ((func, line), nanos) in lines {
            let func = out.func(self.func(func));
            out.lines.push(Line {
                func,
                line,
                what: String::new(),
                text: String::new(),
                own: vec![nanos],
            });
        }
        out.run = vec![("samples".to_string(), samples.taken)];
        out
    }

    /// Reads the site table the module's `vyrn:sites` text places, and the call tree of a build
    /// that has one; an oracle build has none. `None` when a counter lies outside memory.
    fn counted(
        &self,
        sites: &str,
        inst: &wasmtime::Instance,
        store: &mut Store<Host>,
    ) -> Option<Profile> {
        const SITE: [&str; 4] = ["blocks", "bytes", "freed", "live"];
        let mut out = Profile::new(&["operations", "calls", "blocks", "bytes", "freed", "live"]);
        let place = |out: &Profile, names: &[&str], counts: &[u64]| {
            let mut own = vec![0; out.metrics.len()];
            for (name, v) in names.iter().zip(counts) {
                own[out.metric(name)?] = *v;
            }
            Some(own)
        };
        if let Some(tree) = inst.get_memory(&mut *store, paths::MEMORY_EXPORT) {
            let edges = paths::edges(tree.data(&*store));
            // The node of each edge. An edge back to a function above adds its calls there.
            let mut nodes: Vec<usize> = Vec::with_capacity(edges.len());
            for (k, e) in edges.iter().enumerate() {
                let own = place(&out, paths::COUNTERS, &e.counts)?;
                if e.target != k {
                    let k = nodes[e.target];
                    (out.nodes[k].own.iter_mut().zip(own)).for_each(|(a, b)| *a += b);
                    nodes.push(k);
                    continue;
                }
                let func = out.func(self.func(e.func));
                nodes.push(out.nodes.len());
                out.nodes.push(Node {
                    func,
                    caller: e.up.map(|up| nodes[edges[up].target]),
                    own,
                });
            }
        }
        let mut lines = sites.split('\n');
        let table: usize = lines.next()?.parse().ok()?;
        let mem = inst.get_memory(&mut *store, "memory")?;
        let data = mem.data(&*store);
        let word = |at: usize, n: usize| -> Option<u64> {
            let b = data.get(at..at + n)?;
            Some(b.iter().rev().fold(0, |v, &x| v << 8 | u64::from(x)))
        };
        for (k, row) in std::iter::once("\t0\t").chain(lines).enumerate() {
            let mut f = row.splitn(3, '\t');
            let (func, line, what) = (f.next()?, f.next()?.parse().ok()?, f.next()?);
            let at = table + 16 + 32 * k;
            let counts = [
                word(at, 8)?,
                word(at + 8, 8)?,
                word(at + 16, 8)?,
                word(at + 24, 8)?,
            ];
            let own = place(&out, &SITE, &counts)?;
            let func = out.func(Function {
                name: func.to_string(),
                file: None,
                line: 0,
            });
            out.lines.push(Line {
                func,
                line,
                what: what.to_string(),
                text: String::new(),
                own,
            });
        }
        out.run = vec![
            ("peak live bytes".to_string(), word(table, 4)?),
            (AT_EXIT.to_string(), word(table + 4, 4)?),
        ];
        Some(out)
    }
}

/// Appends each check row's count to `log`: the program, then the row, tab-separated.
fn log_checks(log: &Path, program: &str, profile: &Profile) -> Result<(), String> {
    let mut out = String::new();
    let runs = profile.metric("blocks").unwrap_or(0);
    // Site 0 is before any check.
    for l in profile.lines.iter().skip(1) {
        let function = &profile.funcs[l.func].name;
        let (line, label, n) = (l.line, &l.what, l.own[runs]);
        out.push_str(&format!("{program}\t{function}\t{line}\t{label}\t{n}\n"));
    }
    if out.is_empty() {
        return Ok(());
    }
    log_line(log, &out)
}

/// Appends `text` to the file `log`.
fn log_line(log: &Path, text: &str) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", log.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_module_is_kept_and_named() {
        let bad = b"\0asm\x01\0\0\0\x01";
        let Err(e) = compile(bad, Gauge::None) else {
            panic!("a truncated section compiled");
        };
        let kept = e
            .split("kept at ")
            .nth(1)
            .expect("the error names the file");
        assert_eq!(std::fs::read(kept).expect("the file is there"), bad);
        let _ = std::fs::remove_file(kept);
    }

    #[test]
    fn two_refused_modules_are_kept_apart() {
        let kept = |bad: &[u8]| {
            let e = compile(bad, Gauge::None)
                .err()
                .expect("a truncated module compiled");
            e.split("kept at ")
                .nth(1)
                .expect("the error names the file")
                .to_string()
        };
        let (a, b) = (b"\0asm\x01\0\0\0\x01", b"\0asm\x01\0\0\0\x02");
        let (at_a, at_b) = (kept(a), kept(b));
        assert_eq!(std::fs::read(&at_a).unwrap(), a);
        assert_eq!(std::fs::read(&at_b).unwrap(), b);
        let _ = (std::fs::remove_file(at_a), std::fs::remove_file(at_b));
    }

    /// A program with module state and an exported door.
    const PROBE: &str = r#"let mut hits = 0

export extern fn bump() -> Int64 {
    hits = hits + 1
    return hits
}

fn main() -> Int64 {
    hits = 100
    return 0
}
"#;

    // A compiled program calls `std/runtime`, which the loader injects from
    // the std root; this library target has no driver to find it on disk, so
    // the needed files are embedded.
    fn probe_bytes() -> Vec<u8> {
        let files = vyrn_frontend::loader::MapResolver(
            [
                (
                    "std/runtime.vyrn".to_string(),
                    include_str!("../../../std/runtime.vyrn").to_string(),
                ),
                (
                    "std/runtime/memory.vyrn".to_string(),
                    include_str!("../../../std/runtime/memory.vyrn").to_string(),
                ),
                (
                    "std/runtime/address.vyrn".to_string(),
                    include_str!("../../../std/runtime/address.vyrn").to_string(),
                ),
                (
                    "std/text.vyrn".to_string(),
                    include_str!("../../../std/text.vyrn").to_string(),
                ),
                (
                    "std/numbers.vyrn".to_string(),
                    include_str!("../../../std/numbers.vyrn").to_string(),
                ),
                (
                    "std/encoding.vyrn".to_string(),
                    include_str!("../../../std/encoding.vyrn").to_string(),
                ),
                (
                    "std/hash.vyrn".to_string(),
                    include_str!("../../../std/hash.vyrn").to_string(),
                ),
                (
                    "std/assert.vyrn".to_string(),
                    include_str!("../../../std/assert.vyrn").to_string(),
                ),
                (
                    "std/io.vyrn".to_string(),
                    include_str!("../../../std/io.vyrn").to_string(),
                ),
            ]
            .into_iter()
            .collect(),
        );
        let opts = vyrn_frontend::loader::LoadOptions {
            std_root: Some("std".into()),
            expansions: vyrn_frontend::project::Expansions::shared(),
            ..Default::default()
        };
        let mut program =
            vyrn_lower::load(PROBE, "probe.vyrn", &opts, &files, None).expect("the probe loads");
        let diags = vyrn_lower::check_and_synthesize(&mut program, None);
        assert!(diags.is_empty(), "the probe checks: {diags:?}");
        let world = vyrn_lower::analyze(&program);
        vyrn_codegen::direct::compile(&program, world, &vyrn_codegen::direct::no_translator)
            .expect("the probe compiles")
    }

    fn quiet() -> Run {
        Run {
            argv: vec!["probe.vyrn".to_string()],
            capture_stdout: true,
            capture_stderr: true,
            ..Run::default()
        }
    }

    /// Prints the resident and fresh per-answer costs with `--nocapture`; asserts
    /// only the order, because other worktrees' gates share the machine.
    #[test]
    fn a_resident_answer_is_cheaper_than_a_fresh_instance() {
        let bytes = probe_bytes();
        let run = quiet();
        let (mut store, inst) = open(
            &compile(&bytes, Gauge::None).expect("compile"),
            &run,
            None,
            None,
        )
        .expect("open");
        let start = inst
            .get_typed_func::<(), ()>(&mut store, "_start")
            .expect("_start");
        let _ = start.call(&mut store, ());
        let bump = inst.get_typed_func::<(), i64>(&mut store, "bump").unwrap();
        let n = 1000;
        let clock = std::time::Instant::now();
        for _ in 0..n {
            bump.call(&mut store, ()).expect("resident call");
        }
        let resident = clock.elapsed() / n;

        let m = 20;
        let clock = std::time::Instant::now();
        for _ in 0..m {
            let (mut s, i) = open(
                &compile(&bytes, Gauge::None).expect("compile"),
                &run,
                None,
                None,
            )
            .expect("open");
            let start = i.get_typed_func::<(), ()>(&mut s, "_start").unwrap();
            let _ = start.call(&mut s, ());
            i.get_typed_func::<(), i64>(&mut s, "bump")
                .unwrap()
                .call(&mut s, ())
                .expect("fresh call");
        }
        let fresh = clock.elapsed() / m;
        eprintln!("resident {resident:?} per answer, fresh {fresh:?} per answer");
        assert!(resident < fresh, "resident {resident:?}, fresh {fresh:?}");
    }
}
