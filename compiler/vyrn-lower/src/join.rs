//! Joins a loop that makes an array with the loop that reads it.
//!
//! Where code only pushes to an array, and one loop then reads it in order,
//! what the reader has computed may stand in place of the array: each push
//! runs one turn of the reader. `keepsWhatIsRead`, proved in
//! `tests/check/code_that_pushes_holds_what_is_read_of_the_array.vyrn`, is the
//! law. This pass finds its premises on the rows of one decided body:
//!
//! - no row but the pushes and the reader names the array;
//! - neither side reads a name the other writes;
//! - what the two sides do may run in another order ([`Does::with`]): the
//!   reader's turns run earlier than they did.
//!
//! It runs after the checks are decided. A turn starts from the state it had
//! before, so what was proved of a row still holds of it. The ownership kernel
//! judges the joined body, and one it refuses is built as written.

use std::collections::HashSet;

use vyrn_frontend::ast::{BinOp, NodeId};
use vyrn_frontend::core::check::Flow;
use vyrn_frontend::core::{
    rows, Arg, Body, Callee, Ctor, Lit, Memory, Name, Op, Place, Rhs, Site, St, Val,
};
use vyrn_frontend::effects::{Effect, Effects};

use crate::World;

mod placed;

/// The most rows the copies of one reader's turn add.
const COPIED: usize = 256;

/// The most rows the bodies placed in one body add. Two functions that loop
/// over each other's answers would add rows without an end.
const PLACED: usize = 512;

/// `body` with every pair of loops joined that may be; `None` where there is
/// none.
pub(crate) fn joined(body: &Body, world: &World) -> Option<Body> {
    // Most bodies read no array in a loop that they made or were handed.
    let made = |ss: &[St]| (0..ss.len()).any(|a| candidate(ss, a, body, world).is_some());
    let nested = |s: &St| s.lists().any(|l| made(l));
    if !made(&body.stmts) && !rows(&body.stmts).any(|(s, _)| nested(s)) {
        return None;
    }
    let mut new = body.clone();
    let mut stmts = std::mem::take(&mut new.stmts);
    let any = in_list(&mut stmts, &mut new, &mut { PLACED }, world);
    new.stmts = stmts;
    if !any {
        return None;
    }
    let held = releases_once(&new, world);
    debug_assert!(held, "the joined loops of `{}` break ownership", new.name);
    held.then_some(new)
}

/// Whether the ownership kernel accepts the joined body, so each value has one
/// release on every path. The kernel trusts an owned name to own what it reads, as
/// the variable of a loop that takes its elements does, so a second owner of a
/// whole name is looked for here.
fn releases_once(body: &Body, world: &World) -> bool {
    let owns = |n: &Name| {
        let i = &body.names[n.index()];
        i.releases && !i.borrow
    };
    let twice = |s: &St| matches!(s, St::Let(n, Rhs::Read(Place::Name(m))) if owns(n) && owns(m));
    !rows(&body.stmts).any(|(s, _)| twice(s))
        && crate::kernel::check(body, &world.ownership.state_callees).is_ok()
}

/// The array the row `list[a]` makes and the end of its reader, if a loop of the list reads it to its end and,
/// where a call makes it, the body called can be placed. It copies nothing.
fn candidate(list: &[St], a: usize, body: &Body, world: &World) -> Option<(Name, usize)> {
    let out = maybe(&list[a])?;
    let r = read_once(list, a, out)?;
    if let St::Let(_, call @ Rhs::Call { .. }) = &list[a] {
        let made = placed::called(call, body, world)?;
        let made = made.rows();
        if !made.apart(Rows(r.turn, body), world) {
            return None;
        }
    }
    Some((out, r.end))
}

/// The loop that reads `out`, the array `list[a]` makes, to its end, if after it only
/// the array's own release names the array.
fn read_once(list: &[St], a: usize, out: Name) -> Option<Reader<'_>> {
    let r = (a + 1..list.len()).find_map(|at| reader(list, at, out))?;
    let named = |ss: &[St], n: Name| rows(ss).any(|(s, _)| names(s, n));
    let mut after = list[r.end + 1..].iter().filter(|s| !releases(s, out));
    let once = !leaves(r.turn)
        && after.all(|s| !named(std::slice::from_ref(s), out))
        && !named(r.turn, out)
        && r.walk
            .iter()
            .all(|n| !named(&list[r.end + 1..], *n) && !named(r.turn, *n));
    once.then_some(r)
}

