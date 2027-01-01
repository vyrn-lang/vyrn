//! Puts a value where it is read, if that is once and only values are worked out between.
//!
//! A value in a local of its own takes a register and is out of the reach of what reads it.
//! Where it stands in its reader's place, it can be part of an address or of an operation.

use crate::choose::{changeless, start};
use crate::tidy::scan;
use wasmparser::Operator;

/// The most operations a value moves over.
const OVER: usize = 24;

/// Whether `over`, which stands between a value's operations `made` and its read, only works
/// out values of its own, and keeps none in a local that `made` reads.
fn apart(made: &[Operator], over: &[Operator]) -> bool {
    let mut depth = 0usize;
    over.iter().all(|op| {
        let (takes, gives) = match op {
            Operator::LocalSet { local_index } => {
                let reads = |op: &Operator| matches!(op, Operator::LocalGet { local_index: l } if l == local_index);
                if made.iter().any(reads) {
                    return false;
                }
                (1, 0)
            }
            _ => match changeless(op) {
                Some(takes) => (takes, 1),
                None => return false,
            },
        };
        let enough = depth >= takes;
        depth = depth.saturating_sub(takes) + gives;
        enough
    })
}

/// `ops` with each value that one read right after it takes in the place of that. There are
/// `count` locals, of which the first `params` hold a value at the start.
pub fn sink<'a>(ops: Vec<Operator<'a>>, count: usize, params: usize) -> Vec<Operator<'a>> {
    let seen = scan(&ops, count, params).seen;
    let mut reads = vec![0u32; count];
    for op in &ops {
        if let Operator::LocalGet { local_index } | Operator::LocalTee { local_index } = op {
            reads[*local_index as usize] += 1;
        }
    }
    let mut out: Vec<Operator<'a>> = Vec::with_capacity(ops.len());
    // Where the value of each local that one place reads was kept.
    let mut kept: Vec<Option<usize>> = vec![None; count];
    for op in ops {
        match op {
            Operator::LocalSet { local_index } => {
                let l = local_index as usize;
                if reads[l] == 1 && seen[l].is_fixed() {
                    kept[l] = Some(out.len());
                }
            }
            Operator::LocalGet { local_index } => {
                let at = kept[local_index as usize].filter(|at| out.len() - at <= OVER);
                let from = at.and_then(|at| Some((start(&out[..at])?, at)));
                if let Some((from, at)) = from {
                    if apart(&out[from..at], &out[at + 1..]) {
                        let over = out.split_off(at + 1);
                        out.truncate(at);
                        let made = out.split_off(from);
                        for op in over {
                            if let Operator::LocalSet { local_index } = op {
                                if let Some(k) = &mut kept[local_index as usize] {
                                    *k = out.len();
                                }
                            }
                            out.push(op);
                        }
                        out.extend(made);
                        continue;
                    }
                }
            }
            _ => {}
        }
        out.push(op);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_goes_over_what_does_not_change_it() {
        let get = |local_index| Operator::LocalGet { local_index };
        let set = |local_index| Operator::LocalSet { local_index };
        let two = || Operator::I64Const { value: 2 };
        let text = |ops: &[Operator]| format!("{ops:?}");
        let (shl, add) = (Operator::I64Shl, Operator::I64Add);
        let ops = vec![
            get(0),
            two(),
            shl.clone(),
            set(2),
            get(1),
            get(2),
            add.clone(),
        ];
        let want = [get(1), get(0), two(), shl.clone(), add.clone()];
        assert_eq!(text(&sink(ops, 3, 2)), text(&want));
        // The local it is made of changes before the read.
        let kept = vec![
            get(0),
            two(),
            shl,
            set(2),
            get(1),
            set(0),
            get(2),
            get(0),
            add,
        ];
        assert_eq!(text(&sink(kept.clone(), 3, 2)), text(&kept));
    }
}
