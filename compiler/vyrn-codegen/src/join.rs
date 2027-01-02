//! Puts a library that is a WebAssembly module into the module of the program that calls it.
//!
//! The library was linked for a place in the program's memory and table ([`place`]), which its
//! own constants name, so only indices change. It takes the program's memory and stack. The
//! program calls it through one small function per import, because an address has 64 bits between
//! the two languages and 32 in the module. `dataPlace` of `std/foreign` says what it may import.

use std::borrow::Cow;

use wasm_encoder::reencode::{utils, Error, Reencode};
use wasm_encoder::{
    CodeSection, ConstExpr, CustomSection, DataCountSection, DataSection, ElementSection, Elements,
    EntityType, ExportKind, ExportSection, Function, FunctionSection, GlobalSection, ImportSection,
    Instruction, MemorySection, NameMap, NameSection, RefType, TableSection, TableType, TagSection,
    TypeSection, ValType,
};
use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef};

use crate::foreign::{BUILT, IMPORTS, SECTION};
use crate::wasm::{DATA_BASE, SP_EXPORT, STATICS_LIMIT};

/// The custom section with the end of a program's statics, which zeros at their end do not show.
pub const STATICS: &str = "vyrn:statics";

/// The namespace of what the program gives a library.
const PROGRAM: &str = "vyrn";
const WASI: &str = "wasi_snapshot_preview1";
/// The function that gives one of the program's by its number.
const CALLBACK: &str = "vyrn_callback";
const PAGE: u64 = 1 << 16;

/// Where the next library of a program stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub data: u32,
    pub table: u32,
}

/// A library and the functions of it that the program calls: each the program's import and the
/// library's export.
pub struct Library<'a> {
    pub name: &'a str,
    pub module: &'a [u8],
    pub calls: &'a [(String, String)],
}

/// A module as its sections stand in it.
#[derive(Default)]
struct Parts<'a> {
    types: Vec<wasmparser::FuncType>,
    imports: Vec<wasmparser::Import<'a>>,
    /// The type of each function, the imported ones first.
    functions: Vec<u32>,
    imported: u32,
    table: Option<wasmparser::TableType>,
    memories: Vec<wasmparser::MemoryType>,
    tags: Vec<wasmparser::TagType>,
    globals: Vec<wasmparser::Global<'a>>,
    exports: Vec<wasmparser::Export<'a>>,
    elements: Vec<wasmparser::Element<'a>>,
    counts_data: bool,
    bodies: Vec<wasmparser::FunctionBody<'a>>,
    data: Vec<wasmparser::Data<'a>>,
    customs: Vec<wasmparser::CustomSectionReader<'a>>,
}

