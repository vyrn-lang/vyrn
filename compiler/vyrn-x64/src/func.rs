//! The code of one function, in one pass over its instructions.
//!
//! The pass holds the module's operand stack as a list of where each value is: a
//! constant, a local, a register, the flags, or a slot of the frame. A value is
//! computed when something needs it, so an operation reads its constants and locals
//! in place. Before a block starts, every value goes to its slot, so all the ways
//! into the end of a block find the same stack.
//!
//! The registers are the target's: two always hold the start of the memory and the
//! instance, and two hold nothing between two instructions.

use crate::choose::chosen;
use crate::homes::{self, is_float, Home, Homes};
use crate::inline;
use crate::lives::{join, split};
use crate::lost::Lost;
use crate::module::Module;
use crate::near::near;
use crate::once::{makes, once};
use crate::reach::{reach, shift, MEMORY};
use crate::sink::sink;
use crate::target::{
    Alu, Cond, Float, FloatOp, Frame, Label, Lane, Mem, Narrow, Reg, Reloc, Round, Shift, Size,
    Target, Xmm,
};
use crate::tidy::tidy;
use wasmparser::{BlockType, MemArg, Operator, ValType};

/// The most operations of a loop's test that is written twice.
const HEAD: usize = 12;
/// The most operations after a block that are written at a jump to its end.
const AHEAD: usize = 6;
/// What the module's code calls beside its functions. `runtime.rs` writes their code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Helper {
    Unreachable,
    DivideByZero,
    Overflow,
    Copy,
    Fill,
    Grow,
}

impl Helper {
    pub const ALL: [Helper; 6] = [
        Helper::Unreachable,
        Helper::DivideByZero,
        Helper::Overflow,
        Helper::Copy,
        Helper::Fill,
        Helper::Grow,
    ];

    /// The symbol, after those of the module's `funcs` functions.
    pub fn symbol(self, m: &Module) -> u32 {
        (m.imports.len() + m.funcs.len()) as u32 + self as u32
    }
}

/// A condition the flags hold. Equal floats need two flags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    Is(Cond),
    FloatsEqual,
    FloatsDiffer,
}

impl Test {
    pub fn inverse(self) -> Test {
        match self {
            Test::Is(c) => Test::Is(c.inverse()),
            Test::FloatsEqual => Test::FloatsDiffer,
            Test::FloatsDiffer => Test::FloatsEqual,
        }
    }
}

/// Where a value is. One of 32 bits has zeros above them wherever it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum At {
    /// The bits of a number.
    Const(i64),
    Wide(u128),
    Local(u32),
    Reg(Reg),
    Xmm(Xmm),
    Flags(Test),
    /// The slot of its place on the stack.
    Slot(u32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Value {
    pub at: At,
    pub ty: ValType,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Loop,
    /// The label is the `else`, until that comes.
    If(Label),
}

struct Block {
    kind: Kind,
    /// The place of its `else` or `end`, whichever comes next; 0 where nothing asks for it.
    end: usize,
    /// Of a loop that starts with a test: where that starts, the jump that ends it, and
    /// the code after.
    head: Option<(usize, usize, Label)>,
    height: usize,
    results: Vec<ValType>,
    label: Label,
    /// Whether something reaches the end.
    reached: bool,
    /// Where its result leads, if that is only a condition.
    fork: Option<Fork>,
}

/// A block whose result only decides a branch after it: each way to its end jumps to
/// where that value leads, and the value is never made.
#[derive(Clone, Copy)]
struct Fork {
    /// Where a value other than 0 leads, and 0.
    ways: [Label; 2],
    /// Which of them comes right after the block.
    next: Option<usize>,
    /// The place of the block's end.
    end: usize,
    then: Then,
    /// Whether the `else` holds only a constant, so that the test jumps past it.
    short: bool,
}

/// What a [`Fork`]'s value decides.
#[derive(Clone, Copy)]
enum Then {
    /// The `if` at this place.
    If(usize),
    /// The jump at this place.
    Jump(usize),
    /// The fork around it.
    Out,
}

impl Fork {
    fn way(&self, c: i64) -> Label {
        self.ways[usize::from(c == 0)]
    }
}

pub struct Gen<'m, 'a, T> {
    /// The registers of values on the way.
    temps: &'static [Reg],
    m: &'m Module<'a>,
    pub(crate) a: T,
    locals: Vec<ValType>,
    homes: Vec<Home>,
    /// The locals to save around a call, by its place, as [`homes::Homes::around`].
    around: Vec<(u32, u32, u32)>,
    /// The place of the operation being written.
    at: u32,
    pub(crate) stack: Vec<Value>,
    blocks: Vec<Block>,
    /// The temporaries that hold a value, by number.
    ints: u32,
    floats: u32,
    /// The bytes of a slot, 16 where the function has a vector.
    unit: i32,
    /// Where the slots of locals start, after the outgoing arguments, and where those
    /// of the stack do.
    local_slots: i32,
    slots: i32,
    deepest: usize,
    /// The home the next instruction writes this one's result to.
    pub(crate) hint: Home,
    traps: Vec<(Label, Helper)>,
    colds: Vec<Cold>,
    lost: Lost,
    /// Whether the function has a table of jumps.
    tables: bool,
    dead: bool,
}

/// An arm after which the program ends: its operations, where the jump to it goes, and the
/// stack and the blocks there.
struct Cold {
    from: usize,
    to: usize,
    label: Label,
    stack: Vec<Value>,
    blocks: Vec<Block>,
}

#[derive(Default)]
pub struct Code {
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
    /// What its start does to the stack, in order; nothing for a function that calls
    /// none and keeps nothing.
    pub frame: Vec<Step>,
}

/// One step of a function's start, and where the code behind it begins.
#[derive(Clone, Copy)]
pub struct Step {
    pub end: u32,
    pub what: Stack,
}

#[derive(Clone, Copy)]
pub enum Stack {
    Push(Reg),
    Room(i32),
}

pub(crate) fn size(t: ValType) -> Size {
    if t == ValType::I32 {
        Size::B4
    } else {
        Size::B8
    }
}

pub(crate) fn float(t: ValType) -> Float {
    if t == ValType::F32 {
        Float::F32
    } else {
        Float::F64
    }
}

/// The number of whole values among `types`.
fn ints(types: &[ValType]) -> usize {
    types.iter().filter(|t| !is_float(**t)).count()
}

/// The number of arguments of `params` on the stack.
fn on_stack<T: Target>(params: &[ValType]) -> Result<usize, String> {
    let floats = params.iter().filter(|t| is_float(**t)).count();
    if floats > usize::from(T::FLOAT_TEMPS) {
        return Err(format!("a call with {floats} float arguments"));
    }
    Ok((params.len() - floats).saturating_sub(T::ARGS.len()))
}

/// Writes the module's own function `k`.
pub fn compile<T: Target>(m: &Module, k: usize) -> Result<Code, String> {
    let ty = &m.types[m.funcs[k] as usize];
    let (mut locals, ops) = inline::body(m, k)?;
    let ops = once(ops, &mut locals, ty.params().len(), |f| m.reads(f));
    let ops = split(ops, &mut locals, ty.params().len());
    let ops = tidy(ops, locals.len(), ty.params().len());
    let ops = sink(ops, locals.len(), ty.params().len());
    let ops = if m.wide {
        near(ops, locals.len(), ty.params().len())
    } else {
        ops
    };
    let mut ops = chosen(ops, &mut locals);
    if m.wide && !T::BOTH {
        ops = reach(ops, &mut locals);
    }
    let ops = join(ops, &locals, ty.params().len());
    let mut ends: Vec<u32> = Vec::new();
    let mut open = Vec::new();
    let mut out = 0;
    // The most whole arguments of the function and of what it calls.
    let mut most = ints(ty.params());
    let mut calls = false;
    let mut vector = locals.contains(&ValType::V128);
    for (at, op) in ops.iter().enumerate() {
        ends.push(0);
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => open.push(at),
            Operator::Else => {
                let start = open.pop().ok_or("an `else` with no `if`")?;
                ends[start] = at as u32;
                open.push(at);
            }
            Operator::End => {
                if let Some(start) = open.pop() {
                    ends[start] = at as u32;
                }
            }
            Operator::Call { function_index } => {
                let t = m.func_type(*function_index);
                out = out.max(on_stack::<T>(t.params())?);
                most = most.max(ints(t.params())).max(ints(t.results()));
                vector |= t.results().contains(&ValType::V128);
                calls = true;
            }
            Operator::MemoryGrow { .. }
            | Operator::MemoryCopy { .. }
            | Operator::MemoryFill { .. } => calls = true,
            // Every other vector comes from one of these.
            Operator::V128Load { .. }
            | Operator::V128Const { .. }
            | Operator::I8x16Splat
            | Operator::I16x8Splat
            | Operator::I32x4Splat
            | Operator::I64x2Splat
            | Operator::F32x4Splat
            | Operator::F64x2Splat => vector = true,
            _ => {}
        }
    }
    // Where no call takes an argument in them, the last two temporaries hold locals.
    let few = most < 4 && ints(ty.results()) < 4;
    let (temps, start) = T::temps(few);
    let of = &T::LOCALS;
    let lost = Lost::of(&ops, &ends);
    let found: Homes = homes::find(&ops, &lost, &locals, ty.params().len(), of, start);
    let unit = if vector { 16 } else { 8 };
    let first = (8 * out as i32 + unit - 1) & -unit;
    let mut g = Gen {
        m,
        a: T::default(),
        locals,
        homes: found.of,
        temps,
        around: found.around,
        at: 0,
        stack: Vec::new(),
        blocks: Vec::new(),
        ints: 0,
        floats: 0,
        unit,
        local_slots: first,
        slots: first + unit * found.slots as i32,
        deepest: 0,
        hint: Home::None,
        traps: Vec::new(),
        colds: Vec::new(),
        lost,
        tables: false,
        dead: false,
    };
    for &l in &found.zero {
        g.zero(g.homes[l as usize]);
    }
    let leave = g.a.label();
    g.blocks.push(Block {
        kind: Kind::Block,
        end: 0,
        head: None,
        height: 0,
        results: ty.results().to_vec(),
        label: leave,
        reached: false,
        fork: None,
    });
    g.tables = ops.iter().any(|o| matches!(o, Operator::BrTable { .. }));
    g.run(&ops, &ends, 0, ops.len())?;
    // What the function leaves by goes here, once its frame is known.
    let leave = g.a.mark();
    while let Some(c) = g.colds.pop() {
        g.cold(&ops, &ends, c)?;
    }

    // The frame is known only now, so the code around the body comes last.
    let mut saved: Vec<Reg> = Vec::new();
    let mut kept: Vec<Xmm> = Vec::new();
    for h in &g.homes {
        match h {
            h if homes::is_lost(of, *h) => {}
            Home::Int(r) if !saved.contains(r) => saved.push(*r),
            Home::Float(x) if !kept.contains(x) => kept.push(*x),
            _ => {}
        }
    }
    let f = Frame {
        saved: &saved,
        kept: &kept,
        above: g.slots + unit * g.deepest as i32,
        calls,
    };
    let frame = T::frame(&f);
    let mut out = T::default();
    out.leave(&f, frame);
    for (l, h) in std::mem::take(&mut g.traps) {
        g.a.bind(l);
        g.a.call(h.symbol(m));
    }
    g.a.insert(leave, &out.finish()?.0);
    let homes = std::mem::take(&mut g.homes);
    let (body, relocs) = g.a.finish()?;

    let mut a = T::default();
    let steps = a.enter(&f, frame);
    let stack = Mem::at(T::STACK, 0);
    let slot = |k: u32| Mem {
        disp: first + unit * k as i32,
        ..stack
    };
    let (mut ints, mut floats) = (0, 0);
    for (p, t) in ty.params().iter().enumerate() {
        if is_float(*t) {
            let from = Xmm(floats);
            floats += 1;
            match homes[p] {
                Home::Float(x) => a.fmov(x, from),
                Home::Slot(k) if *t == ValType::V128 => a.vstore(slot(k), from),
                Home::Slot(k) => a.fstore(float(*t), slot(k), from),
                _ => {}
            }
            continue;
        }
        let from = match T::ARGS.get(ints) {
            Some(r) => *r,
            None => {
                let up = T::first_argument(&f, frame) + 8 * (ints - T::ARGS.len()) as i32;
                a.load(Size::B8, T::ROOM, Mem { disp: up, ..stack });
                T::ROOM
            }
        };
        ints += 1;
        match homes[p] {
            Home::Int(r) => a.mov(Size::B8, r, from),
            Home::Slot(k) => a.store(Size::B8, slot(k), from),
            _ => {}
        }
    }
    let (mut bytes, _) = a.finish()?;
    let start = bytes.len() as u32;
    bytes.extend(body);
    let relocs = relocs
        .into_iter()
        .map(|r| Reloc {
            at: r.at + start,
            ..r
        })
        .collect();
    Ok(Code {
        bytes,
        relocs,
        frame: steps,
    })
}

