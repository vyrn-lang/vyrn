//! A finished program, with no compiler of C and no linker.
//!
//! The host is the same for every program, so it is built once, with the compiler: an
//! executable whose `main` starts the program behind it (`host/program.h`). [`finish`]
//! writes that file again with one more part to load, which holds the program: a head
//! that says where its entries are, its data and its code. A call from the code to the
//! host goes straight to the function, whose place the host's symbols give.

use crate::func::{Code, Helper};
use crate::module::Module;
use crate::{object, runtime};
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

/// What a loader maps at once.
const PAGE_BYTES: u64 = 4096;

/// Returns the program of the module `wasm` as an executable: a host with the module's
/// code behind it, the first of `hosts` for addresses of 32 bits and the second for 64, made on up to `threads` threads. The bytes do not depend on that
/// number. `stack` is what a worker's stack holds, and `missing` words the end of a
/// program that calls a function only a browser page has.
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
    let host = Host::read(hosts[usize::from(m.wide)])?;
    if m.globals.len() > WORDS {
        return Err(format!("{} globals", m.globals.len()));
    }
    let bodies = object::bodies(&m, threads)?;
    let mut data = object::data(&m);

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
            runtime::missing(place, find("vyrn_x64_missing")?)
        } else {
            let symbol = find(&object::import_name(i.space, i.name))?;
            // The host's functions do not read their first argument.
            let stub = runtime::to_c(m.func_type(k as u32), symbol, None);
            stub.map_err(|e| format!("`{}.{}`: {e}", i.space, i.name))?
        });
    }
    code.extend(bodies);
    let (trap, grow) = (find(object::TRAP)?, find(object::GROW)?);
    for h in Helper::ALL {
        code.push(runtime::helper(h, m.wide, trap, grow));
    }
    let mut entries = [None; ENTRIES.len()];
    let (mut stack_pointer, mut nesting) = (0, 0);
    for (name, kind, index) in &m.exports {
        match kind {
            ExternalKind::Func => {
                if let Some(e) = ENTRIES.iter().position(|e| e == name) {
                    let stub = runtime::from_c(m.func_type(*index), *index);
                    entries[e] = Some(code.len());
                    code.push(stub.map_err(|e| format!("`{name}`: {e}"))?);
                }
            }
            ExternalKind::Global if *name == "__stack_pointer" => stack_pointer = *index,
            ExternalKind::Global if *name == "__vyrn_nesting" => nesting = *index,
            _ => {}
        }
    }

    // Where each piece of code lies in the program.
    let mut starts = Vec::new();
    let mut end = (HEAD + data.len()).next_multiple_of(64);
    for c in &code {
        starts.push(end);
        end = (end + c.bytes.len()).next_multiple_of(16);
    }
    let mut own = head(&m, stack, stack_pointer, nesting, |e| {
        entries[e].map_or(0, |k| starts[k] as u32)
    });
    own.extend(data);
    let base = host.end.next_multiple_of(PAGE_BYTES);
    for (c, start) in code.iter().zip(&starts) {
        own.resize(*start, 0xCC);
        own.extend(&c.bytes);
        for r in &c.relocs {
            let at = start + r.at as usize;
            let to = match r.symbol.checked_sub(first_c) {
                None => base + starts[r.symbol as usize] as u64,
                Some(k) => outside[k as usize],
            };
            let by = to.wrapping_sub(base + at as u64 + 4) as i64;
            let by = i32::try_from(by).map_err(|_| "more than 2 GiB of code".to_string())?;
            own[at..at + 4].copy_from_slice(&by.to_le_bytes());
        }
    }
    host.with(base, &own)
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

/// A host executable, read as far as another part to load needs.
struct Host<'a> {
    file: &'a [u8],
    /// The address behind everything it loads.
    end: u64,
    /// The bytes of the file it loads. Behind them are its symbols, which a program
    /// leaves out.
    loaded: usize,
    symbols: HashMap<&'a str, u64>,
}

const LOAD: u32 = 1;
const NOTE: u32 = 4;
const TABLE: u32 = 6;
const PROPERTY: u32 = 0x6474_e553;
/// The size of a program header, and of a section header.
const PART: usize = 56;
const SECTION: usize = 64;

/// The unsigned number of `n` bytes at `at`, or 0 behind the end, which no part has.
fn number(b: &[u8], at: usize, n: usize) -> u64 {
    let mut x = [0; 8];
    if let Some(from) = b.get(at..at + n) {
        x[..n].copy_from_slice(from);
    }
    u64::from_le_bytes(x)
}

