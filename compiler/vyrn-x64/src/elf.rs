//! The Linux form of a program: the host's ELF file with one more part to load.

use crate::a64::asm::Asm as A64;
use crate::program::{number, Form, Host, Program};
use crate::target::{Arch, Target};
use crate::x64::asm::Asm as X64;
use std::collections::HashMap;

const LOAD: u32 = 1;
const NOTE: u32 = 4;
const TABLE: u32 = 6;
const PROPERTY: u32 = 0x6474_e553;
/// The size of a program header, and of a section header.
const PART: usize = 56;
const SECTION: usize = 64;

/// Reads `file`, whose symbols a linker left in it.
pub fn read(file: &[u8]) -> Option<Host<'_>> {
    let arch = match number(file, 18, 2) as u16 {
        cpu if cpu == X64::ELF.0 => Arch::X64,
        cpu if cpu == A64::ELF.0 => Arch::A64,
        _ => return None,
    };
    let (mut end, mut loaded) = (0, 0);
    for p in parts(file).filter(|p| number(p, 0, 4) == u64::from(LOAD)) {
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
    Some(Host {
        form: Form::Elf,
        arch,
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

/// The host's file with `program` loaded, to read and to run.
pub fn with(host: &Host, program: &Program) -> Result<Vec<u8>, String> {
    let (base, own) = (program.base, &program.bytes);
    let place = (host.loaded as u64).next_multiple_of(program.page);
    // The new part takes the place of the notes, which nothing reads at run time. A
    // loader wants the parts by address, and this one is the last.
    let mut all: Vec<Vec<u8>> = parts(host.file)
        .filter(|p| ![NOTE, PROPERTY].map(u64::from).contains(&number(p, 0, 4)))
        .map(<[u8]>::to_vec)
        .collect();
    let had = number(host.file, 56, 2) as usize;
    if all.len() == had {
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
        program.page,
    ] {
        new.extend(x.to_le_bytes());
    }
    let last = all.iter().rposition(|p| number(p, 0, 4) == u64::from(LOAD));
    all.insert(last.map_or(0, |k| k + 1), new);
    let size = (all.len() * PART) as u64;
    for p in all
        .iter_mut()
        .filter(|p| number(p, 0, 4) == u64::from(TABLE))
    {
        p[32..40].copy_from_slice(&size.to_le_bytes());
        p[40..48].copy_from_slice(&size.to_le_bytes());
    }

    let mut out = host.file[..host.loaded].to_vec();
    let at = number(host.file, 32, 8) as usize;
    let count = all.len() as u16;
    all.resize(had, vec![0; PART]);
    out[at..at + had * PART].copy_from_slice(&all.concat());
    out[56..58].copy_from_slice(&count.to_le_bytes());
    // No sections: they are the linker's, and this file names none.
    out[40..48].fill(0);
    out[60..64].fill(0);
    // Where the host finds the program.
    let slot = in_file(host, host.slot()?).ok_or("this host, whose word is not in its file")?;
    out[slot..slot + 8].copy_from_slice(&base.to_le_bytes());
    out.resize(place as usize, 0);
    out.extend(own);
    Ok(out)
}

/// The place in the file of the address `v`.
fn in_file(host: &Host, v: u64) -> Option<usize> {
    let p = parts(host.file).find(|p| {
        let (at, n) = (number(p, 16, 8), number(p, 32, 8));
        number(p, 0, 4) == u64::from(LOAD) && (at..at + n).contains(&v)
    })?;
    Some((v - number(p, 16, 8) + number(p, 8, 8)) as usize)
}
