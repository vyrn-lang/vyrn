//! Works each value out once: where a function computes a value again that it still has,
//! it reads the first one, and a condition that an earlier branch decided is not tested
//! again.
//!
//! One scan gives each value a number, the same number to the same operation on the same
//! numbers. A write of memory starts a new state of it, and a load belongs to a state.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use wasmparser::{Operator, ValType};

/// The work from which a value is kept for a second use: a load, a product, or three
/// operations of one step.
const WORTH: u32 = 3;

/// A fast hash for keys of small numbers.
#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_isize(&mut self, n: isize) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// The operations that only work out a value, each with the values it takes, its type and
/// its work; the loads with their bytes, and the stores with theirs.
macro_rules! operations {
    (
        values { $($v:ident $takes:literal $vt:ident $work:literal,)* }
        loads { $($l:ident $lt:ident $bytes:literal,)* }
        stores { $($s:ident $wide:literal,)* }
    ) => {
        /// What a value is worked out by.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u8)]
        enum Kind {
            $($v,)*
            $($l,)*
            I32Const,
            I64Const,
            F32Const,
            F64Const,
            GlobalGet,
            /// Whether a value is other than 0.
            Holds,
            /// What a function gives that only reads.
            Call,
        }

        fn value(op: &Operator) -> Option<(Kind, u8, ValType, u32)> {
            Some(match op {
                $(Operator::$v => (Kind::$v, $takes, ValType::$vt, $work),)*
                _ => return None,
            })
        }

        /// A load: its kind, type, bytes and offset.
        fn load(op: &Operator) -> Option<(Kind, ValType, u64, u64)> {
            Some(match op {
                $(Operator::$l { memarg } => (Kind::$l, ValType::$lt, $bytes, memarg.offset),)*
                _ => return None,
            })
        }

        /// A store's bytes and offset.
        fn store(op: &Operator) -> Option<(u64, u64)> {
            Some(match op {
                $(Operator::$s { memarg } => ($wide, memarg.offset),)*
                _ => return None,
            })
        }
    };
}

/// How many values `op` takes, if all it does is make one, whatever they are.
pub fn makes(op: &Operator) -> Option<u8> {
    use Kind::{I32DivS, I32DivU, I32RemS, I32RemU, I64DivS, I64DivU, I64RemS, I64RemU};
    match op {
        Operator::LocalGet { .. }
        | Operator::GlobalGet { .. }
        | Operator::I32Const { .. }
        | Operator::I64Const { .. }
        | Operator::F32Const { .. }
        | Operator::F64Const { .. } => Some(0),
        _ => match value(op)? {
            (I32DivS | I32DivU | I32RemS | I32RemU, ..)
            | (I64DivS | I64DivU | I64RemS | I64RemU, ..) => None,
            (_, takes, ..) => Some(takes),
        },
    }
}

operations! {
    values {
        I32Add 2 I32 1,
        I32Mul 2 I32 3,
        I32And 2 I32 1,
        I32Or 2 I32 1,
        I32Xor 2 I32 1,
        I32Sub 2 I32 1,
        I32Shl 2 I32 1,
        I32ShrS 2 I32 1,
        I32ShrU 2 I32 1,
        I32Rotl 2 I32 1,
        I32Rotr 2 I32 1,
        I32DivS 2 I32 3,
        I32DivU 2 I32 3,
        I32RemS 2 I32 3,
        I32RemU 2 I32 3,
        I32Eq 2 I32 1,
        I32Ne 2 I32 1,
        I32LtS 2 I32 1,
        I32LtU 2 I32 1,
        I32GtS 2 I32 1,
        I32GtU 2 I32 1,
        I32LeS 2 I32 1,
        I32LeU 2 I32 1,
        I32GeS 2 I32 1,
        I32GeU 2 I32 1,
        I32Eqz 1 I32 1,
        I32Clz 1 I32 2,
        I32Ctz 1 I32 2,
        I32Popcnt 1 I32 3,
        I32Extend8S 1 I32 1,
        I32Extend16S 1 I32 1,
        I32TruncSatF32S 1 I32 3,
        I32TruncSatF64S 1 I32 3,
        I64Add 2 I64 1,
        I64Mul 2 I64 3,
        I64And 2 I64 1,
        I64Or 2 I64 1,
        I64Xor 2 I64 1,
        I64Sub 2 I64 1,
        I64Shl 2 I64 1,
        I64ShrS 2 I64 1,
        I64ShrU 2 I64 1,
        I64Rotl 2 I64 1,
        I64Rotr 2 I64 1,
        I64DivS 2 I64 3,
        I64DivU 2 I64 3,
        I64RemS 2 I64 3,
        I64RemU 2 I64 3,
        I64Eq 2 I32 1,
        I64Ne 2 I32 1,
        I64LtS 2 I32 1,
        I64LtU 2 I32 1,
        I64GtS 2 I32 1,
        I64GtU 2 I32 1,
        I64LeS 2 I32 1,
        I64LeU 2 I32 1,
        I64GeS 2 I32 1,
        I64GeU 2 I32 1,
        I64Eqz 1 I32 1,
        I64Clz 1 I64 2,
        I64Ctz 1 I64 2,
        I64Popcnt 1 I64 3,
        I64Extend8S 1 I64 1,
        I64Extend16S 1 I64 1,
        I64TruncSatF32S 1 I64 3,
        I64TruncSatF64S 1 I64 3,
        I64Extend32S 1 I64 1,
        I64ExtendI32S 1 I64 1,
        I64ExtendI32U 1 I64 1,
        I32WrapI64 1 I32 1,
        I64TruncSatF32U 1 I64 3,
        I64TruncSatF64U 1 I64 3,
        I32ReinterpretF32 1 I32 1,
        I64ReinterpretF64 1 I64 1,
        F32ReinterpretI32 1 F32 1,
        F64ReinterpretI64 1 F64 1,
        F32DemoteF64 1 F32 3,
        F64PromoteF32 1 F64 3,
        F32Add 2 F32 3,
        F32Sub 2 F32 3,
        F32Mul 2 F32 3,
        F32Div 2 F32 3,
        F32Eq 2 I32 1,
        F32Ne 2 I32 1,
        F32Lt 2 I32 1,
        F32Gt 2 I32 1,
        F32Le 2 I32 1,
        F32Ge 2 I32 1,
        F32Sqrt 1 F32 3,
        F32Neg 1 F32 3,
        F32Abs 1 F32 3,
        F32Floor 1 F32 3,
        F32Ceil 1 F32 3,
        F32Trunc 1 F32 3,
        F32Nearest 1 F32 3,
        F32ConvertI32S 1 F32 3,
        F32ConvertI32U 1 F32 3,
        F32ConvertI64S 1 F32 3,
        F32ConvertI64U 1 F32 3,
        F64Add 2 F64 3,
        F64Sub 2 F64 3,
        F64Mul 2 F64 3,
        F64Div 2 F64 3,
        F64Eq 2 I32 1,
        F64Ne 2 I32 1,
        F64Lt 2 I32 1,
        F64Gt 2 I32 1,
        F64Le 2 I32 1,
        F64Ge 2 I32 1,
        F64Sqrt 1 F64 3,
        F64Neg 1 F64 3,
        F64Abs 1 F64 3,
        F64Floor 1 F64 3,
        F64Ceil 1 F64 3,
        F64Trunc 1 F64 3,
        F64Nearest 1 F64 3,
        F64ConvertI32S 1 F64 3,
        F64ConvertI32U 1 F64 3,
        F64ConvertI64S 1 F64 3,
        F64ConvertI64U 1 F64 3,
    }
    loads {
        I32Load I32 4,
        I64Load I64 8,
        F32Load F32 4,
        F64Load F64 8,
        V128Load V128 16,
        I32Load8S I32 1,
        I32Load8U I32 1,
        I32Load16S I32 2,
        I32Load16U I32 2,
        I64Load8S I64 1,
        I64Load8U I64 1,
        I64Load16S I64 2,
        I64Load16U I64 2,
        I64Load32S I64 4,
        I64Load32U I64 4,
    }
    stores {
        I32Store 4,
        I64Store 8,
        F32Store 4,
        F64Store 8,
        V128Store 16,
        I32Store8 1,
        I32Store16 2,
        I64Store8 1,
        I64Store16 2,
        I64Store32 4,
    }
}

