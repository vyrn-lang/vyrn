//! A finished program, with no compiler of C and no linker.
//!
//! The host is the same for every program, so it is built once, with the compiler: an
//! executable whose `main` starts the program behind it (`host/program.h`). [`finish`]
//! writes that file again with one more part to load, which holds the program: a head
//! that says where its entries are, its data and its code. A call from the code to the
//! host goes straight to the function, whose place the host's symbols give. [`elf`],
//! [`pe`] and [`macho`] are the three forms of the file.

use crate::a64::asm::Asm as A64;
use crate::func::{self, Code, Helper};
use crate::module::{Import, Module};
use crate::target::{helper, Abi, Arch, First, Target};
use crate::x64::asm::Asm as X64;
use crate::{elf, macho, pe};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use wasmparser::ExternalKind;

/// What the host calls, in the order of `program.h`.
const ENTRIES: [&str; 9] = [
    "_start",
    "__vyrn_stop",
    "__vyrn_wake",
    "__vyrn_trapped",
    "__vyrn_malloc",
    "__vyrn_turns",
    "parRoom",
    "parRun",
    "parEnd",
];

/// The globals `program.h` has room for, and the size of its `struct program`.
const WORDS: usize = 8;
const HEAD: usize = 24 + 8 * WORDS + 16 + 4 * ENTRIES.len() + 8;

/// The bytes of a cache line, where each function starts. A processor reads its code in parts
/// of such a line, so how fast a loop runs does not depend on the functions before it.
const LINE: usize = 64;

/// The start of the names of the exports that a library calls, before their numbers.
const CALLBACK: &str = "__vyrn_callback_";

/// The functions of the host that the code calls.
const TRAP: &str = "wasm_rt_trap";
const GROW: &str = "vyrn_x64_grow";

/// What an executable has to hold by name to be the host of the module `wasm`.
///
/// # Errors
///
/// As [`finish`].
pub fn calls(wasm: &[u8], library: impl Fn(&str) -> Option<String>) -> Result<Vec<String>, String> {
    let m = Module::read(wasm)?;
    let own = m.imports.iter().filter(|i| i.space != PAGE);
    let fixed = [TRAP, GROW, "vyrn_x64_program", "vyrn_x64_missing"];
    let names = own.map(|i| behind(i, &library).0);
    Ok(names.chain(fixed.map(str::to_string)).collect())
}

/// The namespace whose functions only a browser page has.
const PAGE: &str = "vyrn";

/// The namespace of C functions. A host has the function `f` as `vyrn_x64_c_f`.
const FOREIGN: &str = "vyrn_foreign";

/// The end of a C function's name in the module (`vyrn_frontend::foreign`).
const RAW: &str = "$c";

/// The host's name of an import.
fn symbol(space: &str, name: &str) -> String {
    if space == FOREIGN {
        format!("vyrn_x64_c_{}", name.strip_suffix(RAW).unwrap_or(name))
    } else {
        import_name(space, name)
    }
}

/// The function that the import `i` calls, and its first argument. `library` is that of [`finish`].
fn behind(i: &Import, library: &impl Fn(&str) -> Option<String>) -> (String, First) {
    match library(i.name).filter(|_| i.space == FOREIGN) {
        Some(name) => (name, First::Memory),
        None => (symbol(i.space, i.name), First::Instance),
    }
}

/// Returns the program of the module `wasm` as an executable: a host with the module's
/// code behind it, made on up to `threads` threads. The bytes do not depend on that number.
/// Of `hosts`, the first that has all the program calls serves it, or the last.
/// `library` names the function of a library behind an import
/// of C, if the host does not hold it under its own name. `stack` is what a worker's stack holds, and `missing`
/// words the end of a program that calls a function only a browser page has. The program is
/// locked into the folder `dir`, unless that is empty.
///
/// # Errors
///
/// What in the module the generator, or this host, does not take.
pub fn finish(
    hosts: &[&[u8]],
    wasm: &[u8],
    threads: usize,
    stack: u64,
    library: impl Fn(&str) -> Option<String>,
    missing: impl Fn(&str) -> String,
    dir: &str,
) -> Result<Vec<u8>, String> {
    let m = Module::read(wasm)?;
    // What an import calls.
    let of: Vec<(String, First)> = (m.imports.iter()).map(|i| behind(i, &library)).collect();
    let mut host = Err("no host".to_string());
    for file in hosts {
        let h = Host::read(file)?;
        let all = (m.imports.iter().zip(&of))
            .all(|(i, (name, _))| i.space == PAGE || h.symbols.contains_key(name.as_str()));
        host = Ok(h);
        if all {
            break;
        }
    }
    let host = host?;
    match host.arch {
        Arch::X64 => finish_for::<X64>(&host, &m, &of, threads, stack, missing, dir),
        Arch::A64 => finish_for::<A64>(&host, &m, &of, threads, stack, missing, dir),
    }
}

