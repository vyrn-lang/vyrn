//! Where each local of a function lives: in a register or in a slot of the frame.
//!
//! One scan finds the stretch of code in which a local holds a value and how often it
//! is used, a use inside a loop counting for more and one behind an `if` for less. The
//! most used local then takes the first register that is free for its whole stretch.

use crate::asm::{Reg, Xmm};
use std::collections::BTreeMap;
use wasmparser::{Operator, ValType};

/// The registers of locals. A call may change the first [`LOST`], so only a local that no
/// call crosses lives there, or one used so much that it is saved around each call. A
/// function that uses one of the others saves it.
pub const INTS: [Reg; 8] = [
    Reg::R8,
    Reg::R9,
    Reg::Rdi,
    Reg::R10,
    Reg::Rbx,
    Reg::Rbp,
    Reg::R12,
    Reg::R13,
];
/// How many whole registers, and how many vector registers, a call may change.
pub const LOST: (usize, usize) = (4, 4);
pub const FLOATS: [Xmm; 8] = [
    Xmm(8),
    Xmm(9),
    Xmm(10),
    Xmm(11),
    Xmm(12),
    Xmm(13),
    Xmm(14),
    Xmm(15),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Home {
    /// Nothing reads or writes the local.
    None,
    Int(Reg),
    Float(Xmm),
    Slot(u32),
}

pub struct Homes {
    pub of: Vec<Home>,
    /// The locals whose 0 at the start may be read.
    pub zero: Vec<u32>,
    pub slots: u32,
    /// By the place of a call, the locals to save around it and the slot of each.
    pub around: Vec<(u32, u32, u32)>,
}

/// Whether a value lives in a vector register.
pub fn is_float(t: ValType) -> bool {
    matches!(t, ValType::F32 | ValType::F64 | ValType::V128)
}

#[derive(Clone, Copy)]
struct Life {
    from: u32,
    to: u32,
    weight: u64,
    /// The end of the block of the first use, where that use is a write.
    block: Option<u32>,
    /// `to`, if the value must also outlive every loop that uses it.
    looped: u32,
}

/// Stretches with no two at once, by their start.
#[derive(Default)]
struct Row(BTreeMap<u32, u32>);

/// Whether a call may change the register of a local.
pub fn is_lost(h: Home) -> bool {
    match h {
        Home::Int(r) => INTS[..LOST.0].contains(&r),
        Home::Float(x) => FLOATS[..LOST.1].contains(&x),
        _ => false,
    }
}

/// Finds the first row from `first` on that is free from `from` to `to`, and takes it.
fn seat(rows: &mut [Row], first: usize, from: u32, to: u32) -> Option<usize> {
    let k = rows[first..].iter_mut().position(|r| r.take(from, to))?;
    Some(first + k)
}

impl Row {
    fn take(&mut self, from: u32, to: u32) -> bool {
        let clash = self
            .0
            .range(..=to)
            .next_back()
            .is_some_and(|b| *b.1 >= from);
        if !clash {
            self.0.insert(from, to);
        }
        !clash
    }
}

/// How often code inside `loops` loops and `arms` arms of an `if` is taken to run: eight
/// times as often in a loop, a quarter as often in an arm.
fn weight(loops: usize, arms: usize) -> u64 {
    1 << (3 * loops.min(10) + 2 * (8 - arms.min(8)))
}

/// Finds the home of each local. The first `params` hold a value at the start. `ends`
/// gives the position of the `else` or `end` that closes what each position opens. If
/// `few` arguments are passed, the first two registers may hold locals.
pub fn find(ops: &[Operator], ends: &[u32], locals: &[ValType], params: usize, few: bool) -> Homes {
    let last = ops.len() as u32;
    let mut lives: Vec<Option<Life>> = (0..locals.len())
        .map(|k| {
            (k < params).then_some(Life {
                from: 0,
                to: 0,
                weight: 1,
                block: Some(last),
                looped: 0,
            })
        })
        .collect();
    let mut loops: Vec<(u32, u32)> = Vec::new();
    let mut blocks = vec![(last, false)];
    let mut arms = 0;
    // The place of each call, and the weight of all calls before it.
    let mut calls: Vec<(u32, u64)> = Vec::new();
    let mut called = 0;
    for (at, op) in ops.iter().enumerate() {
        let at = at as u32;
        let end = ends[at as usize];
        let (l, writes) = match op {
            Operator::Loop { .. } => {
                loops.push((at, end));
                blocks.push((end, false));
                continue;
            }
            Operator::Block { .. } => {
                blocks.push((end, false));
                continue;
            }
            Operator::If { .. } => {
                arms += 1;
                blocks.push((end, true));
                continue;
            }
            Operator::Else => {
                blocks.pop();
                blocks.push((end, true));
                continue;
            }
            Operator::End => {
                if loops.last().is_some_and(|l| l.1 == at) {
                    loops.pop();
                }
                if let Some((_, true)) = blocks.pop() {
                    arms -= 1;
                }
                continue;
            }
            // Nothing is read after a call that does not come back.
            Operator::Call { .. }
                if matches!(ops.get(at as usize + 1), Some(Operator::Unreachable)) =>
            {
                continue
            }
            Operator::Call { .. }
            | Operator::MemoryGrow { .. }
            | Operator::MemoryCopy { .. }
            | Operator::MemoryFill { .. } => {
                calls.push((at, called));
                called += weight(loops.len(), arms);
                continue;
            }
            Operator::LocalGet { local_index } => (*local_index, false),
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                (*local_index, true)
            }
            _ => continue,
        };
        let life = lives[l as usize].get_or_insert(Life {
            from: at,
            to: at,
            weight: 0,
            block: writes.then(|| blocks.last().expect("a function's own block").0),
            looped: at,
        });
        life.weight += weight(loops.len(), arms);
        life.to = life.to.max(at);
        life.looped = life.looped.max(at);
        if let Some(outer) = loops.first() {
            life.looped = life.looped.max(outer.1);
        }
        // A loop that began after the value was made may read it on its next turn.
        let param = (l as usize) < params;
        if let Some(q) = loops.iter().find(|q| param || q.0 > life.from) {
            life.to = life.to.max(q.1);
        }
    }

    let mut homes = Homes {
        of: vec![Home::None; locals.len()],
        zero: Vec::new(),
        slots: 0,
        around: Vec::new(),
    };
    calls.push((u32::MAX, called));
    let mut order: Vec<(u32, Life)> = Vec::new();
    for (k, life) in lives.into_iter().enumerate() {
        let Some(mut life) = life else { continue };
        // A use the first write does not come before may read the 0.
        if k >= params && !life.block.is_some_and(|end| life.to <= end) {
            life.from = 0;
            life.to = life.looped;
            homes.zero.push(k as u32);
        }
        order.push((k as u32, life));
    }
    order.sort_by_key(|(k, l)| (std::cmp::Reverse(l.weight), l.to - l.from, *k));
    let mut ints: [Row; INTS.len()] = Default::default();
    let mut floats: [Row; FLOATS.len()] = Default::default();
    let mut slots: Vec<Row> = Vec::new();
    for (k, l) in order {
        let first = calls.partition_point(|c| c.0 < l.from);
        let past = calls.partition_point(|c| c.0 < l.to).max(first);
        let crossed = &calls[first..past];
        let after = |lost: usize| if crossed.is_empty() { 0 } else { lost };
        let mut take = |ints_from, floats_from| {
            if is_float(locals[k as usize]) {
                seat(&mut floats, floats_from, l.from, l.to).map(|r| Home::Float(FLOATS[r]))
            } else {
                seat(&mut ints, ints_from, l.from, l.to).map(|r| Home::Int(INTS[r]))
            }
        };
        let start = if few { 0 } else { 2 };
        let kept = take(after(LOST.0).max(start), after(LOST.1));
        // Saving takes a store and a load at each call, a slot one of them at each use.
        let worth = 2 * (calls[past].1 - calls[first].1) < l.weight;
        let saved = kept.is_none() && worth;
        let taken = if saved { take(start, 0) } else { kept };
        if let (Some(home), false) = (taken, saved) {
            homes.of[k as usize] = home;
            continue;
        }
        let free = slots.iter_mut().position(|r| r.take(l.from, l.to));
        let slot = free.unwrap_or_else(|| {
            let mut row = Row::default();
            row.take(l.from, l.to);
            slots.push(row);
            slots.len() - 1
        }) as u32;
        if taken.is_some() {
            homes.around.extend(crossed.iter().map(|c| (c.0, k, slot)));
        }
        homes.of[k as usize] = taken.unwrap_or(Home::Slot(slot));
    }
    homes.slots = slots.len() as u32;
    homes.around.sort_unstable();
    homes
}
