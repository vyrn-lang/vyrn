//! A chain of tests of one local against constants, `if x == 3 { .. } else if x == 7 { .. }`,
//! as one jump through a table.
//!
//! A `match` on literals and one on the tag of a union both come out of the lowering as such a
//! chain, which takes longer the later the arm stands. The table takes the same time for each
//! arm. Only the tests go: each arm keeps its instructions and their order, so a position in
//! the body still has its line.

use std::ops::Range;

use wasm_encoder::{BlockType, Catch, Instruction, ValType};

use super::Frame;

/// The fewest arms a table is worth: it costs a subtraction, a jump into the arm and one out.
const ARMS: usize = 4;

/// The most entries of a table for each arm of it.
const SPREAD: u64 = 8;

/// One test at the head of an `if`.
struct Test {
    local: u32,
    /// The type of the local.
    ty: ValType,
    is: i64,
    /// Where the `if` stands.
    at: usize,
}

/// The value of the constant that starts at `*i`, narrowed to fewer bits or not, with `*i` past
/// it.
fn constant(body: &[Instruction], i: &mut usize) -> Option<(ValType, i64)> {
    let mut got = match body.get(*i)? {
        Instruction::I32Const(c) => (ValType::I32, i64::from(*c)),
        Instruction::I64Const(c) => (ValType::I64, *c),
        _ => return None,
    };
    *i += 1;
    if let (ValType::I64, Some(Instruction::I32WrapI64)) = (got.0, body.get(*i)) {
        got = (ValType::I32, i64::from(got.1 as i32));
        *i += 1;
    }
    let mask = (got.0 == ValType::I32).then(|| &body[*i..]);
    if let Some([Instruction::I32Const(m), Instruction::I32And, ..]) = mask {
        got.1 = i64::from(got.1 as i32 & m);
        *i += 2;
    }
    Some(got)
}

/// The test that starts at `i`.
fn test(body: &[Instruction], mut i: usize) -> Option<Test> {
    let Instruction::LocalGet(local) = body.get(i)? else {
        return None;
    };
    i += 1;
    let (ty, is) = constant(body, &mut i)?;
    match (ty, body.get(i)?, body.get(i + 1)?) {
        (ValType::I32, Instruction::I32Eq, Instruction::If(_))
        | (ValType::I64, Instruction::I64Eq, Instruction::If(_)) => Some(Test {
            local: *local,
            ty,
            is,
            at: i + 1,
        }),
        _ => None,
    }
}

/// The arms of a chain: the constant of each and its rows, then the rows of the last `else`.
struct Chain {
    local: u32,
    ty: ValType,
    /// The type of the value each arm leaves, if it leaves one.
    gives: Option<ValType>,
    arms: Vec<(i64, Range<usize>)>,
    rest: Option<Range<usize>>,
    /// The end of the outermost `if`.
    end: usize,
}

/// The value the `if` `ins` leaves, if any. `None` for one that takes some.
fn gives(ins: &Instruction) -> Option<Option<ValType>> {
    match ins {
        Instruction::If(BlockType::Empty) => Some(None),
        Instruction::If(BlockType::Result(ty)) => Some(Some(*ty)),
        _ => None,
    }
}

/// The body as it was, and as it becomes.
struct Walk<'a> {
    body: &'a [Instruction<'static>],
    /// For each `if`, its `else` and its `end`.
    sides: Vec<(Option<usize>, usize)>,
    out: Vec<Instruction<'static>>,
    /// For each position in `body`, the one in `out` of its instruction, or of the next one
    /// that stays.
    places: Vec<usize>,
    /// For each block open in `body`, its level in `out`.
    open: Vec<u32>,
    /// How many blocks are open in `out`.
    level: u32,
}

