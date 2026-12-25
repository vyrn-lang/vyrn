//! The GPU host `gpu.c`, which `build.rs` compiles into `vyrn`: the same source a native program
//! links ([`vyrn_codegen::toolchain::GPU_C`]).

use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::Mutex;

/// What a device promises of `Float32` (`struct vyrn_gpu_floats`): that it keeps subnormals,
/// rounds to nearest even, and keeps signed zeros, infinities and NaN.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Floats {
    pub subnormals: u32,
    pub round_to_even: u32,
    pub signed_zero_inf_nan: u32,
}

#[repr(C)]
struct Span {
    at: *mut u8,
    len: u32,
}

extern "C" {
    fn vyrn_gpu_run(
        code: *const u8,
        len: usize,
        spans: *const Span,
        count: u32,
        groups: u32,
    ) -> c_int;
    fn vyrn_gpu_run_on(
        device: u32,
        entry: *const c_char,
        code: *const u8,
        len: usize,
        spans: *const Span,
        count: u32,
        groups: u32,
    ) -> c_int;
    fn vyrn_gpu_device(device: u32, floats: *mut Floats) -> *const c_char;
    fn vyrn_gpu_adapt(code: *mut u32, words: *mut usize, floats: *const Floats) -> c_int;
}

/// `gpu.c` takes one thread at a time.
static ONE: Mutex<()> = Mutex::new(());

/// Runs a module of `memory` on the machine's GPU. `code` and `spans` are an address and a
/// count, of bytes and of `(address, length)` pairs. `false` where none ran it.
pub fn run(memory: &mut [u8], code: (usize, usize), spans: (usize, usize), groups: u32) -> bool {
    let Some(code) = code
        .0
        .checked_add(code.1)
        .and_then(|end| memory.get(code.0..end))
    else {
        return false;
    };
    let (code, len) = (code.as_ptr(), code.len());
    let Some(pairs) = (spans.1.checked_mul(8))
        .and_then(|n| spans.0.checked_add(n))
        .and_then(|end| memory.get(spans.0..end))
    else {
        return false;
    };
    let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let pairs: Vec<(u32, u32)> = (pairs.chunks_exact(8))
        .map(|p| (word(&p[..4]), word(&p[4..])))
        .collect();
    let mut bound = Vec::new();
    for (at, len) in pairs {
        let (from, to) = (at as usize, at as usize + len as usize);
        let Some(bytes) = memory.get_mut(from..to) else {
            return false;
        };
        bound.push(Span {
            at: bytes.as_mut_ptr(),
            len,
        });
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the code and each span lie in `memory`, which this call borrows alone. The host
    // copies the spans one at a time and writes only the results'.
    unsafe { vyrn_gpu_run(code, len, bound.as_ptr(), bound.len() as u32, groups) != 0 }
}

/// Each device that runs every kernel, by name, with what it promises.
pub fn devices() -> Vec<(String, Floats)> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    loop {
        let mut floats = Floats::default();
        // SAFETY: the host writes `floats` and answers NULL or a string it never frees.
        let name = unsafe {
            let name = vyrn_gpu_device(out.len() as u32, &mut floats);
            if name.is_null() {
                return out;
            }
            CStr::from_ptr(name)
        };
        out.push((name.to_string_lossy().into_owned(), floats));
    }
}

/// Runs the entry point `entry` of `code` on the device `device` of [`devices`] over `buffers`,
/// bound in order.
pub fn run_on(
    device: usize,
    entry: &str,
    code: &[u8],
    buffers: &mut [Vec<u8>],
    groups: u32,
) -> bool {
    let entry = CString::new(entry).expect("a name with no NUL");
    let spans: Vec<Span> = (buffers.iter_mut())
        .map(|b| Span {
            at: b.as_mut_ptr(),
            len: b.len() as u32,
        })
        .collect();
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: each pointer covers its length for the call, and no two buffers overlap.
    unsafe {
        vyrn_gpu_run_on(
            device as u32,
            entry.as_ptr(),
            code.as_ptr(),
            code.len(),
            spans.as_ptr(),
            spans.len() as u32,
            groups,
        ) != 0
    }
}

/// `module` as a device that promises `floats` takes it, or `None` where it was built strict
/// and the device promises less than it asks.
pub fn adapt(module: &[u32], floats: Floats) -> Option<Vec<u32>> {
    let (mut out, mut words) = (module.to_vec(), module.len());
    // SAFETY: the host writes at most the `words` words `out` holds.
    let runs = unsafe { vyrn_gpu_adapt(out.as_mut_ptr(), &mut words, &floats) };
    out.truncate(words);
    (runs != 0).then_some(out)
}
