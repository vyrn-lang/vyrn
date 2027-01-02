//! Outbound HTTP (`std/fetch`): `tests/fetch/roundtrip.vyrn` against a server this test
//! starts on a port the system picks, over the client `std/web/http-client` is and over a page's.
//! Every host prints the same bytes; the free audit finds
//! nothing left after a fetch that completes, one that fails and one a `timeout` cancels;
//! the cancelled request is aborted on the host; a replay of the recorded deliveries sends no
//! request and prints the same bytes.

use crate::common;
use common::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use vyrn_cli::wasmrun::{run, Outcome, Run, Wake};

/// A `/slow` delay no host reaches before its `timeout` cancels the request and it leaves.
/// Under machine load a native host once took more than 3 s, so the server answered and saw
/// no abort.
const LEAVES: Duration = Duration::from_secs(60);

/// The server the program fetches from: its port, the requests it took, and a message per
/// `/slow` request whose client left before the answer.
struct Upstream {
    port: u16,
    hits: Arc<AtomicUsize>,
    aborted: mpsc::Receiver<()>,
}

/// The server.
fn upstream() -> Upstream {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let (tx, aborted) = mpsc::channel();
    let tx = Arc::new(Mutex::new(tx));
    let counted = Arc::clone(&hits);
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            counted.fetch_add(1, Ordering::SeqCst);
            let tx = Arc::clone(&tx);
            std::thread::spawn(move || answer(s, &tx));
        }
    });
    Upstream {
        port,
        hits,
        aborted,
    }
}

/// Answers one request by its target. `/slow` answers after [`LEAVES`], unless its client
/// leaves first, which it reports on `aborted`.
fn answer(s: TcpStream, aborted: &Mutex<mpsc::Sender<()>>) {
    let mut r = BufReader::new(s.try_clone().expect("clone the stream"));
    let mut line = String::new();
    if r.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let (mut echo, mut len) = (String::new(), 0usize);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 {
            return;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "x-echo" => echo = v.trim().to_string(),
                "content-length" => len = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = vec![0; len];
    if r.read_exact(&mut body).is_err() {
        return;
    }
    let reply: Vec<u8> = match target.as_str() {
        "/echo?q=1" => {
            let b = format!(
                "{method} {target} x-echo={echo} body={}",
                String::from_utf8_lossy(&body)
            );
            format!(
                "HTTP/1.1 201 Created\r\nContent-Type: text/plain\r\nVary: x-echo\r\nX-Two: b\r\n\
                 X-One: 1\r\nx-two: a\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                b.len()
            )
            .into_bytes()
        }
        "/chunked" => b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
                        3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"
            .to_vec(),
        "/a/hop" => b"HTTP/1.1 302 Found\r\nLocation: ../echo?q=1\r\nContent-Length: 0\r\n\
                     Connection: close\r\n\r\n"
            .to_vec(),
        "/latin" => {
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\n\xff".to_vec()
        }
        "/slow" => {
            let _ = r.get_ref().set_read_timeout(Some(LEAVES));
            let mut b = [0u8; 1];
            match r.read(&mut b) {
                Ok(0) => {
                    let _ = aborted.lock().expect("the sender").send(());
                    return;
                }
                Err(e)
                    if !matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    let _ = aborted.lock().expect("the sender").send(());
                    return;
                }
                _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nlate"
                    .to_vec(),
            }
        }
        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    };
    let mut w = &s;
    let _ = w.write_all(&reply);
}

/// A port nothing listens on: bound, read, and released.
fn closed_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    l.local_addr().expect("the bound port").port()
}

/// `tests/fetch/roundtrip.vyrn` with its two placeholder ports replaced, in `dir`.
fn program(dir: &std::path::Path, up: &Upstream) -> std::path::PathBuf {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fetch/roundtrip.vyrn"),
    )
    .expect("the program");
    let src = src
        .replace(
            "\"http://127.0.0.1:1\"",
            &format!("\"http://127.0.0.1:{}\"", up.port),
        )
        .replace(
            "\"http://127.0.0.1:2\"",
            &format!("\"http://127.0.0.1:{}\"", closed_port()),
        );
    let path = dir.join("roundtrip.vyrn");
    std::fs::write(&path, src).expect("write the program");
    path
}

