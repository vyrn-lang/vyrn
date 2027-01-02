//! The operations a module starts at the embedded engine's host and the event
//! loop that waits for them ([`Net`]). One that waits for a socket is parked,
//! and one that blocks runs on a thread of its own and posts its packed reply
//! ([`crate::wire`]) to the event loop, which wakes the module with it
//! ([`crate::wasmrun`]). A cancelled operation is aborted and never posted.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::poll::{poll, For, Waker, Watch};
use crate::sockets::{Act, Sockets, Step, Undo, Wait};
use crate::tls::{Clients, Sessions};
use vyrn_genwasm::wasi::Reach;

/// The operations in flight and the channel their threads' replies come back on.
pub struct Net {
    post: Post,
    rx: mpsc::Receiver<(i64, Vec<u8>)>,
    /// Each operation in flight by its id, which counts up, so in start order:
    /// what reaches its thread, for one that has a thread.
    flying: BTreeMap<i64, Option<Arc<Abort>>>,
    todo: Arc<Mutex<Todo>>,
    /// The operations that wait for a socket. Row `k + 1` of `watched` is what
    /// the operation at `k` waits for; row 0 is the waker's.
    parked: Vec<Parked>,
    watched: Vec<Watch>,
    /// The replies not yet delivered, in arrival order.
    held: VecDeque<(i64, Vec<u8>, Undo)>,
    /// How many more replies are delivered before the sockets are looked at.
    turns: usize,
    /// Whether a [`Bell`] rang since [`Net::rang`] was last asked.
    rung: bool,
    /// Whether the module is locked into a folder, and starts no program.
    locked: bool,
    /// The sockets the module holds.
    pub sockets: Sockets,
    tls: Clients,
    /// The TLS sessions the module holds.
    sessions: Sessions,
    /// How many foreign libraries work, which may use the module's memory, and what says
    /// that one ended.
    libraries: Arc<(Mutex<usize>, Condvar)>,
}

/// An operation that waits for its socket, or until a time.
struct Parked {
    id: i64,
    until: Option<Instant>,
    act: Act,
}

/// Where a thread posts a reply. It wakes an event loop that polls.
#[derive(Clone)]
pub struct Post {
    tx: mpsc::Sender<(i64, Vec<u8>)>,
    waker: Arc<Waker>,
}

impl Post {
    /// The operation ids that no operation takes: a bell's ring, and word that
    /// connections were given back to a door.
    const RING: i64 = 0;
    const BACK: i64 = -1;

    fn send(&self, id: i64, reply: Vec<u8>) {
        if self.tx.send((id, reply)).is_ok() {
            self.waker.wake();
        }
    }

    /// Connections came back to a door ([`crate::sockets::Door`]): the event
    /// loop tries the operations that wait for one again.
    pub fn back(&self) {
        self.send(Post::BACK, Vec::new());
    }
}

/// What unblocks an operation's thread.
type Stop = Box<dyn Fn() + Send>;

/// What a cancellation reaches of an operation's thread: the flag it reads
/// before it posts, and what unblocks it.
#[derive(Default)]
pub struct Abort {
    cancelled: AtomicBool,
    /// Whether it blocked after that, so what it answers is not its end.
    stopped: AtomicBool,
    stop: Mutex<Option<Stop>>,
}

impl Abort {
    /// Whether the operation was cancelled.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// The operation blocks until `stop` runs: a cancellation, one that came
    /// already included, runs it.
    pub fn blocks(&self, stop: Stop) {
        let mut held = vyrn_frontend::session::locked(&self.stop);
        if self.cancelled() {
            self.stopped.store(true, Ordering::SeqCst);
            stop();
        }
        *held = Some(stop);
    }

    /// The operation blocks no more: once this returns, no cancellation runs what
    /// [`Abort::blocks`] was given.
    pub fn runs(&self) {
        *vyrn_frontend::session::locked(&self.stop) = None;
    }
}

/// Wakes an event loop that waits in [`Net::next`], from any thread.
#[derive(Clone)]
pub struct Bell(Post);

impl Bell {
    pub fn ring(&self) {
        self.0.send(Post::RING, Vec::new());
    }
}

/// An operation that blocks, to run on a thread of its own.
pub type Job = Box<dyn FnOnce(&Abort) -> Vec<u8> + Send>;

