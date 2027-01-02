//! Where each local of a function lives: in a register or in a slot of the frame.
//!
//! One scan finds, with [`Lives`], the stretch of code in which a local holds a value and how often it
//! is used, a use inside a loop counting for more and one behind an `if` for less. The
//! most used local then takes the first register that is free for its whole stretch.

use crate::lives::{Kind, Lives};
use crate::lost::Lost;
use crate::target::{Locals, Reg, Xmm};
use std::collections::BTreeMap;
use wasmparser::{Operator, ValType};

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
}

/// Stretches with no two at once, by their start.
#[derive(Default)]
struct Row(BTreeMap<u32, u32>);

/// Whether a call may change the register of a local.
pub fn is_lost(of: &Locals, h: Home) -> bool {
    match h {
        Home::Int(r) => of.ints[..of.lost.0].contains(&r),
        Home::Float(x) => of.floats[..of.lost.1].contains(&x),
        _ => false,
    }
}

/// The first row from `first` on that is free from `from` to `to`.
fn seat(rows: &[Row], first: usize, from: u32, to: u32) -> Option<usize> {
    let k = rows[first..].iter().position(|r| r.is_free(from, to))?;
    Some(first + k)
}

impl Row {
    fn is_free(&self, from: u32, to: u32) -> bool {
        let before = self.0.range(..=to).next_back();
        before.is_none_or(|b| *b.1 < from)
    }

    fn take(&mut self, from: u32, to: u32) -> bool {
        let free = self.is_free(from, to);
        if free {
            self.0.insert(from, to);
        }
        free
    }
}

/// How often code inside `loops` loops and `arms` arms of an `if` is taken to run: eight
/// times as often in a loop, a quarter as often in an arm.
fn weight(loops: usize, arms: usize) -> u64 {
    1 << (3 * loops.min(10) + 2 * (8 - arms.min(8)))
}

/// Finds the home of each local. The first `params` hold a value at the start. `of`
/// are the registers, whole ones from `start` on.
pub fn find(
    ops: &[Operator],
    lost: &Lost,
    locals: &[ValType],
    params: usize,
    of: &Locals,
    start: usize,
) -> Homes {
    let read = Lives::of(ops, locals.len());
    let mut lives: Vec<Option<Life>> = (0..locals.len())
        .map(|k| {
            (k < params).then_some(Life {
                from: 0,
                to: 0,
                weight: 1,
            })
        })
        .collect();
    let mut loops = 0;
    let mut arms = 0;
    let mut blocks = vec![Kind::Block];
    // The place of each call, and the weight of all calls before it.
    let mut calls: Vec<(u32, u64)> = Vec::new();
    let mut called = 0;
    // The locals read after a call that the program ends after, and the call.
    let mut last: Vec<(u32, u32)> = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        let at = at as u32;
        let l = match op {
            Operator::Loop { .. } => {
                loops += 1;
                blocks.push(Kind::Loop);
                continue;
            }
            Operator::Block { .. } => {
                blocks.push(Kind::Block);
                continue;
            }
            Operator::If { .. } => {
                arms += 1;
                blocks.push(Kind::If);
                continue;
            }
            Operator::End => {
                match blocks.pop() {
                    Some(Kind::Loop) => loops -= 1,
                    Some(Kind::If) => arms -= 1,
                    _ => {}
                }
                continue;
            }
            Operator::Call { .. }
            | Operator::MemoryGrow { .. }
            | Operator::MemoryCopy { .. }
            | Operator::MemoryFill { .. } => {
                // Where the program ends, a call changes only what is read before that.
                if let Some(read) = lost.reads(ops, at as usize) {
                    last.extend(read.into_iter().map(|l| (l, at)));
                    continue;
                }
                calls.push((at, called));
                called += weight(loops, arms);
                continue;
            }
            Operator::LocalGet { local_index }
            | Operator::LocalSet { local_index }
            | Operator::LocalTee { local_index } => *local_index,
            _ => continue,
        };
        let life = lives[l as usize].get_or_insert(Life {
            from: at,
            to: at,
            weight: 0,
        });
        life.weight += weight(loops, arms);
        life.to = at;
    }
    // A value that the next turn of a loop reads stays for the whole loop.
    for (start, end, live) in read.loops() {
        for l in live.iter() {
            let life = lives[l as usize].as_mut().expect("a use of the local");
            life.from = life.from.min(start);
            life.to = life.to.max(end);
        }
    }

    let mut homes = Homes {
        of: vec![Home::None; locals.len()],
        zero: Vec::new(),
        slots: 0,
        around: Vec::new(),
    };
    calls.push((u32::MAX, called));
    last.sort_unstable();
    last.dedup();
    let mut order: Vec<(u32, Life)> = Vec::new();
    for (k, life) in lives.into_iter().enumerate() {
        let Some(mut life) = life else { continue };
        if k >= params && read.first.has(k as u32) {
            life.from = 0;
            homes.zero.push(k as u32);
        }
        order.push((k as u32, life));
    }
    order.sort_by_key(|(k, l)| (std::cmp::Reverse(l.weight), l.to - l.from, *k));
    let rows = |n: usize| -> Vec<Row> { (0..n).map(|_| Row::default()).collect() };
    let (mut ints, mut floats) = (rows(of.ints.len()), rows(of.floats.len()));
    let mut slots: Vec<Row> = Vec::new();
    for (k, l) in order {
        let first_call = calls.partition_point(|c| c.0 < l.from);
        let past = calls.partition_point(|c| c.0 < l.to).max(first_call);
        let crossed = &calls[first_call..past];
        let own = |k: u32| last.partition_point(|c| c.0 < k);
        let last = &last[own(k)..own(k + 1)];
        let last = last
            .iter()
            .map(|c| c.1)
            .filter(|c| (l.from..l.to).contains(c));
        let crosses = !crossed.is_empty() || last.clone().next().is_some();
        let (rows, first, lost) = if is_float(locals[k as usize]) {
            (&mut floats, 0, of.lost.1)
        } else {
            (&mut ints, start, of.lost.0)
        };
        let home = |r: usize| {
            if is_float(locals[k as usize]) {
                Home::Float(of.floats[r])
            } else {
                Home::Int(of.ints[r])
            }
        };
        // Saving takes a store and a load at each call, a slot one of them at each use. A
        // register that no local has yet is saved once by the function itself.
        let around = 2 * (calls[past].1 - calls[first_call].1);
        let least = if crosses { lost.max(first) } else { first };
        let kept = seat(rows, least, l.from, l.to);
        let cost = |r: usize| match r >= lost && rows[r].0.is_empty() {
            true => 2 * weight(0, 0),
            false => 0,
        };
        let worth = around < kept.map_or(l.weight, cost).min(l.weight);
        let saved = match crosses && worth {
            true => seat(&rows[..lost.max(first)], first, l.from, l.to),
            false => None,
        };
        let taken = saved.or(kept);
        if let Some(r) = taken {
            rows[r].take(l.from, l.to);
        }
        let taken = taken.map(home);
        if let (Some(home), None) = (taken, saved) {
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
            let all = crossed.iter().map(|c| c.0).chain(last);
            homes.around.extend(all.map(|c| (c, k, slot)));
        }
        homes.of[k as usize] = taken.unwrap_or(Home::Slot(slot));
    }
    homes.slots = slots.len() as u32;
    homes.around.sort_unstable();
    homes
}