/// Where the test at the start of the loop at `at` ends: at a jump out of the loop, a few
/// operations on that only find its condition.
fn head(ops: &[Operator], at: usize) -> Option<usize> {
    for (k, op) in ops.iter().enumerate().skip(at + 1).take(HEAD) {
        match op {
            Operator::BrIf { relative_depth } => return (*relative_depth > 0).then_some(k),
            // Where such a test fails, the loop goes on at its start and tests again.
            Operator::If {
                blockty: BlockType::Empty,
            } => {
                let sets = |op: &Operator| {
                    matches!(op, Operator::LocalSet { .. } | Operator::LocalTee { .. })
                };
                return (!ops[at + 1..k].iter().any(sets)).then_some(k);
            }
            Operator::LocalGet { .. }
            | Operator::LocalSet { .. }
            | Operator::LocalTee { .. }
            | Operator::I32Const { .. }
            | Operator::I64Const { .. }
            | Operator::I32Load { .. }
            | Operator::I64Load { .. }
            | Operator::I32Load8U { .. }
            | Operator::I32Add
            | Operator::I64Add
            | Operator::I32Sub
            | Operator::I64Sub
            | Operator::I32Eqz
            | Operator::I64Eqz
            | Operator::I32Eq
            | Operator::I32Ne
            | Operator::I32LtS
            | Operator::I32LtU
            | Operator::I32GtS
            | Operator::I32GtU
            | Operator::I32LeS
            | Operator::I32LeU
            | Operator::I32GeS
            | Operator::I32GeU
            | Operator::I64Eq
            | Operator::I64Ne
            | Operator::I64LtS
            | Operator::I64LtU
            | Operator::I64GtS
            | Operator::I64GtU
            | Operator::I64LeS
            | Operator::I64LeU
            | Operator::I64GeS
            | Operator::I64GeU => {}
            _ => return None,
        }
    }
    None
}

