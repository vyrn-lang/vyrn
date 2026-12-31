//! Statements over slots, the obligations among them, and the part of a body a goal depends on.

use super::*;

/// An operation on words. A comparison and the three of `Bool` give `1` or
/// `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calc {
    Add,
    Sub,
    Neg,
    Mul,
    Lt,
    Le,
    Eq,
    Ne,
    Not,
    And,
    Or,
}

/// An expression: a local, a literal, an array's length or element (by the
/// array's slot), or an operation over its operands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ex {
    Var(usize),
    Lit(i128),
    Len(usize),
    Get(usize, Box<Ex>),
    /// The operand over a positive literal, rounded toward
    /// zero.
    Div(Box<Ex>, u64),
    /// The operand, which must lie in the `m` values from `lo`, as
    /// an operation of a type other than `Int64` wraps at its width.
    Fit(i128, u128, Box<Ex>),
    /// Whether relation `k` holds on the two words, as `1`
    /// or `0`; a pure `Bool` call over values of a type parameter.
    Rel(usize, Box<Ex>, Box<Ex>),
    /// Call `k` on the arrays and the words of the locals
    /// it lists, a value the proof reads only through its clause.
    Call(usize, Vec<usize>, Vec<usize>),
    Op(Calc, Vec<Ex>),
}

/// A statement of the model. A check carries the rule it
/// raises and a loop its clause's line, which only the tactics read.
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Set(usize, Ex),
    Ite(Ex, Vec<Stmt>, Vec<Stmt>),
    Loop {
        inv: Vec<Poly>,
        quants: Vec<Quant>,
        body: Vec<Stmt>,
        line: Option<usize>,
        /// What the elide walk holds at the head ([`Body::heads`]): no
        /// invariant, but `vcgen` tries each as one.
        heads: Vec<Poly>,
        /// What the walk holds there of each element of an array.
        elems: Vec<Quant>,
    },
    Block(Vec<Stmt>),
    Brk,
    Cont,
    Ret(Ex),
    /// The rows it is of, where check rows of the body state it: more than one
    /// where branches that state the same are one.
    Check(Vec<Poly>, Raises, Vec<Site>),
    Store(usize, Ex, Ex),
    Push(usize, Ex),
    Pop(usize),
    /// The array holds any elements, any number of them.
    Forget(usize),
    Trap,
    /// What a call's clause states of its result, or
    /// that a fresh array is empty.
    Assume(Vec<Poly>, Vec<Quant>),
}

/// Moves each check of `ss` over literals alone, a shift by a number, into
/// `out`, one of each.
pub(super) fn take_fixed(ss: &mut Vec<Stmt>, out: &mut Vec<Stmt>) {
    ss.retain_mut(|s| {
        match s {
            Stmt::Check(ps, ..) if !ps.is_empty() && ps.iter().all(|p| p.ts.is_empty()) => {
                let check = std::mem::replace(s, Stmt::Trap);
                if !out.contains(&check) {
                    out.push(check);
                }
                return false;
            }
            Stmt::Block(b) | Stmt::Loop { body: b, .. } => take_fixed(b, out),
            Stmt::Ite(_, a, b) => {
                take_fixed(a, out);
                take_fixed(b, out);
            }
            _ => {}
        }
        true
    });
}

/// `ss` with a bare return for the rows past its last goal, where every run
/// of them returns (`last` where falling off the end does too): no goal is on
/// their paths.
pub(super) fn ended(mut ss: Vec<Stmt>, last: bool) -> Vec<Stmt> {
    let at = (ss.iter())
        .rposition(|s| asks(std::slice::from_ref(s)))
        .map_or(0, |i| i + 1);
    if at < ss.len() && (returns(&ss[at..]) || last && !jumps(&ss[at..])) {
        ss.truncate(at);
        ss.push(Stmt::Ret(Ex::Lit(0)));
    }
    let inner = |s| match s {
        Stmt::Ite(c, a, b) => Stmt::Ite(c, ended(a, false), ended(b, false)),
        Stmt::Block(b) => Stmt::Block(ended(b, false)),
        Stmt::Loop {
            inv,
            quants,
            body,
            line,
            heads,
            elems,
        } => Stmt::Loop {
            inv,
            quants,
            body: ended(body, false),
            line,
            heads,
            elems,
        },
        s => s,
    };
    ss.into_iter().map(inner).collect()
}