/// What a value is made of: an operation, the numbers of what it takes, and what is
/// written with it.
type Key = (Kind, u32, u32, u64);
/// A condition as a comparison, and whether it says the opposite of it.
type Says = (Key, bool);

/// A value on the stack.
#[derive(Clone, Copy)]
struct Value {
    n: u32,
    /// Where the operations that make it start, if nothing else stands among them.
    from: Option<u32>,
    work: u32,
    /// Whether a local or a constant gives it.
    kept: bool,
    says: Option<Says>,
}

/// An open block.
struct Block {
    /// The place of its `else` or `end`, whichever comes next.
    end: u32,
    /// Whether it is an `if`, and whether that is past its `else`.
    arm: bool,
    second: bool,
    loops: bool,
    /// How many changes of locals and how many entries hold on every way to its end.
    changes: usize,
    entries: usize,
    /// How many there were at its start.
    first: (usize, usize),
    /// The most changes that a jump to its end had behind it, or had in this arm.
    most: usize,
    /// The locals that differ between the ways to its end.
    differ: Vec<u32>,
    /// Whether a jump goes to its end.
    left: bool,
    /// Whether the first arm of an `if` with an `else` never gets to the end.
    alone: bool,
    /// The condition of an `if`.
    says: Option<Says>,
}

/// What takes the place of operations.
enum Edit<'a> {
    /// Nothing.
    Cut,
    Op(Operator<'a>),
    /// The value of a local.
    Local(u32),
    /// The value made at a place.
    Made(u32, ValType),
    /// The quotient of a division whose rest was made at a place.
    Quotient(u32, ValType),
    /// The rest of a division whose quotient was made at a place.
    Rest(u32, ValType),
}

struct Scan<'a> {
    /// The number each local holds; the last is the state of the memory.
    now: Vec<u32>,
    changes: Vec<(u32, u32)>,
    /// The number of a key and where it was made, or for a condition whether it holds.
    known: HashMap<Key, (u32, u32), BuildHasherDefault<Mix>>,
    entries: Vec<Key>,
    /// For each number the local that has held it longest.
    holder: Vec<u32>,
    /// For each number the whole constant that it is, and whether that has 64 bits.
    fixed: Vec<Option<(bool, i64)>>,
    /// The bits that the value of a number may have, where not all.
    bits: HashMap<u32, u64, BuildHasherDefault<Mix>>,
    stack: Vec<Value>,
    blocks: Vec<Block>,
    /// The place after the last operation that did more than work out a value.
    clean: u32,
    /// The last place that may end the program or go elsewhere.
    leave: u32,
    /// The loads of this state of the memory: address, offset, bytes, key.
    loads: Vec<(u32, u64, u64, Key)>,
    edits: Vec<(u32, u32, Edit<'a>)>,
}

const NONE: u32 = u32::MAX;

