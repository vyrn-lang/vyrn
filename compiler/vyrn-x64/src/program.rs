//! A finished program, with no compiler of C and no linker.
//!
//! The host is the same for every program, so it is built once, with the compiler: an
//! executable whose `main` starts the program behind it (`host/program.h`). [`finish`]
//! writes that file again with one more part to load, which holds the program: a head
//! that says where its entries are, its data and its code. A call from the code to the
//! host goes straight to the function, whose place the host's symbols give. [`elf`],
//! [`pe`] and [`macho`] are the three forms of the file.

use crate::a64::asm::Asm as A64;
use crate::func::{Code, Helper};
use crate::module::Module;
use crate::target::{helper, Abi, Arch, Target};
use crate::x64::asm::Asm as X64;
use crate::{elf, macho, object, pe};
use std::collections::HashMap;
use wasmparser::ExternalKind;

/// What the host calls, in the order of `program.h`.
const ENTRIES: [&str; 9] = [
    "_start",
    "__vyrn_overflow",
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
const HEAD: usize = 24 + 8 * WORDS + 16 + 4 * ENTRIES.len();

/// The namespace whose functions only a browser page has.
const PAGE: &str = "vyrn";

/// The namespace of C functions. A host has the function `f` as `vyrn_x64_c_f`.
const FOREIGN: &str = "vyrn_c";

/// The end of a C function's name in the module (`vyrn_frontend::foreign`).
const RAW: &str = "$c";

/// The host's name of an import.
fn symbol(space: &str, name: &str) -> String {
    if space == FOREIGN {
        format!("vyrn_x64_c_{}", name.strip_suffix(RAW).unwrap_or(name))
    } else {
        object::import_name(space, name)
    }
}

/// Returns the program of the module `wasm` as an executable: a host with the module's
/// code behind it, made on up to `threads` threads. The bytes do not depend on that number.
/// The first of `hosts` serves most programs, and the second those that call what it lacks.
/// Both are for addresses of 64 bits. `stack` is what a worker's stack holds, and `missing`
/// words the end of a program that calls a function only a browser page has.
///
/// # Errors
///
/// What in the module the generator, or this host, does not take.
pub fn finish(
    hosts: [&[u8]; 2],
    wasm: &[u8],
    threads: usize,
    stack: u64,
    missing: impl Fn(&str) -> String,
) -> Result<Vec<u8>, String> {
    let m = Module::read(wasm)?;
    if !m.wide {
        return Err("addresses of 32 bits".into());
    }
    let mut host = Host::read(hosts[0])?;
    let lacks = |i: &crate::module::Import| {
        i.space != PAGE && !host.symbols.contains_key(symbol(i.space, i.name).as_str())
    };
    if m.imports.iter().any(lacks) {
        host = Host::read(hosts[1])?;
    }
    match host.arch {
        Arch::X64 => finish_for::<X64>(&host, &m, threads, stack, missing),
        Arch::A64 => finish_for::<A64>(&host, &m, threads, stack, missing),
    }
}

fn finish_for<T: Target>(
    host: &Host,
    m: &Module,
    threads: usize,
    stack: u64,
    missing: impl Fn(&str) -> String,
) -> Result<Vec<u8>, String> {
    let abi = host.abi();
    if m.globals.len() > WORDS {
        return Err(format!("{} globals", m.globals.len()));
    }
    let bodies = object::bodies::<T>(m, threads)?;
    let mut data = object::data(m);

    // The symbols, as in `object::compile`: the module's functions, the helpers, and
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
            let symbol = find(&symbol(i.space, i.name))?;
            // The host's functions do not read their first argument.
            let stub = T::to_c(m.func_type(k as u32), symbol, None, abi);
            stub.map_err(|e| format!("`{}.{}`: {e}", i.space, i.name))?
        });
    }
    code.extend(bodies);
    let (trap, grow) = (find(object::TRAP)?, find(object::GROW)?);
    for h in Helper::ALL {
        code.push(helper::<T>(h, m.wide, trap, grow, abi));
    }
    let mut entries = [None; ENTRIES.len()];
    let (mut stack_pointer, mut nesting) = (0, 0);
    for (name, kind, index) in &m.exports {
        match kind {
            ExternalKind::Func => {
                if let Some(e) = ENTRIES.iter().position(|e| e == name) {
                    let stub = T::from_c(m.func_type(*index), *index, abi);
                    entries[e] = Some(code.len());
                    code.push(stub.map_err(|e| format!("`{name}`: {e}"))?);
                }
            }
            ExternalKind::Global if *name == "__stack_pointer" => stack_pointer = *index,
            ExternalKind::Global if *name == "__vyrn_nesting" => nesting = *index,
            _ => {}
        }
    }

    // Where each piece of code lies in the program. One that nothing calls, such as a
    // function that stands in its callers, takes no room.
    let mut starts = Vec::new();
    let mut end = (HEAD + data.len()).next_multiple_of(64);
    let used = used(&code, first_c as usize, entries.iter().flatten().copied());
    for (c, used) in code.iter_mut().zip(&used) {
        starts.push(end);
        if !used {
            *c = Code::default();
        }
        end = match std::env::var("TRY_SHIFT") {
            Ok(by) => (end + c.bytes.len()).next_multiple_of(64) + by.parse::<usize>().unwrap(),
            Err(_) => (end + c.bytes.len()).next_multiple_of(16),
        };
    }
    let mut own = head(m, stack, stack_pointer, nesting, |e| {
        entries[e].map_or(0, |k| starts[k] as u32)
    });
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

/// Whether each piece of code can run: one of the `entries`, or what such a piece calls.
/// From `own` on, symbols are the host's.
fn used(code: &[Code], own: usize, entries: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut used = vec![false; code.len()];
    let mut next: Vec<usize> = entries.collect();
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

/// The `struct program` of `program.h`. `entry` gives the place of an entry.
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
