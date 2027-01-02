//! The wasm module encoder the direct backend emits bodies into. It
//! frames sections, interns data, hands out function indices, and wraps each
//! body in the shadow-stack prologue and epilogue.
//!
//! [`Module::finish`] alone writes sections, in the order the format fixes.
//! The memory map: a [`STACK_BYTES`] shadow stack growing down from
//! [`STACK_TOP`], then data from [`DATA_BASE`] up, ending below
//! [`STATICS_LIMIT`], then the heap. A frame push below [`ZERO_PAGE`] wraps
//! and traps at its first folded access or its floor probe, instead of
//! walking into the data or the floor. The wrap leaves
//! [`SP`] past the end of memory, which is how a host tells this overflow from
//! another out-of-bounds trap.

mod live;
mod tables;

use crate::debug::{At, Func, Var};
use vyrn_frontend::ast::Type;
use vyrn_frontend::hash::QuickMap;

use crate::paths;
use vyrn_frontend::layout::{array_block, Layout, Leaf, Width};
pub use wasm_encoder::{BlockType, Catch, Instruction, MemArg, ValType};
use wasm_encoder::{
    CodeSection, ConstExpr, CustomSection, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, GlobalSection, GlobalType, ImportSection, MemorySection, MemoryType,
    NameMap, NameSection, TagKind, TagSection, TagType, TypeSection,
};

/// Shadow stack bytes: 126 wasm pages of address space, of which only the
/// pages a recursion touches cost memory. A recursion that outgrows them traps
/// [`vyrn_frontend::trap::STACK_EXHAUSTED`], as one that outgrows the engine's
/// stack does.
pub const STACK_BYTES: u32 = 126 * 65_536;
/// Top of the generated module's shadow stack; it grows down from here to 0.
const STACK_TOP: u32 = STACK_BYTES;
/// First byte of the generated module's data segments; statics grow up from
/// here.
pub const DATA_BASE: u32 = STACK_BYTES;
/// The end of everything a module statically occupies must stay below this
/// address, about 8 MB above [`DATA_BASE`]. The heap begins here in every
/// module, so no heap address depends on the statics: a rebuild that adds a
/// literal moves no heap block, the precondition of a reload that keeps the
/// memory.
pub const STATICS_LIMIT: u32 = 16 * 1024 * 1024;

/// The pages every module's memory starts with: the stack, the statics and the
/// words `std/runtime` keeps at `heapBase()` before its first block, or the first
/// host call that uses its scratch would write past the end of memory. `malloc`
/// grows memory from there.
fn memory_pages(w: Width) -> u32 {
    let words =
        vyrn_frontend::layout::header_size("Heap", w).expect("std/runtime states its words");
    (STATICS_LIMIT + words).div_ceil(65_536)
}

/// clang's frame alignment on wasm32.
const FRAME_ALIGN: u32 = 16;

/// The instructions of an address of one [`Width`]: `i32` or `i64`, whichever the memory
/// takes. An index, a length or a tag is never one of these.
pub trait Address: Copy {
    fn val(self) -> ValType;
    /// The address `n` as memory holds it.
    fn word(self, n: u32) -> Vec<u8>;
    fn konst(self, n: u32) -> Instruction<'static>;
    fn load(self, off: u32) -> Instruction<'static>;
    fn store(self, off: u32) -> Instruction<'static>;
    fn add(self) -> Instruction<'static>;
    fn sub(self) -> Instruction<'static>;
    fn mul(self) -> Instruction<'static>;
    fn div(self) -> Instruction<'static>;
    fn and(self) -> Instruction<'static>;
    fn eq(self) -> Instruction<'static>;
    fn ne(self) -> Instruction<'static>;
    fn lt(self) -> Instruction<'static>;
    fn le(self) -> Instruction<'static>;
    fn ge(self) -> Instruction<'static>;
    fn eqz(self) -> Instruction<'static>;
}

/// The instruction of the width: the first for 32 bits, the second for 64.
macro_rules! by_width {
    ($w:expr, $narrow:expr, $wide:expr) => {
        match $w {
            Width::W32 => $narrow,
            Width::W64 => $wide,
        }
    };
}

impl Address for Width {
    fn val(self) -> ValType {
        by_width!(self, ValType::I32, ValType::I64)
    }
    fn word(self, n: u32) -> Vec<u8> {
        by_width!(
            self,
            n.to_le_bytes().to_vec(),
            u64::from(n).to_le_bytes().to_vec()
        )
    }
    fn konst(self, n: u32) -> Instruction<'static> {
        by_width!(
            self,
            Instruction::I32Const(n as i32),
            Instruction::I64Const(i64::from(n))
        )
    }
    fn load(self, off: u32) -> Instruction<'static> {
        load(Leaf::Ptr(self), off, false)
    }
    fn store(self, off: u32) -> Instruction<'static> {
        store(Leaf::Ptr(self), off)
    }
    fn add(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Add, Instruction::I64Add)
    }
    fn sub(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Sub, Instruction::I64Sub)
    }
    fn mul(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Mul, Instruction::I64Mul)
    }
    fn div(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32DivU, Instruction::I64DivU)
    }
    fn and(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32And, Instruction::I64And)
    }
    fn eq(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Eq, Instruction::I64Eq)
    }
    fn ne(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Ne, Instruction::I64Ne)
    }
    fn lt(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32LtU, Instruction::I64LtU)
    }
    fn le(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32LeU, Instruction::I64LeU)
    }
    fn ge(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32GeU, Instruction::I64GeU)
    }
    fn eqz(self) -> Instruction<'static> {
        by_width!(self, Instruction::I32Eqz, Instruction::I64Eqz)
    }
}

/// An access at a static offset whose alignment hint is `2^align` bytes.
pub fn mem_arg(off: u32, align: u32) -> MemArg {
    MemArg {
        offset: off as u64,
        align,
        memory_index: 0,
    }
}

/// The wasm value type a leaf travels as: wasm has no value narrower than
/// `i32`, so `I1`, `I8`, `I16` and `Ptr` widen to it.
pub fn val_type(l: Leaf) -> ValType {
    match l {
        Leaf::I1 | Leaf::I8 | Leaf::I16 | Leaf::I32 | Leaf::Ptr(Width::W32) => ValType::I32,
        Leaf::I64 | Leaf::Ptr(Width::W64) => ValType::I64,
        Leaf::F32 => ValType::F32,
        Leaf::F64 => ValType::F64,
        Leaf::V128 => ValType::V128,
    }
}

/// The load of a leaf at a static offset, at its natural alignment.
///
/// `I8` is both `Int8` and `UInt8`, so `signed` carries the sign across the
/// load. The other leaves ignore it: their carrier is their width, and a
/// `Bool` is a byte of 0 or 1.
pub fn load(l: Leaf, off: u32, signed: bool) -> Instruction<'static> {
    let m = |align| mem_arg(off, align);
    match l {
        Leaf::I64 | Leaf::Ptr(Width::W64) => Instruction::I64Load(m(3)),
        Leaf::F64 => Instruction::F64Load(m(3)),
        Leaf::F32 => Instruction::F32Load(m(2)),
        Leaf::I32 | Leaf::Ptr(Width::W32) => Instruction::I32Load(m(2)),
        Leaf::I16 if signed => Instruction::I32Load16S(m(1)),
        Leaf::I16 => Instruction::I32Load16U(m(1)),
        Leaf::I8 if signed => Instruction::I32Load8S(m(0)),
        Leaf::I8 | Leaf::I1 => Instruction::I32Load8U(m(0)),
        // `align: 0` understates on purpose, as `@simd_load` does: a frame is
        // only 8-aligned, and an overstated hint is a lie the engine may act on.
        Leaf::V128 => Instruction::V128Load(m(0)),
    }
}

/// The store of a leaf at a static offset. See [`load`] for the `V128` hint.
pub fn store(l: Leaf, off: u32) -> Instruction<'static> {
    let m = |align| mem_arg(off, align);
    match l {
        Leaf::I64 | Leaf::Ptr(Width::W64) => Instruction::I64Store(m(3)),
        Leaf::F64 => Instruction::F64Store(m(3)),
        Leaf::F32 => Instruction::F32Store(m(2)),
        Leaf::I32 | Leaf::Ptr(Width::W32) => Instruction::I32Store(m(2)),
        Leaf::I16 => Instruction::I32Store16(m(1)),
        Leaf::I8 | Leaf::I1 => Instruction::I32Store8(m(0)),
        Leaf::V128 => Instruction::V128Store(m(0)),
    }
}

struct Imported {
    module: String,
    field: String,
    params: Vec<ValType>,
    results: Vec<ValType>,
    /// The custom section [`Module::describe`] adds to, and what it adds.
    about: Option<(&'static str, Vec<u8>)>,
}

/// A defined function; `body` is `None` while a reservation is outstanding.
struct Defined {
    params: Vec<ValType>,
    results: Vec<ValType>,
    body: Option<Frame>,
}

/// The functions a module imports, declared before the module is made.
///
/// Imports take the bottom of the function index space that definitions share,
/// so only this declares one, and [`Module::new`] takes it whole: no import can
/// follow a function.
#[derive(Default)]
pub struct Imports(Vec<Imported>);

impl Imports {
    /// Declares an imported function and returns its index.
    pub fn import(
        &mut self,
        module: &str,
        field: &str,
        params: &[ValType],
        results: &[ValType],
    ) -> u32 {
        self.0.push(Imported {
            module: module.to_string(),
            field: field.to_string(),
            params: params.to_vec(),
            results: results.to_vec(),
            about: None,
        });
        self.0.len() as u32 - 1
    }

    /// Adds `payload` to the custom section `section` if the module keeps the
    /// import at `index`. The section holds the payloads in the imports' order.
    pub fn describe(&mut self, index: u32, section: &'static str, payload: Vec<u8>) {
        self.0[index as usize].about = Some((section, payload));
    }
}

/// Adds the custom section `name` to `wasm`, a finished module.
pub fn add_section(wasm: &mut Vec<u8>, name: &str, payload: &[u8]) {
    use wasm_encoder::Section;
    CustomSection {
        name: name.into(),
        data: payload.into(),
    }
    .append_to(wasm);
}

/// A module under construction.
///
/// Everything stays plain data until [`Module::finish`], because
/// [`Module::sweep`] renumbers calls, which encoded bytes cannot have.
pub struct Module {
    /// The width of an address, and so of [`SP`] and of the memory's index.
    width: Width,
    imports: Vec<Imported>,
    /// In index order. [`Module::reserve_func`] hands out an index whose body
    /// arrives later.
    bodies: Vec<Defined>,
    /// Function exports only; [`Module::finish`] adds the memory export, [`SP_EXPORT`] and
    /// [`Module::export_entry_state`]'s.
    exports: Vec<(String, u32)>,
    sweep: bool,
    /// A function and what needs it ([`Module::only_with`]).
    only_with: Option<(u32, Vec<u32>)>,
    /// The single data segment, packed at [`DATA_BASE`]; `pool_at` deduplicates
    /// identical contents.
    pool: Vec<u8>,
    pool_at: QuickMap<Vec<u8>, u32>,
    /// Every [`Module::data`] entry as `(address, length)`, in increasing
    /// address order. A [`Module::reserve`] is not here: its bytes are zeros.
    spans: Vec<(u32, u32)>,
    /// The end of the last [`Module::reserve`]; the sweep never cuts below it.
    reserved: u32,
    /// Emitted last, in the order added.
    custom: Vec<(String, Vec<u8>)>,
    /// Function names for a `name` section, by index as handed out. Empty
    /// unless the lowering asked for them (`loader::named_build`).
    names: Vec<(u32, String)>,
    /// The nesting word's address, when [`Module::export_entry_state`] asked.
    nesting: Option<u32>,
    /// Whether the module has the [`SITE`] global ([`Module::profile`]).
    site: bool,
    /// Whether every body counts into the call tree ([`Module::count_paths`]).
    paths: bool,
    /// Whether every line counts its runs ([`Module::count_lines`]).
    lines: bool,
    /// Whether every comparison keeps what it compared ([`Module::keep_compared`]).
    compares: bool,
    /// Whether to export where the statics end ([`Module::tell_statics_end`]).
    statics_end: bool,
    /// Whether a long chain of tests becomes a table ([`Module::write_tables`]).
    tables: bool,
    /// Where the statics begin.
    base: u32,
    /// The import the memory is, when it is not the module's own ([`Module::in_memory`]).
    memory: Option<(&'static str, &'static str)>,
}

impl Module {
    /// Returns a module of `imports` with no function, which defines and
    /// exports its own memory.
    pub fn new(imports: Imports, width: Width) -> Self {
        Module {
            width,
            imports: imports.0,
            bodies: Vec::new(),
            exports: Vec::new(),
            sweep: false,
            only_with: None,
            pool: Vec::new(),
            pool_at: QuickMap::default(),
            spans: Vec::new(),
            reserved: DATA_BASE,
            custom: Vec::new(),
            names: Vec::new(),
            nesting: None,
            site: false,
            paths: false,
            lines: false,
            compares: false,
            statics_end: false,
            tables: false,
            base: DATA_BASE,
            memory: None,
        }
    }

