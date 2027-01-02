//! Takes out the locals that a function's operations do not need: a copy of a local that
//! does not change while the copy is read, a value that is read once right after it is
//! kept, and one that nothing reads. What is left needs fewer registers.

use crate::choose::start;
use wasmparser::Operator;

/// What a scan finds of one local.
#[derive(Clone, Copy)]
pub struct Seen {
    /// Where it is written first, if that comes before each use.
    made: Option<u32>,
    /// The block of that write, while no use stands outside it.
    block: u32,
    sure: bool,
    writes: u32,
    last: u32,
    /// The outermost loop that began after the write and holds a use.
    around: Option<u32>,
}

/// The local `op` reads.
fn read(op: &Operator) -> Option<u32> {
    match op {
        Operator::LocalGet { local_index } => Some(*local_index),
        _ => None,
    }
}

/// The local `op` writes.
fn written(op: &Operator) -> Option<u32> {
    match op {
        Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
            Some(*local_index)
        }
        _ => None,
    }
}

impl Seen {
    /// Whether the local has one write, and each read of it comes after that.
    pub fn is_fixed(&self) -> bool {
        self.writes == 1 && self.made.is_some() && self.sure
    }
}

/// What a function does with its locals.
pub struct Scan {
    pub seen: Vec<Seen>,
    /// Each write, by local and place.
    writes: Vec<(u32, u32)>,
    /// Where each loop starts and ends.
    loops: Vec<(u32, u32)>,
}

/// Looks at each use of the `count` locals, of which the first `params` hold a value at the
/// start.
pub fn scan(ops: &[Operator], count: usize, params: usize) -> Scan {
    let mut seen = vec![
        Seen {
            made: None,
            block: 0,
            sure: true,
            writes: 0,
            last: 0,
            around: None,
        };
        count
    ];
    // Each write, the open blocks by number, and the loops with where they start and end.
    let mut writes: Vec<(u32, u32)> = Vec::new();
    let mut open = vec![(0u32, None)];
    let mut blocks = 0;
    let mut loops: Vec<(u32, u32)> = Vec::new();
    let mut inside: Vec<u32> = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        let at = at as u32;
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                blocks += 1;
                let turns = matches!(op, Operator::Loop { .. }).then(|| {
                    loops.push((at, at));
                    loops.len() as u32 - 1
                });
                inside.extend(turns);
                open.push((blocks, turns));
                continue;
            }
            Operator::Else => {
                blocks += 1;
                *open.last_mut().expect("an open block") = (blocks, None);
                continue;
            }
            Operator::End => {
                if let Some((_, Some(l))) = open.pop() {
                    loops[l as usize].1 = at;
                    inside.pop();
                }
                continue;
            }
            _ => {}
        }
        let (Some(l), writing) = (read(op).or(written(op)), read(op).is_none()) else {
            continue;
        };
        let s = &mut seen[l as usize];
        if writing {
            writes.push((l, at));
            s.writes += 1;
            if s.writes == 1 && s.last == 0 && l as usize >= params {
                s.made = Some(at);
                s.block = open.last().expect("the function").0;
            }
        }
        s.last = at + 1;
        if let Some(made) = s.made {
            s.sure &= open.iter().any(|b| b.0 == s.block);
            if s.around.is_none() {
                s.around = inside.iter().copied().find(|l| loops[*l as usize].0 > made);
            }
        }
    }
    writes.sort_unstable();
    Scan {
        seen,
        writes,
        loops,
    }
}