/// The comparison a key makes, its opposite as the same one.
fn says(key: Key) -> Option<Says> {
    use Kind::*;
    let (k, a, b, _) = key;
    let (k, a, b, not) = match k {
        I32LtS | I32LtU | I64LtS | I64LtU => (k, a, b, false),
        I32GtS => (I32LtS, b, a, false),
        I32GtU => (I32LtU, b, a, false),
        I64GtS => (I64LtS, b, a, false),
        I64GtU => (I64LtU, b, a, false),
        I32GeS => (I32LtS, a, b, true),
        I32GeU => (I32LtU, a, b, true),
        I64GeS => (I64LtS, a, b, true),
        I64GeU => (I64LtU, a, b, true),
        I32LeS => (I32LtS, b, a, true),
        I32LeU => (I32LtU, b, a, true),
        I64LeS => (I64LtS, b, a, true),
        I64LeU => (I64LtU, b, a, true),
        I32Eq | I64Eq => (k, a.min(b), a.max(b), false),
        I32Ne => (I32Eq, a.min(b), a.max(b), true),
        I64Ne => (I64Eq, a.min(b), a.max(b), true),
        I64Eqz => (I64Eqz, a, 0, false),
        _ => return None,
    };
    // The mark keeps what is known of it apart from the number of its value.
    Some(((k, a, b, u64::MAX), not))
}

fn commutes(k: Kind) -> bool {
    use Kind::*;
    matches!(
        k,
        I32Add | I32Mul | I32And | I32Or | I32Xor | I64Add | I64Mul | I64And | I64Or | I64Xor
    )
}

/// The other half of a division.
struct Half {
    kind: Kind,
    /// Whether it is the quotient.
    quotient: bool,
    signed: bool,
    ty: ValType,
}

impl Half {
    /// The operation that gives the quotient.
    fn divides<'a>(&self) -> Operator<'a> {
        match (self.ty, self.signed) {
            (ValType::I32, true) => Operator::I32DivS,
            (ValType::I32, false) => Operator::I32DivU,
            (_, true) => Operator::I64DivS,
            (_, false) => Operator::I64DivU,
        }
    }
}

fn other(k: Kind) -> Option<Half> {
    use Kind::*;
    let (kind, quotient, signed, ty) = match k {
        I32DivS => (I32RemS, false, true, ValType::I32),
        I32DivU => (I32RemU, false, false, ValType::I32),
        I64DivS => (I64RemS, false, true, ValType::I64),
        I64DivU => (I64RemU, false, false, ValType::I64),
        I32RemS => (I32DivS, true, true, ValType::I32),
        I32RemU => (I32DivU, true, false, ValType::I32),
        I64RemS => (I64DivS, true, true, ValType::I64),
        I64RemU => (I64DivU, true, false, ValType::I64),
        _ => return None,
    };
    Some(Half {
        kind,
        quotient,
        signed,
        ty,
    })
}

impl<'a> Scan<'a> {
    fn fresh(&mut self) -> u32 {
        self.holder.push(NONE);
        self.fixed.push(None);
        self.holder.len() as u32 - 1
    }

    fn pop(&mut self) -> Value {
        match self.stack.pop() {
            Some(v) => v,
            None => Value {
                n: self.fresh(),
                from: None,
                work: 0,
                says: None,
                kept: false,
            },
        }
    }

    fn set(&mut self, l: u32, n: u32) {
        let old = std::mem::replace(&mut self.now[l as usize], n);
        self.changes.push((l, old));
        if (l as usize) < self.now.len() - 1 {
            let h = self.holder[n as usize];
            if h == NONE || self.now[h as usize] != n {
                self.holder[n as usize] = l;
            }
        }
    }

    fn differs(&mut self, l: u32) {
        let n = self.fresh();
        self.set(l, n);
    }

    /// Goes on with another state of the memory.
    fn wrote(&mut self) {
        self.differs(self.now.len() as u32 - 1);
        self.loads.clear();
    }

    fn enter(&mut self, key: Key, n: u32, at: u32) {
        self.known.entry(key).or_insert_with(|| {
            self.entries.push(key);
            (n, at)
        });
    }

    /// The constant that a value is.
    fn constant_of(&self, v: &Value) -> Option<i64> {
        Some((*self.fixed.get(v.n as usize)?)?.1)
    }

    /// The bits that a value may have. One of 32 bits has no more, which this does not say.
    fn may(&self, v: &Value) -> u64 {
        match self.constant_of(v) {
            Some(c) => c as u64,
            None => self.bits.get(&v.n).copied().unwrap_or(u64::MAX),
        }
    }

    fn limit(&mut self, n: u32, bits: u64) {
        if bits != u64::MAX {
            self.bits.insert(n, bits);
        }
    }

    /// Whether a condition holds, where that is known.
    fn holds(&self, v: &Value) -> Option<bool> {
        if let Some(Some((_, c))) = self.fixed.get(v.n as usize) {
            return Some(*c != 0);
        }
        let (key, not) = v.says?;
        self.known.get(&key).map(|(n, _)| (*n != 0) != not)
    }

    fn learn(&mut self, s: Option<Says>, holds: bool) {
        if let Some((key, not)) = s {
            self.enter(key, u32::from(holds != not), 0);
        }
    }

    /// Takes the entries from `n` on out again. New ones then take their places, which no
    /// jump before had.
    fn forget(&mut self, n: usize) {
        if n < self.entries.len() {
            for b in self.blocks.iter_mut().filter(|b| b.left) {
                b.entries = b.entries.min(n);
            }
        }
        for key in self.entries.drain(n.min(self.entries.len())..) {
            self.known.remove(&key);
        }
    }

    /// Goes back to the locals before the changes from `n` on, and gives those changed.
    fn undo(&mut self, n: usize) -> Vec<u32> {
        let mut all = Vec::new();
        while self.changes.len() > n {
            let (l, old) = self.changes.pop().expect("a change");
            self.now[l as usize] = old;
            all.push(l);
        }
        all
    }

    /// Takes back what changed after the last jump to the end of a block, where `most` changes
    /// stood, since the code after that jump does not get there. A block around it keeps those
    /// that a jump to its own end had behind it.
    fn unsaid(&mut self, most: usize) {
        if self.changes.len() <= most {
            return;
        }
        for b in self.blocks.iter_mut().filter(|b| b.left && b.most > most) {
            let seen = b.most.min(self.changes.len());
            b.differ
                .extend(self.changes[most..seen].iter().map(|c| c.0));
            b.changes = b.changes.min(most);
            b.most = most;
        }
        self.undo(most);
    }