    /// Returns a module of `imports` with no function, which runs in the memory it
    /// imports as `from`, with its statics from `base` up.
    pub fn in_memory(
        from: (&'static str, &'static str),
        base: u32,
        imports: Imports,
        width: Width,
    ) -> Self {
        Module {
            base,
            reserved: base,
            memory: Some(from),
            ..Module::new(imports, width)
        }
    }

    /// The width of its addresses.
    pub fn width(&self) -> Width {
        self.width
    }

    /// Adds the mutable global [`SITE`], zero at start, that a profile build sets before each
    /// row it counts.
    pub fn profile(&mut self) {
        self.site = true;
    }

    /// Makes [`Module::finish`] count into the call tree ([`mod@crate::paths`]): each call path's
    /// calls and the operations its function's own body executes, as wasmtime's fuel meter counts
    /// them. Instructions a [`Frame`] marked as the instrument's are left out, so the operations
    /// sum to the count of the module without the instrument.
    pub fn count_paths(&mut self) {
        self.paths = true;
    }

    /// Makes [`Module::finish`] count how often each line runs ([`Frame::line`]), an `i64`
    /// each, in a memory of the module's own that it exports as [`LINES_EXPORT`]. The custom
    /// section [`LINES_SECTION`] says whose they are: a function's name and its lines per row,
    /// tab-separated, the counters in that order. It holds the functions the sweep drops too,
    /// whose lines never run. Not in a module that counts paths, which has the same memory.
    pub fn count_lines(&mut self) {
        self.lines = true;
    }

    /// Makes [`Module::finish`] keep what each comparison of a body compared
    /// ([`Frame::compared`]), behind the counters of [`Module::count_lines`], which it needs.
    /// The custom section [`COMPARED_SECTION`] says whose they are: a function's name and the
    /// kind of each of its comparisons ([`Compared`]) per row, in the order of the memory.
    pub fn keep_compared(&mut self) {
        self.compares = true;
    }

    /// Whether [`Module::keep_compared`] was asked for.
    pub fn keeps_compared(&self) -> bool {
        self.compares
    }

    /// Gives each comparison of each named body its place from byte `next` on, and returns
    /// the end of the last.
    fn place_compared(&mut self, mut next: u32) -> u32 {
        let imports = self.imports.len() as u32;
        let mut rows = Vec::new();
        for (index, name) in &self.names {
            let body = (index.checked_sub(imports)).map(|k| &mut self.bodies[k as usize].body);
            let Some(Some(f)) = body else { continue };
            if f.compared.is_empty() || f.compared_at.is_some() {
                continue;
            }
            f.compared_at = Some(next);
            next += f.compared.iter().map(|c| c.kind.bytes()).sum::<u32>();
            let kinds: Vec<&str> = f.compared.iter().map(|c| c.kind.name()).collect();
            rows.push(format!("{name}\t{}", kinds.join("\t")));
        }
        let rows = rows.join("\n").into_bytes();
        self.custom.push((COMPARED_SECTION.to_string(), rows));
        next
    }

    /// Makes [`Module::finish`] export the address where the statics end, as
    /// [`STATICS_END_EXPORT`]: a test host puts back what lies below it between two runs.
    pub fn tell_statics_end(&mut self) {
        self.statics_end = true;
    }

    /// Makes [`Module::finish`] write a chain of tests of one value as a jump through a table
    /// ([`mod@tables`]).
    pub fn write_tables(&mut self) {
        self.tables = true;
    }

    /// Whether [`Module::count_lines`] was asked for.
    pub fn counts_lines(&self) -> bool {
        self.lines
    }

    /// Gives each line of each named body its counter, and returns how many there are.
    fn place_lines(&mut self) -> u32 {
        let imports = self.imports.len() as u32;
        let (mut rows, mut next) = (Vec::new(), 0);
        for (index, name) in &self.names {
            let body = (index.checked_sub(imports)).map(|k| &mut self.bodies[k as usize].body);
            let Some(Some(f)) = body else { continue };
            if f.lines.is_empty() || f.counters.is_some() {
                continue;
            }
            f.counters = Some(next);
            next += f.lines.len() as u32;
            let lines: Vec<String> = f.lines.iter().map(|(_, l)| l.to_string()).collect();
            rows.push(format!("{name}\t{}", lines.join("\t")));
        }
        let rows = rows.join("\n").into_bytes();
        self.custom.push((LINES_SECTION.to_string(), rows));
        next
    }

    /// Exports the address `nesting` of the region nesting word as
    /// [`NESTING_EXPORT`]. A trap abandons the guest's frames and regions
    /// without giving them back, so a host that calls this module again after a
    /// trap restores [`SP_EXPORT`] and the word to what it read before the call.
    pub fn export_entry_state(&mut self, nesting: u32) {
        self.nesting = Some(nesting);
    }

    /// Adds a custom section, emitted after every defined section.
    pub fn custom(&mut self, name: &str, payload: Vec<u8>) {
        self.custom.push((name.to_string(), payload));
    }

    /// Makes [`Module::finish`] keep only the functions, imports and data an
    /// export can reach over the emitted calls, and renumber. Call it after the
    /// last [`Module::fill`].
    pub fn sweep(&mut self) {
        self.sweep = true;
    }

    /// Has the sweep blank each call of `func`, which takes and returns nothing, from a module
    /// that reaches none of `needs`.
    pub fn only_with(&mut self, func: u32, needs: Vec<u32>) {
        self.only_with = Some((func, needs));
    }

    /// Whether the function at `index`, no import, has its body.
    pub fn is_filled(&self, index: u32) -> bool {
        self.bodies[(index - self.n_imports()) as usize]
            .body
            .is_some()
    }

    /// Places `bytes` in the data segment at an `align`-aligned address and
    /// returns it. Identical contents at a compatible alignment share one.
    pub fn data(&mut self, bytes: &[u8], align: u32) -> u32 {
        debug_assert!(align.is_power_of_two());
        if let Some(&at) = self.pool_at.get(bytes) {
            if at % align == 0 {
                return at;
            }
        }
        let at = self.base + round_up(self.pool.len() as u32, align);
        self.pool.resize((at - self.base) as usize, 0);
        self.pool.extend_from_slice(bytes);
        self.pool_at.insert(bytes.to_vec(), at);
        self.spans.push((at, bytes.len() as u32));
        at
    }

    /// Reserves `size` zero bytes at an `align`-aligned address and returns it.
    /// Unlike [`Module::data`], every reservation is its own address, because
    /// module state lives here.
    pub fn reserve(&mut self, size: u32, align: u32) -> u32 {
        debug_assert!(align.is_power_of_two());
        let at = self.base + round_up(self.pool.len() as u32, align);
        self.pool.resize((at - self.base + size) as usize, 0);
        self.reserved = at + size;
        at
    }

    /// Returns the first address past everything this module statically
    /// occupies.
    pub fn data_end(&self) -> u32 {
        self.base + self.pool.len() as u32
    }

    /// Defines a function built by `build` and returns its index.
    ///
    /// `frame` is the bytes reserved at the bottom of its shadow-stack frame;
    /// [`Frame::alloc`] grows the rest while the body is built, so the prologue
    /// is written after the body. Local indices are the parameters, then
    /// [`Frame::base`] (taken even for an empty frame), then `locals`, then
    /// each [`Frame::local`].
    pub fn func(
        &mut self,
        params: &[ValType],
        results: &[ValType],
        locals: &[ValType],
        frame: u32,
        build: impl FnOnce(&mut Frame),
    ) -> u32 {
        let mut f = Frame::new(self.width, params, results, locals, frame);
        build(&mut f);
        self.add(f)
    }

    /// Defines a function from a built body and returns its index. Use it
    /// instead of [`Module::func`] when the body needs the module while it is
    /// built.
    pub fn add(&mut self, f: Frame) -> u32 {
        self.bodies.push(Defined {
            params: f.params.clone(),
            results: f.results.clone(),
            body: Some(f),
        });
        self.next_func() - 1
    }

    /// Reserves a function index whose body [`Module::fill`] supplies later.
    /// A stored-closure dispatcher needs one: it is called mid-walk, but its body is
    /// complete only after the last body is walked.
    pub fn reserve_func(
        &mut self,
        params: impl Into<Vec<ValType>>,
        results: impl Into<Vec<ValType>>,
    ) -> u32 {
        self.bodies.push(Defined {
            params: params.into(),
            results: results.into(),
            body: None,
        });
        self.next_func() - 1
    }

    /// Supplies the body of a function [`Module::reserve_func`] handed out.
    ///
    /// # Errors
    ///
    /// If `f` was built for another signature; the engine would refuse the
    /// module far from here (#444).
    ///
    /// # Panics
    ///
    /// If `index` was already filled.
    pub fn fill(&mut self, index: u32, f: Frame) -> Result<(), String> {
        let i = (index - self.n_imports()) as usize;
        let d = &mut self.bodies[i];
        if (&d.params, &d.results) != (&f.params, &f.results) {
            return Err(format!(
                "internal error: function {index} was reserved as {:?} -> {:?} and filled \
                 with a body built for {:?} -> {:?}",
                d.params, d.results, f.params, f.results
            ));
        }
        assert!(d.body.is_none(), "function {index} filled twice");
        assert!(
            f.holes.is_empty(),
            "function {index} filled with a hole left"
        );
        d.body = Some(f);
        Ok(())
    }

    /// Returns the number of imports, the index the first defined function
    /// gets.
    fn n_imports(&self) -> u32 {
        self.imports.len() as u32
    }

    /// Returns the index the next defined function gets.
    fn next_func(&self) -> u32 {
        self.n_imports() + self.bodies.len() as u32
    }

    /// Exports function `func` under `name`, which makes it a sweep root.
    pub fn export(&mut self, name: &str, func: u32) -> &mut Self {
        self.exports.push((name.to_string(), func));
        self
    }

    /// Names each exported function that has no name by its export.
    pub fn name_exports(&mut self) {
        for (name, func) in &self.exports {
            if !self.names.iter().any(|n| n.0 == *func) {
                self.names.push((*func, name.clone()));
            }
        }
    }

    /// Which functions an export reaches over the emitted calls, by index.
    fn reachable(&self) -> Vec<bool> {
        let n_imports = self.n_imports();
        let mut keep = vec![false; self.next_func() as usize];
        let mut work: Vec<u32> = self.exports.iter().map(|&(_, i)| i).collect();
        while let Some(i) = work.pop() {
            if std::mem::replace(&mut keep[i as usize], true) || i < n_imports {
                continue;
            }
            let d = &self.bodies[(i - n_imports) as usize];
            let body = d
                .body
                .as_ref()
                .unwrap_or_else(|| panic!("function {i} is reachable and was never filled"));
            for ins in &body.body {
                match ins {
                    Instruction::Call(c) => work.push(*c),
                    // The backend emits no function reference (a `fn` value is a
                    // tag and a direct call). One would hide an edge from the sweep.
                    Instruction::CallIndirect { .. }
                    | Instruction::ReturnCall(_)
                    | Instruction::ReturnCallIndirect { .. }
                    | Instruction::RefFunc(_) => {
                        panic!(
                            "sweep cannot see through {ins:?}: a function index that is not a `call`"
                        )
                    }
                    _ => {}
                }
            }
        }
        keep
    }

