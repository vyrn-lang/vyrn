//! The call tree a profile build counts into: one record per call path, in a memory of the
//! module's own that the program cannot address. The program's heap, statics and addresses are
//! those of a build without the instrument.
//!
//! A record is [`RECORD`] bytes: five `i32` links, then an `i64` per [`COUNTERS`] entry. The
//! current path is the global [`PATH_EXPORT`]. A counted body calls [`enter`] first, keeps the
//! record it returns, and makes it current again after each call it makes, so no exit needs code.
//! A host that calls an export sets the global to [`ROOT`] before the call.
//!
//! A function that is already on the current path does not get a deeper record: the edge to it
//! names the record above, so a recursion is one record and the tree's depth is at most the
//! number of functions. The edge keeps its own `calls`.

use crate::wasm::{mem_arg, BlockType, Instruction, MemArg, ValType};
use vyrn_frontend::layout::Width;
use wasm_encoder::Function;

/// The index of the records' memory.
pub const MEMORY: u32 = 1;

/// The export name of the records' memory.
pub const MEMORY_EXPORT: &str = "__vyrn_paths";

/// The export name of the mutable global that holds the current record's address.
pub const PATH_EXPORT: &str = "__vyrn_path";

/// What each record counts, in order. `calls` counts at the edge; the rest at the record a body
/// runs under.
pub const COUNTERS: &[&str] = &["calls", "operations", "blocks", "bytes"];

const CALLS: usize = 0;
pub(crate) const OPERATIONS: usize = 1;
const BLOCKS: usize = 2;
const BYTES: usize = 3;

/// The links of a record, as byte offsets. `ID` is the function's index plus 1, `UP` the caller's
/// record, `FIRST` the newest callee, `NEXT` the caller's callee before this one. `TARGET` is the
/// record the callee runs under: this one, or for a recursion the one above. 0 is no record.
const ID: u32 = 0;
const UP: u32 = 4;
const FIRST: u32 = 8;
const NEXT: u32 = 12;
const TARGET: u32 = 16;
const COUNTS: u32 = 24;

/// The size of a record in bytes. Address 0 holds none, so a link of 0 names nothing.
pub const RECORD: u32 = COUNTS + 8 * COUNTERS.len() as u32;

/// The record of the host, above every call it makes.
pub const ROOT: i32 = RECORD as i32;

/// The record above what the instrument itself calls, which no report reads. Its `TARGET` is the
/// path the instrument was called from, where [`made`] counts.
const SCRATCH: i32 = 2 * RECORD as i32;

/// The instrument's globals: the current record and the end of the records.
pub(crate) const GLOBALS: &[i32] = &[ROOT, 3 * RECORD as i32];

/// The pages the memory grows by.
const GROWTH: i32 = 16;

/// The `ID` of function `func`.
pub(crate) fn id(func: u32) -> i32 {
    func as i32 + 1
}

fn at(offset: u32, align: u32) -> MemArg {
    MemArg {
        memory_index: MEMORY,
        ..mem_arg(offset, align)
    }
}

