//! Runs the code that Vyrn compiled: its memory, its calls, and what it asks of the system.

use std::ffi::c_void;
use std::io::Write;

/// Why a call gave no result: a check in the Vyrn code did not hold.
///
/// The value it was made on can be used again, as if the call had not been made. There is one
/// exception: if the function had begun and the module has state that may change, each later call
/// fails too, and `new` makes a fresh value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed(String);

impl std::fmt::Display for Failed {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

impl std::error::Error for Failed {}

/// The start of the code, as `struct program` of Vyrn's own hosts.
#[repr(C)]
struct Head {
    pages: u64,
    most: u64,
    stack: u64,
    globals: [u64; 8],
    wide: u32,
    stack_pointer: u32,
    nesting: u32,
    data: u32,
    entries: [u32; 9],
    /// Where the functions stand that this file calls.
    functions: u32,
}

/// What takes a result: whether it is the one of `Ok` or `Some`, its address, and how many
/// elements stand there.
type Take<'a> = dyn FnMut(bool, *const u8, usize) + 'a;

/// What the code finds by its place. The fields up to `left` are its own.
#[repr(C)]
pub struct Instance {
    memory: *mut u8,
    end: *mut u8,
    page: u32,
    pages: u64,
    most: u64,
    size: u64,
    wide: bool,
    globals: [u64; 8],
    left: usize,
    /// What the code said on the way out.
    said: Vec<u8>,
    /// The number with which the code ended its program.
    ended: u32,
    /// Whether the function that was called has begun, and the blocks of its arguments until then.
    begun: bool,
    given: Vec<u64>,
    take: Option<*mut Take<'static>>,
}

const PAGE: u64 = 1 << 16;
/// What each call says after one that changed the state and did not end.
const LOST: &str = "an earlier call failed while it ran, so the state of this value is lost: make a new one";
/// The room before and after the memory that nothing may touch. The code tests no address: one
/// outside ends the process.
const ROOM: u64 = 1 << 32;
/// The most memory one value takes. Only what it uses is given to it.
const WIDEST: u64 = 1 << 36;

/// The code with its own memory. One thread at a time uses it.
pub struct Program {
    at: Box<Instance>,
    /// The place of the stack pointer among the globals and its value between two calls, and the
    /// place in memory that counts open regions.
    stack: (usize, u64),
    nesting: u64,
    /// The place of the function that frees an argument, if the code has state that may change.
    frees: Option<usize>,
    /// Whether that state is lost.
    lost: bool,
}

// SAFETY: the instance holds its memory alone, and nothing in it belongs to a thread.
unsafe impl Send for Program {}

fn head() -> *const Head {
    let at = crate::code::code as *const () as usize;
    at.next_multiple_of(64) as *const Head
}

/// The function of the code at the place `k` of its table.
///
/// # Safety
///
/// `F` must be its type.
unsafe fn function<F: Copy>(k: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    let head = head();
    // SAFETY: the table stands at `functions`, and each number in it counts from the head.
    unsafe {
        let table = head.cast::<u8>().add((*head).functions as usize);
        let place = table.cast::<u32>().add(k).read() as usize;
        std::mem::transmute_copy(&head.cast::<u8>().add(place))
    }
}

impl Program {
    /// Gives the code its memory and runs its start. `frees` is the place of the function that frees
    /// an argument, if the code has state that may change.
    pub fn new(frees: Option<usize>) -> Result<Program, Failed> {
        // SAFETY: the code starts with its head.
        let head_ = unsafe { &*head() };
        let Some(room) = system::reserve(WIDEST + 2 * ROOM) else {
            return Err(Failed("there is no room for its memory".into()));
        };
        // SAFETY: the memory starts behind the first room.
        let memory = unsafe { room.add(ROOM as usize) };
        let at = Box::new(Instance {
            memory,
            end: memory.wrapping_add(WIDEST as usize),
            page: PAGE as u32,
            pages: head_.pages,
            most: head_.most.min(WIDEST / PAGE),
            size: head_.pages * PAGE,
            wide: true,
            globals: head_.globals,
            left: 0,
            said: Vec::new(),
            ended: 1,
            begun: false,
            given: Vec::new(),
            take: None,
        });
        let stack = head_.stack_pointer as usize;
        let mut made = Program {
            stack: (stack, at.globals[stack]),
            nesting: at.globals[head_.nesting as usize],
            at,
            frees,
            lost: false,
        };
        if !system::open(memory, head_.pages * PAGE) {
            return Err(Failed("there is no memory for it".into()));
        }
        // SAFETY: each piece of data says where it goes, how long it is, and its bytes.
        unsafe {
            let mut data = head().cast::<u8>().add(head_.data as usize);
            loop {
                let to = data.cast::<u64>().read_unaligned();
                if to == u64::MAX {
                    break;
                }
                let count = data.add(8).cast::<u64>().read_unaligned() as usize;
                let from = data.add(16);
                std::ptr::copy_nonoverlapping(from, memory.add(to as usize), count);
                data = from.add(count);
            }
        }
        // A program ends after its start, and 0 says that all went well.
        if !made.run(1, &mut [0], &mut |_, _, _| {}) {
            let why = made.restored();
            if std::mem::replace(&mut made.at.ended, 1) != 0 {
                return Err(why);
            }
        }
        made.stack.1 = made.at.globals[stack];
        Ok(made)
    }

