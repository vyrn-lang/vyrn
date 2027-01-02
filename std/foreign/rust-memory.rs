//! The memory of the Rust code in a native program (`std/foreign/rust`).
//!
//! A large block has room before it, so that the program can use a `Vec` of a crate as its own
//! array (`KeptElements` of `std/foreign`). It is a crate of its own because a program links one
//! of it, however many libraries it has.

#[cfg(target_family = "wasm")]
use page::System;
#[cfg(not(target_family = "wasm"))]
use std::alloc::System;
use std::alloc::{GlobalAlloc, Layout};

/// From this size on a block has room. Below it a copy takes less time.
const LARGE: usize = 4096;
/// The room, which is more than the 40 bytes that the program writes: a loop over the elements is
/// fastest if they start where the system's own blocks would.
const ROOM: usize = 64;

/// The bytes before a block of `size` bytes that the program may write.
#[inline(always)]
pub const fn room(size: usize, align: usize) -> u64 {
    if size >= LARGE && align <= 16 { ROOM as u64 } else { 0 }
}

struct Roomy;

#[global_allocator]
static MEMORY: Roomy = Roomy;

/// `of` with its room, if it has any.
#[inline(always)]
fn with_room(of: Layout) -> Option<Layout> {
    if room(of.size(), of.align()) == 0 {
        return None;
    }
    Layout::from_size_align(of.size().checked_add(ROOM)?, 16).ok()
}

/// The block behind the room at `p`.
#[inline(always)]
unsafe fn behind(p: *mut u8) -> *mut u8 {
    if p.is_null() { p } else { unsafe { p.add(ROOM) } }
}

// SAFETY: each block is one of `System`, or starts `ROOM` bytes into one, which its size and
// alignment say.
unsafe impl GlobalAlloc for Roomy {
    #[inline]
    unsafe fn alloc(&self, of: Layout) -> *mut u8 {
        match with_room(of) {
            Some(all) => unsafe { behind(System.alloc(all)) },
            None => unsafe { System.alloc(of) },
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, of: Layout) -> *mut u8 {
        match with_room(of) {
            Some(all) => unsafe { behind(System.alloc_zeroed(all)) },
            None => unsafe { System.alloc_zeroed(of) },
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, of: Layout) {
        match with_room(of) {
            Some(all) => unsafe { System.dealloc(p.sub(ROOM), all) },
            None => unsafe { System.dealloc(p, of) },
        }
    }

    #[inline]
    unsafe fn realloc(&self, p: *mut u8, of: Layout, size: usize) -> *mut u8 {
        let to = unsafe { Layout::from_size_align_unchecked(size, of.align()) };
        match (with_room(of), with_room(to)) {
            (Some(all), Some(new)) => unsafe {
                behind(System.realloc(p.sub(ROOM), all, new.size()))
            },
            (None, None) => unsafe { System.realloc(p, of, size) },
            _ => unsafe {
                let new = self.alloc(to);
                if !new.is_null() {
                    std::ptr::copy_nonoverlapping(p, new, of.size().min(size));
                    self.dealloc(p, of);
                }
                new
            },
        }
    }
}

/// The program's own memory, which a library in its WebAssembly module takes too.
#[cfg(target_family = "wasm")]
mod page {
    use std::alloc::{GlobalAlloc, Layout};
    use std::ffi::c_void;

    #[link(wasm_import_module = "vyrn")]
    unsafe extern "C" {
        fn __vyrn_malloc(n: i64) -> *mut u8;
        fn __vyrn_free(at: *mut u8);
    }

    pub struct System;

    // SAFETY: a block of the program stands at a multiple of 8. One that has to stand at another
    // has its block's address right before it.
    unsafe impl GlobalAlloc for System {
        #[inline]
        unsafe fn alloc(&self, of: Layout) -> *mut u8 {
            unsafe {
                if of.align() <= 8 {
                    return __vyrn_malloc(of.size() as i64);
                }
                let block = __vyrn_malloc((of.size() + of.align()) as i64);
                let at = block.add(of.align() - block.addr() % of.align());
                at.cast::<*mut u8>().sub(1).write(block);
                at
            }
        }

        #[inline]
        unsafe fn dealloc(&self, p: *mut u8, of: Layout) {
            unsafe {
                __vyrn_free(if of.align() <= 8 { p } else { p.cast::<*mut u8>().sub(1).read() })
            }
        }
    }

    // What the C library below Rust's own takes. The length stands before each block.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn malloc(n: usize) -> *mut c_void {
        unsafe {
            let at = __vyrn_malloc(n as i64 + 8);
            at.cast::<usize>().write(n);
            at.add(8).cast()
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn free(p: *mut c_void) {
        if !p.is_null() {
            unsafe { __vyrn_free(p.cast::<u8>().sub(8)) }
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn calloc(k: usize, n: usize) -> *mut c_void {
        let Some(n) = k.checked_mul(n) else { return std::ptr::null_mut() };
        unsafe {
            let p = malloc(n);
            p.cast::<u8>().write_bytes(0, n);
            p
        }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn realloc(p: *mut c_void, n: usize) -> *mut c_void {
        unsafe {
            let new = malloc(n);
            if !p.is_null() {
                let old = p.cast::<u8>().sub(8).cast::<usize>().read();
                std::ptr::copy_nonoverlapping(p.cast::<u8>(), new.cast(), old.min(n));
                free(p);
            }
            new
        }
    }
}