    /// Lets threads run functions in the program's own memory ([`Frame::room_of`]): each trap
    /// goes through a function of `halts`, `(trap, its stand-in)`, and a function that names an
    /// address of `apart` keeps to one thread.
    pub fn share(&mut self, halts: Vec<(u32, u32)>, apart: Vec<u32>) {
        let first = self.n_imports();
        for (i, d) in self.bodies.iter_mut().enumerate() {
            let i = first + i as u32;
            if let Some(f) = (d.body.as_mut()).filter(|_| !halts.iter().any(|h| h.1 == i)) {
                f.remap_calls(|c| halts.iter().find(|h| h.0 == c).map_or(c, |h| h.1));
            }
        }
        let halts: Vec<u32> = halts.into_iter().map(|h| h.1).collect();
        let mut known = QuickMap::default();
        for i in 0..self.bodies.len() {
            let Some(f) = &self.bodies[i].body else {
                continue;
            };
            let rooms: Vec<(usize, i32)> = (f.rooms.iter())
                .map(|&(at, func)| (at, self.room(func, &halts, &apart, &mut known)))
                .map(|(at, room)| {
                    (
                        at,
                        room.map_or(0, |(bytes, traps)| {
                            round_up(bytes.max(1), 16) as i32 | i32::from(traps)
                        }),
                    )
                })
                .collect();
            let f = self.bodies[i].body.as_mut().expect("the body just read");
            for (at, room) in rooms {
                f.body[at] = Instruction::I32Const(room);
            }
        }
    }

    /// The most shadow stack `func` takes and whether it may trap. `None` where it may reach the
    /// host, the heap, an address of `apart` or itself: threads would meet there, or its stack
    /// has no bound.
    fn room(
        &self,
        func: u32,
        halts: &[u32],
        apart: &[u32],
        known: &mut QuickMap<u32, Option<(u32, bool)>>,
    ) -> Option<(u32, bool)> {
        /// More than a trap's own functions take.
        const HALT: u32 = 1024;
        if halts.contains(&func) {
            return Some((HALT, true));
        }
        if let Some(room) = known.get(&func) {
            return *room;
        }
        // Met again before it is known, it calls itself.
        known.insert(func, None);
        let f = (func.checked_sub(self.n_imports()))
            .and_then(|i| self.bodies[i as usize].body.as_ref())
            .filter(|f| !f.heap)?;
        let (wide, mut below, mut traps) = (self.width == Width::W64, 0, false);
        let held = |at: u32| {
            apart.contains(&at) || (STATICS_LIMIT..STATICS_LIMIT + (1 << 16)).contains(&at)
        };
        for ins in &f.body {
            match ins {
                Instruction::Call(c) => {
                    let (bytes, may) = self.room(*c, halts, apart, known)?;
                    below = bytes.max(below);
                    traps |= may;
                }
                Instruction::I32Const(at) if held(*at as u32) => return None,
                Instruction::I64Const(at) if wide && u32::try_from(*at).is_ok_and(held) => {
                    return None;
                }
                Instruction::MemoryGrow(_) => return None,
                _ => {}
            }
        }
        let room = Some((f.bytes().checked_add(below)?, traps));
        known.insert(func, room);
        room
    }

    /// Records the name of the function at `index` for the `name` section.
    pub fn name(&mut self, index: u32, name: &str) {
        self.names.push((index, name.to_string()));
    }

    /// Drops what no export reaches and renumbers the survivors in their old
    /// order. Calls, exports and names are the only places a function index
    /// appears; `reachable` panics on any other.
    fn prune(&mut self) {
        let mut keep = self.reachable();
        if let Some((func, needs)) = self.only_with.take() {
            if keep[func as usize] && !needs.iter().any(|&n| keep[n as usize]) {
                for f in self.bodies.iter_mut().filter_map(|d| d.body.as_mut()) {
                    // A `nop`, because a frame names its instructions by position.
                    for i in &mut f.body {
                        if matches!(i, Instruction::Call(c) if *c == func) {
                            *i = Instruction::Nop;
                        }
                    }
                }
                keep = self.reachable();
            }
        }
        let n_imports = self.n_imports() as usize;
        let mut map = vec![u32::MAX; keep.len()];
        let mut next = 0u32;
        for (i, &k) in keep.iter().enumerate() {
            if k {
                map[i] = next;
                next += 1;
            }
        }
        let mut i = 0;
        self.imports.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        let mut i = n_imports;
        self.bodies.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        for d in &mut self.bodies {
            d.body.as_mut().expect("a reachable body").remap_calls(|c| {
                debug_assert_ne!(
                    map[c as usize],
                    u32::MAX,
                    "a surviving call to a pruned function"
                );
                map[c as usize]
            });
        }
        for (_, i) in &mut self.exports {
            *i = map[*i as usize];
        }
        self.names.retain_mut(|(i, _)| {
            *i = map[*i as usize];
            *i != u32::MAX
        });
        self.sweep_pool();
    }

    /// Zeroes every pool entry no surviving body reaches, then ends the pool at
    /// the last live entry or reservation. Addresses do not move, so a dead
    /// entry below that end keeps its address space and costs no module byte.
    ///
    /// An entry is live when a surviving body pushes an address inside it, or a
    /// live entry holds one: the trap table is addresses, and only its bytes
    /// name its rows. The test is containment, not equality, because `intern`
    /// hands out `at + LIT` and a folded offset lands inside too. A constant
    /// that only looks like an address keeps an entry, which costs bytes and
    /// never behaviour.
    fn sweep_pool(&mut self) {
        let spans = &self.spans;
        // Spans ascend and never overlap. Most windows of the pool read as a
        // word outside every span, and skip the search.
        let (start, end) = match (spans.first(), spans.last()) {
            (Some(&(first, _)), Some(&(at, len))) => (first, at + len),
            _ => (0, 0),
        };
        let find = |x: u32| -> Option<usize> {
            if !(start..end).contains(&x) {
                return None;
            }
            let i = spans.partition_point(|&(at, _)| at <= x).checked_sub(1)?;
            let (at, len) = spans[i];
            (x - at < len).then_some(i)
        };
        let mut live = vec![false; spans.len()];
        let mut work: Vec<usize> = Vec::new();
        let mark = |i: usize, live: &mut Vec<bool>, work: &mut Vec<usize>| {
            if !live[i] {
                live[i] = true;
                work.push(i);
            }
        };
        for d in &self.bodies {
            for ins in &d.body.as_ref().expect("a surviving body").body {
                // A `memarg` offset is a field offset, never a whole address.
                let c = match ins {
                    Instruction::I32Const(c) => *c as u32,
                    Instruction::I64Const(c) => *c as u32,
                    _ => continue,
                };
                if let Some(i) = find(c) {
                    mark(i, &mut live, &mut work);
                }
            }
        }
        while let Some(i) = work.pop() {
            let (at, len) = self.spans[i];
            let lo = (at - self.base) as usize;
            let bytes = &self.pool[lo..lo + len as usize];
            // Unaligned: an entry's alignment says nothing about where a table
            // inside it puts its words.
            for w in bytes.windows(4) {
                let x = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
                if let Some(j) = find(x) {
                    mark(j, &mut live, &mut work);
                }
            }
        }
        let mut end = self.reserved;
        for (i, &(at, len)) in self.spans.iter().enumerate() {
            if live[i] {
                end = end.max(at + len);
            } else {
                let lo = (at - self.base) as usize;
                self.pool[lo..lo + len as usize].fill(0);
            }
        }
        self.pool.truncate((end - self.base) as usize);
    }

    /// Returns the module's bytes, sections in the order the format fixes. No
    /// other function emits a section.
    ///
    /// # Errors
    ///
    /// If the statics pass [`STATICS_LIMIT`], or two exports share a name
    /// (`memory` included).
    ///
    /// # Panics
    ///
    /// If a kept reservation was never filled.
    pub fn finish(self) -> Result<Vec<u8>, String> {
        Ok(self.finish_debug()?.0)
    }

    /// [`Module::finish`], with what each body [`Frame::debug`] asked for says to a
    /// debugger.
    pub fn finish_debug(mut self) -> Result<(Vec<u8>, Vec<Func>), String> {
        let counted = self.lines.then(|| {
            let end = 8 * self.place_lines();
            match self.compares {
                true => self.place_compared(end),
                false => end,
            }
        });
        if self.sweep {
            self.prune();
        }
        for i in &mut self.imports {
            let Some((name, payload)) = i.about.take() else {
                continue;
            };
            match self.custom.iter_mut().find(|(n, _)| n == name) {
                Some((_, all)) => all.extend(payload),
                None => self.custom.push((name.to_string(), payload)),
            }
        }
        if self.data_end() > STATICS_LIMIT {
            let base = self.base;
            let room = STATICS_LIMIT.saturating_sub(base);
            return Err(format!(
                "this module's statics need {} bytes, {} of {room}\n  \
                 note: the data segments begin at {base}, where the shadow stack ends, and \
                 must end below {STATICS_LIMIT}, where the heap begins\n  \
                 note: the size is the sum of every string literal, regex table and \
                 module-state binding in the program AND in everything it imports; a large \
                 catalogue belongs in a file the program reads at run time, not in the module",
                self.data_end() - self.base,
                crate::STATICS_LIMIT_NEEDLE,
            ));
        }

        // A region with an `else` catches what `fullRegion` throws. With none in the module
        // nothing throws, so the module needs no exceptions of its host.
        let bodies = || self.bodies.iter().filter_map(|d| d.body.as_ref());
        let catches =
            bodies().any(|f| (f.body.iter()).any(|i| matches!(i, Instruction::TryTable(..))));
        if !catches {
            for f in self.bodies.iter_mut().filter_map(|d| d.body.as_mut()) {
                for i in f
                    .body
                    .iter_mut()
                    .filter(|i| matches!(i, Instruction::Throw(_)))
                {
                    *i = Instruction::Unreachable;
                }
            }
        }

        // Types are interned after the sweep, so a pruned function's signature
        // costs nothing.
        let mut types = TypeSection::new();
        let mut type_ids: QuickMap<(Vec<ValType>, Vec<ValType>), u32> = QuickMap::default();
        let mut ty = |params: &[ValType], results: &[ValType]| -> u32 {
            let key = (params.to_vec(), results.to_vec());
            if let Some(&i) = type_ids.get(&key) {
                return i;
            }
            let i = types.len();
            types
                .ty()
                .function(params.iter().copied(), results.iter().copied());
            type_ids.insert(key, i);
            i
        };
        let mut imports = ImportSection::new();
        for i in &self.imports {
            let t = ty(&i.params, &i.results);
            imports.import(&i.module, &i.field, EntityType::Function(t));
        }
        let mut funcs = FunctionSection::new();
        for d in &self.bodies {
            funcs.function(ty(&d.params, &d.results));
        }
        let enter = self.next_func();
        if self.paths {
            funcs.function(ty(&[ValType::I32], &[ValType::I32]));
        }
        let mut tags = TagSection::new();
        if catches {
            tags.tag(TagType {
                kind: TagKind::Exception,
                func_type_idx: ty(&[self.width.val()], &[]),
            });
        }
        drop(ty);

        // Export names are one namespace across kinds, and nothing downstream
        // validates the bytes, so a duplicate is refused here.
        let mut seen: vyrn_frontend::hash::QuickSet<&str> =
            vyrn_frontend::hash::QuickSet::default();
        let state = match self.nesting {
            Some(_) => &[SP_EXPORT, NESTING_EXPORT][..],
            None => &[SP_EXPORT],
        };
        for name in self
            .exports
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(state.iter().copied())
        {
            if !seen.insert(name) {
                return Err(format!(
                    "duplicate export `{name}`\n  \
                     note: `_start`, `__vyrn_malloc`, `__vyrn_free`, `{STOP_EXPORT}`, \
                     `{SP_EXPORT}` and `{NESTING_EXPORT}` are taken by the runtime; rename the \
                     function"
                ));
            }
        }
        if !seen.insert("memory") {
            return Err(
                "`export extern fn memory` collides with this module's own memory export\n  \
                 note: export names are one namespace across kinds; rename the function"
                    .to_string(),
            );
        }

        let mut exports = ExportSection::new();
        for (name, i) in &self.exports {
            exports.export(name, ExportKind::Func, *i);
        }

        let mem = MemoryType {
            minimum: u64::from(memory_pages(self.width)),
            maximum: None,
            memory64: self.width == Width::W64,
            shared: false,
            page_size_log2: None,
        };
        // The counters' memory is the instrument's own, small at every width.
        let counters = |minimum| MemoryType {
            minimum,
            memory64: false,
            ..mem
        };
        let mut memories = MemorySection::new();
        match self.memory {
            Some((module, field)) => {
                imports.import(module, field, mem);
            }
            None => {
                memories.memory(mem);
            }
        }
        if self.paths {
            memories.memory(counters(1));
        }
        if let Some(n) = counted {
            let minimum = u64::from(n).div_ceil(0x10000);
            memories.memory(counters(minimum));
            exports.export(LINES_EXPORT, ExportKind::Memory, paths::MEMORY);
        }
        // A WASI host reads every iovec out of this export.
        exports.export("memory", ExportKind::Memory, 0);
        exports.export(SP_EXPORT, ExportKind::Global, SP);

        let at = |n: u32| match self.width {
            Width::W32 => ConstExpr::i32_const(n as i32),
            Width::W64 => ConstExpr::i64_const(i64::from(n)),
        };
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: self.width.val(),
                mutable: true,
                shared: false,
            },
            &at(STACK_TOP - ZERO_PAGE),
        );
        let path = SITE + u32::from(self.site);
        let counters = [0].iter().filter(|_| self.site);
        let counters = counters.chain(paths::GLOBALS.iter().filter(|_| self.paths));
        let nesting = SITE + counters.clone().count() as u32;
        for init in counters {
            globals.global(
                GlobalType {
                    val_type: ValType::I32,
                    mutable: true,
                    shared: false,
                },
                &ConstExpr::i32_const(*init),
            );
        }
        if self.paths {
            exports.export(paths::MEMORY_EXPORT, ExportKind::Memory, paths::MEMORY);
            exports.export(paths::PATH_EXPORT, ExportKind::Global, path);
        }
        if let Some(word) = self.nesting {
            globals.global(
                GlobalType {
                    val_type: self.width.val(),
                    mutable: false,
                    shared: false,
                },
                &at(word),
            );
            exports.export(NESTING_EXPORT, ExportKind::Global, nesting);
        }
        if self.statics_end {
            exports.export(STATICS_END_EXPORT, ExportKind::Global, globals.len());
            globals.global(
                GlobalType {
                    val_type: self.width.val(),
                    mutable: false,
                    shared: false,
                },
                &at(self.data_end()),
            );
        }