    /// Calls the function `k`, and gives its number, or what stands there if it has none.
    #[inline]
    pub fn number<const N: usize>(&mut self, k: usize, mut words: [u64; N]) -> Result<u64, Failed> {
        self.enter(k + 2, &mut words, &mut |_, _, _| {})?;
        Ok(words[0])
    }

    /// Calls the function `k`, and gives what `read` makes of its result: whether that is the one of
    /// `Ok` or `Some`, its address, and how many elements stand there. `None` if it has none.
    #[inline]
    pub fn maybe<const N: usize, T>(
        &mut self,
        k: usize,
        mut words: [u64; N],
        read: impl Fn(bool, *const u8, usize) -> T,
    ) -> Result<Option<T>, Failed> {
        let mut out = None;
        self.enter(k + 2, &mut words, &mut |good, at, n| out = Some(read(good, at, n)))?;
        Ok(out)
    }

    /// As [`Program::maybe`], for a function that always has a result.
    #[inline]
    pub fn value<const N: usize, T>(
        &mut self,
        k: usize,
        words: [u64; N],
        read: impl Fn(bool, *const u8, usize) -> T,
    ) -> Result<T, Failed> {
        self.maybe(k, words, read).map(|out| out.expect("the function hands its result over"))
    }

    #[inline]
    fn enter(&mut self, k: usize, words: &mut [u64], take: &mut Take<'_>) -> Result<(), Failed> {
        if self.lost {
            return Err(Failed(LOST.into()));
        }
        self.at.begun = false;
        self.at.given.clear();
        match self.run(k, words, take) {
            true => Ok(()),
            false => Err(self.failed()),
        }
    }

    /// Whether the function `k` ran to its end.
    #[inline]
    fn run(&mut self, k: usize, words: &mut [u64], take: &mut Take<'_>) -> bool {
        let at: *mut Instance = &mut *self.at;
        // SAFETY: each such function of the code has this type. It uses `take` only until it ends.
        unsafe {
            let run: extern "C" fn(*mut Instance, *mut u64) -> i32 = function(k);
            (*at).take = Some(std::mem::transmute::<*mut Take<'_>, *mut Take<'static>>(take));
            run(at, words.as_mut_ptr()) == 0
        }
    }

    /// Makes the instance ready for the next call after one that gave up, if it can be used again.
    #[cold]
    fn failed(&mut self) -> Failed {
        let why = self.restored();
        match self.frees {
            // A value may be half changed: its block freed, and its new one not yet written down.
            Some(_) if self.at.begun => self.lost = true,
            Some(free) => {
                for block in std::mem::take(&mut self.at.given) {
                    self.lost |= !self.run(free, &mut [block], &mut |_, _, _| {});
                }
            }
            // With no state, it starts again, and what the call had taken is free.
            None => match Program::new(None) {
                Ok(new) => *self = new,
                Err(_) => self.lost = true,
            },
        }
        why
    }