    /// The operations from `from` to `to` give way to `e`, and what was first made among
    /// them is made no more.
    fn edit(&mut self, from: u32, to: u32, e: Edit<'a>) {
        let kept = self.entries.iter().rposition(|k| self.known[k].1 < from);
        self.forget(kept.map_or(0, |k| k + 1));
        while self.edits.last().is_some_and(|x| x.0 >= from) {
            self.edits.pop();
        }
        self.edits.push((from, to, e));
    }

    /// Where a value's operations start, if they do nothing else.
    fn pure(&self, v: &Value) -> Option<u32> {
        v.from.filter(|f| *f >= self.clean)
    }

    /// Adds a value of the type `ty` that `key` makes at `at`: `v` holds where its
    /// operations start and their work.
    fn make(&mut self, key: Key, ty: ValType, v: Value, at: u32) {
        let from = self.pure(&v);
        let mut kept = false;
        let n = match self.known.get(&key) {
            Some(&(n, made)) => {
                let l = self.holder[n as usize];
                let local = l != NONE && self.now[l as usize] == n;
                if let Some(from) = from.filter(|_| v.work >= if local { 1 } else { WORTH }) {
                    let e = if local {
                        Edit::Local(l)
                    } else {
                        Edit::Made(made, ty)
                    };
                    self.edit(from, at, e);
                    kept = true;
                }
                n
            }
            None => {
                let n = self.fresh();
                self.enter(key, n, at);
                n
            }
        };
        self.stack.push(Value {
            n,
            from,
            work: v.work,
            kept,
            says: says(key).or(Some(((Kind::Holds, n, 0, 0), false))),
        });
    }

    /// Adds a whole constant, which operations from `from` to `at` give.
    fn constant(&mut self, c: (bool, i64), from: Option<u32>, at: u32) {
        let kind = if c.0 { Kind::I64Const } else { Kind::I32Const };
        let v = Value { from, ..NOTHING };
        self.make((kind, 0, 0, c.1 as u64), ValType::I64, v, at);
        let top = self.stack.last_mut().expect("a value");
        top.kept = true;
        self.fixed[top.n as usize] = Some(c);
    }

    /// Marks a jump to the end of the block `depth` levels out.
    fn jump(&mut self, depth: u32) {
        let Some(k) = self.blocks.len().checked_sub(1 + depth as usize) else {
            return;
        };
        if self.blocks[k].loops {
            return;
        }
        // An arm's changes are undone at its end, so the block has to keep them itself.
        let (c, e) = self.blocks[k + 1..]
            .iter()
            .find(|b| b.arm)
            .map_or((self.changes.len(), self.entries.len()), |b| b.first);
        let changed: Vec<u32> = self.changes[c.min(self.changes.len())..]
            .iter()
            .map(|c| c.0)
            .collect();
        let b = &mut self.blocks[k];
        b.differ.extend(changed);
        b.changes = b.changes.min(c);
        b.most = b.most.max(c);
        b.entries = b.entries.min(e);
        b.left = true;
    }
}

/// Where the block that each operation opens has its `else` or `end`.
fn ends(ops: &[Operator]) -> Vec<u32> {
    let mut ends = vec![0; ops.len()];
    let mut open = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => open.push(at),
            Operator::Else => {
                if let Some(start) = open.pop() {
                    ends[start] = at as u32;
                }
                open.push(at);
            }
            Operator::End => {
                if let Some(start) = open.pop() {
                    ends[start] = at as u32;
                }
            }
            _ => {}
        }
    }
    ends
}