/// Whether `s` is the release of the array `out`.
fn releases(s: &St, out: Name) -> bool {
    matches!(s, St::Drop(n, ..) | St::Row { name: n, .. } if *n == out)
}

/// The name an array may be joined away of: one the row `s` makes empty, or
/// a declared function's answer.
fn maybe(s: &St) -> Option<Name> {
    match s {
        St::Let(out, Rhs::Make(Ctor::Array, vs)) if vs.is_empty() => Some(*out),
        St::Let(
            out,
            Rhs::Call {
                kind: Callee::Fn(_),
                ..
            },
        ) => Some(*out),
        _ => None,
    }
}

/// Joins each pair of `list` in the order of the rows; whether there was one.
/// A row a join leaves in the place of `a` is looked at again, and a join
/// removes an array or adds rows of the `left` ones, so the turns end.
fn in_list(list: &mut Vec<St>, body: &mut Body, left: &mut usize, world: &World) -> bool {
    let (mut a, mut any) = (0, false);
    while a < list.len() {
        if let Some((out, end)) = candidate(list, a, body, world) {
            if let Some(new) = at_row(&list[a..=end], out, body, left, world) {
                // The array's own release goes with it.
                let after = list.split_off(end + 1);
                list.truncate(a);
                list.extend(new);
                list.extend(after.into_iter().filter(|s| !releases(s, out)));
                any = true;
                continue;
            }
        }
        // What a call allocates comes from outside an arena open around it.
        if !matches!(&list[a], St::Block { memory, .. } if *memory != Memory::Around) {
            for l in list[a].lists_mut() {
                any |= in_list(l, body, left, world);
            }
        }
        a += 1;
    }
    any
}

/// [`pair`] for the row `a`. The body of a call stands in its place first, and
/// goes again where the loops stay two.
fn at_row(
    list: &[St],
    out: Name,
    body: &mut Body,
    left: &mut usize,
    world: &World,
) -> Option<Vec<St>> {
    let St::Let(_, call @ Rhs::Call { .. }) = &list[0] else {
        return pair(list, 0, out, body, world);
    };
    let names = body.names.len();
    let new = placed::placed(call, out, body, world).and_then(|(new, made)| {
        let after = left.checked_sub(rows(&new).count())?;
        let whole = [&new, &list[1..]].concat();
        let joined = pair(&whole, made, out, body, world)?;
        *left = after;
        Some(joined)
    });
    if new.is_none() {
        body.names.truncate(names);
    }
    new
}

/// The loop that reads an array: the rows `list[at..=end]`.
struct Reader<'a> {
    at: usize,
    end: usize,
    /// The element's name, and the rows of a turn after it is read.
    x: Name,
    turn: &'a [St],
    /// The names only the walk itself uses.
    walk: [Name; 3],
}

/// `list`, which ends with the reader of `out`, with that array, made at `a`, joined away.
fn pair(list: &[St], a: usize, out: Name, body: &mut Body, world: &World) -> Option<Vec<St>> {
    let r = read_once(list, a, out)?;
    let named = |ss: &[St], n: Name| rows(ss).filter(|(s, _)| names(s, n)).count();
    let between = &list[a + 1..r.at];
    // Each push but the first gets a copy of the turn.
    let pushes = rows(between).filter(|(s, _)| is_push(s, out).is_some());
    let pushes = pushes.count();
    let copied = pushes.saturating_sub(1) * rows(r.turn).count();
    if pushes == 0 || named(between, out) != 2 * pushes || copied > COPIED {
        return None;
    }
    let mut turn = Side::of(r.turn, body);
    // The element is the turn's own once it is pushed.
    turn.outer.remove(&r.x);
    turn.bound.insert(r.x);
    if rows(between).any(|(s, _)| matches!(s, St::Return { .. })) {
        return None;
    }
    // A name the turn reads that is bound between the loops moves before them.
    let (mut first, mut maker) = (Vec::new(), Vec::new());
    for s in between {
        match s {
            St::Let(n, rhs) if turn.outer(*n) && plain(rhs) => first.push(s.clone()),
            _ => maker.push(s.clone()),
        }
    }
    let made = Side::of(&maker, body);
    let apart = turn.outer.iter().all(|n| !made.writes(*n))
        && turn.stores.iter().all(|n| !made.names(*n))
        && first.iter().flat_map(bound).all(|n| !made.names(n));
    let apart = apart && !turn.may_alias(&made, body) && !made.may_alias(&turn, body);
    if !apart || !Rows(&maker, body).apart(Rows(r.turn, body), world) {
        return None;
    }
    let mut new = list[..a].to_vec();
    new.extend(first);
    splice(&mut maker, out, &r, &mut true, body)?;
    new.extend(maker);
    Some(new)
}