/// What every host prints.
const PRINTED: &str = "201 text/plain vary=x-echo\n\
connection: close\n\
content-length: 40\n\
vary: x-echo\n\
x-one: 1\n\
x-two: b, a\n\
POST /echo?q=1 x-echo=seven body=payload\n\
body: abcde\n\
error: a bad response\n\
1 bytes, not text\n\
201 GET /echo?q=1 x-echo=hop body=\n\
error: unreachable\n\
error: a bad URL\n\
slow: timed out\n";

fn say(o: &std::process::Output) -> String {
    format!(
        "exit {:?}\n{}{}",
        o.status.code(),
        norm(&o.stdout),
        norm(&o.stderr)
    )
}

/// The `/slow` request each host ran was aborted where the `timeout` cancelled it.
fn aborted(up: &Upstream, host: &str) {
    let got = up.aborted.recv_timeout(Duration::from_secs(10));
    assert!(got.is_ok(), "{host}: the slow request was not aborted");
}

#[test]
fn a_round_trip_prints_the_same_bytes_on_every_host() {
    let _deadline = deadline("a_round_trip_prints_the_same_bytes_on_every_host", 240);
    let up = upstream();
    let dir = scratch("fetch");
    let src = program(&dir, &up);
    let engine = vyrn()
        .arg("run")
        .arg(&src)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn run");
    assert_eq!(say(&engine), format!("exit Some(0)\n{PRINTED}"), "vyrn run");
    aborted(&up, "vyrn run");
    let exe = dir.join("roundtrip.exe");
    let built = vyrn()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let native = std::process::Command::new(&exe)
        .output()
        .expect("run the binary");
    assert_eq!(say(&native), say(&engine), "native");
    aborted(&up, "native");
    let Some(node) = node() else {
        eprintln!("NOTE: no node, so the shim's round trip is unverified on this machine");
        return;
    };
    let wasm = dir.join("roundtrip.wasm");
    let built = vyrn()
        .args(["build", "--target", "wasm"])
        .arg(&src)
        .arg("-o")
        .arg(&wasm)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/wasi-min.js");
    std::fs::copy(web, dir.join("wasi-min.mjs")).expect("copy the shim");
    std::fs::write(dir.join("run.mjs"), SHIM_RUN).expect("write the runner");
    let shim = std::process::Command::new(node)
        .arg(dir.join("run.mjs"))
        .arg(&wasm)
        .output()
        .expect("node");
    assert_eq!(say(&shim), say(&engine), "shim");
    aborted(&up, "shim");
}

const SHIM_RUN: &str = r#"import { readFile } from "node:fs/promises";
import { runVyrn } from "./wasi-min.mjs";

const r = await runVyrn(await readFile(process.argv[2]), {});
process.stdout.write(r.stdout);
process.stderr.write(r.stderr);
process.exitCode = r.exitCode;
"#;

/// Says that `entry` in `dir` runs outside a page, so its wasm module opens its own sockets.
fn outside_a_page(dir: &std::path::Path, entry: &str) {
    let manifest =
        format!(r#"{{"artifacts": {{"app": {{"entry": "{entry}", "target": "wasi"}}}}}}"#);
    std::fs::write(dir.join("vyrn.json"), manifest).expect("write the manifest");
}

/// The audited module of the program, built against `up`.
fn audited(dir: &std::path::Path, up: &Upstream) -> Vec<u8> {
    let src = program(dir, up);
    outside_a_page(dir, "roundtrip.vyrn");
    let wasm = dir.join("audited.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm"])
        .arg(&src)
        .arg("-o")
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    std::fs::read(&wasm).expect("the built module")
}

fn quiet(replay: Option<Vec<Wake>>) -> Run {
    Run {
        argv: vec!["roundtrip.vyrn".to_string()],
        capture_stdout: true,
        capture_stderr: true,
        virtual_clock: replay.is_some(),
        replay,
        ..Default::default()
    }
}

fn seen(o: &Outcome) -> (i32, String, String) {
    (o.code, norm(&o.stdout), norm(&o.stderr))
}

