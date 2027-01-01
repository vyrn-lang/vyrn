//! A called body placed where its call stands, and rows copied under fresh
//! names.

use std::borrow::Cow;
use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::{Capability, NodeId, Type};
use vyrn_frontend::core::check::{Check, Guard, Raises, Why};
use vyrn_frontend::core::{
    rows, Arg, Body, Callee, Ctor, Memory, Name, NameInfo, Place, Rhs, Site, St, Target, Val,
};

use super::{either, set, Pass, Rows};

/// A called body, ready to stand in its call's place.
pub(super) struct Placed {
    pub(super) rows: Vec<St>,
    /// The row that makes the answer an empty array, if one does.
    pub(super) made: Option<usize>,
    /// If the answer is a text its rows append to in place ([`NameInfo::grows`]), the
    /// binding the emitter keeps the text's ownership word by.
    pub(super) grows: Option<NodeId>,
}

/// The rows of the function the call `rhs` runs, which end with its answer in `to`.
/// The argument `gone`, an array about to be joined away, keeps its name in them.
pub(super) fn placed(
    rhs: &Rhs,
    to: Name,
    gone: Option<Name>,
    body: &mut Body,
    pass: Pass,
) -> Option<Placed> {
    put(&called(rhs, body, pass)?, to, gone, body)
}

/// The rows of `of`, whose parameters are bound to `args`, with its answer in `to`.
/// `targets` names the function each `fn` parameter is.
pub(super) fn side(
    of: &Body,
    targets: &[(Name, Target)],
    args: Vec<(Arg, Capability)>,
    to: Name,
    body: &mut Body,
) -> Option<Placed> {
    let of = crate::core::specialize(of, targets)?;
    let (out, made) = answers(&of, false)?;
    if args.len() != of.params.len() {
        return None;
    }
    let called = Called {
        of: Cow::Owned(of),
        args: Cow::Owned(args),
        made,
        out,
        leaves: false,
    };
    put(&called, to, None, body)
}

fn put(called: &Called, to: Name, gone: Option<Name>, body: &mut Body) -> Option<Placed> {
    let Called { of, args, out, .. } = called;
    let mut of = Cow::Borrowed(&**of);
    let early = returns_in_loop(whole(&of));
    let mut stmts = match early {
        false => falls(whole(&of), *out, None)?,
        true => {
            let new = of.to_mut();
            let list = whole(new).to_vec();
            // The answer's own name, which the caller's replaces.
            super::another(test(&list)?, new);
            falls(&list, *out, Some(new))?
        }
    };
    let mut ends = Vec::new();
    let heap = |a: &Arg| match a {
        Arg::Val(Val::Name(n)) => Some(body.names[n.index()].heap),
        _ => None,
    };
    let lent: Vec<Option<bool>> = args.iter().map(|(a, _)| heap(a)).collect();
    let answer = body.names[to.index()].clone();
    let mut fresh = Fresh::of(&mut body.names);
    match early {
        // The branches that store the answer join in a name of their own, as those of an
        // `if` in the source do.
        true => {
            let joins = fresh.bind(*out, &answer);
            ends.push(St::Let(to, Rhs::Val(Val::Name(joins))));
        }
        false => _ = fresh.to.insert(*out, to),
    }
    let params = stmts.len();
    for ((p, (arg, _)), lent) in of.params.iter().zip(args.iter()).zip(lent).rev() {
        match (arg, gone) {
            (Arg::Val(Val::Name(n)), Some(gone)) if *n == gone => {
                fresh.to.insert(*p, gone);
                continue;
            }
            _ => {}
        }
        let mut info = of.names[p.index()].clone();
        // What a function argument captures is the caller's, and its name here was
        // made from the parameter's.
        if let Some(heap) = lent {
            (info.heap, info.borrow, info.releases) = (heap, heap, false);
        }
        let rhs = match arg {
            Arg::Val(Val::Name(n)) if info.heap => Rhs::Read(Place::Name(*n)),
            Arg::Val(v) => Rhs::Val(v.clone()),
            Arg::Place(p) => Rhs::Read(p.clone()),
        };
        // The argument is the caller's, so its names stay.
        let p = fresh.bind(*p, &info);
        stmts.insert(0, St::Let(p, rhs));
    }
    let n = stmts.len() - params;
    // A name may be bound by no row: the value an `if` leaves is stored alone.
    for (i, info) in of.names.iter().enumerate() {
        fresh.bind(Name(i as u32), info);
    }
    fresh.rows(&mut stmts[n..])?;
    stmts.extend(ends);
    let made =
        |s: &St| matches!(s, St::Let(n, Rhs::Make(Ctor::Array, vs)) if *n == to && vs.is_empty());
    let at = stmts.iter().position(made);
    let answer = of.names.get(out.index());
    Some(Placed {
        rows: stmts,
        made: at,
        grows: answer.filter(|a| a.grows).and_then(|a| a.binding),
    })
}

