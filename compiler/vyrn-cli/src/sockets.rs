//! The module's sockets for the embedded engine: the operations it starts
//! through `vyrn_wait.socket`, which `std/sockets` packs ([`crate::wire`]). This host
//! moves bytes; a protocol is the module's. `vyrn-codegen`'s `wasi_socket.c` does
//! the same for a native binary.
//!
//! An operation is its name and its arguments. A socket is a number; an address
//! is a host as digits and a port, or a path and no port for a Unix socket. A
//! reply is `ok` and the answer, or `error`, a word for the program and the
//! system's sentence.
//!
//! No socket blocks. An operation runs as far as it can ([`Sockets::go`]); where
//! it has to wait it says for what ([`Wait`]), and the event loop
//! ([`crate::ops::Net`]) runs it again when that came. So a read may wait while
//! a write on the same connection does.

use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vyrn_frontend::hash::QuickMap;

use socket2::{Domain, SockAddr, Socket, Type};
use vyrn_frontend::session::locked;
use vyrn_genwasm::wasi::Reach;

use crate::ops::{Job, Post};
use crate::poll::{fd, Fd, For};

/// A port that a command listens on, and the connections an instance gave back.
/// Instances that share it each take the next one when they are free.
pub struct Door {
    port: u16,
    listener: Socket,
    back: Mutex<VecDeque<(Socket, SockAddr)>>,
    /// The event loops that take from it.
    loops: Mutex<Vec<Post>>,
}

impl Door {
    pub fn open(listener: TcpListener) -> std::io::Result<Arc<Door>> {
        listener.set_nonblocking(true)?;
        Ok(Arc::new(Door {
            port: listener.local_addr()?.port(),
            listener: listener.into(),
            back: Mutex::default(),
            loops: Mutex::default(),
        }))
    }

    /// The port, which the system chose where the program asked for 0.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Puts back connections an instance took and did not read, in the order
    /// they came, before the ones that wait.
    fn give_back(&self, taken: Vec<(Socket, SockAddr)>) {
        let mut back = locked(&self.back);
        for s in taken.into_iter().rev() {
            back.push_front(s);
        }
        drop(back);
        for l in locked(&self.loops).iter() {
            l.back();
        }
    }

    fn next(&self) -> std::io::Result<(Socket, SockAddr)> {
        let back = locked(&self.back).pop_front();
        back.map_or_else(|| self.listener.accept(), Ok)
    }
}