/// The replay gate: what the host delivered, replies included, replayed with no request sent,
/// prints the same bytes. Each delivery the host cancels instead ends `main` there with exit 1
/// and leaves nothing for the free audit.
#[test]
fn a_replay_of_the_recorded_replies_prints_the_same_bytes() {
    let _deadline = deadline(
        "a_replay_of_the_recorded_replies_prints_the_same_bytes",
        120,
    );
    let up = upstream();
    let dir = scratch("fetch-replay");
    let bytes = audited(&dir, &up);
    let first = run(&bytes, quiet(None)).expect("the module runs");
    assert_eq!(seen(&first), (0, PRINTED.to_string(), String::new()));
    aborted(&up, "the recorded run");
    let sent = up.hits.load(Ordering::SeqCst);
    let again = run(&bytes, quiet(Some(first.wakes.clone()))).expect("the module runs");
    assert_eq!(seen(&again), seen(&first));
    assert_eq!(again.wakes, first.wakes);
    assert_eq!(
        up.hits.load(Ordering::SeqCst),
        sent,
        "a replay sent a request"
    );
    for k in 0..first.wakes.len() {
        let mut wakes = first.wakes[..=k].to_vec();
        wakes[k].status = 1;
        wakes[k].reply = None;
        let out = run(&bytes, quiet(Some(wakes))).expect("the module runs");
        let printed = norm(&out.stdout);
        assert!(PRINTED.starts_with(&printed), "wake {k}: {printed}");
        // A wake of a task that closes a connection ends that task alone.
        let code = i32::from(printed != PRINTED);
        assert_eq!(
            (out.code, norm(&out.stderr)),
            (code, String::new()),
            "wake {k}: {printed}"
        );
    }
}

/// A server that keeps its connections: each answer says which connection it came on and
/// which request it is there. Its port.
fn keeping_upstream() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for (k, s) in listener.incoming().flatten().enumerate() {
            std::thread::spawn(move || keep_answering(s, k + 1));
        }
    });
    port
}

fn keep_answering(s: TcpStream, conn: usize) {
    let mut r = BufReader::new(s.try_clone().expect("clone the stream"));
    let mut w = &s;
    for nth in 1.. {
        let (mut head, mut len) = (Vec::new(), 0);
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).unwrap_or(0) == 0 {
                return;
            }
            let h = h.trim_end().to_ascii_lowercase();
            if let Some(n) = h.strip_prefix("content-length: ") {
                len = n.parse().expect("a length");
            }
            if h.is_empty() {
                break;
            }
            head.push(h);
        }
        if r.read_exact(&mut vec![0; len]).is_err() {
            return;
        }
        let target = head[0].split(' ').nth(1).expect("a target").to_string();
        let body = format!("{conn}.{nth} {target}");
        let n = body.len();
        let said = match target.as_str() {
            "/drop" if nth > 1 => return,
            "/head" => "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n".to_string(),
            "/chunks" => format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
                 2;a=b\r\n{}\r\n{:X}\r\n{}\r\n0\r\nx-after: 1\r\n\r\n",
                &body[..2],
                n - 2,
                &body[2..]
            ),
            "/both" => format!(
                "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n\
                 {n:x}\r\n{body}\r\n0\r\n\r\n"
            ),
            // Until the client leaves.
            "/notices" => {
                while w.write_all(b"HTTP/1.1 103 Early Hints\r\n\r\n").is_ok() {}
                return;
            }
            "/cookies" => {
                "HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Expires=Thu, 01 Jan 2099 00:00:00 GMT\r\n\
                 Vary: a\r\nset-cookie: b=2\r\nVary: b\r\nContent-Length: 0\r\n\r\n"
                    .to_string()
            }
            "/lines" => format!("HTTP/1.1 200 OK\ncontent-length: {n}\n\n{body}"),
            "/early" => format!(
                "HTTP/1.1 103 Early Hints\r\nlink: </a>\r\n\r\n\
                 HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n{body}"
            ),
            "/close" => format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}"),
            _ => format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n{body}"),
        };
        if w.write_all(said.as_bytes()).is_err() || target == "/shut" || target == "/close" {
            return;
        }
    }
}

