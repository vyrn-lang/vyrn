//! `std/sockets`: each kind of socket against the program's own other end, on the embedded engine and
//! in a native binary. A page has no sockets, so the browser shim runs none.

use super::fetch::tls_server_config;
use super::waits::{on_both_engines, on_both_engines_by};
use crate::common::{self, scratch, vyrn};
use std::io::{Read, Write};

fn net_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/net")
}

/// TCP with a read and a write that wait at the same time, a read that gives up and keeps its
/// connection, a Unix socket, UDP, name lookup, each refusal, and 200 connections with a read that
/// waits on each. Both hosts say the same words for the same error, and free every value.
#[test]
fn every_kind_of_socket_works_on_both_engines() {
    let said = on_both_engines(&net_dir(), "sockets.vyrn");
    assert_eq!(
        said,
        "exit Some(0)
127.0.0.1 true
no address has that name
again: the address is in use
both ways: true true 0
nothing came
still here
closed: nothing listens there
before: nothing listens there
again: the address is in use
by path
end 0
the path is free
no datagram
ping from 127.0.0.1 true
empty 0
pong
quiet: 200
done
"
    );
}

/// A read or an accept that is cancelled when its reply is ready gives back what came, and two
/// writes that wait on one connection send one after the other. The program speaks to the host
/// as std/sockets does, so it reads a copy of std that opens `std/runtime/host-fields` to it.
#[test]
fn a_cancelled_operation_loses_nothing_on_both_engines() {
    let dir = scratch("lost-std");
    let std = dir.join("std");
    common::copy_dir(&net_dir().join("../../../../std"), &std);
    let fields = std.join("runtime/host-fields.vyrn");
    let text = std::fs::read_to_string(&fields).expect("read the module");
    let open = text.replace("\nexport module to ", "\n// ");
    std::fs::write(&fields, open).expect("write the module");
    let own = || {
        let mut c = vyrn();
        c.env("VYRN_STD", &std);
        c
    };
    let said = on_both_engines_by(&own, &net_dir(), "lost.vyrn");
    assert_eq!(
        said,
        "exit Some(0)\nole\nwhole\nwhole\nok ok mixed: false\n"
    );
}

