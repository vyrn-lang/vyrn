//! Every runtime check as a core row (obligation O1 of the check-elision
//! research).
//!
//! [`state`] inserts a [`St::Check`] before each row whose operation can trap:
//! an element place on an array or a String, an integer `/`, `%`, `<<` or
//! `>>`, `@swapRemove`, `@replace`, a SIMD span load or store, `bytes(s, a, b)`, a
//! record type's constructor run on a name to check its `where` rule, a
//! validated integer type's constructor run on a name, and a call to a
//! function whose parameters carry `where` clauses. The emitter
//! emits each check from its row and from nowhere else. A check row emits
//! nothing where it stands: the emitter runs it inside the row it guards,
//! where the operands are on hand, so it reads no name and no walker counts
//! it. A clause check is the exception: it runs where it stands, over names
//! the call reads after it ([`Guard::Clause`]). A function's result clause
//! is a clause check before each `return`, and at the end of a body that
//! falls off it ([`Body::ensures`]). A `let`'s clause is a clause check after
//! each row that writes its binding ([`Body::promises`]), and a proof row
//! after each row that writes another name it reads while the binding is
//! live ([`Raises::Depends`]). A loop's invariant is a proof row before the
//! loop and at each end of a turn. No build runs a proof row.
//!
//! One runtime check is one row. A store that puts a taken element back into
//! the place it was taken from (`a[i].push(v)`: `take a[i]`, the call, the
//! store) follows the take's row and states none of its own.

use std::collections::{BTreeMap, BTreeSet};
use vyrn_frontend::hash::QuickMap;

use crate::lanes::{Nest, Reads, Windows};
use vyrn_frontend::ast::{BinOp, Capability, Function, Type, TypeDecl};
use vyrn_frontend::prelude::{self, Indexes, Role};
use vyrn_frontend::trap::Rule;

use vyrn_frontend::core::check::{
    scalar_arg, Atom, Check, Guard, Invariant, Operand, Raises, Site, Verdict, Why,
};
use vyrn_frontend::core::{Arg, Body, Callee, Name, NameInfo, Op, Place, Rhs, Span, St, Use, Val};

/// What a build does with its check rows, from the environment variable
/// `VYRN_CHECKS`, which this function alone reads.
///
/// Unset, a pass decides the rows and the emitter removes the proved ones.
/// `keep` runs no pass, so every row stays [`Verdict::Kept`]: the build a
/// differential run compares against. A path is the oracle: the rows are
/// decided and removed as unset does, and the emitter also counts each row's
/// executions and fails the run where a proved row would have trapped. The
/// wasm host appends the counts to that file, one row per line.
pub fn mode() -> &'static Mode {
    MODE.get_or_init(|| match std::env::var_os("VYRN_CHECKS") {
        None => Mode::Elide,
        Some(v) if v == "keep" => Mode::Keep,
        Some(v) => Mode::Count(v.into()),
    })
}

static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();

/// Keeps every check of this process's build, unless `VYRN_CHECKS` says otherwise. A
/// call after the first [`mode`] changes nothing.
pub fn keep() {
    if std::env::var_os("VYRN_CHECKS").is_none() {
        let _ = MODE.set(Mode::Keep);
    }
}

/// See [`mode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Elide,
    Keep,
    Count(std::path::PathBuf),
}

/// What [`state`] reads besides the body: the program's type declarations,
/// the declared type of each module-state name, and the declared functions
/// by their `FnId`.
pub struct Types<'a> {
    pub decls: &'a QuickMap<String, TypeDecl>,
    pub global: &'a dyn Fn(&str) -> Option<Type>,
    pub fns: &'a [Function],
    pub orders: &'a vyrn_frontend::order::Names,
}