/// The `else` and the `end` of each `if` of `body`, by where it stands.
fn sides(body: &[Instruction]) -> Vec<(Option<usize>, usize)> {
    let mut sides = vec![(None, 0); body.len()];
    let mut open = Vec::new();
    for (i, ins) in body.iter().enumerate() {
        match ins {
            Instruction::Block(_)
            | Instruction::Loop(_)
            | Instruction::If(_)
            | Instruction::TryTable(..) => open.push(i),
            Instruction::Else => sides[*open.last().expect("an `else` of an `if`")].0 = Some(i),
            Instruction::End => sides[open.pop().expect("an `end` of a block")].1 = i,
            _ => {}
        }
    }
    sides
}

impl Walk<'_> {
    /// The chain that starts at `i`, where a table is worth it, with its least constant and how
    /// many a table holds.
    fn chain(&self, i: usize) -> Option<(Chain, i64, usize)> {
        let first = test(self.body, i)?;
        let value = gives(&self.body[first.at])?;
        let end = self.sides[first.at].1;
        let mut c = Chain {
            local: first.local,
            ty: first.ty,
            gives: value,
            arms: Vec::new(),
            rest: None,
            end,
        };
        let (mut last, mut closes) = (first, end);
        while let (Some(other), _) = self.sides[last.at] {
            c.arms.push((last.is, last.at + 1..other));
            // The next test is the whole `else`, and its constant a new one.
            let next = test(self.body, other + 1).filter(|t| {
                (t.local, t.ty) == (c.local, c.ty)
                    && gives(&self.body[t.at]) == Some(value)
                    && self.sides[t.at].1 + 1 == closes
                    && c.arms.iter().all(|(is, _)| *is != t.is)
            });
            let Some(next) = next else {
                c.rest = Some(other + 1..closes);
                break;
            };
            (last, closes) = (next, closes - 1);
        }
        if c.rest.is_none() {
            c.arms.push((last.is, last.at + 1..closes));
        }
        let least = c.arms.iter().map(|a| a.0).min()?;
        let most = c.arms.iter().map(|a| a.0).max()?;
        let entries = most.abs_diff(least).checked_add(1)?;
        let worth = c.arms.len() >= ARMS && entries <= SPREAD * c.arms.len() as u64;
        worth.then_some((c, least, entries as usize))
    }

    fn put(&mut self, ins: Instruction<'static>) {
        match ins {
            Instruction::Block(_) => self.level += 1,
            Instruction::End => self.level -= 1,
            _ => {}
        }
        self.out.push(ins);
    }

    /// Writes `c` as a jump into one of its arms, which stand one after the other, each at the
    /// end of a block of its own.
    fn table(&mut self, c: &Chain, least: i64, entries: usize) {
        let joins = self.level;
        self.put(Instruction::Block(
            c.gives.map_or(BlockType::Empty, BlockType::Result),
        ));
        let blocks = c.arms.len() + usize::from(c.rest.is_some());
        for _ in 0..blocks {
            self.put(Instruction::Block(BlockType::Empty));
        }
        // Past the last arm stand the rows of the `else`, or the join.
        let other = c.arms.len() as u32;
        let from = |w: &mut Self| {
            w.put(Instruction::LocalGet(c.local));
            match c.ty {
                _ if least == 0 => {}
                ValType::I32 => {
                    w.put(Instruction::I32Const(least as i32));
                    w.put(Instruction::I32Sub);
                }
                _ => {
                    w.put(Instruction::I64Const(least));
                    w.put(Instruction::I64Sub);
                }
            }
        };
        from(self);
        if c.ty == ValType::I64 {
            self.put(Instruction::I64Const(entries as i64));
            self.put(Instruction::I64GeU);
            self.put(Instruction::BrIf(other));
            from(self);
            self.put(Instruction::I32WrapI64);
        }
        let mut to = vec![other; entries];
        for (n, (is, _)) in c.arms.iter().enumerate() {
            to[is.abs_diff(least) as usize] = n as u32;
        }
        self.put(Instruction::BrTable(to.into(), other));
        let outer = self.open.len();
        let arms = c.arms.iter().map(|(_, rows)| rows);
        for (n, rows) in arms.chain(&c.rest).enumerate() {
            self.put(Instruction::End);
            // A branch to the end of any `if` around the rows goes to the join.
            if n < c.arms.len() {
                self.open.push(joins);
            }
            self.rows(rows.clone());
            let leaves = rows.clone().last().is_some_and(|i| {
                matches!(
                    self.body[i],
                    Instruction::Br(_) | Instruction::Return | Instruction::Unreachable
                )
            });
            if n + 1 < blocks && !leaves {
                self.put(Instruction::Br(self.level - 1 - joins));
            }
        }
        self.open.truncate(outer);
        self.put(Instruction::End);
        let now = self.out.len();
        self.places[c.end] = now - 1;
    }

    /// Where a branch of `n` levels goes from here.
    fn label(&self, n: u32) -> u32 {
        match self.open.len().checked_sub(1 + n as usize) {
            Some(at) => self.level - 1 - self.open[at],
            // The body itself is the outermost block.
            None => self.level,
        }
    }

    fn rows(&mut self, rows: Range<usize>) {
        let mut i = rows.start;
        while i < rows.end {
            if let Some((c, least, entries)) = self.chain(i) {
                self.places[i] = self.out.len();
                self.table(&c, least, entries);
                i = c.end + 1;
                continue;
            }
            self.places[i] = self.out.len();
            let ins = match &self.body[i] {
                Instruction::Br(n) => Instruction::Br(self.label(*n)),
                Instruction::BrIf(n) => Instruction::BrIf(self.label(*n)),
                Instruction::BrTable(to, other) => Instruction::BrTable(
                    to.iter().map(|n| self.label(*n)).collect(),
                    self.label(*other),
                ),
                Instruction::TryTable(ty, catches) => {
                    let catches = catches.iter().map(|c| match c {
                        Catch::One { tag, label } => Catch::One {
                            tag: *tag,
                            label: self.label(*label),
                        },
                        c => c.clone(),
                    });
                    Instruction::TryTable(*ty, catches.collect())
                }
                ins => ins.clone(),
            };
            match ins {
                Instruction::Block(_)
                | Instruction::Loop(_)
                | Instruction::If(_)
                | Instruction::TryTable(..) => {
                    self.open.push(self.level);
                    self.level += 1;
                }
                Instruction::End => {
                    self.open.pop();
                    self.level -= 1;
                }
                _ => {}
            }
            self.out.push(ins);
            i += 1;
        }
    }
}

