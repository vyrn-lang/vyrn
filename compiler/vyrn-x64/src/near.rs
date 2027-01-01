//! Distances of 64-bit addresses. An access reaches `address + offset`, and a processor adds
//! the offset for nothing, so a constant that is added to the address goes there.
//!
//! This holds for each address and each constant: both sums keep the lowest 64 bits, and a
//! processor adds the start of the memory to them in the same way. With 32 bits it does not
//! hold, since the address has to lose what is over 32 bits before the offset comes in.

use crate::choose::start;
use crate::reach::access;
use crate::tidy::{scan, tidy};
use wasmparser::Operator;

/// The constant that the last two of `ops` add.
fn added(ops: &[Operator]) -> Option<i64> {
    match ops {
        [.., Operator::I64Const { value }, Operator::I64Add] => Some(*value),
        _ => None,
    }
}

/// What is known of a local that holds an address.
#[derive(Clone, Copy, Default)]
struct Held {
    /// Where the constant stands that its one write adds.
    from: Option<u32>,
    by: i64,
    reads: u32,
}

/// `ops`, of a module whose addresses have 64 bits, with the constants of its addresses in
/// the accesses. It has `count` locals, of which the first `params` hold a value at the start.
pub fn near<'a>(mut ops: Vec<Operator<'a>>, count: usize, params: usize) -> Vec<Operator<'a>> {
    let seen = scan(&ops, count, params).seen;
    let mut held = vec![Held::default(); count];
    for at in 2..ops.len() {
        if let (Operator::LocalSet { local_index } | Operator::LocalTee { local_index }, Some(by)) =
            (&ops[at], added(&ops[..at]))
        {
            if seen[*local_index as usize].is_fixed() {
                let h = &mut held[*local_index as usize];
                (h.from, h.by) = (Some(at as u32 - 2), by);
            }
        }
    }
    // Each access with the place behind its address.
    let mut all: Vec<(usize, usize)> = Vec::new();
    for at in 1..ops.len() {
        let Some((.., store)) = access(&mut ops[at]) else {
            continue;
        };
        if !store {
            all.push((at, at));
        } else if let Some(value) = start(&ops[..at]) {
            all.push((at, value));
        }
    }
    // A local keeps its constant if anything but an access reads it.
    for op in &ops {
        if let Operator::LocalGet { local_index } | Operator::LocalTee { local_index } = op {
            held[*local_index as usize].reads += 1;
        }
    }
    let named = |op: Option<&Operator>| match op {
        Some(Operator::LocalGet { local_index } | Operator::LocalTee { local_index }) => {
            Some(*local_index as usize)
        }
        _ => None,
    };
    let fits = |offset: u64, by: i64| {
        let sum = offset.wrapping_add(by as u64);
        i32::try_from(sum as i64).is_ok().then_some(sum)
    };
    for &(at, end) in &all {
        let offset = access(&mut ops[at]).map_or(0, |a| a.0.offset);
        if let Some(l) = named(end.checked_sub(1).map(|k| &ops[k])) {
            if fits(offset, held[l].by).is_some() {
                held[l].reads -= 1;
            }
        }
    }
    let mut cut = vec![false; ops.len()];
    let mut moved = false;
    for h in held.iter().filter(|h| h.reads == 0) {
        if let Some(from) = h.from {
            cut[from as usize] = true;
            cut[from as usize + 1] = true;
            moved = true;
        }
    }
    for &(at, end) in &all {
        let mut end = end;
        let mut by = 0i64;
        if let Some(l) = named(end.checked_sub(1).map(|k| &ops[k])) {
            if held[l].from.is_none() || held[l].reads > 0 {
                continue;
            }
            by = held[l].by;
            end = 0;
        }
        let Some((arg, ..)) = access(&mut ops[at]) else {
            continue;
        };
        arg.offset = arg.offset.wrapping_add(by as u64);
        let mut offset = arg.offset;
        while let Some(sum) = added(&ops[..end]).and_then(|by| fits(offset, by)) {
            offset = sum;
            cut[end - 2] = true;
            cut[end - 1] = true;
            end -= 2;
        }
        if let Some((arg, ..)) = access(&mut ops[at]) {
            arg.offset = offset;
        }
    }
    let mut cut = cut.into_iter();
    ops.retain(|_| !cut.next().unwrap_or(false));
    // A local that lost its constant may be a copy now.
    if moved {
        tidy(ops, count, params)
    } else {
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmparser::MemArg;

    fn get<'a>(local_index: u32) -> Operator<'a> {
        Operator::LocalGet { local_index }
    }

    fn add<'a>(value: i64) -> [Operator<'a>; 2] {
        [Operator::I64Const { value }, Operator::I64Add]
    }

    fn load<'a>(offset: u64) -> Operator<'a> {
        let memarg = MemArg {
            align: 3,
            max_align: 3,
            offset,
            target: wasmparser::MemArgTarget::Memory(0),
            ordering: Default::default(),
        };
        Operator::I64Load { memarg }
    }

    fn text(ops: &[Operator]) -> String {
        format!("{ops:?}")
    }

    #[test]
    fn a_constant_goes_to_the_access() {
        let ops = [vec![get(0)], add(-4).into(), vec![load(16)]].concat();
        let want = [get(0), load(12)];
        assert_eq!(text(&near(ops, 1, 1)), text(&want));
    }

    #[test]
    fn a_local_loses_its_constant_if_only_accesses_read_it() {
        let set = Operator::LocalSet { local_index: 1 };
        let start = [vec![get(0)], add(8).into(), vec![set]].concat();
        let both = [get(1), load(0), get(1), load(8), Operator::I64Add];
        let ops = [start.clone(), both.to_vec()].concat();
        let want = [get(0), load(8), get(0), load(16), Operator::I64Add];
        assert_eq!(text(&near(ops, 2, 1)), text(&want));
        let ops = [start, vec![get(1), load(0), get(1), Operator::I64Add]].concat();
        assert_eq!(text(&near(ops.clone(), 2, 1)), text(&ops));
    }
}
