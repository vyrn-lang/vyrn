//! Addresses of a loop over an array. Each turn adds the start of the memory, the array's
//! place, an index and the distance of the first element. All but the index stay the same
//! over the loop, so their sum is found once before it, in a local of its own. That serves a
//! processor whose accesses take an index or a distance, but not both. On x86-64 it saves one
//! operation for a register, and programs got slower.
//!
//! No operation of a module takes such an address. An access whose memory has the number
//! 1 + `k` takes the sum and an index from the stack, in front of which a store finds its
//! value, and reaches `sum + (index << k)`. [`MEMORY`] is the start of the memory. Only
//! [`crate::func`] reads these two.

use crate::choose::start;
use std::collections::HashSet;
use std::ops::Range;
use wasmparser::{MemArg, MemArgTarget, Operator, ValType};

/// The global that stands for the start of the memory.
pub const MEMORY: u32 = u32::MAX;
/// The most sums one loop gets, since each takes a register.
const MOST: usize = 4;

/// The shift of the index that `arg` takes, if it takes a sum and an index.
pub fn shift(arg: &MemArg) -> Option<u8> {
    match arg.target {
        MemArgTarget::Memory(k @ 1..) => Some(k as u8 - 1),
        _ => None,
    }
}

/// The address of an access, the power of two of its bytes, and whether it is a store.
pub fn access<'o>(op: &'o mut Operator) -> Option<(&'o mut MemArg, u32, bool)> {
    use Operator as O;
    Some(match op {
        O::I32Load8U { memarg }
        | O::I32Load8S { memarg }
        | O::I64Load8U { memarg }
        | O::I64Load8S { memarg } => (memarg, 0, false),
        O::I32Load16U { memarg }
        | O::I32Load16S { memarg }
        | O::I64Load16U { memarg }
        | O::I64Load16S { memarg } => (memarg, 1, false),
        O::I32Load { memarg }
        | O::F32Load { memarg }
        | O::I64Load32U { memarg }
        | O::I64Load32S { memarg } => (memarg, 2, false),
        O::I64Load { memarg } | O::F64Load { memarg } => (memarg, 3, false),
        O::I32Store8 { memarg } | O::I64Store8 { memarg } => (memarg, 0, true),
        O::I32Store16 { memarg } | O::I64Store16 { memarg } => (memarg, 1, true),
        O::I32Store { memarg } | O::F32Store { memarg } | O::I64Store32 { memarg } => {
            (memarg, 2, true)
        }
        O::I64Store { memarg } | O::F64Store { memarg } => (memarg, 3, true),
        _ => return None,
    })
}

/// One access of a loop: its operations from `from` to `at`, the address first and then, up
/// to `at`, the value of a store from `value` on.
struct Access {
    from: usize,
    value: usize,
    at: usize,
    sum: usize,
    index: u32,
    shift: u8,
}

/// The locals of an address at the end of `ops`, the array's before the index, the shift of
/// the index, and how many operations it takes. `fixed` says which locals a loop keeps.
fn address(ops: &[Operator], fixed: impl Fn(u32) -> bool) -> Option<(u32, u32, u8, usize)> {
    use Operator::{I64Add, I64Const, I64Mul, I64Shl, LocalGet};
    let by = |value: i64, op: &Operator| match (op, value) {
        (I64Shl, 1..=3) => Some(value as u8),
        (I64Mul, 2 | 4 | 8) => Some(value.trailing_zeros() as u8),
        _ => None,
    };
    let found = match ops {
        [.., LocalGet { local_index: base }, LocalGet { local_index }, I64Const { value }, op, I64Add]
        | [.., LocalGet { local_index }, I64Const { value }, op, LocalGet { local_index: base }, I64Add] => {
            (*base, *local_index, by(*value, op)?, 5)
        }
        [.., LocalGet { local_index: a }, LocalGet { local_index: b }, I64Add] => {
            let (base, index) = if fixed(*a) { (*a, *b) } else { (*b, *a) };
            (base, index, 0, 3)
        }
        _ => return None,
    };
    fixed(found.0).then_some(found)
}

