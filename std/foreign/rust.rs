//! The helpers of the Rust that calls a crate (`std/foreign/rust`).
//!
//! `memory` is the program's memory, and an address counts from it. `slots` holds the values of a
//! call, as `std/foreign` says.

#![allow(dead_code, unused_imports)]

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_void};
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind, set_hook, take_hook};
use std::sync::{Once, OnceLock};
use std::thread::{self, ThreadId};

/// A number of Vyrn as the crate takes it, and the other way. `usize` and `isize` are 64-bit
/// numbers in Vyrn.
#[diagnostic::on_unimplemented(message = "the declaration and the Rust function do not agree: one says `{Self}`, and the other `{T}`", label = "no `{T}`")]
pub trait Fits<T> {
    fn fit(self) -> T;
}

impl<T> Fits<T> for T {
    #[inline(always)]
    fn fit(self) -> T {
        self
    }
}

impl<T: Copy> Fits<T> for &T {
    #[inline(always)]
    fn fit(self) -> T {
        *self
    }
}

macro_rules! sized {
    ($($a:ty => $b:ty),*) => {$(
        impl Fits<$b> for $a {
            #[inline(always)]
            fn fit(self) -> $b {
                match <$b>::try_from(self) {
                    Ok(v) => v,
                    Err(_) => panic!("{self} does not fit in {}", stringify!($b)),
                }
            }
        }
    )*};
}
sized!(i64 => usize, usize => i64, i64 => isize, isize => i64, u64 => usize, usize => u64, char => u32, u32 => char);

/// A function with no result is declared to return `true` in a `Result`, which needs a value.
impl Fits<bool> for () {
    fn fit(self) -> bool {
        true
    }
}

/// The thread of the program that calls the crate.
static CALLER: OnceLock<ThreadId> = OnceLock::new();
static LISTENS: Once = Once::new();

thread_local! {
    /// Whether this thread makes a call for the program ([`later`]).
    static ASIDE: Cell<bool> = const { Cell::new(false) };
    /// Where its last panic started.
    static PLACE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs `call` of the function `of`, its name and the line of its declaration. A panic of it ends the
/// program with this message, and not the process.
#[cfg(not(target_family = "wasm"))]
#[inline(always)]
pub fn guard(of: &(&str, &str), call: impl FnOnce()) -> *const c_char {
    if CALLER.get().is_none() {
        listen();
    }
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(()) => std::ptr::null(),
        Err(why) => ended(of.0, of.1, why),
    }
}

#[cfg(not(target_family = "wasm"))]
unsafe extern "C" {
    fn vyrn_stop(why: *const c_char);
}

/// A panic of a page's library has ended the program before this.
#[cfg(target_family = "wasm")]
unsafe fn vyrn_stop(_: *const c_char) {}

#[cfg(target_family = "wasm")]
pub use page::guard;

/// Ends the program if `why` says that the call could not be made.
#[inline(always)]
pub unsafe fn made(why: *const c_char) {
    if !why.is_null() {
        unsafe { vyrn_stop(why) }
    }
}

/// Keeps quiet about a panic of a thread that calls the crate for the program, which [`ended`]
/// tells. One of a thread that the crate started is told as before.
#[cold]
fn listen() {
    if !ASIDE.get() {
        let _ = CALLER.set(thread::current().id());
    }
    LISTENS.call_once(|| {
        let before = take_hook();
        set_hook(Box::new(move |why| {
            if !ASIDE.get() && CALLER.get() != Some(&thread::current().id()) {
                return before(why);
            }
            let at = why.location().map(|l| format!(" at {}:{}", short(l.file()), l.line()));
            PLACE.set(at.unwrap_or_default());
        }));
    });
}

/// A call that another thread makes, as `ForeignCall` of `std/foreign` says.
#[repr(C)]
struct Job {
    run: unsafe extern "C" fn(*mut Job, u64),
    give: unsafe extern "C" fn(*mut c_void, u64, u64),
    why: *const c_char,
    slot: u64,
    call: unsafe fn(*mut u8, *mut u64) -> *const c_char,
    memory: *mut u8,
    slots: Vec<u64>,
}

/// The address of a job that makes `call` with `slots`.
pub fn later(
    call: unsafe fn(*mut u8, *mut u64) -> *const c_char,
    memory: *mut u8,
    slots: &[u64],
) -> u64 {
    unsafe extern "C" fn run(job: *mut Job, _: u64) {
        let job = unsafe { &mut *job };
        ASIDE.set(true);
        job.why = unsafe { (job.call)(job.memory, job.slots.as_mut_ptr()) };
        ASIDE.set(false);
        job.slot = job.slots[0];
    }
    unsafe extern "C" fn give(_: *mut c_void, _: u64, job: u64) {
        drop(unsafe { Box::from_raw(job as usize as *mut Job) })
    }
    // Slot 0 takes the result, also of a call with no argument.
    let mut slots = slots.to_vec();
    slots.resize(slots.len().max(1), 0);
    let why = std::ptr::null();
    let job = Job { run, give, why, slot: 0, call, memory, slots };
    Box::into_raw(Box::new(job)) as usize as u64
}

