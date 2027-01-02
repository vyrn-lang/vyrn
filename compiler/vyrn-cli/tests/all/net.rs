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

/// A TLS 1.2 server of openssl behind a door. After the client's line `go` the server asks for a
/// new handshake and says `payday`, and for three seconds the door lets nothing more in.
#[cfg(unix)]
fn asks_again(dir: &std::path::Path) -> Option<u16> {
    use std::process::{Command, Stdio};
    let fetch = net_dir().join("../fetch");
    Command::new("openssl").arg("version").output().ok()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
    let port = listener.local_addr().expect("the bound port").port();
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        for (k, mut client) in listener.incoming().flatten().enumerate() {
            let path = dir.join(format!("{k}.sock"));
            let mut server = Command::new("openssl")
                .args(["s_server", "-tls1_2", "-naccept", "1", "-unix"])
                .arg(&path)
                .args(["-certform", "DER", "-keyform", "DER", "-cert"])
                .arg(fetch.join("server.der"))
                .arg("-key")
                .arg(fetch.join("server.key.der"))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("start openssl");
            let mut inner = loop {
                match std::os::unix::net::UnixStream::connect(&path) {
                    Ok(s) => break s,
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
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
    Some(port)
}

/// A read that gives up keeps what came with a request for a new handshake, whose refusal waits
/// behind a write that the server does not take.
#[cfg(unix)]
#[test]
fn a_tls_read_waits_for_no_write_on_both_engines() {
    let dir = scratch("net-tls-again");
    let Some(port) = asks_again(&dir) else {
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
}