        // Runs of zeros are not written, because wasm memory arrives zeroed. A
        // segment costs about nine bytes, so only a wider gap splits one.
        const GAP: usize = 16;
        let mut data = DataSection::new();
        let mut i = 0;
        while i < self.pool.len() {
            if self.pool[i] == 0 {
                i += 1;
                continue;
            }
            let start = i;
            let mut end = i + 1;
            let mut j = end;
            while j < self.pool.len() {
                if self.pool[j] != 0 {
                    end = j + 1;
                } else if j - end >= GAP {
                    break;
                }
                j += 1;
            }
            data.active(
                0,
                &at(self.base + start as u32),
                self.pool[start..end].iter().copied(),
            );
            i = end;
        }

        let first = self.imports.len() as u32;
        let mut code = CodeSection::new();
        let mut lines: Vec<String> = Vec::new();
        let mut debug: Vec<Func> = Vec::new();
        for (i, d) in self.bodies.into_iter().enumerate() {
            let mut body = d
                .body
                .unwrap_or_else(|| panic!("function {i} was reserved and never filled"));
            if self.tables {
                tables::write(&mut body);
            }
            let counter = self.paths.then_some(Counter {
                path,
                enter,
                func: first + i as u32,
            });
            let (body, marks, about) = encode(body, counter);
            debug.extend(about.map(|f| Func {
                index: first + i as u32,
                lines: marks.clone(),
                ..*f
            }));
            code.function(&body);
            if !marks.is_empty() {
                let marks: Vec<String> = marks.iter().map(|(at, l)| format!("{at} {l}")).collect();
                lines.push(format!("{}\t{}", first + i as u32, marks.join("\t")));
            }
        }
        if self.paths {
            code.function(&paths::enter(path));
        }
        if !self.names.is_empty() && !self.paths {
            (self.custom).push(("vyrn:lines".to_string(), lines.join("\n").into_bytes()));
        }

        let mut m = wasm_encoder::Module::new();
        m.section(&types);
        if !imports.is_empty() {
            m.section(&imports);
        }
        m.section(&funcs);
        if !memories.is_empty() {
            m.section(&memories);
        }
        if catches {
            m.section(&tags);
        }
        m.section(&globals);
        m.section(&exports);
        m.section(&code);
        if !data.is_empty() {
            m.section(&data);
        }
        if !self.names.is_empty() {
            let mut fns = NameMap::new();
            self.names.sort_by_key(|(i, _)| *i);
            for (i, n) in &self.names {
                fns.append(*i, n);
            }
            let mut names = NameSection::new();
            names.functions(&fns);
            m.section(&names);
        }
        for (name, payload) in &self.custom {
            m.section(&CustomSection {
                name: name.as_str().into(),
                data: payload.as_slice().into(),
            });
        }
        Ok((m.finish(), debug))
    }
}

/// What a body needs to count itself, when the module counts paths ([`Module::count_paths`]).
#[derive(Clone, Copy)]
struct Counter {
    /// The global that holds the current path's record.
    path: u32,
    /// The index of [`paths::enter`].
    enter: u32,
    /// The body's own function index.
    func: u32,
}

/// The wasmtime fuel meter's charge for `i`: one operation, except these.
fn fuel(i: &Instruction) -> u64 {
    use Instruction as I;
    u64::from(!matches!(
        i,
        I::Nop | I::Drop | I::Block(_) | I::Loop(_) | I::Unreachable | I::Return | I::Else | I::End
    ))
}

/// What the control stack of [`count`] keeps of an open block.
struct Open {
    /// Whether a `throw` lands at the block's end.
    caught: bool,
    /// Whether the code was reachable where the block began.
    outer: bool,
    /// Whether a live branch targets the block's end.
    branched: bool,
    /// For an `if`: whether the `then` arm reached its `else`, and whether there is one.
    then: bool,
    has_else: bool,
    is_if: bool,
    is_loop: bool,
}

/// Rewrites `f`'s body to count itself: on entry it enters its path's record, which it makes
/// current again after each call, and, before each instruction that
/// leaves a straight run, the run's operations at the fuel meter's prices, prologue and
/// epilogue included. A `memory.copy` or `memory.fill` also costs one operation per byte, which
/// the rewrite adds from the length on the stack. A `memory.grow` that succeeds costs one per
/// page it asked for. The meter also charges a failed request of a constant 128 pages or
/// fewer, but the emitter never asks for a constant number of pages. The rewrite flushes where wasmtime does, so a
/// trap loses the same operations. Unreachable code costs nothing: a block's end is live only if its body falls
/// through or a live branch targets it.
fn count(f: &mut Frame, c: Counter) -> Vec<Instruction<'static>> {
    use Instruction as I;
    let w = f.width;
    let (record, len, grown) = (f.local(ValType::I32), f.local(w.val()), f.local(w.val()));
    let bytes = |l: u32| {
        let widen = (w == Width::W32).then_some(I::I64ExtendI32U);
        std::iter::once(I::LocalGet(l)).chain(widen)
    };
    let bump = |amount: &[Instruction<'static>], out: &mut Vec<Instruction<'static>>| {
        paths::bump(record, paths::OPERATIONS, amount, out)
    };
    let body = std::mem::take(&mut f.body);
    let mut out = Vec::with_capacity(body.len() * 2);
    let quiet = |i: usize| f.instrument_all || f.instrument.iter().any(|r| r.0 <= i && i < r.1);
    if !f.instrument_all {
        out.extend([
            I::I32Const(paths::id(c.func)),
            I::Call(c.enter),
            I::LocalSet(record),
        ]);
    }
    // A heap frame has no shadow-stack prologue or epilogue to price.
    let framed = f.bytes() != 0 && !f.heap;
    let push = 5 + f.probe().iter().map(fuel).sum::<u64>();
    let (mut pending, mut live) = (1 + push * u64::from(framed), true);
    let mut open: Vec<Open> = Vec::new();
    for (k, ins) in body.into_iter().enumerate() {
        if quiet(k) {
            // The callee counts under the scratch record. A hook's body runs there already.
            match ins {
                I::Call(_) if !f.instrument_all => paths::aside(record, c.path, ins, &mut out),
                _ => out.push(ins),
            }
            continue;
        }
        if live {
            pending += fuel(&ins);
            if matches!(
                ins,
                I::Call(_)
                    | I::Return
                    | I::Unreachable
                    | I::Br(_)
                    | I::BrIf(_)
                    | I::BrTable(..)
                    | I::If(_)
                    | I::Loop(_)
                    | I::TryTable(..)
                    | I::Throw(_)
                    | I::Else
                    | I::End
            ) {
                if pending > 0 {
                    let n = std::mem::take(&mut pending);
                    bump(&[I::I64Const(n as i64)], &mut out);
                }
            }
            if let I::MemoryGrow(_) = ins {
                out.extend([I::LocalTee(len), ins, I::LocalTee(grown)]);
                let failed = match w {
                    Width::W32 => I::I32Const(-1),
                    Width::W64 => I::I64Const(-1),
                };
                let mut pages = vec![I::LocalGet(len), w.konst(0), I::LocalGet(grown)];
                pages.extend([failed, w.ne(), I::Select]);
                pages.extend((w == Width::W32).then_some(I::I64ExtendI32U));
                bump(&pages, &mut out);
                continue;
            }
            if matches!(ins, I::MemoryCopy { .. } | I::MemoryFill(_)) {
                out.push(I::LocalTee(len));
                bump(&bytes(len).collect::<Vec<_>>(), &mut out);
            }
        }
        let branch = |n: u32, live: bool, open: &mut Vec<Open>| {
            let at = open.len().checked_sub(1 + n as usize);
            if let (true, Some(at)) = (live, at) {
                open[at].branched = true;
            }
        };
        let mut landed = false;
        match &ins {
            I::Block(_) | I::Loop(_) | I::If(_) | I::TryTable(..) => open.push(Open {
                caught: false,
                outer: live,
                branched: false,
                then: false,
                has_else: false,
                is_if: matches!(ins, I::If(_)),
                is_loop: matches!(ins, I::Loop(_)),
            }),
            I::Else => {
                let o = open.last_mut().expect("an `else` closes an `if`");
                (o.then, o.has_else) = (live, true);
                live = o.outer;
            }
            I::End => {
                let o = open.pop().expect("the body's own end is not in the body");
                landed = o.caught;
                live = o.outer
                    && match (o.is_if, o.is_loop) {
                        (true, _) if !o.has_else => true,
                        (true, _) => o.then || live || o.branched,
                        (_, true) => live,
                        _ => live || o.branched,
                    };
            }
            I::Br(n) => {
                branch(*n, live, &mut open);
                live = false;
            }
            I::BrIf(n) => branch(*n, live, &mut open),
            I::BrTable(targets, default) => {
                for n in targets.iter().chain([default]) {
                    branch(*n, live, &mut open);
                }
                live = false;
            }
            I::Return | I::Unreachable | I::Throw(_) => live = false,
            _ => {}
        }
        // A `throw` comes out of a call.
        if let I::TryTable(_, catches) = &ins {
            for c in catches.iter() {
                if let Catch::One { label, .. } = c {
                    let at = open.len() - 2 - *label as usize;
                    (open[at].branched, open[at].caught) = (live, true);
                }
            }
        }
        let called = matches!(ins, I::Call(_)) || landed;
        out.push(ins);
        if called {
            out.extend([I::LocalGet(record), I::GlobalSet(c.path)]);
        }
    }
    debug_assert!(open.is_empty(), "a block was left open");
    if live && !f.instrument_all {
        pending += 4 * u64::from(framed);
        if pending > 0 {
            bump(&[I::I64Const(pending as i64)], &mut out);
        }
    }
    out
}

