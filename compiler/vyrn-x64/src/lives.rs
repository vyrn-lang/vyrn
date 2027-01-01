//! Which locals hold a value that something still reads, and one local for each value.
//!
//! [`Lives`] goes backwards over a function. [`split`] takes out each write that nothing
//! reads and gives the values that share a local, but never meet, locals of their own: a
//! register then holds a value only from where it is made to where it is read last.

use crate::once::makes;
use wasmparser::{Operator, ValType};

const NONE: u32 = u32::MAX;

/// A set of locals.
#[derive(Clone, Default)]
pub struct Set(Vec<u64>);

impl Set {
    fn new(count: usize) -> Set {
        Set(vec![0; count.div_ceil(64)])
    }

    pub fn has(&self, l: u32) -> bool {
        self.0[l as usize / 64] >> (l % 64) & 1 != 0
    }

    fn add(&mut self, l: u32) {
        self.0[l as usize / 64] |= 1 << (l % 64);
    }

    fn remove(&mut self, l: u32) {
        self.0[l as usize / 64] &= !(1 << (l % 64));
    }

    /// Adds all of `other`, and gives whether one was new.
    fn join(&mut self, other: &Set) -> bool {
        let mut new = 0;
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            new |= b & !*a;
            *a |= b;
        }
        new != 0
    }

    fn clear(&mut self) {
        self.0.fill(0);
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(k, w)| {
            let mut w = *w;
            std::iter::from_fn(move || {
                let b = w.trailing_zeros();
                w &= w.wrapping_sub(1);
                (b < 64).then_some(64 * k as u32 + b)
            })
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Block,
    Loop,
    If,
}

struct Block {
    kind: Kind,
    start: u32,
    other: u32,
    end: u32,
    /// What is read after a jump to it.
    label: Set,
    /// What is read after a loop.
    past: Set,
}

/// What is read later, at each place that something jumps to.
pub struct Lives {
    /// The blocks by their starts. The first is the function.
    blocks: Vec<Block>,
    /// For the operations that open, part or end a block its number, and for a jump the
    /// block it stands in.
    of: Vec<u32>,
    /// For each block the one around it.
    around: Vec<u32>,
    /// The writes that nothing reads.
    unread: Vec<bool>,
    /// The operations whose values nothing needs, as the places of the first and the last.
    idle: Vec<(u32, u32)>,
    /// What the function reads of the values its locals have at the start.
    pub first: Set,
}

/// Two locals, one of which is a copy of the other somewhere.
struct Pair {
    of: [u32; 2],
    weight: u64,
    /// Whether one is written while the other holds something else that is still read.
    clash: bool,
}

/// The copies of a function: the pairs, and for each local those it is in.
#[derive(Default)]
struct Copies {
    pairs: Vec<Pair>,
    of: Vec<Vec<u32>>,
}

impl Copies {
    /// Finds the pairs that share a type.
    fn of(ops: &[Operator], locals: &[ValType]) -> Copies {
        let mut c = Copies {
            pairs: Vec::new(),
            of: vec![Vec::new(); locals.len()],
        };
        let mut loops = 0;
        let mut open = Vec::new();
        for (at, op) in ops.iter().enumerate() {
            match op {
                Operator::Block { .. } | Operator::If { .. } => open.push(0),
                Operator::Loop { .. } => {
                    open.push(1);
                    loops += 1;
                }
                Operator::End => loops -= open.pop().unwrap_or(0),
                _ => {}
            }
            let (Some(to), Some(from)) = (written(op), copied(ops, at)) else {
                continue;
            };
            if to == from || locals[to as usize] != locals[from as usize] {
                continue;
            }
            let k = c.find(to, from).unwrap_or_else(|| {
                let k = c.pairs.len() as u32;
                c.pairs.push(Pair {
                    of: [to, from],
                    weight: 0,
                    clash: false,
                });
                c.of[to as usize].push(k);
                c.of[from as usize].push(k);
                k
            });
            c.pairs[k as usize].weight += 1 << (3 * loops.min(10));
        }
        c
    }

    fn find(&self, a: u32, b: u32) -> Option<u32> {
        let has = |k: &&u32| self.pairs[**k as usize].of.contains(&b);
        self.of[a as usize].iter().find(has).copied()
    }

    /// Notes the write of `l` at `at`, after which something reads what `live` holds.
    fn write(&mut self, ops: &[Operator], at: usize, l: u32, live: &Set) {
        let Some(of) = self.of.get(l as usize) else {
            return;
        };
        for k in of {
            let p = &mut self.pairs[*k as usize];
            let other = p.of[usize::from(p.of[0] == l)];
            p.clash |= live.has(other) && copied(ops, at) != Some(other);
        }
    }
}

/// The local that `op` writes.
fn written(op: &Operator) -> Option<u32> {
    match op {
        Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
            Some(*local_index)
        }
        _ => None,
    }
}