/// What a host that answers some requests itself does with a `GET` or `HEAD`
/// of a path.
pub enum Front {
    /// The module answers.
    Pass,
    /// The host keeps the connection.
    Taken,
    /// This status, content type and body.
    Answer(u16, &'static str, Vec<u8>),
}

/// Answers a request of a method and a path on its connection, or passes it on.
pub type Fronts = dyn Fn(&TcpStream, &str, &str) -> Front + Send + Sync;

/// A command that hosts a server: it listened before the module ran, says so
/// itself, and may answer for the module.
#[derive(Clone)]
pub struct Hosted {
    pub door: Arc<Door>,
    /// `vyrn dev`'s: what it appends to each HTML page, and its own answers.
    pub dev: Option<(String, Arc<Fronts>)>,
}

/// A connection the module holds.
struct Stream {
    socket: Socket,
    peer: SockAddr,
    /// The door it came through.
    door: Option<Arc<Door>>,
    request: Request,
    /// The bytes that a read brought which was cancelled before its reply came.
    back: Vec<u8>,
    /// The writes that wait, in start order: the first goes on, so the bytes of
    /// two never mix.
    writes: VecDeque<u64>,
    /// How long a write may move no byte, `None` for ever.
    patience: Option<Duration>,
    /// Whether the module takes no more input of it.
    last: bool,
}

/// How far the module is with a request on a connection it answers.
enum Request {
    /// It read nothing yet, so another instance may take the connection.
    Unread,
    /// It waits for a request's first bytes.
    Awaited,
    /// It read these first and wrote nothing since.
    Read(Vec<u8>),
    /// It began to answer, or the connection carries no requests.
    Answered,
}

/// What a number of the module's stands for.
enum Handle {
    Stream(Stream),
    Listener(Listener),
    Datagrams(UdpSocket),
}

/// What takes connections.
struct Listener {
    from: From,
    /// The replies of the accepts that were cancelled before their reply came: the
    /// next accept answers one.
    back: VecDeque<Vec<u8>>,
}

/// Where a listener's connections come from.
enum From {
    /// A port or a path of the module's own, and the file that goes with it.
    Own(Socket, Option<PathBuf>),
    Door(Arc<Door>),
}

/// What to do with the reply of an operation that was cancelled when it was done,
/// so that no byte and no connection is lost.
pub enum Undo {
    Nothing,
    /// The bytes go back to this connection. The flag says that they began a request.
    Read(u64, bool),
    /// The next accept of this listener takes the reply.
    Accept(u64),
    /// Nobody knows the new socket's number, so it closes.
    Open(u64),
    /// The bytes go back to this TLS session ([`crate::tls`]).
    Tls(u64),
}

/// What follows a write that is out.
pub enum After {
    Nothing,
    /// The other side has this time to answer the bytes: an exchange goes on as a read.
    Answer(Duration),
    /// No more bytes.
    End,
}

/// An operation that began: what it still has to do.
pub enum Act {
    Connect(Socket, SockAddr),
    /// A listener, and the connection's `patience`.
    Accept(u64, Option<Duration>),
    Read {
        conn: u64,
        most: usize,
        /// Whether what comes begins a request, which the module says.
        request: bool,
        /// When `late` answers it, if nothing came.
        end: Option<Instant>,
    },
    Write {
        conn: u64,
        bytes: Vec<u8>,
        sent: usize,
        /// Its place in the connection's `writes`, 0 before it waited.
        ticket: u64,
        /// When it ends if no byte moved.
        end: Option<Instant>,
        then: After,
    },
    Receive(u64),
    /// Reads a closed connection to its end: a client that still sends, such as
    /// a body that was refused, reads the answer before it sees the end. The
    /// system resets a connection closed with bytes unread.
    /// `began` once it waited: a silence then ends it.
    Linger {
        socket: Socket,
        end: Instant,
        began: bool,
    },
    /// Answers this after the pause.
    Answer(Vec<u8>),
}

impl Act {
    /// The number it is on.
    pub fn of(&self) -> Option<u64> {
        match self {
            Act::Accept(n, _) | Act::Receive(n) => Some(*n),
            Act::Read { conn, .. } | Act::Write { conn, .. } => Some(*conn),
            Act::Connect(..) | Act::Linger { .. } | Act::Answer(_) => None,
        }
    }
}

/// An operation that waits, for its socket or until a time.
pub struct Wait {
    pub on: Option<(Fd, For)>,
    pub until: Option<Instant>,
    pub act: Act,
}

/// What an operation came to.
pub enum Step {
    Done(Vec<u8>, Undo),
    Waits(Wait),
    /// The system has no way to ask without blocking.
    Runs(Job),
}

/// How long a closed connection is read on, and how long without a byte.
const LINGER: Duration = Duration::from_secs(2);
const SILENCE: Duration = Duration::from_millis(500);
/// How long an operation waits where the system can say no time: out of
/// descriptors, or a Unix socket's queue is full.
const PAUSE: Duration = Duration::from_millis(10);
/// How many pieces of 4 KiB a closed connection reads before the others get their
/// turn: a client that sends faster than that ends no such loop.
const GULPS: usize = 16;
/// The most bytes one send takes. Windows takes all it is given while there is any
/// room, and a write then shows nothing of how the other side reads.
const PIECE: usize = if cfg!(windows) { 1 << 16 } else { usize::MAX };
/// The most bytes one read answers, and the largest datagram.
const MOST: usize = 1 << 20;
const DATAGRAM: usize = 1 << 16;

/// One module's sockets.
pub struct Sockets {
    pub hosted: Option<Hosted>,
    /// The number whose waiting operations are due: a close ended it, or the module
    /// takes no more input of it.
    pub woken: Option<u64>,
    /// The connections whose next write is due, since the one before it ended.
    pub turns: Vec<u64>,
    post: Post,
    /// Where a path of a Unix socket may lie.
    reach: Reach,
    next: u64,
    tickets: u64,
    open: QuickMap<u64, Handle>,
    listened: bool,
    requests: u64,
    /// Whether a newer build replaced the module, which then takes none.
    replaced: bool,
    buffer: Vec<u8>,
}

/// The reply of these fields.
pub fn reply(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        crate::wire::push(&mut out, f);
    }
    out
}

fn ok() -> Vec<u8> {
    reply(&[b"ok"])
}

pub fn refusal(word: &str, why: &str) -> Vec<u8> {
    reply(&[b"error", word.as_bytes(), why.as_bytes()])
}

/// `e` as a reply: the word `std/sockets` reads, and the sentence.
pub fn failed(e: &Error) -> Vec<u8> {
    let word = match e.kind() {
        // A path with no socket behind it has no server either.
        ErrorKind::ConnectionRefused | ErrorKind::NotFound => "refused",
        ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted
        | ErrorKind::BrokenPipe
        | ErrorKind::NotConnected => "closed",
        ErrorKind::AddrInUse => "inUse",
        ErrorKind::PermissionDenied => "denied",
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::TimedOut => {
            "unreachable"
        }
        _ => "other",
    };
    let why = e.to_string();
    refusal(word, why.split(" (os error").next().unwrap_or(&why))
}