/// Finds the accesses of the loop that starts at `first` and ends at `last` which a sum
/// serves, and the sums: a local and the distance behind it.
fn accesses(ops: &[Operator], (first, last): (usize, usize)) -> (Vec<Access>, Vec<(u32, u64)>) {
    let written = |op: &Operator| match op {
        Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
            Some(*local_index)
        }
        _ => None,
    };
    let changed: HashSet<u32> = ops[first..last].iter().filter_map(written).collect();
    let (mut all, mut sums) = (Vec::new(), Vec::new());
    for at in first + 1..last {
        let mut op = ops[at].clone();
        let Some((arg, log, store)) = access(&mut op) else {
            continue;
        };
        let value = if store {
            match start(&ops[first + 1..at]) {
                Some(k) => first + 1 + k,
                None => continue,
            }
        } else {
            at
        };
        let fixed = |l| !changed.contains(&l);
        let Some((base, index, shift, n)) = address(&ops[first + 1..value], fixed) else {
            continue;
        };
        if shift != 0 && u32::from(shift) != log
            || ops[value..at].iter().any(|op| written(op) == Some(index))
        {
            continue;
        }
        let of = (base, arg.offset);
        let sum = match sums.iter().position(|s| *s == of) {
            Some(k) => k,
            None if sums.len() == MOST => continue,
            None => {
                sums.push(of);
                sums.len() - 1
            }
        };
        all.push(Access {
            from: value - n,
            value,
            at,
            sum,
            index,
            shift,
        });
    }
    (all, sums)
}

/// Writes the operations of `range` with each access of `all`, which are in the order of their
/// start, by its sum. The locals of the sums start at `mine`.
fn put<'a>(
    out: &mut Vec<Operator<'a>>,
    ops: &[Operator<'a>],
    all: &[Access],
    mine: u32,
    range: Range<usize>,
) {
    let mut done = range.start;
    for (k, a) in all.iter().enumerate() {
        if a.from < done || a.at >= range.end {
            continue;
        }
        out.extend_from_slice(&ops[done..a.from]);
        put(out, ops, &all[k + 1..], mine, a.value..a.at);
        out.push(Operator::LocalGet {
            local_index: mine + a.sum as u32,
        });
        out.push(Operator::LocalGet {
            local_index: a.index,
        });
        let mut op = ops[a.at].clone();
        if let Some((arg, ..)) = access(&mut op) {
            arg.target = MemArgTarget::Memory(1 + u32::from(a.shift));
            arg.offset = 0;
        }
        out.push(op);
        done = a.at + 1;
    }
    out.extend_from_slice(&ops[done..range.end]);
}

/// `ops`, of a module whose addresses have 64 bits, with the addresses of its innermost loops
/// found in part before each.
pub fn reach<'a>(ops: Vec<Operator<'a>>, locals: &mut Vec<ValType>) -> Vec<Operator<'a>> {
    // The innermost loops, in order.
    let mut loops: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<Option<usize>> = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        match op {
            Operator::Block { .. } | Operator::If { .. } => open.push(None),
            Operator::Loop { .. } => open.push(Some(at)),
            Operator::End => {
                if let Some(Some(first)) = open.pop() {
                    if loops.last().is_none_or(|l| l.0 < first) {
                        loops.push((first, at));
                    }
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<Operator<'a>> = Vec::with_capacity(ops.len());
    let mut done = 0;
    for l in loops {
        let (mut all, sums) = accesses(&ops, l);
        out.extend_from_slice(&ops[done..l.0]);
        let mine = locals.len() as u32;
        for (k, (base, behind)) in sums.into_iter().enumerate() {
            locals.push(ValType::I64);
            out.push(Operator::GlobalGet {
                global_index: MEMORY,
            });
            out.extend([Operator::LocalGet { local_index: base }, Operator::I64Add]);
            if behind > 0 {
                let value = behind as i64;
                out.extend([Operator::I64Const { value }, Operator::I64Add]);
            }
            out.push(Operator::LocalSet {
                local_index: mine + k as u32,
            });
        }
        all.sort_by_key(|a| a.from);
        put(&mut out, &ops, &all, mine, l.0..l.1);
        done = l.1;
    }
    out.extend_from_slice(&ops[done..]);
    out
}