/// A TLS server that sends back what comes, after a line `STARTTLS` in the clear where the client
/// begins with one. It cuts the connection, with no word of TLS, at `cut`.
fn echo() -> u16 {
    let config = tls_server_config();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let config = std::sync::Arc::clone(&config);
            std::thread::spawn(move || {
                let mut b = vec![0; 65536];
                if matches!(s.peek(&mut b), Ok(1..)) && b[0] == b'S' {
                    s.read_exact(&mut b[..9]).expect("the line");
                    s.write_all(b"OK").expect("answer");
                }
                let conn = rustls::ServerConnection::new(config).expect("a TLS session");
                let mut tls = rustls::StreamOwned::new(conn, s);
                loop {
                    match tls.read(&mut b) {
                        Ok(3) if b.starts_with(b"cut") => return,
                        Ok(k @ 1..) if tls.write_all(&b[..k]).is_ok() => {}
                        _ => break,
                    }
                }
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    port
}

/// TLS over a connection of `std/sockets`: the certificate is checked against the web's roots or the
/// program's own, a read waits beside a write, and an end that nobody said is an error.
#[test]
fn tls_runs_on_a_connection_on_both_engines() {
    let dir = scratch("net-tls");
    let src = std::fs::read_to_string(net_dir().join("tls.vyrn")).expect("the program");
    let own = format!("return {}\n", echo());
    let root = include_str!("../fetch/root.pem")
        .replace('\r', "")
        .replace('\n', "\\n");
    let src = (src.replace("return 1\n", &own)).replace("PEM", &root);
    std::fs::write(dir.join("tls.vyrn"), src).expect("write the program");
    let said = on_both_engines(&dir, "tls.vyrn");
    assert_eq!(
        said,
        "exit Some(0)
127.0.0.1: not trusted
example.com: not trusted
localhost: trusted
localhost: not trusted
quiet
hel|lo
both ways: true true 0
OK
up
cut: the connection is closed
done
"
    );
}

/// Runs `src` on both hosts, which have to say `want`.
fn both_say(name: &str, src: &str, want: &str) {
    let dir = scratch(name);
    std::fs::write(dir.join("p.vyrn"), src).expect("write the program");
    let said = on_both_engines(&dir, "p.vyrn");
    assert_eq!(said, format!("exit Some(0)\n{want}"));
}

/// A port outside 0 to 65535 and a host that is not plain digits reach nobody, and a name that
/// is an address in an odd form is looked up as the address it means.
#[test]
fn an_address_is_digits_and_a_port_that_exists() {
    both_say(
        "net-addresses",
        r#"import { print } from "std/io"
import { Datagrams, NetError, lookupHost } from "std/sockets"
import { Duration } from "std/time/duration"
fn run() -> Result<Bool, NetError> {
    for h in [
        "2130706433", "0177.0.0.1", "127.1", "0x7f.1", "127.0.0.1.", "1.2.3.256", "::ffff:127.0.0.1",
        "127.0.0.1",
    ] {
        print(match await lookupHost(h) {
            Ok(all) => String.join(all, " "),
            Err(e) => "\{e}",
        })
    }
    let a = await Datagrams.open("127.0.0.1", 0)?
    for (host, port) in [
        ("127.0.0.1", a.port + 65536),
        ("127.0.0.1", a.port - 65536),
        ("2130706433", a.port),
        ("127.0.0.1", a.port),
    ] {
        let sent = match await a.send(host, port, bytes("x")) {
            Ok(_) => true,
            Err(_) => false,
        }
        let came = match await a.receiveWithin(Duration.millis(100))? {
            Some(_) => true,
            None => false,
        }
        print("\{sent} \{came}")
    }
    return Ok(true)
}
fn main() -> Int64 {
    print("\{await run() ?? false}")
    return 0
}
"#,
        "no address has that name
no address has that name
no address has that name
no address has that name
no address has that name
no address has that name
127.0.0.1
127.0.0.1
false false\nfalse false\nfalse false\ntrue true\ntrue\n",
    );
}

/// A Unix socket is a file: a path that names none is refused.
#[cfg(unix)]
#[test]
fn a_path_that_names_no_file_takes_no_connections() {
    both_say(
        "net-paths",
        r#"import { print } from "std/io"
import { Listener } from "std/sockets"
fn main() -> Int64 {
    for path in ["", "\u{0}hidden", "cut\u{0}.sock", "x".repeat(200), "a.sock"] {
        match await Listener.openPath(path) {
            Ok(_) => print("listens"),
            Err(_) => print("refused"),
        }
    }
    return 0
}
"#,
        "refused\nrefused\nrefused\nrefused\nlistens\n",
    );
}

/// A connection that the program closed is read on for a while, and a peer that sends into it
/// without end holds up no timer.
#[test]
fn a_flood_into_a_closed_connection_stops_no_timer() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = l.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            std::thread::spawn(move || while s.write_all(&[b'x'; 1 << 20]).is_ok() {});
        }
    });
    let src = r#"import { print } from "std/io"
import { Connection, NetError } from "std/sockets"
import { sleep } from "std/task"
import { monotonic } from "std/time"
import { Duration } from "std/time/duration"
fn closed() -> Result<Bool, NetError> {
    for _ in 0..8 {
        await Connection.open("127.0.0.1", PORT)?
    }
    return Ok(true)
}
fn main() -> Int64 {
    print("\{await closed() ?? false}")
    let mut longest = Duration.millis(0)
    for _ in 0..300 {
        let from = monotonic()
        await sleep(Duration.millis(1))
        let took = monotonic() - from
        longest = if took > longest { took } else { longest }
    }
    print(if longest < Duration.millis(100) { "in time" } else { "late by \{longest}" })
    return 0
}
"#;
    both_say(
        "net-flood",
        &src.replace("PORT", &port.to_string()),
        "true\nin time\n",
    );
}