fn closed() -> Vec<u8> {
    refusal("closed", "the socket is closed")
}

/// The address of `host` as digits and `port`.
fn internet(host: &str, port: &str) -> Result<SocketAddr, Vec<u8>> {
    let written = match host.contains(':') {
        true => format!("[{host}]:{port}"),
        false => format!("{host}:{port}"),
    };
    let none = |_| refusal("other", &format!("`{host}` port `{port}` is no address"));
    written.parse().map_err(none)
}

/// The address that a host and a port name, or a path and no port.
fn address(reach: &Reach, host: &str, port: &str) -> Result<SockAddr, Vec<u8>> {
    match port {
        // Linux listens at these too, where no file says who may connect.
        "" if host.is_empty() || host.contains('\0') => {
            let why = "a socket's path is not empty, short and without NUL";
            Err(refusal("other", why))
        }
        "" if reach.path(host, true).is_err() => {
            let why = "the socket's path leaves the folder this program is locked into";
            Err(refusal("other", why))
        }
        "" => SockAddr::unix(host).map_err(|e| failed(&e)),
        _ => internet(host, port).map(SockAddr::from),
    }
}

/// `a` as its host and its port. The two are empty for a Unix socket's.
fn named(a: Option<SocketAddr>) -> [String; 2] {
    match a {
        None => [String::new(), String::new()],
        Some(SocketAddr::V6(a)) if a.scope_id() != 0 => {
            [format!("{}%{}", a.ip(), a.scope_id()), a.port().to_string()]
        }
        Some(a) => [a.ip().to_canonical().to_string(), a.port().to_string()],
    }
}

