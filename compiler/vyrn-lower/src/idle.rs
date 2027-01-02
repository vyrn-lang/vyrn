//! What a build leaves out of a decided body because a constant says it does nothing:
//! the branch a constant condition never takes, a call of a function whose body is then
//! empty, and the values made only for that call. A value whose making does more than
//! allocate stays, so the program does what it did.

use vyrn_frontend::ast::{BinOp, Capability, FnId, Type};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Ctor, Name, Op, Place, Rhs, St, Val};
use vyrn_frontend::effects::{atom, Effect, Effects};

use crate::decide::{branches, written_if, Known};
use crate::World;

/// How many calls deep a body is looked for that does nothing.
const DEPTH: u8 = 4;

/// Leaves out of every frame of `body` what does nothing.
pub(crate) fn leave_out(world: &World, body: &mut Body) {
    leave_out_given(world, body, Known::default());
}

/// [`leave_out`], where `given` is known at the start of `body`.
pub(crate) fn leave_out_given(world: &World, body: &mut Body, given: Known) {
    // The parameters of a lambda's frame are its own, so only the first frame has them.
    let mut given = Some(given);
    body.each_frame_mut(&mut |f| {
        let mut known = given.take().unwrap_or_default();
        let mut unread = Vec::new();
        if branches(&f.stmts) {
            let mut ss = std::mem::take(&mut f.stmts);
            take_branches(world, f, &mut ss, &mut known, &mut unread);
            f.stmts = ss;
        }
        drop_calls(world, &mut f.stmts, &mut unread);
        while let Some(n) = unread.pop() {
            drop_value(world, f, n, &mut unread);
        }
    });
}

/// Writes each `if` of `body` that a constant decides as the branch it takes, and adds the
/// name it read to `unread`. `ss` are rows of the body, taken out of it.
fn take_branches(
    world: &World,
    body: &Body,
    ss: &mut Vec<St>,
    known: &mut Known,
    unread: &mut Vec<Name>,
) {
    let mut at = 0;
    while at < ss.len() {
        // A check is of the row after it, so an `if` with one stays.
        let checked = at > 0 && matches!(ss[at - 1], St::Check(_));
        if let (
            true,
            false,
            St::If {
                cond, then, els, ..
            },
        ) = (written_if(&ss[at]), checked, &mut ss[at])
        {
            if let Some(holds) = known.holds(cond) {
                if let Val::Name(n) = cond {
                    unread.push(*n);
                }
                let branch = std::mem::take(if holds { then } else { els });
                ss.splice(at..=at, branch);
                continue;
            }
        }
        if let St::Block { body: inner, .. } = &mut ss[at] {
            take_branches(world, body, inner, known, unread);
        } else {
            // A turn of a loop starts with what the last one left.
            if let St::Loop { .. } = &ss[at] {
                world.decider().row(body, &ss[at], known);
            }
            for inner in ss[at].lists_mut() {
                take_branches(world, body, inner, &mut known.clone(), unread);
            }
            world.decider().row(body, &ss[at], known);
        }
        // What follows an exit never runs.
        if exits(&ss[at]) {
            ss.truncate(at + 1);
        }
        at += 1;
    }
}

/// Whether no row after `s` runs.
fn exits(s: &St) -> bool {
    match s {
        St::Return { .. } | St::Break { .. } | St::Continue { .. } | St::Trap => true,
        St::Block { body, .. } => body.last().is_some_and(exits),
        _ => false,
    }
}

/// Whether a call of `id` does nothing.
fn idle(world: &World, id: FnId, depth: u8) -> bool {
    let body = world.bodies.get(&id).and_then(|b| b.as_ref());
    depth < DEPTH
        && body
            .is_some_and(|b| nothing(world, &b.body, &b.body.stmts, &mut Known::default(), depth))
}

fn nothing(world: &World, body: &Body, ss: &[St], known: &mut Known, depth: u8) -> bool {
    ss.iter().all(|s| match s {
        St::If {
            cond, then, els, ..
        } => (known.holds(cond))
            .is_some_and(|b| nothing(world, body, if b { then } else { els }, known, depth)),
        St::Block { body: ss, .. } => nothing(world, body, ss, known, depth),
        St::Do { rhs, .. } => idle_call(world, rhs, depth + 1).is_some(),
        St::Return { value, .. } => value.is_none(),
        St::Let(_, rhs) => {
            world.decider().row(body, s, known);
            makes_only(world, rhs)
        }
        St::Store {
            place: Place::Name(n),
            value,
            ..
        } => {
            world.decider().row(body, s, known);
            known.val(value).is_some() && !body.names[n.index()].heap
        }
        St::Drop(n, ..) => plain(&body.names[n.index()].ty),
        _ => false,
    })
}

/// The names the call `rhs` reads, if it does nothing and only reads its arguments.
fn idle_call(world: &World, rhs: &Rhs, depth: u8) -> Option<Vec<Name>> {
    let Rhs::Call {
        args,
        kind: Callee::Fn(id),
        write_back: false,
        awaits: None,
        ..
    } = rhs
    else {
        return None;
    };
    let read = args.iter().all(|(_, c)| *c == Capability::Read);
    (read && idle(world, *id, depth)).then(|| names(rhs))
}