/// Whether every run of `ss` that ends returns.
pub(super) fn returns(ss: &[Stmt]) -> bool {
    let last = |s: &Stmt| match s {
        Stmt::Ret(_) => true,
        Stmt::Block(b) => returns(b),
        Stmt::Ite(_, a, b) => returns(a) && returns(b),
        _ => false,
    };
    !jumps(ss) && ss.iter().any(last)
}

/// Whether `ss` may leave a loop or a block around it by a jump.
fn jumps(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Brk | Stmt::Cont => true,
        Stmt::Ite(_, a, b) => jumps(a) || jumps(b),
        Stmt::Block(b) => jumps(b),
        _ => false,
    })
}

/// Whether a row of `ss` has a goal: a check that states something or a loop's
/// clause. An operation past its width wraps and stops no run, so that it fits
/// is a goal only where a check after it reads its value.
pub(super) fn asks(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(ps, ..) => !ps.is_empty(),
        Stmt::Loop {
            inv, quants, body, ..
        } => !quants.is_empty() || !inv.iter().all(Poly::of_a_length) || asks(body),
        Stmt::Ite(_, a, b) => asks(a) || asks(b),
        Stmt::Block(b) => asks(b),
        _ => false,
    })
}

/// The model of `body` whose goals are those of `shows` it must show, under
/// what `contracts` gives it ([`Contract`]), each operation wrapping as `mode`
/// reads it and every other check assumed;
/// `None` where it shows none. Each goal is one row, numbered by its place
/// among the ones handed out beside the model.
pub fn obligations(
    body: &Body,
    slots: &Slots,
    contracts: &Contracts,
    shows: &Contracts,
    types: &Types,
    mode: Mode,
) -> Result<Option<(Vec<Stmt>, Vec<Poly>)>, Unfit> {
    let contract = Contract {
        contracts,
        shows,
        types,
        oblige: true,
    };
    let ss = model_of(
        body,
        slots,
        &std::cell::Cell::new(true),
        mode,
        Some(contract),
    )?;
    let left = leaves_fields(body, slots, shows, types, &ss);
    let mut ss = only_obligations(ss);
    if !left {
        ss.insert(
            0,
            Stmt::Check(vec![Poly::constant(-1)], Raises::Where, Vec::new()),
        );
    }
    if !any_obligation(&ss) {
        return Ok(None);
    }
    let mut goals = Vec::new();
    let ss = numbered(ss, &mut goals);
    Ok(Some((
        sliced(ended(ss, true), slots.test, Goals::Clauses),
        goals,
    )))
}

/// `ss` with each fact of a check a check of its own, its row the fact's
/// place in `goals`, which it joins where it is new.
fn numbered(ss: Vec<Stmt>, goals: &mut Vec<Poly>) -> Vec<Stmt> {
    let mut out = Vec::with_capacity(ss.len());
    for s in ss {
        match s {
            Stmt::Check(ps, rule, _) => {
                for p in ps {
                    let n = goals.iter().position(|g| *g == p).unwrap_or_else(|| {
                        goals.push(p.clone());
                        goals.len() - 1
                    });
                    let row = Site {
                        line: n,
                        ordinal: 0,
                    };
                    out.push(Stmt::Check(vec![p], rule, vec![row]));
                }
            }
            Stmt::Block(b) => out.push(Stmt::Block(numbered(b, goals))),
            Stmt::Ite(c, a, b) => {
                out.push(Stmt::Ite(c, numbered(a, goals), numbered(b, goals)));
            }
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => out.push(Stmt::Loop {
                inv,
                quants,
                body: numbered(body, goals),
                line,
                heads,
                elems,
            }),
            s => out.push(s),
        }
    }
    out
}

/// Whether no row of `ss`, the model of `body`, gives a new length to a field
/// `shows` says the body leaves alone ([`Keep::Fields`]).
fn leaves_fields(
    body: &Body,
    slots: &Slots,
    shows: &Contracts,
    types: &Types,
    ss: &[Stmt],
) -> bool {
    let keeps = body.id.and_then(|f| shows.keeps.get(&f));
    (keeps.into_iter().flatten()).all(|k| {
        let (k, of, longer) = match *k {
            Keep::Fields(k, of) => (k, of, false),
            Keep::Longer(k, of) => (k, of, true),
            _ => return true,
        };
        let Some(p) = body.params.get(k) else {
            return false;
        };
        // Each name that writes through the parameter.
        let source = &body.names[p.index()].source;
        // Each return shows how the parameter's own move
        // ([`Arrays::keeps_shown`]).
        let names = (0..body.names.len()).filter(|n| {
            use vyrn_frontend::core::BorrowKind;
            match *n == p.index() {
                true => !longer,
                false => matches!(&body.names[*n].borrow_kind,
                    Some(BorrowKind::Param { of, .. }) if of == source),
            }
        });
        let lengths = |n: usize| field_lengths(slots, types, &body.names[n].ty, n, "", of);
        let Some(kept) = names.map(lengths).collect::<Option<Vec<_>>>() else {
            return false;
        };
        kept.iter().flatten().all(|x| !sets(ss, *x))
    })
}

