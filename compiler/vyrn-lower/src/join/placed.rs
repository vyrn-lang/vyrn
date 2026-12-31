//! A called body placed where its call stands, and rows copied under fresh
//! names.

use std::collections::HashMap;

use vyrn_frontend::ast::{Capability, NodeId, Type};
use vyrn_frontend::core::check::{Check, Guard, Raises, Why};
use vyrn_frontend::core::{
    rows, Arg, Body, Callee, Ctor, Memory, Name, NameInfo, Place, Rhs, Site, St, Val,
};

use super::Does;
use crate::World;

/// The rows of the function the call `rhs` runs, which end with the array it
/// answers in `to`, and the index of the row that makes that array. `None`
/// where the body is not one that makes an array, fills it and answers it.
pub(super) fn placed(
    rhs: &Rhs,
    to: Name,
    body: &mut Body,
    world: &World,
) -> Option<(Vec<St>, usize)> {
    let Called {
        of,
        args,
        whole,
        out,
        ..
    } = called(rhs, body, world)?;
    let mut stmts = falls(whole, out)?;
    let mut fresh = Fresh::of(&mut body.names);
    fresh.to.insert(out, to);
    for (p, (arg, _)) in of.params.iter().zip(args).rev() {
        let info = &of.names[p.index()];
        let rhs = match arg {
            Arg::Val(Val::Name(n)) if info.heap => Rhs::Read(Place::Name(*n)),
            Arg::Val(v) => Rhs::Val(v.clone()),
            Arg::Place(p) => Rhs::Read(p.clone()),
        };
        // The argument is the caller's, so its names stay.
        let p = fresh.bind(*p, info);
        stmts.insert(0, St::Let(p, rhs));
    }
    let n = of.params.len();
    // A name may be bound by no row: the value an `if` leaves is stored alone.
    for (i, info) in of.names.iter().enumerate() {
        fresh.bind(Name(i as u32), info);
    }
    fresh.rows(&mut stmts[n..])?;
    let made =
        |s: &St| matches!(s, St::Let(n, Rhs::Make(Ctor::Array, vs)) if *n == to && vs.is_empty());
    let at = stmts.iter().position(made)?;
    Some((stmts, at))
}

/// A call whose body can be placed.
pub(super) struct Called<'a> {
    of: &'a Body,
    args: &'a [(Arg, Capability)],
    /// The rows of the body, without the blocks around all of them.
    whole: &'a [St],
    /// The row of `whole` that makes the array.
    made: usize,
    /// The array it answers.
    out: Name,
}

impl Called<'_> {
    /// What the rows from the array on do. The rows before it keep their place.
    pub(super) fn does(&self, world: &World) -> Does {
        Does::of(&self.whole[self.made..], self.of, world)
    }
}

/// The function the call `rhs` in `body` runs, `None` where its body cannot be placed.
pub(super) fn called<'a>(rhs: &'a Rhs, body: &Body, world: &'a World) -> Option<Called<'a>> {
    let Rhs::Call {
        args,
        kind: Callee::Fn(_),
        solved,
        targets,
        awaits: None,
        ..
    } = rhs
    else {
        return None;
    };
    if !solved.is_empty() || !targets.is_empty() {
        return None;
    }
    let of = world.body_at(world.summaries().runs(rhs)?)?;
    let plain = |p: &Name| !matches!(of.names[p.index()].ty, Type::Fn(..) | Type::Param(_));
    let read = args.iter().all(|(_, c)| *c == Capability::Read);
    if !read || args.len() != of.params.len() || of.id == body.id || !of.lambdas.is_empty() {
        return None;
    }
    let mut whole = &of.stmts[..];
    while let [St::Block {
        body,
        memory: Memory::Around,
        ..
    }] = whole
    {
        whole = body;
    }
    let Some(St::Return {
        value: Some(Val::Name(out)),
        ..
    }) = whole.last()
    else {
        return None;
    };
    let makes =
        |s: &St| matches!(s, St::Let(n, Rhs::Make(Ctor::Array, vs)) if n == out && vs.is_empty());
    let made = whole.iter().position(makes)?;
    if !of.params.iter().all(plain) {
        return None;
    }
    // A check that fails names its line, which is one of its own body's file.
    let checks = |(s, _): (&St, _)| matches!(s, St::Check(c) if c.runs());
    if of.file != body.file && rows(whole).any(checks) {
        return None;
    }
    Some(Called {
        of,
        args,
        whole,
        made,
        out: *out,
    })
}

/// `list`, a list that ends with a return of `out`, with each return a fall
/// through its end: what follows an `if` that returns is its other branch.
/// `None` for a return this cannot turn, such as one in a loop.
fn falls(list: &[St], out: Name) -> Option<Vec<St>> {
    let returns = |ss: &[St]| rows(ss).any(|(s, _)| matches!(s, St::Return { .. }));
    let mut new = Vec::with_capacity(list.len());
    for (i, s) in list.iter().enumerate() {
        match s {
            St::Return {
                value: Some(Val::Name(n)),
                ..
            } if *n == out && i + 1 == list.len() => return Some(new),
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
                let go_on = |b: &[St]| falls(&[b, rest].concat(), out);
                let (then, els) = match returns(then) {
                    true => (falls(then, out)?, go_on(els)?),
                    false => (go_on(then)?, falls(els, out)?),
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
                new.extend(falls(&[body, &list[i + 1..]].concat(), out)?);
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
    to: HashMap<Name, Name>,
    names: &'a mut Vec<NameInfo>,
}

impl<'a> Fresh<'a> {
    fn of(names: &'a mut Vec<NameInfo>) -> Self {
        Fresh {
            to: HashMap::new(),
            names,
        }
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
    fn rows(&self, ss: &mut [St]) -> Option<()> {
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
                if matches!(kind, Callee::Value(_) | Callee::Bound | Callee::Fork(_))
                    || !targets.is_empty()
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