fn finish_for<T: Target>(
    host: &Host,
    m: &Module,
    of: &[(String, First)],
    threads: usize,
    stack: u64,
    missing: impl Fn(&str) -> String,
    dir: &str,
) -> Result<Vec<u8>, String> {
    let abi = host.abi();
    if m.globals.len() > WORDS {
        return Err(format!("{} globals", m.globals.len()));
    }
    let bodies = bodies::<T>(m, threads)?;
    let mut data = data(m);
    let dir_at = HEAD + data.len();
    data.extend(dir.as_bytes());
    data.push(0);

    // The symbols: the module's functions, the helpers, and
    // from `first_c` the host's.
    let first_c = (m.imports.len() + bodies.len() + Helper::ALL.len()) as u32;
    let mut outside: Vec<u64> = Vec::new();
    let mut find = |name: &str| {
        let at = host.symbols.get(name).ok_or(format!("the host's `{name}`"));
        at.map(|at| {
            outside.push(*at);
            first_c + outside.len() as u32 - 1
        })
    };
    let mut code: Vec<Code> = Vec::new();
    for (k, i) in m.imports.iter().enumerate() {
        code.push(if i.space == PAGE {
            let place = (HEAD + data.len()) as u32;
            data.extend(missing(i.name).as_bytes());
            data.push(0);
            T::end(i64::from(place), find("vyrn_x64_missing")?, abi)
        } else {
            let (name, first) = &of[k];
            let stub = T::to_c(m.func_type(k as u32), find(name)?, *first, abi);
            stub.map_err(|e| format!("`{}.{}`: {e}", i.space, i.name))?
        });
    }
    code.extend(bodies);
    let (trap, grow) = (find(TRAP)?, find(GROW)?);
    for h in Helper::ALL {
        code.push(helper::<T>(h, m.wide, trap, grow, abi));
    }
    let mut entries = [None; ENTRIES.len()];
    let (mut stack_pointer, mut nesting) = (0, 0);
    // The functions a library calls, by number, and where the table of their places stands.
    let mut callbacks: Vec<Option<usize>> = Vec::new();
    for (name, kind, index) in &m.exports {
        match kind {
            ExternalKind::Func => {
                if let Some(e) = ENTRIES.iter().position(|e| e == name) {
                    let stub = T::from_c(m.func_type(*index), *index, abi);
                    entries[e] = Some(code.len());
                    code.push(stub.map_err(|e| format!("`{name}`: {e}"))?);
                }
                if let Some(k) = (name.strip_prefix(CALLBACK)).and_then(|k| k.parse::<usize>().ok())
                {
                    let stub = T::from_c(m.func_type(*index), *index, abi);
                    callbacks.resize(callbacks.len().max(k + 1), None);
                    callbacks[k] = Some(code.len());
                    code.push(stub.map_err(|e| format!("`{name}`: {e}"))?);
                }
            }
            ExternalKind::Global if *name == "__stack_pointer" => stack_pointer = *index,
            ExternalKind::Global if *name == "__vyrn_nesting" => nesting = *index,
            _ => {}
        }
    }

    data.resize(data.len().next_multiple_of(4), 0);
    let table = data.len();
    data.resize(table + 4 * callbacks.len(), 0);
    // Where each piece of code lies in the program. One that nothing calls, such as a
    // function that stands in its callers, takes no room.
    let mut starts = Vec::new();
    let mut end = (HEAD + data.len()).next_multiple_of(LINE);
    let roots = entries.iter().chain(&callbacks).flatten().copied();
    let used = used(&code, first_c as usize, roots);
    for (c, used) in code.iter_mut().zip(&used) {
        starts.push(end);
        if !used {
            *c = Code::default();
        }
        end = (end + c.bytes.len()).next_multiple_of(LINE);
    }
    for (k, c) in callbacks.iter().enumerate() {
        let at = c.map_or(0, |c| starts[c] as u32);
        data[table + 4 * k..][..4].copy_from_slice(&at.to_le_bytes());
    }
    let mut own = head(m, stack, stack_pointer, nesting, |e| {
        entries[e].map_or(0, |k| starts[k] as u32)
    });
    for at in [HEAD + table, dir_at] {
        own.extend((at as u32).to_le_bytes());
    }
    own.extend(data);
    // Nothing may lie between two parts of a PE file, so there the smallest page counts.
    let page = match host.form {
        Form::Pe => pe::PAGE,
        Form::Elf | Form::MachO => T::PAGE,
    };
    let base = match host.form {
        // The host has a part for the program, and that starts where its linker put it. For
        // an Intel Mac that is a multiple of 4 KiB.
        Form::MachO => host.end,
        Form::Elf | Form::Pe => host.end.next_multiple_of(page),
    };
    for (c, start) in code.iter().zip(&starts) {
        own.resize(*start, T::FILL);
        own.extend(&c.bytes);
        for r in &c.relocs {
            let at = start + r.at as usize;
            let to = match r.symbol.checked_sub(first_c) {
                None => base + starts[r.symbol as usize] as u64,
                Some(k) => outside[k as usize],
            };
            let by = to.wrapping_sub(base + at as u64) as i64;
            if !T::patch(&mut own[at..], by) {
                return Err("more code than a call reaches over".into());
            }
        }
    }
    let functions = code.iter().zip(&starts).map(|(c, s)| (*s, c)).collect();
    let program = Program {
        base,
        page,
        bytes: own,
        functions,
        stack,
    };
    match host.form {
        Form::Elf => elf::with(host, &program),
        Form::Pe => pe::with(host, &program),
        Form::MachO => macho::with(host, &program),
    }
}

