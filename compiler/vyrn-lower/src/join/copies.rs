//! Reads the original where a body only reads a copy of it.
//!
//! A copy says of itself what it is: a builtin's clause states that the answer is its
//! argument ([`Flow::Same`]), or the items a walk of its argument meets
//! ([`vyrn_frontend::prelude::items`]), and a builtin's row states that the answer is its
//! argument's block at another type ([`vyrn_frontend::prelude::views`]). While nothing changes the original, a read of the
//! copy is a read of the original, so the name becomes a borrow of it and its releases go.
//! No row moves, so nothing the program shows does.

use vyrn_frontend::hash::{QuickMap, QuickSet};

use vyrn_frontend::ast::{Capability, Type};
use vyrn_frontend::core::check::{Flow, Guard};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Ctor, Name, Op, Place, Rhs, St, Val, Walk};
use vyrn_frontend::prelude::{self, LENGTH};

use crate::World;

/// A copy to read in place.
struct Copied {
    /// The name the copy is bound to.
    name: Name,
    /// What it is a copy of.
    of: Place,
    /// The type of `of`, if the copy holds its items and not itself.
    walked: Option<Type>,
}

/// `body` with each copy it only reads read in place; `None` where there is none.
pub(super) fn in_place(body: &Body, world: &World) -> Option<Body> {
    let mut new: Option<Body> = None;
    loop {
        let b = new.as_ref().unwrap_or(body);
        let kept = kept(b, world);
        if kept.is_empty() {
            return new;
        }
        let mut found = Vec::new();
        let owners = Owners::of(b);
        in_list(&b.stmts, &owners, &kept, world, &mut found);
        // The copy of a copy waits until the first is a borrow: its original is then
        // the first one's.
        let names: QuickSet<Name> = found.iter().map(|c| c.name).collect();
        found.retain(|c| {
            let root = c.of.root().and_then(|n| owners.owner(n));
            root.is_some_and(|n| !names.contains(&n))
        });
        if found.is_empty() {
            return new;
        }
        let mut next = b.clone();
        for c in found {
            borrow(&mut next, c);
        }
        if !super::releases_once(&next, world) {
            debug_assert!(false, "a copy read in place breaks `{}`", body.name);
            return new;
        }
        new = Some(next);
    }
}

/// The copies no row hands on, stores or returns whole: the only ones worth a closer
/// look.
fn kept(body: &Body, world: &World) -> QuickSet<Name> {
    let made = rows(&body.stmts).filter_map(|(s, _)| Some(copied(s, body, world)?.name));
    let mut kept: QuickSet<Name> = made.collect();
    if kept.is_empty() {
        return kept;
    }
    for (s, _) in rows(&body.stmts) {
        let gone = match s {
            St::Let(_, rhs) | St::Do { rhs, .. } => super::changed(rhs, body),
            St::Store {
                value: Val::Name(n),
                ..
            }
            | St::Return {
                value: Some(Val::Name(n)),
                ..
            } => vec![*n],
            _ => continue,
        };
        gone.iter().for_each(|n| _ = kept.remove(n));
    }
    kept
}

fn in_list(
    list: &[St],
    owners: &Owners,
    kept: &QuickSet<Name>,
    world: &World,
    found: &mut Vec<Copied>,
) {
    for (a, s) in list.iter().enumerate() {
        if matches!(s, St::Let(n, _) if kept.contains(n)) {
            let c = copied(s, owners.body, world);
            found.extend(c.filter(|c| only_read(c, &list[a + 1..], owners)));
        }
        s.lists()
            .for_each(|l| in_list(l, owners, kept, world, found));
    }
}

/// Who owns what each borrow of a body reads.
struct Owners<'a> {
    body: &'a Body,
    /// What the row that binds a borrow reads, `None` where a row stores into it.
    reads: QuickMap<Name, Option<Name>>,
}

impl Owners<'_> {
    fn of(body: &Body) -> Owners<'_> {
        let mut reads = QuickMap::default();
        for (s, _) in rows(&body.stmts) {
            match s {
                St::Let(n, Rhs::Read(p)) if body.names[n.index()].borrow => {
                    reads.entry(*n).or_insert(p.root());
                }
                St::Store { place, .. } => {
                    let to = place.root().filter(|n| body.names[n.index()].borrow);
                    to.into_iter().for_each(|n| _ = reads.insert(n, None));
                }
                _ => {}
            }
        }
        Owners { body, reads }
    }

    /// The parameter or the owned name that `n` is, or is a borrow of; `None` where no row
    /// says it.
    fn owner(&self, mut n: Name) -> Option<Name> {
        while self.body.names[n.index()].borrow && !self.body.params.contains(&n) {
            n = (*self.reads.get(&n)?)?;
        }
        Some(n)
    }
}