/// Whether the call would have had to wait. An interrupted one is tried again.
fn waits(e: &Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

impl Step {
    /// It is done, and a cancellation loses nothing.
    pub fn done(reply: Vec<u8>) -> Step {
        Step::Done(reply, Undo::Nothing)
    }
}

/// The number that the reply of an accept gives.
fn opened(r: &[u8]) -> u64 {
    let n = crate::wire::fields(r).and_then(|f| std::str::from_utf8(f.get(1)?).ok()?.parse().ok());
    n.unwrap_or(0)
}

impl Sockets {
    pub fn new(post: Post, reach: Reach) -> Sockets {
        Sockets {
            reach,
            hosted: None,
            woken: None,
            turns: Vec::new(),
            post,
            next: 0,
            tickets: 0,
            open: QuickMap::default(),
            listened: false,
            requests: 0,
            replaced: false,
            buffer: Vec::new(),
        }
    }

    /// Whether the module listens or has a connection open.
    pub fn holds(&self) -> bool {
        self.listened || !self.open.is_empty()
    }

    /// Whether the module listens: a trap then ends one task, not the program.
    pub fn listening(&self) -> bool {
        self.listened
    }

    /// How many requests came: the module says which reads begin one.
    pub fn requests(&self) -> u64 {
        self.requests
    }

    fn hold(&mut self, h: Handle) -> String {
        self.next += 1;
        self.open.insert(self.next, h);
        self.next.to_string()
    }

    /// Starts the operation that `packed` names.
    pub fn start(&mut self, packed: &[u8]) -> Step {
        let f = crate::wire::fields(packed).unwrap_or_default();
        let text = |k: usize| String::from_utf8_lossy(f.get(k).copied().unwrap_or_default());
        let n: u64 = text(1).parse().unwrap_or(0);
        let done = |r: Result<Vec<u8>, Vec<u8>>| Step::done(r.unwrap_or_else(|e| e));
        match &*text(0) {
            "lookup" => {
                let host = text(1).into_owned();
                match host.parse::<std::net::IpAddr>() {
                    Ok(ip) => {
                        let [host, _] = named(Some(SocketAddr::new(ip, 0)));
                        Step::done(reply(&[b"ok", host.as_bytes()]))
                    }
                    Err(_) => Step::Runs(Box::new(move |_| lookup(&host))),
                }
            }
            "connect" => {
                let (host, port) = (text(1), text(2));
                let socket = address(&self.reach, &host, &port).and_then(|a| {
                    let s = Socket::new(a.domain(), Type::STREAM, None);
                    let s = s.and_then(|s| s.set_nonblocking(true).map(|()| s));
                    Ok((s.map_err(|e| failed(&e))?, a))
                });
                match socket {
                    Ok((s, a)) => self.go(Act::Connect(s, a)),
                    Err(e) => Step::done(e),
                }
            }
            "listen" => self.opens(|s| s.listen(&text(1), &text(2))),
            "door" => Step::done(self.door()),
            "bind" => self.opens(|s| s.bind(&text(1), &text(2))),
            "accept" => {
                let patience = text(2).parse().ok().map(Duration::from_millis);
                self.go(Act::Accept(n, patience))
            }
            "read" => self.go(Act::Read {
                conn: n,
                most: text(2).parse().unwrap_or(MOST).clamp(1, MOST),
                request: &*text(3) == "request",
                end: None,
            }),
            "answer" => {
                if !text(3).is_empty() {
                    eprintln!("{}", text(3));
                }
                self.go(Act::Write {
                    conn: n,
                    bytes: f.get(4).copied().unwrap_or_default().to_vec(),
                    sent: 0,
                    ticket: 0,
                    end: None,
                    then: After::Answer(Duration::from_millis(text(2).parse().unwrap_or(0))),
                })
            }
            "enough" => done(match self.open.get_mut(&n) {
                Some(Handle::Stream(s)) => {
                    s.last = true;
                    self.woken = Some(n);
                    Ok(ok())
                }
                _ => Err(closed()),
            }),
            "write" => self.go(Act::Write {
                conn: n,
                bytes: f.get(2).copied().unwrap_or_default().to_vec(),
                sent: 0,
                ticket: 0,
                end: None,
                then: After::Nothing,
            }),
            "receive" => self.go(Act::Receive(n)),
            "send" => done(match self.open.get(&n) {
                Some(Handle::Datagrams(s)) => {
                    let bytes = f.get(4).copied().unwrap_or_default();
                    internet(&text(2), &text(3)).and_then(|to| match s.send_to(bytes, to) {
                        // A full queue drops a datagram, as the network may.
                        Err(e) if !waits(&e) => Err(failed(&e)),
                        _ => Ok(ok()),
                    })
                }
                _ => Err(closed()),
            }),
            // Once the writes that wait are out.
            "finish" => self.go(Act::Write {
                conn: n,
                bytes: Vec::new(),
                sent: 0,
                ticket: 0,
                end: None,
                then: After::End,
            }),
            "close" => self.close(n),
            "front" => Step::done(self.front(n, &text(2), &text(3))),
            what => Step::done(refusal("other", &format!("no operation `{what}`"))),
        }
    }

    /// Runs `act` as far as it can without waiting.
    pub fn go(&mut self, act: Act) -> Step {
        let wait = |on: Fd, what, act| {
            Step::Waits(Wait {
                on: Some((on, what)),
                until: None,
                act,
            })
        };
        let pause = |act| {
            Step::Waits(Wait {
                on: None,
                until: Some(Instant::now() + PAUSE),
                act,
            })
        };
        match act {
            Act::Connect(s, a) => {
                // A connect that failed says so here; asking again says whether
                // one that began is done.
                if let Ok(Some(e)) = s.take_error() {
                    return Step::done(failed(&e));
                }
                match s.connect(&a) {
                    Err(e) if unix_queue_full(&e, &a) => pause(Act::Connect(s, a)),
                    Err(e) if connecting(&e) => wait(fd(&s), For::Room, Act::Connect(s, a)),
                    Err(e) if !connected(&e) => Step::done(failed(&e)),
                    _ if to_itself(&s) => Step::done(refusal("refused", "nothing listens there")),
                    _ => {
                        let _ = s.set_tcp_nodelay(true);
                        let id = self.hold(Handle::Stream(Stream {
                            socket: s,
                            peer: a,
                            door: None,
                            request: Request::Answered,
                            back: Vec::new(),
                            writes: VecDeque::new(),
                            patience: None,
                            last: false,
                        }));
                        Step::Done(reply(&[b"ok", id.as_bytes()]), Undo::Open(self.next))
                    }
                }
            }
            Act::Accept(n, patience) => {
                let l = match self.open.get_mut(&n) {
                    Some(Handle::Listener(l)) if !self.replaced => l,
                    _ => return Step::done(closed()),
                };
                if let Some(back) = l.back.pop_front() {
                    return Step::Done(back, Undo::Accept(n));
                }
                let (came, on, door) = match &l.from {
                    From::Own(s, _) => (s.accept(), fd(s), None),
                    From::Door(d) => (d.next(), fd(&d.listener), Some(Arc::clone(d))),
                };
                let (s, peer) = match came {
                    Ok(came) => came,
                    // The client left already.
                    Err(e) if waits(&e) || e.kind() == ErrorKind::ConnectionAborted => {
                        return wait(on, For::Input, Act::Accept(n, patience))
                    }
                    Err(e) => return pause(Act::Answer(failed(&e))),
                };
                let _ = s.set_tcp_nodelay(true);
                if let Err(e) = s.set_nonblocking(true) {
                    return Step::done(failed(&e));
                }
                let [host, port] = named(peer.as_socket());
                let id = self.hold(Handle::Stream(Stream {
                    socket: s,
                    peer,
                    door,
                    request: Request::Unread,
                    back: Vec::new(),
                    writes: VecDeque::new(),
                    patience,
                    last: false,
                }));
                let r = reply(&[b"ok", id.as_bytes(), host.as_bytes(), port.as_bytes()]);
                Step::Done(r, Undo::Accept(n))
            }
            Act::Read {
                conn,
                most,
                request,
                end,
            } => {
                let Some(Handle::Stream(s)) = self.open.get_mut(&conn) else {
                    return Step::done(closed());
                };
                if request {
                    s.request = Request::Awaited;
                }
                if s.last {
                    return Step::done(reply(&[b"ok", b""]));
                }
                if self.buffer.len() < most {
                    self.buffer.resize(most, 0);
                }
                let act = Act::Read {
                    conn,
                    most,
                    request,
                    end,
                };
                let got = match s.back.len() {
                    0 => (&s.socket).read(&mut self.buffer[..most]),
                    k => (&s.back[..k.min(most)]).read(&mut self.buffer),
                };
                match got {
                    Ok(k) => {
                        let got = &self.buffer[..k];
                        s.back.drain(..k.min(s.back.len()));
                        if request && k > 0 {
                            s.request = Request::Read(got.to_vec());
                            self.requests += 1;
                        }
                        Step::Done(reply(&[b"ok", got]), Undo::Read(conn, request))
                    }
                    Err(e) if waits(&e) && end.is_some_and(|t| t <= Instant::now()) => {
                        Step::done(reply(&[b"late"]))
                    }
                    Err(e) if waits(&e) => Step::Waits(Wait {
                        on: Some((fd(&s.socket), For::Input)),
                        until: end,
                        act,
                    }),
                    Err(e) => Step::done(failed(&e)),
                }
            }
            Act::Write {
                conn,
                bytes,
                mut sent,
                mut ticket,
                mut end,
                then,
            } => {
                let Some(Handle::Stream(s)) = self.open.get_mut(&conn) else {
                    return Step::done(closed());
                };
                if !bytes.is_empty() {
                    s.request = Request::Answered;
                }
                let first = s.writes.front().is_none_or(|t| *t == ticket);
                let mut said = first.then(ok);
                let before = sent;
                while said.is_some() && sent < bytes.len() {
                    let to = bytes.len().min(sent.saturating_add(PIECE));
                    match (&s.socket).write(&bytes[sent..to]) {
                        Ok(k) => sent += k,
                        Err(e) if waits(&e) => said = None,
                        Err(e) => {
                            said = Some(failed(&e));
                            break;
                        }
                    }
                }
                if let (None, true, Some(limit)) = (&said, first, s.patience) {
                    let now = Instant::now();
                    let due = end.filter(|_| sent == before).unwrap_or(now + limit);
                    if due <= now {
                        said = Some(refusal("closed", "the other side takes no more bytes"));
                    }
                    end = Some(due);
                }
                if let Some(said) = said {
                    s.writes.retain(|t| *t != ticket);
                    if !s.writes.is_empty() {
                        self.turns.push(conn);
                    }
                    return match then {
                        After::Answer(limit) if sent == bytes.len() => self.go(Act::Read {
                            conn,
                            most: MOST,
                            request: true,
                            end: Some(Instant::now() + limit),
                        }),
                        After::End => Step::done(match s.socket.shutdown(Shutdown::Write) {
                            Ok(()) => said,
                            Err(e) => failed(&e),
                        }),
                        _ => Step::done(said),
                    };
                }
                if ticket == 0 {
                    self.tickets += 1;
                    ticket = self.tickets;
                    s.writes.push_back(ticket);
                }
                // Only the first watches the socket: another would be woken for room
                // it may not use, and the poll of macOS tells one of two that
                // watch for the same.
                Step::Waits(Wait {
                    on: first.then(|| (fd(&s.socket), For::Room)),
                    until: end,
                    act: Act::Write {
                        conn,
                        bytes,
                        sent,
                        ticket,
                        end,
                        then,
                    },
                })
            }
            Act::Receive(n) => {
                let Some(Handle::Datagrams(s)) = self.open.get(&n) else {
                    return Step::done(closed());
                };
                if self.buffer.len() < DATAGRAM {
                    self.buffer.resize(DATAGRAM, 0);
                }
                loop {
                    match s.recv_from(&mut self.buffer) {
                        Ok((k, from)) => {
                            let [host, port] = named(Some(from));
                            return Step::done(reply(&[
                                b"ok",
                                host.as_bytes(),
                                port.as_bytes(),
                                &self.buffer[..k],
                            ]));
                        }
                        // Windows says here that an earlier datagram reached nobody.
                        Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
                        Err(e) if waits(&e) => return wait(fd(s), For::Input, Act::Receive(n)),
                        Err(e) => return Step::done(failed(&e)),
                    }
                }
            }
            Act::Linger { socket, end, began } => {
                let mut b = [0; 4096];
                let now = Instant::now();
                let mut came = !began;
                if now >= end {
                    return Step::done(ok());
                }
                for _ in 0..GULPS {
                    match (&socket).read(&mut b) {
                        Ok(1..) => came = true,
                        Err(e) if waits(&e) && came => break,
                        _ => return Step::done(ok()),
                    }
                }
                Step::Waits(Wait {
                    on: Some((fd(&socket), For::Input)),
                    until: Some(end.min(now + SILENCE)),
                    act: Act::Linger {
                        socket,
                        end,
                        began: true,
                    },
                })
            }
            Act::Answer(r) => Step::done(r),
        }
    }

    /// `make` adds a socket.
    fn opens(&mut self, make: impl FnOnce(&mut Self) -> Result<Vec<u8>, Vec<u8>>) -> Step {
        match make(self) {
            Ok(r) => Step::Done(r, Undo::Open(self.next)),
            Err(e) => Step::done(e),
        }
    }

    /// The operation whose `reply` was `undo`'s was cancelled before the reply came.
    /// Answers the number whose waiting operations go on with it.
    pub fn undo(&mut self, reply: Vec<u8>, undo: Undo) -> Option<u64> {
        let n = match undo {
            Undo::Nothing | Undo::Tls(_) => return None,
            Undo::Read(n, _) | Undo::Accept(n) | Undo::Open(n) => n,
        };
        match (undo, self.open.get_mut(&n)) {
            (Undo::Read(_, request), Some(Handle::Stream(s))) => {
                let bytes = crate::wire::fields(&reply).and_then(|f| f.get(1).copied());
                let bytes = bytes.unwrap_or_default();
                if request && !bytes.is_empty() {
                    s.request = Request::Awaited;
                    self.requests -= 1;
                }
                s.back.splice(..0, bytes.iter().copied());
            }
            (Undo::Accept(_), Some(Handle::Listener(l))) => l.back.push_back(reply),
            (Undo::Accept(_), _) => drop(self.open.remove(&opened(&reply))),
            _ => drop(self.open.remove(&n)),
        }
        Some(n)
    }

    /// `act` was cancelled while it waited, or cannot wait: the writes after it go on.
    pub fn cancelled(&mut self, act: &Act) {
        if let Act::Write { conn, ticket, .. } = act {
            if let Some(Handle::Stream(s)) = self.open.get_mut(conn) {
                s.writes.retain(|t| t != ticket);
                self.turns.push(*conn);
            }
        }
    }

    /// Listens at an address of this machine. The reply names the port, which
    /// the system chose where the module asked for 0.
    fn listen(&mut self, host: &str, port: &str) -> Result<Vec<u8>, Vec<u8>> {
        let (s, port, file) = match port {
            "" => {
                let a = address(&self.reach, host, port)?;
                let s = Socket::new(Domain::UNIX, Type::STREAM, None).and_then(|s| {
                    s.bind(&a)?;
                    s.listen(1024)?;
                    Ok(s)
                });
                (s, 0, Some(PathBuf::from(host)))
            }
            _ => {
                let s = TcpListener::bind(internet(host, port)?);
                let port = s.as_ref().ok().and_then(|s| s.local_addr().ok());
                (s.map(Socket::from), port.map_or(0, |a| a.port()), None)
            }
        };
        let s = s.and_then(|s| s.set_nonblocking(true).map(|()| s));
        let s = s.map_err(|e| failed(&e))?;
        self.listened = true;
        let id = self.hold(Handle::Listener(Listener {
            from: From::Own(s, file),
            back: VecDeque::new(),
        }));
        Ok(reply(&[b"ok", id.as_bytes(), port.to_string().as_bytes()]))
    }

    /// The door the command opened, `none` without one: its number and port, who
    /// speaks for the server and what each HTML page ends with.
    fn door(&mut self) -> Vec<u8> {
        let Some(h) = &self.hosted else {
            return reply(&[b"none"]);
        };
        let (door, port) = (Arc::clone(&h.door), h.door.port().to_string());
        let (who, tail) = match &h.dev {
            Some((tail, _)) => ("front", tail.clone()),
            None => ("host", String::new()),
        };
        locked(&door.loops).push(self.post.clone());
        self.listened = true;
        let id = self.hold(Handle::Listener(Listener {
            from: From::Door(door),
            back: VecDeque::new(),
        }));
        reply(&[
            b"ok",
            id.as_bytes(),
            port.as_bytes(),
            who.as_bytes(),
            tail.as_bytes(),
        ])
    }

    /// Takes a port of this machine for datagrams.
    fn bind(&mut self, host: &str, port: &str) -> Result<Vec<u8>, Vec<u8>> {
        let s = UdpSocket::bind(internet(host, port)?);
        let s = s.and_then(|s| s.set_nonblocking(true).map(|()| s));
        let s = s.map_err(|e| failed(&e))?;
        let port = s.local_addr().map_or(0, |a| a.port()).to_string();
        let id = self.hold(Handle::Datagrams(s));
        Ok(reply(&[b"ok", id.as_bytes(), port.as_bytes()]))
    }

    /// Ends the number `n`. What waits on it ends as closed.
    fn close(&mut self, n: u64) -> Step {
        self.woken = Some(n);
        match self.open.remove(&n) {
            None => Step::done(closed()),
            Some(Handle::Stream(s)) => {
                let _ = s.socket.shutdown(Shutdown::Write);
                self.go(Act::Linger {
                    socket: s.socket,
                    end: Instant::now() + LINGER,
                    began: false,
                })
            }
            Some(Handle::Listener(l)) => {
                if let From::Own(_, Some(file)) = l.from {
                    let _ = std::fs::remove_file(file);
                }
                for r in l.back {
                    self.open.remove(&opened(&r));
                }
                Step::done(ok())
            }
            Some(_) => Step::done(ok()),
        }
    }

    /// What the command answers itself for a request on connection `n`.
    fn front(&mut self, n: u64, method: &str, path: &str) -> Vec<u8> {
        let front = self.hosted.as_ref().and_then(|h| h.dev.as_ref());
        let (Some((_, front)), Some(Handle::Stream(s))) = (front, self.open.get(&n)) else {
            return reply(&[b"pass"]);
        };
        let Ok(lent) = s.socket.try_clone() else {
            return reply(&[b"pass"]);
        };
        // The host keeps a connection that waits, and the two share the switch.
        let _ = lent.set_nonblocking(false);
        let r = front(&TcpStream::from(lent), method, path);
        if !matches!(r, Front::Taken) {
            let _ = s.socket.set_nonblocking(true);
        }
        match r {
            Front::Pass => reply(&[b"pass"]),
            Front::Taken => {
                self.open.remove(&n);
                reply(&[b"taken"])
            }
            Front::Answer(status, kind, body) => {
                reply(&[b"ok", status.to_string().as_bytes(), kind.as_bytes(), &body])
            }
        }
    }

    /// The module ends, replaced by a newer build. A connection it did not ask
    /// to read goes back for the new build to take; one whose request it read
    /// and did not begin to answer gets a 503.
    pub fn replaced(&mut self) {
        self.replaced = true;
        let mut open: Vec<_> = self.open.drain().collect();
        open.sort_by_key(|(id, _)| *id);
        let mut unread = Vec::new();
        let mut door = None;
        for (_, h) in open {
            let Handle::Stream(s) = h else { continue };
            match s.request {
                Request::Unread if s.door.is_some() => {
                    door = s.door;
                    unread.push((s.socket, s.peer));
                }
                Request::Read(first) => rebuilt(&s.socket, &first),
                _ => {}
            }
        }
        if let Some(door) = door {
            door.give_back(unread);
        }
    }
}

/// Answers the request that begins with `first` on `s` with a 503.
fn rebuilt(mut s: &Socket, first: &[u8]) {
    let line = String::from_utf8_lossy(first);
    let line = line.lines().next().unwrap_or_default();
    let request = line.rsplit_once(' ').map_or(line, |(r, _)| r);
    eprintln!("{request} -> 503 (rebuilt)");
    let why = "the server was rebuilt";
    let _ = write!(
        s,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{why}",
        why.len()
    );
    let _ = s.shutdown(Shutdown::Both);
}

/// The addresses of `host`, in the system's order.
fn lookup(host: &str) -> Vec<u8> {
    let found = match (host, 0).to_socket_addrs() {
        Ok(found) => found,
        Err(e) => {
            let why = e.to_string();
            let why = why.rsplit(": ").next().unwrap_or(&why);
            return refusal("noHost", &format!("{host}: {why}"));
        }
    };
    let mut hosts: Vec<String> = Vec::new();
    for a in found {
        let [host, _] = named(Some(a));
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    let mut fields: Vec<&[u8]> = vec![b"ok"];
    fields.extend(hosts.iter().map(|h| h.as_bytes()));
    reply(&fields)
}

/// The system's numbers for a connect that goes on, that goes on already, and
/// that is done. An older Windows says WSAEINVAL for the second.
#[cfg(any(target_os = "linux", target_os = "android"))]
const CONNECT: ([i32; 4], i32) = ([11, 4, 115, 114], 106);
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
const CONNECT: ([i32; 4], i32) = ([35, 4, 36, 37], 56);
#[cfg(windows)]
const CONNECT: ([i32; 4], i32) = ([10035, 10036, 10037, 10022], 10056);

/// Whether a connect that said `e` goes on.
fn connecting(e: &Error) -> bool {
    e.raw_os_error().is_some_and(|n| CONNECT.0.contains(&n))
}

/// Whether `e` says that the socket is connected already.
fn connected(e: &Error) -> bool {
    e.raw_os_error() == Some(CONNECT.1)
}

/// Whether `s` is connected to itself: the system gave it the port it asked for, where
/// nothing listens, as its own.
fn to_itself(s: &Socket) -> bool {
    let of = |a: std::io::Result<SockAddr>| a.ok().and_then(|a| a.as_socket());
    let own = of(s.local_addr());
    own.is_some() && own == of(s.peer_addr())
}

/// Whether a Unix socket's server has too many connections waiting, for which
/// a Unix tells no time to ask again.
fn unix_queue_full(e: &Error, a: &SockAddr) -> bool {
    cfg!(unix) && a.as_socket().is_none() && e.kind() == ErrorKind::WouldBlock
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The second field of the reply to `op` on `n`, which has to come without a wait.
    fn now(s: &mut Sockets, op: &[&[u8]]) -> Vec<u8> {
        let Step::Done(r, _) = s.start(&reply(op)) else {
            panic!("it waits")
        };
        crate::wire::fields(&r).expect("a reply")[1].to_vec()
    }

    /// Two that watch one socket for the same would not both hear of it on macOS.
    #[test]
    fn a_write_that_is_not_the_first_watches_no_socket() {
        let far = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let port = far.local_addr().expect("its port").port().to_string();
        let mut net = crate::ops::Net::new(Vec::new(), Reach::default());
        net.socket(1, reply(&[b"connect", b"127.0.0.1", port.as_bytes()]));
        let (_, r) = net.next(None, false).expect("a connection");
        let c = opened(&r).to_string();
        let more = vec![0; 64 << 20];
        // Windows takes a write of any size while the socket has room, and then none.
        let mut write = || {
            (0..9).find_map(
                |_| match net.sockets.start(&reply(&[b"write", c.as_bytes(), &more])) {
                    Step::Waits(w) => Some(w),
                    _ => None,
                },
            )
        };
        let (a, b) = (write().expect("no room"), write().expect("no room"));
        assert!(a.on.is_some() && b.on.is_none());
        net.sockets.cancelled(&a.act);
        assert_eq!(net.sockets.turns, [opened(&r)]);
        let Step::Waits(b) = net.sockets.go(b.act) else {
            panic!("there is no room yet")
        };
        assert!(b.on.is_some());
    }

    #[test]
    fn a_connection_the_old_build_did_not_read_goes_to_the_new_one() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let door = Door::open(listener).expect("a door");
        let mut clients = Vec::new();
        for n in 1..=4 {
            let mut c = TcpStream::connect(("127.0.0.1", door.port())).expect("connect");
            write!(c, "{n}").expect("write");
            clients.push(c);
        }
        let on = |door: &Arc<Door>| {
            let mut net = crate::ops::Net::new(Vec::new(), Reach::default());
            net.sockets.hosted = Some(Hosted {
                door: Arc::clone(door),
                dev: None,
            });
            let n = now(&mut net.sockets, &[b"door"]);
            (net, n)
        };
        let (mut old, at) = on(&door);
        let old = &mut old.sockets;
        let read = now(old, &[b"accept", &at]);
        let _ = now(old, &[b"accept", &at]);
        let _ = now(old, &[b"accept", &at]);
        assert_eq!(now(old, &[b"read", &read, b"", b"request"]), b"1");
        assert_eq!(old.requests(), 1);
        old.replaced();
        // An `accept` that raced with the swap takes nothing either.
        assert_eq!(now(old, &[b"accept", &at]), b"closed");

        let (mut new, at) = on(&door);
        let new = &mut new.sockets;
        for want in [b"2", b"3", b"4"] {
            let conn = now(new, &[b"accept", &at]);
            assert_eq!(now(new, &[b"read", &conn, b"", b"request"]), want);
        }
        let mut said = String::new();
        let _ = clients[0].read_to_string(&mut said);
        assert!(said.starts_with("HTTP/1.1 503 "), "{said}");
    }
}
