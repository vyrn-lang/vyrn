//! What a build leaves out of a decided body because a constant says it does nothing:
//! the branch a constant condition never takes, a call of a function whose body is then
//! empty, and the values made only for that call. A value whose making does more than
//! allocate stays, so the program does what it did.

use vyrn_frontend::ast::{BinOp, Capability, FnId, Type};
use vyrn_frontend::core::{Arg, Body, Callee, Ctor, Name, Op, Place, Rhs, St, Val};
use vyrn_frontend::effects::{atom, Effect, Effects};
use vyrn_frontend::hash::{QuickMap, QuickSet};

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
        while !unread.is_empty() {
            unread = drop_values(world, f, &unread);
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

/// The rows of a frame that give a name its value or release it.
#[derive(Default)]
struct Rows<'b> {
    stores: u32,
    releases: u32,
    /// What makes it, where no check stands before it.
    made: Option<&'b Rhs>,
}

/// Counts in `of` the rows of `ss` that make, store into or release one of its names.
fn count<'b>(ss: &'b [St], of: &mut QuickMap<Name, Rows<'b>>) {
    let mut checked = false;
    for s in ss {
        let own = std::mem::replace(&mut checked, matches!(s, St::Check(_)));
        match s {
            St::Let(n, rhs) if !own => {
                if let Some(r) = of.get_mut(n) {
                    r.made = Some(rhs);
                }
            }
            St::Drop(n, ..) => {
                if let Some(r) = of.get_mut(n) {
                    r.releases += 1;
                }
            }
            St::Store {
                place: Place::Name(n),
                ..
            } => {
                if let Some(r) = of.get_mut(n) {
                    r.stores += 1;
                }
            }
            _ => {}
        }
        for inner in s.lists() {
            count(inner, of);
        }
    }
}

/// Removes each value of `names` that nothing in `body` reads any more, where making and
/// releasing it do nothing else, and returns the names they were made of. One walk of the
/// body answers for all of them, so many branches that a constant decides cost no more walks
/// than one.
fn drop_values(world: &World, body: &mut Body, names_read: &[Name]) -> Vec<Name> {
    let mut of: QuickMap<Name, Rows> = (names_read.iter()).map(|n| (*n, Rows::default())).collect();
    count(&body.stmts, &mut of);
    let uses = body.occurrences();
    let (mut stored, mut dropped) = (QuickSet::default(), QuickSet::default());
    let mut unread = Vec::new();
    for (n, r) in of {
        let (uses, name) = (uses[n.index()], &body.names[n.index()]);
        // A temporary that only rows of a taken branch store into.
        if r.stores > 0 && r.stores == uses {
            if !name.heap {
                stored.insert(n);
            }
            continue;
        }
        // Its own row, its releases, and nothing else.
        let unused = uses == 1 + r.releases && (r.releases == 0 || plain(&name.ty));
        if let Some(made) = r.made.filter(|m| unused && makes_only(world, m)) {
            unread.extend(names(made));
            dropped.insert(n);
        }
    }
    if !stored.is_empty() {
        unstore(&mut body.stmts, &stored, &mut unread);
    }
    if !dropped.is_empty() {
        remove(&mut body.stmts, &dropped);
    }
    unread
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

/// Removes the row that makes each of `names` and every release of it.
fn remove(ss: &mut Vec<St>, names: &QuickSet<Name>) {
    ss.retain(|s| !matches!(s, St::Let(m, _) | St::Drop(m, ..) if names.contains(m)));
    for s in ss {
        s.lists_mut().into_iter().for_each(|ss| remove(ss, names));
    }
}

/// Removes every store into one of `names`, and adds the names stored to `unread`.
fn unstore(ss: &mut Vec<St>, names: &QuickSet<Name>, unread: &mut Vec<Name>) {
    let mut checked = false;
    ss.retain_mut(|s| {
        let own = std::mem::replace(&mut checked, matches!(s, St::Check(_)));
        for ss in s.lists_mut() {
            unstore(ss, names, unread);
        }
        match s {
            St::Store {
                place: Place::Name(m),
                value,
                ..
            } if names.contains(m) && !own => {
                if let Val::Name(v) = value {
                    unread.push(*v);
                }
                false
            }
            _ => true,
        }
    });
}