/// Whether each piece of code can run: one of the `roots`, or what such a piece calls.
/// From `own` on, symbols are the host's.
fn used(code: &[Code], own: usize, roots: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut used = vec![false; code.len()];
    let mut next: Vec<usize> = roots.collect();
    while let Some(k) = next.pop() {
        if std::mem::replace(&mut used[k], true) {
            continue;
        }
        let calls = code[k].relocs.iter().map(|r| r.symbol as usize);
        next.extend(calls.filter(|s| *s < own));
    }
    used
}

/// A program, ready to go behind its host.
pub(crate) struct Program<'a> {
    /// The address it is loaded at.
    pub base: u64,
    /// What a loader maps at once.
    pub page: u64,
    pub bytes: Vec<u8>,
    /// Each function and where in `bytes` it starts.
    pub functions: Vec<(usize, &'a Code)>,
    /// What the stack of the program holds, where its file says so.
    pub stack: u64,
}

pub(crate) enum Form {
    Elf,
    Pe,
    MachO,
}

/// A host executable, read as far as another part to load needs.
pub(crate) struct Host<'a> {
    pub form: Form,
    pub arch: Arch,
    pub file: &'a [u8],
    /// The address behind everything it loads, from the start of the file in memory.
    pub end: u64,
    /// The bytes of the file it loads. A program leaves out what is behind them.
    pub loaded: usize,
    /// The addresses of its functions, and of the word that says where the program is.
    pub symbols: HashMap<&'a str, u64>,
}