/// One finished body, with the shadow-stack prologue and epilogue around it. `counter` rewrites
/// the body to count itself; a body that does not returns where each of its lines begins
/// ([`Frame::line`]).
fn encode(
    mut f: Frame,
    counter: Option<Counter>,
) -> (Function, Vec<(usize, u32)>, Option<Box<Func>>) {
    let mut debug = f.debug.take();
    let mut marks = std::mem::take(&mut f.lines);
    if counter.is_some() {
        marks.clear();
    }
    let body = match counter {
        Some(c) => count(&mut f, c),
        None => std::mem::take(&mut f.body),
    };
    let w = f.width;
    let mut decl = vec![w.val()]; // the frame base
    decl.extend(f.locals.iter().copied());
    let mut out = Function::new_with_locals_types(decl);
    let frame = f.bytes();
    // Claim the frame. Subtracting past 0 wraps the base, and a load or store
    // that folds its slot's offset then traps: wasm adds a memarg offset without
    // wrapping. A slot's address is an `i32.add`, which wraps, so a base in
    // `[-ZERO_PAGE, 0)` would hand out addresses in the floor. A frame that
    // takes one ([`Frame::slot`]) probes its lowest slot with a folded load,
    // which traps on any wrapped base with `SP` already past memory, the
    // overflow both hosts word (`wasmrun::settle`, `web/wasi-min.js`).
    if frame != 0 && !f.heap {
        out.instruction(&Instruction::GlobalGet(SP))
            .instruction(&w.konst(frame))
            .instruction(&w.sub())
            .instruction(&Instruction::LocalTee(f.base))
            .instruction(&Instruction::GlobalSet(SP));
        for i in f.probe() {
            out.instruction(&i);
        }
    }
    let mut next = 0;
    let mut compared = std::mem::take(&mut f.compared).into_iter().peekable();
    let mut offsets = Vec::new();
    for (k, i) in body.iter().enumerate() {
        if debug.is_some() {
            offsets.push(out.byte_len());
        }
        while next < marks.len() && marks[next].0 == k {
            marks[next].0 = out.byte_len();
            if let Some(first) = f.counters {
                let at = MemArg {
                    memory_index: paths::MEMORY,
                    ..mem_arg(8 * (first + next as u32), 3)
                };
                out.instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I32Const(0))
                    .instruction(&Instruction::I64Load(at))
                    .instruction(&Instruction::I64Const(1))
                    .instruction(&Instruction::I64Add)
                    .instruction(&Instruction::I64Store(at));
            }
            next += 1;
        }
        while let Some(c) = compared.next_if(|c| c.at == k) {
            if let Some(to) = &mut f.compared_at {
                c.keep(w, *to).iter().for_each(|i| _ = out.instruction(i));
                *to += c.kind.bytes();
            }
        }
        out.instruction(i);
    }
    marks.truncate(next);
    if let Some(f) = &mut debug {
        let end = out.byte_len();
        let at = |k: usize| offsets.get(k).copied().unwrap_or(end);
        f.vars.sort_by_key(|v| v.first);
        for v in &mut f.vars {
            (v.from, v.to) = (at(v.from), at(v.to));
        }
    }
    // Base plus frame is the value the prologue found.
    if frame != 0 && !f.heap {
        out.instruction(&Instruction::LocalGet(f.base))
            .instruction(&w.konst(frame))
            .instruction(&w.add())
            .instruction(&Instruction::GlobalSet(SP));
    }
    out.instruction(&Instruction::End);
    (out, marks, debug)
}

/// The stack's floor: the bytes from address 0 that stay zero, which an `Array`
/// of address 0 reads as its empty header (`layout::array_block`). [`SP`] holds
/// the address this many bytes below the lowest byte in use, and a frame's
/// slots start this far past its base. So a frame that would reach below the
/// floor wraps its base past 0. An access that folds its slot's offset then
/// traps by itself; a frame that also takes a slot's address, which wraps,
/// probes the floor at its push ([`encode`]).
pub const ZERO_PAGE: u32 = 16;

/// The global index of the module's `__stack_pointer`.
pub const SP: u32 = 0;

/// The export name of [`SP`], which every module exports: a host reads it to
/// tell a shadow-stack overflow, and restores it after a trap.
pub const SP_EXPORT: &str = "__stack_pointer";

/// The export name of the address [`Module::tell_statics_end`] tells.
pub const STATICS_END_EXPORT: &str = "__vyrn_statics_end";

/// The export name of the memory [`Module::count_lines`] counts in.
pub const LINES_EXPORT: &str = "__vyrn_line_counts";

/// The custom section that names the comparisons of [`Module::keep_compared`].
pub const COMPARED_SECTION: &str = "vyrn:compared";

/// What a comparison compares. Its place in the memory of [`LINES_EXPORT`] starts with two
/// `i64`, how often it ran and how many pairs it kept, and a ring of the last pairs follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    /// Integers, each as the `i64` of its value. Equal ones are not kept.
    Int { signed: bool },
    /// Floats, each as the bits of its `Float64`. Equal bits are not kept.
    Float,
    /// Texts, each by its address: its length, and its first [`Compared::TEXT`] bytes.
    Text,
    /// A text that a map looks for, as both sides of a [`Compared::Text`].
    Key,
}

impl Compared {
    /// How many bytes of a text are kept.
    pub const TEXT: u32 = 64;

    /// How many pairs the ring holds.
    pub const fn pairs(self) -> u32 {
        match self {
            Compared::Text | Compared::Key => 2,
            _ => 4,
        }
    }

    /// How many bytes one side of a pair takes.
    pub const fn side(self) -> u32 {
        match self {
            Compared::Text | Compared::Key => 8 + Compared::TEXT,
            _ => 8,
        }
    }

    /// How many bytes its place takes.
    pub const fn bytes(self) -> u32 {
        16 + self.pairs() * 2 * self.side()
    }

    /// Its name in [`COMPARED_SECTION`].
    pub const fn name(self) -> &'static str {
        match self {
            Compared::Int { signed: true } => "signed",
            Compared::Int { signed: false } => "unsigned",
            Compared::Float => "float",
            Compared::Text => "text",
            Compared::Key => "key",
        }
    }

    /// The kind that [`Compared::name`] gives `name`.
    pub fn of(name: &str) -> Option<Compared> {
        let all = [
            Compared::Int { signed: true },
            Compared::Int { signed: false },
            Compared::Float,
            Compared::Text,
            Compared::Key,
        ];
        all.into_iter().find(|k| k.name() == name)
    }
}

/// A comparison of a body: the position in it that its two operands, in locals, are kept at.
struct Kept {
    at: usize,
    kind: Compared,
    of: ValType,
    sides: [u32; 2],
}

impl Kept {
    /// Keeps the operands in the place at byte `to`. `w` is the width of an address.
    fn keep(&self, w: Width, to: u32) -> Vec<Instruction<'static>> {
        use Instruction as I;
        let at = |off: u32| MemArg {
            memory_index: paths::MEMORY,
            ..mem_arg(to + off, 3)
        };
        let add = |off: u32| {
            [
                I::I32Const(0),
                I::I32Const(0),
                I::I64Load(at(off)),
                I::I64Const(1),
                I::I64Add,
                I::I64Store(at(off)),
            ]
        };
        let pair = 2 * self.kind.side();
        // Where the next pair goes, from the start of the ring.
        let next = [
            I::I32Const(0),
            I::I64Load(at(8)),
            I::I32WrapI64,
            I::I32Const(self.kind.pairs() as i32 - 1),
            I::I32And,
            I::I32Const(pair as i32),
            I::I32Mul,
        ];
        let mut out = add(0).to_vec();
        if !matches!(self.kind, Compared::Text | Compared::Key) {
            let bits = |side: u32| {
                let signed = self.kind == Compared::Int { signed: true };
                let mut b = vec![I::LocalGet(side)];
                match self.of {
                    ValType::I32 if signed => b.push(I::I64ExtendI32S),
                    ValType::I32 => b.push(I::I64ExtendI32U),
                    ValType::F32 => b.extend([I::F64PromoteF32, I::I64ReinterpretF64]),
                    ValType::F64 => b.push(I::I64ReinterpretF64),
                    _ => {}
                }
                b
            };
            out.extend(bits(self.sides[0]));
            out.extend(bits(self.sides[1]));
            out.extend([I::I64Ne, I::If(BlockType::Empty)]);
            for (k, side) in self.sides.into_iter().enumerate() {
                out.extend(next.clone());
                out.extend(bits(side));
                out.push(I::I64Store(at(16 + 8 * k as u32)));
            }
            out.extend(add(8));
            out.push(I::End);
            return out;
        }
        for (k, side) in self.sides.into_iter().enumerate() {
            let from = 16 + k as u32 * self.kind.side();
            let most = I::I64Const(i64::from(Compared::TEXT));
            let length = [I::LocalGet(side), I::I64Load(mem_arg(0, 3))];
            out.extend(next.clone());
            out.extend(length.clone());
            out.push(I::I64Store(at(from)));
            out.extend(next.clone());
            out.extend([I::I32Const((to + from + 8) as i32), I::I32Add]);
            out.extend([I::LocalGet(side), w.konst(array_block().size), w.add()]);
            out.extend(length.clone());
            out.push(most.clone());
            out.extend(length);
            out.extend([most, I::I64LtS, I::Select, I::I32WrapI64]);
            out.push(I::MemoryCopy {
                src_mem: 0,
                dst_mem: paths::MEMORY,
            });
        }
        out.extend(add(8));
        out
    }
}

/// The custom section that names the lines of [`LINES_EXPORT`]'s counters.
pub const LINES_SECTION: &str = "vyrn:coverage";

/// The export name of the function with which a host ends the program, because the engine or what
/// the program called cannot go on. It writes out what `print` holds, and then traps as a check
/// does: with the line at its argument, the block of a String, or for 0 with
/// [`vyrn_frontend::trap::STACK_EXHAUSTED`]. A host restores [`SP`] before it says 0. Every module
/// the direct backend writes exports it.
pub const STOP_EXPORT: &str = "__vyrn_stop";

/// The export name of the function that drops module state and then reports what memory is left,
/// in an audited build of a test host. In any other audited build `_start` does both.
pub const LEFT_EXPORT: &str = "__vyrn_left";

/// The export name of an immutable global holding the address of the `i32`
/// word that counts the open regions.
pub const NESTING_EXPORT: &str = "__vyrn_nesting";

/// The global index of the allocating site a profile build last entered
/// ([`Module::profile`]). [`paths::GLOBALS`] and [`NESTING_EXPORT`]'s global follow it.
pub const SITE: u32 = 1;

/// The most bytes [`Frame::copy`] moves as words instead of `memory.copy`: two `i64`s, a
/// two-word sum such as `Option<Int64>`.
const WORD_COPY_LIMIT: u32 = 16;

/// `memory.copy` within the one memory: pops the length, the source and the destination.
pub const MEMORY_COPY: Instruction<'static> = Instruction::MemoryCopy {
    src_mem: 0,
    dst_mem: 0,
};