/// `ops` with fewer uses of the `count` locals, of which the first `params` hold a value
/// at the start.
pub fn tidy<'a>(mut ops: Vec<Operator<'a>>, count: usize, params: usize) -> Vec<Operator<'a>> {
    let Scan {
        seen,
        writes,
        loops,
    } = scan(&ops, count, params);

    // A copy's uses read the local it copies. Copies come in the order of their code, so
    // a copy of a copy reads the first of them.
    let mut stands: Vec<u32> = (0..count as u32).collect();
    let mut reads = vec![0u32; count];
    for at in 0..ops.len() {
        if let Operator::LocalGet { local_index } = &mut ops[at] {
            *local_index = stands[*local_index as usize];
            reads[*local_index as usize] += 1;
            continue;
        }
        let (Some(l), true) = (written(&ops[at]), at > 0) else {
            continue;
        };
        let (s, Some(from)) = (seen[l as usize], read(&ops[at - 1])) else {
            continue;
        };
        if !s.is_fixed() || from == l {
            continue;
        }
        let end = s.around.map_or(s.last, |l| s.last.max(loops[l as usize].1));
        let next = writes.partition_point(|w| *w <= (from, at as u32));
        if writes.get(next).is_none_or(|w| w.0 != from || w.1 > end) {
            stands[l as usize] = from;
        }
    }

    // The locals that only one store of a part reads.
    let mut parts = vec![0i64; count];
    for w in ops.windows(2) {
        if let (Some(l), Some(bits)) = (read(&w[0]), stored(&w[1])) {
            if reads[l as usize] == 1 && seen[l as usize].is_fixed() {
                parts[l as usize] = bits;
            }
        }
    }

    let mut out: Vec<Operator<'a>> = Vec::with_capacity(ops.len());
    for op in ops {
        // A store writes the lowest bits alone, so what clears only others goes.
        let bits = stored(&op).or(match op {
            Operator::LocalSet { local_index } => Some(parts[local_index as usize]),
            _ => None,
        });
        if let Some(bits) = bits.filter(|b| *b != 0) {
            if masked(&out).is_some_and(|m| m & bits == bits) {
                out.truncate(out.len() - 2);
            }
        }
        match op {
            Operator::LocalSet { local_index } if reads[local_index as usize] == 0 => {
                match out.last() {
                    Some(
                        Operator::LocalGet { .. }
                        | Operator::I32Const { .. }
                        | Operator::I64Const { .. }
                        | Operator::F32Const { .. }
                        | Operator::F64Const { .. },
                    ) => drop(out.pop()),
                    _ => out.push(Operator::Drop),
                }
            }
            Operator::LocalTee { local_index } if reads[local_index as usize] == 0 => {}
            Operator::Drop => match out.last_mut() {
                Some(tee @ Operator::LocalTee { .. }) => {
                    let Operator::LocalTee { local_index } = *tee else {
                        continue;
                    };
                    *tee = Operator::LocalSet { local_index };
                }
                _ => match start(&out) {
                    Some(from) => out.truncate(from),
                    None => out.push(op),
                },
            },
            Operator::LocalGet { local_index } => {
                let l = local_index as usize;
                match out.last() {
                    Some(Operator::LocalSet { local_index: k }) if *k == local_index => {
                        out.pop();
                        if reads[l] > 1 || seen[l].writes > 1 {
                            out.push(Operator::LocalTee { local_index });
                        }
                    }
                    _ => out.push(op),
                }
            }
            _ => out.push(op),
        }
    }
    out
}

/// The bits of its value that a store of a part writes.
fn stored(op: &Operator) -> Option<i64> {
    match op {
        Operator::I32Store8 { .. } | Operator::I64Store8 { .. } => Some(0xFF),
        Operator::I32Store16 { .. } | Operator::I64Store16 { .. } => Some(0xFFFF),
        Operator::I64Store32 { .. } => Some(0xFFFF_FFFF),
        _ => None,
    }
}

/// The bits that the last operation keeps.
fn masked(ops: &[Operator]) -> Option<i64> {
    match ops {
        [.., Operator::I32Const { value }, Operator::I32And] => Some(i64::from(*value)),
        [.., Operator::I64Const { value }, Operator::I64And] => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmparser::MemArg;

    /// A frame that does not fit on the stack ends the program at this load.
    #[test]
    fn the_test_of_a_frame_stays_though_nothing_reads_it() {
        let memarg = MemArg {
            align: 0,
            max_align: 0,
            target: wasmparser::MemArgTarget::Memory(0),
            ordering: Default::default(),
            offset: 65_536,
        };
        let get = Operator::LocalGet { local_index: 0 };
        let set = Operator::LocalSet { local_index: 1 };
        let tee = Operator::LocalTee { local_index: 1 };
        let left = |load: &Operator<'static>, rest: &[Operator<'static>]| {
            let ops = [&[get.clone(), load.clone()], rest, &[Operator::End]].concat();
            tidy(tidy(ops, 2, 1), 2, 1).len()
        };
        let test = Operator::I64Load8U { memarg };
        assert_eq!(left(&test, std::slice::from_ref(&set)), 4);
        assert_eq!(left(&test, &[tee, Operator::Drop]), 4);
        let ops = vec![get.clone(), test, Operator::Drop, Operator::End];
        let mut locals = vec![wasmparser::ValType::I64; 2];
        assert_eq!(crate::once::once(ops, &mut locals, 1, |_| None).len(), 4);
        // Any other load whose value nothing reads goes.
        assert_eq!(left(&Operator::I64Load { memarg }, &[set]), 1);
    }
}