/// Adds the `i64` that `amount` pushes to counter `counter` of the record in local `record`.
pub(crate) fn bump(
    record: u32,
    counter: usize,
    amount: &[Instruction<'static>],
    out: &mut Vec<Instruction<'static>>,
) {
    let at = at(COUNTS + 8 * counter as u32, 3);
    let record = Instruction::LocalGet(record);
    out.extend([record.clone(), record, Instruction::I64Load(at)]);
    out.extend(amount.iter().cloned());
    out.extend([Instruction::I64Add, Instruction::I64Store(at)]);
}

/// Runs `call`, which the instrument makes, under the scratch record, then makes `record`
/// current again.
pub(crate) fn aside(
    record: u32,
    path: u32,
    call: Instruction<'static>,
    out: &mut Vec<Instruction<'static>>,
) {
    use Instruction as I;
    out.extend([
        I::I32Const(SCRATCH),
        I::LocalGet(record),
        I::I32Store(at(TARGET, 2)),
        I::I32Const(SCRATCH),
        I::GlobalSet(path),
        call,
        I::LocalGet(record),
        I::GlobalSet(path),
    ]);
}

/// `std/runtime/memory`'s `site(size)`, before its argument and after it: counts a block of `size` bytes at
/// the path the instrument was called from, and yields the global `site`.
pub(crate) fn made(
    site: u32,
    width: Width,
) -> (Vec<Instruction<'static>>, Vec<Instruction<'static>>) {
    use Instruction as I;
    let from = [I::I32Const(SCRATCH), I::I32Load(at(TARGET, 2))];
    let counter = |k: usize| at(COUNTS + 8 * k as u32, 3);
    let (blocks, bytes) = (counter(BLOCKS), counter(BYTES));
    let mut before = [&from[..], &from].concat();
    before.extend([
        I::I64Load(blocks),
        I::I64Const(1),
        I::I64Add,
        I::I64Store(blocks),
    ]);
    before.extend([&from[..], &from].concat());
    before.push(I::I64Load(bytes));
    // The size is an address, so it may have 64 bits already.
    let mut after = match width {
        Width::W32 => vec![I::I64ExtendI32U],
        Width::W64 => vec![],
    };
    after.extend([I::I64Add, I::I64Store(bytes), I::GlobalGet(site)]);
    (before, after)
}

/// The function `enter(id) -> record`: finds or makes the current record's edge to function
/// `id`, counts a call there, and makes its target current.
pub(crate) fn enter(path: u32) -> Function {
    use Instruction as I;
    let end = path + 1;
    let (id, cur, edge, above) = (0, 1, 2, 3);
    let mut code = vec![
        I::GlobalGet(path),
        I::LocalTee(cur),
        I::I32Load(at(FIRST, 2)),
        I::LocalSet(edge),
        I::Block(BlockType::Empty),
        I::Block(BlockType::Empty),
        I::Loop(BlockType::Empty),
        I::LocalGet(edge),
        I::I32Eqz,
        I::BrIf(1),
        I::LocalGet(edge),
        I::I32Load(at(ID, 2)),
        I::LocalGet(id),
        I::I32Eq,
        I::BrIf(2),
        I::LocalGet(edge),
        I::I32Load(at(NEXT, 2)),
        I::LocalSet(edge),
        I::Br(0),
        I::End,
        I::End,
        // No edge yet: a record at the end, whose target is `id`'s record above, if one is.
        I::GlobalGet(end),
        I::LocalTee(edge),
        I::I32Const(RECORD as i32),
        I::I32Add,
        I::GlobalSet(end),
        I::GlobalGet(end),
        I::MemorySize(MEMORY),
        I::I32Const(16),
        I::I32Shl,
        I::I32GtU,
        I::If(BlockType::Empty),
        I::I32Const(GROWTH),
        I::MemoryGrow(MEMORY),
        I::I32Const(-1),
        I::I32Eq,
        I::If(BlockType::Empty),
        I::Unreachable,
        I::End,
        I::End,
        I::LocalGet(cur),
        I::LocalSet(above),
        I::Block(BlockType::Empty),
        I::Loop(BlockType::Empty),
        I::LocalGet(above),
        I::I32Eqz,
        I::BrIf(1),
        I::LocalGet(above),
        I::I32Load(at(ID, 2)),
        I::LocalGet(id),
        I::I32Eq,
        I::BrIf(1),
        I::LocalGet(above),
        I::I32Load(at(UP, 2)),
        I::LocalSet(above),
        I::Br(0),
        I::End,
        I::End,
    ];
    let mut store = |to: u32, offset: u32, value: &[Instruction<'static>]| {
        code.push(I::LocalGet(to));
        code.extend(value.iter().cloned());
        code.push(I::I32Store(at(offset, 2)));
    };
    store(edge, ID, &[I::LocalGet(id)]);
    store(edge, UP, &[I::LocalGet(cur)]);
    store(edge, NEXT, &[I::LocalGet(cur), I::I32Load(at(FIRST, 2))]);
    store(cur, FIRST, &[I::LocalGet(edge)]);
    let target = [
        I::LocalGet(above),
        I::LocalGet(edge),
        I::LocalGet(above),
        I::Select,
    ];
    store(edge, TARGET, &target);
    code.push(I::End);
    bump(edge, CALLS, &[I::I64Const(1)], &mut code);
    code.extend([
        I::LocalGet(edge),
        I::I32Load(at(TARGET, 2)),
        I::LocalTee(edge),
        I::GlobalSet(path),
        I::LocalGet(edge),
        I::End,
    ]);
    let mut out = Function::new([(3, ValType::I32)]);
    for i in &code {
        out.instruction(i);
    }
    out
}

/// One edge of the call tree, as [`edges`] reads it.
pub struct Edge {
    /// The callee's function index.
    pub func: u32,
    /// The caller's edge in [`edges`]' order; `None` for a call the host made.
    pub up: Option<usize>,
    /// The edge whose record the callee ran under: this one, or for a recursion the one above.
    pub target: usize,
    /// A value per [`COUNTERS`] entry.
    pub counts: [u64; COUNTERS.len()],
}

/// Reads the call tree out of the records' memory `data`, callers before callees. The
/// instrument's own calls are left out.
pub fn edges(data: &[u8]) -> Vec<Edge> {
    let size = RECORD as usize;
    let word = |record: usize, offset: u32, n: usize| -> u64 {
        let at = record * size + offset as usize;
        (data[at..at + n].iter().rev()).fold(0, |v, &b| v << 8 | u64::from(b))
    };
    let link = |record: usize, offset: u32| word(record, offset, 4) as usize;
    let (root, scratch) = (ROOT as usize / size, SCRATCH as usize / size);
    let mut out: Vec<Edge> = Vec::new();
    // A record's place in `out`, which a dropped record has none of. Records are made in order,
    // so a caller's comes before its callees'.
    let mut placed: Vec<Option<usize>> = vec![None; scratch + 1];
    for r in scratch + 1..data.len() / size {
        if link(r, ID) == 0 {
            break;
        }
        let up = link(r, UP) / size;
        let kept = up == root || placed[up].is_some();
        placed.push(kept.then_some(out.len()));
        let (Some(_), Some(target)) = (placed[r], placed[link(r, TARGET) / size]) else {
            continue;
        };
        out.push(Edge {
            func: link(r, ID) as u32 - 1,
            up: placed[up],
            target,
            counts: std::array::from_fn(|k| word(r, COUNTS + 8 * k as u32, 8)),
        });
    }
    out
}