impl<'a> Parts<'a> {
    fn read(wasm: &'a [u8]) -> Result<Parts<'a>, String> {
        let mut p = Parts::default();
        p.sections(wasm).map_err(|e| e.to_string())?;
        Ok(p)
    }

    fn sections(&mut self, wasm: &'a [u8]) -> wasmparser::Result<()> {
        for payload in Parser::new(0).parse_all(wasm) {
            match payload? {
                Payload::TypeSection(s) => {
                    for t in s.into_iter_err_on_gc_types() {
                        self.types.push(t?);
                    }
                }
                Payload::ImportSection(s) => {
                    for i in s {
                        let i = i?;
                        if let TypeRef::Func(t) = i.ty {
                            self.functions.push(t);
                            self.imported += 1;
                        }
                        self.imports.push(i);
                    }
                }
                Payload::FunctionSection(s) => {
                    for t in s {
                        self.functions.push(t?);
                    }
                }
                Payload::TableSection(s) => {
                    for t in s {
                        self.table = Some(t?.ty);
                    }
                }
                Payload::MemorySection(s) => {
                    for m in s {
                        self.memories.push(m?);
                    }
                }
                Payload::TagSection(s) => {
                    for t in s {
                        self.tags.push(t?);
                    }
                }
                Payload::GlobalSection(s) => {
                    for g in s {
                        self.globals.push(g?);
                    }
                }
                Payload::ExportSection(s) => {
                    for e in s {
                        self.exports.push(e?);
                    }
                }
                Payload::ElementSection(s) => {
                    for e in s {
                        self.elements.push(e?);
                    }
                }
                Payload::DataCountSection { .. } => self.counts_data = true,
                Payload::CodeSectionEntry(b) => self.bodies.push(b),
                Payload::DataSection(s) => {
                    for d in s {
                        self.data.push(d?);
                    }
                }
                Payload::CustomSection(c) => self.customs.push(c),
                _ => {}
            }
        }
        Ok(())
    }

    fn export(&self, kind: ExternalKind, name: &str) -> Option<u32> {
        let found = self
            .exports
            .iter()
            .find(|e| e.kind == kind && e.name == name);
        found.map(|e| e.index)
    }

    /// The parameters and the results of the function at `index`.
    fn signature(&self, index: u32) -> &wasmparser::FuncType {
        &self.types[self.functions[index as usize] as usize]
    }

    fn custom(&self, name: &str) -> Option<&'a [u8]> {
        let found = self.customs.iter().find(|c| c.name() == name);
        found.map(|c| c.data())
    }

    fn table_end(&self) -> u32 {
        // Place 0 stands for no function.
        self.table.map_or(1, |t| t.initial as u32)
    }
}

/// Where the next library of the module `program` stands. Programs of one size get one place, so
/// what is linked for it stays good when a program changes.
///
/// # Errors
///
/// A module that does not say where its statics end.
pub fn place(program: &[u8]) -> Result<Place, String> {
    let p = Parts::read(program)?;
    let end = (p.custom(STATICS))
        .and_then(|s| std::str::from_utf8(s).ok()?.parse::<u32>().ok())
        .ok_or("the module does not say where its statics end")?;
    Ok(Place {
        data: (end - DATA_BASE).next_multiple_of(1 << 18) + DATA_BASE,
        table: p.table_end(),
    })
}

/// The new index of each thing of one of the two modules.
struct Moved<'m> {
    types: u32,
    functions: Vec<u32>,
    globals: Vec<u32>,
    data: u32,
    /// The library this is, which may not make the memory larger.
    library: Option<&'m str>,
}

impl Reencode for Moved<'_> {
    type Error = String;

    fn type_index(&mut self, ty: u32) -> u32 {
        self.types + ty
    }

    fn function_index(&mut self, f: u32) -> u32 {
        self.functions[f as usize]
    }

    fn global_index(&mut self, g: u32) -> u32 {
        self.globals[g as usize]
    }

    fn data_index(&mut self, d: u32) -> u32 {
        self.data + d
    }

    fn instruction<'a>(&mut self, o: Operator<'a>) -> Result<Instruction<'a>, Error<String>> {
        match (&o, self.library) {
            (Operator::MemoryGrow { .. }, Some(name)) => Err(Error::UserError(format!(
                "`{name}` takes memory from the page itself, which the program shares with it: use \
                 a library that has no allocator of its own"
            ))),
            _ => utils::instruction(self, o),
        }
    }
}

fn said(e: Error<String>) -> String {
    match e {
        Error::UserError(why) => why,
        e => e.to_string(),
    }
}

/// The functions written for one module, and their types.
struct Written {
    types: TypeSection,
    functions: FunctionSection,
    code: CodeSection,
    /// The index of the next function.
    next: u32,
}

impl Written {
    fn function(&mut self, params: Vec<ValType>, results: Vec<ValType>, body: &Function) -> u32 {
        let ty = self.types.len();
        self.types.ty().function(params, results);
        self.functions.function(ty);
        self.code.function(body);
        self.next += 1;
        self.next - 1
    }
}