/// Inserts the check rows of `body` and of every lambda body it holds.
pub fn state(body: &mut Body, tys: &Types<'_>) {
    // Only a `Lanes` loop asks what a name reads.
    let lanes = vyrn_frontend::core::rows(&body.stmts)
        .any(|(s, _)| matches!(s, St::Loop { lanes: Some(_), .. }));
    let reads = lanes.then(|| crate::lanes::reads(body)).unwrap_or_default();
    let mut stmts = std::mem::take(&mut body.stmts);
    let mut lines = BTreeMap::new();
    let none = BTreeSet::new();
    let exits = Exits {
        broken: &none,
        continued: &none,
        lanes: None,
        reads: &reads,
    };
    let mut moves = Moves::new();
    let mut fresh = Vec::new();
    list(
        body, tys, &mut stmts, &mut lines, &none, &exits, &mut moves, &mut fresh,
    );
    body.names.append(&mut fresh);
    let ends = (body.ensures.as_ref()).filter(|e| e.checks() && !crate::core::returns(&stmts));
    if let Some((e, guard)) = ends.and_then(|e| Some((e, clause_check(body, None)?))) {
        stmts.push(St::Check(row(
            &mut lines,
            e.line,
            Span::NONE,
            Raises::Result,
            guard,
        )));
    }
    body.stmts = stmts;
    for l in &mut body.lambdas {
        state(l, tys);
    }
}

/// Inserts the check rows of the list `ss`, past whose end the names
/// `after` are live, inside the loop whose exits are `exits`. `moves` holds
/// the moves and consumes of the rows before, in source order, and `fresh`
/// the names the rows bind past the body's own ([`clause_guards`]).
#[allow(clippy::too_many_arguments)]
fn list(
    body: &Body,
    tys: &Types<'_>,
    ss: &mut Vec<St>,
    lines: &mut BTreeMap<usize, u32>,
    after: &Names,
    exits: &Exits<'_>,
    moves: &mut Moves,
    fresh: &mut Vec<NameInfo>,
) {
    let mut out = Vec::with_capacity(ss.len());
    let mut taken: Vec<Place> = Vec::new();
    // Only a promise over another name reads liveness, and most bodies have
    // none, so they build no set.
    let depends = body.rechecked().any(|(n, p)| p.reaches(*n));
    let mut afters = Vec::new();
    if depends {
        afters = vec![after.clone(); ss.len()];
        for k in (1..ss.len()).rev() {
            afters[k - 1] = live_in(&ss[k], &afters[k], exits);
        }
    }
    for (k, mut s) in std::mem::take(ss).into_iter().enumerate() {
        let after = afters.get(k).cloned().unwrap_or_default();
        let mut guards = Vec::new();
        let mut clauses = (Vec::new(), Vec::new());
        let mut ruled = None;
        let mut returned = [None, None];
        let line = match &s {
            St::Let(n, rhs) => {
                rhs_guards(body, tys, rhs, &mut guards);
                clauses = clause_guards(body, tys, rhs, body.names[n.index()].line, fresh);
                ruled = scalar_arg(rhs, tys.decls).map(|(n, t)| Guard::Scalar(n, t));
                if let Rhs::Take(p) = rhs {
                    taken.push(p.clone());
                }
                body.names[n.index()].line
            }
            St::Do { rhs, line, .. } => {
                rhs_guards(body, tys, rhs, &mut guards);
                clauses = clause_guards(body, tys, rhs, *line, fresh);
                ruled = (rhs.checks_rule(&body.names).map(Guard::Rule))
                    .or_else(|| scalar_arg(rhs, tys.decls).map(|(n, t)| Guard::Scalar(n, t)));
                *line
            }
            St::Store { place, line, .. } => {
                if !taken.contains(place) {
                    place_guards(body, tys, place, &mut guards);
                }
                *line
            }
            St::Return { value, line, .. } => {
                returned = ensured(body, value.as_ref());
                *line
            }
            _ => 0,
        };
        let lanes: Vec<_> = (exits.lanes.iter())
            .flat_map(|n| n.each())
            .flat_map(|w| guards.iter().map(move |(_, g)| (w, g)))
            .filter_map(|(w, g)| match g {
                Guard::Index(base, i) => w.guard(body, base, i),
                _ => None,
            })
            .collect();
        let guards = (guards.into_iter())
            .map(|(r, g)| (Raises::Row(r), g))
            .chain(lanes)
            .chain(ruled.map(|g| (ruling(body, tys, &g), g)))
            .chain(returned.into_iter().flatten());
        let span = s.span(&body.names);
        for (rule, guard) in guards {
            out.push(St::Check(row(lines, line, span, rule, guard)));
        }
        // The reads stand after the checks of the places they read.
        let (reads, clauses) = clauses;
        out.extend(reads);
        for guard in clauses {
            out.push(St::Check(row(lines, line, span, Raises::Clause, guard)));
        }
        let kept = promised(body, &s, &after, moves);
        let head = match &s {
            St::Loop { body: b, .. } if depends => looped(b, &after),
            _ => Names::new(),
        };
        let windows = match &s {
            St::Loop {
                body: b,
                lanes: Some(l),
                ..
            } => Some(Nest {
                windows: Windows::of(body, exits.reads, *l, b),
                outer: exits.lanes,
            }),
            _ => None,
        };
        let inner = Exits {
            broken: &after,
            continued: &head,
            lanes: windows.as_ref().or(exits.lanes),
            reads: exits.reads,
        };
        match &mut s {
            St::If { then, els, .. } => {
                list(body, tys, then, lines, &after, exits, moves, fresh);
                list(body, tys, els, lines, &after, exits, moves, fresh);
            }
            St::Loop {
                body: b,
                invariant: Some(inv),
                ..
            } => {
                if !inv.atoms.is_empty() {
                    let entry = Raises::Invariant {
                        line: inv.line,
                        entry: true,
                    };
                    out.extend(proofs(lines, inv, inv.line, entry));
                }
                list(body, tys, b, lines, &head, &inner, moves, fresh);
                let start = Raises::Measure {
                    line: inv.line,
                    start: true,
                };
                // After the guard's exit, the `if` whose other side breaks.
                let guard = b
                    .iter()
                    .position(|s| matches!(s, St::If { then, .. } if then.is_empty()));
                let at = guard.map_or(0, |k| k + 1);
                let started: Vec<St> = proofs(lines, inv, inv.line, start).collect();
                b.splice(at..at, started);
                turns(b, inv, lines);
                for rule in turn(inv) {
                    b.extend(proofs(lines, inv, inv.end, rule));
                }
            }
            St::Loop { body: b, .. } => list(body, tys, b, lines, &head, &inner, moves, fresh),
            St::Block { body: b, .. } => list(body, tys, b, lines, &after, exits, moves, fresh),
            St::Switch { arms, .. } => {
                for a in arms {
                    list(body, tys, &mut a.body, lines, &after, exits, moves, fresh);
                }
            }
            _ => {}
        }
        if depends {
            moved(body, &s, moves);
        }
        out.push(s);
        for (rule, guard) in kept {
            out.push(St::Check(row(lines, line, span, rule, guard)));
        }
    }
    *ss = out;
}

