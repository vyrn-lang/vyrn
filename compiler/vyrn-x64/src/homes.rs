//! Where each local of a function lives: in a register or in a slot of the frame.
//!
//! One scan finds the stretch of code in which a local holds a value and how often
//! it is used, a use inside a loop counting eight times one outside. The most used
//! local then takes the first register that is free for its whole stretch.

use crate::asm::{Reg, Xmm};
use std::collections::BTreeMap;
use wasmparser::{Operator, ValType};

/// The registers of locals. A function that uses one saves it, so a local keeps its
/// value over a call.
pub const INTS: [Reg; 6] = [Reg::Rbx, Reg::Rbp, Reg::R12, Reg::R13, Reg::Rdi, Reg::R10];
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

/// Finds the home of each local. The first `params` hold a value at the start. `ends`
/// gives the position of the `else` or `end` that closes what each position opens.
pub fn find(ops: &[Operator], ends: &[u32], locals: &[ValType], params: usize) -> Homes {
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
    let mut blocks = vec![last];
    for (at, op) in ops.iter().enumerate() {
        let at = at as u32;
        let end = ends[at as usize];
        let (l, writes) = match op {
            Operator::Loop { .. } => {
                loops.push((at, end));
                blocks.push(end);
                continue;
            }
            Operator::Block { .. } | Operator::If { .. } => {
                blocks.push(end);
                continue;
            }
            Operator::Else => {
                blocks.pop();
                blocks.push(end);
                continue;
            }
            Operator::End => {
                if loops.last().is_some_and(|l| l.1 == at) {
                    loops.pop();
                }
                blocks.pop();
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
            block: writes.then(|| *blocks.last().expect("a function's own block")),
            looped: at,
        });
        life.weight += 1 << (3 * loops.len().min(12));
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
    };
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
        let taken = if is_float(locals[k as usize]) {
            let r = floats.iter_mut().position(|r| r.take(l.from, l.to));
            r.map(|r| Home::Float(FLOATS[r]))
        } else {
            let r = ints.iter_mut().position(|r| r.take(l.from, l.to));
            r.map(|r| Home::Int(INTS[r]))
        };
        homes.of[k as usize] = taken.unwrap_or_else(|| {
            let free = slots.iter_mut().position(|r| r.take(l.from, l.to));
            Home::Slot(free.unwrap_or_else(|| {
                let mut row = Row::default();
                row.take(l.from, l.to);
                slots.push(row);
                slots.len() - 1
            }) as u32)
        });
    }
    homes.slots = slots.len() as u32;
    homes
}