impl<'a> Host<'a> {
    fn read(file: &'a [u8]) -> Result<Host<'a>, String> {
        if !file.starts_with(b"\x7fELF\x02\x01") {
            return Err("this machine, which has no ready host".into());
        }
        let (mut end, mut loaded) = (0, 0);
        for p in Host::parts(file).filter(|p| number(p, 0, 4) == u64::from(LOAD)) {
            end = end.max(number(p, 16, 8) + number(p, 40, 8));
            loaded = loaded.max((number(p, 8, 8) + number(p, 32, 8)) as usize);
        }
        let mut symbols = HashMap::new();
        let sections = number(file, 40, 8) as usize;
        let section = |k: usize| {
            let at = sections + k * SECTION;
            let of = number(file, at + 24, 8) as usize;
            let bytes = file.get(of..of + number(file, at + 32, 8) as usize);
            (
                number(file, at + 4, 4),
                number(file, at + 40, 4) as usize,
                bytes,
            )
        };
        const SYMBOLS: u64 = 2;
        for k in 0..number(file, 60, 2) as usize {
            let (SYMBOLS, names, Some(table)) = section(k) else {
                continue;
            };
            let names = section(names).2.unwrap_or_default();
            for s in table
                .as_chunks::<24>()
                .0
                .iter()
                .filter(|s| number(&s[..], 6, 2) != 0)
            {
                let name = names.get(number(s, 0, 4) as usize..).unwrap_or_default();
                let name = name.split(|b| *b == 0).next().unwrap_or_default();
                if let Ok(name) = std::str::from_utf8(name) {
                    symbols.insert(name, number(s, 8, 8));
                }
            }
        }
        Ok(Host {
            file,
            end,
            loaded,
            symbols,
        })
    }

    /// The program headers of `file`.
    fn parts(file: &[u8]) -> impl Iterator<Item = &[u8]> {
        let at = number(file, 32, 8) as usize;
        let n = number(file, 56, 2) as usize;
        let all = file.get(at..at + n * PART).unwrap_or_default();
        all.as_chunks::<PART>().0.iter().map(|p| &p[..])
    }

    /// The host's file with `own` loaded at the address `base`, to read and to run.
    fn with(&self, base: u64, own: &[u8]) -> Result<Vec<u8>, String> {
        let place = (self.loaded as u64).next_multiple_of(PAGE_BYTES);
        // The new part takes the place of the notes, which nothing reads at run time. A
        // loader wants the parts by address, and this one is the last.
        let mut parts: Vec<Vec<u8>> = Host::parts(self.file)
            .filter(|p| ![NOTE, PROPERTY].map(u64::from).contains(&number(p, 0, 4)))
            .map(<[u8]>::to_vec)
            .collect();
        let had = number(self.file, 56, 2) as usize;
        if parts.len() == had {
            return Err("this host, which has no room for a program".into());
        }
        let mut new = Vec::with_capacity(PART);
        new.extend(LOAD.to_le_bytes());
        const READ_AND_RUN: u32 = 5;
        new.extend(READ_AND_RUN.to_le_bytes());
        for x in [
            place,
            base,
            base,
            own.len() as u64,
            own.len() as u64,
            PAGE_BYTES,
        ] {
            new.extend(x.to_le_bytes());
        }
        let last = parts
            .iter()
            .rposition(|p| number(p, 0, 4) == u64::from(LOAD));
        parts.insert(last.map_or(0, |k| k + 1), new);
        let size = (parts.len() * PART) as u64;
        for p in parts
            .iter_mut()
            .filter(|p| number(p, 0, 4) == u64::from(TABLE))
        {
            p[32..40].copy_from_slice(&size.to_le_bytes());
            p[40..48].copy_from_slice(&size.to_le_bytes());
        }

        let mut out = self.file[..self.loaded].to_vec();
        let at = number(self.file, 32, 8) as usize;
        let count = parts.len() as u16;
        parts.resize(had, vec![0; PART]);
        out[at..at + had * PART].copy_from_slice(&parts.concat());
        out[56..58].copy_from_slice(&count.to_le_bytes());
        // No sections: they are the linker's, and this file names none.
        out[40..48].fill(0);
        out[60..64].fill(0);
        // Where the host finds the program.
        let slot = (self.symbols.get("vyrn_x64_program").copied())
            .and_then(|v| self.in_file(v))
            .ok_or("this host, which looks for no program")?;
        out[slot..slot + 8].copy_from_slice(&base.to_le_bytes());
        out.resize(place as usize, 0);
        out.extend(own);
        Ok(out)
    }

    /// The place in the file of the address `v`.
    fn in_file(&self, v: u64) -> Option<usize> {
        let p = Host::parts(self.file).find(|p| {
            let (at, n) = (number(p, 16, 8), number(p, 32, 8));
            number(p, 0, 4) == u64::from(LOAD) && (at..at + n).contains(&v)
        })?;
        Some((v - number(p, 16, 8) + number(p, 8, 8)) as usize)
    }
}
