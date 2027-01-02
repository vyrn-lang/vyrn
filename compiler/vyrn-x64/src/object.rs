//! The object file of a module: its code and data for the linker, and the header the
//! C host is compiled with.
//!
//! The header has the names and types `wasm2c` gives its own, so the host does not
//! know which of the two wrote the program. An instance is the memory's description,
//! the module's globals of 8 bytes each, and a pointer for each namespace it imports.

use crate::a64::asm::Asm as A64;
use crate::func::{self, Code, Helper, GLOBALS, PAGES};
use crate::module::Module;
use crate::target::{helper, Abi, Arch, Target};
use crate::x64::asm::Asm as X64;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use wasmparser::{ExternalKind, FuncType, ValType};

pub struct Object {
    /// The ELF file.
    pub elf: Vec<u8>,
    /// The text of the header.
    pub header: String,
}

/// The bytes of a cache line, where each function starts. A processor reads its code in parts
/// of such a line, so how fast a loop runs does not depend on the functions before it.
pub(crate) const LINE: usize = 64;

/// The functions of `host.c` that the code calls.
pub(crate) const TRAP: &str = "wasm_rt_trap";
pub(crate) const GROW: &str = "vyrn_x64_grow";
const START: &str = "vyrn_x64_start";

/// Compiles `wasm` for `arch` on up to `threads` threads. The bytes do not depend on that number.
/// `Err` says what in the module the generator does not take.
pub fn compile(arch: Arch, wasm: &[u8], threads: usize) -> Result<Object, String> {
    match arch {
        Arch::X64 => compile_for::<X64>(wasm, threads),
        Arch::A64 => compile_for::<A64>(wasm, threads),
    }
}

fn compile_for<T: Target>(wasm: &[u8], threads: usize) -> Result<Object, String> {
    let m = Module::read(wasm)?;
    let bodies = bodies::<T>(&m, threads)?;
    let own = bodies.len();
    // The symbols: the module's functions by index, the helpers, then C's functions.
    let first_c = (m.imports.len() + own + Helper::ALL.len()) as u32;
    let mut undefined: Vec<String> = Vec::new();
    for i in &m.imports {
        undefined.push(import_name(i.space, i.name));
    }
    let trap = first_c + undefined.len() as u32;
    undefined.push(TRAP.into());
    undefined.push(GROW.into());

    let spaces = spaces(&m);
    let mut code: Vec<Code> = Vec::new();
    for (k, i) in m.imports.iter().enumerate() {
        let space = spaces.iter().position(|s| *s == i.space);
        let word = instance_of(&m, space.expect("each import's namespace is listed"));
        let ty = m.func_type(k as u32);
        let stub = T::to_c(ty, first_c + k as u32, Some(word), Abi::SysV);
        code.push(stub.map_err(|e| format!("`{}.{}`: {e}", i.space, i.name))?);
    }
    code.extend(bodies);
    for h in Helper::ALL {
        code.push(helper::<T>(h, m.wide, trap, trap + 1, Abi::SysV));
    }
    let mut defined: Vec<(String, usize)> = Vec::new();
    for (name, kind, index) in &m.exports {
        if *kind == ExternalKind::Func {
            let ty = m.func_type(*index);
            let stub = T::from_c(ty, *index, Abi::SysV).map_err(|e| format!("`{name}`: {e}"))?;
            defined.push((export_name(name), code.len()));
            code.push(stub);
        }
    }
    Ok(Object {
        elf: elf::<T>(&m, &code, first_c, &undefined, &defined)?,
        header: header(&m, &spaces),
    })
}

/// The code of each function of `m`, made on up to `threads` threads.
pub(crate) fn bodies<T: Target>(m: &Module, threads: usize) -> Result<Vec<Code>, String> {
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

/// The namespaces of the imports, in the order the module names them.
fn spaces<'a>(m: &Module<'a>) -> Vec<&'a str> {
    let mut all: Vec<&str> = Vec::new();
    for i in &m.imports {
        if !all.contains(&i.space) {
            all.push(i.space);
        }
    }
    all
}

/// Where the instance holds the pointer of the namespace `k`.
fn instance_of(m: &Module, k: usize) -> i32 {
    GLOBALS + 8 * (m.globals.len() + k) as i32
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

pub(crate) fn import_name(space: &str, name: &str) -> String {
    format!("w2c_{}_{}", mangle(space, true), mangle(name, false))
}

fn export_name(name: &str) -> String {
    format!("w2c_prog_{}", mangle(name, false))
}

fn c_type(t: ValType) -> &'static str {
    match t {
        ValType::I32 => "u32",
        ValType::I64 => "u64",
        ValType::F32 => "f32",
        _ => "f64",
    }
}

fn prototype(first: &str, name: &str, ty: &FuncType) -> String {
    let ret = ty.results().first().map_or("void", |t| c_type(*t));
    let mut args = first.to_string();
    for t in ty.params() {
        args.push_str(", ");
        args.push_str(c_type(*t));
    }
    format!("{ret} {name}({args});\n")
}