/// A call whose body can be placed.
pub(super) struct Called<'a> {
    /// The body it runs, with each function argument in place of its parameter.
    of: Cow<'a, Body>,
    /// One for each parameter of `of`.
    args: Cow<'a, [(Arg, Capability)]>,
    /// The row of [`whole`] that makes the answer an empty array.
    made: Option<usize>,
    /// The name it answers, or one past its names if its returns answer several values.
    out: Name,
    /// Whether the loop that reads an argument may end early ([`Pass::leaves`]).
    leaves: bool,
}

impl Called<'_> {
    /// The rows from the array it makes and answers on. The rows before it keep
    /// their place. `None` if it answers no array it makes.
    pub(super) fn makes(&self) -> Option<Rows<'_>> {
        Some(Rows(&whole(&self.of)[self.made?..], &self.of))
    }

    /// The turn of the loop that reads the argument `out` to its end, if that is all
    /// the body does with it.
    pub(super) fn reads(&self, out: Name) -> Option<Rows<'_>> {
        let is = |a: &Arg| matches!(a, Arg::Val(Val::Name(n)) if *n == out);
        let mut at = (0..self.args.len()).filter(|i| is(&self.args[*i].0));
        let (Some(i), None) = (at.next(), at.next()) else {
            return None;
        };
        let r = super::read_once(whole(&self.of), 0, self.of.params[i], self.leaves)?;
        match r.turn {
            Cow::Borrowed(turn) => Some(Rows(turn, &self.of)),
            Cow::Owned(_) => None,
        }
    }
}

/// The function the call `rhs` in `body` runs, `None` where its body cannot be placed.
pub(super) fn called<'a>(rhs: &'a Rhs, body: &Body, pass: Pass<'a>) -> Option<Called<'a>> {
    let Rhs::Call {
        args,
        kind: Callee::Fn(_),
        targets,
        awaits: None,
        ..
    } = rhs
    else {
        return None;
    };
    let world = pass.world;
    let of = world.body_at(world.called(rhs)?)?;
    let read = args.iter().all(|(_, c)| *c == Capability::Read);
    if !read || of.id == body.id || !of.lambdas.is_empty() {
        return None;
    }
    // A function argument copies the body, so its shape is asked first.
    let (_, made) = answers(of, pass.leaves)?;
    let loops = |p: &Name| super::read_once(whole(of), 0, *p, pass.leaves).is_some();
    if made.is_none() && !of.params.iter().any(loops) {
        return None;
    }
    let ty = |p: &Name| &of.names[p.index()].ty;
    let (of, args) = match &targets[..] {
        [] => (Cow::Borrowed(of), Cow::Borrowed(&args[..])),
        // A function the caller was handed or stored is not known here.
        ts if ts
            .iter()
            .any(|t| !matches!(t, Target::Fn(_) | Target::Lambda(..))) =>
        {
            return None
        }
        ts => {
            let args = crate::core::in_order(of.params.iter().map(ty), ts, args)?;
            let takes = of.params.iter().filter(|p| matches!(ty(p), Type::Fn(..)));
            let bound: Vec<_> = takes.copied().zip(ts.iter().cloned()).collect();
            let of = crate::core::specialize(of, &bound)?;
            (Cow::Owned(of), Cow::Owned(args))
        }
    };
    let plain = |p: &Name| !matches!(of.names[p.index()].ty, Type::Fn(..) | Type::Param(_));
    if args.len() != of.params.len() || !of.params.iter().all(plain) {
        return None;
    }
    let (out, made) = answers(&of, pass.leaves)?;
    // A check that fails names its line, which is one of its own body's file.
    let checks = |(s, _): (&St, _)| matches!(s, St::Check(c) if c.runs());
    if of.file != body.file && rows(whole(&of)).any(checks) {
        return None;
    }
    Some(Called {
        of,
        args,
        made,
        out,
        leaves: pass.leaves,
    })
}