/// Compiles only if two threads may read a `T` at once.
pub fn shared<T: Sync>() {}

/// Compiles only if a `T` may go to another thread.
pub fn sent<T: Send>() {}

/// The path of a crate's file from the crate's own folder on, which names its version.
fn short(file: &str) -> &str {
    let Some(at) = file.rfind("/src/").or_else(|| file.rfind("\\src\\")) else {
        return file;
    };
    let start = file[..at].rfind(['/', '\\']).map_or(0, |k| k + 1);
    &file[start..]
}

#[cold]
fn ended(name: &str, line: &str, why: Box<dyn std::any::Any + Send>) -> *const c_char {
    if why.is::<Ended>() {
        return c"".as_ptr();
    }
    let text = ended_text(name, line, &PLACE.take(), &*why).replace('\0', " ");
    // The program ends with it.
    CString::new(text).unwrap_or_default().into_raw()
}

/// What a program says that a panic ended.
fn ended_text(name: &str, line: &str, place: &str, why: &(dyn std::any::Any + Send)) -> String {
    let why = match (why.downcast_ref::<&str>(), why.downcast_ref::<String>()) {
        (Some(s), _) => s,
        (_, Some(s)) => s.as_str(),
        _ => "it gives no reason",
    };
    format!("the Rust function {name} panicked{place}: {why} ({line})")
}

/// Slot `k`.
#[inline(always)]
pub unsafe fn slot(slots: *mut u64, k: usize) -> u64 {
    unsafe { *slots.add(k) }
}

/// The place that the address in slot `k` counts to.
#[inline(always)]
pub unsafe fn at<T>(memory: *mut u8, slots: *mut u64, k: usize) -> *mut T {
    let count = unsafe { slot(slots, k) } as usize;
    // The memory of a page starts at address 0, and nothing may be counted from that in Rust.
    if cfg!(target_family = "wasm") {
        return std::ptr::with_exposed_provenance_mut(count);
    }
    unsafe { memory.add(count).cast() }
}

/// What is lent lives as long as this local of the call, so a function that wants to keep it
/// does not compile.
pub struct Call;

/// The array that slots `k` and `k + 1` lend.
#[inline(always)]
pub unsafe fn lent<'a, T>(_: &'a Call, memory: *mut u8, slots: *mut u64, k: usize) -> &'a [T] {
    unsafe { std::slice::from_raw_parts(at(memory, slots, k), slot(slots, k + 1) as usize) }
}

/// The array that slots `k` and `k + 1` lend to be written.
#[inline(always)]
pub unsafe fn lent_mut<'a, T>(_: &'a Call, memory: *mut u8, slots: *mut u64, k: usize) -> &'a mut [T] {
    unsafe { std::slice::from_raw_parts_mut(at(memory, slots, k), slot(slots, k + 1) as usize) }
}

/// The text that slots `k` and `k + 1` lend.
#[inline(always)]
pub unsafe fn text<'a>(call: &'a Call, memory: *mut u8, slots: *mut u64, k: usize) -> &'a str {
    // A String of Vyrn is UTF-8.
    unsafe { std::str::from_utf8_unchecked(lent(call, memory, slots, k)) }
}

/// The place that the address in slot `k` counts to, lent to be written.
#[inline(always)]
pub unsafe fn place<'a, T>(_: &'a Call, memory: *mut u8, slots: *mut u64, k: usize) -> &'a mut T {
    unsafe { &mut *at(memory, slots, k) }
}

/// A function of the program that lives as long as the call, and that no other thread may have.
/// `std/foreign` says how it is called.
pub struct Lent<'a> {
    call: usize,
    program: usize,
    at: u64,
    number: u64,
    of: PhantomData<(&'a Call, *const FunctionOfTheProgram)>,
}

/// Stands in what rustc says of a crate that wants the function on another thread.
pub struct FunctionOfTheProgram;

/// What unwinds the crate after the program has ended inside a function it lent.
struct Ended;