/// Whether a row of `ss` sets slot `x`. One that moves the elements an array
/// of that number holds beside it sets no slot.
pub(super) fn sets(ss: &[Stmt], x: usize) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Set(y, _) => *y == x,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => sets(b, x),
        Stmt::Ite(_, a, b) => sets(a, x) || sets(b, x),
        _ => false,
    })
}

/// The slots that hold the lengths of the fields `of` sets the bit of, in the
/// record of type `ty` name `x` holds under the flat prefix `part`; `None`
/// where one has none.
pub(super) fn field_lengths(
    slots: &Slots,
    types: &Types,
    ty: &Type,
    x: usize,
    part: &str,
    of: u64,
) -> Option<Vec<usize>> {
    let fields = record_fields(ty, types)?;
    (0..u64::BITS as usize)
        .filter(|i| of >> i & 1 == 1)
        .map(|i| {
            let f = fields.get(i)?;
            slots.list_elem(&f.ty)?;
            let y = slots.field(x, &format!("{part}{}", f.name))?;
            (!slots.list(y)).then_some(y)
        })
        .collect()
}

/// The value of `e`, where it reads only literals, as arithmetic on them
/// computes it, before any wrapping.
pub(super) fn constant(e: &Ex) -> Option<i128> {
    match e {
        Ex::Lit(c) => Some(*c),
        Ex::Op(Calc::Neg, xs) if xs.len() == 1 => constant(&xs[0])?.checked_neg(),
        Ex::Op(op @ (Calc::Add | Calc::Sub | Calc::Mul), xs) if xs.len() == 2 => {
            let (a, b) = (constant(&xs[0])?, constant(&xs[1])?);
            match *op {
                Calc::Add => a.checked_add(b),
                Calc::Sub => a.checked_sub(b),
                _ => a.checked_mul(b),
            }
        }
        _ => None,
    }
}

/// The model `row` of a check a build runs: what it checks holds past it, in
/// each branch of the model's own test.
pub(super) fn assumed_past(row: Stmt) -> Stmt {
    let each = |b: Vec<Stmt>| b.into_iter().map(assumed_past).collect();
    match row {
        Stmt::Check(ps, ..) => Stmt::Assume(ps, Vec::new()),
        Stmt::Block(b) => Stmt::Block(each(b)),
        Stmt::Ite(c, a, b) => Stmt::Ite(c, each(a), each(b)),
        row => row,
    }
}

/// `ss` with each check but an invariant's assumed, each trap a run's end,
/// and no loop's own invariant: what is left shows the invariants alone.
fn only_obligations(ss: Vec<Stmt>) -> Vec<Stmt> {
    (ss.into_iter())
        .map(|s| match s {
            Stmt::Check(ps, Raises::Where, at) => Stmt::Check(ps, Raises::Where, at),
            Stmt::Check(ps, ..) => Stmt::Assume(ps, Vec::new()),
            Stmt::Trap => Stmt::Assume(vec![Poly::constant(-1)], Vec::new()),
            // A wrapping write is any value of its window: no goal asks
            // that what it wraps lies in `Int64`. An array's length never
            // wraps ([`Arrays::bounded`]).
            Stmt::Set(x, Ex::Fit(lo, m, e)) if !matches!(*e, Ex::Call(OPAQUE, ..) | Ex::Len(_)) => {
                Stmt::Set(
                    x,
                    Ex::Fit(lo, m, Box::new(Ex::Call(OPAQUE, Vec::new(), Vec::new()))),
                )
            }
            Stmt::Block(b) => Stmt::Block(only_obligations(b)),
            Stmt::Ite(c, a, b) => Stmt::Ite(c, only_obligations(a), only_obligations(b)),
            Stmt::Loop {
                body,
                line,
                heads,
                elems,
                ..
            } => Stmt::Loop {
                inv: Vec::new(),
                quants: Vec::new(),
                body: only_obligations(body),
                line,
                heads,
                elems,
            },
            s => s,
        })
        .collect()
}