/// The reader at `list[at]`: `for x in out`, as the core states it.
fn reader(list: &[St], at: usize, out: Name) -> Option<Reader<'_>> {
    let [St::Let(b, Rhs::Read(Place::Name(o))), St::Let(len, Rhs::Read(Place::Field(of, f))), St::Let(i, Rhs::Val(Val::Lit(Lit::Int(0)))), St::Loop {
        body,
        invariant: None,
        ..
    }] = list.get(at..at + 4)?
    else {
        return None;
    };
    if *o != out || **of != Place::Name(*b) || f != "length" {
        return None;
    }
    let [St::Let(c, Rhs::Prim(Op::Bin(BinOp::Lt), lt, _)), St::If {
        cond, then, els, ..
    }, St::Block { body: turn, .. }] = &body[..]
    else {
        return None;
    };
    let head = lt[..] == [Val::Name(*i), Val::Name(*len)]
        && *cond == Val::Name(*c)
        && then.is_empty()
        && matches!(els[..], [St::Break { .. }]);
    let turn = match &turn[..] {
        [St::Check(_), rest @ ..] => rest,
        all => all,
    };
    let [St::Let(x, Rhs::Read(Place::Elem(base, at_i))), St::Let(t, Rhs::Prim(Op::Bin(BinOp::Add), add, _)), St::Store {
        place: Place::Name(to),
        value,
        ..
    }, turn @ ..] = turn
    else {
        return None;
    };
    let steps = add[..] == [Val::Name(*i), Val::Lit(Lit::Int(1))]
        && to == i
        && *value == Val::Name(*t)
        && **base == Place::Name(*b)
        && *at_i == Val::Name(*i);
    (head && steps).then_some(Reader {
        at,
        end: at + 3,
        x: *x,
        turn,
        walk: [*b, *len, *i],
    })
}

