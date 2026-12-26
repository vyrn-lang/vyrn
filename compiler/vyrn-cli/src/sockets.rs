//! The server's sockets for the embedded engine: the operations a module starts
//! through `vyrn_wait.serve`, which `std/serve` packs ([`crate::wire`]). HTTP is
//! the module's: this host moves bytes. `vyrn-codegen`'s `wasi_serve.c` does the
//! same for a native binary.
//!
//! An operation is its name and its arguments: `listen` a host and a port,
//! `accept`, and `read`, `poll`, `write`, `close` and `front` a connection's
//! number first. A `read` whose second argument is `next` waits for the
//! connection's next request. A connection has one operation at a time.

use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use vyrn_frontend::session::locked;

/// A port that is listened on, and the connections no instance has taken yet.
/// Instances that share it each take the next one when they are free.
pub struct Door {
    port: u16,
    queue: Mutex<VecDeque<TcpStream>>,
    ready: Condvar,
}

impl Door {
    /// Listens on `listener` from a thread of its own, for the process's life.
    pub fn open(listener: TcpListener) -> std::io::Result<Arc<Door>> {
        let door = Arc::new(Door {
            port: listener.local_addr()?.port(),
            queue: Mutex::default(),
            ready: Condvar::new(),
        });
        let fill = Arc::clone(&door);
        std::thread::spawn(move || loop {
            match listener.accept() {
                Ok((s, _)) => {
                    let _ = s.set_nodelay(true);
                    locked(&fill.queue).push_back(s);
                    // Every waiter: one whose wait was cancelled takes none.
                    fill.ready.notify_all();
                }
                // Out of descriptors, or a client gone already.
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        });
        Ok(door)
    }

    /// The port, which the system chose where the program asked for 0.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Puts back connections an instance took and did not read, in the order
    /// they came, before the ones that wait.
    fn give_back(&self, taken: Vec<TcpStream>) {
        let mut queue = locked(&self.queue);
        for s in taken.into_iter().rev() {
            queue.push_front(s);
        }
        self.ready.notify_all();
    }

    /// The next connection, or `None` once `cancelled` answers true.
    fn next(&self, cancelled: impl Fn() -> bool) -> Option<TcpStream> {
        let mut queue = locked(&self.queue);
        loop {
            if cancelled() {
                return None;
            }
            if let Some(s) = queue.pop_front() {
                return Some(s);
            }
            queue = (self.ready.wait(queue)).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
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
struct Open {
    stream: TcpStream,
    /// Whether the module asked for its bytes: a read that waits ends with the
    /// module and takes the connection along.
    asked: bool,
    /// The first bytes of its last request.
    first: Vec<u8>,
    /// Whether an answer to that request began.
    answered: bool,
}

/// The connections the module holds, by number.
#[derive(Default)]
struct Held {
    next: u64,
    /// The requests whose first bytes a read brought.
    requests: u64,
    open: HashMap<u64, Open>,
    /// Whether a newer build replaced the module, which then takes none.
    replaced: bool,
}

/// One module's server.
#[derive(Default)]
pub struct Sockets {
    pub hosted: Option<Hosted>,
    door: Option<Arc<Door>>,
    held: Arc<Mutex<Held>>,
}

/// The reply of these fields.
fn reply(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        crate::wire::push(&mut out, f);
    }
    out
}

/// An operation that waits, to run on a thread. It gets a test of its own
/// cancellation and a place for the connection a cancellation shuts down.
pub type Job = Box<dyn FnOnce(&crate::fetch::Abort) -> Vec<u8> + Send>;

/// An operation as it starts: a reply when nothing had to wait, else the rest.
/// Most of a request's operations find their bytes there, so they cost no thread.
pub enum Op {
    Done(Vec<u8>),
    Waits(Job),
}

impl Sockets {
    /// Whether the module listens: a trap then ends one task, not the program.
    pub fn listening(&self) -> bool {
        self.door.is_some()
    }

    /// How many requests came. One that a client sent before the answer to its
    /// last came with that one's bytes, and is not counted.
    pub fn requests(&self) -> u64 {
        locked(&self.held).requests
    }

    /// Starts the operation that `packed` names.
    pub fn start(&mut self, packed: &[u8]) -> Op {
        let refuse = |why: &str| Op::Done(reply(&[b"error", why.as_bytes()]));
        let Some(f) = crate::wire::fields(packed) else {
            return refuse("no operation");
        };
        let text = |k: usize| String::from_utf8_lossy(f.get(k).copied().unwrap_or_default());
        let held = Arc::clone(&self.held);
        let conn: u64 = text(1).parse().unwrap_or(0);
        let stream = || {
            let held = locked(&self.held);
            held.open.get(&conn).and_then(|o| o.stream.try_clone().ok())
        };
        match &*text(0) {
            "listen" => match self.listen(&text(1), &text(2)) {
                Ok(r) => Op::Done(r),
                Err(why) => refuse(&why),
            },
            "accept" => {
                let Some(door) = self.door.clone() else {
                    return refuse("not listening");
                };
                let back = Arc::clone(&door);
                let hold = move |stream| {
                    let mut held = locked(&held);
                    if held.replaced {
                        back.give_back(vec![stream]);
                        return Vec::new();
                    }
                    held.next += 1;
                    let id = held.next;
                    held.open.insert(
                        id,
                        Open {
                            stream,
                            asked: false,
                            first: Vec::new(),
                            answered: false,
                        },
                    );
                    reply(&[b"ok", id.to_string().as_bytes()])
                };
                let came = locked(&door.queue).pop_front();
                match came {
                    Some(s) => Op::Done(hold(s)),
                    None => Op::Waits(Box::new(move |abort| {
                        door.next(|| abort.cancelled()).map_or(Vec::new(), hold)
                    })),
                }
            }
            how @ ("read" | "poll") => {
                let Some(mut s) = stream() else {
                    return refuse("closed");
                };
                if let Some(o) = locked(&held).open.get_mut(&conn) {
                    o.asked = true;
                    if text(2) == "next" {
                        o.first.clear();
                        o.answered = false;
                    }
                }
                let took = move |b: &[u8]| {
                    let mut held = locked(&held);
                    if let Some(o) = held.open.get_mut(&conn) {
                        if o.first.is_empty() && !b.is_empty() {
                            o.first = b.to_vec();
                            held.requests += 1;
                        }
                    }
                    reply(&[b"ok", b])
                };
                let mut b = vec![0; 16 * 1024];
                match at_once(&s, |mut s| s.read(&mut b)) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock && how == "read" => {
                        Op::Waits(Box::new(move |abort| {
                            abort.on(&s);
                            let n = s.read(&mut b).unwrap_or(0);
                            took(&b[..n])
                        }))
                    }
                    got => Op::Done(took(&b[..got.unwrap_or(0)])),
                }
            }
            "write" => {
                let Some(mut s) = stream() else {
                    return refuse("closed");
                };
                if let Some(o) = locked(&held).open.get_mut(&conn) {
                    o.answered = true;
                }
                let bytes = f.get(2).copied().unwrap_or_default();
                let mut at = 0;
                let sent = at_once(&s, |mut s| {
                    while at < bytes.len() {
                        match s.write(&bytes[at..])? {
                            0 => return Err(ErrorKind::WriteZero.into()),
                            n => at += n,
                        }
                    }
                    Ok(())
                });
                let said = |ok| reply(&[if ok { b"ok" } else { b"gone" }]);
                match sent {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        let rest = bytes[at..].to_vec();
                        Op::Waits(Box::new(move |abort| {
                            abort.on(&s);
                            said(s.write_all(&rest).is_ok())
                        }))
                    }
                    sent => Op::Done(said(sent.is_ok())),
                }
            }
            "close" => {
                let Some(o) = locked(&held).open.remove(&conn) else {
                    return refuse("closed");
                };
                Op::Waits(Box::new(move |abort| {
                    abort.on(&o.stream);
                    finish(o.stream);
                    reply(&[b"ok"])
                }))
            }
            "front" => {
                let (method, path) = (text(2), text(3));
                let front = self.hosted.as_ref().and_then(|h| h.dev.as_ref());
                let r = match front.zip(stream()) {
                    Some(((_, front), s)) => front(&s, &method, &path),
                    None => Front::Pass,
                };
                let r = match r {
                    Front::Pass => reply(&[b"pass"]),
                    Front::Taken => {
                        locked(&held).open.remove(&conn);
                        reply(&[b"taken"])
                    }
                    Front::Answer(status, kind, body) => {
                        reply(&[b"ok", status.to_string().as_bytes(), kind.as_bytes(), &body])
                    }
                };
                Op::Done(r)
            }
            _ => refuse("no such operation"),
        }
    }

    /// Listens at `host` and `port`, or on the door the command opened. The
    /// reply names the port, who speaks for the server ("" for the module) and
    /// what each HTML page ends with.
    fn listen(&mut self, host: &str, port: &str) -> Result<Vec<u8>, String> {
        if self.door.is_some() {
            return Err("this program listens already".to_string());
        }
        let (door, who, tail) = match &self.hosted {
            Some(h) => match &h.dev {
                Some((tail, _)) => (Arc::clone(&h.door), "front", tail.as_str()),
                None => (Arc::clone(&h.door), "host", ""),
            },
            None => {
                let port: u16 = port.parse().map_err(|_| "no such port".to_string())?;
                let door = TcpListener::bind((host, port)).and_then(Door::open);
                (door.map_err(|e| e.to_string())?, "", "")
            }
        };
        let port = door.port().to_string();
        self.door = Some(door);
        Ok(reply(&[
            b"ok",
            port.as_bytes(),
            who.as_bytes(),
            tail.as_bytes(),
        ]))
    }

    /// Wakes the operations that wait for a connection, one of which was
    /// cancelled.
    pub fn cancelled(&self) {
        if let Some(door) = &self.door {
            let _queue = locked(&door.queue);
            door.ready.notify_all();
        }
    }

    /// The module ends, replaced by a newer build. A connection it did not ask
    /// to read goes back for the new build to take; one whose request it read
    /// and did not begin to answer gets a 503.
    pub fn replaced(&mut self) {
        let mut held = locked(&self.held);
        held.replaced = true;
        let mut open: Vec<_> = held.open.drain().collect();
        drop(held);
        open.sort_by_key(|(id, _)| *id);
        let (asked, unread): (Vec<_>, Vec<_>) =
            (open.into_iter().map(|(_, o)| o)).partition(|o| o.asked);
        if let Some(door) = &self.door {
            door.give_back(unread.into_iter().map(|o| o.stream).collect());
        }
        for mut o in asked {
            if o.answered || o.first.is_empty() {
                continue;
            }
            let line = String::from_utf8_lossy(&o.first);
            let line = line.lines().next().unwrap_or_default();
            let request = line.rsplit_once(' ').map_or(line, |(r, _)| r);
            eprintln!("{request} -> 503 (rebuilt)");
            let why = "the server was rebuilt";
            let _ = write!(
                o.stream,
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{why}",
                why.len()
            );
            let _ = o.stream.shutdown(Shutdown::Both);
        }
    }
}

/// What `io` does on `s` without waiting. A connection has one operation at a
/// time, so none blocks on it meanwhile. An interrupted call waits, which
/// tries it again.
fn at_once<T>(
    s: &TcpStream,
    io: impl FnOnce(&TcpStream) -> std::io::Result<T>,
) -> std::io::Result<T> {
    s.set_nonblocking(true)?;
    let done = io(s);
    s.set_nonblocking(false)?;
    done.map_err(|e| match e.kind() {
        ErrorKind::Interrupted => ErrorKind::WouldBlock.into(),
        _ => e,
    })
}

/// Closes `s` after its last bytes: a client that still sends, such as a body
/// that was refused, reads the answer before it sees the end. The system resets
/// a connection closed with bytes unread.
fn finish(mut s: TcpStream) {
    let _ = s.shutdown(Shutdown::Write);
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let mut b = [0; 16 * 1024];
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while matches!(s.read(&mut b), Ok(1..)) && std::time::Instant::now() < until {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The connection number an `accept` that found one replies with.
    fn accepted(s: &mut Sockets) -> String {
        match s.start(&reply(&[b"accept"])) {
            Op::Done(r) => {
                let f = crate::wire::fields(&r).expect("a reply");
                String::from_utf8_lossy(f[1]).into_owned()
            }
            Op::Waits(_) => panic!("no connection waits"),
        }
    }

    #[test]
    fn a_connection_the_old_build_did_not_read_goes_to_the_new_one() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let door = Door::open(listener).expect("a door");
        let mut clients = Vec::new();
        for n in 1..=3 {
            let mut c = TcpStream::connect(("127.0.0.1", door.port())).expect("connect");
            write!(c, "{n}").expect("write");
            clients.push(c);
            while locked(&door.queue).len() < n {
                std::thread::yield_now();
            }
        }
        let on = |door: &Arc<Door>| Sockets {
            door: Some(Arc::clone(door)),
            ..Sockets::default()
        };
        let mut old = on(&door);
        let read = accepted(&mut old);
        let _ = accepted(&mut old);
        let Op::Done(_) = old.start(&reply(&[b"read", read.as_bytes()])) else {
            panic!("the first connection's byte came")
        };
        old.replaced();
        // An `accept` that raced with the swap takes nothing either.
        let Op::Done(late) = old.start(&reply(&[b"accept"])) else {
            panic!("two connections wait")
        };
        assert!(late.is_empty());

        let mut new = on(&door);
        for want in [b"2", b"3"] {
            let conn = accepted(&mut new);
            let Op::Done(r) = new.start(&reply(&[b"read", conn.as_bytes()])) else {
                panic!("the byte came")
            };
            assert_eq!(crate::wire::fields(&r).expect("a reply")[1], want);
        }
        let mut said = String::new();
        let _ = clients[0].read_to_string(&mut said);
        assert!(said.starts_with("HTTP/1.1 503 "), "{said}");
    }
}
