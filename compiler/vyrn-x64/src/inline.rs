//! A small function's body in place of a call to it.
//!
//! The rule reads the callee, and whether the module calls it from one place only. A small
//! one stands in each of its callers, a longer one in its only caller. So an edit of a
//! function changes its own code and that of the callers it stands in, and a second call
//! of a function changes the code of the first caller too.

use crate::choose::start;
use crate::module::Module;
use crate::once::{once, writes};
use crate::tidy::tidy;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use wasmparser::{BlockType, ExternalKind, FunctionBody, Operator, ValType};

/// The most operations of a function that stands in its caller, once [`once`]
/// and [`tidy`] took out what it does not need.
const MOST: usize = 40;
/// The same for a function that gives a value and calls no other, unless to end the program:
/// its caller goes on with what it worked out.
const LAST: usize = 56;
/// The most operations it is read with.
const READ: usize = 3 * MOST;
/// The most operations of a function that stands in its only caller, as they are read: no
/// other copy of it is left, so the program does not grow.
const ONLY: usize = 400;
/// How deep small functions stand in one another.
const DEPTH: usize = 4;

/// The most operations of a function that gets a version for known arguments, as they are
/// read.
const LONG: usize = 400;

/// The arguments of a call that are known, by their place.
type Known = Vec<(u32, i64)>;

