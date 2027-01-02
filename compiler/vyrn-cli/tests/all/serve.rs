//! Tests `vyrn serve`: spawns the real binary and drives it with raw
//! `TcpStream` requests.
//!
//! The server runs with `--port 0` and names the port it got on stderr; it holds
//! the listener from the moment the OS assigns it, so the harness must never pick
//! a port itself. A `Drop` guard kills the child.

use crate::common;
use crate::serving;
use vyrn_cli::wasmrun::custom_section;
use vyrn_lower::profile::Profile;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SERVER_SRC: &str = r#"
let mut hits: Int64 = 0

fn main() -> Int64 {
    print("server up")
    return 0
}

fn handle(req: Request) -> Response {
    hits = hits + 1
    if req.path == "/health" {
        return Response.text(200, "text/plain", "ok")
    }
    if req.path == "/boom" {
        let z = hits - hits
        let bad = hits / z
        return Response.text(200, "text/plain", bad.toString())
    }
    return Response.text(200, "text/plain", "hits=\{hits.toString()}")
}
import { print } from "std/io"
import { Request, Response } from "std/http"
"#;

/// A running `vyrn serve` child plus drained stdout/stderr buffers. Dropping
/// `server` kills the process, so a panicking test never leaks a listening
/// server.
struct Serve {
    server: serving::Server,
    stdout: Arc<Mutex<String>>,
    stderr: Arc<Mutex<String>>,
    // Kept alive for the process's lifetime.
    _files: Vec<TempFile>,
}

/// A temp file that deletes itself on drop.
struct TempFile {
    path: std::path::PathBuf,
}