/// A connection carries the next request to its origin; one the server closed is found out
/// before a request goes on it, or the request goes again where that is allowed.
#[test]
fn a_connection_carries_the_next_request() {
    let _deadline = deadline("a_connection_carries_the_next_request", 240);
    let src = include_str!("../fetch/reuse.vyrn");
    let want = "exit Some(0)\n\
        GET /a: 200 1.1 /a\n\
        GET /b c?d#e: 200 1.2 /b%20c?d\n\
        HEAD /head: 200 \n\
        GET /chunks: 200 1.4 /chunks\n\
        GET /lines: 200 1.5 /lines\n\
        GET /early: 200 1.6 /early\n\
        GET /shut: 200 1.7 /shut\n\
        GET /after: 200 2.1 /after\n\
        GET /drop: 200 3.1 /drop\n\
        POST /post: 200 3.2 /post\n\
        POST /drop: no answer\n\
        GET /close: 200 4.1 /close\n\
        GET /more: 200 5.1 /more\n\
        GET /again: 200 5.2 /again\n\
        GET /both: 200 5.3 /both\n\
        GET /then: 200 6.1 /then\n\
        GET /notices: no answer\n\
        content-length: 0\n\
        set-cookie: a=1; Expires=Thu, 01 Jan 2099 00:00:00 GMT\n\
        set-cookie: b=2\n\
        vary: a, b\n";
    let dir = scratch("fetch-reuse");
    let path = dir.join("reuse.vyrn");
    let place = || {
        let to = format!("\"http://127.0.0.1:{}\"", keeping_upstream());
        std::fs::write(&path, src.replace("\"http://127.0.0.1:1\"", &to)).expect("write");
    };
    place();
    let engine = vyrn()
        .arg("run")
        .arg(&path)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn run");
    assert_eq!(say(&engine), want, "vyrn run");
    place();
    let exe = dir.join("reuse.exe");
    let mut build = vyrn();
    let built = build.arg("build").arg(&path).arg("-o").arg(&exe).output();
    let built = built.expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let native = std::process::Command::new(&exe).output();
    assert_eq!(say(&native.expect("run the binary")), want, "native");
}

/// A server that drops each connection at a `DELETE` with no answer, and answers anything else
/// once five requests are there, so five connections are kept. Its port and the `DELETE`s it got.
fn dropping_upstream() -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    let came = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (count, five) = (
        came.clone(),
        std::sync::Arc::new(std::sync::Barrier::new(5)),
    );
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let (count, five) = (count.clone(), five.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().expect("clone the stream"));
                let mut first = String::new();
                while r.read_line(&mut first).is_ok_and(|n| n > 0) {
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                        line.clear();
                    }
                    if first.starts_with("DELETE") {
                        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        return;
                    }
                    five.wait();
                    let _ = (&s).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                    first.clear();
                }
            });
        }
    });
    (port, came)
}

/// A request whose kept connection ends with no answer goes again once, on a new connection, and
/// not on each connection that is kept (RFC 9110, section 9.2.2).
#[test]
fn a_request_goes_again_once_however_many_connections_wait() {
    let _deadline = deadline("a_request_goes_again_once", 120);
    let (port, came) = dropping_upstream();
    let dir = scratch("fetch-again");
    let path = dir.join("again.vyrn");
    let src = r#"import { FetchRequest, fetch, fetchText } from "std/fetch"
import { print } from "std/io"
import { Group } from "std/task"

fn get(url: String) -> Bool {
    return match await fetchText(url) {
        Ok(_) => true,
        Err(_) => false,
    }
}

fn main() -> Int64 {
    let url = "http://127.0.0.1:PORT/"
    let mut all: Group<Bool> = Group.atMost(5)
    for _ in 0..5 {
        all.add(fork get(url))
    }
    print("\{await all.join()}")
    match await fetch(FetchRequest { method: "DELETE", url: url, headers: [], body: [] }) {
        Ok(r) => print("\{r.status}"),
        Err(e) => print("\{e}"),
    }
    return 0
}
"#;
    std::fs::write(&path, src.replace("PORT", &port.to_string())).expect("write");
    let out = vyrn().arg("run").arg(&path).output().expect("run vyrn run");
    let want = "exit Some(0)\n[true, true, true, true, true]\nUnreachable\n";
    assert_eq!(say(&out), want);
    assert_eq!(came.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// A server that answers before it has the whole request: `/echo` sends each part of the
/// body back before it reads the next, and `/refuse` reads no body. Its port.
fn early_upstream() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().expect("clone the stream"));
                let (mut w, mut line, mut target, mut len) = (&s, String::new(), None, 0u64);
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    target.get_or_insert_with(|| line.clone());
                    if let Some(n) = line.strip_prefix("Content-Length: ") {
                        len = n.trim().parse().expect("a length");
                    }
                    line.clear();
                }
                if target.is_some_and(|t| t.contains("/refuse")) {
                    let said = "HTTP/1.1 413 No\r\nContent-Length: 3\r\n\r\nbig";
                    let _ = w.write_all(said.as_bytes());
                    // The client leaves, and the rest of its request is never read.
                    std::thread::sleep(LEAVES);
                    return;
                }
                let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n");
                let _ = std::io::copy(&mut r.take(len), &mut w);
            });
        }
    });
    port
}