/// The name `of` answers at its end, and the row of [`whole`] that makes it an empty array.
/// `early`: a body that returns inside a loop answers too.
fn answers(of: &Body, early: bool) -> Option<(Name, Option<usize>)> {
    let list = whole(of);
    if returns_in_loop(list) {
        return early.then_some((Name(of.names.len() as u32), None));
    }
    let Some(St::Return {
        value: Some(Val::Name(out)),
        ..
    }) = list.last()
    else {
        return None;
    };
    let makes =
        |s: &St| matches!(s, St::Let(n, Rhs::Make(Ctor::Array, vs)) if n == out && vs.is_empty());
    Some((*out, list.iter().position(makes)))
}

/// Whether a loop of `ss` holds a return.
fn returns_in_loop(ss: &[St]) -> bool {
    let returns = |b: &[St]| rows(b).any(|(s, _)| matches!(s, St::Return { .. }));
    rows(ss).any(|(s, _)| matches!(s, St::Loop { body, .. } if returns(body)))
}

/// The name of a test in `ss`.
fn test(ss: &[St]) -> Option<Name> {
    rows(ss).find_map(|(s, _)| match s {
        St::If {
            cond: Val::Name(n), ..
        } => Some(*n),
        _ => None,
    })
}

/// The rows of `of`, without the blocks around all of them.
pub(super) fn whole(of: &Body) -> &[St] {
    let mut whole = &of.stmts[..];
    while let [St::Block {
        body,
        memory: Memory::Around,
        ..
    }] = whole
    {
        whole = body;
    }
    whole
}

