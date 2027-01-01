//! Takes out the jumps of a choice whose two arms do the same work on other values: one of
//! the values is chosen, and the work stands once. A processor guesses each jump, and a
//! wrong guess takes as long as some fifteen operations.

use crate::once::makes;
use wasmparser::{BlockType, MemArg, Operator, ValType};

/// The address of a load.
fn loaded<'o>(op: &'o mut Operator) -> Option<&'o mut MemArg> {
    use Operator as O;
    Some(match op {
        O::I32Load { memarg }
        | O::I64Load { memarg }
        | O::I32Load8U { memarg }
        | O::I32Load8S { memarg }
        | O::I32Load16U { memarg }
        | O::I32Load16S { memarg }
        | O::I64Load8U { memarg }
        | O::I64Load8S { memarg }
        | O::I64Load16U { memarg }
        | O::I64Load16S { memarg }
        | O::I64Load32U { memarg }
        | O::I64Load32S { memarg }
        | O::F32Load { memarg }
        | O::F64Load { memarg } => memarg,
        _ => return None,
    })
}

/// Whether `op` only reads a local or is a number.
fn plain(op: &Operator) -> bool {
    matches!(
        op,
        Operator::LocalGet { .. } | Operator::I32Const { .. } | Operator::I64Const { .. }
    )
}

/// Whether `op` begins, ends or leaves a block.
fn turns(op: &Operator) -> bool {
    matches!(
        op,
        Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::Else
            | Operator::End
            | Operator::Br { .. }
            | Operator::BrIf { .. }
            | Operator::BrTable { .. }
            | Operator::Return
            | Operator::Unreachable
    )
}

/// How many values `op` takes, if it makes one and changes nothing. That leaves out the
/// load that tests whether a frame fits on the stack (`Frame::probe` in vyrn-codegen), the
/// only one of its kind: it ends the program if not, so it stays where it is.
pub fn changeless(op: &Operator) -> Option<usize> {
    match loaded(&mut op.clone()) {
        _ if matches!(op, Operator::I64Load8U { .. }) => None,
        Some(_) => Some(1),
        None => makes(op).map(usize::from),
    }
}

/// Where in `ops` the operations start that make its last value, if they change nothing.
pub fn start(ops: &[Operator]) -> Option<usize> {
    let mut need = 1;
    for (at, op) in ops.iter().enumerate().rev() {
        need = need - 1 + changeless(op)?;
        if need == 0 {
            return Some(at);
        }
    }
    None
}

/// The type of what `op`, which is [`plain`], gives.
fn kind(op: &Operator, locals: &[ValType]) -> ValType {
    match op {
        Operator::LocalGet { local_index } => locals[*local_index as usize],
        Operator::I32Const { .. } => ValType::I32,
        _ => ValType::I64,
    }
}

/// A local of its own for a value of type `ty`.
fn own(locals: &mut Vec<ValType>, ty: ValType) -> u32 {
    locals.push(ty);
    locals.len() as u32 - 1
}

/// Writes at the end of `out`, whose last value is the condition, `yes` if it holds and
/// `no` otherwise.
fn select<'a>(out: &mut Vec<Operator<'a>>, [yes, no]: [Operator<'a>; 2], test: usize) {
    out.splice(test..test, [yes, no]);
    out.push(Operator::Select);
}

/// The local `op` reads or writes.
fn named<'o>(op: &'o mut Operator) -> Option<&'o mut u32> {
    match op {
        Operator::LocalGet { local_index }
        | Operator::LocalSet { local_index }
        | Operator::LocalTee { local_index } => Some(local_index),
        _ => None,
    }
}

/// Adds `by` for each use of a local in `ops`.
fn count(uses: &mut [u32], ops: &[Operator], by: i32) {
    for op in ops {
        if let Some(l) = named(&mut op.clone()) {
            let l = *l as usize;
            uses[l] = uses[l].wrapping_add_signed(by);
        }
    }
}

/// How often `ops` uses the local `l`.
fn used(ops: &[Operator], l: u32) -> u32 {
    let of = ops
        .iter()
        .filter(|op| named(&mut (*op).clone()).is_some_and(|k| *k == l));
    of.count() as u32
}

/// `b` with the locals of `a` in the place of its own, if the two do the same work but at
/// one place. Gives that place too. `uses` says how often the function uses each local.
fn alike<'a>(
    a: &[Operator<'a>],
    b: &[Operator<'a>],
    uses: &[u32],
) -> Option<(Vec<Operator<'a>>, usize)> {
    if a.len() != b.len() {
        return None;
    }
    // The locals that only one arm uses, each with its like in the other.
    let mut same: Vec<(u32, u32)> = Vec::new();
    let mut out = b.to_vec();
    let mut differs = None;
    for (k, op) in out.iter_mut().enumerate() {
        let mut x = a[k].clone();
        let writes = !matches!(x, Operator::LocalGet { .. });
        if let (Some(x), Some(y)) = (named(&mut x), named(op)) {
            if let Some((to, _)) = same.iter().find(|(_, of)| of == y) {
                *y = *to;
            } else if writes && x != y {
                if used(a, *x) != uses[*x as usize] || used(b, *y) != uses[*y as usize] {
                    return None;
                }
                same.push((*x, *y));
                *y = *x;
            }
        }
        if a[k] != *op && differs.replace(k).is_some() {
            return None;
        }
    }
    Some((out, differs?))
}

/// Takes the work of an arm out of its block: a jump out of the block passes one less. Gives
/// nothing if a jump ends the arm early.
fn lifted(ops: &mut [Operator]) -> Option<()> {
    let mut inside = 0;
    for op in ops {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => inside += 1,
            Operator::End => inside -= 1,
            Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                if *relative_depth == inside {
                    return None;
                }
                if *relative_depth > inside {
                    *relative_depth -= 1;
                }
            }
            Operator::BrTable { .. } => return None,
            _ => {}
        }
    }
    Some(())
}