impl<'a> Lent<'a> {
    /// The function of the address in slot `k`.
    #[cfg(feature = "loaded")]
    #[inline(always)]
    pub unsafe fn new(_: &'a Call, slots: *mut u64, k: usize, number: u64) -> Lent<'a> {
        let call = unsafe { *slots.sub(1) } as usize;
        Lent { call, program: 0, at: unsafe { slot(slots, k) }, number, of: PhantomData }
    }

    /// The function of the address in slot `k`.
    #[cfg(target_family = "wasm")]
    #[inline(always)]
    pub unsafe fn new(_: &'a Call, slots: *mut u64, k: usize, number: u64) -> Lent<'a> {
        let call = unsafe { page::vyrn_callback(number) } as usize;
        Lent { call, program: 0, at: unsafe { slot(slots, k) }, number, of: PhantomData }
    }

    /// The function of the address in slot `k`.
    #[cfg(not(any(feature = "loaded", target_family = "wasm")))]
    #[inline(always)]
    pub unsafe fn new(_: &'a Call, slots: *mut u64, k: usize, number: u64) -> Lent<'a> {
        unsafe extern "C" {
            fn vyrn_callback(number: u64, program: *mut *mut c_void) -> *const c_void;
            fn vyrn_lent() -> *mut u32;
        }
        let mut program = std::ptr::null_mut();
        unsafe {
            *vyrn_lent() += 1;
            let call = vyrn_callback(number, &mut program) as usize;
            Lent { call, program: program as usize, at: slot(slots, k), number, of: PhantomData }
        }
    }

    // A closure that reads the fields would hold them alone, and they say nothing of the call.
    #[inline(always)]
    pub fn call(&self) -> *const c_void {
        self.call as *const c_void
    }

    #[inline(always)]
    pub fn program(&self) -> *mut c_void {
        self.program as *mut c_void
    }

    #[inline(always)]
    pub fn at(&self) -> u64 {
        self.at
    }

    /// Calls the function with `slots`, and gives its result.
    #[inline(always)]
    pub fn back(&self, slots: &mut [u64]) -> u64 {
        let call: unsafe extern "C" fn(u64, *mut u64) -> std::ffi::c_int =
            unsafe { std::mem::transmute(self.call) };
        if unsafe { call(self.number, slots.as_mut_ptr()) } != 0 {
            resume_unwind(Box::new(Ended))
        }
        slots[0]
    }
}

#[cfg(not(any(feature = "loaded", target_family = "wasm")))]
impl Drop for Lent<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe extern "C" {
            fn vyrn_lent() -> *mut u32;
        }
        unsafe { *vyrn_lent() -= 1 }
    }
}

/// The text that a function of the program returned, as `Callback` says.
pub fn given_text(at: u64) -> String {
    #[repr(C)]
    struct Given {
        give: unsafe extern "C" fn(*mut c_void),
        length: u64,
    }
    assert!(at != 0, "out of memory");
    let at = at as usize as *mut Given;
    unsafe {
        let bytes = std::slice::from_raw_parts(at.add(1).cast::<u8>(), (*at).length as usize);
        let text = String::from_utf8_unchecked(bytes.to_vec());
        ((*at).give)(at.cast());
        text
    }
}

/// The value the program holds at the address `p` of this process.
#[inline(always)]
pub unsafe fn held<'a, T>(_: &'a Call, p: u64) -> &'a mut T {
    unsafe { &mut *(p as usize as *mut T) }
}

/// The value at `p`, which the program gives back.
#[inline(always)]
pub unsafe fn given<T>(p: u64) -> T {
    unsafe { *Box::from_raw(p as usize as *mut T) }
}

/// Gives the program a value to hold, which may borrow nothing of the call.
#[inline(always)]
pub fn hold<T: 'static>(v: T) -> u64 {
    Box::into_raw(Box::new(v)) as usize as u64
}

/// Where a text or an array stands that the program copies, in the order `KeptElements` says.
#[repr(C)]
pub struct Kept {
    at: u64,
    count: u64,
    bytes: u64,
    release: u64,
    number: u64,
    room: u64,
    utf8: u64,
}

#[cfg(feature = "room")]
use vyrn_memory::room;
#[cfg(not(feature = "room"))]
fn room(_: usize, _: usize) -> u64 {
    0
}

unsafe extern "C" fn release<T>(at: *mut c_void, count: u64, capacity: u64) {
    drop(unsafe { Vec::<T>::from_raw_parts(at.cast(), count as usize, capacity as usize) })
}

/// Keeps `v` until the program has copied it.
#[inline(always)]
fn keep<T>(v: Vec<T>, utf8: bool) -> Kept {
    let mut v = std::mem::ManuallyDrop::new(v);
    Kept {
        at: v.as_mut_ptr() as usize as u64,
        count: v.len() as u64,
        bytes: std::mem::size_of_val(&v[..]) as u64,
        release: if v.capacity() == 0 { 0 } else { release::<T> as *const () as usize as u64 },
        number: v.capacity() as u64,
        room: room(v.capacity() * size_of::<T>(), align_of::<T>()),
        utf8: utf8 as u64,
    }
}