/// A function body under construction and its shadow-stack frame. The
/// instructions are buffered because the prologue depends on the final frame
/// size.
pub struct Frame {
    /// The width of an address, the frame base's among them.
    pub width: Width,
    body: Vec<Instruction<'static>>,
    locals: Vec<ValType>,
    next_local: u32,
    frame: u32,
    /// The most `frame` has ever been: what the prologue claims. `frame`
    /// itself comes back down at a statement's end ([`Frame::reset`]).
    high: u32,
    /// Slots given back below the top, as `(mark, end)`; see
    /// [`Frame::give_back`].
    freed: Vec<(u32, u32)>,
    /// Local holding the frame's base address, valid for the whole body.
    base: u32,
    params: Vec<ValType>,
    results: Vec<ValType>,
    /// Ranges of `body` that belong to the profile instrument ([`Frame::instrument_since`]).
    instrument: Vec<(usize, usize)>,
    /// Whether the whole body does ([`Frame::instrument_all`]).
    instrument_all: bool,
    /// The source and destination locals of a word copy ([`Frame::copy`]), taken at the first.
    copy_tmp: Option<(u32, u32)>,
    /// Each [`Frame::mirror`]: a local, the local of an address, and the store there.
    mirrors: Vec<(u32, u32, Instruction<'static>)>,
    /// Each [`Frame::hole`] not yet filled: its position in `body` and its id.
    holes: Vec<(usize, u32)>,
    /// Each [`Frame::room_of`]: its position in `body` and its function.
    rooms: Vec<(usize, u32)>,
    /// The frame is a heap block ([`Frame::heap_prologue`]), not shadow stack.
    heap: bool,
    /// Where [`Frame::save_locals`] keeps each local in it, and the frame's whole size.
    kept: (Vec<(u32, ValType, u32)>, u32),
    /// The body adds a slot's offset to the base ([`Frame::slot`]), so its push
    /// probes the floor ([`ZERO_PAGE`]).
    addressed: bool,
    /// The source line of the instructions from each position on ([`Frame::line`]).
    lines: Vec<(usize, u32)>,
    /// The counter of the first of `lines`, where they count ([`Module::count_lines`]).
    counters: Option<u32>,
    /// The comparisons whose operands are kept ([`Frame::compared`]).
    compared: Vec<Kept>,
    /// The place of the first of `compared` ([`Module::keep_compared`]).
    compared_at: Option<u32>,
    /// What a debugger reads of the body, its offsets positions in `body` until
    /// [`encode`] ([`Frame::debug`]). `None` outside a debugger's module.
    debug: Option<Box<Func>>,
}

impl Frame {
    /// Returns an empty body with `locals` declared after the frame base and
    /// `frame` bytes reserved before anything [`Frame::alloc`] adds.
    pub fn new(
        width: Width,
        params: &[ValType],
        results: &[ValType],
        locals: &[ValType],
        frame: u32,
    ) -> Self {
        let base = params.len() as u32;
        Frame {
            width,
            body: Vec::new(),
            locals: locals.to_vec(),
            next_local: base + 1 + locals.len() as u32,
            frame,
            high: frame,
            freed: Vec::new(),
            base,
            params: params.to_vec(),
            results: results.to_vec(),
            instrument: Vec::new(),
            instrument_all: false,
            copy_tmp: None,
            mirrors: Vec::new(),
            holes: Vec::new(),
            rooms: Vec::new(),
            heap: false,
            kept: (Vec::new(), 0),
            addressed: false,
            lines: Vec::new(),
            counters: None,
            compared: Vec::new(),
            compared_at: None,
            debug: None,
        }
    }

    /// Asks for what a debugger reads of the body: the function `name` of `file`, with
    /// its [`Func::resuming`].
    pub fn debug(&mut self, name: String, file: Option<String>, resuming: Option<u32>) {
        self.debug = Some(Box::new(Func {
            index: 0,
            name,
            file,
            lines: Vec::new(),
            resuming,
            vars: Vec::new(),
        }));
    }

    /// Notes that `name` is at `at` from here on, in a body [`Frame::debug`] asked
    /// for. Returns the note, for [`Frame::var_gone`].
    pub fn var(&mut self, name: &str, ty: &Type, at: At) -> Option<usize> {
        let from = self.body.len();
        let f = self.debug.as_mut()?;
        f.vars.push(Var {
            name: name.to_string(),
            ty: ty.clone(),
            at,
            from,
            to: usize::MAX,
            first: f.vars.len(),
        });
        Some(f.vars.len() - 1)
    }

    /// Notes that the variable of note `k` holds no value from here on, or from the first
    /// call since `row`: the callee may release what it was handed.
    pub fn var_gone(&mut self, k: usize, row: usize) {
        let here = self.body.len();
        if let Some(f) = &mut self.debug {
            let calls = |i: &Instruction| matches!(i, Instruction::Call(_));
            let since = self.body.get(row..).unwrap_or_default();
            let to = since.iter().position(calls).map_or(here, |at| row + at);
            f.vars[k].to = f.vars[k].to.min(to);
        }
    }

    /// Notes that the variable of note `k` holds a value again. Returns the new note.
    pub fn var_back(&mut self, k: usize) -> Option<usize> {
        let v = self.debug.as_ref()?.vars[k].clone();
        let back = self.var(&v.name, &v.ty, v.at)?;
        self.debug.as_mut()?.vars[back].first = v.first;
        Some(back)
    }

    /// Appends one instruction. Never append `return`: it skips the epilogue
    /// and leaks the frame; branch to the outermost block instead.
    pub fn ins(&mut self, i: &Instruction<'static>) -> &mut Self {
        self.body.push(i.clone());
        if let Instruction::LocalSet(l) | Instruction::LocalTee(l) = i {
            if let Some((_, at, store)) = self.mirrors.iter().find(|m| m.0 == *l) {
                let store = store.clone();
                (self.body).extend([Instruction::LocalGet(*at), Instruction::LocalGet(*l), store]);
            }
        }
        self
    }

    /// From here on, each write of the local `l` also runs `store` to the address in the local
    /// `at`. So the memory there is right at any moment the program may stop.
    pub fn mirror(&mut self, l: u32, at: u32, store: Instruction<'static>) {
        self.mirrors.push((l, at, store));
    }

    /// The local of the address that [`Frame::mirror`] keeps equal to `l`.
    pub fn mirrored(&self, l: u32) -> Option<u32> {
        self.mirrors.iter().find(|m| m.0 == l).map(|m| m.1)
    }

    /// Returns the instruction count, to hand [`Frame::rewind`] later.
    pub fn here(&self) -> usize {
        self.body.len()
    }

    /// Drops every instruction appended since `at`, a [`Frame::here`].
    pub fn rewind(&mut self, at: usize) {
        debug_assert!(at <= self.body.len());
        self.body.truncate(at);
        self.holes.retain(|&(pos, _)| pos < at);
        self.rooms.retain(|&(pos, _)| pos < at);
        self.lines.retain(|&(pos, _)| pos < at);
        self.compared.retain(|c| c.at < at);
        while let Some(r) = self.instrument.last_mut() {
            if r.0 < at {
                r.1 = r.1.min(at);
                break;
            }
            self.instrument.pop();
        }
    }

    /// Gives the instructions appended from here on the source line `line`, which the custom
    /// section `vyrn:lines` of a module with function names maps their offsets to. A row of the
    /// section is a function's index, then `offset line` pairs in order, tab-separated; an offset
    /// is from the start of the function's body.
    pub fn line(&mut self, line: usize) {
        self.lines.push((self.body.len(), line as u32));
    }

    /// Keeps the two operands that are in the locals `sides`, of the type `of`, whenever the
    /// body gets here ([`Module::keep_compared`]).
    pub fn compared(&mut self, kind: Compared, of: ValType, sides: [u32; 2]) {
        let at = self.body.len();
        self.compared.push(Kept {
            at,
            kind,
            of,
            sides,
        });
    }

    /// Appends a constant the caller decides later, under `id`. [`Module::fill`] refuses a
    /// frame with a hole left; [`Frame::fill_holes`] fills them.
    pub fn hole(&mut self, id: u32) -> &mut Self {
        self.holes.push((self.body.len(), id));
        self.body.push(Instruction::Nop);
        self
    }

    /// Pushes what a thread needs to run `func` in the program's own memory: 0 where it cannot
    /// ([`Module::share`]), or else the bytes of its shadow stack, a multiple of 16, plus 1
    /// where it may trap. [`Module::finish`] fills it in.
    pub fn room_of(&mut self, func: u32) -> &mut Self {
        self.rooms.push((self.body.len(), func));
        self.body.push(Instruction::I32Const(0));
        self
    }

    /// Replaces each hole with its id's value: `values` yields them in id order, from 0. It
    /// takes every value, whether a hole holds it or not.
    pub fn fill_holes(&mut self, values: impl Iterator<Item = Instruction<'static>>) {
        self.holes.sort_unstable_by_key(|&(_, id)| id);
        let mut holes = self.holes.drain(..).peekable();
        for (id, v) in values.enumerate() {
            while let Some((pos, _)) = holes.next_if(|&(_, h)| h as usize == id) {
                self.body[pos] = v.clone();
            }
        }
        assert!(holes.next().is_none(), "a hole with no value");
    }

    /// Replaces the callee of every `call` with `to` of it. A `call` is the only instruction
    /// that names a function ([`Module::reachable`]).
    pub fn remap_calls(&mut self, to: impl Fn(u32) -> u32) {
        for (_, c) in &mut self.rooms {
            *c = to(*c);
        }
        for ins in &mut self.body {
            if let Instruction::Call(c) = ins {
                *c = to(*c);
            }
        }
    }

    /// Marks the instructions appended since `at`, a [`Frame::here`], as the profile
    /// instrument's: [`Module::count_paths`] does not count them, and the calls among them run
    /// off the books. The range ends each block it opens, and begins after a call, so a `return`
    /// in it loses no count.
    pub fn instrument_since(&mut self, at: usize) {
        self.instrument.push((at, self.body.len()));
    }

    /// Marks the whole body as the profile instrument's; see [`Frame::instrument_since`].
    pub fn instrument_all(&mut self) {
        self.instrument_all = true;
    }

    /// Takes another local of type `t` and returns its index.
    pub fn local(&mut self, t: ValType) -> u32 {
        self.locals.push(t);
        self.next_local += 1;
        self.next_local - 1
    }

    /// Takes `size` bytes of frame at `align` and returns the offset from the
    /// frame base. A slot inside a loop is one slot, written afresh each turn.
    /// The total saturates, so an oversized frame fails the caller's
    /// `FRAME_LIMIT` check on [`Self::bytes`] instead of panicking.
    ///
    /// A slot belongs to a statement unless the statement bound a name: the
    /// walker takes [`Frame::mark`] before each statement and
    /// [`Frame::reset`]s after one that left the scope as it found it. A named
    /// slot goes back at the end of its extent ([`Frame::give_back`]).
    pub fn alloc(&mut self, size: u32, align: u32) -> u32 {
        debug_assert!(align.is_power_of_two());
        let at = round_up(self.frame.max(ZERO_PAGE), align.max(1));
        self.frame = at.saturating_add(size);
        self.high = self.high.max(self.frame);
        at
    }

    /// Returns where the next [`Frame::alloc`] lands, to hand [`Frame::reset`]
    /// later.
    pub fn mark(&self) -> u32 {
        self.frame
    }

    /// Gives back every slot taken since `mark`; the caller guarantees nothing
    /// still names one. A frame already below `mark` stays there.
    pub fn reset(&mut self, mark: u32) {
        if mark < self.frame {
            self.frame = mark;
            self.freed.retain(|&(_, end)| end <= mark);
        }
    }

    /// Gives back the slot from `from`, the [`Frame::mark`] before its
    /// [`Frame::alloc`], to `to`. A slot below the top waits until every slot
    /// above it is given back. A body a debugger reads keeps every slot, so a variable
    /// shows its value to the end of its scope.
    pub fn give_back(&mut self, from: u32, to: u32) {
        if self.debug.is_some() {
            return;
        }
        self.freed.push((from, to));
        while let Some(i) = self.freed.iter().position(|&(_, end)| end == self.frame) {
            self.frame = self.freed.swap_remove(i).0;
        }
    }

    /// Pushes the address of the frame slot at `off`.
    pub fn slot(&mut self, off: u32) -> &mut Self {
        self.body.push(Instruction::LocalGet(self.base));
        if off != 0 {
            self.addressed = true;
            self.offset(off);
        }
        self
    }

    /// Pushes the address `n`.
    pub fn addr(&mut self, n: u32) -> &mut Self {
        let ins = self.width.konst(n);
        self.ins(&ins)
    }