impl<'a> Host<'a> {
    fn read(file: &'a [u8]) -> Result<Host<'a>, String> {
        if file.starts_with(b"\x7fELF\x02\x01") {
            elf::read(file).ok_or("this machine".into())
        } else if file.starts_with(b"MZ") {
            pe::read(file).ok_or("this host, which names no functions".into())
        } else if file.starts_with(&[0xCF, 0xFA, 0xED, 0xFE]) {
            macho::read(file).ok_or("this host, which has no room for a program".into())
        } else {
            Err("this machine, which has no ready host".into())
        }
    }

    fn abi(&self) -> Abi {
        match self.form {
            Form::Elf => Abi::SysV,
            Form::Pe => Abi::Windows,
            Form::MachO => Abi::Apple,
        }
    }

    /// The address of the word that says where the program is.
    pub fn slot(&self) -> Result<u64, String> {
        let at = self.symbols.get("vyrn_x64_program");
        at.copied()
            .ok_or("this host, which looks for no program".into())
    }
}

/// The unsigned number of `n` bytes at `at`, or 0 behind the end, which no file has.
pub(crate) fn number(b: &[u8], at: usize, n: usize) -> u64 {
    let mut x = [0; 8];
    if let Some(from) = b.get(at..at + n) {
        x[..n].copy_from_slice(from);
    }
    u64::from_le_bytes(x)
}

/// The `struct program` of `program.h` but its last two words. `entry` gives the place of an entry.
fn head(
    m: &Module,
    stack: u64,
    stack_pointer: u32,
    nesting: u32,
    entry: impl Fn(usize) -> u32,
) -> Vec<u8> {
    let (first, most) = m.pages;
    let most = most.unwrap_or(if m.wide { 1 << 48 } else { 1 << 16 });
    let mut out = Vec::with_capacity(HEAD);
    for x in [first, most, stack] {
        out.extend(x.to_le_bytes());
    }
    for k in 0..WORDS {
        out.extend(m.globals.get(k).map_or(0, |g| g.init).to_le_bytes());
    }
    for x in [u32::from(m.wide), stack_pointer, nesting, HEAD as u32] {
        out.extend(x.to_le_bytes());
    }
    for e in 0..ENTRIES.len() {
        out.extend(entry(e).to_le_bytes());
    }
    out
}

/// The code of each function of `m`, made on up to `threads` threads.
fn bodies<T: Target>(m: &Module, threads: usize) -> Result<Vec<Code>, String> {
    let own = m.funcs.len();
    let next = AtomicUsize::new(0);
    // One thread takes a few functions at a time, since their sizes differ widely.
    const STEP: usize = 16;
    let work = || {
        let mut done: Vec<(usize, Result<Code, String>)> = Vec::new();
        loop {
            let k = next.fetch_add(STEP, Ordering::Relaxed);
            if k >= own {
                return done;
            }
            for k in k..(k + STEP).min(own) {
                done.push((k, func::compile::<T>(m, k)));
            }
        }
    };
    let mut bodies: Vec<(usize, Result<Code, String>)> = std::thread::scope(|s| {
        let others: Vec<_> = (1..threads.max(1)).map(|_| s.spawn(work)).collect();
        let mut all = work();
        for t in others {
            all.extend(t.join().expect("a thread of the generator"));
        }
        all
    });
    bodies.sort_by_key(|b| b.0);
    (bodies.into_iter())
        .map(|(k, c)| c.map_err(|e| format!("function {}: {e}", m.imports.len() + k)))
        .collect()
}

/// A name as `wasm2c` writes it: a byte C does not take, and a first `_`, as `0x` and
/// two digits. A namespace doubles its `_`.
fn mangle(name: &str, space: bool) -> String {
    let mut out = String::new();
    for (k, b) in name.bytes().enumerate() {
        match b {
            b'_' if space && k > 0 => out.push_str("__"),
            b'_' if k > 0 => out.push('_'),
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => out.push(b as char),
            _ => write!(out, "0x{b:02X}").expect("a string takes text"),
        }
    }
    out
}

fn import_name(space: &str, name: &str) -> String {
    format!("w2c_{}_{}", mangle(space, true), mangle(name, false))
}

/// The data of the module: for each piece its address, its length and its bytes, and
/// an address of all ones at the end.
fn data(m: &Module) -> Vec<u8> {
    let mut out = Vec::new();
    for (at, bytes) in &m.data {
        out.extend(at.to_le_bytes());
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(*bytes);
    }
    out.extend(u64::MAX.to_le_bytes());
    out
}