/// The units a variable of a [`Poly`] reads: a local, or an array atom's
/// array and the local that may be its index.
fn var_units(v: usize, out: &mut std::collections::BTreeSet<Unit>) {
    if v < ATOMS {
        out.insert(Unit::Name(v));
        return;
    }
    let (q, r) = ((v - ATOMS) / 3, (v - ATOMS) % 3);
    // An element atom reads its array's elements and its index, a local; a
    // length reads only the length.
    match r != 0 || q % WIDE != 0 {
        true => {
            out.insert(Unit::Elems(q / WIDE));
            out.insert(Unit::Name(q % WIDE));
        }
        false => {
            out.insert(Unit::Name(q / WIDE));
        }
    }
}

/// Atom `c` with each slot it reads as `f` gives it; `None` past `usize`.
fn atom_moved(c: usize, f: &dyn Fn(usize) -> usize) -> Option<usize> {
    if let Some((k, x, y)) = rel_parts(c) {
        return rel_at(k, atom_moved(x, f)?, atom_moved(y, f)?);
    }
    match atomic(c) {
        Atomic::Local(x) => Some(f(x)),
        Atomic::Read { a, r: 1, j } => code(f(a), f(j), 1),
        Atomic::Read { a, r, j } => code(f(a), j, r),
    }
}

impl Poly {
    fn moved(&self, f: &dyn Fn(usize) -> usize) -> Option<Poly> {
        for c in self.ts.keys().flatten() {
            atom_moved(*c, f)?;
        }
        self.rename(|c| atom_moved(c, f).unwrap_or(c))
    }
}

impl Quant {
    /// `self` with each slot as `f` gives it.
    pub fn moved(&self, f: &dyn Fn(usize) -> usize) -> Option<Quant> {
        let each = |ps: &[Poly]| ps.iter().map(|p| p.moved(f)).collect::<Option<_>>();
        let k = match self.k {
            Quant::NONE => Quant::NONE,
            k => f(k),
        };
        let inner = self.inner.iter().map(|(j, p)| Some((f(*j), p.moved(f)?)));
        Some(Quant {
            any: self.any,
            k,
            lo: self.lo.moved(f)?,
            hi: self.hi.moved(f)?,
            inner: inner.collect::<Option<_>>()?,
            body: each(&self.body)?,
            guard: each(&self.guard)?,
        })
    }
}

fn ex_moved(e: &Ex, f: &dyn Fn(usize) -> usize) -> Ex {
    let sub = |e: &Ex| Box::new(ex_moved(e, f));
    let each = |xs: &[usize]| xs.iter().map(|x| f(*x)).collect();
    match e {
        Ex::Var(x) => Ex::Var(f(*x)),
        Ex::Lit(i) => Ex::Lit(*i),
        Ex::Len(a) => Ex::Len(f(*a)),
        Ex::Get(a, i) => Ex::Get(f(*a), sub(i)),
        Ex::Div(a, d) => Ex::Div(sub(a), *d),
        Ex::Fit(lo, m, a) => Ex::Fit(*lo, *m, sub(a)),
        Ex::Rel(k, a, b) => Ex::Rel(*k, sub(a), sub(b)),
        Ex::Call(k, arrays, words) => Ex::Call(*k, each(arrays), each(words)),
        Ex::Op(c, xs) => Ex::Op(*c, xs.iter().map(|x| ex_moved(x, f)).collect()),
    }
}

/// `ps` with each slot as `f` gives it; `None` where an atom is past `usize`.
pub fn polys_moved(ps: &[Poly], f: &dyn Fn(usize) -> usize) -> Option<Vec<Poly>> {
    ps.iter().map(|p| p.moved(f)).collect()
}

/// `qs` with each slot as `f` gives it.
pub fn quants_moved(qs: &[Quant], f: &dyn Fn(usize) -> usize) -> Option<Vec<Quant>> {
    qs.iter().map(|q| q.moved(f)).collect()
}