    /// Adds `off` to the address on top of the stack.
    pub fn offset(&mut self, off: u32) -> &mut Self {
        self.addr(off).addr_add()
    }

    /// Adds the address or distance on top of the stack to the address under it.
    pub fn addr_add(&mut self) -> &mut Self {
        let ins = self.width.add();
        self.ins(&ins)
    }

    /// Subtracts the address or distance on top of the stack from the address under it.
    pub fn addr_sub(&mut self) -> &mut Self {
        let ins = self.width.sub();
        self.ins(&ins)
    }

    /// Multiplies the two distances on top of the stack.
    pub fn addr_mul(&mut self) -> &mut Self {
        let ins = self.width.mul();
        self.ins(&ins)
    }

    /// Divides the distance under the top of the stack by the one on top.
    #[track_caller]
    pub fn addr_div(&mut self) -> &mut Self {
        let ins = self.width.div();
        self.ins(&ins)
    }

    /// Rounds the distance on top of the stack down to a multiple of `n`, a power of 2.
    #[track_caller]
    pub fn addr_down_to(&mut self, n: u32) -> &mut Self {
        match self.width {
            Width::W32 => self.ins(&Instruction::I32Const(-(n as i32))),
            Width::W64 => self.ins(&Instruction::I64Const(-i64::from(n))),
        };
        let ins = self.width.and();
        self.ins(&ins)
    }

    /// Makes a condition of the two addresses on top of the stack: whether they are equal.
    pub fn addr_eq(&mut self) -> &mut Self {
        let ins = self.width.eq();
        self.ins(&ins)
    }

    /// Makes a condition of the two addresses on top of the stack: whether they differ.
    pub fn addr_ne(&mut self) -> &mut Self {
        let ins = self.width.ne();
        self.ins(&ins)
    }

    /// Makes a condition of the two addresses on top of the stack: whether the lower one is less.
    pub fn addr_lt(&mut self) -> &mut Self {
        let ins = self.width.lt();
        self.ins(&ins)
    }

    /// Makes a condition of the two addresses on top of the stack: whether the lower one is less.
    pub fn addr_le(&mut self) -> &mut Self {
        let ins = self.width.le();
        self.ins(&ins)
    }

    /// Makes a condition of the two addresses on top of the stack: whether the lower one is less.
    pub fn addr_ge(&mut self) -> &mut Self {
        let ins = self.width.ge();
        self.ins(&ins)
    }

    /// Makes a condition of the address on top of the stack: whether it is 0.
    pub fn addr_eqz(&mut self) -> &mut Self {
        let ins = self.width.eqz();
        self.ins(&ins)
    }

    /// Reads the address `off` bytes past the address on top of the stack.
    pub fn load_addr(&mut self, off: u32) -> &mut Self {
        let ins = self.width.load(off);
        self.ins(&ins)
    }

    /// Writes the address on top of the stack `off` bytes past the address under it.
    pub fn store_addr(&mut self, off: u32) -> &mut Self {
        let ins = self.width.store(off);
        self.ins(&ins)
    }

    /// Takes a local that holds an address.
    pub fn addr_local(&mut self) -> u32 {
        self.local(self.width.val())
    }

    /// Makes a distance of the `i64` on top of the stack, which fits 32 bits.
    pub fn addr_of_i64(&mut self) -> &mut Self {
        if self.width == Width::W32 {
            self.body.push(Instruction::I32WrapI64);
        }
        self
    }

    /// Makes an `i64` of the address on top of the stack.
    pub fn i64_of_addr(&mut self) -> &mut Self {
        if self.width == Width::W32 {
            self.body.push(Instruction::I64ExtendI32U);
        }
        self
    }

    /// Makes a distance of the unsigned `i32` on top of the stack.
    pub fn addr_of_u32(&mut self) -> &mut Self {
        if self.width == Width::W64 {
            self.body.push(Instruction::I64ExtendI32U);
        }
        self
    }

    /// Makes an `i32` of the distance on top of the stack, which fits one.
    #[track_caller]
    pub fn u32_of_addr(&mut self) -> &mut Self {
        if self.width == Width::W64 {
            self.body.push(Instruction::I32WrapI64);
        }
        self
    }

    /// Pushes whether the status of a waiting call on the stack is a frame's address: it waits
    /// again. 0 says it ended and 1 that it was cancelled.
    pub fn addr_waits(&mut self) -> &mut Self {
        self.addr(2).addr_ge()
    }

    /// Makes a condition of the address on top of the stack: whether it is not 0.
    pub fn addr_is_set(&mut self) -> &mut Self {
        if self.width == Width::W64 {
            self.body
                .extend([Instruction::I64Const(0), Instruction::I64Ne]);
        }
        self
    }

    /// Copies `n` bytes from the address on top of the stack to the address under it.
    ///
    /// Up to [`WORD_COPY_LIMIT`] bytes move as loads and stores of 8 bytes, because
    /// wasm2c makes a `memory.copy` a call to `memmove`. The alignment hints say 1 byte: the
    /// caller does not pass the alignment, and an overstated hint is a lie.
    pub fn copy(&mut self, n: u32) -> &mut Self {
        self.copy_by(n, 8)
    }

    /// [`Frame::copy`] of a value of the layout `l`, by words as wide as its widest member: a
    /// load of two numbers that were just stored one by one waits until both are in the cache.
    pub fn copy_of(&mut self, l: &Layout) -> &mut Self {
        self.copy_by(l.size, l.align.clamp(4, 8))
    }

    /// [`Frame::copy`] by words of at most `widest` bytes.
    fn copy_by(&mut self, n: u32, widest: u32) -> &mut Self {
        if n > WORD_COPY_LIMIT {
            self.addr(n).ins(&MEMORY_COPY);
            return self;
        }
        let (src, dst) = match self.copy_tmp {
            Some(t) => t,
            None => {
                let t = (self.addr_local(), self.addr_local());
                self.copy_tmp = Some(t);
                t
            }
        };
        use Instruction as I;
        self.body.extend([I::LocalSet(src), I::LocalSet(dst)]);
        // As with `memory.copy`: every load comes before the first store, so an overlapping
        // source is read whole, and the highest store comes first, so a destination past the
        // memory's end traps before any byte moves.
        let (mut stores, mut off) = (Vec::new(), 0);
        while off < n {
            let (log, m) = ((n - off).min(widest).ilog2(), mem_arg(off, 0));
            let (load, store) = match log {
                3 => (I::I64Load(m), I::I64Store(m)),
                2 => (I::I32Load(m), I::I32Store(m)),
                1 => (I::I32Load16U(m), I::I32Store16(m)),
                _ => (I::I32Load8U(m), I::I32Store8(m)),
            };
            self.body.extend([I::LocalGet(dst), I::LocalGet(src), load]);
            stores.push(store);
            off += 1 << log;
        }
        self.body.extend(stores.into_iter().rev());
        self
    }

    /// Returns the local holding the frame base.
    pub fn base(&self) -> u32 {
        self.base
    }

    /// Where a heap frame keeps the locals while its body waits: each one that
    /// the body reads before it writes it, from wherever it goes on
    /// ([`live::first_read`]), or every one where a debugger may ask for it. The
    /// parameters but the last, which is the frame's own address, come before the
    /// declared locals, after the slots, 8 bytes each and 16 for a `v128`. `last`
    /// are what the caller reads after the body. Returns the rows and the frame's
    /// whole size.
    fn kept(&self, last: &[u32]) -> (Vec<(u32, ValType, u32)>, u32) {
        let read = live::first_read(&self.body, self.next_local as usize, last);
        let params = self.params.len() as u32;
        let locals = (0..params.saturating_sub(1)).map(|i| (i, self.params[i as usize]));
        let declared = (self.base + 1..).zip(self.locals.iter().copied());
        let mut at = self.extent();
        let mut out = Vec::new();
        for (i, t) in locals.chain(declared) {
            if !read[i as usize] && self.debug.is_none() {
                continue;
            }
            let size = if t == ValType::V128 { 16 } else { 8 };
            at = round_up(at, size);
            out.push((i, t, at));
            at += size;
        }
        (out, round_up(at, FRAME_ALIGN))
    }

    /// Appends the stores that keep the locals in the heap frame, for a
    /// suspension ([`Frame::heap_prologue`] reads them back). `last` are the
    /// locals that what comes after it reads. Call it after the last slot and the
    /// last local are taken.
    pub fn save_locals(&mut self, last: &[u32]) {
        self.kept = self.kept(last);
        for (i, t, at) in self.kept.0.clone() {
            self.body.push(Instruction::LocalGet(self.base));
            self.body.push(Instruction::LocalGet(i));
            self.body.push(match t {
                ValType::I32 => Instruction::I32Store(mem_arg(at, 2)),
                ValType::I64 => Instruction::I64Store(mem_arg(at, 3)),
                ValType::F32 => Instruction::F32Store(mem_arg(at, 2)),
                ValType::F64 => Instruction::F64Store(mem_arg(at, 3)),
                _ => Instruction::V128Store(mem_arg(at, 4)),
            });
        }
    }

    /// Makes this frame a heap block and puts its prologue first: on a first
    /// call (the last parameter is 0) `malloc` the frame, else take the frame
    /// the last parameter names and restore every local [`Frame::save_locals`]
    /// kept. The body frees the block itself. Call it once, after the body.
    pub fn heap_prologue(&mut self, malloc: u32) {
        let (kept, size) = std::mem::take(&mut self.kept);
        let resume = self.params.len() as u32 - 1;
        let mut pro = vec![Instruction::LocalGet(resume)];
        if self.width == Width::W64 {
            pro.extend([Instruction::I64Const(0), Instruction::I64Ne]);
        }
        pro.extend([
            Instruction::If(BlockType::Empty),
            Instruction::LocalGet(resume),
            Instruction::LocalSet(self.base),
        ]);
        for (i, t, at) in kept {
            pro.push(Instruction::LocalGet(self.base));
            pro.push(match t {
                ValType::I32 => Instruction::I32Load(mem_arg(at, 2)),
                ValType::I64 => Instruction::I64Load(mem_arg(at, 3)),
                ValType::F32 => Instruction::F32Load(mem_arg(at, 2)),
                ValType::F64 => Instruction::F64Load(mem_arg(at, 3)),
                _ => Instruction::V128Load(mem_arg(at, 4)),
            });
            pro.push(Instruction::LocalSet(i));
        }
        pro.extend([
            Instruction::Else,
            Instruction::I64Const(i64::from(size)),
            Instruction::Call(malloc),
            Instruction::LocalSet(self.base),
            Instruction::End,
        ]);
        let n = pro.len();
        self.body.splice(0..0, pro);
        for h in &mut self.holes {
            h.0 += n;
        }
        for r in &mut self.instrument {
            *r = (r.0 + n, r.1 + n);
        }
        for l in &mut self.lines {
            l.0 += n;
        }
        for c in &mut self.compared {
            c.at += n;
        }
        for v in self.debug.iter_mut().flat_map(|f| &mut f.vars) {
            (v.from, v.to) = (v.from + n, v.to.saturating_add(n));
        }
        self.heap = true;
    }

    /// The floor probe [`encode`] puts after the push: a folded load of the
    /// lowest slot, which traps on a wrapped base. Empty for a frame that takes
    /// no slot's address. No other code loads by `i64.load8_u`, so the native route
    /// keeps these loads and frees the rest (`toolchain::free_reads`).
    fn probe(&self) -> Vec<Instruction<'static>> {
        if !self.addressed {
            return Vec::new();
        }
        vec![
            Instruction::LocalGet(self.base),
            Instruction::I64Load8U(mem_arg(ZERO_PAGE, 0)),
            Instruction::Drop,
        ]
    }

    /// Returns the bytes of shadow stack the prologue claims, rounded as
    /// [`encode`] rounds them: the slots, without the [`ZERO_PAGE`] below them.
    pub fn bytes(&self) -> u32 {
        self.extent().saturating_sub(ZERO_PAGE)
    }

    /// The offset past the last slot.
    fn extent(&self) -> u32 {
        round_up(self.high, FRAME_ALIGN)
    }
}