fn values(of: &[wasmparser::ValType]) -> Vec<ValType> {
    let plain = |v: &wasmparser::ValType| match v {
        wasmparser::ValType::I64 => ValType::I64,
        wasmparser::ValType::F32 => ValType::F32,
        wasmparser::ValType::F64 => ValType::F64,
        _ => ValType::I32,
    };
    of.iter().map(plain).collect()
}

/// Turns the value on the stack from one type to another; `None` if neither is a whole number.
fn turned(from: ValType, to: ValType, body: &mut Function) -> Option<()> {
    match (from, to) {
        (a, b) if a == b => {}
        (ValType::I32, ValType::I64) => {
            body.instruction(&Instruction::I64ExtendI32U);
        }
        (ValType::I64, ValType::I32) => {
            body.instruction(&Instruction::I32WrapI64);
        }
        _ => return None,
    }
    Some(())
}

/// A function of the type `from` that calls `f`, of the type `to`. If that takes one more, it gets
/// 0 first, the address of the memory.
fn calling(
    from: (&[ValType], &[ValType]),
    f: u32,
    to: (&[ValType], &[ValType]),
) -> Option<Function> {
    let mut body = Function::new([]);
    let mut takes = to.0;
    if takes.len() == from.0.len() + 1 {
        body.instruction(&Instruction::I32Const(0));
        takes = &takes[1..];
    }
    if takes.len() != from.0.len() {
        return None;
    }
    for (i, (a, b)) in from.0.iter().zip(takes).enumerate() {
        body.instruction(&Instruction::LocalGet(i as u32));
        turned(*a, *b, &mut body)?;
    }
    body.instruction(&Instruction::Call(f));
    match (to.1, from.1) {
        ([], []) => {}
        ([_], []) => {
            body.instruction(&Instruction::Drop);
        }
        ([a], [b]) => turned(*a, *b, &mut body)?,
        _ => return None,
    }
    body.instruction(&Instruction::End);
    Some(body)
}