/// `ss` with each slot as `f` gives it. `f` meets every slot `ss` names.
pub fn moved(ss: &[Stmt], f: &dyn Fn(usize) -> usize) -> Option<Vec<Stmt>> {
    let one = |s: &Stmt| {
        Some(match s {
            Stmt::Set(x, e) => Stmt::Set(f(*x), ex_moved(e, f)),
            Stmt::Ite(c, a, b) => Stmt::Ite(ex_moved(c, f), moved(a, f)?, moved(b, f)?),
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv: polys_moved(inv, f)?,
                quants: quants_moved(quants, f)?,
                body: moved(body, f)?,
                line: *line,
                heads: polys_moved(heads, f)?,
                elems: quants_moved(elems, f)?,
            },
            Stmt::Block(b) => Stmt::Block(moved(b, f)?),
            Stmt::Ret(e) => Stmt::Ret(ex_moved(e, f)),
            Stmt::Check(ps, r, at) => Stmt::Check(polys_moved(ps, f)?, r.clone(), at.clone()),
            Stmt::Store(a, i, v) => Stmt::Store(f(*a), ex_moved(i, f), ex_moved(v, f)),
            Stmt::Push(a, v) => Stmt::Push(f(*a), ex_moved(v, f)),
            Stmt::Pop(a) => Stmt::Pop(f(*a)),
            Stmt::Forget(a) => Stmt::Forget(f(*a)),
            Stmt::Assume(ps, qs) => Stmt::Assume(polys_moved(ps, f)?, quants_moved(qs, f)?),
            Stmt::Brk | Stmt::Cont | Stmt::Trap => s.clone(),
        })
    };
    ss.iter().map(one).collect()
}

/// The goals a slice ([`sliced`]) keeps the reasons of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Goals {
    /// Each loop clause.
    Clauses,
    /// Each loop clause, check and return.
    Every,
    /// As `Every`, of a reading whose other goals are cut ([`alone`]): a
    /// branch that leaves the rows may leave them on any run.
    Alone,
}

/// What a slice ([`sliced`]) needs or cuts: a local or an array's length,
/// by its slot, or the elements of an array, apart from its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Unit {
    Name(usize),
    Elems(usize),
}

pub(super) fn poly_units(p: &Poly, out: &mut std::collections::BTreeSet<Unit>) {
    for m in p.ts.keys() {
        for v in m {
            var_units(*v, out);
        }
    }
}

/// The units `q` reads, but for the locals it binds.
fn quant_units(q: &Quant) -> std::collections::BTreeSet<Unit> {
    let mut out = std::collections::BTreeSet::new();
    let inner = q.inner.iter().map(|(_, p)| p);
    for p in [&q.lo, &q.hi]
        .into_iter()
        .chain(inner)
        .chain(&q.body)
        .chain(&q.guard)
    {
        poly_units(p, &mut out);
    }
    out.remove(&Unit::Name(q.k));
    for (j, _) in &q.inner {
        out.remove(&Unit::Name(*j));
    }
    out
}

pub(super) fn ex_units(e: &Ex, out: &mut std::collections::BTreeSet<Unit>) {
    match e {
        Ex::Var(x) | Ex::Len(x) => {
            out.insert(Unit::Name(*x));
        }
        Ex::Lit(_) => {}
        Ex::Get(a, i) => {
            out.insert(Unit::Elems(*a));
            ex_units(i, out);
        }
        Ex::Div(a, _) | Ex::Fit(_, _, a) => ex_units(a, out),
        Ex::Rel(_, a, b) => {
            ex_units(a, out);
            ex_units(b, out);
        }
        Ex::Call(_, arrays, words) => out.extend(
            arrays
                .iter()
                .flat_map(|a| [Unit::Name(*a), Unit::Elems(*a)])
                .chain(words.iter().map(|w| Unit::Name(*w))),
        ),
        Ex::Op(_, xs) => xs.iter().for_each(|x| ex_units(x, out)),
    }
}

/// The unit each write of `s` changes.
pub(super) fn writes(s: &Stmt, out: &mut std::collections::BTreeSet<Unit>) {
    match s {
        Stmt::Set(x, _) => {
            out.insert(Unit::Name(*x));
        }
        Stmt::Store(a, ..) => {
            out.insert(Unit::Elems(*a));
        }
        Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a) => {
            out.extend([Unit::Name(*a), Unit::Elems(*a)])
        }
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => b.iter().for_each(|s| writes(s, out)),
        Stmt::Ite(_, a, b) => a.iter().chain(b).for_each(|s| writes(s, out)),
        _ => {}
    }
}