/// `ops` without the work done twice. `locals` takes the locals that keep a value longer.
/// The first `params` hold a value at the start, the others 0.
///
/// `reads` gives for a function that only reads how many arguments it takes, at most two, and
/// its type: it gives the same for the same arguments until the memory changes.
pub fn once<'a>(
    ops: Vec<Operator<'a>>,
    locals: &mut Vec<ValType>,
    params: usize,
    reads: impl Fn(u32) -> Option<(usize, ValType)>,
) -> Vec<Operator<'a>> {
    let ends = ends(&ops);
    let memory = locals.len() as u32;
    // Every change of a local or of the memory, for the loops.
    let mut writes: Vec<(u32, u32)> = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        match op {
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                writes.push((at as u32, *local_index));
            }
            Operator::Call { function_index } if reads(*function_index).is_some() => {}
            _ if touches(op) => writes.push((at as u32, memory)),
            _ => {}
        }
    }
    let mut s = Scan {
        now: (0..=memory).collect(),
        changes: Vec::new(),
        known: HashMap::default(),
        entries: Vec::new(),
        holder: (0..=memory)
            .map(|l| if l < memory { l } else { NONE })
            .collect(),
        fixed: vec![None; memory as usize + 1],
        bits: HashMap::default(),
        stack: Vec::new(),
        blocks: Vec::new(),
        clean: 0,
        leave: 0,
        loads: Vec::new(),
        edits: Vec::new(),
    };
    for l in params..locals.len() {
        let wide = locals[l] == ValType::I64;
        if wide || locals[l] == ValType::I32 {
            s.constant((wide, 0), None, 0);
            s.now[l] = s.pop().n;
        }
    }
    let mut at = 0;
    while at < ops.len() {
        let here = at as u32;
        let op = &ops[at];
        at += 1;
        if let Some((kind, takes, ty, work)) = value(op) {
            let b = if takes == 2 { s.pop() } else { NOTHING };
            let a = s.pop();
            let from = if takes == 2 {
                b.from.and(a.from)
            } else {
                a.from
            };
            // A product by 2, 4 or 8 takes one step, and may be part of an address.
            let scaled = matches!(kind, Kind::I32Mul | Kind::I64Mul)
                && matches!(s.fixed.get(b.n as usize), Some(Some((_, 2 | 4 | 8))));
            let mut kind = kind;
            if kind == Kind::I64ExtendI32S && s.may(&a) >> 31 == 0 {
                // The upper half is 0 already.
                kind = Kind::I64ExtendI32U;
                s.edit(here, here, Edit::Op(Operator::I64ExtendI32U));
            }
            if matches!(kind, Kind::I32And | Kind::I64And) {
                // A constant with each bit that the value may have changes nothing.
                let all = s
                    .constant_of(&b)
                    .is_some_and(|c| s.may(&a) & !(c as u64) == 0);
                if let Some(from) = s.pure(&b).filter(|_| all) {
                    s.edit(from, here, Edit::Cut);
                    s.stack.push(a);
                    continue;
                }
            }
            let mut work = if scaled { 1 } else { work } + a.work + b.work;
            let (x, y) = if commutes(kind) && a.n > b.n {
                (b.n, a.n)
            } else {
                (a.n, b.n)
            };
            if a.kept && (takes == 1 || b.kept) && says((kind, x, y, 0)).is_some() {
                // The jump after a comparison reads the flags. To keep it takes more steps than
                // to compare again what is kept anyway.
                work = 1;
            }
            let v = Value {
                from,
                work,
                ..NOTHING
            };
            let known = |v: &Value| Some(s.fixed.get(v.n as usize).copied()??.1);
            let known = (known(&a), if takes == 2 { known(&b) } else { Some(0) });
            if let (Some(p), Some(q)) = known {
                if let Some(c) = folded(kind, p, q) {
                    let c = (ty == ValType::I64, c);
                    if let Some(from) = s.pure(&v) {
                        s.edit(from, here, Edit::Op(constant(c)));
                    }
                    s.constant(c, v.from, here);
                    continue;
                }
            }
            if let Some(half) = other(kind) {
                s.divide(&ops, here, (kind, x, y, 0), half, &v);
            }
            s.make((kind, x, y, 0), ty, v, here);
            let made = s.stack.last().expect("a value").n;
            let (p, q) = (s.may(&a), s.may(&b));
            let by = s.constant_of(&b);
            let bits = match (kind, by) {
                (Kind::I32And | Kind::I64And, _) => p & q,
                (Kind::I32Or | Kind::I32Xor | Kind::I64Or | Kind::I64Xor, _) => p | q,
                (Kind::I32ShrU, Some(by)) => (p & 0xFFFF_FFFF) >> (by & 31),
                (Kind::I64ShrU, Some(by)) => p >> (by & 63),
                (Kind::I64ExtendI32U | Kind::I32WrapI64, _) => p & 0xFFFF_FFFF,
                _ => u64::MAX,
            };
            s.limit(made, bits);
            if kind == Kind::I32Eqz {
                // It says the opposite of what it is made of.
                let top = s.stack.last_mut().expect("a value");
                top.says = Some(
                    a.says
                        .map_or(((Kind::Holds, a.n, 0, 0), true), |(k, not)| (k, !not)),
                );
            }
            continue;
        }
        // The test of a frame ends the program if the stack is full, so it stays though
        // nothing reads it ([`crate::choose::changeless`]).
        if matches!(op, Operator::I64Load8U { .. }) {
            s.pop();
            let n = s.fresh();
            s.stack.push(Value { n, ..NOTHING });
            s.clean = here + 1;
            continue;
        }
        if let Some((kind, ty, bytes, offset)) = load(op) {
            let mut a = s.pop();
            a.work += 3;
            let key = (kind, a.n, s.now[memory as usize], offset);
            if !s.known.contains_key(&key) {
                s.loads.push((a.n, offset, bytes, key));
            }
            s.make(key, ty, a, here);
            let made = s.stack.last().expect("a value").n;
            s.limit(
                made,
                match kind {
                    Kind::I32Load8U | Kind::I64Load8U => 0xFF,
                    Kind::I32Load16U | Kind::I64Load16U => 0xFFFF,
                    Kind::I64Load32U => 0xFFFF_FFFF,
                    _ => u64::MAX,
                },
            );
            continue;
        }
        if let Some((bytes, offset)) = store(op) {
            let v = s.pop();
            let a = s.pop();
            s.stored(op, a.n, v.n, offset, bytes, here);
            s.clean = here + 1;
            continue;
        }
        if let Operator::Call { function_index } = op {
            if let Some((takes, ty)) = reads(*function_index) {
                let b = if takes > 1 { s.pop() } else { NOTHING };
                let a = if takes > 0 { s.pop() } else { NOTHING };
                let from = match takes {
                    0 => Some(here),
                    1 => a.from,
                    _ => b.from.and(a.from),
                };
                let state = s.now[memory as usize];
                let (a, b) = ([0, a.n][takes.min(1)], [0, b.n][takes / 2]);
                let key = (
                    Kind::Call,
                    a,
                    b,
                    u64::from(*function_index) << 32 | u64::from(state),
                );
                let new = !s.known.contains_key(&key);
                let v = Value {
                    from,
                    work: WORTH,
                    ..NOTHING
                };
                s.make(key, ty, v, here);
                if new {
                    // It may end the program, or never end, so it is not left out.
                    s.stack.last_mut().expect("a value").from = None;
                    s.leave = here;
                }
                continue;
            }
        }
        let whole = match op {
            Operator::I32Const { value } => Some((false, i64::from(*value as u32))),
            Operator::I64Const { value } => Some((true, *value)),
            _ => None,
        };
        if let Some(c) = whole {
            s.constant(c, Some(here), here);
            continue;
        }
        let other = match op {
            Operator::F32Const { value } => Some((Kind::F32Const, u64::from(value.bits()))),
            Operator::F64Const { value } => Some((Kind::F64Const, value.bits())),
            Operator::GlobalGet { global_index } => Some((
                Kind::GlobalGet,
                u64::from(*global_index) << 32 | u64::from(s.now[memory as usize]),
            )),
            _ => None,
        };
        if let Some((kind, c)) = other {
            let v = Value {
                from: Some(here),
                ..NOTHING
            };
            s.make((kind, 0, 0, c), ValType::I64, v, here);
            continue;
        }
        match op {
            Operator::LocalGet { local_index } => {
                let n = s.now[*local_index as usize];
                // A constant takes no register.
                if let Some(c) = s.fixed[n as usize] {
                    s.edit(here, here, Edit::Op(constant(c)));
                } else {
                    // Of the copies of a value, the first is read.
                    let h = s.holder[n as usize];
                    if h != NONE && h != *local_index && s.now[h as usize] == n {
                        s.edit(here, here, Edit::Local(h));
                    }
                }
                s.stack.push(Value {
                    n,
                    from: Some(here),
                    work: 0,
                    kept: true,
                    says: Some(((Kind::Holds, n, 0, 0), false)),
                });
                continue;
            }
            Operator::Select => {
                for _ in 0..3 {
                    s.pop();
                }
                let n = s.fresh();
                s.stack.push(Value { n, ..NOTHING });
                continue;
            }
            Operator::LocalSet { local_index } => {
                let v = s.pop();
                s.set(*local_index, v.n);
            }
            Operator::LocalTee { local_index } => {
                let v = s.pop();
                s.set(*local_index, v.n);
                s.stack.push(Value { from: None, ..v });
            }
            Operator::Nop => continue,
            Operator::Drop => {
                let v = s.pop();
                // What only made the value goes too, unless it may end the program.
                if let Some(from) = s.pure(&v).filter(|f| *f > s.leave) {
                    s.edit(from, here, Edit::Cut);
                }
            }
            Operator::Block { .. } | Operator::Loop { .. } => {
                s.stack.clear();
                let loops = matches!(op, Operator::Loop { .. });
                s.open(ends[at - 1], false, loops, None);
                if loops {
                    let end = ends[at - 1];
                    let first = writes.partition_point(|w| w.0 < here);
                    for &(_, l) in writes[first..].iter().take_while(|w| w.0 < end) {
                        s.differs(l);
                    }
                }
                s.leave = here;
            }
            Operator::If { blockty } => {
                let c = s.pop();
                s.stack.clear();
                let end = ends[at - 1] as usize;
                let from = s.pure(&c);
                if let (Some(holds), Some(from)) = (s.holds(&c), from) {
                    let first = matches!(ops[end], Operator::Else);
                    if holds || first {
                        let block = Operator::Block { blockty: *blockty };
                        if holds {
                            s.edit(from, here, Edit::Op(block));
                        } else {
                            s.edit(from, end as u32, Edit::Op(block));
                            at = end + 1;
                        }
                        let end = if holds { end as u32 } else { ends[end] };
                        s.open(end, false, false, None);
                    } else {
                        s.edit(from, end as u32, Edit::Cut);
                        at = end + 1;
                    }
                } else {
                    s.open(end as u32, true, false, c.says);
                    s.learn(c.says, true);
                }
                s.leave = here;
            }
            Operator::Else => {
                at = s.other_arm(&ends, at);
                s.leave = here;
            }
            Operator::End => {
                if s.blocks.is_empty() {
                    break;
                }
                s.close(true);
                s.leave = here;
            }
            Operator::BrIf { relative_depth } => {
                let c = s.pop();
                let from = s.pure(&c);
                if let (Some(false), Some(from)) = (s.holds(&c), from) {
                    s.edit(from, here, Edit::Cut);
                } else {
                    s.jump(*relative_depth);
                    s.learn(c.says, false);
                }
                s.stack.clear();
                s.leave = here;
            }
            Operator::Br { relative_depth } => {
                s.jump(*relative_depth);
                at = s.dead(&ops, &ends);
            }
            Operator::BrTable { targets } => {
                for t in targets.targets().flatten().chain([targets.default()]) {
                    s.jump(t);
                }
                at = s.dead(&ops, &ends);
            }
            Operator::Return | Operator::Unreachable => at = s.dead(&ops, &ends),
            _ => {
                s.stack.clear();
                if touches(op) {
                    s.wrote();
                }
                s.leave = here;
            }
        }
        s.clean = here + 1;
    }
    write(ops, s.edits, locals)
}