/// A large request goes out while its answer comes in, so neither side waits for the other
/// to read, and an answer that comes first ends the request.
#[test]
fn a_large_request_is_sent_while_its_answer_is_read() {
    let _deadline = deadline("a_large_request_is_sent_while_its_answer_is_read", 240);
    let dir = scratch("fetch-early");
    let path = dir.join("early.vyrn");
    let src = r#"import { FetchRequest, fetchOnce } from "std/fetch"
import { print } from "std/io"
import { timeout } from "std/task"
import { Duration } from "std/time/duration"

fn sent(path: String) -> String {
    let url = "http://127.0.0.1:PORT" + path
    let body = bytes("z".repeat(50000000))
    return match await fetchOnce(FetchRequest { method: "POST", url: url, headers: [], body: body }) {
        Ok(r) => "\{r.status}, \{r.body.length} bytes",
        Err(e) => "\{e}",
    }
}

fn main() -> Int64 {
    for path in ["/echo", "/refuse"] {
        let said = await timeout(Duration.seconds(20), fork sent(path.copy()))
        print("\{path}: \{said ?? "timed out"}")
    }
    return 0
}
"#;
    std::fs::write(&path, src.replace("PORT", &early_upstream().to_string())).expect("write");
    let out = vyrn()
        .arg("run")
        .arg(&path)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn run");
    let want = "exit Some(0)\n/echo: 200, 50000000 bytes\n/refuse: 413, 3 bytes\n";
    assert_eq!(say(&out), want);
}

/// A server whose bodies are as long as their path says, or do not end: `/chunks/N`,
/// `/length/N` and `/rest/N` say so in the three ways of RFC 9112, section 6.3.
fn endless_upstream() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().expect("clone"));
                let mut first = String::new();
                let mut line = String::new();
                let _ = r.read_line(&mut first);
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let path: Vec<&str> = first.split(' ').nth(1).unwrap_or("").split('/').collect();
                let (way, mut left) = (path[1], path[2].parse().unwrap_or(1u64 << 40));
                let mut w = s;
                let head = match way {
                    "chunks" => "Transfer-Encoding: chunked".to_string(),
                    "length" => format!("Content-Length: {left}"),
                    _ => "Connection: close".to_string(),
                };
                let _ = write!(w, "HTTP/1.1 200 OK\r\n{head}\r\n\r\n");
                while left > 0 {
                    let part = vec![b'x'; left.min(65536) as usize];
                    left -= part.len() as u64;
                    let sent = if way == "chunks" {
                        write!(w, "{:x}\r\n", part.len())
                            .and_then(|_| w.write_all(&part))
                            .and_then(|_| w.write_all(b"\r\n"))
                    } else {
                        w.write_all(&part)
                    };
                    if sent.is_err() {
                        return;
                    }
                }
                if way == "chunks" {
                    let _ = w.write_all(b"0\r\n\r\n");
                }
            });
        }
    });
    port
}