/// Writes each chain of `f` that is worth it as a jump through a table.
pub(super) fn write(f: &mut Frame) {
    // Most bodies hold too few tests for one.
    let starts = |i: &usize| test(&f.body, *i).is_some();
    if (0..f.body.len()).filter(starts).nth(ARMS - 1).is_none() {
        return;
    }
    let body = std::mem::take(&mut f.body);
    let mut w = Walk {
        sides: sides(&body),
        out: Vec::with_capacity(body.len()),
        places: vec![usize::MAX; body.len() + 1],
        body: &body,
        open: Vec::new(),
        level: 0,
    };
    w.rows(0..body.len());
    let Walk {
        out, mut places, ..
    } = w;
    // What went stands where the next instruction that stayed does.
    let mut next = out.len();
    for at in places.iter_mut().rev() {
        next = next.min(*at);
        *at = next;
    }
    f.lines.iter_mut().for_each(|(at, _)| *at = places[*at]);
    f.compared.iter_mut().for_each(|c| c.at = places[c.at]);
    for (from, to) in &mut f.instrument {
        (*from, *to) = (places[*from], places[*to]);
    }
    for v in f.debug.iter_mut().flat_map(|d| &mut d.vars) {
        (v.from, v.to) = (places[v.from], places[v.to]);
    }
    f.body = out;
}