/// The module `program` with `library` in it, which was linked for its [`place`].
///
/// # Errors
///
/// What the library asks for that a program has not, or why the two do not fit.
pub fn joined(program: &[u8], library: &Library) -> Result<Vec<u8>, String> {
    let (p, l) = (Parts::read(program)?, Parts::read(library.module)?);
    let name = library.name;
    if !l.tags.is_empty() {
        return Err(format!(
            "`{name}` throws exceptions, which a page's library cannot"
        ));
    }

    // What an import of the program calls in the library.
    let called = |i: &wasmparser::Import| -> Option<u32> {
        if i.module != IMPORTS {
            return None;
        }
        let own = library.calls.iter().find(|(import, _)| import == i.name);
        let export = match own {
            Some((_, export)) => export,
            // What every library gives `std/runtime/foreign`.
            None if i.name.starts_with("vyrn_") => vyrn_frontend::foreign::spoken(i.name),
            None => return None,
        };
        l.export(ExternalKind::Func, export)
    };

    let mut types = TypeSection::new();
    for t in p.types.iter().chain(&l.types) {
        types.ty().function(values(t.params()), values(t.results()));
    }
    let lib_types = p.types.len() as u32;

    let mut imports = ImportSection::new();
    let mut count = 0;
    let mut program_at: Vec<Option<u32>> = Vec::new();
    for i in &p.imports {
        let TypeRef::Func(t) = i.ty else {
            return Err("the program imports more than functions".into());
        };
        if called(i).is_some() {
            program_at.push(None);
            continue;
        }
        imports.import(i.module, i.name, EntityType::Function(t));
        program_at.push(Some(count));
        count += 1;
    }
    // Each function import of the library: where it stands, or what the program gives for it.
    enum Given {
        At(u32),
        Export(u32),
        Callback,
    }
    let mut library_at = Vec::new();
    for i in &l.imports {
        let t = match i.ty {
            TypeRef::Func(t) => t,
            TypeRef::Memory(_) => continue,
            _ => return Err(format!("`{name}` imports `{}` of `{}`", i.name, i.module)),
        };
        library_at.push(match i.module {
            PROGRAM if i.name == CALLBACK => Given::Callback,
            PROGRAM => {
                let found = p.export(ExternalKind::Func, i.name);
                Given::Export(found.ok_or_else(|| format!("`{name}` asks for `{}`", i.name))?)
            }
            WASI => {
                let same = p.imports.iter().zip(&program_at).find(|(q, _)| {
                    let of = |ty| match ty {
                        TypeRef::Func(t) => Some(t),
                        _ => None,
                    };
                    (q.module, q.name) == (i.module, i.name)
                        && of(q.ty).map(|q| &p.types[q as usize]) == Some(&l.types[t as usize])
                });
                match same {
                    Some((_, Some(at))) => Given::At(*at),
                    _ => {
                        imports.import(i.module, i.name, EntityType::Function(lib_types + t));
                        count += 1;
                        Given::At(count - 1)
                    }
                }
            }
            module => {
                return Err(format!(
                    "`{name}` calls `{}` of `{module}`, which a program of Vyrn has not",
                    i.name
                ))
            }
        });
    }

    let mut functions = FunctionSection::new();
    for t in &p.functions[p.imported as usize..] {
        functions.function(*t);
    }
    for t in &l.functions[l.imported as usize..] {
        functions.function(lib_types + t);
    }
    let program_first = count;
    let library_first = count + p.bodies.len() as u32;
    let mut written = Written {
        types,
        functions,
        code: CodeSection::new(),
        next: library_first + l.bodies.len() as u32,
    };
    let program_body = |f: u32| program_first + f - p.imported;
    let library_body = |f: u32| library_first + f - l.imported;

    // The program's calls of the library.
    let mut program_functions = Vec::new();
    for (k, i) in p.imports.iter().enumerate() {
        let at = match (program_at[k], called(i)) {
            (Some(at), _) => at,
            (None, f) => {
                let f = f.expect("an import that stays has a place");
                let (from, to) = (p.signature(k as u32), l.signature(f));
                let (from, to) = (
                    (values(from.params()), values(from.results())),
                    (values(to.params()), values(to.results())),
                );
                let body = calling((&from.0, &from.1), library_body(f), (&to.0, &to.1));
                let body = body.ok_or_else(|| {
                    format!("`{name}` and the program do not agree on `{}`", i.name)
                })?;
                written.function(from.0, from.1, &body)
            }
        };
        program_functions.push(at);
    }
    program_functions.extend((p.imported..p.functions.len() as u32).map(program_body));

    // The functions of the program that the library may call stand in the table after its own.
    let mut lent: Vec<(u32, u32)> = Vec::new();
    let first_lent = l.table_end().max(p.table_end());
    let mut callback = None;
    if library_at.iter().any(|g| matches!(g, Given::Callback)) {
        for e in p.exports.iter().filter(|e| e.kind == ExternalKind::Func) {
            let number = (e.name.strip_prefix("__vyrn_callback_")).and_then(|n| n.parse().ok());
            let Some(number) = number else { continue };
            let to = p.signature(e.index);
            let to = (values(to.params()), values(to.results()));
            // Two addresses first: one of the program, which has none here, and that of the value.
            let mut body = Function::new([]);
            for (i, ty) in to.0.iter().enumerate() {
                body.instruction(&Instruction::LocalGet(1 + i as u32));
                if i == 0 {
                    turned(ValType::I64, *ty, &mut body).ok_or("a callback takes no address")?;
                }
            }
            body.instruction(&Instruction::Call(program_functions[e.index as usize]));
            body.instruction(&Instruction::End);
            let mut params = vec![ValType::I32, ValType::I64];
            params.extend(to.0.iter().skip(1));
            lent.push((number, written.function(params, to.1, &body)));
        }
        let mut body = Function::new([]);
        body.instruction(&Instruction::LocalGet(0));
        body.instruction(&Instruction::I32WrapI64);
        body.instruction(&Instruction::I32Const(first_lent as i32));
        body.instruction(&Instruction::I32Add);
        body.instruction(&Instruction::End);
        callback = Some(written.function(vec![ValType::I64], vec![ValType::I32], &body));
    }
    let mut library_functions: Vec<u32> = (library_at.iter())
        .map(|g| match g {
            Given::At(at) => *at,
            Given::Export(f) => program_functions[*f as usize],
            Given::Callback => callback.expect("one is written for the import"),
        })
        .collect();
    library_functions.extend((l.imported..l.functions.len() as u32).map(library_body));

    // The library keeps its stack where the program has its own.
    let stack = p.export(ExternalKind::Global, SP_EXPORT);
    let own_stack = l.export(ExternalKind::Global, SP_EXPORT);
    let mut library_globals = Vec::new();
    let mut next = p.globals.len() as u32;
    for g in 0..l.globals.len() as u32 {
        library_globals.push(match stack.filter(|_| own_stack == Some(g)) {
            Some(stack) => stack,
            None => {
                next += 1;
                next - 1
            }
        });
    }

    let mut of_program = Moved {
        types: 0,
        functions: program_functions,
        globals: (0..p.globals.len() as u32).collect(),
        data: 0,
        library: None,
    };
    let mut of_library = Moved {
        types: lib_types,
        functions: library_functions,
        globals: library_globals,
        data: p.data.len() as u32,
        library: Some(name),
    };

    let mut tables = TableSection::new();
    let lent_end = lent.iter().map(|(n, _)| first_lent + n + 1).max();
    let places = lent_end.unwrap_or(0).max(first_lent);
    tables.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: u64::from(places),
        maximum: None,
        shared: false,
    });
    let mut memories = MemorySection::new();
    for m in &p.memories {
        memories.memory(of_program.memory_type(*m));
    }
    let end = l.imports.iter().find_map(|i| match i.ty {
        TypeRef::Memory(m) => Some(m.initial * PAGE),
        _ => None,
    });
    let end = end.ok_or_else(|| format!("`{name}` does not take the program's memory"))?;
    if end > u64::from(STATICS_LIMIT) {
        return Err(format!(
            "`{name}` holds too much data: with it the program has {} bytes, and a module has room \
             for {}",
            end - u64::from(DATA_BASE),
            STATICS_LIMIT - DATA_BASE
        ));
    }
    let mut tags = TagSection::new();
    for t in &p.tags {
        tags.tag(of_program.tag_type(*t));
    }
    let mut globals = GlobalSection::new();
    for g in &p.globals {
        of_program
            .parse_global(&mut globals, g.clone())
            .map_err(said)?;
    }
    for (k, g) in l.globals.iter().enumerate() {
        if own_stack != Some(k as u32) || stack.is_none() {
            of_library
                .parse_global(&mut globals, g.clone())
                .map_err(said)?;
        }
    }

    // The library's own start comes before the program's.
    let start = p.export(ExternalKind::Func, "_start");
    let mut started = start.map(|f| of_program.functions[f as usize]);
    if let (Some(own), Some(f)) = (l.export(ExternalKind::Func, "_initialize"), started) {
        let mut body = Function::new([]);
        body.instruction(&Instruction::Call(library_body(own)));
        body.instruction(&Instruction::Call(f));
        body.instruction(&Instruction::End);
        started = Some(written.function(vec![], vec![], &body));
    }
    let mut exports = ExportSection::new();
    for e in &p.exports {
        match started.filter(|_| e.kind == ExternalKind::Func && e.name == "_start") {
            Some(f) => {
                exports.export(e.name, ExportKind::Func, f);
            }
            None => of_program.parse_export(&mut exports, *e),
        }
    }
    let mut elements = ElementSection::new();
    for e in &p.elements {
        of_program
            .parse_element(&mut elements, e.clone())
            .map_err(said)?;
    }
    for e in &l.elements {
        of_library
            .parse_element(&mut elements, e.clone())
            .map_err(said)?;
    }
    for (number, f) in &lent {
        let at = ConstExpr::i32_const((first_lent + number) as i32);
        elements.active(None, &at, Elements::Functions(Cow::Borrowed(&[*f])));
    }

    let mut code = CodeSection::new();
    for b in &p.bodies {
        of_program
            .parse_function_body(&mut code, b.clone())
            .map_err(said)?;
    }
    for b in &l.bodies {
        of_library
            .parse_function_body(&mut code, b.clone())
            .map_err(said)?;
    }
    let mut data = DataSection::new();
    for d in &p.data {
        of_program.parse_data(&mut data, d.clone()).map_err(said)?;
    }
    for d in &l.data {
        of_library.parse_data(&mut data, d.clone()).map_err(said)?;
    }

    let written_code = written.code;
    let mut m = wasm_encoder::Module::new();
    m.section(&written.types);
    m.section(&imports);
    m.section(&written.functions);
    m.section(&tables);
    m.section(&memories);
    if !tags.is_empty() {
        m.section(&tags);
    }
    m.section(&globals);
    m.section(&exports);
    if !elements.is_empty() {
        m.section(&elements);
    }
    if p.counts_data || l.counts_data {
        m.section(&DataCountSection { count: data.len() });
    }
    append(&mut code, &written_code)?;
    m.section(&code);
    m.section(&data);
    for c in &p.customs {
        customs(&mut m, c, &of_program, library, end)?;
    }
    Ok(m.finish())
}

