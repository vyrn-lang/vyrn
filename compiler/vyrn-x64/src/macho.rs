//! The macOS form of a program: the host's Mach-O file, whose own part for a program
//! (`host/program.h`) grows to hold it. What the system reads from behind that part moves
//! up. A host that is signed is signed again: a Mac with Apple's processor runs nothing else.

use crate::program::{number, Form, Host, Program};
use crate::target::Arch;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// What a loader maps at once.
pub const PAGE: u64 = 1 << 14;
/// The numbers of the processors.
const ARM64: u64 = 0x0100_000C;
const X86_64: u64 = 0x0100_0007;

// The commands that say where something in the file is.
const SEGMENT: u64 = 0x19;
const SYMBOLS: u64 = 2;
const MORE_SYMBOLS: u64 = 0xB;
const ID: u64 = 0x1B;
const SIGNATURE: u64 = 0x1D;
/// The commands for a loader before macOS 12, with an offset and a size for each of five
/// tables.
const OLD_FIXUPS: [u64; 2] = [0x22, 0x8000_0022];
/// The commands that hold one offset and one size.
const TABLES: [u64; 7] = [0x1E, 0x26, 0x29, 0x2B, 0x2E, 0x8000_0033, 0x8000_0034];

/// The start and the name of each command of `file`.
fn commands(file: &[u8]) -> impl Iterator<Item = (usize, u64)> + '_ {
    let mut at = 32;
    (0..number(file, 16, 4)).map(move |_| {
        let here = at;
        at += number(file, at + 4, 4) as usize;
        (here, number(file, here, 4))
    })
}

/// The start of the command for the segment `name`.
fn segment(file: &[u8], name: &str) -> Option<usize> {
    let mut all = commands(file).filter(|c| c.1 == SEGMENT);
    let is = |at: usize| file.get(at + 8..at + 24)?.split(|b| *b == 0).next();
    all.find(|c| is(c.0) == Some(name.as_bytes())).map(|c| c.0)
}

/// Reads `file`, if it has a part for a program and its functions have names.
pub fn read(file: &[u8]) -> Option<Host<'_>> {
    let text = number(file, segment(file, "__TEXT")? + 24, 8);
    let own = segment(file, "__VYRN")?;
    let (table, _) = commands(file).find(|c| c.1 == SYMBOLS)?;
    let word = |at: usize| number(file, table + at, 4) as usize;
    let names = file.get(word(16)..word(16) + word(20))?;
    let mut symbols = HashMap::new();
    let all = file.get(word(8)..word(8) + 16 * word(12))?;
    for s in all.as_chunks::<16>().0 {
        // Something in a section, and no note of a debugger.
        if s[4] & 0xEE != 0xE {
            continue;
        }
        let name = names.get(number(s, 0, 4) as usize..).unwrap_or_default();
        let name = name.split(|b| *b == 0).next().unwrap_or_default();
        // C's names have a line in front.
        if let Some(Ok(name)) = name.strip_prefix(b"_").map(std::str::from_utf8) {
            symbols.insert(name, number(s, 8, 8).wrapping_sub(text));
        }
    }
    Some(Host {
        form: Form::MachO,
        arch: match number(file, 4, 4) {
            ARM64 => Arch::A64,
            X86_64 => Arch::X64,
            _ => return None,
        },
        file,
        end: number(file, own + 24, 8) - text,
        loaded: number(file, own + 40, 8) as usize,
        symbols,
    })
}