/// The copy the row `s` makes.
fn copied(s: &St, body: &Body, world: &World) -> Option<Copied> {
    let St::Let(
        name,
        Rhs::Call {
            callee,
            args,
            kind: Callee::Builtin | Callee::Reserved,
            ..
        },
    ) = s
    else {
        return None;
    };
    let info = &body.names[name.index()];
    // A copy or a release that runs a function of the program is not left out.
    if !info.releases || !info.copies.is_empty() || !info.runs.is_empty() {
        return None;
    }
    let (from, items) = match (prelude::flows(callee), prelude::views(callee, args.len())) {
        ([Flow::Same { from }], _) => (*from, false),
        (_, Some(from)) => (from, false),
        _ => (prelude::items(callee)?, true),
    };
    let of = match args.get(from)? {
        (Arg::Val(Val::Name(n)), Capability::Read) => Place::Name(*n),
        (Arg::Place(p), Capability::Read) if super::whole(p) => p.clone(),
        _ => return None,
    };
    if !body.names[of.root()?.index()].heap {
        return None;
    }
    let walked = match items {
        true => Some(type_of(&of, body, world).filter(|t| world.walks.items(callee, t))?),
        false => None,
    };
    Some(Copied {
        name: *name,
        of,
        walked,
    })
}

/// The type of the name or the field path `p`.
fn type_of(p: &Place, body: &Body, world: &World) -> Option<Type> {
    let ty = match p {
        Place::Name(n) => body.names[n.index()].ty.clone(),
        Place::Field(b, f) => match type_of(b, body, world)? {
            Type::Record(fs) => fs.into_iter().find(|x| x.name == *f)?.ty,
            _ => return None,
        },
        _ => return None,
    };
    let decls = world.ownership.proto.types();
    Some(vyrn_frontend::types::resolve(&ty, decls))
}

/// Whether the rows `after` the copy only read it, and change nothing of its original
/// before the last of them.
fn only_read(c: &Copied, after: &[St], owners: &Owners) -> bool {
    let body = owners.body;
    let mut lent = Lent::of(c.name);
    while lent.grows(after, body) {}
    let reads = |s: &St| !super::releases(s, c.name) && lent.named(s);
    let Some(last) = after
        .iter()
        .rposition(|s| reads(s) || s.lists().any(|l| rows(l).any(|(s, _)| reads(s))))
    else {
        return true;
    };
    let used = &after[..=last];
    rows(used).all(|(s, _)| lent.allows(s, c, body)) && unchanged(c, used, owners)
}

/// Whether no row of `used` may change what `c` is a copy of.
fn unchanged(c: &Copied, used: &[St], owners: &Owners) -> bool {
    let body = owners.body;
    let Some(of) = c.of.root().and_then(|n| owners.owner(n)) else {
        return false;
    };
    let kept = |n: Name| !body.names[n.index()].heap || owners.owner(n).is_some_and(|m| m != of);
    rows(used).all(|(s, _)| match s {
        St::Store { place, .. } => place.root().is_none_or(kept),
        St::Drop(n, ..) | St::Row { name: n, .. } => kept(*n),
        // Another task may run at a wait.
        St::Let(_, rhs) | St::Do { rhs, .. } => {
            let waits = matches!(
                rhs,
                Rhs::Call {
                    awaits: Some(_),
                    ..
                } | Rhs::Call {
                    kind: Callee::Fork(_),
                    ..
                }
            );
            !waits && super::changed(rhs, body).into_iter().all(kept)
        }
        _ => true,
    })
}

/// The names through which a copy is read.
struct Lent {
    /// The copy, and each borrow of all of it.
    whole: QuickSet<Name>,
    /// Those, and each borrow of a part.
    all: QuickSet<Name>,
}

impl Lent {
    fn of(n: Name) -> Lent {
        Lent {
            whole: QuickSet::from_iter([n]),
            all: QuickSet::from_iter([n]),
        }
    }