/// The work of one library, which [`Net::join_libraries`] waits for. A panic ends it too.
struct Works(Arc<(Mutex<usize>, Condvar)>);

impl Drop for Works {
    fn drop(&mut self) {
        *vyrn_frontend::session::locked(&self.0 .0) -= 1;
        self.0 .1.notify_all();
    }
}

/// The operations that block and that no thread took yet, and how many threads will look
/// for one: a thread ends only where it finds none.
#[derive(Default)]
struct Todo {
    jobs: VecDeque<(i64, Arc<Abort>, Job)>,
    threads: usize,
}

impl Net {
    /// How many replies are delivered, beside those the last look at the sockets
    /// found, before the next one while more replies are there: operations that
    /// never wait hold up none that do.
    const TURNS: usize = 16;

    /// No request in flight; `test_roots` are trusted beside `webpki-root-certs`, and `reach`
    /// says which files the module reaches.
    pub fn new(test_roots: Vec<Vec<u8>>, reach: Reach) -> Self {
        let (tx, rx) = mpsc::channel();
        let post = Post {
            tx,
            waker: Arc::default(),
        };
        Net {
            locked: reach.is_locked(),
            sockets: Sockets::new(post.clone(), reach),
            post,
            rx,
            flying: BTreeMap::new(),
            todo: Arc::default(),
            parked: Vec::new(),
            watched: Vec::new(),
            held: VecDeque::new(),
            turns: 0,
            rung: false,
            tls: Clients::new(test_roots),
            sessions: Sessions::default(),
            libraries: Arc::default(),
        }
    }

    /// Answers a page's request as operation `id`: no browser is here to send it.
    pub fn page(&mut self, id: i64, _: Vec<u8>) {
        let mut reply = Vec::new();
        crate::wire::push(&mut reply, b"unreachable");
        self.begin(id, Step::Done(reply, Undo::Nothing));
    }

    /// Starts the packed `request` for a child process or a stop signal as operation `id`.
    pub fn process(&mut self, id: i64, request: Vec<u8>) {
        self.begin(id, crate::process::start(request, self.locked));
    }

    /// Starts the packed `request` on the module's sockets as operation `id`.
    pub fn socket(&mut self, id: i64, request: Vec<u8>) {
        let step = self.sockets.start(&request);
        self.begin(id, step);
        if let Some(conn) = self.sockets.woken.take() {
            self.again(|p| p.act.of() == Some(conn));
        }
    }

    /// Answers the packed `request` on the module's TLS sessions as operation `id`.
    pub fn tls(&mut self, id: i64, request: Vec<u8>) {
        let (reply, session) = self.sessions.call(&mut self.tls, &request);
        self.begin(id, Step::Done(reply, Undo::Tls(session)));
    }

    /// Waits for the work of a foreign library that `request` names as operation `id`.
    pub fn foreign(&mut self, id: i64, request: Vec<u8>) {
        *vyrn_frontend::session::locked(&self.libraries.0) += 1;
        let works = Works(Arc::clone(&self.libraries));
        self.run(
            id,
            Box::new(move |_| {
                let _works = works;
                crate::foreign::wait(&request);
                Vec::new()
            }),
        );
    }

    /// Operation `id` began and came to `step`.
    fn begin(&mut self, id: i64, step: Step) {
        match step {
            Step::Runs(job) => self.run(id, job),
            step => {
                self.flying.insert(id, None);
                self.step(id, step);
            }
        }
    }

    /// What operation `id`, which has no thread, came to.
    fn step(&mut self, id: i64, step: Step) {
        match step {
            Step::Done(reply, undo) => self.held.push_back((id, reply, undo)),
            Step::Waits(Wait { on, until, act }) => {
                if self.watched.is_empty() {
                    match self.post.waker.fd() {
                        Ok(fd) => self.watched.push(Watch::new(fd, For::Input)),
                        Err(e) => {
                            self.sockets.cancelled(&act);
                            let reply = crate::sockets::failed(&e);
                            return self.held.push_back((id, reply, Undo::Nothing));
                        }
                    }
                }
                self.watched.push(match on {
                    Some((fd, what)) => Watch::new(fd, what),
                    None => self.watched[0].never(),
                });
                self.parked.push(Parked { id, until, act });
            }
            Step::Runs(_) => unreachable!("only a start runs on a thread"),
        }
    }