/// A connection that a cancelled accept took keeps its client's address for the next accept,
/// though the client left: an empty one says that the connection came by a Unix socket.
#[test]
fn a_connection_given_back_keeps_the_address_of_its_client() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = l.local_addr().expect("the bound port").port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut b = [0; 16];
            let n = s.read(&mut b).expect("the port");
            let own: u16 = std::str::from_utf8(&b[..n]).unwrap().parse().unwrap();
            let client = std::net::TcpStream::connect(("127.0.0.1", own)).expect("connect");
            s.write_all(b"1").expect("say that it did");
            let _ = s.read(&mut b);
            let now = Some(std::time::Duration::ZERO);
            (socket2::SockRef::from(&client).set_linger(now)).expect("a reset");
            drop(client);
            let _ = s.write_all(b"2");
        }
    });
    let src = r#"import { print } from "std/io"
import { Connection, Listener, NetError, Socket } from "std/sockets"
import { cancel } from "std/task"
let mut doors: Array<Listener> = []
fn taken() -> String {
    return match await doors[0].accept() {
        Ok(c) => "from \{c.peerHost}",
        Err(e) => "\{e}",
    }
}
fn run() -> Result<Bool, NetError> {
    doors.push(await Listener.open("127.0.0.1", 0)?)
    let c = await Connection.open("127.0.0.1", PORT)?
    await c.write(bytes(doors[0].port.toString()))?
    await c.read(1)?
    let t = fork taken()
    cancel(t)
    await c.write(bytes("x"))?
    await c.read(1)?
    print(await taken())
    return Ok(true)
}
fn main() -> Int64 {
    print("\{await run() ?? false}")
    return 0
}
"#;
    both_say(
        "net-given-back",
        &src.replace("PORT", &port.to_string()),
        "from 127.0.0.1\ntrue\n",
    );
}

/// A port of this machine where nothing listens takes no connection, though the system may give a
/// socket that asks for it that very port. Linux gives even ones to a connection.
#[cfg(target_os = "linux")]
#[test]
fn a_connection_is_never_with_itself() {
    both_say(
        "net-itself",
        r#"import { print } from "std/io"
import { Connection, Listener, NetError } from "std/sockets"
fn free() -> Int64 {
    for port in 20000..30000 {
        if let Ok(l) = await Listener.open("127.0.0.1", 2 * port) {
            return l.port
        }
    }
    return 0
}
fn main() -> Int64 {
    let port = await free()
    let mut open = 0
    for _ in 0..80000 {
        if let Ok(_) = await Connection.open("127.0.0.1", port) {
            open = open + 1
        }
    }
    print("\{open}")
    return 0
}
"#,
        "0\n",
    );
}

/// `finish` comes after the writes that wait: the other side reads them whole, then the end.
#[test]
fn a_finish_cuts_no_write_off() {
    both_say(
        "net-finish",
        r#"import { print } from "std/io"
import { Connection, Listener, NetError, Socket } from "std/sockets"
import { join, sleep } from "std/task"
import { Duration } from "std/time/duration"
let mut ends: Array<Connection> = []
fn write(n: Int64) -> String {
    return match await ends[0].write(bytes("w".repeat(n))) {
        Ok(_) => "written",
        Err(e) => "\{e}",
    }
}
fn finish() -> String {
    return match await ends[0].finish() {
        Ok(_) => "finished",
        Err(e) => "\{e}",
    }
}
fn run() -> Result<Bool, NetError> {
    let l = await Listener.open("127.0.0.1", 0)?
    ends.push(await Connection.open("127.0.0.1", l.port)?)
    let far = await l.accept()?
    let w = fork write(30000000)
    await sleep(Duration.millis(20))
    let f = fork finish()
    print((await far.readExactly(30000000)?).length)
    print((await far.read(1)?).length)
    print("\{await join(w)}, \{await join(f)}")
    return Ok(true)
}
fn main() -> Int64 {
    match await run() {
        Ok(_) => print("done"),
        Err(e) => print("\{e}"),
    }
    return 0
}
"#,
        "30000000\n0\nwritten, finished\ndone\n",
    );
}