/// `list`, a list that ends with a return of `out`, with each return a fall
/// through its end: what follows an `if` that returns is its other branch.
/// `None` for a return this cannot turn. `early` holds the names of the rows if one is in a
/// loop: what follows the loop runs only where it did not return.
fn falls(list: &[St], out: Name, mut early: Option<&mut Body>) -> Option<Vec<St>> {
    let returns = |ss: &[St]| rows(ss).any(|(s, _)| matches!(s, St::Return { .. }));
    let mut new = Vec::with_capacity(list.len());
    for (i, s) in list.iter().enumerate() {
        match s {
            St::Return {
                value: Some(Val::Name(n)),
                ..
            } if *n == out && i + 1 == list.len() => return Some(new),
            St::Return { value, .. } if early.is_some() && i + 1 == list.len() => {
                new.push(set(out, value.clone()?));
                return Some(new);
            }
            St::Loop {
                body,
                site,
                invariant,
                lanes,
            } if returns(body) => {
                let names = early.as_deref_mut()?;
                let mut turn = body.clone();
                let own = binds(body).into_iter().collect();
                let mut after = Vec::new();
                super::waits(&mut turn, &own, &mut after, test(body)?, names)?;
                // The rows of a reader's head stand together before its loop.
                new.splice(0..0, after.iter().map(|(flag, _)| super::off(*flag)));
                new.push(St::Loop {
                    body: turn,
                    site: *site,
                    invariant: invariant.clone(),
                    lanes: lanes.clone(),
                });
                let mut rest = falls(&list[i + 1..], out, early.as_deref_mut())?;
                for (flag, then) in after.into_iter().rev() {
                    rest = vec![either(flag, falls(&then, out, early.as_deref_mut())?, rest)];
                }
                new.extend(rest);
                return Some(new);
            }
            // A placed release of an exit the body has not any more.
            St::Row { name, holes, .. } => {
                new.push(St::Drop(*name, Site::None, 0, Some(holes.clone())))
            }
            St::If {
                cond,
                then,
                els,
                site,
            } if returns(then) != returns(els) => {
                let rest = &list[i + 1..];
                let (then, els) = match returns(then) {
                    true => (
                        falls(then, out, early.as_deref_mut())?,
                        falls(&[els, rest].concat(), out, early.as_deref_mut())?,
                    ),
                    false => (
                        falls(&[then, rest].concat(), out, early.as_deref_mut())?,
                        falls(els, out, early.as_deref_mut())?,
                    ),
                };
                new.push(St::If {
                    cond: cond.clone(),
                    then,
                    els,
                    site: *site,
                });
                return Some(new);
            }
            St::Block {
                body,
                memory: Memory::Around,
                ..
            } if returns(body) => {
                new.extend(falls(
                    &[body, &list[i + 1..]].concat(),
                    out,
                    early.as_deref_mut(),
                )?);
                return Some(new);
            }
            s if returns(std::slice::from_ref(s)) => return None,
            s => new.push(s.clone()),
        }
    }
    None
}

/// The names the rows `ss` bind.
fn binds(ss: &[St]) -> Vec<Name> {
    let mut out = Vec::new();
    for (s, _) in rows(ss) {
        match s {
            St::Let(n, _) => out.push(*n),
            St::Switch { arms, .. } => {
                out.extend(arms.iter().flat_map(|a| a.binds.iter().copied()))
            }
            _ => {}
        }
    }
    out
}

/// Names for a copy of rows, each new in the body.
pub(super) struct Fresh<'a> {
    to: QuickMap<Name, Name>,
    names: &'a mut Vec<NameInfo>,
}

impl<'a> Fresh<'a> {
    fn of(names: &'a mut Vec<NameInfo>) -> Self {
        Fresh {
            to: QuickMap::default(),
            names,
        }
    }

    /// The name `to` for `n` alone.
    pub(super) fn one(names: &'a mut Vec<NameInfo>, n: Name, to: Name) -> Self {
        let mut f = Fresh::of(names);
        f.to.insert(n, to);
        f
    }

    /// A copy of the rows `ss` that binds names of its own.
    pub(super) fn copy(names: &'a mut Vec<NameInfo>, ss: &[St]) -> Option<Vec<St>> {
        let mut f = Fresh::of(names);
        for b in binds(ss) {
            let info = f.names[b.index()].clone();
            f.bind(b, &info);
        }
        let mut new = ss.to_vec();
        f.rows(&mut new)?;
        Some(new)
    }

    fn bind(&mut self, n: Name, info: &NameInfo) -> Name {
        if let Some(to) = self.to.get(&n) {
            return *to;
        }
        let new = Name(self.names.len() as u32);
        // An emitter finds a name spelled with `@` by its number alone.
        let source = match info.source.starts_with('@') {
            true => info.source.clone(),
            false => format!("@{}", info.source),
        };
        self.names.push(NameInfo {
            source,
            ..info.clone()
        });
        self.to.insert(n, new);
        new
    }

    fn name(&self, n: &mut Name) {
        if let Some(to) = self.to.get(n) {
            *n = *to;
        }
    }

    fn val(&self, v: &mut Val) {
        if let Val::Name(n) = v {
            self.name(n)
        }
    }

    fn place(&self, p: &mut Place) {
        match p {
            Place::Name(n) => self.name(n),
            Place::Global(_) => {}
            Place::Field(p, _) => self.place(p),
            Place::Elem(p, v) | Place::Key(p, v) => {
                self.place(p);
                self.val(v);
            }
        }
    }