/// The local whose value the write at `at` takes, if it is a copy.
fn copied(ops: &[Operator], at: usize) -> Option<u32> {
    match ops.get(at.wrapping_sub(1)) {
        Some(Operator::LocalGet { local_index }) => Some(*local_index),
        _ => None,
    }
}

impl Lives {
    /// Looks through `ops`, which use `count` locals.
    pub fn of(ops: &[Operator], count: usize) -> Lives {
        Lives::with(ops, count, &mut Copies::default())
    }

    /// The same, and which pairs of `copies` clash.
    fn with(ops: &[Operator], count: usize, copies: &mut Copies) -> Lives {
        let block = |kind, start| Block {
            kind,
            start,
            other: NONE,
            end: NONE,
            label: Set::new(count),
            past: Set::default(),
        };
        let mut l = Lives {
            blocks: vec![block(Kind::Block, 0)],
            of: vec![NONE; ops.len()],
            around: vec![NONE],
            unread: vec![false; ops.len()],
            idle: Vec::new(),
            first: Set::default(),
        };
        let mut open = vec![0u32];
        for (at, op) in ops.iter().enumerate() {
            let kind = match op {
                Operator::Block { .. } => Kind::Block,
                Operator::Loop { .. } => Kind::Loop,
                Operator::If { .. } => Kind::If,
                Operator::Else => {
                    let b = *open.last().expect("an `if`");
                    l.of[at] = b;
                    l.blocks[b as usize].other = at as u32;
                    continue;
                }
                Operator::End => {
                    let b = open.pop().expect("an open block");
                    l.of[at] = b;
                    l.blocks[b as usize].end = at as u32;
                    continue;
                }
                Operator::Br { .. } | Operator::BrIf { .. } | Operator::BrTable { .. } => {
                    l.of[at] = *open.last().expect("an open block");
                    continue;
                }
                _ => continue,
            };
            let b = l.blocks.len() as u32;
            l.of[at] = b;
            l.around.push(*open.last().expect("the function"));
            l.blocks.push(block(kind, at as u32));
            open.push(b);
        }
        l.scan(ops, count, copies);
        l
    }

    /// Each loop as its start, its end and what a turn of it reads from before.
    pub fn loops(&self) -> impl Iterator<Item = (u32, u32, &Set)> {
        let loops = self.blocks.iter().filter(|b| b.kind == Kind::Loop);
        loops.map(|b| (b.start, b.end, &b.label))
    }

    /// The block that a jump at `at` leads to from `depth` levels in.
    fn target(&self, at: usize, depth: u32) -> usize {
        let mut b = self.of[at];
        for _ in 0..depth {
            b = self.around[b as usize];
        }
        b as usize
    }

    fn scan(&mut self, ops: &[Operator], count: usize, copies: &mut Copies) {
        let mut live = Set::new(count);
        // What the second arm of each open `if` reads.
        let mut others: Vec<Set> = Vec::new();
        let mut at = ops.len();
        while at > 0 {
            at -= 1;
            match &ops[at] {
                Operator::End => {
                    let b = &mut self.blocks[self.of[at] as usize];
                    match b.kind {
                        Kind::Loop => b.past.clone_from(&live),
                        Kind::Block => b.label.clone_from(&live),
                        Kind::If => {
                            b.label.clone_from(&live);
                            others.push(live.clone());
                        }
                    }
                }
                Operator::Else => {
                    let b = &self.blocks[self.of[at] as usize];
                    *others.last_mut().expect("the `end` of the `if`") = live.clone();
                    live.clone_from(&b.label);
                }
                Operator::If { .. } => {
                    live.join(&others.pop().expect("the `end` of the `if`"));
                }
                Operator::Loop { .. } => {
                    let b = &mut self.blocks[self.of[at] as usize];
                    // A jump back reads what the start does, so the scan goes round until
                    // that adds nothing.
                    if b.label.join(&live) {
                        let end = b.end;
                        live.clone_from(&b.past);
                        self.idle.retain(|i| i.0 > end || i.1 < at as u32);
                        at = end as usize;
                    }
                }
                Operator::Br { relative_depth } => {
                    let to = self.target(at, *relative_depth);
                    live.clone_from(&self.blocks[to].label);
                }
                Operator::BrIf { relative_depth } => {
                    let to = self.target(at, *relative_depth);
                    live.join(&self.blocks[to].label);
                }
                Operator::BrTable { targets } => {
                    live.clear();
                    for t in targets.targets().chain([Ok(targets.default())]) {
                        let to = self.target(at, t.expect("a table read before"));
                        live.join(&self.blocks[to].label);
                    }
                }
                Operator::Return | Operator::Unreachable => live.clear(),
                Operator::LocalGet { local_index } => live.add(*local_index),
                Operator::LocalSet { local_index } => {
                    copies.write(ops, at, *local_index, &live);
                    self.unread[at] = !live.has(*local_index);
                    if self.unread[at] {
                        at = self.cut(ops, at);
                    } else {
                        live.remove(*local_index);
                    }
                }
                Operator::LocalTee { local_index } => {
                    copies.write(ops, at, *local_index, &live);
                    self.unread[at] = !live.has(*local_index);
                    live.remove(*local_index);
                }
                Operator::Drop => at = self.cut(ops, at),
                _ => {}
            }
        }
        self.first = live;
    }