    /// Takes back what a call that gave up left on the stack, and gives its reason.
    fn restored(&mut self) -> Failed {
        let (place, value) = self.stack;
        self.at.globals[place] = value;
        // SAFETY: the word stands in the memory.
        unsafe { self.at.memory.add(self.nesting as usize).cast::<u32>().write(0) };
        let said = std::mem::take(&mut self.at.said);
        let said = String::from_utf8_lossy(&said);
        let said = said.trim_end();
        Failed(said.strip_prefix("error: ").unwrap_or(said).to_string())
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        system::release(self.at.memory.wrapping_sub(ROOM as usize), WIDEST + 2 * ROOM);
    }
}

/// The one value that the code hands over.
///
/// # Safety
///
/// It must stand there, and be as Rust lays out a `T`.
pub unsafe fn one<T: Copy>(at: *const u8) -> T {
    // SAFETY: the caller says so.
    unsafe { at.cast::<T>().read_unaligned() }
}

/// The `count` elements that the code hands over.
///
/// # Safety
///
/// They must stand there, and be as Rust lays out a `T`.
pub unsafe fn elements<T: Copy>(from: *const u8, count: usize) -> Vec<T> {
    if count == 0 {
        return Vec::new();
    }
    // SAFETY: the caller says so.
    unsafe { std::slice::from_raw_parts(from.cast::<T>(), count) }.to_vec()
}

/// The text of `count` bytes that the code hands over.
///
/// # Safety
///
/// It must stand there. A `String` of Vyrn is always UTF-8.
pub unsafe fn text(from: *const u8, count: usize) -> String {
    // SAFETY: the caller says so.
    unsafe { String::from_utf8_unchecked(elements(from, count)) }
}

// What the code calls. None of them may hold a value that needs to be dropped as it gives up.

/// Leaves the call that runs.
unsafe fn give_up(at: *mut Instance) -> ! {
    // SAFETY: the first function of the code is this one, and it does not come back.
    unsafe {
        let leave: extern "C" fn(*mut Instance) -> ! = function(0);
        leave(at)
    }
}

pub unsafe extern "C" fn trap(code: u32, at: *mut Instance) {
    let why = match code {
        2 => "integer overflow on divide or truncation",
        3 => "integer divide by zero",
        _ => "the code reached a place it never should",
    };
    // SAFETY: the code hands its own instance over.
    unsafe {
        (*at).said.extend(why.as_bytes());
        give_up(at)
    }
}

pub unsafe extern "C" fn grow(at: *mut Instance, more: u64) -> u64 {
    // SAFETY: as in `trap`.
    let at = unsafe { &mut *at };
    let old = at.pages;
    if more > at.most - old || !system::open(at.memory.wrapping_add(at.size as usize), more * PAGE) {
        return u64::MAX;
    }
    at.pages = old + more;
    at.size = at.pages * PAGE;
    old
}

pub unsafe extern "C" fn proc_exit(at: *mut Instance, code: u32) {
    // SAFETY: as in `trap`.
    unsafe {
        (*at).ended = code;
        give_up(at)
    }
}

/// A piece of what `fd_write` writes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Part {
    at: u64,
    len: u64,
}

pub unsafe extern "C" fn fd_write(
    at: *mut Instance,
    to: u32,
    parts: u64,
    count: u32,
    written: u64,
) -> u32 {
    const NO_SUCH_FILE: u32 = 8;
    const FAILED: u32 = 29;
    // SAFETY: the addresses are those of the code's memory.
    unsafe {
        let at = &mut *at;
        let mut all = 0;
        for k in 0..count as usize {
            let part = at.memory.add(parts as usize).cast::<Part>().add(k).read();
            let text = std::slice::from_raw_parts(at.memory.add(part.at as usize), part.len as usize);
            match to {
                1 if std::io::stdout().write_all(text).is_err() => return FAILED,
                1 => {}
                2 => at.said.extend(text),
                _ => return NO_SUCH_FILE,
            }
            all += part.len;
        }
        at.memory.add(written as usize).cast::<u64>().write(all);
    }
    0
}

pub unsafe extern "C" fn clock(at: *mut Instance, which: u32, _precision: u64, to: u64) -> u32 {
    use std::sync::OnceLock;
    use std::time::{Instant, SystemTime};
    static START: OnceLock<Instant> = OnceLock::new();
    let now = match which {
        0 => SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default(),
        _ => START.get_or_init(Instant::now).elapsed(),
    };
    // SAFETY: as in `fd_write`.
    unsafe { (*at).memory.add(to as usize).cast::<u64>().write(now.as_nanos() as u64) };
    0
}

pub unsafe extern "C" fn random(at: *mut Instance, to: u64, count: u64) -> u32 {
    // SAFETY: as in `fd_write`.
    let ok = unsafe { system::random((*at).memory.add(to as usize), count as usize) };
    if ok { 0 } else { 29 }
}

/// The code has no environment: what its runtime looks for there is for a program of its own.
pub unsafe extern "C" fn no_names(at: *mut Instance, count: u64, bytes: u64) -> u32 {
    // SAFETY: as in `fd_write`.
    unsafe {
        (*at).memory.add(count as usize).cast::<u64>().write(0);
        (*at).memory.add(bytes as usize).cast::<u64>().write(0);
    }
    0
}