fn names(rhs: &Rhs) -> Vec<Name> {
    let mut out = Vec::new();
    rhs.operands(&mut |v, _| {
        if let Val::Name(n) = v {
            out.push(*n);
        }
    });
    out
}

/// Removes each call that does nothing, and adds the names it read to `unread`.
fn drop_calls(world: &World, ss: &mut Vec<St>, unread: &mut Vec<Name>) {
    // A check is of the row after it, so a call with one stays.
    let mut checked = false;
    ss.retain_mut(|s| {
        let own = std::mem::replace(&mut checked, matches!(s, St::Check(_)));
        if let (St::Do { rhs, .. }, false) = (&*s, own) {
            if let Some(ns) = idle_call(world, rhs, 0) {
                unread.extend(ns);
                return false;
            }
        }
        for ss in s.lists_mut() {
            drop_calls(world, ss, unread);
        }
        true
    });
}

/// Removes the value `n` of `body` where nothing reads it any more and making and
/// releasing it do nothing else, and adds the names it was made of to `unread`.
fn drop_value(world: &World, body: &mut Body, n: Name, unread: &mut Vec<Name>) {
    // A temporary that only rows of a taken branch store into.
    let stores = |s: &St| matches!(s, St::Store { place: Place::Name(m), .. } if *m == n);
    let stored = rows(&body.stmts).filter(|(s, _)| stores(s)).count();
    if stored > 0 && stored == body.occurrences()[n.index()] as usize {
        if !body.names[n.index()].heap {
            unstore(&mut body.stmts, n, unread);
        }
        return;
    }
    let made = making(&body.stmts, n);
    let Some(made) = made.filter(|r| makes_only(world, r)) else {
        return;
    };
    let mut releases = 0;
    for (s, _) in body.stmts.iter().flat_map(St::rows) {
        releases += u32::from(matches!(s, St::Drop(m, ..) if *m == n));
    }
    // Its own row, its releases, and nothing else.
    if body.occurrences()[n.index()] != 1 + releases
        || (releases > 0 && !plain(&body.names[n.index()].ty))
    {
        return;
    }
    unread.extend(names(made));
    remove(&mut body.stmts, n);
}

/// What makes `n`, where no check stands before it.
fn making(ss: &[St], n: Name) -> Option<&Rhs> {
    ss.iter().enumerate().find_map(|(i, s)| match s {
        St::Let(m, rhs) if *m == n => (i == 0 || !matches!(ss[i - 1], St::Check(_))).then_some(rhs),
        _ => s.lists().find_map(|ss| making(ss, n)),
    })
}

/// Whether a release of a `ty` only frees memory: no release of the program's own runs.
fn plain(ty: &Type) -> bool {
    ty.is_string()
}

/// Whether what has the effects `e` does nothing but make its value.
pub(crate) fn allocates_only(e: Effects) -> bool {
    e.minus(Effects::of(Effect::Alloc)).is_pure()
}

/// Whether `rhs` does nothing but make its value.
fn makes_only(world: &World, rhs: &Rhs) -> bool {
    fn still(p: &Place) -> bool {
        match p {
            Place::Name(_) | Place::Global(_) => true,
            Place::Field(p, _) => still(p),
            Place::Elem(..) | Place::Key(..) => false,
        }
    }
    match rhs {
        Rhs::Val(_) => true,
        Rhs::Read(p) => still(p),
        Rhs::Take(_) => false,
        Rhs::Prim(op, ..) => !matches!(op, Op::Bin(BinOp::Div | BinOp::Rem)),
        Rhs::Make(ctor, _) => matches!(ctor, Ctor::Record(..) | Ctor::Array),
        Rhs::Call {
            callee,
            args,
            kind,
            write_back: false,
            awaits: None,
            ..
        } => {
            let read = args
                .iter()
                .all(|(a, c)| *c == Capability::Read && !matches!(a, Arg::Place(p) if !still(p)));
            read && match kind {
                Callee::Fn(id) => world.quiet.contains(id),
                Callee::Builtin => {
                    atom(callee).is_none()
                        && world
                            .stated_effects
                            .get(callee.as_str())
                            .is_none_or(|e| allocates_only(*e))
                }
                _ => false,
            }
        }
        Rhs::Call { .. } => false,
    }
}

/// Removes the row that makes `n` and every release of it.
fn remove(ss: &mut Vec<St>, n: Name) {
    ss.retain(|s| !matches!(s, St::Let(m, _) | St::Drop(m, ..) if *m == n));
    for s in ss {
        s.lists_mut().into_iter().for_each(|ss| remove(ss, n));
    }
}

/// Removes every store into `n`, and adds the names stored to `unread`.
fn unstore(ss: &mut Vec<St>, n: Name, unread: &mut Vec<Name>) {
    let mut checked = false;
    ss.retain_mut(|s| {
        let own = std::mem::replace(&mut checked, matches!(s, St::Check(_)));
        for ss in s.lists_mut() {
            unstore(ss, n, unread);
        }
        match s {
            St::Store {
                place: Place::Name(m),
                value,
                ..
            } if *m == n && !own => {
                if let Val::Name(v) = value {
                    unread.push(*v);
                }
                false
            }
            _ => true,
        }
    });
}
