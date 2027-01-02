//! The helpers of the Rust that calls a crate (`std/foreign/rust`).
//!
//! `memory` is the program's memory, and an address counts from it. `slots` holds the values of a
//! call, as `std/foreign` says.

#![allow(dead_code)]

use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind, set_hook, take_hook};
use std::sync::{Mutex, OnceLock};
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

/// The thread that calls the crate, and where its last panic started.
static CALLER: OnceLock<ThreadId> = OnceLock::new();
static PLACE: Mutex<String> = Mutex::new(String::new());

/// Runs `call` of the function `name`, declared at `line` of the program. A panic of it ends the
/// program with this message, and not the process.
#[inline(always)]
pub fn guard(name: &str, line: &str, call: impl FnOnce()) -> *const c_char {
    if CALLER.get().is_none() {
        listen();
    }
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(()) => std::ptr::null(),
        Err(why) => ended(name, line, why),
    }
}

unsafe extern "C" {
    fn vyrn_stop(why: *const c_char);
}

/// Ends the program if `why` says that the call could not be made.
#[inline(always)]
pub unsafe fn made(why: *const c_char) {
    if !why.is_null() {
        unsafe { vyrn_stop(why) }
    }
}

/// Keeps quiet about a panic of this thread, which [`ended`] tells. One of a thread that the crate
/// started is told as before.
#[cold]
fn listen() {
    let caller = thread::current().id();
    if CALLER.set(caller).is_err() {
        return;
    }
    let before = take_hook();
    set_hook(Box::new(move |why| {
        if thread::current().id() != caller {
            return before(why);
        }
        let at = why.location().map(|l| format!(" at {}:{}", short(l.file()), l.line()));
        if let Ok(mut place) = PLACE.lock() {
            *place = at.unwrap_or_default();
        }
    }));
}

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
    let why = match (why.downcast_ref::<&str>(), why.downcast_ref::<String>()) {
        (Some(s), _) => s,
        (_, Some(s)) => s.as_str(),
        _ => "it gives no reason",
    };
    let place = PLACE.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
    let text = format!("the Rust function {name} panicked{place}: {why} ({line})").replace('\0', " ");
    // The program ends with it.
    CString::new(text).unwrap_or_default().into_raw()
}

/// Slot `k`.
#[inline(always)]
pub unsafe fn slot(slots: *mut u64, k: usize) -> u64 {
    unsafe { *slots.add(k) }
}

/// The place that the address in slot `k` counts to.
#[inline(always)]
pub unsafe fn at<T>(memory: *mut u8, slots: *mut u64, k: usize) -> *mut T {
    unsafe { memory.add(slot(slots, k) as usize).cast() }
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
}

unsafe extern "C" fn release<T>(at: *mut c_void, count: u64, capacity: u64) {
    drop(unsafe { Vec::<T>::from_raw_parts(at.cast(), count as usize, capacity as usize) })
}

/// Keeps `v` until the program has copied it.
#[inline(always)]
fn keep<T>(v: Vec<T>) -> Kept {
    let mut v = std::mem::ManuallyDrop::new(v);
    Kept {
        at: v.as_mut_ptr() as usize as u64,
        count: v.len() as u64,
        bytes: std::mem::size_of_val(&v[..]) as u64,
        release: if v.capacity() == 0 { 0 } else { release::<T> as *const () as usize as u64 },
        number: v.capacity() as u64,
    }
}

/// An array result: a `Vec<T>`, a slice, or anything that gives a `T` at a time.
#[inline(always)]
pub fn list<T, I: IntoIterator>(v: I) -> Kept
where
    I::Item: Fits<T>,
{
    keep(v.into_iter().map(Fits::fit).collect::<Vec<T>>())
}

/// A text result, moved if it is a `String`.
#[inline(always)]
pub fn said(v: impl Into<String>) -> Kept {
    keep(v.into().into_bytes())
}

/// An error as the text it is written as.
pub fn shown(v: impl std::fmt::Display) -> Kept {
    keep(v.to_string().into_bytes())
}
