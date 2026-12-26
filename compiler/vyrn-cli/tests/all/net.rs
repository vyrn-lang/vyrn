//! `std/net`: each kind of socket against the program's own other end, on the embedded engine and
//! in a native binary. A page has no sockets, so the browser shim runs none.

use super::waits::on_both_engines;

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
by path true
end 0
file left: false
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
/// writes that wait on one connection send one after the other.
#[test]
fn a_cancelled_operation_loses_nothing_on_both_engines() {
    let said = on_both_engines(&net_dir(), "lost.vyrn");
    assert_eq!(
        said,
        "exit Some(0)\nole\nwhole\nwhole\nok ok mixed: false\n"
    );
}