pub unsafe extern "C" fn names(_: *mut Instance, _names: u64, _bytes: u64) -> u32 {
    0
}

/// `vyrn_hand` of `std/runtime/foreign`: a result.
pub unsafe extern "C" fn hand(at: *mut Instance, good: u32, from: u64, count: u64) {
    // SAFETY: the address is one of the code's memory, and `take` lives until the call ends.
    unsafe {
        let from = (*at).memory.add(from as usize);
        if let Some(take) = (*at).take {
            (*take)(good != 0, from, count as usize);
        }
    }
}

/// `vyrn_adopt` of `std/runtime/foreign`: what is lent to a function stays the caller's.
pub unsafe extern "C" fn adopt(_: *mut Instance, _at: u64, _count: u64, _release: u64, _number: u64) -> u64 {
    0
}

/// `vyrn_take` of `std/runtime/foreign`: copies an argument into the code's memory.
pub unsafe extern "C" fn take(
    at: *mut Instance,
    from: u64,
    count: u64,
    _release: u64,
    _number: u64,
    to: u64,
    bytes: u64,
) {
    _ = count;
    // SAFETY: a caller lends what is at `from` until the call ends.
    unsafe {
        (*at).given.push(to);
        let to = (*at).memory.add(to as usize);
        std::ptr::copy_nonoverlapping(from as *const u8, to, bytes as usize);
    }
}

/// `vyrn_begin` of `std/runtime/foreign`.
pub unsafe extern "C" fn begin(at: *mut Instance) {
    // SAFETY: as in `trap`.
    unsafe { (*at).begun = true }
}

#[cfg(unix)]
mod system {
    use super::c_void;

    unsafe extern "C" {
        fn mmap(at: *mut c_void, n: usize, open: i32, how: i32, file: i32, from: i64) -> *mut c_void;
        fn munmap(at: *mut c_void, n: usize) -> i32;
        fn mprotect(at: *mut c_void, n: usize, open: i32) -> i32;
    }

    /// Private, with no file, and with nothing set aside for it.
    const HOW: i32 = if cfg!(target_vendor = "apple") { 0x2 | 0x1000 | 0x40 } else { 0x2 | 0x20 | 0x4000 };

    pub fn reserve(n: u64) -> Option<*mut u8> {
        // SAFETY: a new place, which nothing uses yet.
        let at = unsafe { mmap(std::ptr::null_mut(), n as usize, 0, HOW, -1, 0) };
        (at.addr() != usize::MAX).then_some(at.cast())
    }

    pub fn open(at: *mut u8, n: u64) -> bool {
        // SAFETY: a part of what `reserve` gave.
        n == 0 || unsafe { mprotect(at.cast(), n as usize, 3) } == 0
    }

    pub fn release(at: *mut u8, n: u64) {
        // SAFETY: what `reserve` gave, and nothing uses it any more.
        unsafe { munmap(at.cast(), n as usize) };
    }

    pub unsafe fn random(to: *mut u8, n: usize) -> bool {
        use std::io::Read;
        // SAFETY: the caller's.
        let to = unsafe { std::slice::from_raw_parts_mut(to, n) };
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(to)).is_ok()
    }
}

#[cfg(windows)]
mod system {
    use super::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *mut c_void, n: usize, how: u32, open: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, n: usize, how: u32) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        #[link_name = "SystemFunction036"]
        fn random_bytes(to: *mut u8, n: u32) -> u8;
    }

    pub fn reserve(n: u64) -> Option<*mut u8> {
        // SAFETY: a new place, which nothing uses yet.
        let at = unsafe { VirtualAlloc(std::ptr::null_mut(), n as usize, 0x2000, 1) };
        (!at.is_null()).then_some(at.cast())
    }

    pub fn open(at: *mut u8, n: u64) -> bool {
        // SAFETY: a part of what `reserve` gave.
        n == 0 || !unsafe { VirtualAlloc(at.cast(), n as usize, 0x1000, 4) }.is_null()
    }

    pub fn release(at: *mut u8, _n: u64) {
        // SAFETY: what `reserve` gave, and nothing uses it any more.
        unsafe { VirtualFree(at.cast(), 0, 0x8000) };
    }

    pub unsafe fn random(to: *mut u8, n: usize) -> bool {
        // SAFETY: the caller's.
        unsafe { random_bytes(to, n as u32) != 0 }
    }
}