/// What a failure of the rule check `g` raises: the record's rule, or a
/// proof where a field's value type stated it.
fn ruling(body: &Body, tys: &Types<'_>, g: &Guard) -> Raises {
    let proved = |n: &Name| match &body.names[n.index()].ty {
        Type::Named(t) => tys.decls.get(t.as_str()).is_some_and(|d| d.proved),
        _ => false,
    };
    match g {
        Guard::Rule(n) if proved(n) => Raises::Fields { record: *n },
        _ => Raises::Where,
    }
}

/// A set of live names.
type Names = BTreeSet<Name>;

/// Where a promise's name went: each name a row moved or consumed, to the
/// name that holds its value now, or to `None` where a consume ended it. A
/// name absent is itself. A promise over a consumed name decays to its
/// base, so no later write proves it; one over a moved name names the new
/// holder. Rows in a branch or a loop count in source order, so a consume
/// on one path decays the promise on the others too: that drops a proof
/// and never adds an assumption.
type Moves = BTreeMap<Name, Option<Name>>;

/// Records in `moves` what the row `s` moves or consumes whole: a heap
/// name bound to a new name, or a name a call consumes.
fn moved(body: &Body, s: &St, moves: &mut Moves) {
    let mut send = |from: Name, to: Option<Name>| {
        for v in moves.values_mut().filter(|v| **v == Some(from)) {
            *v = to;
        }
        moves.entry(from).or_insert(to);
    };
    let consumed = |rhs: &Rhs| match rhs {
        Rhs::Call { args, .. } => (args.iter())
            .filter(|(_, cap)| *cap == Capability::Consume)
            .filter_map(|(a, _)| match a {
                Arg::Val(Val::Name(n)) => Some(*n),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    match s {
        St::Let(n, Rhs::Val(Val::Name(m))) if body.names[m.index()].heap => send(*m, Some(*n)),
        St::Let(_, rhs) | St::Do { rhs, .. } => {
            consumed(rhs).into_iter().for_each(|m| send(m, None))
        }
        _ => {}
    }
}

/// What the innermost loop leaves live where a `break` leaves it and where
/// a `continue` reaches its head; both empty outside a loop.
struct Exits<'a> {
    broken: &'a Names,
    continued: &'a Names,
    /// The arrays the turns of an enclosing `Lanes` loop write.
    lanes: Option<&'a Nest<'a>>,
    /// The place each name reads, where the frame has a `Lanes` loop.
    reads: &'a Reads,
}

/// The names live before `s`, where `after` is live after it: read on some
/// path from there before a row binds them again. A release is no read.
fn live_in(s: &St, after: &Names, exits: &Exits<'_>) -> Names {
    let mut live = match s {
        St::If { then, els, .. } => {
            let mut l = live_list(then, after, exits);
            l.extend(live_list(els, after, exits));
            l
        }
        St::Block { body, .. } => live_list(body, after, exits),
        St::Switch { arms, .. } => (arms.iter())
            .flat_map(|a| {
                let mut l = live_list(&a.body, after, exits);
                a.binds.iter().for_each(|b| _ = l.remove(b));
                l
            })
            .collect(),
        St::Loop { body, .. } => looped(body, after),
        St::Break { .. } => exits.broken.clone(),
        St::Continue { .. } => exits.continued.clone(),
        St::Return { .. } | St::Trap => Names::new(),
        _ => after.clone(),
    };
    s.operands(&mut |v, u| match (v, u) {
        (Val::Name(n), Use::Bind) => _ = live.remove(n),
        (_, Use::Release) => {}
        (Val::Name(n), _) => _ = live.insert(*n),
        _ => {}
    });
    live
}

/// The names live before the list `ss`, where `after` is live after it.
fn live_list(ss: &[St], after: &Names, exits: &Exits<'_>) -> Names {
    (ss.iter().rev()).fold(after.clone(), |l, s| live_in(s, &l, exits))
}

/// The names live at the head of the loop whose body is `b` and after which
/// `after` is live. Each turn adds names and none leaves, so the walk ends
/// within as many turns as the body has names.
fn looped(b: &[St], after: &Names) -> Names {
    let mut head = Names::new();
    let reads = Reads::default();
    loop {
        let exits = Exits {
            broken: after,
            continued: &head,
            lanes: None,
            reads: &reads,
        };
        let mut next = live_list(b, &head, &exits);
        next.extend(head.iter().copied());
        if next == head {
            return head;
        }
        head = next;
    }
}

/// The check of each promise with comparisons whose binding the row `s`
/// writes (binds, stores into, or hands a call to modify), and the proof of
/// each one whose other name `s` writes while its binding is in `live`, live
/// after `s`. Each promise names what `moves` says its names became; one
/// over a consumed name has neither.
fn promised(body: &Body, s: &St, live: &Names, moves: &Moves) -> Vec<(Raises, Guard)> {
    if body.rechecked().all(|(_, p)| p.atoms.is_empty()) {
        return Vec::new();
    }
    let modified = |rhs: &Rhs| match rhs {
        Rhs::Call { args, .. } => (args.iter())
            .filter(|(_, cap)| *cap == Capability::Modify)
            .filter_map(|(a, _)| a.root())
            .collect(),
        _ => Vec::new(),
    };
    let wrote: Vec<Name> = match s {
        St::Let(n, rhs) => [*n].into_iter().chain(modified(rhs)).collect(),
        St::Do { rhs, .. } => modified(rhs),
        St::Store { place, .. } => place.root().into_iter().collect(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for (n, p) in body.rechecked().filter(|(_, p)| !p.atoms.is_empty()) {
        let to = |k: usize| match moves.get(&Name(k as u32)) {
            Some(to) if k != n.index() => to.map(Val::Name),
            _ => Some(Val::Name(Name(k as u32))),
        };
        let Some(atoms) = p
            .atoms
            .iter()
            .map(|a| a.with(&to))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let read = |m: &&Name| atoms.iter().any(|a| a.reads(**m));
        let guard = || Guard::Clause {
            atoms: atoms.clone(),
            or: Vec::new(),
            products: Vec::new(),
            says: p.says.clone(),
        };
        if wrote.contains(n) {
            out.push((Raises::Let, guard()));
            continue;
        }
        if let Some(&write) = wrote.iter().find(read).filter(|_| live.contains(n)) {
            let binding = *n;
            let line = p.line;
            out.push((
                Raises::Depends {
                    line,
                    binding,
                    write,
                },
                guard(),
            ));
        }
    }
    out
}

/// The proof row of kind `rule` of the loop clause `inv` on `line`: of its
/// invariant, or of its measure. None where the clause states no such part.
fn proofs(
    lines: &mut BTreeMap<usize, u32>,
    inv: &Invariant,
    line: usize,
    rule: Raises,
) -> impl Iterator<Item = St> {
    let guard = match rule {
        Raises::Measure { .. } => (inv.nonnegative()).map(|a| Guard::Clause {
            atoms: vec![a],
            or: Vec::new(),
            products: Vec::new(),
            says: inv
                .measure
                .as_ref()
                .map(|(_, m)| m.clone())
                .unwrap_or_default(),
        }),
        _ => (!inv.atoms.is_empty() || !inv.products.is_empty()).then(|| Guard::Clause {
            atoms: inv.atoms.clone(),
            or: Vec::new(),
            products: inv.products.clone(),
            says: inv.says.clone(),
        }),
    };
    guard
        .map(|g| St::Check(row(lines, line, Span::NONE, rule, g)))
        .into_iter()
}

/// The kinds of the proof rows where a turn of the loop of `inv` ends.
fn turn(inv: &Invariant) -> [Raises; 2] {
    [
        Raises::Invariant {
            line: inv.line,
            entry: false,
        },
        Raises::Measure {
            line: inv.line,
            start: false,
        },
    ]
}

/// Inserts the proof rows of `inv` before each `continue` of its loop in
/// `ss`; a nested loop's `continue` ends that loop's turn.
fn turns(ss: &mut Vec<St>, inv: &Invariant, lines: &mut BTreeMap<usize, u32>) {
    let mut out = Vec::with_capacity(ss.len());
    for mut s in std::mem::take(ss) {
        match &mut s {
            St::Continue { line, .. } => {
                for rule in turn(inv) {
                    out.extend(proofs(lines, inv, *line, rule));
                }
            }
            St::Loop { .. } => {}
            _ => s.lists_mut().for_each(|l| turns(l, inv, lines)),
        }
        out.push(s);
    }
    *ss = out;
}

/// A kept check row of `guard` on `line` over `span`, numbered after the line's others.
fn row(
    lines: &mut BTreeMap<usize, u32>,
    line: usize,
    span: Span,
    rule: Raises,
    guard: Guard,
) -> Check {
    let ordinal = lines.entry(line).or_insert(0);
    let site = Site {
        line,
        ordinal: *ordinal,
    };
    *ordinal += 1;
    Check {
        rule,
        guard,
        site,
        span,
        verdict: Verdict::Kept,
        why: Why::Unsaid,
    }
}

/// The rows of `body`'s result clause before a return of `value`, `None`
/// for a return of nothing: its check, where it states a comparison or a
/// product, and the proof of its comparisons over the payload of `value`,
/// where it states one. Empty for a body without a clause.
fn ensured(body: &Body, value: Option<&Val>) -> [Option<(Raises, Guard)>; 2] {
    let Some(e) = body.ensures.as_ref() else {
        return [None, None];
    };
    let param = |k: usize| body.params.get(k).map(|n| Val::Name(*n));
    let olds = e.olds();
    let old = |k: usize, part: Option<&str>| {
        let at = olds
            .iter()
            .position(|(m, p, _)| *m == k && p.as_deref() == part)?;
        Some(Val::Name(body.olds[at]))
    };
    let payload: Option<Vec<Atom>> = e.payload_over(value, &param, &old).collect();
    let proof = (e.clause.clone()).zip(payload).map(|(says, payload)| {
        let guard = Guard::Clause {
            atoms: payload,
            or: Vec::new(),
            products: Vec::new(),
            says,
        };
        (Raises::Payload, guard)
    });
    let check = (e.checks().then(|| clause_check(body, value)).flatten())
        .map(|guard| (Raises::Result, guard));
    [check, proof]
}

/// The check of `body`'s result clause before a return of `value`, `None`
/// for a return of nothing. The body has a clause. There is no check where the clause reads a
/// result and the return hands none back: that is the end of a body that forgot to return,
/// which is refused.
fn clause_check(body: &Body, value: Option<&Val>) -> Option<Guard> {
    let e = body.ensures.as_ref().expect("a body with a result clause");
    let param = |k: usize| body.params.get(k).map(|n| Val::Name(*n));
    let olds = e.olds();
    let old = |k: usize, part: Option<&str>| {
        let at = olds
            .iter()
            .position(|(m, p, _)| *m == k && p.as_deref() == part)?;
        Some(Val::Name(body.olds[at]))
    };
    let cases = (0..e.cases()).map(|c| e.over(c, value, &param, &old).collect());
    let mut cases = cases.collect::<Option<Vec<Vec<Atom>>>>()?;
    let (atoms, or) = match cases.len() {
        1 => (cases.pop()?, Vec::new()),
        _ => (Vec::new(), cases),
    };
    let products = (e.products_over(value, &param, &old)).collect::<Option<_>>()?;
    Some(Guard::Clause {
        atoms,
        or,
        products,
        says: e.says.clone(),
    })
}

fn rhs_guards(body: &Body, tys: &Types<'_>, rhs: &Rhs, out: &mut Vec<(Rule, Guard)>) {
    match rhs {
        Rhs::Read(p) | Rhs::Take(p) => place_guards(body, tys, p, out),
        Rhs::Call {
            callee, args, ret, ..
        } => {
            for (a, _) in args {
                if let Arg::Place(p) = a {
                    place_guards(body, tys, p, out);
                }
            }
            call_guards(body, tys, callee, args, ret.as_ref(), out);
        }
        Rhs::Prim(Op::Bin(op), vs, ty) => {
            if let ([l, r], Some(ty)) = (vs.as_slice(), ty) {
                prim_guards(
                    *op,
                    l,
                    r,
                    &vyrn_frontend::types::resolve(ty, tys.decls),
                    out,
                );
            }
        }
        Rhs::Val(_) | Rhs::Prim(..) | Rhs::Make(..) => {}
    }
}

/// The checks of the `where` clauses of the parameters of `rhs`'s callee,
/// a declared function, over the call's arguments: one per parameter with a
/// clause. A clause the checker refused states none. A clause reads a `modify`
/// argument that is a place, such as `r.xs`, through a name of its own: the
/// rows that bind these names come first, and the names go to `fresh`.
fn clause_guards(
    body: &Body,
    tys: &Types<'_>,
    rhs: &Rhs,
    line: usize,
    fresh: &mut Vec<NameInfo>,
) -> (Vec<St>, Vec<Guard>) {
    let none = (Vec::new(), Vec::new());
    let Rhs::Call {
        kind: Callee::Fn(g),
        args,
        solved,
        ..
    } = rhs
    else {
        return none;
    };
    let Some(f) = tys.fns.get(g.index()) else {
        return none;
    };
    if f.params.iter().all(|p| p.clause.is_none()) {
        return none;
    }
    let mut clauses =
        vyrn_frontend::core::check::clauses(f, tys.decls, tys.orders).unwrap_or_default();
    if !solved.is_empty() {
        let subst = solved.iter().cloned().collect();
        (clauses.iter_mut().flat_map(|(_, atoms)| atoms)).for_each(|a| a.instance(&subst));
    }
    let mut reads: Vec<St> = Vec::new();
    let mut guards = Vec::with_capacity(clauses.len());
    for (k, atoms) in clauses {
        let atoms = (atoms.iter())
            .map(|a| {
                let read = std::cell::RefCell::new((&mut *fresh, &mut reads));
                a.map(&|o| {
                    let Val::Name(k) = &o.of else {
                        return Some(o.clone());
                    };
                    let place = match &args.get(k.index())?.0 {
                        Arg::Val(v) => {
                            return Some(Operand {
                                of: v.clone(),
                                part: o.part.clone(),
                            })
                        }
                        Arg::Place(p) => p.clone(),
                    };
                    let fields = o.part.iter().flat_map(|p| p.split('.'));
                    let place = fields.fold(place, |p, f| Place::Field(Box::new(p), f.into()));
                    let (names, rows) = &mut *read.borrow_mut();
                    let n = Name((body.names.len() + names.len()) as u32);
                    // No program spells the name, and an integer owns nothing.
                    let said = format!("@clause{}", n.index());
                    names.push(NameInfo::plain(said, a.ty.clone(), line));
                    rows.push(St::Let(n, Rhs::Read(place)));
                    Some(Operand::of(Val::Name(n)))
                })
            })
            .collect::<Option<_>>();
        // The editor judges a refused program too, whose call may lack the argument.
        let Some(atoms) = atoms else {
            continue;
        };
        guards.push(Guard::Clause {
            atoms,
            or: Vec::new(),
            products: Vec::new(),
            says: vyrn_frontend::trap::clause(body.spelled(&f.name), &f.params[k].name).into(),
        });
    }
    (reads, guards)
}

/// The checks of a builtin that indexes its receiver.
fn call_guards(
    body: &Body,
    tys: &Types<'_>,
    callee: &str,
    args: &[(Arg, Capability)],
    ret: Option<&Type>,
    out: &mut Vec<(Rule, Guard)>,
) {
    let base = |a: &Arg| match a {
        Arg::Place(p) => Some(p.clone()),
        Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
        Arg::Val(Val::Lit(_)) => None,
    };
    let val = |a: &Arg| a.val().cloned();
    let Some(indexes) = vyrn_frontend::prelude::indexes(callee) else {
        return;
    };
    match (indexes, args) {
        (Indexes::Element, [(r, _), (i, _), ..]) => {
            if let (Some(p), Some(i)) = (base(r), val(i)) {
                out.push((Rule::ArrayIndex, Guard::Index(p, i)));
            }
        }
        (Indexes::Bytes, [(s, _), (a, _), (b, _)]) => {
            if let (Some(s), Some(a), Some(b)) = (val(s), val(a), val(b)) {
                out.push((Rule::StringIndex, Guard::Range(s, a, b)));
            }
        }
        // A literal lane the vector has needs no check.
        (Indexes::Lane, [(v, _), (i, _), ..]) => {
            let ty = match v {
                Arg::Val(Val::Name(v)) => &body.names[v.index()].ty,
                Arg::Place(p) if let Some(t) = place_ty(body, tys, p) => &t.clone(),
                _ => return,
            };
            let n = vyrn_frontend::types::resolve(ty, tys.decls).lanes();
            match (val(i), n) {
                (Some(Val::Lit(vyrn_frontend::core::Lit::Int(k))), Some((n, _)))
                    if (0..i64::from(n)).contains(&k) => {}
                (Some(i), Some((n, _))) => out.push((Rule::ArrayIndex, Guard::Below(i, n))),
                _ => {}
            }
        }
        // The vector is what a load gives or what a store takes last.
        (Indexes::Lanes, [(r, _), (i, _), rest @ ..]) => {
            let vec = match rest {
                [(Arg::Val(Val::Name(v)), _)] => Some(&body.names[v.index()].ty),
                _ => ret,
            };
            let n = vec.and_then(|t| Some(vyrn_frontend::types::resolve(t, tys.decls).lanes()?.0));
            if let (Some(p), Some(i), Some(n)) = (base(r), val(i), n) {
                let n = n as i64;
                out.push((Rule::ArrayIndex, Guard::Span(p, i, n)));
            }
        }
        _ => {}
    }
}

/// The checks of an integer operator at the width `ty`, its result.
fn prim_guards(op: BinOp, l: &Val, r: &Val, ty: &Type, out: &mut Vec<(Rule, Guard)>) {
    let Some((bits, signed)) = vyrn_frontend::validate::width(ty) else {
        return;
    };
    for &rule in op.row().traps {
        let guard = match rule {
            Rule::DivZero | Rule::RemZero => Guard::NonZero(r.clone()),
            // Only a signed type has a minimum whose negation overflows.
            Rule::DivOverflow if signed => Guard::NoOverflow(l.clone(), r.clone(), bits),
            Rule::ShiftRange => Guard::Below(r.clone(), bits),
            _ => continue,
        };
        out.push((rule, guard));
    }
}

/// The index checks along `p`, outermost first. An element of a stream is
/// the element a pull wrote, a map's entry is a lookup, and a column is read at a
/// position it has: none checks.
fn place_guards(body: &Body, tys: &Types<'_>, p: &Place, out: &mut Vec<(Rule, Guard)>) {
    match p {
        Place::Name(_) | Place::Global(_) => {}
        Place::Field(b, _) | Place::Key(b, _) => place_guards(body, tys, b, out),
        Place::Elem(b, i) => {
            place_guards(body, tys, b, out);
            if column(body, tys, b).is_some() {
                return;
            }
            let rule = match place_ty(body, tys, b) {
                Some(t) if t.is_seq() || t.map_of().is_some() => Rule::ArrayIndex,
                Some(ref t) if t.is_string() => Rule::StringIndex,
                _ => return,
            };
            out.push((rule, Guard::Index((**b).clone(), i.clone())));
        }
    }
}

/// The elements of the column of a built-in type that `p` is
/// ([`vyrn_frontend::prelude::column`]). Only the type's home names one, at a position
/// it knows, so no check reads its length.
fn column(body: &Body, tys: &Types<'_>, p: &Place) -> Option<Type> {
    let Place::Field(of, f) = p else { return None };
    vyrn_frontend::prelude::column(&place_ty(body, tys, of)?, f).cloned()
}

/// The type of the value at `p`, resolved through its declarations.
fn place_ty(body: &Body, tys: &Types<'_>, p: &Place) -> Option<Type> {
    let resolve = |t: &Type| vyrn_frontend::types::resolve(t, tys.decls);
    Some(resolve(&match p {
        Place::Name(n) => body.names[n.index()].ty.clone(),
        Place::Global(g) => (tys.global)(g)?,
        Place::Field(..) if let Some(elem) = column(body, tys, p) => Type::array(elem),
        Place::Field(b, f) => match place_ty(body, tys, b)? {
            Type::Record(fs) => fs.into_iter().find(|x| &x.name == f)?.ty,
            _ => return None,
        },
        Place::Elem(b, _) => match place_ty(body, tys, b)? {
            t if t.nth().is_some() => t.nth()?.clone(),
            t if t.stream_of().is_some() => t.stream_of()?.clone(),
            t => match prelude::keyed(Role::Index, &t)? {
                (key, item) if !key.names_entry() => item.of(&t),
                _ => return None,
            },
        },
        Place::Key(b, _) => match place_ty(body, tys, b)? {
            t if t.map_of().is_some() => t.into_map()?.1,
            _ => return None,
        },
    }))
}