const NOTHING: Value = Value {
    n: 0,
    from: None,
    work: 0,
    kept: false,
    says: None,
};

/// The operation that gives a whole constant.
fn constant<'a>((wide, c): (bool, i64)) -> Operator<'a> {
    if wide {
        Operator::I64Const { value: c }
    } else {
        Operator::I32Const { value: c as i32 }
    }
}

/// What an operation gives for two constants, or for the first of them. One of 32 bits
/// fills the lower half.
fn folded(k: Kind, a: i64, b: i64) -> Option<i64> {
    use Kind::*;
    let half = |c: i64| i64::from(c as u32);
    // Wholes of 32 bits are kept without their sign.
    let (x, y) = (a as i32, b as i32);
    let (ua, ub) = (a as u64, b as u64);
    Some(match k {
        I32WrapI64 => half(a),
        I64ExtendI32U => a,
        I64ExtendI32S => i64::from(x),
        I32Clz => i64::from(x.leading_zeros()),
        I64Clz => i64::from(a.leading_zeros()),
        I32Ctz => i64::from(x.trailing_zeros()),
        I64Ctz => i64::from(a.trailing_zeros()),
        I32And | I64And => a & b,
        I32Or | I64Or => a | b,
        I32Xor | I64Xor => a ^ b,
        I32Add => half(a.wrapping_add(b)),
        I32Sub => half(a.wrapping_sub(b)),
        I32Mul => half(a.wrapping_mul(b)),
        I32Shl => half(a << (b & 31)),
        I32ShrS => half(i64::from(x >> (b & 31))),
        I32ShrU => half(a) >> (b & 31),
        I64Add => a.wrapping_add(b),
        I64Sub => a.wrapping_sub(b),
        I64Mul => a.wrapping_mul(b),
        I64Shl => a << (b & 63),
        I64ShrS => a >> (b & 63),
        I64ShrU => (ua >> (b & 63)) as i64,
        I32Eqz | I64Eqz => i64::from(a == 0),
        I32Eq | I64Eq => i64::from(a == b),
        I32Ne | I64Ne => i64::from(a != b),
        I32LtS => i64::from(x < y),
        I32GtS => i64::from(x > y),
        I32LeS => i64::from(x <= y),
        I32GeS => i64::from(x >= y),
        I64LtS => i64::from(a < b),
        I64GtS => i64::from(a > b),
        I64LeS => i64::from(a <= b),
        I64GeS => i64::from(a >= b),
        I32LtU | I64LtU => i64::from(ua < ub),
        I32GtU | I64GtU => i64::from(ua > ub),
        I32LeU | I64LeU => i64::from(ua <= ub),
        I32GeU | I64GeU => i64::from(ua >= ub),
        _ => return None,
    })
}