    /// Tries each parked operation that `due` names again.
    fn again(&mut self, due: impl Fn(&Parked) -> bool) {
        for k in (0..self.parked.len()).rev() {
            if due(&self.parked[k]) {
                self.retry(k);
            }
        }
    }

    /// Tries the parked operation at `k` again. The last one takes its place.
    fn retry(&mut self, k: usize) {
        let Parked { id, act, .. } = self.unpark(k);
        let step = self.sockets.go(act);
        self.step(id, step);
    }

    fn unpark(&mut self, k: usize) -> Parked {
        self.watched.swap_remove(k + 1);
        self.parked.swap_remove(k)
    }

    /// Waits until no library works for the module. Nothing can stop one, so its work ends before
    /// the module's memory does.
    pub fn join_libraries(&mut self) {
        let (working, ended) = &*self.libraries;
        let mut n = vyrn_frontend::session::locked(working);
        while *n > 0 {
            n = ended.wait(n).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Runs `job` as operation `id` on a new thread, or on the next one that is free where
    /// the system gives no more.
    fn run(&mut self, id: i64, job: Job) {
        let abort = Arc::new(Abort::default());
        self.flying.insert(id, Some(Arc::clone(&abort)));
        {
            let mut all = vyrn_frontend::session::locked(&self.todo);
            all.jobs.push_back((id, abort, job));
            all.threads += 1;
        }
        let (post, todo) = (self.post.clone(), Arc::clone(&self.todo));
        let work = move || loop {
            let next = {
                let mut all = vyrn_frontend::session::locked(&todo);
                let next = all.jobs.pop_front();
                if next.is_none() {
                    all.threads -= 1;
                }
                next
            };
            let Some((id, abort, job)) = next else { return };
            let reply = job(&abort);
            if !abort.cancelled() {
                post.send(id, reply);
            }
        };
        if let Err(e) = std::thread::Builder::new().spawn(work) {
            let mut all = vyrn_frontend::session::locked(&self.todo);
            all.threads -= 1;
            if all.threads == 0 {
                let alone = all.jobs.pop_back();
                drop(all);
                if let Some((id, abort, job)) = alone {
                    self.threadless(id, &abort, job, &e);
                }
            }
        }
    }

    /// The system gives the program no thread at all, so `job` runs here, and the program waits
    /// for it. One that ends only when it is stopped, as a command or the wait for a signal may,
    /// is stopped and failed.
    fn threadless(&mut self, id: i64, abort: &Abort, job: Job, e: &std::io::Error) {
        abort.cancelled.store(true, Ordering::SeqCst);
        let mut reply = job(abort);
        if abort.stopped.load(Ordering::SeqCst) {
            reply = crate::sockets::reply(&[b"failed", format!("no thread: {e}").as_bytes()]);
        }
        self.flying.insert(id, None);
        self.held.push_back((id, reply, Undo::Nothing));
    }

    /// Whether an operation waits for a socket.
    pub fn sockets_wait(&self) -> bool {
        !self.parked.is_empty()
    }

    /// A bell that wakes [`Net::next`].
    pub fn bell(&self) -> Bell {
        Bell(self.post.clone())
    }

    /// Whether a bell rang since the last call.
    pub fn rang(&mut self) -> bool {
        std::mem::take(&mut self.rung)
    }

    /// Aborts operation `id`: its reply is never posted. What came for it already
    /// goes to the next operation that asks for it.
    pub fn cancel(&mut self, id: i64) {
        match self.flying.remove(&id) {
            None => {}
            Some(Some(abort)) => {
                abort.cancelled.store(true, Ordering::SeqCst);
                if let Some(stop) = vyrn_frontend::session::locked(&abort.stop).as_ref() {
                    stop();
                }
            }
            Some(None) => {
                if let Some(k) = self.parked.iter().rposition(|p| p.id == id) {
                    let p = self.unpark(k);
                    self.sockets.cancelled(&p.act);
                }
            }
        }
        let done = self.held.iter().position(|h| h.0 == id);
        if let Some((_, reply, undo)) = done.and_then(|k| self.held.remove(k)) {
            if let Undo::Tls(n) = undo {
                self.sessions.undo(&reply, n);
            } else if let Some(n) = self.sockets.undo(reply, undo) {
                self.again(|p| p.act.of() == Some(n));
            }
        }
    }

    /// Takes in what came on the channel.
    fn gather(&mut self) {
        while let Ok(got) = self.rx.try_recv() {
            self.took(got);
        }
    }

    fn took(&mut self, (id, reply): (i64, Vec<u8>)) {
        match id {
            Post::RING => self.rung = true,
            Post::BACK => self.again(|p| matches!(p.act, Act::Accept(..))),
            // A cancellation may have come after the thread looked.
            _ if self.flying.contains_key(&id) => self.held.push_back((id, reply, Undo::Nothing)),
            _ => {}
        }
    }

    /// Waits at most `left` for a post or a socket, and takes in what came.
    fn wait(&mut self, left: Option<Duration>) {
        if self.parked.is_empty() {
            let got = match left {
                Some(left) => self.rx.recv_timeout(left).ok(),
                None => self.rx.recv().ok(),
            };
            if let Some(got) = got {
                self.took(got);
            }
            return;
        }
        self.turns = self.held.len() + Net::TURNS;
        let now = Instant::now();
        // A write that ended made the next one on its connection due.
        for conn in std::mem::take(&mut self.sockets.turns) {
            for p in &mut self.parked {
                if matches!(p.act, Act::Write { conn: c, .. } if c == conn) {
                    p.until = Some(now);
                }
            }
        }
        let until = self.parked.iter().filter_map(|p| p.until).min();
        let due = until.map(|t| t.saturating_duration_since(now));
        let left = left.into_iter().chain(due).min();
        self.post.waker.arm();
        // A post from before the waker was armed sent it nothing.
        match self.rx.try_recv() {
            Ok(got) => {
                self.post.waker.disarm();
                return self.took(got);
            }
            Err(_) => poll(&mut self.watched, left),
        }
        self.post.waker.disarm();
        let now = Instant::now();
        for k in (0..self.parked.len()).rev() {
            if self.watched[k + 1].came() || self.parked[k].until.is_some_and(|t| t <= now) {
                self.retry(k);
            }
        }
        self.turns = self.held.len() + Net::TURNS;
    }

    /// The next reply, waited for at most `left`, or until one comes when
    /// `left` is `None`; `None` when the time ran out, nothing is in flight or a
    /// bell rang. A bell comes before every reply: what rang it may end the
    /// module that would take one.
    /// `first` waits for the earliest request in start order alone, the
    /// virtual clock's rule.
    pub fn next(&mut self, left: Option<Duration>, first: bool) -> Option<(i64, Vec<u8>)> {
        let until = left.filter(|_| !first).map(|d| Instant::now() + d);
        let mut last = false;
        loop {
            self.gather();
            if self.turns == 0 && !self.parked.is_empty() {
                self.wait(Some(Duration::ZERO));
            }
            if self.rung {
                return None;
            }
            let at = match first {
                true => {
                    let (id, _) = self.flying.first_key_value()?;
                    self.held.iter().position(|h| h.0 == *id)
                }
                false => (!self.held.is_empty()).then_some(0),
            };
            if let Some(got) = at.and_then(|at| self.held.remove(at)) {
                self.flying.remove(&got.0);
                self.turns = self.turns.saturating_sub(1);
                return Some((got.0, got.1));
            }
            if self.flying.is_empty() || last {
                return None;
            }
            let left = until.map(|t| t.saturating_duration_since(Instant::now()));
            last = left.is_some_and(|d| d.is_zero());
            self.wait(left);
        }
    }
}

impl Drop for Net {
    /// Aborts every request in flight: an instance that ends, as a `vyrn dev` rebuild ends
    /// the one it replaces, leaves no connection open.
    fn drop(&mut self) {
        while let Some((&id, _)) = self.flying.first_key_value() {
            self.cancel(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bell_comes_before_a_reply_that_waits() {
        let mut net = Net::new(Vec::new(), Reach::default());
        net.run(1, Box::new(|_| b"one".to_vec()));
        while net.held.is_empty() {
            net.gather();
            std::thread::yield_now();
        }
        net.bell().ring();
        assert_eq!(net.next(None, false), None);
        assert!(net.rang());
        assert_eq!(net.next(None, false), Some((1, b"one".to_vec())));
    }
}