/// An array result: a `Vec<T>`, a slice, or anything that gives a `T` at a time.
#[inline(always)]
pub fn list<T, I: IntoIterator>(v: I) -> Kept
where
    I::Item: Fits<T>,
{
    keep(v.into_iter().map(Fits::fit).collect::<Vec<T>>(), false)
}

/// A text result, moved if it is a `String`.
#[inline(always)]
pub fn said(v: impl Into<String>) -> Kept {
    keep(v.into().into_bytes(), true)
}

/// An error as the text it is written as.
pub fn shown(v: impl std::fmt::Display) -> Kept {
    keep(v.to_string().into_bytes(), true)
}

/// What a library in the program's own WebAssembly module needs, as `dataPlace` of `std/foreign` says.
#[cfg(target_family = "wasm")]
mod page {
    use super::{ended_text, short};
    use std::cell::Cell;
    use std::ffi::{c_char, c_void};

    #[link(wasm_import_module = "vyrn")]
    unsafe extern "C" {
        pub fn vyrn_callback(number: u64) -> *const c_void;
        fn __vyrn_malloc(n: i64) -> *mut u8;
        fn __vyrn_free(at: *mut u8);
        fn __vyrn_stop(why: *const u8);
    }

    /// The call that runs: the function and its line, and nothing before the first one.
    struct Now(Cell<Option<&'static (&'static str, &'static str)>>);
    // SAFETY: a page has one thread.
    unsafe impl Sync for Now {}
    static NOW: Now = Now(Cell::new(None));

    /// As `guard` of a native program, where a panic does not come back.
    #[inline(always)]
    pub fn guard(of: &'static (&'static str, &'static str), call: impl FnOnce()) -> *const c_char {
        let before = NOW.0.replace(Some(of));
        call();
        NOW.0.set(before);
        std::ptr::null()
    }

    /// Runs when the page loads the library.
    #[unsafe(link_section = ".init_array")]
    #[used]
    static LISTEN: extern "C" fn() = listen;

    extern "C" fn listen() {
        std::panic::set_hook(Box::new(|why| {
            let at = why.location().map(|l| format!(" at {}:{}", short(l.file()), l.line()));
            let (name, line) = NOW.0.get().unwrap_or(&("", ""));
            stop(&ended_text(name, line, &at.unwrap_or_default(), why.payload()));
        }));
    }

    fn stop(why: &str) {
        let why = format!("error: {why}\n");
        unsafe {
            // The block of a String: its length and its room, and then the text.
            let block = __vyrn_malloc(16 + why.len() as i64);
            block.cast::<[u64; 2]>().write([why.len() as u64; 2]);
            std::ptr::copy_nonoverlapping(why.as_ptr(), block.add(16), why.len());
            __vyrn_stop(block);
        }
    }

    type Give = unsafe extern "C" fn(*mut c_void, u64, u64);

    /// What `std/runtime/foreign` calls, with the addresses of the one memory.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn vyrn_take(at: u64, count: u64, release: u64, number: u64, to: u64, n: u64) {
        unsafe {
            if n != 0 {
                std::ptr::copy_nonoverlapping(at as usize as *const u8, to as usize as *mut u8, n as usize);
            }
            if release != 0 {
                let give: Give = std::mem::transmute(release as usize);
                give(at as usize as *mut c_void, count, number);
            }
        }
    }

    /// The room before the elements of an array that the program uses where it stands.
    #[repr(C)]
    struct Theirs {
        release: u64,
        number: u64,
        mark: u32,
        class: u32,
        length: u64,
        capacity: u64,
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn vyrn_adopt(at: u64, count: u64, release: u64, number: u64) -> u64 {
        unsafe {
            let room = (at as usize as *mut Theirs).sub(1);
            room.write(Theirs { release, number, mark: 0, class: 116, length: count, capacity: count });
            &raw const (*room).length as usize as u64
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn vyrn_disown(block: u64) {
        unsafe {
            let at = (block as usize + 16) as *mut Theirs;
            let Theirs { release, number, capacity, .. } = at.sub(1).read();
            let give: Give = std::mem::transmute(release as usize);
            give(at.cast(), capacity, number);
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn vyrn_fail(why: u64) {
        let why = unsafe { std::ffi::CStr::from_ptr(why as usize as *const c_char) };
        stop(&why.to_string_lossy());
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn vyrn_give(from: u64, n: u64) -> u64 {
        unsafe extern "C" fn give(at: *mut c_void) {
            unsafe { __vyrn_free(at.cast()) }
        }
        unsafe {
            let to = __vyrn_malloc(16 + n as i64);
            to.cast::<u64>().write(give as *const () as usize as u64);
            to.cast::<u64>().add(1).write(n);
            std::ptr::copy_nonoverlapping(from as usize as *const u8, to.add(16), n as usize);
            to as usize as u64
        }
    }
}
