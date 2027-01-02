//! The Windows form of a program: the host's PE file with one more section.
//!
//! The section holds the program and then what Windows needs to walk its stack: a trap
//! jumps out of the program's functions, and on the way Windows reads how each of them
//! moved the stack. Those rows have to stand in one sorted table with the host's own, so
//! the table is written again, with the program's rows last. On ARM the host jumps out
//! without that walk (`host/runtime.c`), so a program has no rows there.

use crate::func::{Stack, Step};
use crate::program::{number, Form, Host, Program};
use crate::target::Arch;
use crate::target::Reg;
use std::collections::HashMap;

/// What stands in the host before the address of each function by its name
/// (`host/names.h`).
const MARK: &[u8; 16] = b"vyrn ready host\0";

/// The places of the header, from its start, and of a section's row.
const SECTIONS: usize = 6;
const OPTIONAL_SIZE: usize = 20;
const OPTIONAL: usize = 24;
const IMAGE_BASE: usize = OPTIONAL + 24;
const FILE_ALIGN: usize = OPTIONAL + 36;
const IMAGE_SIZE: usize = OPTIONAL + 56;
const HEADERS_SIZE: usize = OPTIONAL + 60;
const CHECKSUM: usize = OPTIONAL + 64;
const STACK_RESERVE: usize = OPTIONAL + 72;
const DIRECTORIES: usize = OPTIONAL + 112;
/// The directory of the functions it exports, and of the rows that describe functions.
const EXPORTS: usize = DIRECTORIES;
const FUNCTIONS: usize = DIRECTORIES + 8 * 3;
const ROW: usize = 40;
/// What a loader maps at once, for either processor.
pub const PAGE: u64 = 4096;
/// The numbers of the two processors.
const X86_64: u64 = 0x8664;
const ARM64: u64 = 0xAA64;

/// Where the header of `file` starts, and its sections' rows.
fn header(file: &[u8]) -> (usize, usize) {
    let head = number(file, 60, 4) as usize;
    let rows = head + OPTIONAL + number(file, head + OPTIONAL_SIZE, 2) as usize;
    (head, rows)
}

/// The sections' rows of `file`.
fn sections(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    let (head, rows) = header(file);
    let n = number(file, head + SECTIONS, 2) as usize;
    let all = file.get(rows..rows + n * ROW).unwrap_or_default();
    all.as_chunks::<ROW>().0.iter().map(|r| &r[..])
}

/// The place in the file of the address `v`, from the start of the image.
fn in_file(file: &[u8], v: u64) -> Option<usize> {
    let row = sections(file).find(|r| {
        let (at, n) = (number(r, 12, 4), number(r, 16, 4));
        (at..at + n).contains(&v)
    })?;
    Some((v - number(row, 12, 4) + number(row, 20, 4)) as usize)
}

/// The functions that `file` exports: those of its libraries that the program calls.
fn exports(file: &[u8]) -> Option<Vec<(&str, u64)>> {
    let (head, _) = header(file);
    let table = match number(file, head + EXPORTS, 4) {
        0 => return Some(Vec::new()),
        at => in_file(file, at)?,
    };
    // The places of the functions, of the names, and for each name the number of its function.
    let list = |at| in_file(file, number(file, table + at, 4));
    let (functions, names, of) = (list(28)?, list(32)?, list(36)?);
    (0..number(file, table + 24, 4) as usize)
        .map(|k| {
            let name = in_file(file, number(file, names + 4 * k, 4))?;
            let name = file.get(name..)?.split(|b| *b == 0).next()?;
            let n = number(file, of + 2 * k, 2) as usize;
            let at = number(file, functions + 4 * n, 4);
            Some((std::str::from_utf8(name).ok()?, at))
        })
        .collect()
}

/// Reads `file`, whose table of functions stands behind [`MARK`].
pub fn read(file: &[u8]) -> Option<Host<'_>> {
    let (head, _) = header(file);
    let (mut end, mut loaded) = (0, 0);
    for r in sections(file) {
        end = end.max(number(r, 12, 4) + number(r, 8, 4).max(number(r, 16, 4)));
        loaded = loaded.max((number(r, 20, 4) + number(r, 16, 4)) as usize);
    }
    let image = number(file, head + IMAGE_BASE, 8);
    let mut symbols: HashMap<&str, u64> = exports(file)?.into_iter().collect();
    let mut at = file.windows(MARK.len()).position(|w| w == MARK)? + MARK.len();
    // Each row is the address of a name and of what it names, and a row of zeros ends them.
    while number(file, at, 8) != 0 {
        let name = in_file(file, number(file, at, 8).checked_sub(image)?)?;
        let name = file.get(name..)?.split(|b| *b == 0).next()?;
        let of = number(file, at + 8, 8).checked_sub(image)?;
        symbols.insert(std::str::from_utf8(name).ok()?, of);
        at += 16;
    }
    Some(Host {
        form: Form::Pe,
        arch: match number(file, head + 4, 2) {
            X86_64 => Arch::X64,
            ARM64 => Arch::A64,
            _ => return None,
        },
        file,
        end,
        loaded,
        symbols,
    })
}

