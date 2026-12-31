//! What a build leaves out of a decided body because a constant says it does nothing:
//! the branch a constant condition never takes, a call of a function whose body is then
//! empty, and the values made only for that call. A value whose making does more than
//! allocate stays, so the program does what it did.

use vyrn_frontend::ast::{BinOp, Capability, FnId, NodeId, Type};
use vyrn_frontend::core::{Arg, Body, Callee, Ctor, Lit, Name, Op, Place, Rhs, St, Val};
use vyrn_frontend::effects::{atom, Effect, Effects};

use crate::World;

/// How many calls deep a body is looked for that does nothing.
const DEPTH: u8 = 4;

/// Leaves out of every frame of `body` what does nothing.
pub(crate) fn leave_out(world: &World, body: &mut Body) {
    body.each_frame_mut(&mut |f| {
        take_branches(&mut f.stmts);
        let mut unread = Vec::new();
        drop_calls(world, &mut f.stmts, &mut unread);
        while let Some(n) = unread.pop() {
            drop_value(world, f, n, &mut unread);
        }
    });
}

/// The branch the row `s` always takes. A `while`'s own exit has no site and stays, since
/// an emitter reads a loop by it.
fn taken(s: &St) -> Option<&[St]> {
    match s {
        St::If {
            cond: Val::Lit(Lit::Bool(b)),
            then,
            els,
            site,
        } if *site != NodeId::NONE => Some(if *b { then } else { els }),
        _ => None,
    }
}

/// Writes each `if` a constant decides as the branch it takes.
fn take_branches(ss: &mut Vec<St>) {
    let mut at = 0;
    while at < ss.len() {
        if let Some(branch) = taken(&ss[at]) {
            let branch = branch.to_vec();
            ss.splice(at..=at, branch);
            continue;
        }
        ss[at].lists_mut().into_iter().for_each(take_branches);
        // What follows an exit never runs.
        if let St::Return { .. } | St::Break { .. } | St::Continue { .. } | St::Trap = ss[at] {
            ss.truncate(at + 1);
        }
        at += 1;
    }
}

/// Whether a call of `id` does nothing.
fn idle(world: &World, id: FnId, depth: u8) -> bool {
    let body = world.bodies.get(&id).and_then(|b| b.as_ref());
    depth < DEPTH && body.is_some_and(|b| nothing(world, &b.body.stmts, depth))
}

fn nothing(world: &World, ss: &[St], depth: u8) -> bool {
    ss.iter().all(|s| match s {
        St::If { .. } => taken(s).is_some_and(|b| nothing(world, b, depth)),
        St::Block { body, .. } => nothing(world, body, depth),
        St::Do { rhs, .. } => idle_call(world, rhs, depth + 1).is_some(),
        St::Return { value, .. } => value.is_none(),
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
                            .intrinsics
                            .get(callee)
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
