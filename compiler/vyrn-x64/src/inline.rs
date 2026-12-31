//! A small function's body in place of a call to it.
//!
//! The rule reads the callee alone: at most [`MOST`] operations and one result. So an
//! edit of a function changes its own code and, if it is small, its callers' code.

use crate::module::Module;
use crate::once::once;
use crate::tidy::tidy;
use wasmparser::{BlockType, FunctionBody, Operator, ValType};

/// The most operations of a function that stands in its caller, once [`once`]
/// and [`tidy`] took out what it does not need.
const MOST: usize = 40;
/// The same for a function that calls no other, unless to end the program.
const LAST: usize = 56;
/// The most operations it is read with.
const READ: usize = 3 * MOST;
/// How deep small functions stand in one another.
const DEPTH: usize = 4;

/// A function that may stand in its callers.
pub struct Small<'a> {
    params: usize,
    locals: Vec<ValType>,
    /// Without the `end` of the function, and without a `return` just before it.
    ops: Vec<Operator<'a>>,
    result: BlockType,
    /// Whether code inside jumps to the function's end.
    leaves: bool,
    /// The locals whose 0 at the start may be read.
    zero: Vec<u32>,
}

/// A function's locals, the parameters first.
pub fn locals(params: &[ValType], body: &FunctionBody) -> Result<Vec<ValType>, String> {
    let bad = |e: wasmparser::BinaryReaderError| e.to_string();
    let mut all = params.to_vec();
    for l in body.get_locals_reader().map_err(bad)? {
        let (n, t) = l.map_err(bad)?;
        all.extend(std::iter::repeat_n(t, n as usize));
    }
    Ok(all)
}

/// The local an operation names.
fn local<'o>(op: &'o mut Operator<'_>) -> Option<(&'o mut u32, bool)> {
    match op {
        Operator::LocalGet { local_index } => Some((local_index, false)),
        Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
            Some((local_index, true))
        }
        _ => None,
    }
}

impl<'a> Small<'a> {
    /// The function `k` of the module, if it is small.
    pub fn of(m: &Module<'a>, k: usize) -> Result<Option<Small<'a>>, String> {
        let body = &m.bodies[k];
        let ty = &m.types[m.funcs[k] as usize];
        let result = match ty.results() {
            [] => BlockType::Empty,
            [t] => BlockType::Type(*t),
            _ => return Ok(None),
        };
        let bad = |e: wasmparser::BinaryReaderError| e.to_string();
        let mut ops = Vec::new();
        for op in body.get_operators_reader().map_err(bad)? {
            // One more than the function's own `end`.
            if ops.len() > READ {
                return Ok(None);
            }
            ops.push(op.map_err(bad)?);
        }
        ops.pop();
        if matches!(ops.last(), Some(Operator::Return)) {
            ops.pop();
        }
        let mut locals = locals(ty.params(), body)?;
        let params = ty.params().len();
        let ops = once(ops, &mut locals, params);
        let mut ops = tidy(ops, locals.len(), params);
        let calls = ops.windows(2).any(|w| {
            matches!(w[0], Operator::Call { .. }) && !matches!(w[1], Operator::Unreachable)
        });
        if ops.len() > if calls { MOST } else { LAST } {
            return Ok(None);
        }
        let mut leaves = false;
        // Where each open block starts, and for each local the block of its first use, if
        // that is a write, and whether it is still open.
        let mut open = vec![0u32];
        let mut blocks = 0u32;
        let mut first: Vec<Option<Option<u32>>> = vec![None; locals.len()];
        let mut zero = Vec::new();
        for op in &mut ops {
            let depth = open.len() as u32 - 1;
            match op {
                Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                    blocks += 1;
                    open.push(blocks);
                }
                Operator::Else => {
                    blocks += 1;
                    *open.last_mut().ok_or("an `else` with no `if`")? = blocks;
                }
                Operator::End => {
                    open.pop();
                }
                Operator::Return => leaves = true,
                Operator::Br { relative_depth } | Operator::BrIf { relative_depth } => {
                    leaves |= *relative_depth >= depth;
                }
                Operator::BrTable { .. } => return Ok(None),
                _ => {}
            }
            let Some((l, writes)) = local(op) else {
                continue;
            };
            let at = &mut first[*l as usize];
            let made = *at.get_or_insert(writes.then(|| *open.last().expect("the function")));
            let sure = made.is_some_and(|b| open.contains(&b));
            if *l as usize >= params && !sure && !zero.contains(l) {
                zero.push(*l);
            }
        }
        Ok(Some(Small {
            params,
            locals,
            ops,
            result,
            leaves,
            zero,
        }))
    }
}

/// The locals and the operations of the function `k`, with small functions in place.
pub fn body<'a>(m: &Module<'a>, k: usize) -> Result<(Vec<ValType>, Vec<Operator<'a>>), String> {
    let body = &m.bodies[k];
    let ty = &m.types[m.funcs[k] as usize];
    let mut all = locals(ty.params(), body)?;
    let mut ops = Vec::new();
    let mut inside = vec![k];
    for op in body
        .get_operators_reader()
        .map_err(|e| e.to_string())?
        .into_iter()
    {
        put(
            m,
            op.map_err(|e| e.to_string())?,
            &mut all,
            &mut ops,
            &mut inside,
        );
    }
    Ok((all, ops))
}

/// Adds `op`, or the body it calls. `inside` are the functions being put in place.
fn put<'a>(
    m: &Module<'a>,
    op: Operator<'a>,
    locals: &mut Vec<ValType>,
    ops: &mut Vec<Operator<'a>>,
    inside: &mut Vec<usize>,
) {
    let callee = match op {
        Operator::Call { function_index } => (function_index as usize).checked_sub(m.imports.len()),
        _ => None,
    };
    let small = callee.and_then(|c| Some((c, m.small.get(c)?.as_ref()?)));
    let Some((c, small)) = small.filter(|(c, _)| inside.len() <= DEPTH && !inside.contains(c))
    else {
        ops.push(op);
        return;
    };
    let base = locals.len() as u32;
    locals.extend(&small.locals);
    for p in (0..small.params as u32).rev() {
        ops.push(Operator::LocalSet {
            local_index: base + p,
        });
    }
    for &z in &small.zero {
        match small.locals[z as usize] {
            ValType::I64 => ops.push(Operator::I64Const { value: 0 }),
            ValType::F32 => ops.push(Operator::F32Const { value: 0f32.into() }),
            ValType::F64 => ops.push(Operator::F64Const { value: 0f64.into() }),
            ValType::I32 => ops.push(Operator::I32Const { value: 0 }),
            _ => ops.extend([Operator::I32Const { value: 0 }, Operator::I32x4Splat]),
        }
        ops.push(Operator::LocalSet {
            local_index: base + z,
        });
    }
    if small.leaves {
        ops.push(Operator::Block {
            blockty: small.result,
        });
    }
    inside.push(c);
    let mut depth = 0;
    for op in &small.ops {
        let mut op = op.clone();
        match &op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => depth += 1,
            Operator::End => depth -= 1,
            Operator::Return => {
                op = Operator::Br {
                    relative_depth: depth,
                }
            }
            _ => {}
        }
        if let Some((l, _)) = local(&mut op) {
            *l += base;
        }
        put(m, op, locals, ops, inside);
    }
    inside.pop();
    if small.leaves {
        ops.push(Operator::End);
    }
}