/// The number of a register where Windows describes a function.
fn numbered(r: Reg) -> u16 {
    u16::from(r.0)
}

/// How a function whose start is `steps` moved the stack: the steps from the last to the
/// first, each with where its code ends.
fn unwinding(steps: &[Step]) -> Vec<u8> {
    let mut codes: Vec<u16> = Vec::new();
    for s in steps.iter().rev() {
        let end = s.end as u16;
        match s.what {
            Stack::Push(r) => codes.push(end | numbered(r) << 12),
            Stack::Room(n) if n <= 128 => codes.push(end | 2 << 8 | (n as u16 / 8 - 1) << 12),
            Stack::Room(n) if n < 512 << 10 => codes.extend([end | 1 << 8, (n / 8) as u16]),
            Stack::Room(n) => codes.extend([end | 1 << 8 | 1 << 12, n as u16, (n >> 16) as u16]),
        }
    }
    const VERSION: u8 = 1;
    let start = steps.last().map_or(0, |s| s.end as u8);
    let mut out = vec![VERSION, start, codes.len() as u8, 0];
    // The table holds an even number of codes.
    codes.resize(codes.len().next_multiple_of(2), 0);
    out.extend(codes.iter().flat_map(|c| c.to_le_bytes()));
    out
}

/// The host's file with `program` loaded behind it, to read and to run.
pub fn with(host: &Host, program: &Program) -> Result<Vec<u8>, String> {
    let file = host.file;
    let (head, rows) = header(file);
    let base = program.base as u32;
    let mut own = program.bytes.clone();
    // The functions whose start does something. Windows takes any other for one that
    // calls nothing.
    let mut functions: Vec<u8> = Vec::new();
    let mut known: HashMap<Vec<u8>, u32> = HashMap::new();
    let framed = program
        .functions
        .iter()
        .filter(|(_, c)| !c.frame.is_empty());
    for (start, c) in framed {
        let how = unwinding(&c.frame);
        let at = *known.entry(how).or_insert_with_key(|how| {
            own.resize(own.len().next_multiple_of(4), 0);
            own.extend(how);
            base + (own.len() - how.len()) as u32
        });
        let start = base + *start as u32;
        for x in [start, start + c.bytes.len() as u32, at] {
            functions.extend(x.to_le_bytes());
        }
    }
    let (at, n) = (
        number(file, head + FUNCTIONS, 4),
        number(file, head + FUNCTIONS + 4, 4) as usize,
    );
    let had = in_file(file, at).and_then(|at| file.get(at..at + n));
    let had = had.ok_or("this host, which describes no functions")?;
    own.resize(own.len().next_multiple_of(4), 0);
    let table = base + own.len() as u32;
    own.extend(had);
    own.extend(&functions);

    let mut out = file[..host.loaded].to_vec();
    let mut put = |at: usize, x: u64, n: usize| {
        out[at..at + n].copy_from_slice(&x.to_le_bytes()[..n]);
    };
    let count = number(file, head + SECTIONS, 2) as usize;
    let row = rows + count * ROW;
    if row + ROW > number(file, head + HEADERS_SIZE, 4) as usize {
        return Err("this host, which has no room for a program".into());
    }
    let align = number(file, head + FILE_ALIGN, 4).max(1);
    let place = (host.loaded as u64).next_multiple_of(align);
    let size = own.len() as u64;
    put(row, u64::from_le_bytes(*b".vyrn\0\0\0"), 8);
    put(row + 8, size, 4);
    put(row + 12, program.base, 4);
    put(row + 16, size.next_multiple_of(align), 4);
    put(row + 20, place, 4);
    put(row + 24, 0, 8);
    put(row + 32, 0, 4);
    const CODE_TO_READ_AND_RUN: u64 = 0x6000_0020;
    put(row + 36, CODE_TO_READ_AND_RUN, 4);
    put(head + SECTIONS, count as u64 + 1, 2);
    let end = (program.base + size).next_multiple_of(program.page);
    put(head + IMAGE_SIZE, end, 4);
    // Windows tests it for drivers only.
    put(head + CHECKSUM, 0, 4);
    put(head + STACK_RESERVE, program.stack, 8);
    put(head + FUNCTIONS, u64::from(table), 4);
    put(head + FUNCTIONS + 4, (n + functions.len()) as u64, 4);
    // The symbols behind the sections, which this file leaves out.
    put(head + 12, 0, 8);
    let slot = in_file(file, host.slot()?).ok_or("this host, whose word is not in its file")?;
    put(slot, program.base, 8);
    out.resize(place as usize, 0);
    out.extend(own);
    out.resize(out.len().next_multiple_of(align as usize), 0);
    Ok(out)
}