/// `ss` without its sets of the slots `kept`.
pub(super) fn leave(ss: &mut Vec<Stmt>, kept: &[usize]) {
    ss.retain_mut(|s| match s {
        Stmt::Set(x, _) => !kept.contains(x),
        Stmt::Block(b) => {
            leave(b, kept);
            true
        }
        _ => true,
    });
}

/// Whether `ss` shows a goal of [`sliced`]'s: an invariant's, or where
/// `all`, any check or return.
pub(super) fn shows(ss: &[Stmt], all: bool) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(_, Raises::Where, _) => true,
        Stmt::Check(..) | Stmt::Ret(_) => all,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => shows(b, all),
        Stmt::Ite(_, a, b) => shows(a, all) || shows(b, all),
        _ => false,
    })
}

/// Whether `a` and `b` state the same, whichever check rows state it.
fn alike(a: &[Stmt], b: &[Stmt]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Stmt::Check(p, r, _), Stmt::Check(q, t, _)) => p == q && r == t,
            (Stmt::Block(a), Stmt::Block(b)) => alike(a, b),
            (Stmt::Ite(c, a, b), Stmt::Ite(d, x, y)) => c == d && alike(a, x) && alike(b, y),
            _ => a == b,
        })
}

/// Makes each check of `a` one of the rows of its like in `b` too.
fn join_rows(a: &mut [Stmt], b: Vec<Stmt>) {
    for (a, b) in a.iter_mut().zip(b) {
        match (a, b) {
            (Stmt::Check(_, _, at), Stmt::Check(_, _, more)) => {
                for row in more {
                    if !at.contains(&row) {
                        at.push(row);
                    }
                }
            }
            (Stmt::Block(a), Stmt::Block(b)) => join_rows(a, b),
            (Stmt::Ite(_, a, b), Stmt::Ite(_, x, y)) => {
                join_rows(a, x);
                join_rows(b, y);
            }
            _ => {}
        }
    }
}

/// Whether a row of `ss` ends the run.
fn ends(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Ret(_) | Stmt::Trap => true,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => ends(b),
        Stmt::Ite(_, a, b) => ends(a) || ends(b),
        _ => false,
    })
}

/// Whether a run of `ss` may leave it other than at its end: a return, a
/// break or a continue, or an assumption no run passes.
pub(super) fn leaves(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Ret(_) | Stmt::Brk | Stmt::Cont | Stmt::Trap => true,
        Stmt::Assume(ps, _) => ps.iter().any(|p| p.ts.is_empty() && p.c < 0),
        Stmt::Block(b) => leaves(b),
        Stmt::Ite(_, a, b) => leaves(a) || leaves(b),
        _ => false,
    })
}

