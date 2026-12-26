//! The operations a module starts at the embedded engine's host and the event
//! loop that waits for them ([`Net`]), and outbound HTTP: the requests a module
//! starts through `vyrn_wait.fetch`. Each request runs on a thread of its own
//! and posts its packed reply ([`crate::wire`]) to the event loop, which wakes
//! the module with it ([`crate::wasmrun`]). A cancelled request is aborted and
//! never posted.
//!
//! HTTP/1.1 with one request per connection: `Connection: close`, no
//! redirect followed, no compression asked for. `https://` is TLS through
//! rustls with the `ring` provider, verified against the `webpki-root-certs`
//! roots and no others but the ones the test harness adds; nothing turns the
//! verification off. The reply's headers are the
//! Fetch standard's sort and combine, which a browser's `Headers` iterates:
//! names lower-case and sorted by bytes, the values of one name joined by
//! `, `, and `set-cookie` left out.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::poll::{poll, For, Waker, Watch};
use crate::sockets::{Act, Sockets, Step, Undo, Wait};

/// The operations in flight and the channel their threads' replies come back on.
pub struct Net {
    post: Post,
    rx: mpsc::Receiver<(i64, Vec<u8>)>,
    /// Each operation in flight by its id, which counts up, so in start order:
    /// what reaches its thread, for one that has a thread.
    flying: BTreeMap<i64, Option<Arc<Abort>>>,
    /// The operations that wait for a socket. Row `k + 1` of `watched` is what
    /// the operation at `k` waits for; row 0 is the waker's.
    parked: Vec<Parked>,
    watched: Vec<Watch>,
    /// The replies not yet delivered, in arrival order.
    held: VecDeque<(i64, Vec<u8>, Undo)>,
    /// The replies delivered since the sockets were last looked at.
    since: u32,
    /// Whether a [`Bell`] rang since [`Net::rang`] was last asked.
    rung: bool,
    /// The sockets the module holds.
    pub sockets: Sockets,
    tls: Arc<Tls>,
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

/// The TLS client every `https://` request of one run shares, built by the
/// first that needs it.
struct Tls {
    /// DER certificates trusted beside `webpki-root-certs`: only a test harness
    /// adds one ([`crate::wasmrun::Run::test_roots`]).
    extra: Vec<Vec<u8>>,
    config: std::sync::OnceLock<Result<Arc<rustls::ClientConfig>, String>>,
}

impl Tls {
    fn config(&self) -> Result<Arc<rustls::ClientConfig>, Fail> {
        let built = self.config.get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.add_parsable_certificates(
                webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned(),
            );
            for der in &self.extra {
                roots
                    .add(rustls::pki_types::CertificateDer::from(der.clone()))
                    .map_err(|e| e.to_string())?;
            }
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        });
        built.clone().map_err(|_| Fail::Untrusted)
    }
}

/// What unblocks an operation's thread.
type Stop = Box<dyn Fn() + Send>;

/// What a cancellation reaches of an operation's thread: the flag it reads
/// before it posts, and what unblocks it.
#[derive(Default)]
pub struct Abort {
    cancelled: AtomicBool,
    stop: Mutex<Option<Stop>>,
}

impl Abort {
    /// Whether the operation was cancelled.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// The operation blocks on `stream`: a cancellation, one that came already
    /// included, shuts it down.
    pub fn on(&self, stream: &std::net::TcpStream) {
        if let Ok(s) = stream.try_clone() {
            self.blocks(Box::new(move || {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }));
        }
    }

