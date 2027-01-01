//! The system's `poll`, and what ends one from another thread. The event loop
//! ([`crate::ops::Net`]) waits here for every socket at once, so an operation
//! that waits costs no thread. `vyrn-codegen`'s `wasi_ops.c` waits the same way.

use std::net::UdpSocket;
use std::sync::atomic::{fence, AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(unix)]
pub type Fd = std::os::fd::RawFd;
#[cfg(windows)]
pub type Fd = std::os::windows::io::RawSocket;

/// The system's number of the socket `s`.
#[cfg(unix)]
pub fn fd(s: &impl std::os::fd::AsRawFd) -> Fd {
    s.as_raw_fd()
}
#[cfg(windows)]
pub fn fd(s: &impl std::os::windows::io::AsRawSocket) -> Fd {
    s.as_raw_socket()
}

/// A socket to wait for, as `struct pollfd` lays it out.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Watch {
    fd: Fd,
    events: i16,
    came: i16,
}

/// What an operation waits for on its socket.
#[derive(Clone, Copy, PartialEq)]
pub enum For {
    /// Bytes, a connection or the end.
    Input,
    /// Room to write, or the end of a `connect`.
    Room,
}

#[cfg(unix)]
const INPUT: i16 = 1;
#[cfg(unix)]
const ROOM: i16 = 4;
/// `POLLRDNORM | POLLRDBAND` and `POLLWRNORM`.
#[cfg(windows)]
const INPUT: i16 = 0x300;
#[cfg(windows)]
const ROOM: i16 = 0x10;

impl Watch {
    pub fn new(fd: Fd, what: For) -> Watch {
        let events = match what {
            For::Input => INPUT,
            For::Room => ROOM,
        };
        Watch {
            fd,
            events,
            came: 0,
        }
    }

    /// A row that asks nothing of its socket, which stays open.
    pub fn never(self) -> Watch {
        Watch {
            events: 0,
            came: 0,
            ..self
        }
    }

    /// Whether what it waits for came, the socket's end or error included.
    pub fn came(&self) -> bool {
        self.came != 0
    }
}

#[cfg(unix)]
mod sys {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub type Count = std::ffi::c_ulong;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub type Count = std::ffi::c_uint;

    extern "C" {
        pub fn poll(watched: *mut super::Watch, n: Count, ms: i32) -> i32;
    }
}

#[cfg(windows)]
mod sys {
    pub type Count = u32;

    // Spelled as `windows-sys` spells it (`libraries_loaded_when_used` in build.rs).
    #[link(name = "ws2_32.dll", kind = "raw-dylib", modifiers = "+verbatim")]
    extern "system" {
        #[link_name = "WSAPoll"]
        pub fn poll(watched: *mut super::Watch, n: Count, ms: i32) -> i32;
    }
}

/// Waits until one of `watched` answers, at most `left`, or for ever without it.
/// A signal ends the wait early.
pub fn poll(watched: &mut [Watch], left: Option<Duration>) {
    // Rounded up, so a wait does not end before its time and spin.
    let ms = left.map_or(-1, |d| {
        i32::try_from(d.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX)
    });
    // SAFETY: `watched` is `n` rows of the layout the system reads and writes.
    let n = unsafe { sys::poll(watched.as_mut_ptr(), watched.len() as sys::Count, ms) };
    if n < 0 {
        watched.iter_mut().for_each(|w| w.came = 0);
    }
}

/// Ends a [`poll`] from another thread: a socket that is connected to itself.
/// It exists from the first wait that polls.
#[derive(Default)]
pub struct Waker {
    armed: AtomicBool,
    socket: OnceLock<UdpSocket>,
}

impl Waker {
    /// The socket to watch.
    pub fn fd(&self) -> Fd {
        fd(self.socket.get_or_init(|| {
            UdpSocket::bind(("127.0.0.1", 0))
                .and_then(|s| {
                    s.connect(s.local_addr()?)?;
                    s.set_nonblocking(true)?;
                    Ok(s)
                })
                .unwrap_or_else(|e| panic!("no socket of this machine's own: {e}"))
        }))
    }

    /// The event loop is about to look at its channel and to poll.
    pub fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
        fence(Ordering::SeqCst);
    }

    /// The event loop polls no more.
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
        if let Some(s) = self.socket.get() {
            while s.recv(&mut [0; 8]).is_ok() {}
        }
    }

    /// Ends the poll of the event loop, if it polls. What it should find is on
    /// its channel already.
    pub fn wake(&self) {
        fence(Ordering::SeqCst);
        if self.armed.load(Ordering::SeqCst) {
            if let Some(s) = self.socket.get() {
                let _ = s.send(&[0]);
            }
        }
    }
}