/// A TLS 1.2 server of openssl, or of the LibreSSL of a Mac, behind a door. After the client's
/// line `go` the server asks for a new handshake and says `payday`, and for three seconds the
/// door lets nothing more in.
#[cfg(unix)]
fn asks_again() -> Option<(u16, std::thread::JoinHandle<()>)> {
    use std::process::{Command, Stdio};
    let fetch = net_dir().join("../fetch");
    Command::new("openssl").arg("version").output().ok()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    let serves = std::thread::spawn(move || {
        // One connection for each engine.
        for mut client in listener.incoming().flatten().take(2) {
            // LibreSSL takes no Unix socket.
            let free = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
            let at = free.local_addr().expect("the free port").port();
            drop(free);
            let mut server = Command::new("openssl")
                .args(["s_server", "-tls1_2", "-accept", &at.to_string()])
                .args(["-certform", "DER", "-keyform", "DER", "-cert"])
                .arg(fetch.join("server.der"))
                .arg("-key")
                .arg(fetch.join("server.key.der"))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("start openssl");
            let mut inner = loop {
                match std::net::TcpStream::connect(("127.0.0.1", at)) {
                    Ok(s) => break s,
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
                let ended = server.try_wait().expect("ask for its end");
                assert!(ended.is_none(), "openssl ended: {ended:?}");
            };
            let (mut from, mut to) = (inner.try_clone().unwrap(), client.try_clone().unwrap());
            std::thread::spawn(move || std::io::copy(&mut from, &mut to));
            let (shut, shuts) = std::sync::mpsc::channel();
            let mut tell = server.stdin.take().expect("its input");
            let mut said = server.stdout.take().expect("its output");
            std::thread::spawn(move || {
                let (mut all, mut b) = (Vec::new(), [0]);
                while !all.ends_with(b"go\n") {
                    said.read_exact(&mut b).expect("the line");
                    all.push(b[0]);
                }
                shut.send(()).expect("shut the door");
                tell.write_all(b"r\n").expect("ask again");
                std::thread::sleep(std::time::Duration::from_millis(200));
                tell.write_all(b"payday\n").expect("say it");
                let _ = std::io::copy(&mut said, &mut std::io::sink());
            });
            let mut b = [0; 65536];
            while let Ok(n @ 1..) = client.read(&mut b) {
                if inner.write_all(&b[..n]).is_err() {
                    break;
                }
                if shuts
                    .recv_timeout(std::time::Duration::from_millis(1))
                    .is_ok()
                {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                }
            }
            let _ = (server.kill(), server.wait());
        }
    });
    Some((port, serves))
}

/// A read that gives up keeps what came with a request for a new handshake, whose refusal waits
/// behind a write that the server does not take.
#[cfg(unix)]
#[test]
fn a_tls_read_waits_for_no_write_on_both_engines() {
    let dir = scratch("net-tls-again");
    let Some((port, serves)) = asks_again() else {
        eprintln!("NOTE: no openssl, so a request for a new handshake is unverified here");
        return;
    };
    let src = std::fs::read_to_string(net_dir().join("asked-again.vyrn")).expect("the program");
    let root = include_str!("../fetch/root.pem")
        .replace('\r', "")
        .replace('\n', "\\n");
    let src = (src.replace("return 1\n", &format!("return {port}\n"))).replace("PEM", &root);
    std::fs::write(dir.join("asked-again.vyrn"), src).expect("write the program");
    let said = on_both_engines(&dir, "asked-again.vyrn");
    assert_eq!(said, "exit Some(0)\nheard payday\n");
    serves.join().expect("the server");
}