fn header(m: &Module, spaces: &[&str]) -> String {
    let mut out = String::from(
        "#include <stddef.h>\n#include <stdint.h>\n#include \"wasm-rt.h\"\n\
         typedef uint8_t u8;\ntypedef int8_t s8;\ntypedef uint16_t u16;\ntypedef int16_t s16;\n\
         typedef uint32_t u32;\ntypedef int32_t s32;\ntypedef uint64_t u64;\ntypedef int64_t s64;\n\
         typedef float f32;\ntypedef double f64;\n",
    );
    let text = &mut out;
    for s in spaces {
        *text += &format!("struct w2c_{};\n", mangle(s, true));
    }
    *text += "typedef struct w2c_prog {\n  wasm_rt_memory_t w2c_memory;\n";
    *text += &format!("  u64 globals[{}];\n", m.globals.len().max(1));
    for s in spaces {
        let s = mangle(s, true);
        *text += &format!("  struct w2c_{s}* w2c_{s}_instance;\n");
    }
    *text += "} w2c_prog;\n";
    *text += &format!(
        "_Static_assert(offsetof(w2c_prog, w2c_memory.pages) == {PAGES}, \"pages\");\n\
         _Static_assert(offsetof(w2c_prog, globals) == {GLOBALS}, \"globals\");\n",
    );
    for i in &m.imports {
        let first = format!("struct w2c_{}*", mangle(i.space, true));
        let ty = &m.types[i.ty as usize];
        *text += &prototype(&first, &import_name(i.space, i.name), ty);
    }
    for (name, kind, index) in &m.exports {
        let c = export_name(name);
        match kind {
            ExternalKind::Func => *text += &prototype("w2c_prog*", &c, m.func_type(*index)),
            ExternalKind::Global => {
                let t = c_type(m.globals[*index as usize].ty);
                *text += &format!(
                    "static inline {t}* {c}(w2c_prog* i) {{ return ({t}*)&i->globals[{index}]; }}\n"
                );
            }
            _ => {}
        }
    }
    let (first, most) = m.pages;
    let most = most.unwrap_or(if m.wide { 1 << 48 } else { 1 << 16 });
    *text += &format!(
        "extern const unsigned char vyrn_x64_data[];\n\
         void {START}(wasm_rt_memory_t*, u64, u64, int, const unsigned char*);\n\
         void wasm2c_prog_free(w2c_prog*);\n"
    );
    let types: String = spaces
        .iter()
        .map(|s| format!(", struct w2c_{}*", mangle(s, true)))
        .collect();
    // The host's writer reads the namespaces off this line.
    *text += &format!("static void wasm2c_prog_instantiate(w2c_prog*{types});\n");
    *text += "static void wasm2c_prog_instantiate(w2c_prog* i";
    for (k, s) in spaces.iter().enumerate() {
        *text += &format!(", struct w2c_{}* a{k}", mangle(s, true));
    }
    *text += ") {\n";
    for (k, g) in m.globals.iter().enumerate() {
        *text += &format!("  i->globals[{k}] = {}ull;\n", g.init as u64);
    }
    for (k, s) in spaces.iter().enumerate() {
        *text += &format!("  i->w2c_{}_instance = a{k};\n", mangle(s, true));
    }
    *text += &format!(
        "  {START}(&i->w2c_memory, {first}ull, {most}ull, {}, vyrn_x64_data);\n}}\n",
        i32::from(m.wide),
    );
    out
}

/// The data of the module: for each piece its address, its length and its bytes, and
/// an address of all ones at the end.
pub(crate) fn data(m: &Module) -> Vec<u8> {
    let mut out = Vec::new();
    for (at, bytes) in &m.data {
        out.extend(at.to_le_bytes());
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(*bytes);
    }
    out.extend(u64::MAX.to_le_bytes());
    out
}

// The ELF file: its sections, by number.
const TEXT: u16 = 1;
const RODATA: u16 = 2;
const SECTIONS: [(&str, u32, u64); 7] = [
    ("", 0, 0),
    (".text", 1, 6),
    (".rodata", 1, 2),
    (".rela.text", 4, 0x40),
    (".symtab", 2, 0),
    (".strtab", 3, 0),
    (".note.GNU-stack", 1, 0),
];

struct Symbols {
    table: Vec<u8>,
    names: Vec<u8>,
}

impl Symbols {
    fn add(&mut self, name: &str, info: u8, section: u16, at: u64, size: u64) -> u64 {
        let k = self.table.len() as u64 / 24;
        self.table.extend((self.names.len() as u32).to_le_bytes());
        self.table.extend([info, 0]);
        self.table.extend(section.to_le_bytes());
        self.table.extend(at.to_le_bytes());
        self.table.extend(size.to_le_bytes());
        self.names.extend(name.as_bytes());
        self.names.push(0);
        k
    }
}