pub(crate) fn round_up(n: u32, align: u32) -> u32 {
    n.saturating_add(align - 1) & !(align - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section ids of `wasm`, in order. A hand parser, so no dependency can
    /// share the encoder's mistake.
    fn section_ids(wasm: &[u8]) -> Vec<u8> {
        assert_eq!(&wasm[..8], b"\0asm\x01\0\0\0", "not a wasm module");
        let (mut i, mut ids) = (8usize, Vec::new());
        while i < wasm.len() {
            ids.push(wasm[i]);
            i += 1;
            let (mut len, mut shift) = (0u32, 0);
            loop {
                let b = wasm[i];
                i += 1;
                len |= ((b & 0x7f) as u32) << shift;
                shift += 7;
                if b & 0x80 == 0 {
                    break;
                }
            }
            i += len as usize;
        }
        assert_eq!(i, wasm.len(), "a section ran off the end");
        ids
    }

    /// The operations `count` flushes for `body`, an unframed function, with the length of
    /// the rewritten body.
    fn counted(body: &[Instruction<'static>]) -> (u64, usize) {
        let mut f = Frame::new(Width::W32, &[], &[], &[], 0);
        for i in body {
            f.ins(i);
        }
        let c = Counter {
            path: SITE,
            enter: 0,
            func: 0,
        };
        let out = count(&mut f, c);
        // Every flush ends `i64.const n; i64.add; i64.store`.
        let flushed = out
            .windows(3)
            .filter_map(|w| match w {
                [Instruction::I64Const(n), Instruction::I64Add, Instruction::I64Store(_)] => {
                    Some(*n as u64)
                }
                _ => None,
            })
            .sum::<u64>();
        (flushed, out.len())
    }

    #[test]
    fn a_branch_ends_the_run_and_what_follows_it_in_the_block_costs_nothing() {
        use Instruction as I;
        let body = [
            I::Block(BlockType::Empty),
            I::Br(0),
            I::I32Const(1),
            I::Drop,
            I::End,
        ];
        // The entry's operation and the `br`; the dead constant is free.
        assert_eq!(counted(&body).0, 1 + 1);
        // The branch targets the block, so its end is live and the constant after it counts.
        let after = [
            I::Block(BlockType::Empty),
            I::Br(0),
            I::End,
            I::Nop,
            I::I32Const(7),
        ];
        assert_eq!(counted(&after).0, 1 + 1 + 1);
    }

    #[test]
    fn a_block_nothing_branches_to_leaves_the_code_after_it_dead() {
        use Instruction as I;
        let body = [
            I::Block(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::I32Const(7),
            I::Drop,
        ];
        // The entry only: the `unreachable` is free and its block cannot be left.
        assert_eq!(counted(&body).0, 1);
    }

    #[test]
    fn sections_come_out_in_the_order_the_format_fixes() {
        let mut imports = Imports::default();
        imports.import("wasi_snapshot_preview1", "proc_exit", &[ValType::I32], &[]);
        let mut m = Module::new(imports, Width::W32);
        m.data(b"hi\0", 1);
        let f = m.func(&[], &[ValType::I32], &[], 16, |b| {
            b.ins(&Instruction::I32Const(0));
        });
        m.export("vyrn_entry", f);
        let ids = section_ids(&m.finish().unwrap());
        assert_eq!(ids, vec![1, 2, 3, 5, 6, 7, 10, 11]);
        assert!(
            ids.windows(2).all(|w| w[0] < w[1]),
            "sections out of order: {ids:?}"
        );
    }

    #[test]
    fn the_data_pool_packs_and_shares() {
        let mut m = Module::new(Imports::default(), Width::W32);
        assert_eq!(m.data(b"hello\0", 1), DATA_BASE);
        assert_eq!(
            m.data(b"hello\0", 1),
            DATA_BASE,
            "identical contents are one string"
        );
        assert_eq!(m.data(b"bye\0", 1), DATA_BASE + 6);
        assert_eq!(m.data(&[0u8; 8], 8), DATA_BASE + 16);
        assert_eq!(m.data_end(), DATA_BASE + 24);
    }

    #[test]
    fn a_reservation_is_never_shared_with_another() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let a = m.reserve(8, 8);
        let b = m.reserve(8, 8);
        assert_ne!(a, b);
        assert_eq!(b, a + 8);
        assert_eq!(
            m.data(b"x\0", 1),
            b + 8,
            "a later string packs after the reservation"
        );
        assert_eq!(m.reserve(4, 4), b + 12);
    }

    #[test]
    fn the_sweep_cuts_a_dead_tail_from_the_statics() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let live = m.data(b"live", 1);
        let cell = m.reserve(4, 4);
        m.data(b"dead", 1);
        let f = m.func(&[], &[], &[], 0, |b| {
            b.ins(&Instruction::I32Const(live as i32))
                .ins(&Instruction::Drop);
        });
        m.export("_start", f);
        m.prune();
        assert_eq!(m.data_end(), cell + 4);
    }

    /// An empty frame emits no prologue but still takes its base local.
    #[test]
    fn an_empty_frame_emits_no_prologue() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let empty = m.func(&[ValType::I32], &[], &[], 0, |b| {
            assert_eq!(b.base(), 1);
        });
        let framed = m.func(&[], &[], &[], 1, |_| {});
        assert!(framed > empty);
    }

    #[test]
    fn slots_and_locals_are_taken_as_the_body_needs_them() {
        let mut m = Module::new(Imports::default(), Width::W32);
        m.func(&[ValType::I64], &[], &[ValType::I32], 0, |b| {
            // params 0, the frame base 1, the pre-declared local 2, then ours.
            assert_eq!(b.local(ValType::I64), 3);
            assert_eq!(b.local(ValType::I32), 4);
            // Slots start past the zero page.
            assert_eq!(b.alloc(4, 4), ZERO_PAGE);
            assert_eq!(b.alloc(8, 8), ZERO_PAGE + 8);
            assert_eq!(b.alloc(1, 1), ZERO_PAGE + 16);
        });
    }

    #[test]
    fn a_reserved_index_is_callable_before_its_body_exists() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let later = m.reserve_func(&[], &[ValType::I32]);
        let caller = m.func(&[], &[ValType::I32], &[], 0, |b| {
            b.ins(&Instruction::Call(later));
        });
        assert_eq!(later, 0, "the reservation took the first index");
        assert_eq!(caller, 1);
        let mut f = Frame::new(Width::W32, &[], &[ValType::I32], &[], 0);
        f.ins(&Instruction::I32Const(7));
        m.fill(later, f).expect("the body matches its reservation");
        m.export("vyrn_entry", caller);
        assert_eq!(section_ids(&m.finish().unwrap()), vec![1, 3, 5, 6, 7, 10]);
    }

    /// (#444)
    #[test]
    fn a_body_for_another_signature_is_refused() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let later = m.reserve_func(&[ValType::I64, ValType::I64], &[ValType::I64]);
        let f = Frame::new(
            Width::W32,
            &[ValType::I32, ValType::I64],
            &[ValType::I64],
            &[],
            0,
        );
        let e = m.fill(later, f).expect_err("the signatures differ");
        assert!(
            e.contains("function 0 was reserved as [I64, I64] -> [I64]"),
            "{e}"
        );
    }

    /// An unreached unfilled reservation is not an error. `tests/wasm_runs.rs`
    /// checks that the surviving calls were renumbered.
    #[test]
    fn the_sweep_takes_the_imports_and_the_bodies_nothing_reaches() {
        let mut imports = Imports::default();
        let exit = imports.import("wasi_snapshot_preview1", "proc_exit", &[ValType::I32], &[]);
        imports.import(
            "wasi_snapshot_preview1",
            "fd_write",
            &[ValType::I32; 4],
            &[ValType::I32],
        );
        let mut m = Module::new(imports, Width::W32);
        m.reserve_func(&[], &[ValType::F64]);
        let start = m.func(&[], &[], &[], 0, |b| {
            b.ins(&Instruction::I32Const(0))
                .ins(&Instruction::Call(exit));
        });
        m.export("_start", start);
        m.sweep();
        let bytes = m.finish().unwrap();
        assert!(
            bytes.windows(9).any(|w| w == b"proc_exit"),
            "the reached import stays"
        );
        assert!(
            !bytes.windows(8).any(|w| w == b"fd_write"),
            "the unreached import goes"
        );
        // 0x7c is `f64`, used only by the unreached signature.
        assert!(!bytes.contains(&0x7c), "a type only a pruned function used");
    }

    #[test]
    fn the_sweep_takes_the_data_nothing_reaches() {
        let mut imports = Imports::default();
        let exit = imports.import("wasi_snapshot_preview1", "proc_exit", &[ValType::I32], &[]);
        let mut m = Module::new(imports, Width::W32);
        let named = m.data(b"kept-by-a-body\0", 4);
        let by_table = m.data(b"kept-by-a-table\0", 4);
        m.data(b"reached-by-nothing\0", 4);
        let table = m.data(&by_table.to_le_bytes(), 4);
        let start = m.func(&[], &[], &[], 0, |b| {
            b.ins(&Instruction::I32Const(named as i32))
                .ins(&Instruction::Drop)
                .ins(&Instruction::I32Const(table as i32))
                .ins(&Instruction::Drop)
                .ins(&Instruction::I32Const(0))
                .ins(&Instruction::Call(exit));
        });
        m.export("_start", start);
        m.sweep();
        let bytes = m.finish().unwrap();
        let has = |s: &[u8]| bytes.windows(s.len()).any(|w| w == s);
        assert!(has(b"kept-by-a-body"), "a literal the body names stays");
        assert!(
            has(b"kept-by-a-table"),
            "a literal a live table names stays"
        );
        assert!(!has(b"reached-by-nothing"), "the literal nobody names goes");
    }

    #[test]
    #[should_panic(expected = "is reachable and was never filled")]
    fn a_reachable_body_that_was_never_filled_is_caught_by_the_sweep() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let later = m.reserve_func(&[], &[]);
        let start = m.func(&[], &[], &[], 0, |b| {
            b.ins(&Instruction::Call(later));
        });
        m.export("_start", start);
        m.sweep();
        let _ = m.finish();
    }

    #[test]
    #[should_panic(expected = "reserved and never filled")]
    fn a_reservation_nobody_filled_is_not_a_module() {
        let mut m = Module::new(Imports::default(), Width::W32);
        m.reserve_func(&[], &[]);
        let _ = m.finish();
    }

    #[test]
    fn statics_past_the_heap_base_are_a_diagnostic() {
        let mut m = Module::new(Imports::default(), Width::W32);
        m.data(&vec![0u8; STATICS_LIMIT as usize], 1);
        let e = m
            .finish()
            .expect_err("statics past the limit must be refused");
        assert!(
            e.contains(crate::STATICS_LIMIT_NEEDLE),
            "the refusal must carry the needle a test can pin: {e}"
        );
        assert!(
            e.contains(&(STATICS_LIMIT - DATA_BASE).to_string()),
            "the refusal must name the room a module actually has: {e}"
        );
    }

    /// The control for the test above.
    #[test]
    fn statics_that_just_fit_still_finish() {
        let mut m = Module::new(Imports::default(), Width::W32);
        m.data(&vec![0u8; (STATICS_LIMIT - DATA_BASE) as usize], 1);
        let f = m.func(&[], &[], &[], 0, |_| {});
        m.export("_start", f);
        assert!(m.finish().is_ok());
    }

    #[test]
    fn a_user_export_named_memory_is_refused_not_emitted() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let f = m.func(&[], &[], &[], 0, |_| {});
        m.export("memory", f);
        let e = m
            .finish()
            .expect_err("a memory export collision must be refused");
        assert!(e.contains("memory"), "the refusal names the export: {e}");
    }

    #[test]
    fn two_exports_of_one_name_are_refused() {
        let mut m = Module::new(Imports::default(), Width::W32);
        let a = m.func(&[], &[], &[], 0, |_| {});
        let b = m.func(&[], &[], &[], 0, |_| {});
        m.export("_start", a);
        m.export("_start", b);
        assert!(m.finish().is_err());
    }
}