/// `ss` cut to what its goals read: the units the goals read, and each unit
/// a write into a needed unit reads, and the condition of a branch that
/// writes one, leaves the rows or shows a goal. A goal is an invariant's
/// where `all` is false, and every check, return and loop invariant where
/// it is true. A write into any other unit goes, and a branch on any other
/// condition branches on any value: both hold of every run of `ss`, so a
/// goal shown of the cut rows holds of `ss`. The test slot an oracle's
/// value passes through stays a unit like any other, so two oracles never
/// read one value.
pub(super) fn sliced(ss: Vec<Stmt>, test: usize, goals: Goals) -> Vec<Stmt> {
    use std::collections::BTreeSet;
    let all = goals != Goals::Clauses;
    let alone = goals == Goals::Alone;
    type Defs = std::collections::HashMap<Unit, BTreeSet<Unit>>;
    // What is set from each unit.
    type Reach = std::collections::HashMap<Unit, Vec<Unit>>;
    // What each name is set from, over every row that sets it: the value's
    // units and those of each test the row runs under.
    fn defs(ss: &[Stmt], under: &BTreeSet<Unit>, out: &mut Defs) {
        for s in ss {
            match s {
                Stmt::Set(x, e) => {
                    let to = out.entry(Unit::Name(*x)).or_default();
                    ex_units(e, to);
                    to.extend(under);
                }
                Stmt::Ite(c, a, b) => {
                    let mut under = under.clone();
                    ex_units(c, &mut under);
                    defs(a, &under, out);
                    defs(b, &under, out);
                }
                Stmt::Loop { body: b, .. } | Stmt::Block(b) => defs(b, under, out),
                _ => {}
            }
        }
    }
    // Which goals count, and whether the loop the rows are in writes a needed
    // unit or shows a goal: where it does not, how it ends decides nothing.
    #[derive(Clone, Copy)]
    struct By {
        all: bool,
        alone: bool,
        turns: bool,
    }
    fn grow(ss: &[Stmt], need: &mut BTreeSet<Unit>, by: By, near: &BTreeSet<Unit>) {
        let By { all, alone, .. } = by;
        for s in ss {
            match s {
                Stmt::Check(ps, Raises::Where, _) => ps.iter().for_each(|p| poly_units(p, need)),
                Stmt::Check(ps, ..) if all => ps.iter().for_each(|p| poly_units(p, need)),
                Stmt::Ret(e) if all => ex_units(e, need),
                // An assumption that ties a needed unit to others needs them,
                // and one of an array's elements where they are needed.
                Stmt::Assume(ps, qs) => {
                    for q in qs {
                        let u = quant_units(q);
                        let elems = |x: &Unit| matches!(x, Unit::Elems(_));
                        // A fact that binds nothing says something of what
                        // it concludes on, once its premises are known.
                        let mut says = BTreeSet::new();
                        if q.k == Quant::NONE {
                            q.body.iter().for_each(|p| poly_units(p, &mut says));
                        }
                        let read = |x: &Unit| need.contains(x);
                        if u.iter().any(|x| elems(x) && read(x)) || says.iter().any(read) {
                            need.extend(u);
                        }
                    }
                    for p in ps {
                        let mut u = BTreeSet::new();
                        poly_units(p, &mut u);
                        if u.iter().any(|x| need.contains(x)) {
                            need.extend(u);
                        }
                    }
                }
                Stmt::Set(x, e) if need.contains(&Unit::Name(*x)) => ex_units(e, need),
                Stmt::Store(a, i, v) if need.contains(&Unit::Elems(*a)) => {
                    ex_units(i, need);
                    ex_units(v, need);
                }
                Stmt::Push(a, v) if need.contains(&Unit::Elems(*a)) => ex_units(v, need),
                Stmt::Ite(c, a, b) => {
                    // A branch that leaves the rows decides what runs after.
                    // Otherwise the test matters only where a branch writes a
                    // needed unit or shows a goal, and the test reads, through
                    // what sets it, a unit a goal needs: one that reads none
                    // may pick either branch, which every run of the rows
                    // still is.
                    let mut read = BTreeSet::new();
                    ex_units(c, &mut read);
                    let reads = !read.is_disjoint(near);
                    let mut w = BTreeSet::new();
                    a.iter().chain(b).for_each(|s| writes(s, &mut w));
                    let matters =
                        w.iter().any(|u| need.contains(u)) || shows(a, all) || shows(b, all);
                    // What a branch assumes of a needed unit is known only
                    // where its test holds.
                    let known = a.iter().chain(b).any(|s| match s {
                        Stmt::Assume(ps, _) => ps.iter().any(|p| {
                            let mut u = BTreeSet::new();
                            poly_units(p, &mut u);
                            u.iter().any(|x| need.contains(x))
                        }),
                        _ => false,
                    });
                    let leaves = match by.turns {
                        true => leaves(a) || leaves(b),
                        false => ends(a) || ends(b),
                    };
                    // A test of nothing but a check is a part of what it states:
                    // a division overflows only where its divisor is -1.
                    let lone = |ss: &[Stmt]| {
                        shows(ss, all) && ss.iter().all(|s| matches!(s, Stmt::Check(..)))
                    };
                    let states = lone(a) && b.is_empty() || lone(b) && a.is_empty();
                    if leaves && !alone || known || states || (matters || leaves) && reads {
                        ex_units(c, need);
                    }
                    grow(a, need, by, near);
                    grow(b, need, by, near);
                }
                Stmt::Loop { inv, body, .. } => {
                    // That a length lies in its range is true of any array, so
                    // only what reads the array needs it.
                    if all {
                        inv.iter()
                            .filter(|p| !p.of_a_length())
                            .for_each(|p| poly_units(p, need));
                    }
                    let mut w = BTreeSet::new();
                    body.iter().for_each(|s| writes(s, &mut w));
                    let turns = !alone || shows(body, all) || !w.is_disjoint(need);
                    grow(body, need, By { turns, ..by }, near);
                }
                Stmt::Block(b) => grow(b, need, by, near),
                _ => {}
            }
        }
    }
    // The needed units and those that are set, through any number of others,
    // from one.
    fn near(need: &BTreeSet<Unit>, reach: &Reach) -> BTreeSet<Unit> {
        let mut near = need.clone();
        let mut todo: Vec<Unit> = need.iter().copied().collect();
        while let Some(x) = todo.pop() {
            for y in reach.get(&x).into_iter().flatten() {
                if near.insert(*y) {
                    todo.push(*y);
                }
            }
        }
        near
    }
    fn cut(ss: Vec<Stmt>, need: &BTreeSet<Unit>, test: usize) -> Vec<Stmt> {
        let keep = |p: &Poly| {
            let mut u = BTreeSet::new();
            poly_units(p, &mut u);
            u.iter().all(|x| need.contains(x))
        };
        let keep_each = |q: &Quant| quant_units(q).is_subset(need);
        let mut out = Vec::with_capacity(ss.len());
        for s in ss {
            match s {
                Stmt::Set(x, _) if !need.contains(&Unit::Name(x)) => {}
                Stmt::Store(a, ..) if !need.contains(&Unit::Elems(a)) => {}
                Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a)
                    if !need.contains(&Unit::Name(a)) && !need.contains(&Unit::Elems(a)) => {}
                Stmt::Assume(ps, qs) => {
                    let ps: Vec<Poly> = ps.into_iter().filter(keep).collect();
                    let qs: Vec<Quant> = qs.into_iter().filter(keep_each).collect();
                    if !ps.is_empty() || !qs.is_empty() {
                        out.push(Stmt::Assume(ps, qs));
                    }
                }
                Stmt::Ite(c, a, b) => {
                    let (mut a, b) = (cut(a, need, test), cut(b, need, test));
                    // Two branches that state the same are one, whichever rows
                    // state it.
                    if alike(&a, &b) {
                        join_rows(&mut a, b);
                        out.extend(a);
                        continue;
                    }
                    let mut u = BTreeSet::new();
                    ex_units(&c, &mut u);
                    match u.iter().all(|x| need.contains(x)) {
                        true => out.push(Stmt::Ite(c, a, b)),
                        false => out.push(Stmt::Block(vec![
                            Stmt::Set(test, any(Some((0, 2)))),
                            Stmt::Ite(Ex::Var(test), a, b),
                        ])),
                    }
                }
                Stmt::Block(b) => out.extend(cut(b, need, test)),
                Stmt::Loop {
                    inv,
                    quants,
                    body,
                    line,
                    heads,
                    elems,
                } => out.push(Stmt::Loop {
                    inv: inv
                        .into_iter()
                        .filter(|p| !p.of_a_length() || keep(p))
                        .collect(),
                    quants,
                    body: cut(body, need, test),
                    line,
                    heads: heads.into_iter().filter(keep).collect(),
                    elems: elems.into_iter().filter(keep_each).collect(),
                }),
                s => out.push(s),
            }
        }
        out
    }
    // A quantified invariant reads more than its polynomials say.
    if all && any_quant(&ss) {
        return ss;
    }
    let mut sets = Defs::new();
    defs(&ss, &BTreeSet::new(), &mut sets);
    let mut reach = Reach::new();
    for (x, from) in &sets {
        (from.iter()).for_each(|y| reach.entry(*y).or_default().push(*x));
    }
    let mut need = BTreeSet::new();
    let by = By {
        all,
        alone,
        turns: true,
    };
    loop {
        let before = need.len();
        let near = near(&need, &reach);
        grow(&ss, &mut need, by, &near);
        if need.len() == before {
            break;
        }
    }
    cut(ss, &need, test)
}

/// `f` of what each loop of `ss` may keep of each element of an array.
pub(super) fn each_loop(ss: &mut [Stmt], f: &mut impl FnMut(&mut Vec<Quant>)) {
    for s in ss {
        match s {
            Stmt::Loop { body, elems, .. } => {
                f(elems);
                each_loop(body, f);
            }
            Stmt::Block(b) => each_loop(b, f),
            Stmt::Ite(_, a, b) => {
                each_loop(a, f);
                each_loop(b, f);
            }
            _ => {}
        }
    }
}

/// Whether a loop of `ss` keeps a quantified invariant.
fn any_quant(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Loop { quants, body, .. } => !quants.is_empty() || any_quant(body),
        Stmt::Block(b) => any_quant(b),
        Stmt::Ite(_, a, b) => any_quant(a) || any_quant(b),
        _ => false,
    })
}

fn any_obligation(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(_, Raises::Where, _) => true,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => any_obligation(b),
        Stmt::Ite(_, a, b) => any_obligation(a) || any_obligation(b),
        _ => false,
    })
}