impl<T: Target> Gen<'_, '_, T> {
    /// Writes the operations from `from` to `to`.
    fn run(
        &mut self,
        ops: &[Operator],
        ends: &[u32],
        from: usize,
        to: usize,
    ) -> Result<(), String> {
        let mut skip = 0u32;
        let mut done = from;
        for (at, op) in ops.iter().enumerate().take(to).skip(from) {
            if at < done {
                continue;
            }
            if self.dead {
                match op {
                    Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                        skip += 1
                    }
                    Operator::End if skip > 0 => {
                        skip -= 1;
                        continue;
                    }
                    Operator::Else if skip > 0 => continue,
                    Operator::Else | Operator::End => {}
                    _ => continue,
                }
                if skip > 0 {
                    continue;
                }
            }
            let next = ops.get(at + 1);
            match op {
                // What ends here goes on there anyway.
                Operator::Br { relative_depth: 0 }
                    if matches!(next, Some(Operator::End))
                        && self.blocks.last().is_some_and(|b| b.kind != Kind::Loop) =>
                {
                    continue;
                }
                Operator::Block {
                    blockty: BlockType::Type(ValType::I32),
                }
                | Operator::If {
                    blockty: BlockType::Type(ValType::I32),
                } if !self.dead && !self.tables => {
                    done = self.open_fork(ops, ends, at)?;
                    if done > at {
                        continue;
                    }
                }
                Operator::Else | Operator::End => {
                    if let Some(fork) = self.blocks.last().and_then(|b| b.fork) {
                        done = self.end_fork(ops, ends, at, fork)?;
                        continue;
                    }
                }
                Operator::Br { relative_depth }
                    if self.turn(ops, *relative_depth)? || self.ahead(ops, *relative_depth)? =>
                {
                    continue
                }
                Operator::I32Shl | Operator::I64Shl | Operator::I32Mul | Operator::I64Mul => {
                    done = self.scaled(ops, at)?;
                    if done == at && T::FUSED {
                        done = self.fused(ops, at)?;
                    }
                    if done > at {
                        continue;
                    }
                }
                _ => {}
            }
            if let Some(past) = self.defer(ops, ends, at)? {
                done = past;
                continue;
            }
            self.hint_for(next);
            self.at = at as u32;
            self.op(op)?;
            match op {
                Operator::Block { .. } | Operator::If { .. } | Operator::Else => {
                    self.blocks.last_mut().expect("the block").end = ends[at] as usize;
                    let around = self.blocks.len().checked_sub(2).map(|k| &self.blocks[k]);
                    if let Some((_, _, body)) = around.and_then(|b| b.head).filter(|h| h.1 == at) {
                        self.a.bind(body);
                    }
                }
                Operator::Loop { .. } => {
                    let head = head(ops, at);
                    let body = self.a.label();
                    let b = self.blocks.last_mut().expect("the loop");
                    b.head = head.map(|h| (at + 1, h, body));
                }
                Operator::BrIf { .. } => {
                    let b = self.blocks.last().expect("an open block");
                    if let Some((_, _, body)) = b.head.filter(|h| h.1 == at) {
                        self.a.bind(body);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Leaves an arm of the `if` or `else` at `at` for the end of the function if no way
    /// leads out of it, so that the code which goes on has no jump over it. Gives where
    /// that code starts.
    fn defer(
        &mut self,
        ops: &[Operator],
        ends: &[u32],
        at: usize,
    ) -> Result<Option<usize>, String> {
        let to = ends[at] as usize;
        match &ops[at] {
            _ if self.dead || self.lost.is(at) => Ok(None),
            Operator::If { blockty } if self.parts(ops, at + 1, to, 1) => {
                // No turn of a loop goes to an arm that stands elsewhere.
                if let Some(b) = self.blocks.last_mut() {
                    b.head = b.head.filter(|h| h.1 != at);
                }
                let t = self.condition();
                self.spill_below(0);
                let label = self.a.label();
                self.jump_if(t, label);
                self.open(Kind::Block, blockty)?;
                self.put_off(ops, at + 1, to, label);
                if matches!(ops[to], Operator::Else) {
                    self.blocks.last_mut().expect("the block").end = ends[to] as usize;
                } else {
                    self.blocks.pop();
                }
                Ok(Some(to + 1))
            }
            // What is left of a block after a jump to its end.
            Operator::BrIf { relative_depth: 0 } => {
                let b = self.blocks.last().expect("an open block");
                let to = b.end;
                let plain = b.kind != Kind::Loop && b.results.is_empty() && b.fork.is_none();
                if !plain || to <= at + 1 || !self.parts(ops, at + 1, to, 0) {
                    return Ok(None);
                }
                let t = self.condition();
                let label = self.a.label();
                self.jump_if(t.inverse(), label);
                self.put_off(ops, at + 1, to, label);
                Ok(Some(to))
            }
            Operator::Else if self.parts(ops, at + 1, to, 0) => {
                let b = self.blocks.last_mut().expect("the `if`");
                let Kind::If(label) = b.kind else {
                    return Err("an `else` with no `if`".into());
                };
                b.kind = Kind::Block;
                let height = b.height;
                let (stack, ints, floats) = (self.stack.clone(), self.ints, self.floats);
                self.stack.truncate(height);
                self.put_off(ops, at + 1, to, label);
                (self.stack, self.ints, self.floats) = (stack, ints, floats);
                Ok(Some(to))
            }
            _ => Ok(None),
        }
    }

    /// Whether the program ends after the arm from `from` to `to`, and each way out of the
    /// arm is a jump without values. `more` blocks around the arm are still to open.
    fn parts(&self, ops: &[Operator], from: usize, to: usize, more: u32) -> bool {
        // An arm that runs on past its end has no jump to what comes next, even if the
        // program ends there.
        let leaves = matches!(
            ops[to - 1],
            Operator::Unreachable | Operator::Br { .. } | Operator::BrTable { .. }
        );
        if !leaves || !self.lost.is(from) {
            return false;
        }
        let mut depth = more;
        ops[from..to].iter().all(|op| {
            match op {
                Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => depth += 1,
                Operator::End => depth -= 1,
                Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                    // A jump to the end of the arm would not end the program.
                    let Some(out) = relative_depth.checked_sub(depth) else {
                        return true;
                    };
                    let b = &self.blocks[self.blocks.len() - 1 - out as usize];
                    return b.results.is_empty() && b.fork.is_none() && b.kind != Kind::Loop;
                }
                Operator::BrTable { .. } | Operator::Return => return false,
                _ => {}
            }
            true
        })
    }

    /// Leaves the arm from `from` to `to`, which starts at `label`, for the end.
    fn put_off(&mut self, ops: &[Operator], from: usize, to: usize, label: Label) {
        let mut depth = 0;
        for op in &ops[from..to] {
            match op {
                Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => depth += 1,
                Operator::End => depth -= 1,
                Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                    if let Some(out) = relative_depth.checked_sub(depth) {
                        self.target(out);
                    }
                }
                _ => {}
            }
        }
        let around = |b: &Block| Block {
            kind: Kind::Block,
            end: 0,
            head: None,
            height: b.height,
            results: b.results.clone(),
            label: b.label,
            reached: false,
            fork: None,
        };
        self.colds.push(Cold {
            from,
            to,
            label,
            stack: self.stack.clone(),
            blocks: self.blocks.iter().map(around).collect(),
        });
    }

    /// Writes an arm that was left for the end.
    fn cold(&mut self, ops: &[Operator], ends: &[u32], c: Cold) -> Result<(), String> {
        self.a.bind(c.label);
        self.stack = c.stack;
        self.blocks = c.blocks;
        self.recount();
        self.dead = false;
        self.run(ops, ends, c.from, c.to)
    }

    /// Lets the next result go to the local that `next` puts it in.
    fn hint_for(&mut self, next: Option<&Operator>) {
        self.hint = match next {
            Some(Operator::LocalSet { local_index } | Operator::LocalTee { local_index }) => {
                match self.homes[*local_index as usize] {
                    h @ (Home::Int(_) | Home::Float(_)) => h,
                    _ => Home::None,
                }
            }
            _ => Home::None,
        };
    }

    /// Jumps back to the loop `depth` levels out by its test, written once more: a turn
    /// then takes one jump, not two. Gives whether the loop has such a test.
    fn turn(&mut self, ops: &[Operator], depth: u32) -> Result<bool, String> {
        let k = self.blocks.len() - 1 - depth as usize;
        let Some((from, to, body)) = self.blocks[k].head else {
            return Ok(false);
        };
        let out = match ops[to] {
            Operator::BrIf { relative_depth } => {
                let (out, 0) = self.target(depth + relative_depth) else {
                    return Ok(false);
                };
                out
            }
            _ => k,
        };
        for at in from..to {
            self.hint_for(ops.get(at + 1));
            self.op(&ops[at])?;
        }
        let t = self.condition();
        let stays = if out == k { t } else { t.inverse() };
        self.jump_if(stays, body);
        let out = self.blocks[out].label;
        self.a.jmp(out);
        self.dead = true;
        Ok(true)
    }

    /// Writes what comes after the block `depth` levels out in place of a jump there, if
    /// that is at most [`AHEAD`] operations on locals and a jump on: the end of a loop's
    /// turn, which adds to its counter. Gives whether it did.
    fn ahead(&mut self, ops: &[Operator], depth: u32) -> Result<bool, String> {
        let k = self.blocks.len() - 1 - depth as usize;
        let b = &self.blocks[k];
        let (from, height) = (b.end + 1, b.height);
        let plain = b.kind == Kind::Block && b.results.is_empty() && b.fork.is_none();
        if b.end == 0 || !plain || !matches!(ops[b.end], Operator::End) {
            return Ok(false);
        }
        let simple = |op: &&Operator| {
            makes(op).is_some()
                || matches!(op, Operator::LocalSet { .. } | Operator::LocalTee { .. })
        };
        let n = ops[from..]
            .iter()
            .take(AHEAD + 1)
            .take_while(simple)
            .count();
        let Some(Operator::Br { relative_depth }) = ops.get(from + n).filter(|_| n <= AHEAD) else {
            return Ok(false);
        };
        // The code after the jump still has the values under the block, which the jump on
        // may take.
        let stack = self.stack.clone();
        self.stack.truncate(height);
        self.recount();
        let inside = self.blocks.split_off(k);
        for at in from..from + n {
            self.hint_for(ops.get(at + 1));
            self.op(&ops[at])?;
        }
        if !self.turn(ops, *relative_depth)? {
            self.op(&ops[from + n])?;
        }
        self.blocks.extend(inside);
        self.stack = stack;
        self.recount();
        Ok(true)
    }

    /// Where the value of the block at `at` leads, if it only decides a branch.
    fn fork(&mut self, ops: &[Operator], ends: &[u32], at: usize) -> Option<Fork> {
        let mut end = ends[at] as usize;
        if matches!(ops[at], Operator::If { .. }) {
            end = ends[end] as usize;
        }
        let mut to = end + 1;
        while matches!(ops.get(to), Some(Operator::I32Eqz)) {
            to += 1;
        }
        let turned = (to - end - 1) % 2;
        let mut ways = [self.a.label(), self.a.label()];
        let around = match ops.get(to)? {
            Operator::If { .. } => {
                return Some(Fork {
                    ways,
                    next: Some(turned),
                    end,
                    then: Then::If(to),
                    short: false,
                })
            }
            Operator::BrIf { relative_depth } => {
                let k = self.blocks.len() - 1 - *relative_depth as usize;
                if self.blocks[k].kind != Kind::Loop && !self.blocks[k].results.is_empty() {
                    return None;
                }
                let (k, _) = self.target(*relative_depth);
                ways[turned] = self.blocks[k].label;
                return Some(Fork {
                    ways,
                    next: Some(1 - turned),
                    end,
                    then: Then::Jump(to),
                    short: false,
                });
            }
            Operator::Else | Operator::End => 0,
            Operator::Br { relative_depth } => *relative_depth as usize,
            _ => return None,
        };
        let k = self.blocks.len() - 1 - around;
        let out = self.blocks[k].fork?;
        self.blocks[k].reached = true;
        Some(Fork {
            ways: [out.ways[turned], out.ways[1 - turned]],
            next: None,
            end,
            then: Then::Out,
            short: false,
        })
    }

    /// Opens the block at `at` if its value only decides a branch, and gives the place of
    /// what comes next, or `at` if the value is used otherwise.
    fn open_fork(&mut self, ops: &[Operator], ends: &[u32], at: usize) -> Result<usize, String> {
        let Some(mut fork) = self.fork(ops, ends, at) else {
            return Ok(at);
        };
        let ty = BlockType::Type(ValType::I32);
        if matches!(ops[at], Operator::Block { .. }) {
            self.keep_flags();
            self.spill_below(0);
            self.open(Kind::Block, &ty)?;
            self.blocks.last_mut().expect("the block").fork = Some(fork);
            return Ok(at + 1);
        }
        let t = self.condition();
        self.spill_below(0);
        let other = ends[at] as usize;
        let mut from = at + 1;
        let kind = match (&ops[at + 1], &ops[other + 1]) {
            (Operator::I32Const { value }, _) if at + 2 == other => {
                self.jump_if(t, fork.way((*value).into()));
                from = other + 1;
                Kind::Block
            }
            (_, Operator::I32Const { value }) if other + 2 == fork.end => {
                let l = fork.way((*value).into());
                self.jump_if(t.inverse(), l);
                fork.short = true;
                Kind::If(l)
            }
            _ => {
                let l = self.a.label();
                self.jump_if(t.inverse(), l);
                Kind::If(l)
            }
        };
        self.open(kind, &ty)?;
        let b = self.blocks.last_mut().expect("the block");
        b.reached = from > at + 1 || fork.short;
        b.fork = Some(fork);
        Ok(from)
    }

    /// Ends the arm of a fork at `at`, and gives the place of what comes next.
    fn end_fork(
        &mut self,
        ops: &[Operator],
        ends: &[u32],
        at: usize,
        fork: Fork,
    ) -> Result<usize, String> {
        let last = at == fork.end || fork.short;
        if !self.dead {
            self.decide(fork, if last { fork.next } else { None });
            self.blocks.last_mut().expect("the fork").reached = true;
        }
        let b = self.blocks.last_mut().expect("the fork");
        self.stack.truncate(b.height);
        if !last {
            let Kind::If(other) = b.kind else {
                return Err("an `else` with no `if`".into());
            };
            b.kind = Kind::Block;
            self.a.bind(other);
            self.recount();
            self.dead = false;
            return Ok(at + 1);
        }
        self.dead = !b.reached;
        self.blocks.pop();
        self.recount();
        if self.dead {
            return Ok(fork.end + 1);
        }
        if let Some(next) = fork.next {
            self.a.bind(fork.ways[next]);
        }
        match fork.then {
            Then::Out => {
                self.dead = true;
                Ok(fork.end + 1)
            }
            Then::Jump(to) => Ok(to + 1),
            Then::If(to) => {
                let Operator::If { blockty } = &ops[to] else {
                    return Err("a branch that is no `if`".into());
                };
                let other = fork.ways[1 - fork.next.unwrap_or(0)];
                let around = match blockty {
                    BlockType::Type(ValType::I32) => self.fork(ops, ends, to),
                    _ => None,
                };
                self.open(Kind::If(other), blockty)?;
                self.blocks.last_mut().expect("the `if`").fork = around;
                Ok(to + 1)
            }
        }
    }

    /// Jumps to where the last value leads in `fork`, unless that is the place `next`.
    fn decide(&mut self, fork: Fork, next: Option<usize>) {
        let [yes, no] = fork.ways;
        if let Some(At::Const(c)) = self.stack.last().map(|v| v.at) {
            self.pop();
            if next != Some(usize::from(c == 0)) {
                self.a.jmp(fork.way(c));
            }
            return;
        }
        let t = self.condition();
        if next == Some(0) {
            return self.jump_if(t.inverse(), no);
        }
        self.jump_if(t, yes);
        if next.is_none() {
            self.a.jmp(no);
        }
    }

    /// Writes `base + (index << k)`, or a product in the shift's place, which is at `at`, as
    /// one instruction. Gives the
    /// place after it, or `at` if the code there is something else.
    fn scaled(&mut self, ops: &[Operator], at: usize) -> Result<usize, String> {
        let ty = match ops[at] {
            Operator::I32Shl | Operator::I32Mul => ValType::I32,
            _ => ValType::I64,
        };
        let adds = |k: usize| match ops.get(k) {
            Some(Operator::I32Add) => ty == ValType::I32,
            Some(Operator::I64Add) => ty == ValType::I64,
            _ => false,
        };
        let times = matches!(ops[at], Operator::I32Mul | Operator::I64Mul);
        let by = match self.stack.last().map(|v| v.at) {
            Some(At::Const(c @ 1..=3)) if !times => c as u8,
            Some(At::Const(c @ (2 | 4 | 8))) if times => c.trailing_zeros() as u8,
            _ => return Ok(at),
        };
        let past = if adds(at + 1) {
            let base = self.stack.len().checked_sub(3).map(|k| self.stack[k].at);
            if !matches!(base, Some(b) if !matches!(b, At::Const(_))) {
                return Ok(at);
            }
            self.pop();
            at + 2
        } else if matches!(ops.get(at + 1), Some(Operator::LocalGet { .. })) && adds(at + 2) {
            self.pop();
            self.op(&ops[at + 1])?;
            let top = self.stack.len() - 1;
            self.stack.swap(top, top - 1);
            at + 3
        } else {
            return Ok(at);
        };
        self.hint_for(ops.get(past));
        let (index, base) = (self.pop(), self.pop());
        let b = self.int(index);
        let a = self.int(base);
        let to = self.result(Some(a));
        self.a.scaled(size(ty), to, a, b, by);
        self.done(a, to);
        self.done(b, to);
        self.push(to, ty);
        Ok(past)
    }

    /// Writes `c + a * b` or `c - a * b`, whose product is at `at`, as one instruction. Gives
    /// the place after it, or `at` if the code there is something else.
    fn fused(&mut self, ops: &[Operator], at: usize) -> Result<usize, String> {
        use Operator as O;
        let simple = |v: &Value| matches!(v.at, At::Const(c) if c.count_ones() <= 1);
        let sub = match (&ops[at], ops.get(at + 1)) {
            (O::I32Mul, Some(O::I32Add)) | (O::I64Mul, Some(O::I64Add)) => false,
            (O::I32Mul, Some(O::I32Sub)) | (O::I64Mul, Some(O::I64Sub)) => true,
            _ => return Ok(at),
        };
        let [.., c, a, b] = self.stack[..] else {
            return Ok(at);
        };
        if matches!(c.at, At::Const(_)) || simple(&a) || simple(&b) {
            return Ok(at);
        }
        self.hint_for(ops.get(at + 2));
        self.stack.truncate(self.stack.len() - 3);
        let [b, a, r] = [b, a, c].map(|v| self.int(v));
        let to = self.result(Some(r));
        self.a.multiply_add(sub, size(c.ty), to, a, b, r);
        for r in [r, a, b] {
            self.done(r, to);
        }
        self.push(to, c.ty);
        Ok(at + 2)
    }

    // The registers of values.

    pub(crate) fn slot(&self, k: u32) -> Mem {
        Mem::at(T::STACK, self.slots + self.unit * k as i32)
    }

    fn local_slot(&self, k: u32) -> Mem {
        Mem::at(T::STACK, self.local_slots + self.unit * k as i32)
    }

    fn zero(&mut self, h: Home) {
        match h {
            Home::Int(r) => self.a.zero(r),
            Home::Float(x) => self.a.fzero(x),
            Home::Slot(k) => {
                let to = self.local_slot(k);
                self.a.store_imm(Size::B8, to, 0);
                if self.unit == 16 {
                    let high = Mem {
                        disp: to.disp + 8,
                        ..to
                    };
                    self.a.store_imm(Size::B8, high, 0);
                }
            }
            Home::None => {}
        }
    }

    /// Moves the value at `k` of the stack to its slot. It keeps the flags.
    fn spill(&mut self, k: usize) {
        let v = self.stack[k];
        let to = self.slot(k as u32);
        match v.at {
            At::Const(_) | At::Wide(_) | At::Slot(_) => return,
            At::Reg(r) => {
                self.a.store(Size::B8, to, r);
                self.free(r);
            }
            At::Xmm(x) => {
                self.store_float(v.ty, to, x);
                self.free_float(x);
            }
            At::Local(_) if is_float(v.ty) => {
                self.read_float(v, T::FLOAT_ROOM);
                self.store_float(v.ty, to, T::FLOAT_ROOM);
            }
            At::Local(_) => {
                self.read(v, T::ROOM);
                self.a.store(Size::B8, to, T::ROOM);
            }
            At::Flags(_) => unreachable!("the flags outlive an instruction"),
        }
        self.stack[k].at = At::Slot(k as u32);
        self.deepest = self.deepest.max(k + 1);
    }

    pub(crate) fn store_float(&mut self, t: ValType, to: Mem, x: Xmm) {
        if t == ValType::V128 {
            self.a.vstore(to, x);
        } else {
            self.a.fstore(float(t), to, x);
        }
    }

    /// Moves every value below the top `n` to its slot.
    fn spill_below(&mut self, n: usize) {
        for k in 0..self.stack.len() - n {
            self.spill(k);
        }
    }

    /// As [`Gen::spill_below`], but a local stays where it is if a call keeps it.
    fn spill_temps_below(&mut self, n: usize) {
        for k in 0..self.stack.len() - n {
            let lost = match self.stack[k].at {
                At::Reg(_) | At::Xmm(_) => true,
                At::Local(l) => homes::is_lost(&T::LOCALS, self.homes[l as usize]),
                _ => false,
            };
            if lost {
                self.spill(k);
            }
        }
    }

    pub(crate) fn free(&mut self, r: Reg) {
        if self.is_temp(r) {
            self.ints &= !(1 << r.0);
        }
    }

    pub(crate) fn free_float(&mut self, x: Xmm) {
        self.floats &= !(1 << x.0);
    }

    pub(crate) fn is_temp(&self, r: Reg) -> bool {
        self.temps.contains(&r)
    }

    pub(crate) fn alloc(&mut self) -> Reg {
        if let Some(r) = self
            .temps
            .iter()
            .copied()
            .find(|r| self.ints >> r.0 & 1 == 0)
        {
            self.ints |= 1 << r.0;
            return r;
        }
        let deep = |v: &Value| matches!(v.at, At::Reg(r) if self.is_temp(r));
        let k = self.stack.iter().position(deep);
        let k = k.expect("an instruction holds fewer values than there are registers");
        let At::Reg(r) = self.stack[k].at else {
            unreachable!()
        };
        self.spill(k);
        self.ints |= 1 << r.0;
        r
    }

    pub(crate) fn alloc_float(&mut self) -> Xmm {
        if let Some(x) = (0..T::FLOAT_TEMPS).find(|x| self.floats >> x & 1 == 0) {
            self.floats |= 1 << x;
            return Xmm(x);
        }
        let deep = |v: &Value| matches!(v.at, At::Xmm(x) if x.0 < T::FLOAT_TEMPS);
        let k = self.stack.iter().position(deep);
        let k = k.expect("an instruction holds fewer values than there are registers");
        let At::Xmm(x) = self.stack[k].at else {
            unreachable!()
        };
        self.spill(k);
        self.floats |= 1 << x.0;
        x
    }

    /// Takes the temporary `r`. No value outside the stack may be in it.
    pub(crate) fn claim(&mut self, r: Reg) {
        if self.ints >> r.0 & 1 != 0 {
            let k = self.stack.iter().position(|v| v.at == At::Reg(r));
            self.spill(k.expect("a value on the stack holds the register"));
        }
        self.ints |= 1 << r.0;
    }

    /// Puts a value in `to`. It keeps the flags.
    pub(crate) fn read(&mut self, v: Value, to: Reg) {
        match v.at {
            At::Const(c) => self.a.mov_imm(to, c),
            At::Reg(r) if r == to => {}
            At::Reg(r) => self.a.mov(size(v.ty), to, r),
            At::Slot(k) => self.a.load(Size::B8, to, self.slot(k)),
            At::Flags(t) => self.a.set(t, to),
            At::Local(l) => match self.homes[l as usize] {
                Home::Int(r) if r == to => {}
                Home::Int(r) => self.a.mov(size(v.ty), to, r),
                Home::Slot(k) => self.a.load(Size::B8, to, self.local_slot(k)),
                h => unreachable!("a whole number in {h:?}"),
            },
            At::Xmm(_) | At::Wide(_) => unreachable!("a whole number in a vector register"),
        }
    }

    pub(crate) fn read_float(&mut self, v: Value, to: Xmm) {
        let from = match v.at {
            At::Const(0) | At::Wide(0) => return self.a.fzero(to),
            At::Const(c) => {
                self.a.mov_imm(T::ROOM, c);
                return self.a.int_to_bits(Size::B8, to, T::ROOM);
            }
            At::Wide(w) => {
                self.a.mov_imm(T::ROOM, w as i64);
                self.a.int_to_bits(Size::B8, to, T::ROOM);
                self.a.mov_imm(T::ROOM, (w >> 64) as i64);
                return self.a.int_to_lane(Lane::B8, to, T::ROOM, 1);
            }
            At::Xmm(x) => {
                if x != to {
                    self.a.fmov(to, x);
                }
                return;
            }
            At::Slot(k) => self.slot(k),
            At::Local(l) => match self.homes[l as usize] {
                Home::Float(x) => {
                    if x != to {
                        self.a.fmov(to, x);
                    }
                    return;
                }
                Home::Slot(k) => self.local_slot(k),
                h => unreachable!("a float in {h:?}"),
            },
            At::Reg(_) | At::Flags(_) => unreachable!("a float in a general register"),
        };
        if v.ty == ValType::V128 {
            self.a.vload(to, from);
        } else {
            self.a.fload(float(v.ty), to, from);
        }
    }

    pub(crate) fn pop(&mut self) -> Value {
        self.stack.pop().expect("a value on the stack")
    }

    /// The register that holds a value taken off the stack: its own, a local's, or a
    /// temporary it is put in. [`Gen::free`] gives it back.
    pub(crate) fn int(&mut self, v: Value) -> Reg {
        match v.at {
            At::Reg(r) => return r,
            At::Local(l) => {
                if let Home::Int(r) = self.homes[l as usize] {
                    return r;
                }
            }
            _ => {}
        }
        let r = self.alloc();
        self.read(v, r);
        r
    }

    pub(crate) fn xmm(&mut self, v: Value) -> Xmm {
        match v.at {
            At::Xmm(x) => return x,
            At::Local(l) => {
                if let Home::Float(x) = self.homes[l as usize] {
                    return x;
                }
            }
            _ => {}
        }
        let x = self.alloc_float();
        self.read_float(v, x);
        x
    }

    /// Before `h` is written: a value on the stack that would read the local there is
    /// read now. It keeps the flags.
    fn vacate(&mut self, h: Home) {
        for k in 0..self.stack.len() {
            let v = self.stack[k];
            let At::Local(l) = v.at else { continue };
            if self.homes[l as usize] != h {
                continue;
            }
            self.stack[k].at = if is_float(v.ty) {
                let x = self.alloc_float();
                self.read_float(v, x);
                At::Xmm(x)
            } else {
                let r = self.alloc();
                self.read(v, r);
                At::Reg(r)
            };
        }
    }

    /// The register of a result: the home it goes to next, `reuse` if that is a
    /// temporary, or a new one.
    pub(crate) fn result(&mut self, reuse: Option<Reg>) -> Reg {
        if let Home::Int(r) = self.hint {
            self.vacate(self.hint);
            return r;
        }
        match reuse {
            Some(r) if self.is_temp(r) => r,
            _ => self.alloc(),
        }
    }

    pub(crate) fn float_result(&mut self, reuse: Option<Xmm>) -> Xmm {
        if let Home::Float(x) = self.hint {
            self.vacate(self.hint);
            return x;
        }
        match reuse {
            Some(x) if x.0 < T::FLOAT_TEMPS => x,
            _ => self.alloc_float(),
        }
    }

    /// Gives back an operand's register, unless the result took it.
    pub(crate) fn done(&mut self, r: Reg, result: Reg) {
        if r != result {
            self.free(r);
        }
    }

    pub(crate) fn done_float(&mut self, x: Xmm, result: Xmm) {
        if x != result {
            self.free_float(x);
        }
    }

    pub(crate) fn push(&mut self, r: Reg, ty: ValType) {
        self.stack.push(Value { at: At::Reg(r), ty });
    }

    pub(crate) fn push_float(&mut self, x: Xmm, ty: ValType) {
        self.stack.push(Value { at: At::Xmm(x), ty });
    }

    fn push_const(&mut self, c: i64, ty: ValType) {
        self.stack.push(Value {
            at: At::Const(c),
            ty,
        });
    }

    pub(crate) fn push_flags(&mut self, t: Test) {
        self.stack.push(Value {
            at: At::Flags(t),
            ty: ValType::I32,
        });
    }

    // Results of blocks and arguments of calls.

    /// Moves the top values to `ints` and the first vector registers, and the whole
    /// numbers past those to the start of the frame. Everything they were in is free
    /// after, and the values are off the stack.
    fn place(&mut self, n: usize, ints: &[Reg]) -> Result<(), String> {
        let values = self.stack.split_off(self.stack.len() - n);
        let mut moves: Vec<(Reg, Reg)> = Vec::new();
        let mut float_moves: Vec<(Xmm, Xmm)> = Vec::new();
        let mut later: Vec<(Value, Reg)> = Vec::new();
        let mut later_floats: Vec<(Value, Xmm)> = Vec::new();
        let (mut at, mut floats) = (0, 0);
        for v in &values {
            if is_float(v.ty) {
                let to = Xmm(floats);
                floats += 1;
                if to.0 >= T::FLOAT_TEMPS {
                    return Err("a block with too many float results".into());
                }
                match v.at {
                    At::Xmm(x) => float_moves.push((to, x)),
                    _ => later_floats.push((*v, to)),
                }
                continue;
            }
            match ints.get(at) {
                Some(&to) => match v.at {
                    At::Reg(r) => moves.push((to, r)),
                    _ => later.push((*v, to)),
                },
                None => {
                    let to = Mem::at(T::STACK, 8 * (at - ints.len()) as i32);
                    let from = match v.at {
                        At::Reg(r) => r,
                        _ => {
                            self.read(*v, T::ROOM);
                            T::ROOM
                        }
                    };
                    self.a.store(Size::B8, to, from);
                }
            }
            at += 1;
        }
        while !moves.is_empty() {
            let free = moves
                .iter()
                .position(|(to, _)| !moves.iter().any(|(t, from)| from == to && t != to));
            match free {
                Some(k) => {
                    let (to, from) = moves.swap_remove(k);
                    if to != from {
                        self.a.mov(Size::B8, to, from);
                    }
                }
                None => {
                    let from = moves[0].1;
                    self.a.mov(Size::B8, T::ROOM, from);
                    moves[0].1 = T::ROOM;
                }
            }
        }
        while !float_moves.is_empty() {
            let free = float_moves
                .iter()
                .position(|(to, _)| !float_moves.iter().any(|(t, from)| from == to && t != to));
            match free {
                Some(k) => {
                    let (to, from) = float_moves.swap_remove(k);
                    if to != from {
                        self.a.fmov(to, from);
                    }
                }
                None => {
                    let from = float_moves[0].1;
                    self.a.fmov(T::FLOAT_ROOM, from);
                    float_moves[0].1 = T::FLOAT_ROOM;
                }
            }
        }
        for (v, to) in later {
            self.read(v, to);
        }
        for (v, to) in later_floats {
            self.read_float(v, to);
        }
        for v in values {
            match v.at {
                At::Reg(r) => self.free(r),
                At::Xmm(x) => self.free_float(x),
                _ => {}
            }
        }
        Ok(())
    }

    /// The registers in use are those of the stack, and no others.
    fn recount(&mut self) {
        (self.ints, self.floats) = (0, 0);
        for v in &self.stack {
            match v.at {
                At::Reg(r) if self.is_temp(r) => self.ints |= 1 << r.0,
                At::Xmm(x) if x.0 < T::FLOAT_TEMPS => self.floats |= 1 << x.0,
                _ => {}
            }
        }
    }

    /// Puts the results of a call or a block on the stack, where [`Gen::place`] left them.
    fn arrive(&mut self, results: &[ValType]) -> Result<(), String> {
        let (mut ints, mut floats) = (0, 0);
        for &ty in results {
            if is_float(ty) {
                self.push_float(Xmm(floats), ty);
                floats += 1;
            } else {
                let r = T::RESULTS
                    .get(ints)
                    .ok_or("a block with too many results")?;
                self.push(*r, ty);
                ints += 1;
            }
        }
        self.recount();
        Ok(())
    }

    fn call(&mut self, symbol: u32, params: usize, results: &[ValType]) -> Result<(), String> {
        let first = self.around.partition_point(|a| a.0 < self.at);
        let past = self.around.partition_point(|a| a.0 <= self.at);
        // A local that is read for the last time before this call may still wait on the stack,
        // in the slot that one of these is saved to.
        for k in first..past {
            self.vacate(Home::Slot(self.around[k].2));
        }
        self.spill_temps_below(params);
        for k in first..past {
            let (_, l, slot) = self.around[k];
            let to = self.local_slot(slot);
            match self.homes[l as usize] {
                Home::Int(r) => self.a.store(Size::B8, to, r),
                Home::Float(x) => self.store_float(self.locals[l as usize], to, x),
                _ => unreachable!("only a register is saved"),
            }
        }
        self.place(params, T::ARGS)?;
        self.a.call(symbol);
        for k in first..past {
            let (_, l, slot) = self.around[k];
            let from = self.local_slot(slot);
            let t = self.locals[l as usize];
            match self.homes[l as usize] {
                Home::Int(r) => self.a.load(Size::B8, r, from),
                Home::Float(x) if t == ValType::V128 => self.a.vload(x, from),
                Home::Float(x) => self.a.fload(float(t), x, from),
                _ => unreachable!("only a register is saved"),
            }
        }
        self.arrive(results)
    }

    // Control.

    pub(crate) fn trap(&mut self, h: Helper) -> Label {
        let l = self.a.label();
        self.traps.push((l, h));
        l
    }

    pub(crate) fn jump_if(&mut self, t: Test, to: Label) {
        match t {
            Test::Is(c) => self.a.jcc(c, to),
            Test::FloatsDiffer => {
                self.a.jcc(Cond::P, to);
                self.a.jcc(Cond::Ne, to);
            }
            Test::FloatsEqual => {
                let past = self.a.label();
                self.a.jcc(Cond::P, past);
                self.a.jcc(Cond::E, to);
                self.a.bind(past);
            }
        }
    }

    /// Takes a condition off the stack into the flags.
    fn condition(&mut self) -> Test {
        let v = self.pop();
        if let At::Flags(t) = v.at {
            return t;
        }
        let r = self.int(v);
        self.a.compare_imm(Size::B4, r, 0);
        self.free(r);
        Test::Is(Cond::Ne)
    }

    fn open(&mut self, kind: Kind, ty: &BlockType) -> Result<(), String> {
        let results = match ty {
            BlockType::Empty => Vec::new(),
            BlockType::Type(t) => vec![*t],
            BlockType::FuncType(k) => {
                let t = &self.m.types[*k as usize];
                if !t.params().is_empty() {
                    return Err("a block with parameters".into());
                }
                t.results().to_vec()
            }
        };
        let label = self.a.label();
        if kind == Kind::Loop {
            self.a.bind(label);
        }
        self.blocks.push(Block {
            kind,
            end: 0,
            head: None,
            height: self.stack.len(),
            results,
            label,
            reached: false,
            fork: None,
        });
        Ok(())
    }

    /// The block `depth` levels out, and how many values a jump to it takes.
    fn target(&mut self, depth: u32) -> (usize, usize) {
        let k = self.blocks.len() - 1 - depth as usize;
        let b = &mut self.blocks[k];
        if b.kind == Kind::Loop {
            return (k, 0);
        }
        b.reached = true;
        (k, b.results.len())
    }

    fn jump_out(&mut self, k: usize, n: usize) -> Result<(), String> {
        self.place(n, T::RESULTS)?;
        let to = self.blocks[k].label;
        self.a.jmp(to);
        self.dead = true;
        Ok(())
    }

    fn end(&mut self) -> Result<(), String> {
        let b = self.blocks.pop().expect("an open block");
        if b.kind == Kind::Loop {
            if self.dead {
                self.stack.truncate(b.height);
                self.recount();
            }
            return Ok(());
        }
        let mut reached = b.reached;
        if !self.dead {
            self.place(b.results.len(), T::RESULTS)?;
            reached = true;
        }
        if let Kind::If(l) = b.kind {
            self.a.bind(l);
            reached = true;
        }
        self.a.bind(b.label);
        self.stack.truncate(b.height);
        self.dead = !reached;
        if self.blocks.is_empty() {
            self.stack.clear();
            return Ok(());
        }
        self.recount();
        if reached {
            self.arrive(&b.results)?;
        }
        Ok(())
    }

    // Operations.

    /// `[value + offset]` in the module's memory, and the register to give back.
    /// Takes the address of an access from the stack: a place in the memory, or a sum and an
    /// index as [`reach`] leaves them.
    fn pop_address(&mut self, arg: &MemArg) -> (Value, Option<Value>) {
        let v = self.pop();
        if shift(arg).is_none() {
            (v, None)
        } else {
            (self.pop(), Some(v))
        }
    }

    /// Takes the value and the address of a store from the stack. A store that [`reach`]
    /// changed has the value first.
    fn pop_store(&mut self, arg: &MemArg) -> (Value, (Value, Option<Value>)) {
        if shift(arg).is_none() {
            let v = self.pop();
            (v, self.pop_address(arg))
        } else {
            let at = self.pop_address(arg);
            (self.pop(), at)
        }
    }

    /// The address, and its registers.
    fn address(&mut self, at: (Value, Option<Value>), arg: &MemArg) -> (Mem, [Option<Reg>; 2]) {
        let (v, Some(index)) = at else {
            let (m, r) = self.address_at(at.0, arg.offset);
            return (m, [r, None]);
        };
        let (sum, index) = (self.int(v), self.int(index));
        let m = Mem::at(sum, 0).plus(index, shift(arg).unwrap_or(0));
        (m, [Some(sum), Some(index)])
    }

    fn free_all(&mut self, regs: [Option<Reg>; 2]) {
        for r in regs.into_iter().flatten() {
            self.free(r);
        }
    }

    fn address_at(&mut self, v: Value, offset: u64) -> (Mem, Option<Reg>) {
        if let At::Const(c) = v.at {
            let at = (c as u64).wrapping_add(offset);
            if let Ok(disp) = i32::try_from(at as i64) {
                return (Mem::at(T::MEMORY, disp), None);
            }
        }
        let r = self.int(v);
        if let Ok(disp) = i32::try_from(offset as i64) {
            return (Mem::at(T::MEMORY, disp).plus(r, 0), Some(r));
        }
        let t = if self.is_temp(r) { r } else { self.alloc() };
        self.a.mov_imm(T::ROOM, offset as i64);
        self.a.scaled(Size::B8, t, T::ROOM, r, 0);
        (Mem::at(T::MEMORY, 0).plus(t, 0), Some(t))
    }

    fn load(&mut self, arg: &MemArg, ty: ValType, narrow: Option<(Narrow, bool)>) {
        let v = self.pop_address(arg);
        let (from, regs) = self.address(v, arg);
        let to = self.result(regs[0]);
        match narrow {
            None => self.a.load(size(ty), to, from),
            Some((n, signed)) => self.a.load_narrow(signed.then(|| size(ty)), n, to, from),
        }
        for r in regs.into_iter().flatten() {
            self.done(r, to);
        }
        self.push(to, ty);
    }

    fn load_float(&mut self, arg: &MemArg, ty: ValType) {
        let v = self.pop_address(arg);
        let (from, regs) = self.address(v, arg);
        let to = self.float_result(None);
        if ty == ValType::V128 {
            self.a.vload(to, from);
        } else {
            self.a.fload(float(ty), to, from);
        }
        self.free_all(regs);
        self.push_float(to, ty);
    }

    fn store(&mut self, arg: &MemArg, ty: ValType, narrow: Option<Narrow>) {
        let (v, at) = self.pop_store(arg);
        if let (At::Const(c), None) = (v.at, narrow) {
            let small = if ty == ValType::I32 {
                Some(c as i32)
            } else {
                i32::try_from(c).ok()
            };
            if let Some(c) = small {
                let (to, regs) = self.address(at, arg);
                self.a.store_imm(size(ty), to, c);
                self.free_all(regs);
                return;
            }
        }
        let from = self.int(v);
        let (to, regs) = self.address(at, arg);
        match narrow {
            None => self.a.store(size(ty), to, from),
            Some(n) => self.a.store_narrow(n, to, from),
        }
        self.free(from);
        self.free_all(regs);
    }

    fn save_float(&mut self, arg: &MemArg, ty: ValType) {
        let (v, at) = self.pop_store(arg);
        let from = self.xmm(v);
        let (to, regs) = self.address(at, arg);
        self.store_float(ty, to, from);
        self.free_float(from);
        self.free_all(regs);
    }

    /// The place of a whole number that is in the frame.
    fn in_memory(&self, v: Value) -> Option<Mem> {
        match v.at {
            At::Slot(k) => Some(self.slot(k)),
            At::Local(l) => match self.homes[l as usize] {
                Home::Slot(k) => Some(self.local_slot(k)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The constant as an operand of 32 bits, whose sign fills the rest.
    fn small(v: Value) -> Option<i32> {
        match v.at {
            At::Const(c) if v.ty == ValType::I32 => Some(c as i32),
            At::Const(c) => i32::try_from(c).ok(),
            _ => None,
        }
    }

    fn alu(&mut self, op: Alu, ty: ValType) {
        let (mut y, mut x) = (self.pop(), self.pop());
        let swaps = op != Alu::Sub;
        if swaps && matches!(x.at, At::Const(_)) {
            std::mem::swap(&mut x, &mut y);
        }
        let s = size(ty);
        if let (Alu::Sub, Some(c), At::Reg(_) | At::Local(_)) = (op, Self::small(x), y.at) {
            let b = self.int(y);
            let to = self.result(Some(b));
            self.a.subtract_from(s, to, c, b);
            self.done(b, to);
            return self.push(to, ty);
        }
        let a = self.int(x);
        if let Some(c) = Self::small(y) {
            let to = self.result(Some(a));
            self.a.compute_imm(op, s, to, a, c);
            self.done(a, to);
            return self.push(to, ty);
        }
        let mut a = a;
        if let Some(b) = self.in_memory(y) {
            let to = self.result(Some(a));
            self.a.compute_mem(op, s, to, a, b);
            self.done(a, to);
            return self.push(to, ty);
        }
        let mut b = self.int(y);
        if swaps && self.hint != Home::Int(a) && (!self.is_temp(a) || self.hint == Home::Int(b)) {
            std::mem::swap(&mut a, &mut b);
        }
        if self.hint == Home::Int(b) && a != b {
            // `b = a - b`: the result cannot go there before `b` is read.
            self.hint = Home::None;
        }
        let to = self.result(Some(a));
        self.a.compute(op, s, to, a, b);
        self.done(a, to);
        self.done(b, to);
        self.push(to, ty);
    }

    fn mul(&mut self, ty: ValType) {
        let (mut y, mut x) = (self.pop(), self.pop());
        if matches!(x.at, At::Const(_)) {
            std::mem::swap(&mut x, &mut y);
        }
        let s = size(ty);
        let mut a = self.int(x);
        if let Some(c) = Self::small(y) {
            let to = self.result(Some(a));
            self.a.multiply_imm(s, to, a, c);
            self.done(a, to);
            return self.push(to, ty);
        }
        let mut b = self.int(y);
        if self.hint != Home::Int(a) && (!self.is_temp(a) || self.hint == Home::Int(b)) {
            std::mem::swap(&mut a, &mut b);
        }
        let to = self.result(Some(a));
        self.a.multiply(s, to, a, b);
        self.done(a, to);
        self.done(b, to);
        self.push(to, ty);
    }

    fn compare(&mut self, cond: Cond, ty: ValType) {
        let (mut y, mut x) = (self.pop(), self.pop());
        let mut cond = cond;
        if matches!(x.at, At::Const(_)) && !matches!(y.at, At::Const(_)) {
            std::mem::swap(&mut x, &mut y);
            cond = cond.swapped();
        }
        let s = size(ty);
        let a = self.int(x);
        match Self::small(y) {
            Some(c) => self.a.compare_imm(s, a, c),
            None => match self.in_memory(y) {
                Some(b) => self.a.compare_mem(s, a, b),
                None => {
                    let b = self.int(y);
                    self.a.compare(s, a, b);
                    self.free(b);
                }
            },
        }
        self.free(a);
        self.push_flags(Test::Is(cond));
    }

    /// Compares two floats. A smaller one is found by asking whether the other is above,
    /// which a NaN answers with no.
    fn compare_floats(&mut self, test: Test, swap: bool, ty: ValType) {
        let (y, x) = (self.pop(), self.pop());
        let (b, a) = (self.xmm(y), self.xmm(x));
        let (p, q) = if swap { (b, a) } else { (a, b) };
        self.a.compare_floats(float(ty), p, q);
        self.free_float(a);
        self.free_float(b);
        self.push_flags(test);
    }

    fn float_op(&mut self, op: FloatOp, ty: ValType) {
        let (y, x) = (self.pop(), self.pop());
        let (mut a, mut b) = (self.xmm(x), self.xmm(y));
        let temp = |x: Xmm| x.0 < T::FLOAT_TEMPS;
        let swaps = matches!(op, FloatOp::Add | FloatOp::Mul);
        if swaps && self.hint != Home::Float(a) && (!temp(a) || self.hint == Home::Float(b)) {
            std::mem::swap(&mut a, &mut b);
        }
        if self.hint == Home::Float(b) && a != b {
            self.hint = Home::None;
        }
        let to = self.float_result(Some(a));
        self.a.float_compute(op, float(ty), to, a, b);
        self.done_float(a, to);
        self.done_float(b, to);
        self.push_float(to, ty);
    }

    /// `write(to, from)` on one float.
    pub(crate) fn float_unary(&mut self, ty: ValType, write: impl FnOnce(&mut T, Xmm, Xmm)) {
        let v = self.pop();
        let a = self.xmm(v);
        let to = self.float_result(Some(a));
        write(&mut self.a, to, a);
        self.done_float(a, to);
        self.push_float(to, ty);
    }

    fn round(&mut self, mode: Round, ty: ValType) {
        self.float_unary(ty, |a, to, from| a.round(mode, float(ty), to, from));
    }

    pub(crate) fn int_unary(&mut self, ty: ValType, write: impl FnOnce(&mut T, Reg, Reg)) {
        let v = self.pop();
        let a = self.int(v);
        let to = self.result(Some(a));
        write(&mut self.a, to, a);
        self.done(a, to);
        self.push(to, ty);
    }

    fn select(&mut self) {
        let test = self.condition();
        let (y, x) = (self.pop(), self.pop());
        if is_float(x.ty) {
            // `x` in place unless the condition fails.
            let b = self.xmm(y);
            let a = self.xmm(x);
            if self.hint == Home::Float(b) && a != b {
                self.hint = Home::None;
            }
            let to = self.float_result(Some(a));
            if to != a {
                self.a.fmov(to, a);
            }
            let past = self.a.label();
            self.jump_if(test, past);
            self.a.fmov(to, b);
            self.a.bind(past);
            self.done_float(a, to);
            self.done_float(b, to);
            return self.push_float(to, x.ty);
        }
        let b = self.int(y);
        let a = self.int(x);
        if self.hint == Home::Int(b) && a != b {
            self.hint = Home::None;
        }
        let to = self.result(Some(a));
        match test {
            Test::Is(c) => self.a.choose(c, to, a, b),
            _ => {
                if to != a {
                    self.a.mov(Size::B8, to, a);
                }
                let past = self.a.label();
                self.jump_if(test, past);
                self.a.mov(Size::B8, to, b);
                self.a.bind(past);
            }
        }
        self.done(a, to);
        self.done(b, to);
        self.push(to, x.ty);
    }

    fn set(&mut self, l: u32) {
        let v = self.pop();
        let h = self.homes[l as usize];
        if v.at == At::Local(l) {
            return;
        }
        self.vacate(h);
        match h {
            Home::Int(r) => self.read(v, r),
            Home::Float(x) => self.read_float(v, x),
            Home::Slot(k) if is_float(v.ty) => {
                let x = self.xmm(v);
                let to = self.local_slot(k);
                self.store_float(v.ty, to, x);
                return self.free_float(x);
            }
            Home::Slot(k) => {
                let to = self.local_slot(k);
                if let At::Const(c) = v.at {
                    if let Ok(c) = i32::try_from(c) {
                        return self.a.store_imm(Size::B8, to, c);
                    }
                }
                let r = self.int(v);
                self.a.store(Size::B8, to, r);
                return self.free(r);
            }
            Home::None => {}
        }
        match v.at {
            At::Reg(r) => self.free(r),
            At::Xmm(x) => self.free_float(x),
            _ => {}
        }
    }

    /// Copies up to 64 bytes: all of them are read before one is written.
    fn copy_few(&mut self, n: i32) {
        let (from, to) = (self.pop(), self.pop());
        let (from, a) = self.address_at(from, 0);
        let (to, b) = self.address_at(to, 0);
        let by = |m: Mem, k: i32| Mem {
            disp: m.disp + k,
            ..m
        };
        // The last piece may cover bytes of the one before.
        let piece = [16, 8, 4].into_iter().find(|p| *p <= n);
        match piece {
            Some(p) => {
                let mut places: Vec<i32> = (0..n / p).map(|k| k * p).collect();
                if n % p != 0 {
                    places.push(n - p);
                }
                let regs: Vec<Xmm> = places.iter().map(|_| self.alloc_float()).collect();
                for (x, k) in regs.iter().zip(&places) {
                    match p {
                        16 => self.a.vload(*x, by(from, *k)),
                        8 => self.a.fload(Float::F64, *x, by(from, *k)),
                        _ => self.a.fload(Float::F32, *x, by(from, *k)),
                    }
                }
                for (x, k) in regs.iter().zip(&places) {
                    match p {
                        16 => self.a.vstore(by(to, *k), *x),
                        8 => self.a.fstore(Float::F64, by(to, *k), *x),
                        _ => self.a.fstore(Float::F32, by(to, *k), *x),
                    }
                }
                regs.into_iter().for_each(|x| self.free_float(x));
            }
            None => {
                let more = (1..n).map(|_| self.alloc());
                let regs: Vec<Reg> = std::iter::once(T::ROOM)
                    .chain(more)
                    .take(n as usize)
                    .collect();
                for (r, k) in regs.iter().zip(0..) {
                    self.a.load_narrow(None, Narrow::B1, *r, by(from, k));
                }
                for (r, k) in regs.iter().zip(0..) {
                    self.a.store_narrow(Narrow::B1, by(to, k), *r);
                }
                regs.into_iter().for_each(|r| self.free(r));
            }
        }
        a.into_iter().chain(b).for_each(|r| self.free(r));
    }

    /// Puts a comparison that is still in the flags in a register.
    fn keep_flags(&mut self) {
        let Some(At::Flags(t)) = self.stack.last().map(|v| v.at) else {
            return;
        };
        let r = self.alloc();
        self.a.set(t, r);
        self.stack.last_mut().expect("a comparison").at = At::Reg(r);
    }

    fn op(&mut self, op: &Operator) -> Result<(), String> {
        use Operator as O;
        use ValType::{F32, F64, I32, I64};
        let [above, at_least, equal, differ] = T::FLOATS;
        let top = self.stack.len().wrapping_sub(1);
        // A comparison stays in the flags only for what reads them next.
        let reads = match op {
            O::BrIf { .. } | O::If { .. } | O::I32Eqz | O::Select => true,
            O::Br { relative_depth } => {
                let k = self.blocks.len() - 1 - *relative_depth as usize;
                self.blocks[k].fork.is_some()
            }
            _ => false,
        };
        if !reads {
            self.keep_flags();
        }
        match op {
            O::Nop => {}
            O::Unreachable => {
                self.a.call(Helper::Unreachable.symbol(self.m));
                self.dead = true;
            }
            O::Block { blockty } => {
                self.spill_below(0);
                self.open(Kind::Block, blockty)?;
            }
            O::Loop { blockty } => {
                self.spill_below(0);
                self.open(Kind::Loop, blockty)?;
            }
            O::If { blockty } => {
                let t = self.condition();
                self.spill_below(0);
                let other = self.a.label();
                self.jump_if(t.inverse(), other);
                self.open(Kind::If(other), blockty)?;
            }
            O::Else => {
                let k = self.blocks.len() - 1;
                let n = self.blocks[k].results.len();
                if !self.dead {
                    self.blocks[k].reached = true;
                    self.jump_out(k, n)?;
                }
                let b = &mut self.blocks[k];
                let Kind::If(other) = b.kind else {
                    return Err("an `else` with no `if`".into());
                };
                b.kind = Kind::Block;
                self.stack.truncate(b.height);
                self.a.bind(other);
                self.recount();
                self.dead = false;
            }
            O::End => self.end()?,
            O::Br { relative_depth } => {
                let (k, n) = self.target(*relative_depth);
                if let Some(fork) = self.blocks[k].fork {
                    self.decide(fork, None);
                    self.dead = true;
                } else {
                    self.jump_out(k, n)?;
                }
            }
            O::Return => {
                let (k, n) = self.target(self.blocks.len() as u32 - 1);
                self.jump_out(k, n)?;
            }
            O::BrIf { relative_depth } => {
                let t = self.condition();
                let (k, n) = self.target(*relative_depth);
                let label = self.blocks[k].label;
                if n == 0 {
                    self.jump_if(t, label);
                } else {
                    // Without the jump the values stay where they are.
                    let past = self.a.label();
                    self.jump_if(t.inverse(), past);
                    let (stack, ints, floats) = (self.stack.clone(), self.ints, self.floats);
                    if let Some(fork) = self.blocks[k].fork {
                        self.decide(fork, None);
                    } else {
                        self.place(n, T::RESULTS)?;
                        self.a.jmp(label);
                    }
                    self.a.bind(past);
                    (self.stack, self.ints, self.floats) = (stack, ints, floats);
                }
            }
            O::BrTable { targets } => {
                let v = self.pop();
                let mut to = Vec::new();
                for t in targets.targets().chain([Ok(targets.default())]) {
                    let (k, n) = self.target(t.map_err(|e| e.to_string())?);
                    if n > 0 {
                        return Err("a table of jumps with values".into());
                    }
                    to.push(self.blocks[k].label);
                }
                let last = to.pop().expect("a default");
                let mut r = self.int(v);
                if !self.is_temp(r) {
                    let t = self.alloc();
                    self.a.mov(Size::B4, t, r);
                    r = t;
                }
                self.a.compare_imm(Size::B4, r, to.len() as i32);
                self.a.jcc(Cond::Ae, last);
                self.a.jump_table(r, T::ROOM, &to);
                self.free(r);
                self.dead = true;
            }
            O::Call { function_index } => {
                let t = self.m.func_type(*function_index);
                self.call(*function_index, t.params().len(), t.results())?;
            }
            O::Drop => match self.pop().at {
                At::Reg(r) => self.free(r),
                At::Xmm(x) => self.free_float(x),
                _ => {}
            },
            O::Select => self.select(),
            O::LocalGet { local_index } => self.stack.push(Value {
                at: At::Local(*local_index),
                ty: self.locals[*local_index as usize],
            }),
            O::LocalSet { local_index } => self.set(*local_index),
            O::LocalTee { local_index } => {
                let v = *self.stack.last().expect("a value");
                if let (At::Reg(r), Home::Slot(k)) = (v.at, self.homes[*local_index as usize]) {
                    // The value stays in its register for the next use.
                    self.pop();
                    self.vacate(Home::Slot(k));
                    let to = self.local_slot(k);
                    self.a.store(Size::B8, to, r);
                    self.stack.push(v);
                    return Ok(());
                }
                self.set(*local_index);
                self.stack.push(Value {
                    at: At::Local(*local_index),
                    ty: self.locals[*local_index as usize],
                });
            }
            O::GlobalGet {
                global_index: MEMORY,
            } => {
                self.push(T::MEMORY, ValType::I64);
            }
            O::GlobalGet { global_index } => {
                let ty = self.m.globals[*global_index as usize].ty;
                if is_float(ty) {
                    return Err("a global float".into());
                }
                let to = self.result(None);
                self.a.load(size(ty), to, global::<T>(*global_index));
                self.push(to, ty);
            }
            O::GlobalSet { global_index } => {
                let v = self.pop();
                if is_float(v.ty) {
                    return Err("a global float".into());
                }
                let r = self.int(v);
                self.a.store(Size::B8, global::<T>(*global_index), r);
                self.free(r);
            }

            O::I32Load { memarg } => self.load(memarg, I32, None),
            O::I64Load { memarg } => self.load(memarg, I64, None),
            O::I32Load8U { memarg } => self.load(memarg, I32, Some((Narrow::B1, false))),
            O::I32Load8S { memarg } => self.load(memarg, I32, Some((Narrow::B1, true))),
            O::I32Load16U { memarg } => self.load(memarg, I32, Some((Narrow::B2, false))),
            O::I32Load16S { memarg } => self.load(memarg, I32, Some((Narrow::B2, true))),
            O::I64Load8U { memarg } => self.load(memarg, I64, Some((Narrow::B1, false))),
            O::I64Load8S { memarg } => self.load(memarg, I64, Some((Narrow::B1, true))),
            O::I64Load16U { memarg } => self.load(memarg, I64, Some((Narrow::B2, false))),
            O::I64Load16S { memarg } => self.load(memarg, I64, Some((Narrow::B2, true))),
            O::I64Load32U { memarg } => self.load(memarg, I64, Some((Narrow::B4, false))),
            O::I64Load32S { memarg } => self.load(memarg, I64, Some((Narrow::B4, true))),
            O::I32Store { memarg } => self.store(memarg, I32, None),
            O::I64Store { memarg } => self.store(memarg, I64, None),
            O::I32Store8 { memarg } | O::I64Store8 { memarg } => {
                self.store(memarg, I32, Some(Narrow::B1));
            }
            O::I32Store16 { memarg } | O::I64Store16 { memarg } => {
                self.store(memarg, I32, Some(Narrow::B2));
            }
            O::I64Store32 { memarg } => self.store(memarg, I32, Some(Narrow::B4)),
            O::F32Load { memarg } => self.load_float(memarg, F32),
            O::F64Load { memarg } => self.load_float(memarg, F64),
            O::V128Load { memarg } => self.load_float(memarg, ValType::V128),
            O::F32Store { memarg } => self.save_float(memarg, F32),
            O::F64Store { memarg } => self.save_float(memarg, F64),
            O::V128Store { memarg } => self.save_float(memarg, ValType::V128),
            O::MemorySize { .. } => {
                let ty = if self.m.wide { I64 } else { I32 };
                let to = self.result(None);
                self.a.load(size(ty), to, Mem::at(T::INSTANCE, PAGES));
                self.push(to, ty);
            }
            O::MemoryGrow { .. } => {
                let ty = if self.m.wide { I64 } else { I32 };
                self.call(Helper::Grow.symbol(self.m), 1, &[ty])?;
            }
            O::MemoryCopy { .. } => match self.stack.last().map(|v| v.at) {
                Some(At::Const(n @ 1..=64)) => {
                    self.pop();
                    self.copy_few(n as i32);
                }
                _ => self.call(Helper::Copy.symbol(self.m), 3, &[])?,
            },
            O::MemoryFill { .. } => self.call(Helper::Fill.symbol(self.m), 3, &[])?,

            O::I32Const { value } => self.push_const(i64::from(*value as u32), I32),
            O::I64Const { value } => self.push_const(*value, I64),
            O::F32Const { value } => self.push_const(i64::from(value.bits()), F32),
            O::F64Const { value } => self.push_const(value.bits() as i64, F64),
            O::V128Const { value } => self.stack.push(Value {
                at: At::Wide(u128::from_le_bytes(*value.bytes())),
                ty: ValType::V128,
            }),

            O::I32Eqz => {
                if let At::Flags(t) = self.stack[top].at {
                    self.stack[top].at = At::Flags(t.inverse());
                } else {
                    self.push_const(0, I32);
                    self.compare(Cond::E, I32);
                }
            }
            O::I64Eqz => {
                self.push_const(0, I64);
                self.compare(Cond::E, I64);
            }
            O::I32Eq => self.compare(Cond::E, I32),
            O::I32Ne => self.compare(Cond::Ne, I32),
            O::I32LtS => self.compare(Cond::L, I32),
            O::I32LtU => self.compare(Cond::B, I32),
            O::I32GtS => self.compare(Cond::G, I32),
            O::I32GtU => self.compare(Cond::A, I32),
            O::I32LeS => self.compare(Cond::Le, I32),
            O::I32LeU => self.compare(Cond::Be, I32),
            O::I32GeS => self.compare(Cond::Ge, I32),
            O::I32GeU => self.compare(Cond::Ae, I32),
            O::I64Eq => self.compare(Cond::E, I64),
            O::I64Ne => self.compare(Cond::Ne, I64),
            O::I64LtS => self.compare(Cond::L, I64),
            O::I64LtU => self.compare(Cond::B, I64),
            O::I64GtS => self.compare(Cond::G, I64),
            O::I64GtU => self.compare(Cond::A, I64),
            O::I64LeS => self.compare(Cond::Le, I64),
            O::I64LeU => self.compare(Cond::Be, I64),
            O::I64GeS => self.compare(Cond::Ge, I64),
            O::I64GeU => self.compare(Cond::Ae, I64),
            O::F32Eq => self.compare_floats(equal, false, F32),
            O::F32Ne => self.compare_floats(differ, false, F32),
            O::F32Lt => self.compare_floats(above, true, F32),
            O::F32Gt => self.compare_floats(above, false, F32),
            O::F32Le => self.compare_floats(at_least, true, F32),
            O::F32Ge => self.compare_floats(at_least, false, F32),
            O::F64Eq => self.compare_floats(equal, false, F64),
            O::F64Ne => self.compare_floats(differ, false, F64),
            O::F64Lt => self.compare_floats(above, true, F64),
            O::F64Gt => self.compare_floats(above, false, F64),
            O::F64Le => self.compare_floats(at_least, true, F64),
            O::F64Ge => self.compare_floats(at_least, false, F64),

            O::I32Add => self.alu(Alu::Add, I32),
            O::I32Sub => self.alu(Alu::Sub, I32),
            O::I32And => self.alu(Alu::And, I32),
            O::I32Or => self.alu(Alu::Or, I32),
            O::I32Xor => self.alu(Alu::Xor, I32),
            O::I64Add => self.alu(Alu::Add, I64),
            O::I64Sub => self.alu(Alu::Sub, I64),
            O::I64And => self.alu(Alu::And, I64),
            O::I64Or => self.alu(Alu::Or, I64),
            O::I64Xor => self.alu(Alu::Xor, I64),
            O::I32Mul => self.mul(I32),
            O::I64Mul => self.mul(I64),
            O::I32Shl => T::shift(self, Shift::Shl, I32),
            O::I32ShrS => T::shift(self, Shift::Sar, I32),
            O::I32ShrU => T::shift(self, Shift::Shr, I32),
            O::I32Rotl => T::shift(self, Shift::Rol, I32),
            O::I32Rotr => T::shift(self, Shift::Ror, I32),
            O::I64Shl => T::shift(self, Shift::Shl, I64),
            O::I64ShrS => T::shift(self, Shift::Sar, I64),
            O::I64ShrU => T::shift(self, Shift::Shr, I64),
            O::I64Rotl => T::shift(self, Shift::Rol, I64),
            O::I64Rotr => T::shift(self, Shift::Ror, I64),
            O::I32DivS => T::divide(self, I32, true, false),
            O::I32DivU => T::divide(self, I32, false, false),
            O::I32RemS => T::divide(self, I32, true, true),
            O::I32RemU => T::divide(self, I32, false, true),
            O::I64DivS => T::divide(self, I64, true, false),
            O::I64DivU => T::divide(self, I64, false, false),
            O::I64RemS => T::divide(self, I64, true, true),
            O::I64RemU => T::divide(self, I64, false, true),
            O::I32Clz => T::zeros(self, I32, false),
            O::I64Clz => T::zeros(self, I64, false),
            O::I32Ctz => T::zeros(self, I32, true),
            O::I64Ctz => T::zeros(self, I64, true),
            O::I32Popcnt => T::ones(self, I32),
            O::I64Popcnt => T::ones(self, I64),
            O::I32Extend8S => self.widen(I32, Narrow::B1),
            O::I32Extend16S => self.widen(I32, Narrow::B2),
            O::I64Extend8S => self.widen(I64, Narrow::B1),
            O::I64Extend16S => self.widen(I64, Narrow::B2),
            O::I64Extend32S | O::I64ExtendI32S => self.widen(I64, Narrow::B4),
            O::I64ExtendI32U => {
                // The upper half holds zeros already.
                self.stack[top].ty = I64;
            }
            O::I32WrapI64 => match self.stack[top].at {
                At::Const(c) => {
                    self.stack[top] = Value {
                        at: At::Const(i64::from(c as u32)),
                        ty: I32,
                    };
                }
                _ => self.int_unary(I32, |a, to, r| a.mov(Size::B4, to, r)),
            },

            O::F32Add => self.float_op(FloatOp::Add, F32),
            O::F32Sub => self.float_op(FloatOp::Sub, F32),
            O::F32Mul => self.float_op(FloatOp::Mul, F32),
            O::F32Div => self.float_op(FloatOp::Div, F32),
            O::F64Add => self.float_op(FloatOp::Add, F64),
            O::F64Sub => self.float_op(FloatOp::Sub, F64),
            O::F64Mul => self.float_op(FloatOp::Mul, F64),
            O::F64Div => self.float_op(FloatOp::Div, F64),
            O::F32Sqrt => {
                self.float_unary(F32, |a, to, x| a.sqrt(Float::F32, to, x));
            }
            O::F64Sqrt => {
                self.float_unary(F64, |a, to, x| a.sqrt(Float::F64, to, x));
            }
            O::F32Neg => T::sign(self, F32, false),
            O::F64Neg => T::sign(self, F64, false),
            O::F32Abs => T::sign(self, F32, true),
            O::F64Abs => T::sign(self, F64, true),
            O::F32Floor => self.round(Round::Down, F32),
            O::F64Floor => self.round(Round::Down, F64),
            O::F32Ceil => self.round(Round::Up, F32),
            O::F64Ceil => self.round(Round::Up, F64),
            O::F32Trunc => self.round(Round::Zero, F32),
            O::F64Trunc => self.round(Round::Zero, F64),
            O::F32Nearest => self.round(Round::Nearest, F32),
            O::F64Nearest => self.round(Round::Nearest, F64),
            O::F32DemoteF64 => {
                self.float_unary(F32, |a, to, x| a.float_to_float(Float::F64, to, x));
            }
            O::F64PromoteF32 => {
                self.float_unary(F64, |a, to, x| a.float_to_float(Float::F32, to, x));
            }
            O::F32ConvertI32S => T::float_from_int(self, I32, F32, true),
            O::F32ConvertI32U => T::float_from_int(self, I32, F32, false),
            O::F32ConvertI64S => T::float_from_int(self, I64, F32, true),
            O::F32ConvertI64U => T::float_from_int(self, I64, F32, false),
            O::F64ConvertI32S => T::float_from_int(self, I32, F64, true),
            O::F64ConvertI32U => T::float_from_int(self, I32, F64, false),
            O::F64ConvertI64S => T::float_from_int(self, I64, F64, true),
            O::F64ConvertI64U => T::float_from_int(self, I64, F64, false),
            O::I32TruncSatF32S => T::cut(self, F32, I32, true),
            O::I32TruncSatF64S => T::cut(self, F64, I32, true),
            O::I64TruncSatF32S => T::cut(self, F32, I64, true),
            O::I64TruncSatF64S => T::cut(self, F64, I64, true),
            O::I64TruncSatF32U => T::cut(self, F32, I64, false),
            O::I64TruncSatF64U => T::cut(self, F64, I64, false),
            O::I32ReinterpretF32 => self.bits_of(I32),
            O::I64ReinterpretF64 => self.bits_of(I64),
            O::F32ReinterpretI32 => self.float_of_bits(I32, F32),
            O::F64ReinterpretI64 => self.float_of_bits(I64, F64),
            other => return T::vector(self, other),
        }
        Ok(())
    }

    fn widen(&mut self, ty: ValType, from: Narrow) {
        self.int_unary(ty, |a, to, r| a.extend(Some(size(ty)), from, to, r));
    }

    fn bits_of(&mut self, ty: ValType) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.result(None);
        self.a.bits_to_int(size(ty), to, x);
        self.free_float(x);
        self.push(to, ty);
    }

    fn float_of_bits(&mut self, from: ValType, ty: ValType) {
        let v = self.pop();
        if let At::Const(c) = v.at {
            return self.push_const(c, ty);
        }
        let r = self.int(v);
        let to = self.float_result(None);
        self.a.int_to_bits(size(from), to, r);
        self.free(r);
        self.push_float(to, ty);
    }
}

/// Where the instance holds the memory's size in pages (`host/program.h` lays it out).
pub const PAGES: i32 = 24;
/// Where its first global is, each 8 bytes.
pub const GLOBALS: i32 = 56;
/// Where an instance of a [`crate::program::Piece`] keeps the stack as a call found it: behind its
/// globals.
pub const LEFT: i32 = GLOBALS + 8 * crate::program::WORDS as i32;

fn global<T: Target>(k: u32) -> Mem {
    Mem::at(T::INSTANCE, GLOBALS + 8 * k as i32)
}