/// Whether `ops` writes the local that `op` reads.
fn changes(ops: &[Operator], op: &Operator) -> bool {
    let Operator::LocalGet { local_index: l } = op else {
        return false;
    };
    ops.iter().any(|o| {
        matches!(o, Operator::LocalSet { local_index } | Operator::LocalTee { local_index }
            if local_index == l)
    })
}

/// Puts one choice of a value in the place of the `if` at `at`, the last block of `out`,
/// whose second arm starts behind `other`. `next` is what follows it.
fn choose<'a>(
    out: &mut Vec<Operator<'a>>,
    locals: &mut Vec<ValType>,
    uses: &mut Vec<u32>,
    (at, other): (usize, Option<usize>),
    next: Option<&Operator>,
) -> Option<()> {
    let Operator::If { blockty } = out[at] else {
        return None;
    };
    // A choice that only decides a jump is a jump already.
    let decides = matches!(blockty, BlockType::Type(ValType::I32))
        && next.is_none_or(|op| turns(op) || matches!(op, Operator::I32Eqz));
    if decides {
        return None;
    }
    let test = start(&out[..at])?;
    let yes = &out[at + 1..other.unwrap_or(out.len())];
    let Some(other) = other else {
        // One local that changes only if the condition holds.
        let [value, set @ Operator::LocalSet { local_index }] = yes else {
            return None;
        };
        let was = Operator::LocalGet {
            local_index: *local_index,
        };
        if !plain(value) {
            return None;
        }
        let (value, set) = (value.clone(), set.clone());
        out.truncate(at);
        select(out, [value, was], test);
        out.push(set);
        return Some(());
    };
    let (no, k) = alike(yes, &out[other + 1..], uses)?;
    let pair = [yes[k].clone(), no[k].clone()];
    let mut work = yes.to_vec();
    lifted(&mut work)?;
    let second = out[other + 1..].to_vec();
    if pair.iter().all(plain) {
        // In a loop, what stands behind the value runs before it too.
        let turns = work.iter().any(|op| matches!(op, Operator::Loop { .. }));
        let before = if turns { &work[..] } else { &work[..k] };
        if pair.iter().any(|op| changes(before, op)) {
            return None;
        }
        count(uses, &second, -1);
        out.truncate(at);
        let ty = kind(&pair[0], locals);
        select(out, pair, test);
        if k > 0 {
            let local_index = own(locals, ty);
            out.push(Operator::LocalSet { local_index });
            uses.push(2);
            work[k] = Operator::LocalGet { local_index };
            out.extend(work);
        } else {
            out.extend(work.drain(1..));
        }
        return Some(());
    }
    // The same load from two places behind one address.
    let [mut a, mut b] = pair;
    let (x, y) = (loaded(&mut a)?.offset, loaded(&mut b)?.offset);
    // One before its address is negative.
    let least = (x as i64).min(y as i64) as u64;
    loaded(&mut a)?.offset = least;
    loaded(&mut b)?.offset = least;
    if a != b {
        return None;
    }
    let add = |n: u64| {
        i64::try_from(n.wrapping_sub(least))
            .ok()
            .map(|value| Operator::I64Const { value })
    };
    let pair = [add(x)?, add(y)?];
    count(uses, &second, -1);
    out.truncate(at);
    select(out, pair, test);
    let local_index = own(locals, ValType::I64);
    out.push(Operator::LocalSet { local_index });
    uses.push(2);
    out.extend(work.drain(..k));
    // The sum takes 64 bits at either width of an address, so it reaches as far as the load
    // did.
    out.extend([Operator::LocalGet { local_index }, Operator::I64Add, a]);
    out.extend(work.drain(1..));
    Some(())
}

/// `ops` with the choices that need no jump made without one.
pub fn chosen<'a>(ops: Vec<Operator<'a>>, locals: &mut Vec<ValType>) -> Vec<Operator<'a>> {
    let mut out: Vec<Operator<'a>> = Vec::with_capacity(ops.len());
    // The open blocks, with where the second arm of each starts.
    let mut open: Vec<(usize, Option<usize>)> = Vec::new();
    let mut uses = vec![0; locals.len()];
    count(&mut uses, &ops, 1);
    let mut ops = ops.into_iter().peekable();
    while let Some(op) = ops.next() {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                open.push((out.len(), None));
            }
            Operator::Else => {
                if let Some(b) = open.last_mut() {
                    b.1 = Some(out.len());
                }
            }
            Operator::End => {
                let b = open.pop();
                if b.is_some_and(|b| choose(&mut out, locals, &mut uses, b, ops.peek()).is_some()) {
                    continue;
                }
            }
            _ => {}
        }
        out.push(op);
    }
    out
}