/// Whether `op` may change the memory or a global.
pub fn writes(op: &Operator) -> bool {
    store(op).is_some() || touches(op)
}

/// Whether `op`, which is no store, may change the memory or a global.
fn touches(op: &Operator) -> bool {
    !(value(op).is_some()
        || load(op).is_some()
        || matches!(
            op,
            Operator::I32Const { .. }
                | Operator::I64Const { .. }
                | Operator::F32Const { .. }
                | Operator::F64Const { .. }
                | Operator::V128Const { .. }
                | Operator::LocalGet { .. }
                | Operator::LocalSet { .. }
                | Operator::LocalTee { .. }
                | Operator::GlobalGet { .. }
                | Operator::Nop
                | Operator::Drop
                | Operator::Select
                | Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Else
                | Operator::End
                | Operator::Br { .. }
                | Operator::BrIf { .. }
                | Operator::BrTable { .. }
                | Operator::Return
                | Operator::Unreachable
        ))
}

impl<'a> Scan<'a> {
    fn open(&mut self, end: u32, arm: bool, loops: bool, says: Option<Says>) {
        let first = (self.changes.len(), self.entries.len());
        self.blocks.push(Block {
            end,
            arm,
            second: false,
            loops,
            changes: usize::MAX,
            entries: usize::MAX,
            first,
            most: first.0,
            differ: Vec::new(),
            left: false,
            alone: false,
            says,
        });
    }

    /// Goes on in the second arm of the last block. The first gets to the end if it `lives`.
    fn turn(&mut self, lives: bool) {
        let b = self.blocks.last().expect("an `if`");
        let (first, most) = (b.first, b.most);
        if !lives {
            self.unsaid(most);
        }
        let changed = self.undo(first.0);
        self.forget(first.1);
        let b = self.blocks.last_mut().expect("an `if`");
        b.second = true;
        b.most = first.0;
        b.alone = !lives && !b.left;
        if lives || b.left {
            b.differ.extend(changed);
        }
        let says = b.says;
        self.learn(says, false);
        self.stack.clear();
    }

    /// Goes on after the `else` before `at`, and gives the place of what comes next.
    fn other_arm(&mut self, ends: &[u32], at: usize) -> usize {
        let b = self.blocks.last_mut().expect("an `if`");
        if b.arm {
            b.end = ends[at - 1];
            self.turn(true);
            return at;
        }
        // The arm before is the only one.
        let end = ends[at - 1];
        self.edit(at as u32 - 1, end - 1, Edit::Cut);
        self.close(true);
        end as usize + 1
    }

    /// Ends the last block, whose code gets to the end if it `lives`.
    fn close(&mut self, lives: bool) {
        let b = self.blocks.pop().expect("an open block");
        self.stack.clear();
        if !lives && (b.left || b.arm && !b.alone) {
            // What changed after the last jump to the end never got there.
            self.unsaid(b.most);
        }
        let mut differ = b.differ;
        if b.arm && !b.alone {
            let changed = self.undo(b.first.0);
            self.forget(b.first.1);
            if lives || b.left {
                differ.extend(changed);
            } else if !b.second {
                // Only the way past the arm is left.
                self.learn(b.says, false);
            }
        } else if b.left {
            let n = b.changes.min(self.changes.len());
            differ.extend(self.changes[n..].iter().map(|c| c.0));
            self.forget(b.entries.min(self.entries.len()));
        }
        differ.sort_unstable();
        differ.dedup();
        for l in differ {
            self.differs(l);
        }
    }

    /// Goes on past code that nothing gets to: gives the place after it.
    fn dead(&mut self, ops: &[Operator], ends: &[u32]) -> usize {
        self.stack.clear();
        loop {
            let Some(b) = self.blocks.last() else {
                return ops.len();
            };
            let end = b.end as usize;
            if matches!(ops[end], Operator::Else) {
                if b.arm {
                    self.turn(false);
                    self.blocks.last_mut().expect("an `if`").end = ends[end];
                    return end + 1;
                }
                let last = ends[end];
                self.edit(end as u32, last - 1, Edit::Cut);
                self.blocks.last_mut().expect("a block").end = last;
                continue;
            }
            let gets = b.left || b.arm && !b.alone;
            self.close(false);
            if gets {
                return end + 1;
            }
        }
    }

    /// Notes a store of `bytes` at `offset` from `a`: what does not overlap stays known.
    fn stored(&mut self, op: &Operator, a: u32, v: u32, offset: u64, bytes: u64, at: u32) {
        let loads = std::mem::take(&mut self.loads);
        let before = self.now.last().copied();
        self.wrote();
        let state = *self.now.last().expect("the memory");
        for (base, from, wide, key) in loads {
            if base == a
                && Some(key.2) == before
                && (from + wide <= offset || offset + bytes <= from)
            {
                let Some(&(n, made)) = self.known.get(&key) else {
                    continue;
                };
                let key = (key.0, key.1, state, key.3);
                self.enter(key, n, made);
                self.loads.push((base, from, wide, key));
            }
        }
        let kind = match op {
            Operator::I32Store { .. } => Kind::I32Load,
            Operator::I64Store { .. } => Kind::I64Load,
            Operator::F32Store { .. } => Kind::F32Load,
            Operator::F64Store { .. } => Kind::F64Load,
            _ => return,
        };
        // A later load gives what was stored, which is on the stack until here.
        let key = (kind, a, state, offset);
        self.enter(key, v, at - 1);
        self.loads.push((a, offset, bytes, key));
    }