/// The host's file with `program` in its part, signed.
pub fn with(host: &Host, program: &Program) -> Result<Vec<u8>, String> {
    let odd = || "this host, whose file has another form".to_string();
    let file = host.file;
    let own = segment(file, "__VYRN").ok_or_else(odd)?;
    let last = segment(file, "__LINKEDIT").ok_or_else(odd)?;
    let sign = commands(file).find(|c| c.1 == SIGNATURE).map(|c| c.0);
    let get = |at: usize, n: usize| number(file, at, n);
    // The program, and then the tables up to the old signature.
    let (start, tables) = (host.loaded, get(last + 40, 8) as usize);
    let end = sign.map_or(file.len(), |at| get(at + 8, 4) as usize);
    let had = tables.checked_sub(start).ok_or_else(odd)?;
    let size = program.bytes.len().next_multiple_of(PAGE as usize);
    let up = size.checked_sub(had).ok_or_else(odd)? as u64;

    let mut out = Vec::with_capacity(end + size + (end + size) / 64);
    out.extend_from_slice(file.get(..start).ok_or_else(odd)?);
    out.extend_from_slice(&program.bytes);
    out.resize(start + size, 0);
    out.extend_from_slice(file.get(tables..end).ok_or_else(odd)?);
    out.resize(out.len().next_multiple_of(16), 0);
    let signed = out.len();
    let signature = sign.map(|_| Signature::of(signed));

    let mut put = |at: usize, n: usize, x: u64| {
        out[at..at + n].copy_from_slice(&x.to_le_bytes()[..n]);
    };
    for (at, name) in commands(file) {
        let offsets: &[usize] = match name {
            SYMBOLS => &[8, 16],
            MORE_SYMBOLS => &[32, 40, 48, 56, 64, 72],
            _ if OLD_FIXUPS.contains(&name) => &[8, 16, 24, 32, 40],
            _ if TABLES.contains(&name) => &[8],
            ID => {
                // Each program is another file to what keeps them apart by this number.
                let id = Sha256::digest(&program.bytes);
                put(at + 8, 8, number(&id, 0, 8));
                put(at + 16, 8, number(&id, 8, 8));
                continue;
            }
            _ => continue,
        };
        for at in offsets.iter().map(|o| at + o) {
            let from = get(at, 4);
            if from >= tables as u64 {
                put(at, 4, from + up);
            }
        }
    }
    const READ_AND_RUN: u64 = 5;
    put(own + 32, 8, size as u64);
    put(own + 48, 8, size as u64);
    put(own + 56, 4, READ_AND_RUN);
    put(own + 60, 4, READ_AND_RUN);
    // Its one section.
    put(own + 72 + 40, 8, program.bytes.len() as u64);
    let more = signature.as_ref().map_or(0, |s| s.size);
    let length = (signed + more) as u64 - (tables as u64 + up);
    put(last + 24, 8, get(own + 24, 8) + size as u64);
    put(last + 32, 8, length.next_multiple_of(PAGE));
    put(last + 40, 8, tables as u64 + up);
    put(last + 48, 8, length);
    if let Some(at) = sign {
        put(at + 8, 4, signed as u64);
        put(at + 12, 4, more as u64);
    }
    let slot = in_file(file, host.slot()?).ok_or_else(odd)?;
    put(slot, 8, program.base);
    let text = segment(file, "__TEXT").ok_or_else(odd)?;
    if let Some(s) = signature {
        s.write(&mut out, get(text + 48, 8));
    }
    Ok(out)
}

/// The place in the file of the address `v`, counted from the start of the program's text.
fn in_file(file: &[u8], v: u64) -> Option<usize> {
    let text = number(file, segment(file, "__TEXT")? + 24, 8);
    commands(file)
        .filter(|c| c.1 == SEGMENT)
        .find_map(|(at, _)| {
            let by = (v + text).checked_sub(number(file, at + 24, 8))?;
            (by < number(file, at + 48, 8)).then(|| (number(file, at + 40, 8) + by) as usize)
        })
}

/// A signature that names nobody: a hash of each page of the file, in the form a linker
/// writes it.
struct Signature {
    /// The bytes it covers, all those before it.
    covers: usize,
    size: usize,
}

const NAME: &[u8] = b"vyrn\0";
/// A box with one thing in it, and the head of that thing.
const BOX: usize = 20;
const HEAD: usize = 88;
/// The bytes one hash covers.
const COVER: usize = 1 << 12;

impl Signature {
    fn of(covers: usize) -> Signature {
        let size = BOX + HEAD + NAME.len() + 32 * covers.div_ceil(COVER);
        Signature {
            covers,
            size: size.next_multiple_of(16),
        }
    }

    /// Signs `out`, whose text takes the first `text` bytes.
    fn write(&self, out: &mut Vec<u8>, text: u64) {
        let pages = self.covers.div_ceil(COVER);
        let hashes = HEAD + NAME.len();
        let length = hashes + 32 * pages;
        const BY_A_LINKER: u32 = 0x2_0002;
        // The numbers of a signature have their high byte first.
        let mut head: Vec<u8> = Vec::with_capacity(BOX + length);
        let words = |to: &mut Vec<u8>, all: &[u32]| {
            all.iter().for_each(|x| to.extend(x.to_be_bytes()));
        };
        words(
            &mut head,
            &[0xFADE_0CC0, (BOX + length) as u32, 1, 0, BOX as u32],
        );
        words(
            &mut head,
            &[
                0xFADE_0C02,
                length as u32,
                0x2_0400,
                BY_A_LINKER,
                hashes as u32,
                HEAD as u32,
                0,
                pages as u32,
                self.covers as u32,
            ],
        );
        const SHA256: u8 = 2;
        head.extend([32, SHA256, 0, COVER.trailing_zeros() as u8]);
        words(&mut head, &[0, 0, 0, 0]);
        const PROGRAM: u64 = 1;
        for x in [0, 0, text, PROGRAM] {
            head.extend(u64::to_be_bytes(x));
        }
        head.extend(NAME);
        for page in out[..self.covers].chunks(COVER) {
            head.extend(Sha256::digest(page));
        }
        head.resize(self.size, 0);
        out.extend(head);
    }
}