    /// Renames in each row of `ss`. `None` for a row whose names it cannot
    /// reach: a clause's check that runs, a call through a function value, a wait.
    pub(super) fn rows(&self, ss: &mut [St]) -> Option<()> {
        for s in ss {
            match s {
                St::Let(n, rhs) => {
                    self.name(n);
                    self.rhs(rhs)?;
                }
                St::Do { rhs, .. } => self.rhs(rhs)?,
                St::Store { place, value, .. } => {
                    self.place(place);
                    self.val(value);
                }
                St::Drop(n, ..) | St::Row { name: n, .. } => self.name(n),
                St::If {
                    cond, then, els, ..
                } => {
                    self.val(cond);
                    self.rows(then)?;
                    self.rows(els)?;
                }
                St::Loop {
                    body,
                    invariant,
                    lanes,
                    ..
                } => {
                    // What it states was used where the checks were decided.
                    *invariant = None;
                    if lanes.is_some() {
                        return None;
                    }
                    self.rows(body)?;
                }
                St::Block { body, .. } => self.rows(body)?,
                St::Return { value, .. } => value.iter_mut().for_each(|v| self.val(v)),
                St::Switch { on, arms, .. } => {
                    self.val(on);
                    for a in arms {
                        if let vyrn_frontend::core::Test::Holds(n) = &mut a.test {
                            self.name(n);
                        }
                        a.binds.iter_mut().for_each(|n| self.name(n));
                        a.frees.iter_mut().flatten().for_each(|n| self.name(n));
                        self.rows(&mut a.body)?;
                    }
                }
                // A clause's check stands alone, so a proved one leaves nothing.
                St::Check(c) if matches!(c.guard, Guard::Clause { .. }) && !c.runs() => {
                    *s = St::Block {
                        site: NodeId::NONE,
                        body: Vec::new(),
                        memory: Memory::Around,
                    }
                }
                St::Check(c) => self.check(c)?,
                St::Break { .. } | St::Continue { .. } | St::Trap => {}
            }
        }
        Some(())
    }

    fn check(&self, c: &mut Check) -> Option<()> {
        match &mut c.guard {
            Guard::Index(p, v) | Guard::Span(p, v, _) => {
                self.place(p);
                self.val(v);
            }
            Guard::Range(a, b, d) => [a, b, d].into_iter().for_each(|v| self.val(v)),
            Guard::NoOverflow(a, b, _) => [a, b].into_iter().for_each(|v| self.val(v)),
            Guard::NonZero(v) | Guard::Below(v, _) => self.val(v),
            Guard::Rule(n) | Guard::Scalar(n, _) => self.name(n),
            Guard::Clause { .. } => return None,
        }
        if let Raises::Depends { .. } | Raises::Fields { .. } = c.rule {
            return None;
        }
        // A reason names what the source spells; `vyrn why` reads the body as written.
        c.why = Why::Unsaid;
        Some(())
    }

    fn rhs(&self, r: &mut Rhs) -> Option<()> {
        match r {
            Rhs::Val(v) => self.val(v),
            Rhs::Read(p) | Rhs::Take(p) => self.place(p),
            Rhs::Make(Ctor::Closure(_), _) => return None,
            Rhs::Prim(_, vs, _) | Rhs::Make(_, vs) => vs.iter_mut().for_each(|v| self.val(v)),
            Rhs::Call {
                args,
                kind,
                targets,
                awaits,
                ..
            } => {
                let known = |t: &Target| matches!(t, Target::Fn(_) | Target::Lambda(..));
                if matches!(kind, Callee::Value(_) | Callee::Fork(_))
                    || !targets.iter().all(known)
                    || awaits.is_some()
                {
                    return None;
                }
                for (a, _) in args {
                    match a {
                        Arg::Val(v) => self.val(v),
                        Arg::Place(p) => self.place(p),
                    }
                }
            }
        }
        Some(())
    }
}