    /// Marks the operations that only make the value taken at `at`, and gives the place of
    /// the first.
    fn cut(&mut self, ops: &[Operator], at: usize) -> usize {
        let mut need = 1;
        let mut from = at;
        while need > 0 && from > 0 {
            from -= 1;
            match makes(&ops[from]) {
                Some(takes) => need = need - 1 + usize::from(takes),
                None => return at,
            }
        }
        if need > 0 {
            return at;
        }
        self.idle.push((from as u32, at as u32));
        from
    }
}

/// The values of the locals, as groups that one local has to hold.
struct Groups(Vec<u32>);

impl Groups {
    fn root(&mut self, v: u32) -> u32 {
        let mut v = v;
        while self.0[v as usize] != v {
            let up = self.0[self.0[v as usize] as usize];
            self.0[v as usize] = up;
            v = up;
        }
        v
    }

    fn new_value(&mut self) -> u32 {
        self.0.push(self.0.len() as u32);
        self.0.len() as u32 - 1
    }

    /// Where two ways meet, a local that is read after holds the values of both.
    fn meet(&mut self, read: &Set, a: &[u32], b: &[u32]) {
        for l in read.iter() {
            let (a, b) = (a[l as usize], b[l as usize]);
            if a != b {
                let (a, b) = (self.root(a), self.root(b));
                // The first stands for all, so a parameter keeps its number.
                self.0[a.max(b) as usize] = a.min(b);
            }
        }
    }
}

/// `ops` without the writes that nothing reads, and with a local of its own for each value
/// that meets no other. `locals` are those of `ops`, the first `params` of which hold a
/// value at the start, and become those of the result.
pub fn split<'a>(
    ops: Vec<Operator<'a>>,
    locals: &mut Vec<ValType>,
    params: usize,
) -> Vec<Operator<'a>> {
    let count = locals.len();
    let lives = Lives::of(&ops, count);
    let mut groups = Groups((0..count as u32).collect());
    // The value each local holds, and that of each operation on a local.
    let mut now: Vec<u32> = (0..count as u32).collect();
    let mut values = vec![NONE; ops.len()];
    // For each open block the values at its label, and those at the start of an `if`.
    let mut labels: Vec<Option<Vec<u32>>> = vec![None; lives.blocks.len()];
    let mut arms: Vec<(Vec<u32>, bool)> = Vec::new();
    let mut dead = false;
    let jump = |groups: &mut Groups, labels: &mut Vec<Option<Vec<u32>>>, now: &[u32], to: usize| {
        match &mut labels[to] {
            Some(there) => groups.meet(&lives.blocks[to].label, there, now),
            none => *none = Some(now.to_vec()),
        }
    };
    for (at, op) in ops.iter().enumerate() {
        match op {
            Operator::Loop { .. } => labels[lives.of[at] as usize] = Some(now.clone()),
            Operator::If { .. } => arms.push((now.clone(), dead)),
            Operator::Else => {
                let b = lives.of[at] as usize;
                if !dead {
                    jump(&mut groups, &mut labels, &now, b);
                }
                let arm = arms.last_mut().expect("the `if`");
                now.clone_from(&arm.0);
                dead = arm.1;
            }
            Operator::End => {
                let b = lives.of[at] as usize;
                let block = &lives.blocks[b];
                if block.kind == Kind::Loop {
                    continue;
                }
                if !dead {
                    jump(&mut groups, &mut labels, &now, b);
                }
                if block.kind == Kind::If {
                    let arm = arms.pop().expect("the `if`");
                    if block.other == NONE && !arm.1 {
                        jump(&mut groups, &mut labels, &arm.0, b);
                    }
                }
                dead = match labels[b].take() {
                    Some(there) => {
                        now = there;
                        false
                    }
                    None => true,
                };
            }
            Operator::Return | Operator::Unreachable => dead = true,
            Operator::Br { relative_depth } => {
                if !dead {
                    let to = lives.target(at, *relative_depth);
                    jump(&mut groups, &mut labels, &now, to);
                }
                dead = true;
            }
            Operator::BrIf { relative_depth } if !dead => {
                let to = lives.target(at, *relative_depth);
                jump(&mut groups, &mut labels, &now, to);
            }
            Operator::BrTable { targets } => {
                for t in targets.targets().chain([Ok(targets.default())]) {
                    if !dead {
                        let to = lives.target(at, t.expect("a table read before"));
                        jump(&mut groups, &mut labels, &now, to);
                    }
                }
                dead = true;
            }
            Operator::LocalGet { local_index } => values[at] = now[*local_index as usize],
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index }
                if !lives.unread[at] =>
            {
                let v = groups.new_value();
                now[*local_index as usize] = v;
                values[at] = v;
            }
            _ => {}
        }
    }

    // The locals of the result, in the order of their first use.
    let old = std::mem::take(locals);
    locals.extend(&old[..params]);
    let mut new = vec![NONE; groups.0.len()];
    for (k, n) in new.iter_mut().enumerate().take(params) {
        *n = k as u32;
    }
    let mut idle = lives.idle;
    idle.sort_unstable();
    let mut idle = idle.into_iter().peekable();
    let mut out = Vec::with_capacity(ops.len());
    let mut skip = 0;
    for (at, mut op) in ops.into_iter().enumerate() {
        if let Some((_, last)) = idle.next_if(|i| i.0 as usize == at) {
            skip = last as usize + 1;
        }
        if at < skip {
            continue;
        }
        if let Operator::LocalGet { local_index }
        | Operator::LocalSet { local_index }
        | Operator::LocalTee { local_index } = &mut op
        {
            if values[at] == NONE {
                if matches!(op, Operator::LocalSet { .. }) {
                    out.push(Operator::Drop);
                }
                continue;
            }
            let v = groups.root(values[at]) as usize;
            if new[v] == NONE {
                new[v] = locals.len() as u32;
                locals.push(old[*local_index as usize]);
            }
            *local_index = new[v];
        }
        out.push(op);
    }
    out
}