/// Writes `src` to a path unique per process and call. Not a timestamp: the
/// Windows clock is coarse enough that two tests read the same one and share a file.
fn write_temp_source(src: &str) -> TempFile {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("vyrn-serve-{}-{n}.vyrn", std::process::id()));
    std::fs::write(&path, src).expect("write temp server");
    TempFile { path }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn wait_for(acc: &Arc<Mutex<String>>, needle: &str, timeout: Duration) -> String {
    let start = Instant::now();
    loop {
        {
            let s = acc.lock().unwrap();
            if s.contains(needle) {
                return s.clone();
            }
        }
        if start.elapsed() > timeout {
            let s = acc.lock().unwrap();
            panic!("timed out waiting for {needle:?}; captured so far:\n{}", *s);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn start_server_on(src: &str, extra: &[&str]) -> Serve {
    let file = write_temp_source(src);
    let mut cmd = common::vyrn();
    cmd.arg("serve").arg(&file.path).args(extra);
    listening(&mut cmd, vec![file])
}

/// The two hosts of a program whose root has a `handle` and no `main`: `vyrn serve`, and
/// the native binary `vyrn build` makes of it.
fn servers(src: &str) -> [Serve; 2] {
    [start_server_on(src, &[]), native(src, &[])]
}

/// The two hosts of a program whose `main` serves: `vyrn run`, and its native binary.
fn programs(src: &str) -> [Serve; 2] {
    let file = write_temp_source(src);
    let mut run = common::vyrn();
    run.arg("run").arg(&file.path);
    [listening(&mut run, vec![file]), native(src, &[])]
}

/// The native binary of `src`, started with `args`.
fn native(src: &str, args: &[&str]) -> Serve {
    let file = write_temp_source(src);
    let exe = TempFile {
        path: file.path.with_extension(std::env::consts::EXE_EXTENSION),
    };
    let built = common::vyrn()
        .arg("build")
        .arg(&file.path)
        .arg("-o")
        .arg(&exe.path)
        .output()
        .expect("run vyrn build");
    let said = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{said}");
    listening(Command::new(&exe.path).args(args), vec![file, exe])
}

/// Starts `cmd` on a free port and waits until it listens.
fn listening(cmd: &mut Command, files: Vec<TempFile>) -> Serve {
    let mut child = cmd
        .args(["--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the server");

    let stdout = serving::drain(child.stdout.take().unwrap());
    let stderr = serving::drain(child.stderr.take().unwrap());
    let (out, err) = (stdout.0.clone(), stderr.0.clone());
    // The accept loop is live once the banner prints. The wait is long because a
    // saturated machine starts the child slowly; a green run never waits it out.
    let port = serving::wait_for_port(&mut child, stdout, stderr, Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("{e}"));
    Serve {
        server: serving::Server { child, port },
        stdout: out,
        stderr: err,
        _files: files,
    }
}

fn start_server() -> Serve {
    start_server_on(SERVER_SRC, &[])
}

/// Sends a raw request, reads the whole `Connection: close` response, and returns
/// (status line, body).
fn request(port: u16, raw: &str) -> (String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.write_all(raw.as_bytes()).expect("write request");
    stream.flush().ok();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).expect("read response");
    let (head, body) = resp.split_once("\r\n\r\n").unwrap_or((resp.as_str(), ""));
    let status = head.lines().next().unwrap_or("").to_string();
    (status, body.to_string())
}

fn get(port: u16, path: &str) -> (String, String) {
    request(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

/// A guard in front of a page router: no spelling of a path passes the guard and
/// still reaches the page behind it. The access line names the target as it came.
#[test]
fn no_spelling_of_a_path_passes_a_guard_and_reaches_its_page() {
    let dir = common::scratch("serve-guard");
    let page = |text: &str| {
        format!(
            "import {{ text, Html }} from \"std/html\"\n\
             export fn page() -> Html {{\n    return text(\"{text}\")\n}}\n"
        )
    };
    std::fs::create_dir_all(dir.join("pages/admin")).unwrap();
    std::fs::create_dir_all(dir.join("pages/area")).unwrap();
    for (name, text) in [
        ("pages/index.vyrn", page("open page")),
        ("pages/admin/index.vyrn", page("SECRET")),
        ("pages/admin/secrets.vyrn", page("SECRET")),
        ("pages/area/secrets.vyrn", page("SECRET")),
        (
            "server.vyrn",
            r#"import { pages } from "std/web/pages"
import { route } from pages("./pages")
import { Request, Response } from "std/http"

fn handle(req: Request) -> Response {
    if req.path == "/admin" || req.path == "/admin/secrets" || req.path =~ "/area.*" {
        return Response.text(403, "text/plain", "\{req.path} \{req.query}")
    }
    return route(req)
}
"#
            .to_string(),
        ),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut cmd = common::vyrn();
    cmd.arg("serve").arg(dir.join("server.vyrn"));
    let s = listening(&mut cmd, Vec::new());
    let asked = [
        ("/", 200),
        ("/?q=1", 200),
        ("/admin", 403),
        ("/admin?", 403),
        ("/admin?a=b", 403),
        ("/%61dmin", 403),
        ("/%61dmi%6E?x", 403),
        ("/admin/secrets?x", 403),
        ("/area/secrets", 403),
        ("/%61rea/secrets", 403),
        ("/admin/", 404),
        ("//admin", 404),
        ("/admin//secrets", 404),
        ("//admin/secrets", 404),
        ("//area/secrets", 404),
        ("/%2561dmin", 404),
        ("http://localhost/%61dmin", 403),
    ];
    let mut wrong = String::new();
    for (target, status) in asked {
        let (line, body) = get(s.server.port, target);
        if !line.contains(&format!(" {status} ")) || body.contains("SECRET") {
            wrong += &format!("{target}: {line}, not {status}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
    for (target, status) in asked {
        let line = format!("GET {target} -> {status}\n");
        wait_for(&s.stderr, &line, Duration::from_secs(10));
    }
    let (_, body) = get(s.server.port, "/%61dmin?a=b?c");
    assert_eq!(body, "/admin a=b?c");
}

/// A server that answers a request's bytes reversed, and its cookies apart.
const BYTES_SRC: &str = r#"
fn handle(req: Request) -> Response {
    let mut back: Array<UInt8> = []
    let mut i = req.body.length
    while i > 0 {
        i = i - 1
        back.push(req.body[i])
    }
    return Response.bytes(200, "application/octet-stream", back)
        .with("Set-Cookie", "a=1")
        .with("Set-Cookie", "b=2")
}
import { Request, Response } from "std/http"
"#;

/// A body crosses both ways as bytes, NUL and invalid UTF-8 included, and a
/// repeated header name keeps its lines.
#[test]
fn a_body_is_bytes_and_a_header_repeats() {
    for s in servers(BYTES_SRC) {
        let mut stream = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
        stream
            .write_all(
                b"POST / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 4\r\n\r\n\x00\x89P\xff",
            )
            .expect("write request");
        let mut got = Vec::new();
        stream.read_to_end(&mut got).expect("read response");
        let text = String::from_utf8_lossy(&got).to_string();
        assert!(got.ends_with(b"\r\n\r\n\xffP\x89\x00"), "{text}");
        assert!(text.contains("\r\nContent-Length: 4\r\n"), "{text}");
        assert!(
            text.contains("\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\n"),
            "{text}"
        );
    }
}

/// The next whole response on `s`, which keeps its connection.
fn next_response(s: &mut TcpStream) -> String {
    let mut got = Vec::new();
    let mut b = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        assert_eq!(s.read(&mut b).expect("read a head"), 1, "the end");
        got.push(b[0]);
    }
    let head = String::from_utf8(got).expect("a head");
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .map_or(0, |n| n.parse().expect("a length"));
    let mut body = vec![0; length];
    s.read_exact(&mut body).expect("read a body");
    head + &String::from_utf8(body).expect("a text")
}

/// A connection carries one request after another, those sent before the
/// answer to the last one included, until the client says it is the last.
#[test]
fn a_connection_carries_many_requests() {
    let src = r#"
fn handle(req: Request) -> Response {
    if req.path == "/trap" {
        panic("no")
    }
    return Response.text(200, "text/plain", req.path + String.fromBytesOr(req.body, "?"))
}
import { panic } from "std/assert"
import { Request, Response } from "std/http"
"#;
    for s in servers(src) {
        let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
        c.set_read_timeout(Some(Duration::from_secs(20)))
            .expect("a limit");
        let post = |path: &str, body: &str, more: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n{more}\r\n{body}",
                body.len()
            )
        };
        c.write_all(post("/a", "1", "").as_bytes()).expect("write");
        let first = next_response(&mut c);
        assert!(first.ends_with("\r\n\r\n/a1"), "{first}");
        assert!(!first.contains("Connection:"), "{first}");
        // An empty line between two requests is no request.
        c.write_all(b"\r\n\r\n").expect("write");
        c.write_all(("\r\n".to_string() + &post("/l", "0", "")).as_bytes())
            .expect("write");
        assert!(next_response(&mut c).ends_with("\r\n\r\n/l0"));
        c.write_all(b"\r").expect("write");
        std::thread::sleep(Duration::from_millis(100));
        c.write_all(("\n".to_string() + &post("/m", "0", "")).as_bytes())
            .expect("write");
        assert!(next_response(&mut c).ends_with("\r\n\r\n/m0"));
        // A client may ask before it sends a body.
        let asks = "POST /ask HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\n\
                    Expect: 100-continue\r\n\r\n";
        c.write_all(asks.as_bytes()).expect("write");
        assert_eq!(next_response(&mut c), "HTTP/1.1 100 Continue\r\n\r\n");
        c.write_all(b"!").expect("write");
        assert!(next_response(&mut c).ends_with("\r\n\r\n/ask!"));
        // Two whole requests and the start of a third in one write.
        let last = post("/d", "4", "Connection: close\r\n");
        let (start, rest) = last.split_at(20);
        let sent = post("/b", "22", "") + &post("/trap", "", "") + start;
        c.write_all(sent.as_bytes()).expect("write");
        assert!(next_response(&mut c).ends_with("\r\n\r\n/b22"));
        let trapped = next_response(&mut c);
        assert!(trapped.starts_with("HTTP/1.1 500 "), "{trapped}");
        c.write_all(rest.as_bytes()).expect("write");
        let mut end = String::new();
        c.read_to_string(&mut end).expect("read to the end");
        assert!(end.contains("\r\nConnection: close\r\n"), "{end}");
        assert!(end.ends_with("\r\n\r\n/d4"), "{end}");
    }
}

/// Requests that come together cost what they do apart: what is left of a packet is
/// not moved for each. The margin is for a busy machine, and a cost that grows with
/// the square of their number is 10 times over.
#[test]
fn requests_that_come_together_cost_what_they_do_apart() {
    let s = start_server();
    let takes = |connections: usize, each: usize| {
        let from = Instant::now();
        for _ in 0..connections {
            let c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
            let asks = "GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n".repeat(each - 1)
                + "GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
            let mut answers = String::new();
            std::thread::scope(|t| {
                t.spawn(|| (&c).write_all(asks.as_bytes()).expect("write"));
                (&c).read_to_string(&mut answers).expect("read to the end");
            });
            assert_eq!(answers.matches("HTTP/1.1 200 ").count(), each);
        }
        from.elapsed()
    };
    let apart = takes(32, 1000);
    let together = takes(1, 32000);
    assert!(together < 5 * apart, "{together:?} against {apart:?}");
}

/// A page of another origin sends a server no change and opens no WebSocket, on a public
/// address as on the loopback one, unless `trusts` names it.
#[test]
fn a_page_of_another_origin_changes_nothing_and_opens_no_socket() {
    let src = r#"
import { Request, Response } from "std/http"
import { SocketRoute, mount } from "std/web/routes"
import { ws } from "std/web/live-routes"
import { WebSocket } from "std/web/websocket"
import { serveArgs } from "std/web/server"

fn talk(client: WebSocket, req: Request, ps: Map<String, String>) {}

fn sockets() -> Array<SocketRoute> {
    return [ws("/talk", talk)]
}

fn handle(req: Request) -> Response {
    return mount(req, [], [], sockets()) ?? Response.text(200, "text/plain", "changed")
}

fn main() -> Int64 {
    return await serveArgs(
        handle,
        (req, origin) -> origin == "https://login.example" && req.path == "/login",
    )
}
"#;
    let form = "Content-Type: application/x-www-form-urlencoded\r\n";
    let text = "Content-Type: text/plain\r\n";
    let upgrade = "Connection: Upgrade\r\nUpgrade: websocket\r\n\
                   Sec-WebSocket-Version: 13\r\n\
                   Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let evil = "Origin: https://evil.example\r\n";
    let sibling = "Origin: http://localhost:1\r\n";
    let login = "Origin: https://login.example\r\n";
    let own = "Origin: http://{host}\r\n";
    let cross = "Sec-Fetch-Site: cross-site\r\n";
    let same = "Sec-Fetch-Site: same-origin\r\n";
    let asked: [(&str, &str, &[&str], u16); 15] = [
        (
            "a form of another site",
            "POST /",
            &[form, evil, cross],
            403,
        ),
        ("text of another site", "POST /", &[text, evil, cross], 403),
        (
            "a browser that names no origin",
            "POST /",
            &[form, cross],
            403,
        ),
        ("another site without HTTPS here", "DELETE /", &[evil], 403),
        (
            "a page without an origin",
            "POST /",
            &[form, "Origin: null\r\n"],
            403,
        ),
        (
            "a sibling",
            "POST /",
            &[form, sibling, "Sec-Fetch-Site: same-site\r\n"],
            403,
        ),
        ("a link of another site", "GET /", &[cross], 200),
        ("the own page", "POST /", &[form, own, same], 200),
        ("the own page without HTTPS", "POST /", &[form, own], 200),
        ("no browser", "POST /", &[form], 200),
        ("a trusted site", "POST /login", &[form, login, cross], 200),
        (
            "a trusted site elsewhere",
            "POST /",
            &[form, login, cross],
            403,
        ),
        (
            "a socket of another site",
            "GET /talk",
            &[upgrade, evil],
            403,
        ),
        (
            "a socket of the own page",
            "GET /talk",
            &[upgrade, own],
            101,
        ),
        ("a socket of no browser", "GET /talk", &[upgrade], 101),
    ];
    let mut wrong = String::new();
    for address in ["127.0.0.1", "0.0.0.0"] {
        let file = write_temp_source(src);
        let mut run = common::vyrn();
        run.arg("run").arg(&file.path).args(["--host", address]);
        let s = listening(&mut run, vec![file]);
        let port = s.server.port;
        for (who, line, headers, want) in asked {
            let host = format!("localhost:{port}");
            let headers = headers.concat().replace("{host}", &host);
            let mut client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            write!(client, "{line} HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n").expect("ask");
            let mut status = String::new();
            BufReader::new(client)
                .read_line(&mut status)
                .expect("read the answer");
            let status = status.trim_end();
            if !status.starts_with(&format!("HTTP/1.1 {want} ")) {
                wrong += &format!("{address}, {who}: {status}, not {want}\n");
            }
        }
    }
    assert_eq!(wrong, "");
}

/// A program may run two servers, and each answers with its own handler.
#[test]
fn two_servers_answer_each_with_its_own_handler() {
    let src = r#"
fn open(req: Request) -> Response {
    return Response.text(200, "text/plain", "open")
}
fn inner(req: Request) -> Response {
    return Response.text(200, "text/plain", "inner")
}
fn first() -> Int64 {
    return await serve(open, Listen { host: "127.0.0.1", port: 0 })
}
fn second() -> Int64 {
    return await serve(inner, Listen { host: "127.0.0.1", port: 0 })
}
fn main() -> Int64 {
    let ended = await both(fork first(), fork second())
    return ended.first + ended.second
}
import { Request, Response } from "std/http"
import { both } from "std/task"
import { Listen, serve } from "std/web/server"
"#;
    for s in programs(src) {
        let ports = || {
            let said = s.stderr.lock().unwrap();
            let whole = said.rsplit_once('\n').map_or("", |(lines, _)| lines);
            let ports = whole
                .lines()
                .filter_map(|l| l.rsplit_once(':')?.1.parse().ok());
            ports.collect::<Vec<u16>>()
        };
        let from = Instant::now();
        while ports().len() < 2 {
            assert!(from.elapsed() < Duration::from_secs(20), "one listens");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut said: Vec<String> = ports().iter().map(|p| get(*p, "/").1).collect();
        said.sort();
        assert_eq!(said, ["inner", "open"]);
    }
}

/// `vyrn serve` keeps its port for the root's `handle`: a server that the program
/// starts later listens at its own.
#[test]
fn a_second_server_does_not_share_the_port_of_the_command() {
    let src = r#"
fn handle(req: Request) -> Response {
    if req.path == "/start" {
        let t = fork second()
        drop t
    }
    return Response.text(200, "text/plain", "open")
}
fn inner(req: Request) -> Response {
    return Response.text(200, "text/plain", "inner")
}
fn second() -> Int64 {
    return await serve(inner, Listen { host: "127.0.0.1", port: 0 })
}
import { Request, Response } from "std/http"
import { Listen, serve } from "std/web/server"
"#;
    let s = start_server_on(src, &[]);
    get(s.server.port, "/start");
    wait_for(&s.stderr, "listening on", Duration::from_secs(20));
    for _ in 0..4 {
        assert_eq!(get(s.server.port, "/").1, "open");
    }
}

/// The system tells a native server once that a connection has news. Bytes that came while
/// the handler waited, room after an answer larger than the connection takes at once, and
/// an end that came with the last bytes are all met without being told again.
#[test]
fn a_connection_meets_news_that_came_before_it_waited() {
    let src = r#"
fn handle(req: Request) -> Response {
    if req.path == "/wait" {
        await sleep(Duration.millis(200))
    }
    let n = if req.path == "/large" { 6000000 } else { 1 }
    return Response.text(200, "text/plain", "x".repeat(n))
}
import { sleep } from "std/task"
import { Duration } from "std/time/duration"
import { Request, Response } from "std/http"
"#;
    for s in servers(src) {
        let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
        c.set_read_timeout(Some(Duration::from_secs(20)))
            .expect("a limit");
        let get = |path: &str, size: usize| {
            let head = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nX: ");
            let pad = "p".repeat(size - head.len() - 4);
            format!("{head}{pad}\r\n\r\n")
        };
        c.write_all(get("/wait", 1024).as_bytes()).expect("write");
        std::thread::sleep(Duration::from_millis(50));
        let many = get("/", 1024).repeat(64) + &get("/large", 1024).repeat(2);
        c.write_all(many.as_bytes()).expect("write");
        std::thread::sleep(Duration::from_millis(500));
        for k in 0..67 {
            let got = next_response(&mut c);
            let least = if k > 64 { 6_000_000 } else { 1 };
            assert!(got.starts_with("HTTP/1.1 200 ") && got.len() > least, "{k}");
        }
        c.write_all(get("/", 1024).as_bytes()).expect("write");
        c.shutdown(std::net::Shutdown::Write).expect("no more");
        let mut got = String::new();
        c.read_to_string(&mut got).expect("read to the end");
        assert!(got.ends_with("\r\n\r\nx"), "{got}");
    }
}

/// A wait never ends before its time, though the host counts milliseconds: 100
/// waits of 0.9 ms take 90 at least. A server refuses a limit of no time, and a
/// sum of durations past what one holds traps.
#[test]
fn a_duration_is_waited_out_and_refused_where_it_cannot_be_one() {
    let dir = std::env::temp_dir().join(format!("vyrn_durations_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.vyrn");
    std::fs::write(
        &file,
        r#"import { Duration } from "std/time/duration"
import { print } from "std/io"
import { Response } from "std/http"
import { Limits, Listen, serveWithin, usualLimits } from "std/web/server"
import { sleep } from "std/task"
import { monotonic } from "std/time"

fn main() -> Int64 {
    let start = monotonic()
    for i in 0..100 {
        await sleep(Duration.micros(900))
    }
    print(monotonic() - start >= Duration.millis(90))
    let usual = usualLimits()
    let none = Limits { body: 1, request: Duration.nanos(0), idle: usual.idle.copy(), stop: usual.stop.copy(), write: usual.write.copy() }
    print(await serveWithin(req -> Response.text(200, "text/plain", ""), Listen { host: "127.0.0.1", port: 0 }, none))
    print(Duration.days(106751) + Duration.days(106751))
    return 0
}
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "true\n1\n", "{err}");
    assert!(
        err.contains("`request`, `idle` and `write` must be longer than 0 s"),
        "{err}"
    );
    assert!(err.contains("a duration is at most 292 years"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server program refuses an argument it does not know, and lists those it does.
#[test]
fn a_server_refuses_an_unknown_argument() {
    let file = write_temp_source(
        "import { Request, Response } from \"std/http\"\n\
         fn handle(req: Request) -> Response { return Response.text(200, \"text/plain\", \"\") }\n",
    );
    let run = |args: &[&str]| {
        let mut c = common::vyrn();
        c.arg("run").arg(&file.path).args(args);
        c.output().expect("run vyrn run")
    };
    let out = run(&["--prot", "80", "--port", "70000"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).replace('\r', ""),
        "error: unknown option `--prot`\nerror: unexpected argument `80`\n\
         error: option `--port` expects a number, 0 to 65535\n"
    );
    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--max-body <value>"));
}

/// A form's file reaches the handler whole, up to the limit the command line
/// sets on a body.
#[test]
fn a_native_server_takes_an_upload_up_to_its_limit() {
    let src = r#"
fn handle(req: Request) -> Response {
    match formOf(req) {
        Ok(form) => {
            if let Some(f) = form.file("photo") {
                let last = f.content[f.content.length - 1]
                return Response.text(200, "text/plain", "\{f.fileName} \{f.content.length} \{last}")
            }
            return Response.text(200, "text/plain", "no file")
        },
        Err(e) => {
            return Response.text(e.status, "text/plain", e.why)
        },
    }
}
import { formOf } from "std/web/forms"
import { Request, Response } from "std/http"
"#;
    let s = native(src, &["--max-body", "10000000"]);
    let upload = |size: usize| {
        let mut body = b"--x\r\nContent-Disposition: form-data; name=\"photo\"; \
            filename=\"a.png\"\r\n\r\n"
            .to_vec();
        body.resize(body.len() + size - 1, 0);
        body.extend(b"\xff\r\n--x--\r\n");
        let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
        write!(
            c,
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; \
             boundary=x\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .expect("write");
        // A refused body may be cut short.
        let _ = c.write_all(&body);
        next_response(&mut c)
    };
    let took = upload(9_000_000);
    assert!(took.ends_with("\r\n\r\na.png 9000000 255"), "{took}");
    let refused = upload(10_000_000);
    assert!(refused.starts_with("HTTP/1.1 413 "), "{refused}");
}

/// A client that takes no byte of its answer for as long as `Limits.write` says loses
/// its connection. One that takes longer for the whole, a little at a time, gets it all.
#[test]
fn a_client_that_takes_nothing_is_cut_and_a_slow_one_is_not() {
    const BODY: usize = 24 << 20;
    let src = r#"
fn answer(req: Request) -> Response {
    if req.path == "/open" {
        return Response.text(200, "text/plain", serverStats().connections.toString())
    }
    return Response.text(200, "text/plain", "a".repeat(25165824))
}
fn main() -> Int64 {
    let usual = usualLimits()
    return await serveWithin(
        answer,
        Listen { host: "127.0.0.1", port: 0 },
        Limits {
            body: usual.body,
            request: usual.request.copy(),
            idle: usual.idle.copy(),
            stop: usual.stop.copy(),
            write: Duration.seconds(1),
        },
    )
}
import { Duration } from "std/time/duration"
import { Request, Response } from "std/http"
import { Limits, Listen, serveWithin, serverStats, usualLimits } from "std/web/server"
"#;
    for s in programs(src) {
        let port = s.server.port;
        let ask = || {
            let mut c = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            write!(
                c,
                "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            .expect("write");
            c
        };
        let deaf = ask();
        let mut slow = ask();
        let (mut got, mut piece) = (0, vec![0; 1 << 20]);
        loop {
            match slow.read(&mut piece).expect("its next bytes") {
                0 => break,
                n => got += n,
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        assert!(got > BODY, "{got} bytes");
        let from = Instant::now();
        while get(port, "/open").1 != "1" {
            assert!(from.elapsed() < Duration::from_secs(20), "it is held");
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(deaf);
    }
}

/// A client that stops in a request is told so. One that sends a large body for longer than
/// `Limits.request`, a mebibyte of it in time, is answered.
#[test]
fn a_slow_request_is_answered_408_and_a_long_upload_is_taken() {
    let src = r#"
fn answer(req: Request) -> Response {
    return Response.text(200, "text/plain", req.body.length.toString())
}
fn main() -> Int64 {
    let usual = usualLimits()
    return await serveWithin(
        answer,
        Listen { host: "127.0.0.1", port: 0 },
        Limits {
            body: usual.body,
            request: Duration.seconds(1),
            idle: usual.idle.copy(),
            stop: usual.stop.copy(),
            write: usual.write.copy(),
        },
    )
}
import { Duration } from "std/time/duration"
import { Request, Response } from "std/http"
import { Limits, Listen, serveWithin, usualLimits } from "std/web/server"
"#;
    for s in programs(src) {
        let upload = |length: usize, piece: usize| {
            let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
            write!(c, "PUT /u HTTP/1.1\r\nHost: localhost\r\n").expect("write");
            write!(c, "Content-Length: {length}\r\nConnection: close\r\n\r\n").expect("write");
            let from = Instant::now();
            let mut sent = 0;
            // A write fails once the server answered and closed.
            while sent < length && c.write_all(&vec![b'a'; piece]).is_ok() {
                sent += piece;
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut got = Vec::new();
            c.read_to_end(&mut got).ok();
            (String::from_utf8_lossy(&got).into_owned(), from.elapsed())
        };
        let (long, took) = upload(4 << 20, 1 << 18);
        assert!(took > Duration::from_millis(1500), "{took:?}");
        assert!(long.ends_with("\r\n\r\n4194304"), "{long}");
        let (slow, _) = upload(50, 1);
        wait_for(&s.stderr, "PUT /u -> 408", Duration::from_secs(5));
        // A byte that came after the answer may reset the connection before it is read.
        assert!(
            slow.is_empty() || slow.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
            "{slow}"
        );
        let (_, head) = request_raw(s.server.port, "GET / HTTP/1.1\r\nHost");
        assert!(
            head.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
            "{head}"
        );
    }
}

/// A page of metrics counts what the server answered, with the program's own.
#[test]
fn a_server_counts_its_answers() {
    let src = r#"
fn handle(req: Request) -> Response {
    if req.path == "/metrics" {
        return metricsPage()
    }
    views.add()
    return Response.text(if req.path == "/" { 200 } else { 404 }, "text/plain", "")
}
let views = Counter.of("views_total", "Pages shown")
import { Counter, metricsPage } from "std/metrics"
import { Request, Response } from "std/http"
"#;
    let s = start_server_on(src, &[]);
    for path in ["/", "/a", "/b"] {
        get(s.server.port, path);
    }
    let (_, page) = get(s.server.port, "/metrics");
    for line in [
        "http_connections 1",
        "http_requests_active 1",
        "http_requests_total{code=\"200\"} 1",
        "http_requests_total{code=\"404\"} 2",
        "http_handler_seconds_count 3",
        "# TYPE views_total counter",
    ] {
        assert!(page.lines().any(|l| l == line), "{line} in {page}");
    }
}

/// SIGTERM ends a connection that waits for a request, waits for the handler of
/// one that has one, cancels a handler that outlasts the limit, and exits with 0.
#[cfg(unix)]
#[test]
fn a_server_that_is_asked_to_stop_answers_what_it_has() {
    let src = r#"
fn handle(req: Request) -> Response {
    if req.path == "/slow" {
        await sleep(Duration.seconds(1))
    }
    if req.path == "/never" {
        await sleep(Duration.minutes(10))
    }
    return Response.text(200, "text/plain", "done")
}
import { Duration } from "std/time/duration"
import { sleep } from "std/task"
import { Request, Response } from "std/http"
"#;
    let stops = |mut s: Serve| {
        let ask = |path: &str| {
            let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
            let limit = Some(Duration::from_secs(60));
            c.set_read_timeout(limit).expect("a limit");
            write!(c, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("write");
            c
        };
        let mut idle = ask("/");
        assert!(next_response(&mut idle).ends_with("\r\n\r\ndone"));
        let (mut slow, mut never) = (ask("/slow"), ask("/never"));
        std::thread::sleep(Duration::from_millis(300));
        let id = s.server.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &id]).status();
        assert!(sent.expect("run kill").success());
        let rest = |c: &mut TcpStream| {
            let mut got = String::new();
            c.read_to_string(&mut got).expect("read to the end");
            got
        };
        assert_eq!(rest(&mut idle), "");
        let slow = rest(&mut slow);
        assert!(slow.starts_with("HTTP/1.1 200 "), "{slow}");
        assert!(slow.contains("\r\nConnection: close\r\n"), "{slow}");
        let never = rest(&mut never);
        assert!(never.starts_with("HTTP/1.1 503 "), "{never}");
        assert_eq!(s.server.child.wait().expect("its end").code(), Some(0));
    };
    let [served, native] = servers(src);
    std::thread::scope(|t| {
        t.spawn(|| stops(served));
        t.spawn(|| stops(native));
    });
}

#[test]
fn module_state_persists_across_requests() {
    let s = start_server();
    let (_, b1) = get(s.server.port, "/");
    let (_, b2) = get(s.server.port, "/");
    let (_, b3) = get(s.server.port, "/");
    assert_eq!(b1, "hits=1", "first request");
    assert_eq!(b2, "hits=2", "second request (state persisted)");
    assert_eq!(b3, "hits=3", "third request (state persisted)");
}

/// The loader renames the root's `handle` apart from an imported one; the
/// server still finds the root's by the name it wrote.
#[test]
fn handle_is_found_when_an_import_also_declares_one() {
    let lib = format!("vyrn-serve-lib-{}", std::process::id());
    let lib_file = TempFile {
        path: std::env::temp_dir().join(format!("{lib}.vyrn")),
    };
    let lib_src = r#"
export fn twice(n: Int64) -> Int64 { return n * 2 }
export fn handle<T>(x: consume T) -> T { return x }
"#;
    std::fs::write(&lib_file.path, lib_src).expect("write lib");
    let src = r#"
import { twice } from "./LIB"
fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "\{twice(2)}")
}
import { Request, Response } from "std/http"
"#;
    let s = start_server_on(&src.replace("LIB", &lib), &[]);
    assert_eq!(get(s.server.port, "/").1, "4");
}

#[test]
fn handler_trap_yields_500_and_server_survives() {
    let s = start_server();
    let (status, body) = get(s.server.port, "/boom");
    assert_eq!(
        status, "HTTP/1.1 500 Internal Server Error",
        "trap -> 500 status"
    );
    assert_eq!(body, "internal error", "trap -> generic 500 body");

    let err = wait_for(&s.stderr, "division by zero", Duration::from_secs(5));
    assert!(
        err.contains("error: division by zero"),
        "trap logged to stderr:\n{err}"
    );

    let (status, body) = get(s.server.port, "/health");
    assert_eq!(status, "HTTP/1.1 200 OK", "server survived the trap");
    assert_eq!(body, "ok");
}

/// A trap abandons the handler's frames and open regions. Each `/trap` holds
/// one of the 64 regions when it traps, so a leak fails by the 65th request.
/// Each `/deep` overflows the stack, and the instance answers after it.
#[test]
fn trapped_requests_give_back_their_stack_and_regions() {
    let src = r#"
fn down(n: Int64, boom: Bool) -> Int64 {
    if n == 0 {
        region {
            if boom { panic("boom") }
        }
        return 0
    }
    return down(n - 1, boom) + 1
}

fn deeper(n: Int64) -> Int64 {
    return (deeper(n + 1) * 31 + n) % 1000003
}

fn handle(req: Request) -> Response {
    let n = if req.path == "/overflow" { deeper(0) } else { 300 }
    let got = down(n, req.path == "/trap")
    return Response.text(200, "text/plain", got.toString())
}
import { panic } from "std/assert"
import { Request, Response } from "std/http"
"#;
    for s in servers(src) {
        for _ in 0..65 {
            let (status, _) = get(s.server.port, "/trap");
            assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
        }
        for _ in 0..3 {
            let (status, _) = get(s.server.port, "/overflow");
            assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
        }
        let (status, body) = get(s.server.port, "/deep");
        // The server's lines may reach this side after its answers do.
        let err = wait_for(
            &s.stderr,
            vyrn_frontend::trap::STACK_EXHAUSTED,
            Duration::from_secs(5),
        );
        assert_eq!(status, "HTTP/1.1 200 OK", "stderr:\n{err}");
        assert_eq!(body, "300");
    }
}

/// A server keeps its instance after a trap. A function that had module state as a `modify`
/// argument and moved its block leaves the new block there, so the next request reads what the
/// failed one wrote, not freed memory.
#[test]
fn a_trap_in_a_function_that_grows_module_state_leaves_it_whole() {
    let src = r#"
type Box = { items: Array<Int64>, n: Int64 }

let mut xs: Array<Int64> = []
let mut box: Box = Box { items: [], n: 0 }
let mut names: Map<String, Int64> = [:]
let mut rows: Array<Array<Int64>> = []

fn checked(n: Int64) -> Int64 {
    if n == 13 { panic("thirteen") }
    return n
}

fn grow(v: modify Array<Int64>) {
    for i in 0..30 { v.push(checked(i)) }
}

fn pass(v: modify Array<Int64>) { grow(v) }

fn growMap(m: modify Map<String, Int64>) {
    for i in 0..30 { m["key \{i}"] = checked(i) }
}

fn sum(v: Array<Int64>) -> Int64 {
    let mut s = 0
    for x in v { s += x }
    return s
}

fn handle(req: Request) -> Response {
    match req.path {
        "/fill" => {
            xs = [100, 200]
            box = Box { items: [100, 200], n: 0 }
            names = ["a": 100, "b": 200]
            rows = [[1], [100, 200]]
        }
        "/array" => { grow(xs) }
        "/passed" => { pass(xs) }
        "/field" => { pass(box.items) }
        "/element" => { pass(rows[1]) }
        "/map" => { growMap(names) }
        _ => {
            // Blocks of every size a freed one could have, so a stale pointer reads these.
            let mut all: Array<Array<Int64>> = []
            for i in 0..60 {
                let mut a: Array<Int64> = []
                for j in 0..i { a.push(7777) }
                all.push(a)
            }
        }
    }
    let mut m = 0
    for k in names { m += names[k] ?? 0 }
    let arrays = "\{sum(xs)} \{sum(box.items)} \{sum(rows[1])}"
    return Response.text(200, "text/plain", "\{arrays} \{m}")
}
import { panic } from "std/assert"
import { Request, Response } from "std/http"
"#;
    for s in servers(src) {
        for (path, left) in [
            ("/array", "378 300 300 300"),
            ("/passed", "378 300 300 300"),
            ("/field", "300 378 300 300"),
            ("/element", "300 300 378 300"),
            ("/map", "300 300 300 378"),
        ] {
            assert_eq!(get(s.server.port, "/fill").1, "300 300 300 300");
            let (status, _) = get(s.server.port, path);
            assert_eq!(status, "HTTP/1.1 500 Internal Server Error", "{path}");
            for _ in 0..3 {
                assert_eq!(get(s.server.port, "/state").1, left, "{path}");
            }
        }
    }
}

#[test]
fn garbage_request_yields_400_without_reaching_vyrn() {
    let s = start_server();
    let (status, body) = request(s.server.port, "this is not http\r\n\r\n");
    assert_eq!(status, "HTTP/1.1 400 Bad Request", "garbage -> 400");
    assert_eq!(body, "bad request");
    // The preface of HTTP/2 is no request of HTTP/1.1, and a head has a limit.
    let (status, _) = request(s.server.port, "PRI * HTTP/2.0\r\nHost: x\r\n\r\n");
    assert_eq!(status, "HTTP/1.1 505 HTTP Version Not Supported");
    let long = format!("GET / HTTP/1.1\r\nHost: x\r\na: {}", "b".repeat(66_000));
    let (status, _) = request(s.server.port, &long);
    assert_eq!(status, "HTTP/1.1 431 Request Header Fields Too Large");
    let (status, _) = get(s.server.port, "/health");
    assert_eq!(
        status, "HTTP/1.1 200 OK",
        "server survived the garbage request"
    );
}

/// `vyrn run` of a root with a `handle` and no `main` is the server itself, and a port in
/// use ends it with a line that says so.
#[test]
fn a_root_with_a_handle_alone_runs_as_a_server() {
    let file = write_temp_source(BYTES_SRC);
    let run = || {
        let mut cmd = common::vyrn();
        cmd.arg("run").arg(&file.path);
        cmd
    };
    let s = listening(&mut run(), Vec::new());
    let (status, _) = get(s.server.port, "/");
    assert_eq!(status, "HTTP/1.1 200 OK");
    let second = run()
        .args(["--port", &s.server.port.to_string()])
        .output()
        .expect("run vyrn");
    assert_eq!(second.status.code(), Some(1));
    let said = String::from_utf8_lossy(&second.stderr);
    assert!(
        said.contains("error: cannot listen on 127.0.0.1:"),
        "{said}"
    );
}

/// A body past the server's limit is refused from its header, before it is read.
#[test]
fn an_oversized_body_yields_413() {
    let s = start_server();
    let (status, _) = request(
        s.server.port,
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 99999999999\r\n\r\nabc",
    );
    assert_eq!(status, "HTTP/1.1 413 Content Too Large");
    let (status, _) = get(s.server.port, "/health");
    assert_eq!(status, "HTTP/1.1 200 OK", "server survived the request");
}

#[test]
fn chunked_body_yields_501() {
    let s = start_server();
    let (status, _) = request(
        s.server.port,
        "POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 501 Not Implemented", "chunked -> 501");
}

#[test]
fn post_body_reaches_handle() {
    let s = start_server();
    let (status, body) = request(
        s.server.port,
        "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
    );
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, "hits=1");
}

#[test]
fn main_startup_print_precedes_first_request() {
    let s = start_server();
    // The banner `start_server` waited for prints after `main` runs. Wait rather
    // than read what the drain thread holds, so only a missing line times out.
    wait_for(&s.stdout, "server up", Duration::from_secs(10));
}

/// A `handle` free of module state, the shape the `--workers` isolation gate
/// admits. `main` may print: it runs once, before any worker starts.
const PURE_SERVER_SRC: &str = r#"
fn fib(n: Int64) -> Int64 {
    if n < 2 { return n }
    return fib(n - 1) + fib(n - 2)
}

fn main() -> Int64 {
    print("server up")
    return 0
}

fn handle(req: Request) -> Response {
    if req.path == "/fib" {
        return Response.text(200, "text/plain", fib(20).toString())
    }
    return Response.text(200, "text/plain", "echo:\{req.path}")
}
import { print } from "std/io"
import { Request, Response } from "std/http"
"#;

#[test]
fn workers_answer_concurrent_requests_correctly() {
    let s = start_server_on(PURE_SERVER_SRC, &["--workers", "4"]);
    // Wait for the words: the port has arrived, but the rest of the line need not.
    wait_for(&s.stderr, "with 4 workers", Duration::from_secs(10));

    let port = s.server.port;
    let handles: Vec<_> = (0..8)
        .map(|i| {
            std::thread::spawn(move || {
                if i % 2 == 0 {
                    get(port, "/fib")
                } else {
                    get(port, &format!("/req{i}"))
                }
            })
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let (status, body) = h.join().expect("client thread");
        assert_eq!(status, "HTTP/1.1 200 OK", "request {i} status");
        if i % 2 == 0 {
            assert_eq!(body, "6765", "request {i} computed fib(20)");
        } else {
            assert_eq!(body, format!("echo:/req{i}"), "request {i} echoed its path");
        }
    }

    let out = wait_for(&s.stdout, "server up", Duration::from_secs(10));
    assert_eq!(
        out.matches("server up").count(),
        1,
        "main's print appears exactly once:\n{out}"
    );
}

#[test]
fn workers_survive_a_trap_and_keep_serving() {
    let s = start_server_on(
        r#"
fn handle(req: Request) -> Response {
    if req.path == "/boom" {
        let n = req.body.length
        let z = n - n
        return Response.text(200, "text/plain", (n / z).toString())
    }
    return Response.text(200, "text/plain", "ok")
}
import { Request, Response } from "std/http"
"#,
        &["--workers", "2"],
    );
    let (status, _) = get(s.server.port, "/boom");
    assert_eq!(status, "HTTP/1.1 500 Internal Server Error", "trap -> 500");
    let err = wait_for(&s.stderr, "division by zero", Duration::from_secs(5));
    assert!(
        err.contains("error: division by zero"),
        "canonical wording logged:\n{err}"
    );
    let (status, body) = get(s.server.port, "/health");
    assert_eq!(status, "HTTP/1.1 200 OK", "pool survived the trap");
    assert_eq!(body, "ok");
}

#[test]
fn workers_are_refused_when_handle_touches_module_state() {
    // `bump` puts a hop in the call path the refusal names.
    let src = r#"
let mut hits: Int64 = 0

fn bump() -> Int64 {
    hits = hits + 1
    return hits
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", bump().toString())
}
import { Request, Response } from "std/http"
"#;
    let err = workers_refusal(src);
    assert!(
        err.contains(
            "error: `--workers` needs a `handle` that changes no module state: `handle` -> \
             `bump` changes `hits`, and each worker has a copy of its own — run without \
             `--workers` for one copy"
        ),
        "refusal names the call path:\n{err}"
    );
}

#[test]
fn workers_are_refused_when_handle_reaches_module_state_through_a_function_value() {
    let src = r#"
let mut hits: Int64 = 0

fn bump(x: Int64) -> Int64 {
    hits = hits + x
    return hits
}

fn apply(f: fn(Int64) -> Int64, x: Int64) -> Int64 {
    return f(x)
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", apply(bump, 1).toString())
}
import { Request, Response } from "std/http"
"#;
    let err = workers_refusal(src);
    assert!(
        err.contains("`handle` -> `apply` -> `bump` changes `hits`"),
        "refusal names the call path through the argument:\n{err}"
    );
}

/// State that differs per run, and state only `main` sets, are the same in every worker.
#[test]
fn workers_all_have_the_state_main_left() {
    let s = start_server_on(
        r#"
let secret = randomBytes(8)
let mut greeting: String = "unset"

fn main() -> Int64 {
    greeting = "set by main"
    return 0
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "\{greeting} \{hexEncode(secret)}")
}
import { randomBytes } from "std/crypto"
import { hexEncode } from "std/encoding"
import { Request, Response } from "std/http"
"#,
        &["--workers", "4"],
    );
    wait_for(&s.stderr, "with 4 workers", Duration::from_secs(10));
    let port = s.server.port;
    // Held open together, so several workers answer.
    let asked: Vec<_> = (0..16)
        .map(|_| std::thread::spawn(move || get(port, "/").1))
        .collect();
    let said: Vec<String> = asked.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(said[0].starts_with("set by main "), "{said:?}");
    assert!(said.iter().all(|b| *b == said[0]), "{said:?}");
}

/// The transactions of SQLite that run are the state of one worker, and end in the request.
#[test]
fn workers_take_a_handle_with_a_transaction_of_sqlite() {
    let s = start_server_on(
        r#"
fn kept() -> Result<Int64, SqlError> {
    let db = Sqlite.open(":memory:")?
    return db.transaction(tx -> tx.query(sql"SELECT 7")?.value<Int64>())
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "\{kept() ?? 0}")
}
import { Database, SqlError, sql } from "std/database/sql"
import { Sqlite } from "std/database/sqlite"
import { Request, Response } from "std/http"
"#,
        &["--workers", "2"],
    );
    assert_eq!(get(s.server.port, "/").1, "7");
}

/// A socket is not in the memory each worker starts from a copy of.
#[test]
fn workers_are_refused_when_main_leaves_a_connection_open() {
    let err = workers_refusal(
        r#"
let mut doors: Array<Listener> = []

fn main() -> Int64 {
    match await Listener.open("127.0.0.1", 0) {
        Ok(door) => { doors.push(door) }
        Err(_) => { return 1 }
    }
    return 0
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "ok")
}
import { Listener } from "std/sockets"
import { Request, Response } from "std/http"
"#,
    );
    assert!(
        err.contains("leaves a connection open before it serves"),
        "{err}"
    );
}

/// The stderr of `vyrn serve --workers 2` on `src`, which the gate refuses.
fn workers_refusal(src: &str) -> String {
    let file = write_temp_source(src);
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("serve")
        .arg(&file.path)
        .args(["--port", "0", "--workers", "2"])
        .output()
        .expect("run vyrn serve");
    assert!(!out.status.success(), "the gate must refuse --workers");
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// The gate names module state as its module wrote it, though the loader
/// renamed `hits` apart from the import's.
#[test]
fn the_workers_gate_names_a_renamed_global_as_written() {
    let dir = std::env::temp_dir().join(format!("vyrn-serve-{}-names", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make the scratch directory");
    std::fs::write(
        dir.join("lib.vyrn"),
        "let hits: Int64 = 5
export fn base() -> Int64 { return hits }
",
    )
    .expect("write the module");
    let src = r#"import { base } from "./lib.vyrn"
let mut hits: Int64 = 0
fn handle(req: Request) -> Response {
    hits = hits + base()
    return Response.text(200, "text/plain", hits.toString())
}
import { Request, Response } from "std/http"
"#;
    std::fs::write(dir.join("srv.vyrn"), src).expect("write the server");
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .args(["serve", "srv.vyrn", "--port", "0", "--workers", "2"])
        .current_dir(&dir)
        .output()
        .expect("run vyrn serve");
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.contains("`handle` changes `hits`, "),
        "the gate quoted a renamed name:
{err}"
    );
}

#[test]
fn sequential_default_is_unchanged_for_stateful_handles() {
    let s = start_server();
    let err = s.stderr.lock().unwrap().clone();
    assert!(
        !err.contains("workers"),
        "default banner has no pool:\n{err}"
    );
    let (_, b1) = get(s.server.port, "/");
    assert_eq!(b1, "hits=1");
}

/// The host end of the response header map: what the writer puts on
/// the wire. `std/web/routes`'s projections that produce these are in `tests/all/http.rs`.
const HEADER_SRC: &str = r#"
fn handle(req: Request) -> Response {
    if req.path == "/cond" {
        // What `mount` hands back for a matched `If-None-Match`: the validators
        // stay, the body and the media type go.
        return Response.text(304, "", "").with("Vary", "Accept").with("ETag", "\"abc\"").with("Cache-Control", "max-age=60")
    }
    return Response.text(200, "text/plain", "ok").with("ETag", "\"abc\"").with("Cache-Control", "max-age=60")
}
import { Request, Response } from "std/http"
"#;

#[test]
fn the_response_header_map_reaches_the_wire() {
    let s = start_server_on(HEADER_SRC, &[]);
    let (status, raw) = request_raw(
        s.server.port,
        "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 200 OK", "{raw}");
    assert!(raw.contains("\r\nETag: \"abc\"\r\n"), "{raw}");
    assert!(raw.contains("\r\nCache-Control: max-age=60\r\n"), "{raw}");
    assert!(
        raw.contains("\r\nContent-Type: text/plain; charset=utf-8\r\n"),
        "{raw}"
    );
}

/// Every answer says when it was made (RFC 9110, section 6.6.1): a handler's, a refusal
/// and a stream's.
#[test]
fn every_answer_has_its_date() {
    let s = start_server_on(SSE_SRC, &[]);
    for (ask, status) in [
        ("GET /steps HTTP/1.1\r\nHost: localhost", "200"),
        ("GET /empty HTTP/1.1\r\nHost: localhost", "204"),
        ("HEAD /live HTTP/1.1\r\nHost: localhost", "200"),
        ("GET /steps HTTP/1.1\r\nHost: evil.example", "403"),
        ("GET", "400"),
    ] {
        let (line, raw) = request_raw(
            s.server.port,
            &format!("{ask}\r\nConnection: close\r\n\r\n"),
        );
        assert!(line.contains(status), "{raw}");
        let dates: Vec<&str> = raw.lines().filter(|l| l.starts_with("Date: ")).collect();
        assert_eq!(dates.len(), 1, "{raw}");
        assert!(dates[0].ends_with(" GMT"), "{raw}");
    }
}

/// A client waits for another answer after a status below 200, and reads the body as the
/// start of it. Such a status, and one that is no three digits, is the handler's fault.
#[test]
fn a_status_that_ends_no_request_is_a_500() {
    let src = r#"
fn handle(req: Request) -> Response {
    let code = Int64.parse(req.query) ?? 200
    return Response.text(code, "text/plain", "hello")
}
import { Request, Response } from "std/http"
"#;
    let s = start_server_on(src, &[]);
    for (code, status) in [
        ("100", "500"),
        ("101", "500"),
        ("103", "500"),
        ("0", "500"),
        ("-7", "500"),
        ("1000", "500"),
        ("99999", "500"),
        ("200", "200"),
        ("999", "999"),
    ] {
        let (line, body) = get(s.server.port, &format!("/?{code}"));
        assert!(
            line.starts_with(&format!("HTTP/1.1 {status} ")),
            "{code}: {line}"
        );
        let wanted = if status == "500" {
            "internal error"
        } else {
            "hello"
        };
        assert_eq!(body, wanted, "{code}");
    }
    let wanted = "GET /?100 -> 500 (the handler answered with status 100)";
    wait_for(&s.stderr, wanted, Duration::from_secs(5));
}

#[test]
fn a_304_carries_its_validators_and_neither_body_nor_content_type() {
    let s = start_server_on(HEADER_SRC, &[]);
    let (status, raw) = request_raw(
        s.server.port,
        "GET /cond HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 304 Not Modified", "{raw}");
    // RFC 9110 15.4.5: the metadata the 200 would have sent, and no content.
    assert!(raw.contains("\r\nETag: \"abc\"\r\n"), "{raw}");
    assert!(raw.contains("\r\nCache-Control: max-age=60\r\n"), "{raw}");
    assert!(raw.contains("\r\nVary: Accept\r\n"), "{raw}");
    // An empty content type writes no field, rather than a malformed one.
    assert!(
        !raw.contains("Content-Type"),
        "a 304 declares no media type:\n{raw}"
    );
    assert!(
        raw.ends_with("\r\n\r\n"),
        "nothing after the header block:\n{raw}"
    );
}

/// Returns (status line, whole response text), header block included.
fn request_raw(port: u16, raw: &str) -> (String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.write_all(raw.as_bytes()).expect("write request");
    stream.flush().ok();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).expect("read response");
    let resp = String::from_utf8_lossy(&resp).into_owned();
    let status = resp.lines().next().unwrap_or("").to_string();
    (status, resp)
}

// The streaming response and the disconnect signal: a
// client that vanishes runs the producer's release before the next event. The
// source calls `serveStream` directly, below `std/web/routes`, to pin the mechanism.
// Two witnesses, because "production stopped" and "the release ran" differ:
// `/steps` counts the step function's runs and must stop moving; `/probe` reads
// the stream's cursor cell through the `Ref` the step parked, and traps
// ("slots: handle is not alive") once the release has freed it.
const SSE_SRC: &str = r#"
import { Cursor, cursorGet, cursorSet, unfold } from "std/stream"
import { serveStream } from "std/web/stream-answer"

let mut steps: Int64 = 0
let mut saved: Cursor = Cursor { slot: 0 - 1, gen: 0 }

/// An endless feed: it never answers `None`, so only the client going away can
/// end it.
fn tick(c: Cursor) -> Option<String> {
    steps = steps + 1
    saved = c
    let n = cursorGet(c)
    cursorSet(c, n + 1)
    return Some("id: \{n}\ndata: e\{n}\n\n")
}

/// The same feed, unencoded, plus the encoder — which is what a `map` over a
/// live feed is for. A live feed maps only because the combinators are
/// lazy: an eager `map` would pull the endless feed and
/// never return.
fn nums(c: Cursor) -> Option<Int64> {
    steps = steps + 1
    saved = c
    let n = cursorGet(c)
    cursorSet(c, n + 1)
    return Some(n)
}

fn frame(n: Int64) -> String {
    return "id: \{n}\ndata: e\{n}\n\n"
}

/// A feed with nothing to say — the 204 path.
fn silent(c: Cursor) -> Option<String> {
    steps = steps + 1
    return None
}

fn handle(req: Request) -> Response {
    if req.path == "/live" {
        serveStream(unfold(0, tick))
        return Response.text(200, "text/event-stream", "retry: 500\n\n")
    }
    if req.path == "/mapped" {
        serveStream(unfold(0, nums).map(frame))
        return Response.text(200, "text/event-stream", "retry: 500\n\n")
    }
    if req.path == "/empty" {
        serveStream(unfold(0, silent))
        return Response.text(200, "text/event-stream", "retry: 500\n\n")
    }
    if req.path == "/steps" {
        return Response.text(200, "text/plain", "\{steps}")
    }
    if req.path == "/probe" {
        return Response.text(200, "text/plain", "\{cursorGet(saved)}")
    }
    return Response.text(404, "text/plain", "no")
}
import { Request, Response } from "std/http"
"#;

/// Waits until the count at `/steps` stands still, which is when the server found
/// the client gone: other requests are answered between two frames, so the
/// first answer may still be on its way up.
fn production_stops(port: u16) {
    let steps = || {
        let (status, n) = get(port, "/steps");
        assert_eq!(
            status, "HTTP/1.1 200 OK",
            "the server survived the disconnect"
        );
        n
    };
    let start = Instant::now();
    let mut last = steps();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = steps();
        if now == last {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the producer kept running after the client went away ({last} -> {now})"
        );
        last = now;
    }
}

/// Opens `path`, reads until `want` bytes have arrived or the read deadline
/// passes, and returns the connection still open. The deadline keeps an endless
/// stream from hanging the suite.
fn open_stream(port: u16, path: &str, want: usize) -> (TcpStream, String) {
    open_stream_as("GET", port, path, want)
}

fn open_stream_as(method: &str, port: u16, path: &str, want: usize) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream
        .write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("write request");
    stream.flush().ok();
    let mut got = Vec::new();
    let mut buf = [0u8; 512];
    while got.len() < want {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    let text = String::from_utf8_lossy(&got).to_string();
    (stream, text)
}

#[test]
fn a_stream_answers_with_frames_and_no_content_length() {
    for s in servers(SSE_SRC) {
        let (live, text) = open_stream(s.server.port, "/live", 200);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(
            text.contains("\r\nContent-Type: text/event-stream\r\n"),
            "{text}"
        );
        // A stream's body ends when the connection does, so it has no length.
        assert!(
            !text.contains("Content-Length"),
            "a stream declares no length:\n{text}"
        );
        assert!(text.contains("\r\nCache-Control: no-store\r\n"), "{text}");
        // `Response.body` is the stream's prologue, written once before the first
        // frame: where SSE's reconnect hint belongs.
        let (_, after) = text.split_once("\r\n\r\n").expect("header block");
        assert!(
            after.starts_with("retry: 500\n\n"),
            "prologue first:\n{after}"
        );
        assert!(
            after.contains("id: 0\ndata: e0\n\n"),
            "the first frame:\n{after}"
        );
        assert!(
            after.contains("id: 1\ndata: e1\n\n"),
            "and the second:\n{after}"
        );
        drop(live);
    }
}

/// A `HEAD` of an endless stream is its head (RFC 9110, section 9.3.2), and the producer
/// stops after the frame that decides the status.
#[test]
fn a_head_of_a_stream_is_answered_with_its_head() {
    for s in servers(SSE_SRC) {
        let ask = |path: &str| {
            let (_, raw) = open_stream_as("HEAD", s.server.port, path, 1 << 16);
            raw
        };
        let live = ask("/live");
        assert!(live.starts_with("HTTP/1.1 200 OK\r\n"), "{live}");
        assert!(live.ends_with("\r\n\r\n"), "a body after the head:\n{live}");
        let (_, steps) = get(s.server.port, "/steps");
        assert_eq!(steps, "1", "steps of the feed");
        assert!(ask("/empty").starts_with("HTTP/1.1 204 "));
        wait_for(
            &s.stderr,
            "HEAD /live -> 200 (stream)",
            Duration::from_secs(5),
        );
        wait_for(
            &s.stderr,
            "HEAD /empty -> 204 (stream)",
            Duration::from_secs(5),
        );
    }
}

#[test]
fn a_producer_with_nothing_to_say_answers_204_rather_than_an_empty_stream() {
    let s = start_server_on(SSE_SRC, &[]);
    // 204 is the one status a plain `EventSource` reads as "do not reconnect"
    // (WHATWG HTML 9.2.5), so a finished feed does not start a reconnect loop.
    let (status, raw) = request_raw(
        s.server.port,
        "GET /empty HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 204 No Content", "{raw}");
    assert!(
        !raw.contains("text/event-stream"),
        "no stream was opened:\n{raw}"
    );
    let (status, body) = get(s.server.port, "/steps");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(
        body, "1",
        "the silent step ran once and was not asked again"
    );
}

#[test]
fn a_client_that_vanishes_runs_the_producers_release_before_the_next_event() {
    for s in servers(SSE_SRC) {
        let (live, text) = open_stream(s.server.port, "/live", 200);
        assert!(
            text.contains("id: 0\ndata: e0\n\n"),
            "events were flowing:\n{text}"
        );

        // The server learns of the disconnect only by writing to the dead socket.
        drop(live);

        production_stops(s.server.port);

        // Stopped production could be a stuck pump; a released cell could only have
        // come from `close`.
        let (status, body) = get(s.server.port, "/probe");
        assert_eq!(
            status, "HTTP/1.1 500 Internal Server Error",
            "cursor still live: {body}"
        );
        let err = wait_for(
            &s.stderr,
            "slots: handle is not alive",
            Duration::from_secs(5),
        );
        assert!(err.contains("error: slots: handle is not alive"), "{err}");

        let (status, _) = get(s.server.port, "/steps");
        assert_eq!(status, "HTTP/1.1 200 OK");
    }
}

#[test]
fn a_mapped_feed_streams_and_its_release_walks_the_chain() {
    // The host holds only the `map` wrapper, so its release must walk to the
    // inner feed: `saved`, which `/probe` reads, is the inner producer's cursor.
    let s = start_server_on(SSE_SRC, &[]);
    let (live, text) = open_stream(s.server.port, "/mapped", 200);
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    let (_, after) = text.split_once("\r\n\r\n").expect("header block");
    assert!(
        after.contains("id: 0\ndata: e0\n\n"),
        "a mapped frame:\n{after}"
    );
    assert!(
        after.contains("id: 1\ndata: e1\n\n"),
        "and the next:\n{after}"
    );

    drop(live);
    production_stops(s.server.port);

    let (status, body) = get(s.server.port, "/probe");
    assert_eq!(
        status, "HTTP/1.1 500 Internal Server Error",
        "cursor still live: {body}"
    );
    let err = wait_for(
        &s.stderr,
        "slots: handle is not alive",
        Duration::from_secs(5),
    );
    assert!(err.contains("error: slots: handle is not alive"), "{err}");
}

// WebSockets as a program mounts them (`std/web/live-routes`, `std/web/websocket`).
const WS_SRC: &str = r#"
import { Request, Response } from "std/http"
import { Live, Route, SocketRoute, mount } from "std/web/routes"
import { ws } from "std/web/live-routes"
import { WebSocket, publishTo } from "std/web/websocket"
import { panic } from "std/assert"
import { clientAddress } from "std/web/server"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

let mut steps: Int64 = 0

/// Talks without end and never listens.
fn tick(client: WebSocket, req: Request, ps: Map<String, String>) {
    let mut n = 0
    while await client.sendText("e\{n}") {
        n = n + 1
        steps = steps + 1
        await sleep(Duration.millis(1))
    }
}

fn echo(client: WebSocket, req: Request, ps: Map<String, String>) {
    while let Some(m) = await client.receive() {
        await client.send(m)
    }
}

/// Every client of a room hears what one says.
fn chat(client: WebSocket, req: Request, ps: Map<String, String>) {
    let room = ps["room"] ?? ""
    client.subscribe(room)
    await client.sendText("in")
    while let Some(m) = await client.receive() {
        publishTo(room, m)
    }
}

fn once(client: WebSocket, req: Request, ps: Map<String, String>) {
    await client.sendText("0123456789".repeat(10))
}

fn who() -> String {
    return match clientAddress() {
        Some(a) => "\{a.host}:\{a.port}",
        None => "nobody",
    }
}

fn greets(client: WebSocket, req: Request, ps: Map<String, String>) {
    await client.sendText(who())
}

fn broken(client: WebSocket, req: Request, ps: Map<String, String>) {
    panic("no more")
}

fn sockets() -> Array<SocketRoute> {
    return [
        ws("/socket", tick),
        ws("/echo", echo),
        ws("/chat/{room}", chat).subprotocol("vyrn.v1"),
        ws("/split", once).closeCode(1001).maxFrame(40),
        ws("/broken", broken),
        ws("/greets", greets),
    ]
}

fn handle(req: Request) -> Response {
    if req.path == "/steps" {
        return Response.text(200, "text/plain", "\{steps}")
    }
    if req.path == "/who" {
        return Response.text(200, "text/plain", who())
    }
    let groups: Array<Array<Route>> = []
    let live: Array<Live> = []
    return match mount(req, groups, live, sockets()) {
        Some(r) => r,
        None => Response.text(404, "text/plain", "no route"),
    }
}
"#;

/// RFC 6455 1.3's worked example: this key must produce this accept value, which
/// pins `std/hash`'s SHA-1 on the wire.
const WS_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const WS_ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// Upgrades and returns the open socket plus the handshake head.
fn open_socket(port: u16, path: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream
        .write_all(
            format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
                 Connection: keep-alive, Upgrade\r\nSec-WebSocket-Key: {WS_KEY}\r\n\
                 Sec-WebSocket-Version: 13\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("write upgrade");
    stream.flush().ok();
    // Read exactly the header block, byte at a time, so no frame bytes are eaten.
    let mut head = Vec::new();
    let mut one = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut one) {
            Ok(0) | Err(_) => break,
            Ok(_) => head.push(one[0]),
        }
    }
    (stream, String::from_utf8_lossy(&head).to_string())
}

/// Reads one server frame. Panics on a masked one: RFC 6455 5.1 forbids a server
/// to mask.
fn read_frame(s: &mut TcpStream) -> Option<Frame> {
    let mut h = [0u8; 2];
    s.read_exact(&mut h).ok()?;
    assert_eq!(
        h[1] & 0x80,
        0,
        "a server frame must not be masked (RFC 6455 5.1)"
    );
    let len = match h[1] & 0x7f {
        126 => {
            let mut e = [0u8; 2];
            s.read_exact(&mut e).ok()?;
            u16::from_be_bytes(e) as usize
        }
        127 => {
            let mut e = [0u8; 8];
            s.read_exact(&mut e).ok()?;
            u64::from_be_bytes(e) as usize
        }
        n => n as usize,
    };
    let mut payload = vec![0u8; len];
    s.read_exact(&mut payload).ok()?;
    Some(Frame {
        fin: h[0] & 0x80 != 0,
        opcode: h[0] & 0x0f,
        payload,
    })
}

/// Reads frames until a close arrives and returns its code. Bounded, so a server
/// that never closes fails rather than hangs.
fn read_until_close(s: &mut TcpStream) -> Option<u16> {
    for _ in 0..8192 {
        let f = read_frame(s)?;
        if f.opcode == 8 {
            return Some(u16::from_be_bytes([f.payload[0], f.payload[1]]));
        }
    }
    None
}

/// `mask` false is the protocol violation RFC 6455 5.1 names.
fn write_client_frame(s: &mut TcpStream, opcode: u8, payload: &[u8], mask: bool) {
    let mut f = vec![0x80 | opcode];
    let n = payload.len() as u8;
    f.push(if mask { 0x80 | n } else { n });
    if mask {
        let key = [0x37u8, 0xfa, 0x21, 0x3d];
        f.extend_from_slice(&key);
        for (i, b) in payload.iter().enumerate() {
            f.push(b ^ key[i % 4]);
        }
    } else {
        f.extend_from_slice(payload);
    }
    let _ = s.write_all(&f);
    let _ = s.flush();
}

/// `std/web/websocket-client` talks with `std/web/websocket` over the frames the tests below write by hand.
#[test]
fn a_program_is_a_client_of_a_socket() {
    let _deadline = common::deadline("a_program_is_a_client_of_a_socket", 240);
    let server = start_server_on(WS_SRC, &[]);
    let dir = common::scratch("socket-client");
    let path = dir.join("client.vyrn");
    let to = format!("ws://127.0.0.1:{}/", server.server.port);
    let src = include_str!("../fetch/socketclient.vyrn").replace("ws://127.0.0.1:1/", &to);
    std::fs::write(&path, src).expect("write the client");
    let want = format!(
        "text hello\nbytes 70000\nclosed\nfalse\nno socket\ntext {}\nclosed\n",
        "0123456789".repeat(10)
    );
    let said = |mut cmd: std::process::Command| {
        let out = cmd.output().expect("run the client");
        assert_eq!(common::norm(&out.stderr), "");
        common::norm(&out.stdout)
    };
    let mut run = common::vyrn();
    run.arg("run").arg(&path).env("VYRN_LEAK_CHECK", "1");
    assert_eq!(said(run), want, "vyrn run");
    let exe = dir.join("client.exe");
    let built = common::vyrn()
        .arg("build")
        .arg(&path)
        .arg("-o")
        .arg(&exe)
        .output();
    let built = built.expect("run vyrn build");
    assert!(built.status.success(), "{}", common::norm(&built.stderr));
    assert_eq!(said(std::process::Command::new(&exe)), want, "native");
}

#[test]
fn a_socket_handshake_answers_101_and_the_frames_carry_the_payload() {
    for s in servers(WS_SRC) {
        let (mut sock, head) = open_socket(s.server.port, "/socket");
        assert!(
            head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "{head}"
        );
        assert!(head.contains("\r\nUpgrade: websocket\r\n"), "{head}");
        assert!(head.contains("\r\nConnection: Upgrade\r\n"), "{head}");
        assert!(
            head.contains(&format!("\r\nSec-WebSocket-Accept: {WS_ACCEPT}\r\n")),
            "{head}"
        );
        // The response's body tells the server how to close and is written nowhere.
        assert!(head.ends_with("\r\n\r\n"), "{head}");

        for i in 0..3 {
            let f = read_frame(&mut sock).expect("a frame");
            assert_eq!(f.opcode, 1, "a text frame");
            assert!(f.fin, "unfragmented");
            assert_eq!(String::from_utf8_lossy(&f.payload), format!("e{i}"));
        }
        drop(sock);
    }
}

#[test]
fn a_talk_ends_when_its_client_vanishes() {
    for s in servers(WS_SRC) {
        let (mut sock, _) = open_socket(s.server.port, "/socket");
        read_frame(&mut sock).expect("a frame");
        drop(sock);
        production_stops(s.server.port);
    }
}

#[test]
fn a_client_close_is_answered_with_its_code() {
    // RFC 6455 5.5.1.
    for s in servers(WS_SRC) {
        let (mut sock, _) = open_socket(s.server.port, "/socket");
        read_frame(&mut sock).expect("a frame");
        write_client_frame(&mut sock, 8, &1000u16.to_be_bytes(), true);
        assert_eq!(read_until_close(&mut sock), Some(1000));
        production_stops(s.server.port);
        // A code no frame may carry is an error of the protocol (section 7.4).
        for code in [0u16, 1005, 5000] {
            let (mut sock, _) = open_socket(s.server.port, "/socket");
            read_frame(&mut sock).expect("a frame");
            write_client_frame(&mut sock, 8, &code.to_be_bytes(), true);
            assert_eq!(read_until_close(&mut sock), Some(1002), "{code}");
            production_stops(s.server.port);
        }
    }
}

#[test]
fn a_talk_hears_text_and_bytes_and_a_ping_is_answered() {
    for s in servers(WS_SRC) {
        let (mut sock, _) = open_socket(s.server.port, "/echo");
        for (opcode, payload) in [(1, "h\u{e9}".as_bytes()), (2, &[0, 255][..]), (1, &b""[..])] {
            write_client_frame(&mut sock, opcode, payload, true);
            let f = read_frame(&mut sock).expect("an echo");
            assert_eq!((f.opcode, f.fin, &f.payload[..]), (opcode, true, payload));
        }
        write_client_frame(&mut sock, 9, b"there?", true);
        let f = read_frame(&mut sock).expect("a pong");
        assert_eq!((f.opcode, &f.payload[..]), (10, &b"there?"[..]));
        // Text that is no UTF-8 (section 8.1).
        write_client_frame(&mut sock, 1, &[255], true);
        assert_eq!(read_until_close(&mut sock), Some(1007));
    }
}

#[test]
fn a_topic_carries_a_message_to_every_client_that_hears_it() {
    for s in servers(WS_SRC) {
        let join = |room: &str| {
            let (mut sock, _) = open_socket(s.server.port, &format!("/chat/{room}"));
            assert_eq!(read_frame(&mut sock).expect("a welcome").payload, b"in");
            sock
        };
        let mut red: Vec<_> = (0..20).map(|_| join("red")).collect();
        let mut blue = join("blue");
        // One that left is not written to, and holds up nobody.
        drop(red.pop());
        write_client_frame(&mut blue, 1, b"quiet", true);
        write_client_frame(&mut red[3], 1, b"hello", true);
        for sock in &mut red {
            assert_eq!(read_frame(sock).expect("the message").payload, b"hello");
        }
        assert_eq!(read_frame(&mut blue).expect("its own").payload, b"quiet");
    }
}

/// A handler and a talk both read the address the client connected from.
#[test]
fn a_program_reads_its_clients_address() {
    for s in servers(WS_SRC) {
        let (mut sock, _) = open_socket(s.server.port, "/greets");
        let at = sock.local_addr().expect("an address").to_string();
        assert_eq!(
            read_frame(&mut sock).expect("a greeting").payload,
            at.as_bytes()
        );
        let mut c = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
        write!(c, "GET /who HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("write");
        let at = c.local_addr().expect("an address").to_string();
        let got = next_response(&mut c);
        assert!(got.ends_with(&format!("\r\n\r\n{at}")), "{got}");
    }
}

#[test]
fn a_talk_that_traps_closes_its_socket_alone() {
    for s in servers(WS_SRC) {
        let (mut other, _) = open_socket(s.server.port, "/echo");
        let (mut sock, _) = open_socket(s.server.port, "/broken");
        assert_eq!(read_until_close(&mut sock), Some(1011));
        write_client_frame(&mut other, 1, b"still", true);
        assert_eq!(read_frame(&mut other).expect("an echo").payload, b"still");
    }
}

/// SIGTERM closes a socket at once with 1001, and the server ends.
#[cfg(unix)]
#[test]
fn a_server_that_is_asked_to_stop_closes_its_sockets() {
    for mut s in servers(WS_SRC) {
        let (mut sock, _) = open_socket(s.server.port, "/chat/red");
        read_frame(&mut sock).expect("a welcome");
        let id = s.server.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &id]).status();
        assert!(sent.expect("run kill").success());
        assert_eq!(read_until_close(&mut sock), Some(1001));
        assert_eq!(s.server.child.wait().expect("its end").code(), Some(0));
    }
}

#[test]
fn an_unmasked_client_frame_closes_with_1002() {
    // RFC 6455 5.1: every client frame is masked.
    let s = start_server_on(WS_SRC, &[]);
    let (mut sock, _) = open_socket(s.server.port, "/socket");
    read_frame(&mut sock).expect("a frame");
    write_client_frame(&mut sock, 1, b"hello", false);
    assert_eq!(read_until_close(&mut sock), Some(1002), "a protocol error");
}

#[test]
fn max_frame_splits_a_message_and_the_talks_end_carries_the_programs_close_code() {
    // `/split` sends one 100-byte message under a 40-byte limit, then ends.
    // RFC 6455 5.4: the first fragment carries the data opcode, the rest carry
    // the continuation opcode, and only the last sets FIN.
    let s = start_server_on(WS_SRC, &[]);
    let (mut sock, head) = open_socket(s.server.port, "/split");
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    let a = read_frame(&mut sock).expect("first fragment");
    let b = read_frame(&mut sock).expect("second fragment");
    let c = read_frame(&mut sock).expect("last fragment");
    assert_eq!((a.opcode, a.fin, a.payload.len()), (1, false, 40));
    assert_eq!((b.opcode, b.fin, b.payload.len()), (0, false, 40));
    assert_eq!((c.opcode, c.fin, c.payload.len()), (0, true, 20));
    let whole: Vec<u8> = [a.payload, b.payload, c.payload].concat();
    assert_eq!(whole.len(), 100, "the message reassembles");
    assert_eq!(
        read_until_close(&mut sock),
        Some(1001),
        "closeCode reached the wire"
    );
}

#[test]
fn a_subprotocol_the_client_offers_is_echoed() {
    let s = start_server_on(WS_SRC, &[]);
    let mut sock = TcpStream::connect(("127.0.0.1", s.server.port)).expect("connect");
    sock.set_read_timeout(Some(Duration::from_secs(5))).ok();
    sock.write_all(
        format!(
            "GET /chat/red HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
             Connection: keep-alive, Upgrade\r\nSec-WebSocket-Key: {WS_KEY}\r\n\
             Sec-WebSocket-Protocol: chat, vyrn.v1\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .expect("write upgrade");
    sock.flush().ok();
    let mut head = Vec::new();
    let mut one = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match sock.read(&mut one) {
            Ok(0) | Err(_) => break,
            Ok(_) => head.push(one[0]),
        }
    }
    let head = String::from_utf8_lossy(&head).to_string();
    assert!(
        head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
        "{head}"
    );
    assert!(
        head.contains(&format!("\r\nSec-WebSocket-Accept: {WS_ACCEPT}\r\n")),
        "{head}"
    );
    assert!(
        head.contains("\r\nSec-WebSocket-Protocol: vyrn.v1\r\n"),
        "{head}"
    );
    assert_eq!(read_frame(&mut sock).expect("a frame").payload, b"in");
}

#[test]
fn a_subprotocol_the_client_did_not_offer_is_not_echoed() {
    let s = start_server_on(WS_SRC, &[]);
    let (_sock, head) = open_socket(s.server.port, "/chat/red");
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    // RFC 6455 4.2.2: the server must not select a subprotocol the client did
    // not send.
    assert!(!head.contains("Sec-WebSocket-Protocol"), "{head}");
}

#[test]
fn an_upgrade_that_is_refused_opens_no_socket() {
    let s = start_server_on(WS_SRC, &[]);
    // RFC 6455 4.4: an unknown version is answered 426, naming the one spoken.
    let (status, raw) = request_raw(
        s.server.port,
        &format!(
            "GET /chat/red HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {WS_KEY}\r\n\
             Sec-WebSocket-Version: 8\r\nConnection: close\r\n\r\n"
        ),
    );
    assert_eq!(status, "HTTP/1.1 426 Upgrade Required", "{raw}");
    assert!(raw.contains("\r\nSec-WebSocket-Version: 13\r\n"), "{raw}");
    let (status, body) = request(
        s.server.port,
        "GET /chat/red HTTP/1.1\r\nHost: localhost\r\nSec-WebSocket-Version: 13\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 400 Bad Request", "{body}");
    assert_eq!(body, "not a WebSocket upgrade");
    // A key is 16 bytes in base64 (section 4.2.1).
    let (status, _) = request(
        s.server.port,
        "GET /chat/red HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nSec-WebSocket-Key: short\r\nSec-WebSocket-Version: 13\r\nConnection: Upgrade, close\r\n\r\n",
    );
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
    let (status, _) = get(s.server.port, "/elsewhere");
    assert_eq!(status, "HTTP/1.1 404 Not Found");
}

#[test]
fn many_opened_and_dropped_streams_leave_the_cursor_slab_alone() {
    // Cursor cells come from a slab of 65536, so a release that did not run shows up
    // as a trap, not as growth (`examples/streamunfold.vyrn` checks the same
    // in-process).
    let s = start_server_on(SSE_SRC, &[]);
    for _ in 0..200 {
        let (live, text) = open_stream(s.server.port, "/live", 120);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        drop(live);
    }
    let (status, _) = get(s.server.port, "/steps");
    assert_eq!(
        status, "HTTP/1.1 200 OK",
        "200 opened-and-dropped streams later"
    );
}

/// A `vyrn dev` child on a scratch project whose page shows what `msg.vyrn`
/// returns. Fields drop in order: the server dies before its project is removed.
struct Dev {
    server: serving::Server,
    stderr: Arc<Mutex<String>>,
    dir: common::Scratch,
}

/// `msg.vyrn` returning `text`.
fn dev_msg(text: &str) -> String {
    format!("export fn msg() -> String {{\n    return \"{text}\"\n}}\n")
}

/// The dev server: `handle` answers `msg()` in a paragraph.
const DEV_SERVER: &str = r#"import { msg } from "./msg"

fn main() -> Int64 {
    return 0
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/html", "<p>\{msg()}</p>")
}
import { Request, Response } from "std/http"
"#;

fn start_dev() -> Dev {
    start_dev_on(DEV_SERVER)
}

fn start_dev_on(server: &str) -> Dev {
    start_dev_with(server, &[])
}

fn start_dev_with(server: &str, extra: &[&str]) -> Dev {
    let dir = common::scratch("dev-reload");
    let files = [
        (
            "vyrn.json",
            r#"{"server": "server.vyrn", "client": "client.vyrn"}"#.to_string(),
        ),
        ("server.vyrn", server.to_string()),
        ("msg.vyrn", dev_msg("one")),
        (
            "client.vyrn",
            "fn main() -> Int64 {\n    return 0\n}\n".to_string(),
        ),
    ];
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut child = common::vyrn()
        .args(["dev", "--port", "0"])
        .args(extra)
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn vyrn dev");
    let stdout = serving::drain(child.stdout.take().unwrap());
    let stderr = serving::drain(child.stderr.take().unwrap());
    let err = stderr.0.clone();
    let port = serving::wait_for_port(&mut child, stdout, stderr, Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("{e}"));
    Dev {
        server: serving::Server { child, port },
        stderr: err,
        dir,
    }
}

impl Dev {
    /// Writes `msg.vyrn` and waits for the build it starts to print `outcome`.
    fn edit(&self, text: &str, outcome: &str) -> String {
        std::fs::write(self.dir.join("msg.vyrn"), text).unwrap();
        wait_for(&self.stderr, outcome, Duration::from_secs(60))
    }
}

#[test]
fn dev_serves_the_request_after_an_edit_from_the_new_build() {
    let d = start_dev();
    assert!(get(d.server.port, "/").1.starts_with("<p>one</p>"));
    d.edit(&dev_msg("two"), "dev: rebuilt");
    let (status, body) = get(d.server.port, "/");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(body.starts_with("<p>two</p>"), "{body}");
}

/// The page that `dev` shows has its reload script after the body and no coding, though the
/// browser takes one. A body that a handler codes unasked goes out as it is.
#[test]
fn dev_reloads_a_page_that_the_program_compresses() {
    let d = start_dev_on(
        r#"import { Request, Response } from "std/http"
import { compressed } from "std/web/compressed"

fn handle(req: Request) -> Response {
    let page = Response.text(200, "text/html", "<p>".repeat(1000))
    if req.path == "/coded" {
        return page.with("Content-Encoding", "br")
    }
    return compressed(req, page)
}
"#,
    );
    let ask = |path: &str| {
        let (_, raw) = request_raw(
            d.server.port,
            &format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
                 Accept-Encoding: gzip, br\r\n\r\n"
            ),
        );
        raw
    };
    let page = ask("/");
    assert!(!page.contains("Content-Encoding"), "{page}");
    assert!(page.contains("<p><script>"), "{page}");
    let coded = ask("/coded");
    assert!(coded.contains("Content-Encoding: br"), "{coded}");
    assert!(coded.ends_with("<p>"), "{coded}");
}

#[test]
fn dev_keeps_the_last_good_build_after_a_broken_edit_and_shows_the_error() {
    let d = start_dev();
    let (page, _) = open_stream(d.server.port, "/__reload", 0);
    let err = d.edit(
        &dev_msg("two").replace("\"two\"", "2"),
        "dev: the build failed",
    );
    assert!(err.contains("msg.vyrn:2:"), "{err}");
    assert!(get(d.server.port, "/").1.starts_with("<p>one</p>"));
    // The page hears the failure on the stream it opened before it.
    let mut page = page;
    page.set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut heard = String::new();
    let mut buf = [0u8; 512];
    while !heard.contains("event: fail\ndata: ") {
        let n = page.read(&mut buf).expect("the stream stays open");
        assert!(n > 0, "the stream ended:\n{heard}");
        heard.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(heard.contains("msg.vyrn:2:"), "{heard}");
}

#[test]
fn dev_builds_nothing_for_a_file_the_build_did_not_read() {
    let d = start_dev();
    std::fs::write(
        d.dir.join("other.vyrn"),
        "fn main() -> Int64 { return 1 }\n",
    )
    .unwrap();
    std::fs::write(d.dir.join("notes.txt"), "x").unwrap();
    // Twenty of the watcher's 50 ms polls.
    std::thread::sleep(Duration::from_secs(1));
    let err = d.stderr.lock().unwrap().clone();
    assert!(
        !err.contains("dev: rebuilt") && !err.contains("dev: the build"),
        "{err}"
    );
    // The watcher is alive: an edit of a file the build read still builds.
    let err = d.edit(&dev_msg("two"), "dev: rebuilt");
    assert_eq!(err.matches("dev: rebuilt").count(), 1, "{err}");
}

/// The profile of `root` once `done` says it holds what the caller waits for: a server saves it
/// shortly after an answer.
fn profile_of(root: &std::path::Path, done: impl Fn(&Profile) -> bool) -> Profile {
    let start = Instant::now();
    loop {
        let out = common::vyrn()
            .arg("profile")
            .arg(root)
            .arg("--json")
            .output();
        let out = out.expect("vyrn starts");
        let text = String::from_utf8_lossy(&out.stdout);
        if let Ok(p) = Profile::parse(&text) {
            if done(&p) {
                let said = String::from_utf8_lossy(&out.stderr);
                assert_eq!(said, "", "the running source is the saved one");
                return p;
            }
        }
        let waited = start.elapsed() < Duration::from_secs(60);
        assert!(waited, "no such profile:\n{text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What `name`'s own bodies did of `metric`.
fn own(p: &Profile, name: &str, metric: &str) -> u64 {
    let f = p.funcs.iter().position(|f| f.name == name);
    f.map_or(0, |f| p.by_func()[f].0[p.metric(metric).unwrap()])
}

/// The profile once `handle` answered `n` requests. The server takes a connection before it calls
/// `handle`, so the two counts agree only then.
fn answered(root: &std::path::Path, n: u64) -> Profile {
    let p = profile_of(root, |p| own(p, "handle", "calls") == n);
    assert_eq!(requests(&p), n);
    p
}

fn requests(p: &Profile) -> u64 {
    p.run.iter().find(|f| f.0 == "requests").map_or(0, |f| f.1)
}

/// The path of the program `s` serves.
fn root_of(s: &Serve) -> &std::path::Path {
    &s._files[0].path
}

/// What `handle` did in a server that answered three requests.
fn counted(s: &Serve) {
    get(s.server.port, "/health");
    answered(root_of(s), 1);
    // A request that traps is measured too.
    get(s.server.port, "/boom");
    get(s.server.port, "/health");
    let p = answered(root_of(s), 3);
    let named = |name: &str| p.funcs.iter().find(|f| f.name == name);
    assert!(named("handle").unwrap().line > 0);
    // `std/web/server` runs in the program, and each function of it is placed in its module.
    assert!(named("connection").unwrap().file.is_some());
    assert_eq!(named("?"), None);
    // No exit has counted blocks.
    assert!(p.run.iter().all(|f| f.0 != "live blocks at exit"));
}

#[test]
fn a_profile_counts_every_request_while_the_server_runs() {
    counted(&start_server_on(SERVER_SRC, &["--profile"]));
}

/// `vyrn run` serves a root with a `handle` and no `main`, with a `main` of its own after the
/// file's last line. That one is in no file.
#[test]
fn a_server_under_run_is_profiled_as_under_serve() {
    let main = "fn main() -> Int64 {\n    print(\"server up\")\n    return 0\n}\n";
    assert!(SERVER_SRC.contains(main));
    let file = write_temp_source(&SERVER_SRC.replace(main, ""));
    let mut cmd = common::vyrn();
    cmd.args(["run", "--profile"]).arg(&file.path);
    let s = listening(&mut cmd, vec![file]);
    counted(&s);
    let p = answered(root_of(&s), 3);
    let main = p.funcs.iter().find(|f| f.name == "main").unwrap();
    assert_eq!(main.file, None);
}

#[test]
fn the_time_between_requests_is_not_the_programs() {
    let s = start_server_on(SERVER_SRC, &["--profile=time"]);
    get(s.server.port, "/health");
    std::thread::sleep(Duration::from_millis(1500));
    get(s.server.port, "/health");
    let p = profile_of(root_of(&s), |p| requests(p) == 2);
    let time = p.whole()[p.metric("time").unwrap()];
    assert!(time < 1_000_000_000, "{time} ns for two short requests");
}

#[test]
fn a_profile_of_many_workers_is_refused() {
    let file = write_temp_source(SERVER_SRC);
    let out = common::vyrn()
        .args(["serve", "--profile", "--workers", "2", "--port", "0"])
        .arg(&file.path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("a profile measures one instance"), "{err}");
}

#[test]
fn dev_profiles_each_build_of_the_server_and_leaves_the_client_plain() {
    let d = start_dev_with(DEV_SERVER, &["--profile"]);
    let root = d.dir.join("server.vyrn");
    get(d.server.port, "/");
    get(d.server.port, "/");
    answered(&root, 2);
    d.edit(&dev_msg("two"), "dev: rebuilt");
    get(d.server.port, "/");
    answered(&root, 1);
    let client = std::fs::read(d.dir.join(".vyrn-dev/client.wasm")).unwrap();
    assert_eq!(custom_section(&client, "vyrn:sites"), None);
}

/// A `handle` that waits: `/slow` and `/boom` wait long, every other path
/// briefly. Each answer reports `count` before and after its wait and how many
/// answers ended, so the bodies show which request ended first and what the
/// others wrote across its wait. `/boom` traps once its wait ends. `/parked`
/// answers at once how many requests reached their wait ([`wait_parked`]).
const WAITING_SRC: &str = r#"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

let mut count: Int64 = 0
let mut ended: Int64 = 0
let mut parked: Int64 = 0

fn reply(status: Int64, body: consume String) -> Response {
    return Response.text(status, "text/plain", body)
}

fn handle(req: Request) -> Response {
    let before = count
    if req.path == "/parked" {
        return reply(200, "\{parked}")
    }
    let mut ms: Int64 = 10
    if req.path == "/slow" {
        ms = 1500
    }
    if req.path == "/boom" {
        ms = 400
    }
    parked = parked + 1
    await sleep(Duration.millis(ms))
    count = count + 1
    if req.path == "/boom" {
        let z = count - count
        return reply(200, "\{count / z}")
    }
    ended = ended + 1
    return reply(200, "\{req.path} before=\{before} after=\{count} ended=\{ended}")
}
import { Request, Response } from "std/http"
"#;

/// Returns once `/parked` answers `n`: that many requests reached their wait.
/// It asks again every 10 ms, for at most 10 s.
fn wait_parked(port: u16, n: usize) {
    let start = Instant::now();
    while get(port, "/parked").1 != n.to_string() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{n} requests never parked"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Sends `path` on its own thread, `after` the start, and returns the answer
/// with the time it took.
fn get_later(
    port: u16,
    path: &'static str,
    after: Duration,
) -> std::thread::JoinHandle<((String, String), Duration)> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let begun = Instant::now();
        (get(port, path), begun.elapsed())
    })
}

/// A request whose `handle` waits parks at its `await`, and the next request
/// runs on the same instance: the one that waits less answers first, though
/// it came second. The bodies show the order; no wall-clock bound does.
#[test]
fn overlapping_waiting_requests_answer_in_timer_order() {
    for s in servers(WAITING_SRC) {
        let slow = get_later(s.server.port, "/slow", Duration::ZERO);
        wait_parked(s.server.port, 1);
        let (_, fast) = get(s.server.port, "/fast");
        let ((_, slow), _) = slow.join().unwrap();
        assert_eq!(fast, "/fast before=0 after=1 ended=1");
        assert_eq!(slow, "/slow before=0 after=2 ended=2");
    }
}

/// Module state may change at an `await`: the slow request read `count`
/// before its wait, and each fast one, sent once the one before answered,
/// wrote it during that wait.
#[test]
fn module_state_changes_across_an_await_between_requests() {
    let s = start_server_on(WAITING_SRC, &[]);
    let slow = get_later(s.server.port, "/slow", Duration::ZERO);
    wait_parked(s.server.port, 1);
    for k in 0..3 {
        let (_, body) = get(s.server.port, "/fast");
        assert_eq!(
            body,
            format!("/fast before={k} after={} ended={}", k + 1, k + 1)
        );
    }
    let ((_, body), _) = slow.join().unwrap();
    assert_eq!(body, "/slow before=0 after=4 ended=4");
}

/// A trap ends only the request whose task trapped: it answers 500, the
/// request parked beside it answers 200, and the instance serves on.
#[test]
fn a_trap_in_one_of_two_waiting_requests_answers_500_for_it_alone() {
    for s in servers(WAITING_SRC) {
        let slow = get_later(s.server.port, "/slow", Duration::ZERO);
        wait_parked(s.server.port, 1);
        let (status, body) = get(s.server.port, "/boom");
        assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
        assert_eq!(body, "internal error");
        let ((status, body), _) = slow.join().unwrap();
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert_eq!(body, "/slow before=0 after=2 ended=1");
        let (_, body) = get(s.server.port, "/fast");
        assert_eq!(body, "/fast before=2 after=3 ended=2");
        let err = wait_for(&s.stderr, "GET /boom -> 500", Duration::from_secs(5));
        assert!(err.contains("division by zero"), "{err}");
    }
}

/// A rebuild replaces the instance before the next request, and a request
/// parked on the old instance answers 503: its task's state does not carry
/// into the new build.
#[test]
fn dev_answers_a_request_parked_across_a_rebuild_with_503() {
    let d = start_dev_on(
        r#"import { msg } from "./msg"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

let mut parked: Int64 = 0

fn handle(req: Request) -> Response {
    if req.path == "/parked" {
        return Response.text(200, "text/plain", "\{parked}")
    }
    if req.path == "/slow" {
        parked = parked + 1
        await sleep(Duration.minutes(1))
    }
    return Response.text(200, "text/plain", msg())
}
import { Request, Response } from "std/http"
"#,
    );
    let slow = get_later(d.server.port, "/slow", Duration::ZERO);
    wait_parked(d.server.port, 1);
    assert_eq!(get(d.server.port, "/").1, "one");
    d.edit(&dev_msg("two"), "dev: rebuilt");
    assert_eq!(get(d.server.port, "/").1, "two");
    let ((status, body), took) = slow.join().unwrap();
    assert_eq!(status, "HTTP/1.1 503 Service Unavailable");
    assert_eq!(body, "the server was rebuilt");
    assert!(took < Duration::from_secs(60), "{took:?}");
    wait_for(
        &d.stderr,
        "GET /slow -> 503 (rebuilt)",
        Duration::from_secs(5),
    );
}

/// A `handle` that waits and reads no module state, for `--workers`.
const WAITING_FREE_SRC: &str = r#"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

fn handle(req: Request) -> Response {
    let mut ms: Int64 = 10
    if req.path == "/slow" {
        ms = 1500
    }
    await sleep(Duration.millis(ms))
    return Response.text(200, "text/plain", req.path.copy())
}
import { Request, Response } from "std/http"
"#;

/// Each worker's instance interleaves its own requests: with one worker, the
/// request that waits less answers first, though it came second.
#[test]
fn a_worker_interleaves_its_waiting_requests() {
    let s = start_server_on(WAITING_FREE_SRC, &["--workers", "1"]);
    let slow = get_later(s.server.port, "/slow", Duration::ZERO);
    let fast = get_later(s.server.port, "/fast", Duration::from_millis(200));
    let ((_, body), took) = fast.join().unwrap();
    assert_eq!(body, "/fast");
    assert!(took < Duration::from_millis(1000), "{took:?}");
    assert_eq!(slow.join().unwrap().0 .1, "/slow");
}

/// Workers that wait at once each wake at their own timers: four requests
/// that each wait 1.5 s answer together on two workers.
#[test]
fn waiting_workers_answer_overlapping_requests_together() {
    let s = start_server_on(WAITING_FREE_SRC, &["--workers", "2"]);
    let begun = Instant::now();
    let slow: Vec<_> = (0..4)
        .map(|_| get_later(s.server.port, "/slow", Duration::ZERO))
        .collect();
    for r in slow {
        assert_eq!(r.join().unwrap().0 .1, "/slow");
    }
    assert!(
        begun.elapsed() < Duration::from_millis(2900),
        "{:?}",
        begun.elapsed()
    );
}

/// A waiting `handle` that changes module state is refused under `--workers`,
/// as any `handle` that does.
#[test]
fn workers_refuse_a_waiting_handle_that_changes_module_state() {
    let err = workers_refusal(WAITING_SRC);
    assert!(
        err.contains("`handle` that changes no module state"),
        "{err}"
    );
    assert!(err.contains("`count`"), "{err}");
}

/// The server a fetching `handle` calls, on a port the system picks. `/now` answers `now`
/// at once. `/held` reports on `arrived`, then answers `held` once the test sends on
/// `release`. `/hang` reports on `arrived`, never answers, and reports on `aborted` when
/// its client leaves.
struct Upstream {
    port: u16,
    arrived: std::sync::mpsc::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
    aborted: std::sync::mpsc::Receiver<()>,
}

fn upstream() -> Upstream {
    use std::sync::mpsc::channel;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    let (arrived_tx, arrived) = channel();
    let (release, release_rx) = channel::<()>();
    let (aborted_tx, aborted) = channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let (arrived, aborted) = (arrived_tx.clone(), aborted_tx.clone());
            let release = Arc::clone(&release_rx);
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(1) => head.push(b[0]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let body = match head.split_whitespace().nth(1).unwrap_or_default() {
                    "/now" => "now",
                    "/held" => {
                        let _ = arrived.send(());
                        let _ = release.lock().unwrap().recv();
                        "held"
                    }
                    "/hang" => {
                        let _ = arrived.send(());
                        let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
                        let left = match s.read(&mut b) {
                            Ok(0) => true,
                            Err(e) => !matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ),
                            Ok(_) => false,
                        };
                        if left {
                            let _ = aborted.send(());
                        }
                        return;
                    }
                    _ => "missing",
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    Upstream {
        port,
        arrived,
        release,
        aborted,
    }
}

/// A `handle` that fetches from the upstream on `port`. `/timeout` gives a request that
/// never answers 200 ms, counted from the release of a `/held` fetch it waits on first;
/// `/trap` races one against a task that traps; any other path is fetched from the
/// upstream and its body answered.
fn fetching_src(port: u16) -> String {
    r#"
import { fetchText, FetchError } from "std/fetch"
import { Duration } from "std/time/duration"
import { race, Race, timeout, First, Second } from "std/task"

fn upstream() -> String {
    return "http://127.0.0.1:PORT"
}

fn reply(body: consume String) -> Response {
    return Response.text(200, "text/plain", body)
}

fn hang() -> Result<String, FetchError> {
    return await fetchText(upstream() + "/hang")
}

fn boom(n: Int64) -> Int64 {
    let held = await fetchText(upstream() + "/held")
    return n / (n - n)
}

fn handle(req: Request) -> Response {
    if req.path == "/timeout" {
        let slow = fork hang()
        let held = await fetchText(upstream() + "/held")
        return match await timeout(Duration.millis(200), slow) {
            Some(_) => reply("answered"),
            None => reply("fallback"),
        }
    }
    if req.path == "/trap" {
        return match await race(fork hang(), fork boom(1)) {
            First(_) => reply("answered"),
            Second(_) => reply("trap missed"),
        }
    }
    return match await fetchText(upstream() + req.path) {
        Ok(body) => reply("\{req.path} \{body}"),
        Err(_) => reply("failed"),
    }
}
import { Request, Response } from "std/http"
"#
    .replace("PORT", &port.to_string())
}

/// A `handle` that fetches parks at the fetch and answers with what the upstream sent.
#[test]
fn a_handle_that_fetches_answers_with_the_upstream_body() {
    let _deadline = common::deadline("a_handle_that_fetches_answers_with_the_upstream_body", 120);
    let up = upstream();
    let s = start_server_on(&fetching_src(up.port), &[]);
    assert_eq!(
        get(s.server.port, "/now"),
        ("HTTP/1.1 200 OK".into(), "/now now".into())
    );
}

/// Two fetching requests overlap on one instance: the second's upstream answers first, so
/// the second answers while the first still waits, and the first answers once released.
#[test]
fn overlapping_fetching_requests_answer_in_completion_order() {
    let _deadline = common::deadline(
        "overlapping_fetching_requests_answer_in_completion_order",
        120,
    );
    let up = upstream();
    for s in servers(&fetching_src(up.port)) {
        let held = get_later(s.server.port, "/held", Duration::ZERO);
        up.arrived
            .recv_timeout(Duration::from_secs(30))
            .expect("the held request arrived");
        assert_eq!(get(s.server.port, "/now").1, "/now now");
        assert!(
            !held.is_finished(),
            "the held request answered before its upstream did"
        );
        up.release.send(()).expect("release the held request");
        assert_eq!(held.join().unwrap().0 .1, "/held held");
    }
}

/// A worker wakes at its own fetches' replies as it does at its timers: with one worker,
/// the request whose upstream answers first answers first.
#[test]
fn a_worker_answers_its_fetching_requests_in_completion_order() {
    let _deadline = common::deadline(
        "a_worker_answers_its_fetching_requests_in_completion_order",
        120,
    );
    let up = upstream();
    let s = start_server_on(&fetching_src(up.port), &["--workers", "1"]);
    let held = get_later(s.server.port, "/held", Duration::ZERO);
    up.arrived
        .recv_timeout(Duration::from_secs(30))
        .expect("the held request arrived");
    assert_eq!(get(s.server.port, "/now").1, "/now now");
    assert!(
        !held.is_finished(),
        "the held request answered before its upstream did"
    );
    up.release.send(()).expect("release the held request");
    assert_eq!(held.join().unwrap().0 .1, "/held held");
}

/// A `timeout` around an upstream that never answers answers its fallback, and the
/// upstream request is aborted. The timer starts once both fetches arrived, so the
/// cancel comes after the request it aborts is on the wire, however loaded the machine.
#[test]
fn a_timeout_around_a_slow_upstream_answers_its_fallback_and_aborts_the_request() {
    let _deadline = common::deadline(
        "a_timeout_around_a_slow_upstream_answers_its_fallback_and_aborts_the_request",
        120,
    );
    let up = upstream();
    let s = start_server_on(&fetching_src(up.port), &[]);
    let slow = get_later(s.server.port, "/timeout", Duration::ZERO);
    for _ in 0..2 {
        up.arrived
            .recv_timeout(Duration::from_secs(30))
            .expect("both fetches arrived");
    }
    up.release.send(()).expect("start the timer");
    assert_eq!(slow.join().unwrap().0 .1, "fallback");
    let aborted = up.aborted.recv_timeout(Duration::from_secs(10));
    assert!(aborted.is_ok(), "the upstream request was not aborted");
}

/// A trap while a fetch waits answers 500 for its request alone, aborts the fetch, and the
/// instance serves on. The trapping branch waits on the upstream until both fetches arrived,
/// so the trap comes after the request it aborts is on the wire: a cancel before that sends
/// nothing, and no upstream sees an abort.
#[test]
fn a_trap_while_a_fetch_waits_answers_500_and_aborts_the_request() {
    let _deadline = common::deadline(
        "a_trap_while_a_fetch_waits_answers_500_and_aborts_the_request",
        120,
    );
    let up = upstream();
    for s in servers(&fetching_src(up.port)) {
        let trap = get_later(s.server.port, "/trap", Duration::ZERO);
        for _ in 0..2 {
            up.arrived
                .recv_timeout(Duration::from_secs(30))
                .expect("both fetches arrived");
        }
        up.release.send(()).expect("release the trapping branch");
        let ((status, body), _) = trap.join().unwrap();
        assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
        assert_eq!(body, "internal error");
        let aborted = up.aborted.recv_timeout(Duration::from_secs(10));
        assert!(aborted.is_ok(), "the upstream request was not aborted");
        assert_eq!(get(s.server.port, "/now").1, "/now now");
        let err = wait_for(&s.stderr, "GET /trap -> 500", Duration::from_secs(5));
        assert!(err.contains("division by zero"), "{err}");
    }
}

/// Under `dev`, the build that replaces the instance answers its own fetches, and a fetch
/// parked on the old instance is aborted with its request's 503.
#[test]
fn dev_aborts_a_fetch_parked_across_a_rebuild_and_the_new_build_fetches() {
    let _deadline = common::deadline(
        "dev_aborts_a_fetch_parked_across_a_rebuild_and_the_new_build_fetches",
        180,
    );
    let up = upstream();
    let src = r#"import { msg } from "./msg"
import { fetchText } from "std/fetch"

fn handle(req: Request) -> Response {
    let body = match await fetchText("http://127.0.0.1:PORT" + req.path) {
        Ok(b) => b,
        Err(_) => "failed",
    }
    return Response.text(200, "text/plain", "\{msg()} \{body}")
}
import { Request, Response } from "std/http"
"#;
    let d = start_dev_on(&src.replace("PORT", &up.port.to_string()));
    assert_eq!(get(d.server.port, "/now").1, "one now");
    let hang = get_later(d.server.port, "/hang", Duration::ZERO);
    up.arrived
        .recv_timeout(Duration::from_secs(30))
        .expect("the parked fetch arrived");
    d.edit(&dev_msg("two"), "dev: rebuilt");
    assert_eq!(get(d.server.port, "/now").1, "two now");
    let ((status, _), _) = hang.join().unwrap();
    assert_eq!(status, "HTTP/1.1 503 Service Unavailable");
    let aborted = up.aborted.recv_timeout(Duration::from_secs(10));
    assert!(aborted.is_ok(), "the parked fetch was not aborted");
}