    /// Takes a division at `at` from its other half, if that was made before. `v` is what
    /// it is made of.
    fn divide(&mut self, ops: &[Operator], at: u32, key: Key, half: Half, v: &Value) {
        let by = match &ops[at as usize - 1] {
            Operator::I32Const { value } => Some(i64::from(*value)),
            Operator::I64Const { value } => Some(*value),
            _ => None,
        };
        // Whether the quotient may end the program where the rest does not.
        let ends = half.signed && by.is_none_or(|c| c == 0 || c == -1);
        let simple = by.is_some_and(|c| c == -1 || !half.signed && (c as u64).is_power_of_two());
        let made = self.known.get(&(half.kind, key.1, key.2, 0)).map(|k| k.1);
        if let (Some(made), false, false) = (made, simple, self.known.contains_key(&key)) {
            if half.quotient {
                self.edit(at, at, Edit::Rest(made, half.ty));
            } else if let Some(from) = self.pure(v).filter(|_| !ends || self.leave <= made) {
                self.edit(from, at, Edit::Quotient(made, half.ty));
            }
        }
        if by.is_none_or(|c| c == 0 || c == -1) {
            self.leave = at;
        }
    }
}

/// `ops` with the edits made.
fn write<'a>(
    ops: Vec<Operator<'a>>,
    edits: Vec<(u32, u32, Edit<'a>)>,
    locals: &mut Vec<ValType>,
) -> Vec<Operator<'a>> {
    if edits.is_empty() {
        return ops;
    }
    // The local that keeps the value made at a place, or the quotient made with it.
    let mut kept: HashMap<(u32, bool), u32, BuildHasherDefault<Mix>> = HashMap::default();
    let mut new = |ty: ValType| {
        locals.push(ty);
        locals.len() as u32 - 1
    };
    for (_, _, e) in &edits {
        match e {
            Edit::Made(at, ty) | Edit::Rest(at, ty) => {
                kept.entry((*at, false)).or_insert_with(|| new(*ty));
            }
            Edit::Quotient(at, ty) => {
                kept.entry((*at, true)).or_insert_with(|| new(*ty));
            }
            _ => {}
        }
    }
    let get = |local_index| Operator::LocalGet { local_index };
    // Takes the last value from the stack to read it again.
    let again = |out: &mut Vec<Operator<'a>>, local_index: u32| match out.last() {
        Some(Operator::LocalGet { .. } | Operator::I32Const { .. } | Operator::I64Const { .. }) => {
            out.pop().expect("an operation")
        }
        _ => {
            out.push(Operator::LocalSet { local_index });
            get(local_index)
        }
    };
    let steps = |ty| match ty {
        ValType::I32 => [Operator::I32Mul, Operator::I32Sub],
        _ => [Operator::I64Mul, Operator::I64Sub],
    };
    let mut out = Vec::with_capacity(ops.len() + 8 * edits.len());
    let mut edits = edits.into_iter().peekable();
    let mut ops = ops.into_iter().enumerate();
    while let Some((at, op)) = ops.next() {
        let mut at = at as u32;
        if let Some((_, to, e)) = edits.next_if(|e| e.0 == at) {
            if to > at {
                ops.nth((to - at) as usize - 1);
                at = to;
            }
            match e {
                Edit::Cut => {}
                Edit::Op(op) => out.push(op),
                Edit::Local(l) => out.push(get(l)),
                Edit::Made(made, _) => out.push(get(kept[&(made, false)])),
                Edit::Quotient(made, _) => out.push(get(kept[&(made, true)])),
                Edit::Rest(made, ty) => {
                    let by = again(&mut out, new(ty));
                    out.extend([get(kept[&(made, false)]), by]);
                    out.extend(steps(ty));
                }
            }
        } else if let Some(&quotient) = kept.get(&(at, true)) {
            let half = other(value(&op).expect("a division").0).expect("a division");
            let by = again(&mut out, new(half.ty));
            let n = again(&mut out, new(half.ty));
            out.extend([n.clone(), n, by.clone(), half.divides()]);
            out.extend([
                Operator::LocalTee {
                    local_index: quotient,
                },
                by,
            ]);
            out.extend(steps(half.ty));
        } else {
            out.push(op);
        }
        if let Some(&local_index) = kept.get(&(at, false)) {
            out.push(Operator::LocalTee { local_index });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call that only reads is made again after a write alone, and is made though nothing
    /// reads what it gives, since it may end the program.
    #[test]
    fn a_call_that_only_reads_is_made_once() {
        let call = Operator::Call { function_index: 7 };
        let write = Operator::GlobalSet { global_index: 0 };
        let calls = |between: &[Operator<'static>], reads: bool| {
            let twice = [Operator::I64Add, Operator::Drop, Operator::End];
            let ops = [
                std::slice::from_ref(&call),
                between,
                std::slice::from_ref(&call),
                &twice,
            ]
            .concat();
            let reads = |_| reads.then_some((0, ValType::I64));
            let left = once(ops, &mut vec![ValType::I64], 0, reads);
            left.iter()
                .filter(|op| matches!(op, Operator::Call { .. }))
                .count()
        };
        let writes = [Operator::I32Const { value: 1 }, write];
        assert_eq!(calls(&[], true), 1);
        assert_eq!(calls(&writes, true), 2);
        assert_eq!(calls(&[], false), 2);
    }
}