/// `ops` with one local for a value and its copies, if none of them is written while
/// another still holds what was copied.
pub fn join<'a>(
    mut ops: Vec<Operator<'a>>,
    locals: &[ValType],
    params: usize,
) -> Vec<Operator<'a>> {
    let mut copies = Copies::of(&ops, locals);
    if copies.pairs.is_empty() {
        return ops;
    }
    let lives = Lives::with(&ops, locals.len(), &mut copies);
    // A parameter and a local whose first 0 is read hold two values at the start.
    let given = |l: u32| (l as usize) < params || lives.first.has(l);
    for p in &mut copies.pairs {
        p.clash |= p.of.into_iter().all(given);
    }
    let mut order: Vec<u32> = (0..copies.pairs.len() as u32).collect();
    order.sort_by_key(|k| (std::cmp::Reverse(copies.pairs[*k as usize].weight), *k));
    let mut group: Vec<u32> = (0..locals.len() as u32).collect();
    let mut members: Vec<Vec<u32>> = group.iter().map(|l| vec![*l]).collect();
    for k in order {
        let [a, b] = copies.pairs[k as usize].of.map(|l| group[l as usize]);
        // Of locals that are no copies of each other nothing is known.
        let apart = |x: u32, y: u32| {
            let k = copies.find(x, y);
            k.is_some_and(|k| !copies.pairs[k as usize].clash)
        };
        let (of_a, of_b) = (&members[a as usize], &members[b as usize]);
        if a == b || !of_a.iter().all(|x| of_b.iter().all(|y| apart(*x, *y))) {
            continue;
        }
        // The first stands for all, so a parameter keeps its number.
        let (to, from) = (a.min(b), a.max(b));
        let moved = std::mem::take(&mut members[from as usize]);
        for l in &moved {
            group[*l as usize] = to;
        }
        members[to as usize].extend(moved);
    }
    let mut out: Vec<Operator<'a>> = Vec::with_capacity(ops.len());
    for mut op in ops.drain(..) {
        if let Operator::LocalGet { local_index }
        | Operator::LocalSet { local_index }
        | Operator::LocalTee { local_index } = &mut op
        {
            *local_index = group[*local_index as usize];
        }
        // What is left of a copy does nothing.
        if let (Some(to), Some(Operator::LocalGet { local_index })) = (written(&op), out.last()) {
            if to == *local_index {
                if matches!(op, Operator::LocalSet { .. }) {
                    out.pop();
                }
                continue;
            }
        }
        out.push(op);
    }
    out
}