/// A body ends where the program's limit is, however the server says how long it is.
#[test]
fn a_body_past_the_limit_is_refused() {
    let _deadline = deadline("a_body_past_the_limit_is_refused", 240);
    let dir = scratch("fetch-large");
    let path = dir.join("large.vyrn");
    let src = r#"import { FetchError, fetchText } from "std/fetch"
import { print } from "std/io"
import { timeout } from "std/task"
import { Duration } from "std/time/duration"

fn endless(url: String) -> Result<String, FetchError> {
    return await fetchText(url)
}

fn short(url: String) -> Result<String, FetchError> {
    return await fetchText(url, most: 1000)
}

fn said(r: Option<Result<String, FetchError>>) -> String {
    return match r {
        Some(Ok(text)) => "\{text.byteLength} bytes",
        Some(Err(e)) => "\{e}",
        None => "timed out",
    }
}

fn main() -> Int64 {
    for way in ["chunks", "length", "rest"] {
        let url = "http://127.0.0.1:PORT/\{way}/"
        let all = await timeout(Duration.seconds(20), fork endless(url + "endless"))
        let fits = await timeout(Duration.seconds(20), fork short(url + "1000"))
        let over = await timeout(Duration.seconds(20), fork short(url + "1001"))
        print("\{way}: \{said(all)}, \{said(fits)}, \{said(over)}")
    }
    return 0
}
"#;
    std::fs::write(&path, src.replace("PORT", &endless_upstream().to_string())).expect("write");
    let out = vyrn()
        .arg("run")
        .arg(&path)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn run");
    let want = "exit Some(0)\n\
                chunks: BodyTooLarge, 1000 bytes, BodyTooLarge\n\
                length: BodyTooLarge, 1000 bytes, BodyTooLarge\n\
                rest: BodyTooLarge, 1000 bytes, BodyTooLarge\n";
    assert_eq!(say(&out), want);
}

/// A server whose answer to `/KIND/N` has about `N` hostile bytes in its head. Its port.
fn hostile_upstream() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().expect("clone the stream"));
                let (mut w, mut line, mut target) = (&s, String::new(), None);
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    target.get_or_insert_with(|| line.clone());
                    line.clear();
                }
                let target = target.unwrap_or_default();
                let mut parts = target.split(['/', ' ']).skip(2);
                let kind = parts.next().unwrap_or_default();
                let n: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let (status, lines) = match kind {
                    "up" => (302, format!("Location: {}end\r\n", "../".repeat(n / 3))),
                    "dots" => (302, format!("Location: /{}end\r\n", "a/../".repeat(n / 5))),
                    "names" => (200, (0..n / 8).map(|i| format!("{i:05}:\r\n")).collect()),
                    _ => (200, String::new()),
                };
                let _ = write!(
                    w,
                    "HTTP/1.1 {status} R\r\n{lines}Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
            });
        }
    });
    port
}

/// The head of an answer costs time in proportion to its length: four times the bytes take
/// less than eight times as long, where quadratic work takes sixteen.
#[test]
fn the_head_of_an_answer_costs_its_length() {
    let _deadline = deadline("the_head_of_an_answer_costs_its_length", 120);
    let dir = scratch("fetch-hostile");
    let path = dir.join("hostile.vyrn");
    let src = r#"import { fetchText } from "std/fetch"
import { print } from "std/io"
import { monotonic } from "std/time"
import { Duration } from "std/time/duration"

fn best(kind: String, n: Int64) -> Duration {
    let mut least = Duration.hours(1)
    for _ in 0..5 {
        let from = monotonic()
        if let Err(e) = await fetchText("http://127.0.0.1:PORT/\{kind}/\{n}") {
            print("\{kind}: \{e}")
        }
        let took = monotonic() - from
        least = if took < least { took } else { least }
    }
    return least
}

fn main() -> Int64 {
    for kind in ["up", "dots", "names"] {
        let small = await best(kind, 50000)
        let big = await best(kind, 200000)
        if big > small * 8 {
            print("\{kind}: \{small}, then \{big} for four times the bytes")
        }
    }
    return 0
}
"#;
    std::fs::write(&path, src.replace("PORT", &hostile_upstream().to_string())).expect("write");
    let out = vyrn().arg("run").arg(&path).output().expect("run vyrn run");
    assert_eq!(say(&out), "exit Some(0)\n");
}

/// The fetch tests' TLS root and the certificate and key it signs for `127.0.0.1`, as DER.
const ROOT: &[u8] = include_bytes!("../fetch/root.der");
const SERVER_CERT: &[u8] = include_bytes!("../fetch/server.der");
const SERVER_KEY: &[u8] = include_bytes!("../fetch/server.key.der");