/// The versions of functions for known arguments.
#[derive(Default)]
pub struct Given {
    /// By a function and what is known, the place of its version.
    of: HashMap<(usize, Known), usize>,
    /// The arguments that make each of those functions shorter.
    of_use: HashMap<usize, Vec<u32>>,
    /// The arguments each version knows, for the functions after the file's.
    known: Vec<Known>,
}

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
    /// The function `k` of the module, if it is small, or if it is called from one place
    /// (`only`) and not long.
    pub fn of(m: &Module<'a>, k: usize, only: bool) -> Result<Option<Small<'a>>, String> {
        let ty = &m.types[m.funcs[k] as usize];
        let result = match ty.results() {
            [] => BlockType::Empty,
            [t] => BlockType::Type(*t),
            _ => return Ok(None),
        };
        let most = if only { ONLY } else { READ };
        let Some((locals, mut ops)) = short(m, k, &Vec::new(), most)? else {
            return Ok(None);
        };
        let params = ty.params().len();
        let calls = ops.windows(2).any(|w| {
            matches!(w[0], Operator::Call { .. }) && !matches!(w[1], Operator::Unreachable)
        });
        let most = if calls || ty.results().is_empty() {
            MOST
        } else {
            LAST
        };
        if !only && ops.len() > most {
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

/// The locals of the function `k`, and what is left of its operations if the arguments
/// `known` are, unless it has more than `most`.
#[allow(clippy::type_complexity)]
fn short<'a>(
    m: &Module<'a>,
    k: usize,
    known: &Known,
    most: usize,
) -> Result<Option<(Vec<ValType>, Vec<Operator<'a>>)>, String> {
    let bad = |e: wasmparser::BinaryReaderError| e.to_string();
    let (body, ty) = (&m.bodies[k], &m.types[m.funcs[k] as usize]);
    let mut ops = first(ty.params(), known);
    for op in body.get_operators_reader().map_err(bad)? {
        // One more than the function's own `end`.
        if ops.len() > most {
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
    let ops = once(ops, &mut locals, params, |f| m.reads(f));
    let ops = tidy(ops, locals.len(), params);
    Ok(Some((locals, ops)))
}

/// What a version for the arguments `known` starts with.
fn first<'a>(params: &[ValType], known: &Known) -> Vec<Operator<'a>> {
    let set = |&(p, value): &(u32, i64)| {
        let constant = match params[p as usize] {
            ValType::I64 => Operator::I64Const { value },
            _ => Operator::I32Const {
                value: value as i32,
            },
        };
        [constant, Operator::LocalSet { local_index: p }]
    };
    known.iter().flat_map(set).collect()
}

/// The constants among the last of the `params` arguments that `ops` make, without the
/// arguments before one whose operations do more than make it.
fn constants(ops: &[Operator], params: usize) -> Known {
    let (mut known, mut end) = (Vec::new(), ops.len());
    for p in (0..params as u32).rev() {
        let Some(from) = start(&ops[..end]) else {
            break;
        };
        match ops[from..end] {
            [Operator::I64Const { value }] => known.push((p, value)),
            [Operator::I32Const { value }] => known.push((p, i64::from(value))),
            _ => {}
        }
        end = from;
    }
    known
}

impl Given {
    /// The version of the function `f` for a call that knows `known`.
    fn version(&self, f: usize, mut known: Known) -> Option<usize> {
        let of_use = self.of_use.get(&f)?;
        known.retain(|(p, _)| of_use.contains(p));
        self.of.get(&(f, known)).copied()
    }

    fn known(&self, m: &Module, k: usize) -> &Known {
        const NONE: &Known = &Vec::new();
        let file = m.funcs.len() - self.known.len();
        k.checked_sub(file).map_or(NONE, |k| &self.known[k])
    }
}

/// Adds a version of a function for the arguments that calls of it know, if those leave it
/// less than two thirds of its operations.
///
/// Whether an argument can do that is asked of the function alone, with a value of no
/// meaning, so that most functions are looked at once and not for each call.
pub fn specialize(m: &mut Module) -> Result<(), String> {
    const ANY: i64 = 24;
    let imports = m.imports.len();
    let file = m.bodies.len();
    // For each function its operations, and the arguments that make it shorter.
    let mut asks: Vec<Option<(usize, Vec<u32>)>> = vec![None; file];
    let mut of: HashMap<(usize, Known), Option<usize>> = HashMap::new();
    let mut all: Vec<(usize, Known)> = Vec::new();
    let less = |n: usize, than: usize| 3 * n < 2 * than;
    for k in 0..file {
        let mut ops: Vec<Operator> = Vec::new();
        for op in m.bodies[k]
            .get_operators_reader()
            .map_err(|e| e.to_string())?
        {
            let op = op.map_err(|e| e.to_string())?;
            let callee = match op {
                Operator::Call { function_index } => (function_index as usize).checked_sub(imports),
                _ => None,
            };
            let Some(f) = callee.filter(|f| m.small[*f].is_none()) else {
                ops.push(op);
                continue;
            };
            let params = m.types[m.funcs[f] as usize].params();
            let mut known = constants(&ops, params.len());
            ops.push(op);
            if known.is_empty() {
                continue;
            }
            if asks[f].is_none() {
                let mut found = (0, Vec::new());
                if let Some((_, whole)) = short(m, f, &Vec::new(), LONG)? {
                    found.0 = whole.len();
                    for (p, t) in params.iter().enumerate() {
                        if matches!(t, ValType::I32 | ValType::I64) {
                            let known = vec![(p as u32, ANY)];
                            let left = short(m, f, &known, LONG + 2)?;
                            if left.is_some_and(|l| less(l.1.len(), whole.len())) {
                                found.1.push(p as u32);
                            }
                        }
                    }
                }
                asks[f] = Some(found);
            }
            let (whole, of_use) = asks[f].as_ref().expect("just asked");
            known.retain(|(p, _)| of_use.contains(p));
            if known.is_empty() {
                continue;
            }
            if let Entry::Vacant(e) = of.entry((f, known)) {
                let known = e.key().1.clone();
                let left = short(m, f, &known, LONG + 2 * known.len())?;
                let place = left
                    .is_some_and(|l| less(l.1.len(), *whole))
                    .then_some(file + all.len());
                if place.is_some() {
                    all.push((f, known));
                }
                e.insert(place);
            }
        }
    }
    m.given.of = (of.into_iter())
        .filter_map(|(k, place)| Some((k, place?)))
        .collect();
    for (f, known) in all {
        if let Some((_, of_use)) = asks[f].take() {
            m.given.of_use.insert(f, of_use);
        }
        m.funcs.push(m.funcs[f]);
        m.bodies.push(m.bodies[f].clone());
        m.given.known.push(known);
    }
    // Each call has it in common, so it never stands in one.
    m.small.resize_with(m.bodies.len(), || None);
    Ok(())
}

/// The locals and the operations of the function `k`, with small functions in place.
pub fn body<'a>(m: &Module<'a>, k: usize) -> Result<(Vec<ValType>, Vec<Operator<'a>>), String> {
    let body = &m.bodies[k];
    let ty = &m.types[m.funcs[k] as usize];
    let mut all = locals(ty.params(), body)?;
    let mut ops = first(ty.params(), m.given.known(m, k));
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
    // A version for what this call knows is another function.
    let version = callee.and_then(|c| {
        let known = constants(ops, m.types[m.funcs[c] as usize].params().len());
        m.given.version(c, known)
    });
    let callee = version.or(callee);
    let op = match callee {
        Some(c) => Operator::Call {
            function_index: (m.imports.len() + c) as u32,
        },
        None => op,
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

/// Whether each function is called from one place of the module, and by no host.
pub fn called_once(m: &Module) -> Result<Vec<bool>, String> {
    let bad = |e: wasmparser::BinaryReaderError| e.to_string();
    let own = |index: u32| (index as usize).checked_sub(m.imports.len());
    let mut calls = vec![0u32; m.bodies.len()];
    for body in &m.bodies {
        for op in body.get_operators_reader().map_err(bad)? {
            if let Operator::Call { function_index } = op.map_err(bad)? {
                if let Some(k) = own(function_index) {
                    calls[k] += 1;
                }
            }
        }
    }
    let mut once: Vec<bool> = calls.into_iter().map(|n| n == 1).collect();
    for (_, kind, index) in &m.exports {
        if let (ExternalKind::Func, Some(k)) = (kind, own(*index)) {
            once[k] = false;
        }
    }
    Ok(once)
}

/// For each function whether it only reads: it changes no memory and no global, and calls
/// only such functions, unless to end the program.
pub fn readers(m: &Module) -> Result<Vec<bool>, String> {
    let bad = |e: wasmparser::BinaryReaderError| e.to_string();
    let own = |index: u32| (index as usize).checked_sub(m.imports.len());
    let mut all = Vec::new();
    // For each function, who calls it.
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); m.bodies.len()];
    for (k, body) in m.bodies.iter().enumerate() {
        let ty = &m.types[m.funcs[k] as usize];
        let mut reads = ty.params().len() <= 2 && ty.results().len() == 1;
        let mut ops = body
            .get_operators_reader()
            .map_err(bad)?
            .into_iter()
            .peekable();
        while let Some(op) = ops.next().filter(|_| reads) {
            let op = op.map_err(bad)?;
            if let Operator::Call { function_index } = op {
                if matches!(ops.peek(), Some(Ok(Operator::Unreachable))) {
                    continue;
                }
                match own(function_index) {
                    Some(f) => callers[f].push(k),
                    None => reads = false,
                }
            } else if writes(&op) {
                reads = false;
            }
        }
        all.push(reads);
    }
    let mut wrong: Vec<usize> = (0..all.len()).filter(|k| !all[*k]).collect();
    while let Some(f) = wrong.pop() {
        for k in std::mem::take(&mut callers[f]) {
            if std::mem::take(&mut all[k]) {
                wrong.push(k);
            }
        }
    }
    Ok(all)
}