/// Adds the functions of `more` after those of `code`.
fn append(code: &mut CodeSection, more: &CodeSection) -> Result<(), String> {
    use wasm_encoder::Encode;
    let mut bytes = Vec::new();
    more.encode(&mut bytes);
    // The encoded section starts with its own length.
    let mut reader = wasmparser::BinaryReader::new(&bytes, 0);
    let fail = |e: wasmparser::BinaryReaderError| e.to_string();
    reader.read_var_u32().map_err(fail)?;
    let section = wasmparser::CodeSectionReader::new(reader).map_err(fail)?;
    for body in section {
        code.raw(body.map_err(fail)?.as_bytes());
    }
    Ok(())
}

/// Adds the program's custom section `c` as it holds for the joined module.
fn customs(
    m: &mut wasm_encoder::Module,
    c: &wasmparser::CustomSectionReader,
    of_program: &Moved,
    library: &Library,
    end: u64,
) -> Result<(), String> {
    let mut data = Cow::Borrowed(c.data());
    match c.name() {
        "name" => {
            let wasmparser::KnownCustom::Name(names) = c.as_known() else {
                return Ok(());
            };
            let mut all: Vec<(u32, &str)> = Vec::new();
            for n in names {
                if let wasmparser::Name::Function(map) = n.map_err(|e| e.to_string())? {
                    for n in map {
                        let n = n.map_err(|e| e.to_string())?;
                        all.push((of_program.functions[n.index as usize], n.name));
                    }
                }
            }
            all.sort_unstable();
            let mut map = NameMap::new();
            all.iter().for_each(|(i, n)| map.append(*i, n));
            let mut section = NameSection::new();
            section.functions(&map);
            m.section(&section);
            return Ok(());
        }
        // It counts in the bytes of the bodies, which have moved.
        "vyrn:lines" | BUILT => return Ok(()),
        // The page looks for no library that the module holds.
        SECTION => {
            let text = std::str::from_utf8(c.data()).map_err(|e| e.to_string())?;
            data = Cow::Owned(crate::foreign::without(text, library.calls)?.into_bytes());
        }
        STATICS => data = Cow::Owned(end.to_string().into_bytes()),
        _ => {}
    }
    if !data.is_empty() {
        m.section(&CustomSection {
            name: c.name().into(),
            data,
        });
    }
    Ok(())
}