/// A TLS server's side of that certificate.
pub fn tls_server_config() -> std::sync::Arc<rustls::ServerConfig> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the provider's versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(SERVER_CERT.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(SERVER_KEY.to_vec())),
        )
        .expect("the test certificate");
    std::sync::Arc::new(config)
}

/// A TLS server that answers every request with `secure hello`; its port.
fn tls_upstream() -> u16 {
    let config = tls_server_config();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let config = std::sync::Arc::clone(&config);
            std::thread::spawn(move || {
                let conn = rustls::ServerConnection::new(config).expect("a TLS session");
                let mut tls = rustls::StreamOwned::new(conn, s);
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match tls.read(&mut b) {
                        Ok(1) => head.push(b[0]),
                        _ => return,
                    }
                }
                let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nsecure hello";
                let _ = tls.write_all(reply);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    port
}

/// `tests/fetch/tls.vyrn`, audited, against the TLS server on `port`.
fn tls_module(dir: &std::path::Path, port: u16) -> Vec<u8> {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fetch/tls.vyrn"),
    )
    .expect("the program")
    .replace(
        "\"https://127.0.0.1:1\"",
        &format!("\"https://127.0.0.1:{port}\""),
    );
    let path = dir.join("tls.vyrn");
    std::fs::write(&path, src).expect("write the program");
    outside_a_page(dir, "tls.vyrn");
    let wasm = dir.join("tls.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm"])
        .arg(&path)
        .arg("-o")
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    std::fs::read(&wasm).expect("the built module")
}

/// HTTPS verifies the server: with the test's root the request answers, and without it,
/// as the `vyrn` binary runs every program, the certificate does not verify.
#[test]
fn an_https_request_answers_only_when_its_certificate_verifies() {
    let _deadline = deadline(
        "an_https_request_answers_only_when_its_certificate_verifies",
        60,
    );
    let port = tls_upstream();
    let dir = scratch("fetch-tls");
    let bytes = tls_module(&dir, port);
    let trusted = Run {
        test_roots: vec![ROOT.to_vec()],
        ..quiet(None)
    };
    let out = run(&bytes, trusted).expect("the module runs");
    assert_eq!(
        seen(&out),
        (0, "body: secure hello\n".into(), String::new())
    );
    let out = run(&bytes, quiet(None)).expect("the module runs");
    assert_eq!(seen(&out), (0, "error: untrusted\n".into(), String::new()));
}

/// A native build verifies as the embedded engine does: built with the test's root
/// (`VYRN_TEST_TLS_ROOT`, which the build announces) it prints what `vyrn run` prints with
/// that root, and built without it the certificate does not verify.
#[test]
fn a_native_https_request_answers_as_the_engine_does() {
    let _deadline = deadline("a_native_https_request_answers_as_the_engine_does", 240);
    let port = tls_upstream();
    let dir = scratch("fetch-tls-native");
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fetch/tls.vyrn"),
    )
    .expect("the program")
    .replace(
        "\"https://127.0.0.1:1\"",
        &format!("\"https://127.0.0.1:{port}\""),
    );
    let path = dir.join("tls.vyrn");
    std::fs::write(&path, src).expect("write the program");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fetch/root.pem");
    let build = |exe: &std::path::Path, root: Option<&std::path::Path>| {
        let mut cmd = vyrn();
        cmd.arg("build").arg(&path).arg("-o").arg(exe);
        match root {
            Some(r) => cmd.env("VYRN_TEST_TLS_ROOT", r),
            None => cmd.env_remove("VYRN_TEST_TLS_ROOT"),
        };
        let out = cmd.output().expect("run vyrn build");
        assert!(out.status.success(), "{}", norm(&out.stderr));
        norm(&out.stderr)
    };
    let trusted = dir.join("trusted.exe");
    let said = build(&trusted, Some(&root));
    assert!(
        said.contains("trusts an extra TLS root from VYRN_TEST_TLS_ROOT"),
        "{said}"
    );
    let out = std::process::Command::new(&trusted)
        .output()
        .expect("run the binary");
    assert_eq!(say(&out), "exit Some(0)\nbody: secure hello\n");
    let plain = dir.join("plain.exe");
    assert_eq!(build(&plain, None), "");
    let out = std::process::Command::new(&plain)
        .output()
        .expect("run the binary");
    assert_eq!(say(&out), "exit Some(0)\nerror: untrusted\n");
}