    fn named(&self, s: &St) -> bool {
        let mut hit = false;
        super::each(s, &mut |n| hit |= self.all.contains(&n));
        hit
    }

    /// Adds the names the rows `ss` bind to a part of the copy; whether there was a new
    /// one.
    fn grows(&mut self, ss: &[St], body: &Body) -> bool {
        let before = self.all.len();
        let held = |n: &Name| {
            let i = &body.names[n.index()];
            i.heap && !i.releases
        };
        for (s, _) in rows(ss) {
            match s {
                _ if !self.named(s) => {}
                St::Let(n, rhs) => {
                    if matches!(rhs, Rhs::Read(Place::Name(m)) if self.whole.contains(m)) {
                        self.whole.insert(*n);
                    }
                    if held(n) || closes(rhs) {
                        self.all.insert(*n);
                    }
                }
                St::Store {
                    place: Place::Name(n),
                    ..
                } if held(n) => _ = self.all.insert(*n),
                St::Switch { arms, .. } => self
                    .all
                    .extend(arms.iter().flat_map(|a| &a.binds).filter(|n| held(n))),
                _ => {}
            }
        }
        self.all.len() > before
    }

    /// Whether the row `s` does nothing with the whole copy but read it.
    fn allows(&self, s: &St, c: &Copied, body: &Body) -> bool {
        let mut hit = false;
        super::each(s, &mut |n| hit |= self.whole.contains(&n));
        if !hit || super::releases(s, c.name) {
            return true;
        }
        // Of the items, a call may be lent one and not all.
        let lends = |a: &Arg| c.walked.is_none() || matches!(a, Arg::Place(p) if walks(p));
        let read = |a: &Arg, by: &Capability| {
            let ours = a.root().is_some_and(|n| self.whole.contains(&n));
            !ours || (*by == Capability::Read && lends(a))
        };
        match s {
            St::Let(n, Rhs::Read(p)) if !body.names[n.index()].releases => {
                c.walked.is_none() || matches!(p, Place::Name(_)) || walks(p)
            }
            St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } => args.iter().all(|(a, by)| read(a, by)),
            St::Let(_, rhs @ Rhs::Prim(..)) => c.walked.is_none() && !closes(rhs),
            // An index is checked against as many items. Any other rule is about the copy.
            St::Check(k) => c.walked.is_none() || !k.runs() || matches!(k.guard, Guard::Index(..)),
            _ => false,
        }
    }
}

/// Whether `p` reads of a container what a walk of it knows: how many items there are, or
/// one of them or a part of one.
fn walks(p: &Place) -> bool {
    match p {
        Place::Elem(b, _) if matches!(**b, Place::Name(_)) => true,
        Place::Field(b, f) if matches!(**b, Place::Name(_)) => f == LENGTH,
        Place::Elem(b, _) | Place::Field(b, _) | Place::Key(b, _) => walks(b),
        Place::Name(_) | Place::Global(_) => false,
    }
}

/// Whether `rhs` makes a closure, which holds what it names.
fn closes(rhs: &Rhs) -> bool {
    matches!(
        rhs,
        Rhs::Prim(Op::Closure(_), ..) | Rhs::Make(Ctor::Closure(_), _)
    )
}

/// Makes the copy `c` a borrow of its original.
fn borrow(body: &mut Body, c: Copied) {
    let mut whole = QuickSet::from_iter([c.name]);
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Let(n, Rhs::Read(Place::Name(m))) if whole.contains(m) => _ = whole.insert(*n),
            _ => {}
        }
    }
    let info = &mut body.names[c.name.index()];
    (info.borrow, info.releases) = (true, false);
    if let Some(ty) = &c.walked {
        for n in whole {
            let info = &mut body.names[n.index()];
            info.ty = ty.clone();
            // Nothing changes the original while it is read, so its header is read once.
            info.walked = Some(Walk::For);
        }
    }
    unmake(&mut body.stmts, &c);
}

/// Binds the copy to its original and takes its releases out of `list`.
fn unmake(list: &mut Vec<St>, c: &Copied) {
    list.retain(|s| !super::releases(s, c.name));
    for s in list {
        match s {
            St::Let(n, rhs) if *n == c.name => *rhs = Rhs::Read(c.of.clone()),
            _ => s.lists_mut().for_each(|l| unmake(l, c)),
        }
    }
}