    /// The operation blocks until `stop` runs: a cancellation, one that came
    /// already included, runs it.
    pub fn blocks(&self, stop: Stop) {
        let mut held = vyrn_frontend::session::locked(&self.stop);
        if self.cancelled() {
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

impl Net {
    /// How many replies are delivered before the sockets are looked at again
    /// while more replies are there: operations that never wait hold up none
    /// that do.
    const TURNS: u32 = 16;

    /// No request in flight; `test_roots` are trusted beside `webpki-root-certs`.
    pub fn new(test_roots: Vec<Vec<u8>>) -> Self {
        let (tx, rx) = mpsc::channel();
        let post = Post {
            tx,
            waker: Arc::default(),
        };
        Net {
            sockets: Sockets::new(post.clone()),
            post,
            rx,
            flying: BTreeMap::new(),
            parked: Vec::new(),
            watched: Vec::new(),
            held: VecDeque::new(),
            since: 0,
            rung: false,
            tls: Arc::new(Tls {
                extra: test_roots,
                config: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Sends the packed `request` as operation `id` on a thread of its own.
    pub fn start(&mut self, id: i64, request: Vec<u8>) {
        let tls = Arc::clone(&self.tls);
        self.run(id, Box::new(move |abort| send(&request, abort, &tls)));
    }

    /// Starts the packed `request` for a child process or a stop signal as operation `id`.
    pub fn process(&mut self, id: i64, request: Vec<u8>) {
        self.begin(id, crate::process::start(request));
    }

    /// Starts the packed `request` on the module's sockets as operation `id`.
    pub fn socket(&mut self, id: i64, request: &[u8]) {
        let step = self.sockets.start(request);
        self.begin(id, step);
        if let Some(conn) = self.sockets.closed.take() {
            self.again(|p| p.act.of() == Some(conn));
        }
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
                    self.watched
                        .push(Watch::new(self.post.waker.fd(), For::Input));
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

    /// Runs `job` as operation `id` on a thread of its own.
    fn run(&mut self, id: i64, job: Job) {
        let abort = Arc::new(Abort::default());
        self.flying.insert(id, Some(Arc::clone(&abort)));
        let post = self.post.clone();
        std::thread::spawn(move || {
            let reply = job(&abort);
            if !abort.cancelled() {
                post.send(id, reply);
            }
        });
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
            if let Some(n) = self.sockets.undo(reply, undo) {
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
            Post::BACK => self.again(|p| matches!(p.act, Act::Accept(_))),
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
        self.since = 0;
        let now = Instant::now();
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
            if self.since >= Net::TURNS && !self.parked.is_empty() {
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
                self.since += 1;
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

/// A reply with no response: the outcome alone.
fn failed(outcome: &str) -> Vec<u8> {
    let mut out = Vec::new();
    crate::wire::push(&mut out, outcome.as_bytes());
    out
}

/// Why a request has no response, as the reply's outcome names it.
#[derive(Debug, PartialEq)]
enum Fail {
    BadUrl,
    Unreachable,
    Untrusted,
    BadResponse,
}

impl Fail {
    fn outcome(&self) -> &'static str {
        match self {
            Fail::BadUrl => "badUrl",
            Fail::Unreachable => "unreachable",
            Fail::Untrusted => "untrusted",
            Fail::BadResponse => "badResponse",
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(_: std::io::Error) -> Self {
        Fail::Unreachable
    }
}

/// Sends the packed `request` and returns the packed reply.
fn send(request: &[u8], abort: &Abort, tls: &Tls) -> Vec<u8> {
    match exchange(request, abort, tls) {
        Ok(reply) => reply,
        Err(f) => failed(f.outcome()),
    }
}

/// Where a request goes: whether over TLS, the host as the URL spells it, the
/// port, and the request target.
#[derive(Debug, PartialEq)]
struct Url<'a> {
    tls: bool,
    host: &'a str,
    port: u16,
    /// The `Host` header: the host, and the port when it is not the default.
    authority: String,
    target: String,
}

/// Reads an `http://` or `https://` URL. A fragment is dropped; userinfo, an
/// empty host and a port that is not a number are refused.
fn parse_url(url: &str) -> Result<Url<'_>, Fail> {
    let (tls, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (None, Some(rest)) => (false, rest),
        (None, None) => return Err(Fail::BadUrl),
    };
    let default = if tls { 443 } else { 80 };
    let rest = rest.split('#').next().unwrap_or_default();
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (auth, path) = rest.split_at(end);
    if auth.contains('@') {
        return Err(Fail::BadUrl);
    }
    let (host, port) = match auth.rfind(':') {
        Some(c) if !auth[c..].contains(']') => (&auth[..c], Some(&auth[c + 1..])),
        _ => (auth, None),
    };
    let port = match port {
        Some(p) => number(p, 10)
            .and_then(|p| u16::try_from(p).ok())
            .ok_or(Fail::BadUrl)?,
        None => default,
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.is_empty() || bare.len() + 2 < host.len() {
        return Err(Fail::BadUrl);
    }
    let authority = match port == default {
        true => host.to_string(),
        false => format!("{host}:{port}"),
    };
    let target = match path.starts_with('/') {
        true => path.to_string(),
        false => format!("/{path}"),
    };
    Ok(Url {
        tls,
        host: bare,
        port,
        authority,
        target,
    })
}

/// A connection a request is sent and read over: a socket, or TLS over one.
trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

/// TLS over `tcp` to `host`, its handshake done: a certificate that does not
/// verify is `Untrusted`, any other failure `Unreachable`.
fn secure(tcp: std::net::TcpStream, host: &str, tls: &Tls) -> Result<Box<dyn Conn>, Fail> {
    let name =
        rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| Fail::BadUrl)?;
    let conn = rustls::ClientConnection::new(tls.config()?, name).map_err(|_| Fail::Unreachable)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    while s.conn.is_handshaking() {
        if let Err(e) = s.conn.complete_io(&mut s.sock) {
            let cert = e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>());
            return Err(match cert {
                Some(
                    rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented,
                ) => Fail::Untrusted,
                _ => Fail::Unreachable,
            });
        }
    }
    Ok(Box::new(s))
}

/// One request and its response over a connection of its own.
fn exchange(request: &[u8], abort: &Abort, tls: &Tls) -> Result<Vec<u8>, Fail> {
    let f = crate::wire::fields(request).ok_or(Fail::BadUrl)?;
    let text = |b: &[u8]| {
        std::str::from_utf8(b)
            .map_err(|_| Fail::BadUrl)
            .map(str::to_string)
    };
    let (method, url) = (
        text(f.first().ok_or(Fail::BadUrl)?)?,
        text(f.get(1).ok_or(Fail::BadUrl)?)?,
    );
    let n = number(&text(f.get(2).ok_or(Fail::BadUrl)?)?, 10).ok_or(Fail::BadUrl)?;
    if n.checked_mul(2).and_then(|k| k.checked_add(4)) != Some(f.len()) {
        return Err(Fail::BadUrl);
    }
    let url = parse_url(&url)?;
    let tcp = std::net::TcpStream::connect((url.host, url.port))?;
    abort.on(&tcp);
    if abort.cancelled.load(Ordering::SeqCst) {
        return Err(Fail::Unreachable);
    }
    let mut conn: Box<dyn Conn> = match url.tls {
        true => secure(tcp, url.host, tls)?,
        false => Box::new(tcp),
    };
    let mut head = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\n",
        url.target, url.authority
    );
    for i in 0..n {
        let (k, v) = (text(f[3 + 2 * i])?, text(f[4 + 2 * i])?);
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    let body = f[3 + 2 * n];
    if !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("Connection: close\r\n\r\n");
    conn.write_all(head.as_bytes())?;
    conn.write_all(body)?;
    conn.flush()?;
    read_response(&mut std::io::BufReader::new(conn), method == "HEAD")
}

/// Reads one response and packs it as a reply: `ok`, the status, the header
/// count, each header's name and value, the body. Interim 1xx responses are
/// skipped. `head` says the request was `HEAD`, whose response has no body.
fn read_response(r: &mut impl BufRead, head: bool) -> Result<Vec<u8>, Fail> {
    let (status, headers) = loop {
        let line = read_line(r)?;
        let mut parts = line.splitn(3, ' ');
        let version = parts.next().unwrap_or_default();
        let code = parts.next().unwrap_or_default();
        if !version.starts_with("HTTP/1.") || code.len() != 3 {
            return Err(Fail::BadResponse);
        }
        let status = number(code, 10).ok_or(Fail::BadResponse)?;
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let line = read_line(r)?;
            if line.is_empty() {
                break;
            }
            let (k, v) = line.split_once(':').ok_or(Fail::BadResponse)?;
            if k.is_empty() || k.contains([' ', '\t']) {
                return Err(Fail::BadResponse);
            }
            headers.push((
                k.to_ascii_lowercase(),
                v.trim_matches([' ', '\t']).to_string(),
            ));
        }
        if !(100..200).contains(&status) || status == 101 {
            break (status, headers);
        }
    };
    let get = |name: &str| headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str());
    let body = if head || status == 204 || status == 304 {
        Vec::new()
    } else if get("transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked")) {
        read_chunked(r)?
    } else if let Some(len) = get("content-length") {
        let len = number(len, 10).ok_or(Fail::BadResponse)?;
        let mut body = Vec::new();
        read_exact(r, &mut body, len)?;
        body
    } else {
        let mut body = Vec::new();
        r.read_to_end(&mut body)?;
        body
    };
    Ok(pack_reply(status, headers, &body))
}

/// The reply for a response: `ok`, the status, the headers sorted and
/// combined as the module's doc says, the body.
fn pack_reply(status: usize, mut headers: Vec<(String, String)>, body: &[u8]) -> Vec<u8> {
    headers.retain(|h| h.0 != "set-cookie");
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    let mut combined: Vec<(String, String)> = Vec::new();
    for (k, v) in headers {
        match combined.last_mut() {
            Some(last) if last.0 == k => {
                last.1.push_str(", ");
                last.1.push_str(&v);
            }
            _ => combined.push((k, v)),
        }
    }
    let mut out = Vec::new();
    crate::wire::push(&mut out, b"ok");
    crate::wire::push(&mut out, status.to_string().as_bytes());
    crate::wire::push(&mut out, combined.len().to_string().as_bytes());
    for (k, v) in &combined {
        crate::wire::push(&mut out, k.as_bytes());
        crate::wire::push(&mut out, v.as_bytes());
    }
    crate::wire::push(&mut out, body);
    out
}

/// Appends the next `n` bytes to `out`, which grows as they come rather than
/// by what the peer claims; an end of the stream first is an unreachable host.
fn read_exact(r: &mut impl BufRead, out: &mut Vec<u8>, n: usize) -> Result<(), Fail> {
    let want = n as u64;
    if r.by_ref().take(want).read_to_end(out)? as u64 != want {
        return Err(Fail::Unreachable);
    }
    Ok(())
}

/// A number of digits in `radix` and nothing else, no sign or space; `None`
/// past `usize`.
fn number(s: &str, radix: u32) -> Option<usize> {
    if s.is_empty() || !s.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    usize::from_str_radix(s, radix).ok()
}

/// One line without its CRLF or LF. A line that is not UTF-8 is a bad
/// response; an end of the stream before it ends is an unreachable host.
fn read_line(r: &mut impl BufRead) -> Result<String, Fail> {
    let mut line = Vec::new();
    r.read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return Err(Fail::Unreachable);
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line).map_err(|_| Fail::BadResponse)
}

/// A `chunked` body: each chunk's hexadecimal size line and its bytes, up to
/// the empty chunk and the trailer section, which is skipped.
fn read_chunked(r: &mut impl BufRead) -> Result<Vec<u8>, Fail> {
    let mut body = Vec::new();
    loop {
        let line = read_line(r)?;
        let size = line.split(';').next().unwrap_or_default();
        let n = number(size.trim_matches([' ', '\t']), 16).ok_or(Fail::BadResponse)?;
        if n == 0 {
            while !read_line(r)?.is_empty() {}
            return Ok(body);
        }
        read_exact(r, &mut body, n)?;
        if !read_line(r)?.is_empty() {
            return Err(Fail::BadResponse);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bell_comes_before_a_reply_that_waits() {
        let mut net = Net::new(Vec::new());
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

    #[test]
    fn a_url_names_its_host_port_and_target() {
        let u = parse_url("http://127.0.0.1:8080/a?b=1#c").expect("a URL");
        assert_eq!(
            (u.host, u.port, u.authority.as_str(), u.target.as_str()),
            ("127.0.0.1", 8080, "127.0.0.1:8080", "/a?b=1")
        );
        let u = parse_url("http://example.com?q").expect("a URL");
        assert_eq!(
            (u.port, u.authority.as_str(), u.target.as_str()),
            (80, "example.com", "/?q")
        );
        let u = parse_url("http://[::1]:9/").expect("a URL");
        assert_eq!(
            (u.host, u.port, u.authority.as_str()),
            ("::1", 9, "[::1]:9")
        );
        let u = parse_url("https://127.0.0.1/").expect("a URL");
        assert_eq!(
            (u.tls, u.port, u.authority.as_str()),
            (true, 443, "127.0.0.1")
        );
        for bad in [
            "ftp://x/",
            "http://",
            "http://u@x/",
            "http://x:y/",
            "http://x:70000/",
            "http://[]/",
        ] {
            assert_eq!(parse_url(bad), Err(Fail::BadUrl), "{bad}");
        }
    }

    #[test]
    fn a_response_is_read_by_length_by_chunks_and_to_the_close() {
        let read = |raw: &[u8]| read_response(&mut &raw[..], false);
        let got = read(b"HTTP/1.1 200 OK\r\nX-A: 1\r\nContent-Length: 5\r\n\r\nhello!");
        let want = pack_reply(
            200,
            vec![
                ("content-length".into(), "5".into()),
                ("x-a".into(), "1".into()),
            ],
            b"hello",
        );
        assert_eq!(got, Ok(want));
        let chunked = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n2;x\r\nlo\r\n0\r\nT: 1\r\n\r\n";
        let got = read(chunked.as_bytes()).expect("a response");
        let f = crate::wire::fields(&got).expect("fields");
        assert_eq!(
            f[..5],
            [&b"ok"[..], b"200", b"1", b"transfer-encoding", b"chunked"]
        );
        assert_eq!(f[5], b"hello");
        let closed =
            read(b"HTTP/1.0 404 Nope\nB: 2\nb: 3\nA: 1\nSet-Cookie: x\n\nbye").expect("a response");
        let f = crate::wire::fields(&closed).expect("fields");
        assert_eq!(
            f,
            [&b"ok"[..], b"404", b"2", b"a", b"1", b"b", b"2, 3", b"bye"]
        );
        assert_eq!(
            read(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort"),
            Err(Fail::Unreachable)
        );
        assert_eq!(read(b"SMTP 220\r\n\r\n"), Err(Fail::BadResponse));
        // A body is bytes, text or not.
        let bytes = read(b"HTTP/1.1 200 OK\r\n\r\n\xff").expect("a response");
        let f = crate::wire::fields(&bytes).expect("fields");
        assert_eq!(f, [&b"ok"[..], b"200", b"0", b"\xff"]);
    }
}