/// The value the row `s` pushes to `out`: a call that answers its first
/// argument with its second at the end, and nothing else.
fn is_push(s: &St, out: Name) -> Option<&Val> {
    let St::Let(
        _,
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
    let [(Arg::Val(Val::Name(to)), _), (Arg::Val(v), _)] = &args[..] else {
        return None;
    };
    let push = matches!(
        vyrn_frontend::prelude::flows(callee),
        [Flow::Extend { from: 0, elem: 1 }]
    );
    (push && *to == out).then_some(v)
}

/// Puts the reader's turn where `list` pushes to `out`: its own rows the
/// `first` time, and a copy after.
fn splice(
    list: &mut Vec<St>,
    out: Name,
    r: &Reader,
    first: &mut bool,
    body: &mut Body,
) -> Option<()> {
    let mut p = 0;
    while p < list.len() {
        if is_push(&list[p], out).is_some() {
            push(list, p, out, r, std::mem::take(first), body)?;
        } else {
            for l in list[p].lists_mut() {
                splice(l, out, r, first, body)?;
            }
        }
        p += 1;
    }
    Some(())
}

/// Puts the reader's turn in place of the push `list[p]` and its store.
fn push(
    list: &mut Vec<St>,
    p: usize,
    out: Name,
    r: &Reader,
    first: bool,
    body: &mut Body,
) -> Option<()> {
    let (St::Let(t, _), Some(v)) = (&list[p], is_push(&list[p], out)) else {
        return None;
    };
    let kept = matches!(list.get(p + 1), Some(St::Store { place: Place::Name(o), value, .. })
        if *o == out && *value == Val::Name(*t));
    if !kept {
        return None;
    }
    let owned = match v {
        Val::Name(n) if body.names[n.index()].releases => Some(*n),
        Val::Name(n) if body.names[n.index()].heap => return None,
        _ => None,
    };
    // A turn that hands its element on owns it, and the array's release left the
    // elements alone. Every other turn borrows it.
    let owned = owned.filter(|_| !body.names[r.x.index()].owns_part);
    let mut turn = vec![St::Let(
        r.x,
        match (v, owned) {
            (_, Some(n)) => Rhs::Read(Place::Name(n)),
            (v, None) => Rhs::Val(v.clone()),
        },
    )];
    turn.extend(r.turn.iter().cloned());
    if !first {
        turn = placed::Fresh::copy(&mut body.names, &turn)?;
    }
    // A `continue` ended the reader's turn, not the maker's: a loop of one turn
    // ends it here.
    if turn.iter_mut().fold(false, |any, s| ends_turn(s) | any) {
        turn.push(St::Break {
            site: NodeId::NONE,
            line: 0,
        });
        turn = vec![St::Loop {
            body: turn,
            site: NodeId::NONE,
            invariant: None,
            lanes: None,
        }];
    }
    // The array released each element; its turn does now.
    turn.extend(owned.map(|n| St::Drop(n, Site::None, 0, None)));
    list.splice(
        p..p + 2,
        [St::Block {
            site: NodeId::NONE,
            body: turn,
            memory: Memory::Around,
        }],
    );
    Some(())
}

/// Turns each `continue` of the turn `s` stands in into a `break`; whether it
/// held one.
fn ends_turn(s: &mut St) -> bool {
    match s {
        St::Continue { site, line } => {
            *s = St::Break {
                site: *site,
                line: *line,
            };
            true
        }
        St::Loop { .. } => false,
        _ => s
            .lists_mut()
            .flatten()
            .fold(false, |any, s| ends_turn(s) | any),
    }
}

/// Whether a turn may leave the reader before its end, by a `break` of the
/// reader or a `return`.
fn leaves(turn: &[St]) -> bool {
    turn.iter().any(|s| match s {
        St::Break { .. } | St::Return { .. } => true,
        St::Loop { body, .. } => rows(body).any(|(s, _)| matches!(s, St::Return { .. })),
        _ => s.lists().any(|l| leaves(l)),
    })
}

/// A right-hand side that may run earlier: it reads names and literals.
fn plain(rhs: &Rhs) -> bool {
    match rhs {
        Rhs::Val(Val::Lit(_)) => true,
        Rhs::Make(Ctor::Array, vs) => vs.is_empty(),
        _ => false,
    }
}

/// Every name the row `s` itself uses, the one it stores into included.
fn each(s: &St, f: &mut dyn FnMut(Name)) {
    s.operands(&mut |v, _| {
        if let Val::Name(n) = v {
            f(*n)
        }
    });
    if let St::Store { place, .. } = s {
        place.root().into_iter().for_each(f);
    }
}

fn names(s: &St, n: Name) -> bool {
    let mut hit = false;
    each(s, &mut |m| hit |= m == n);
    hit
}

fn bound(s: &St) -> Option<Name> {
    match s {
        St::Let(n, _) => Some(*n),
        _ => None,
    }
}

/// The names one of the two loops uses.
struct Side {
    /// Bound by its own rows.
    bound: HashSet<Name>,
    /// Bound outside, and named by a row.
    outer: HashSet<Name>,
    /// Of those, the ones a row may change: a store, a release, and a value
    /// handed on or lent to be written.
    stores: HashSet<Name>,
}

impl Side {
    fn of(ss: &[St], body: &Body) -> Side {
        let mut bound = HashSet::new();
        let mut all = HashSet::new();
        let mut stores = HashSet::new();
        for (s, _) in rows(ss) {
            bound.extend(self::bound(s));
            if let St::Switch { arms, .. } = s {
                bound.extend(arms.iter().flat_map(|a| a.binds.iter().copied()));
            }
            each(s, &mut |n| _ = all.insert(n));
            match s {
                St::Store { place, .. } => stores.extend(place.root()),
                St::Drop(n, ..) | St::Row { name: n, .. } => _ = stores.insert(*n),
                St::Let(_, rhs) | St::Do { rhs, .. } => stores.extend(changed(rhs, body)),
                _ => {}
            }
        }
        // A borrow reads through what it was bound to, which `all` holds too.
        let outer: HashSet<Name> = all.difference(&bound).copied().collect();
        stores.retain(|n| outer.contains(n));
        Side {
            bound,
            outer,
            stores,
        }
    }

    /// Whether a borrow this side reads through may be of a value the other changes. A
    /// parameter is of nothing the frame owns.
    fn may_alias(&self, o: &Side, body: &Body) -> bool {
        let info = |n: &Name| &body.names[n.index()];
        let lent = |n: &&Name| info(n).borrow && !body.params.contains(n);
        self.outer.iter().any(|n| lent(&n)) && o.stores.iter().any(|n| info(n).heap)
    }

    fn outer(&self, n: Name) -> bool {
        self.outer.contains(&n)
    }

    fn names(&self, n: Name) -> bool {
        self.outer.contains(&n) || self.bound.contains(&n)
    }

    fn writes(&self, n: Name) -> bool {
        self.stores.contains(&n) || self.bound.contains(&n)
    }
}

/// The names the right-hand side `rhs` may change: every one it does not only
/// read.
fn changed(rhs: &Rhs, body: &Body) -> Vec<Name> {
    use vyrn_frontend::ast::Capability;
    match rhs {
        Rhs::Take(p) => p.root().into_iter().collect(),
        Rhs::Call { args, .. } => (args.iter())
            .filter(|(_, c)| *c != Capability::Read)
            .filter_map(|(a, _)| a.root())
            .collect(),
        Rhs::Val(Val::Name(n)) if body.names[n.index()].heap => vec![*n],
        Rhs::Make(_, vs) => vs
            .iter()
            .filter_map(|v| match v {
                Val::Name(n) => Some(*n),
                Val::Lit(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The rows of one side, and the body they are of.
#[derive(Clone, Copy)]
struct Rows<'a>(&'a [St], &'a Body);

impl Rows<'_> {
    /// Whether the turns of the two sides may run in another order ([`Does::with`]).
    fn apart(self, o: Rows, world: &World) -> bool {
        let does = |r: Rows| Does::of(r.0, r.1, world);
        let (mut a, mut b) = (does(self), does(o));
        // An effect set names no check, so each body called is read for one, but only
        // where the answer counts.
        if a.with(b) {
            a.traps |= b.tells() && self.calls_trap(world);
            b.traps |= a.tells() && o.calls_trap(world);
        }
        a.with(b)
    }

    fn calls_trap(self, world: &World) -> bool {
        rows(self.0).any(|(s, _)| match s {
            St::Let(_, rhs) | St::Do { rhs, .. } => crate::verdict::call_traps(world, self.1, rhs),
            _ => false,
        })
    }
}

/// What the rows of one side do that another side could see.
#[derive(Clone, Copy)]
struct Does {
    /// An effect outside the frame, or a call whose effects are not known.
    outward: bool,
    waits: bool,
    traps: bool,
    unbounded: bool,
}

impl Does {
    fn of(ss: &[St], body: &Body, world: &World) -> Does {
        let mut d = Does {
            outward: false,
            waits: false,
            traps: false,
            unbounded: false,
        };
        for (s, _) in rows(ss) {
            match s {
                St::Trap => d.traps = true,
                St::Check(c) => d.traps |= c.runs(),
                St::Loop { .. } => d.unbounded |= crate::verdict::open_loop(s, body).is_some(),
                St::Store { place, .. } => d.outward |= place.global().is_some(),
                St::Drop(n, ..) | St::Row { name: n, .. } => {
                    d.outward |= !body.names[n.index()].runs.is_empty()
                }
                St::Let(_, rhs) | St::Do { rhs, .. } => d.call(rhs, world),
                _ => {}
            }
        }
        d
    }

    fn call(&mut self, rhs: &Rhs, world: &World) {
        if let Rhs::Prim(..) = rhs {
            self.traps |= crate::verdict::backtracks(rhs);
        }
        if !matches!(rhs, Rhs::Call { .. }) {
            self.outward |= matches!(rhs, Rhs::Read(p) | Rhs::Take(p) if p.global().is_some());
            return;
        }
        self.waits |= matches!(
            rhs,
            Rhs::Call {
                awaits: Some(_),
                ..
            } | Rhs::Call {
                kind: Callee::Fork(_),
                ..
            }
        );
        let Some(e) = world.call_effects(rhs) else {
            self.outward = true;
            return;
        };
        self.waits |= e.has(Effect::Waits);
        self.traps |= e.has(Effect::Trap);
        self.unbounded |= e.has(Effect::Unbounded);
        let seen = [Effect::Alloc, Effect::Trap, Effect::Unbounded];
        let seen = seen
            .into_iter()
            .map(Effects::of)
            .fold(Effects::PURE, Effects::join);
        self.outward |= !e.minus(seen).is_pure();
    }

    /// Whether what a call of the other side fails with can be told apart: this side
    /// shows something, or may not end.
    fn tells(self) -> bool {
        self.outward || self.unbounded
    }

    /// Whether the turns of the two sides may run in another order. One side may
    /// have outward effects where the other always ends and has none, so each
    /// line is printed in its order. A run that trapped still traps, though the
    /// trap it meets first may be the other side's, and one that ended ends.
    fn with(self, o: Does) -> bool {
        let shows = |a: Does, b: Does| a.outward && (b.outward || b.traps || b.unbounded);
        let hides = |a: Does, b: Does| a.traps && b.unbounded;
        let apart = |a, b| !shows(a, b) && !hides(a, b);
        !self.waits && !o.waits && apart(self, o) && apart(o, self)
    }
}