/// `code[k]` is the symbol `k`, those past `first_c` are `undefined`, and `defined`
/// names the pieces of code C calls.
fn elf<T: Target>(
    m: &Module,
    code: &[Code],
    first_c: u32,
    undefined: &[String],
    defined: &[(String, usize)],
) -> Result<Vec<u8>, String> {
    const LOCAL_FUNC: u8 = 2;
    const GLOBAL_FUNC: u8 = 0x12;
    const GLOBAL_DATA: u8 = 0x11;
    let mut text: Vec<u8> = Vec::new();
    let mut starts = Vec::new();
    for c in code {
        text.resize(text.len().next_multiple_of(LINE), T::FILL);
        starts.push(text.len());
        text.extend(&c.bytes);
    }
    let mut s = Symbols {
        table: Vec::new(),
        names: Vec::new(),
    };
    s.add("", 0, 0, 0, 0);
    for (k, c) in code.iter().enumerate().take(first_c as usize) {
        let at = starts[k] as u64;
        let name = format!("vyrn.{k}");
        s.add(&name, LOCAL_FUNC, TEXT, at, c.bytes.len() as u64);
    }
    let locals = s.table.len() as u32 / 24;
    for (name, k) in defined {
        let size = code[*k].bytes.len() as u64;
        s.add(name, GLOBAL_FUNC, TEXT, starts[*k] as u64, size);
    }
    let data = data(m);
    s.add("vyrn_x64_data", GLOBAL_DATA, RODATA, 0, data.len() as u64);
    let outside: Vec<u64> = undefined
        .iter()
        .map(|name| s.add(name, 0x10, 0, 0, 0))
        .collect();
    let mut relocs: Vec<u8> = Vec::new();
    for (c, start) in code.iter().zip(&starts) {
        for r in &c.relocs {
            let at = start + r.at as usize;
            if r.symbol < first_c {
                let by = starts[r.symbol as usize] as i64 - at as i64;
                if !T::patch(&mut text[at..], by) {
                    return Err("more code than a call reaches over".into());
                }
            } else {
                relocs.extend((at as u64).to_le_bytes());
                let symbol = outside[(r.symbol - first_c) as usize];
                relocs.extend((symbol << 32 | T::ELF.1).to_le_bytes());
                relocs.extend(T::ELF.2.to_le_bytes());
            }
        }
    }

    let mut names: Vec<u8> = s.names;
    let mut out: Vec<u8> = Vec::new();
    let mut heads: Vec<u8> = Vec::new();
    let mut parts = [
        Vec::new(),
        text,
        data,
        relocs,
        s.table,
        Vec::new(),
        Vec::new(),
    ];
    let titles: Vec<u32> = SECTIONS
        .iter()
        .map(|(name, ..)| {
            let at = names.len() as u32;
            names.extend(name.as_bytes());
            names.push(0);
            at
        })
        .collect();
    parts[5] = names;
    out.resize(64, 0);
    for (k, (part, (_, kind, flags))) in parts.iter().zip(SECTIONS).enumerate() {
        if k > 0 {
            out.resize(out.len().next_multiple_of(LINE), 0);
        }
        let (link, info, entry) = match k {
            3 => (4, u32::from(TEXT), 24u64),
            4 => (5, locals, 24),
            _ => (0, 0, 0),
        };
        heads.extend(titles[k].to_le_bytes());
        heads.extend(u32::to_le_bytes(kind));
        heads.extend(u64::to_le_bytes(flags));
        heads.extend(0u64.to_le_bytes());
        let at = if k == 0 { 0 } else { out.len() as u64 };
        heads.extend(at.to_le_bytes());
        heads.extend((part.len() as u64).to_le_bytes());
        heads.extend(u32::to_le_bytes(link));
        heads.extend(info.to_le_bytes());
        let align = if k == 0 { 0 } else { LINE as u64 };
        heads.extend(align.to_le_bytes());
        heads.extend(entry.to_le_bytes());
        out.extend(part);
    }
    out.resize(out.len().next_multiple_of(16), 0);
    let table = out.len() as u64;
    out.extend(heads);
    let mut head: Vec<u8> = b"\x7fELF\x02\x01\x01".to_vec();
    head.resize(16, 0);
    head.extend(1u16.to_le_bytes()); // relocatable
    head.extend(T::ELF.0.to_le_bytes());
    head.extend(1u32.to_le_bytes());
    head.extend([0; 16]);
    head.extend(table.to_le_bytes());
    head.extend([0; 4]);
    head.extend(64u16.to_le_bytes());
    head.extend([0; 4]);
    head.extend(64u16.to_le_bytes());
    head.extend((SECTIONS.len() as u16).to_le_bytes());
    head.extend(5u16.to_le_bytes());
    out[..64].copy_from_slice(&head);
    Ok(out)
}
