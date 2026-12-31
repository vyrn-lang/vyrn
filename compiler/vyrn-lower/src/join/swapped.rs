//! Puts the cheaper side of a proved theorem in the place of the other.
//!
//! [`rules`] compares the two sides of each theorem once, by what their bodies count:
//! loops, arrays and calls of a given function, each by how many loops it stands in. A side
//! replaces the other only where no count is higher and it has fewer loops or arrays, so
//! replacing always ends: a side never holds the other, itself or in what it calls. Nothing
//! is timed.
//!
//! [`swapped`] finds the rows of the dearer side in a decided body. They go only if both
//! sides do nothing but allocate, with the functions this place gives them, and no row
//! between them changes what they read.

use std::collections::{BTreeMap, HashMap};

use vyrn_frontend::ast::{Capability, FnId, Type};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Ctor, Name, Place, Rhs, St, Target, Val};
use vyrn_frontend::effects::{Effect, Effects};

use super::{each, placed, releases_once, Side};
use crate::World;

/// The most theorems used in one body.
const STEPS: usize = 64;

/// The most rows read to count what one side does.
const READ: usize = 20_000;

/// For the function a side ends with a call of, the sides that a cheaper one replaces.
pub(crate) type Rules = HashMap<FnId, Vec<Rule>>;

pub(crate) struct Rule {
    /// The theorem, by its place in [`World::swaps`].
    pub(crate) swap: usize,
    old: FnId,
    new: FnId,
    cost: Cost,
    /// How many loops and arrays fewer the new side has.
    fewer: [usize; 2],
}

/// How often a side does each thing, deepest loops first.
type Cost = BTreeMap<(std::cmp::Reverse<usize>, Kind), usize>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Loop,
    Array,
    Call,
}

/// Whether `a` counts no more than `b` of anything, and fewer loops or arrays. A place
/// that gives a side a lambda drops the calls of it, so calls alone order no two sides.
fn cheaper(a: &Cost, b: &Cost) -> bool {
    let of = |c: &Cost, k| c.get(k).copied().unwrap_or(0);
    a.iter().all(|(k, n)| *n <= of(b, k))
        && (b.iter()).any(|(k, n)| k.1 != Kind::Call && *n > of(a, k))
}

/// The rules the proved theorems of `world` give.
pub(crate) fn rules(world: &World) -> Rules {
    let mut out = Rules::new();
    for (i, s) in world
        .swaps
        .iter()
        .enumerate()
        .filter(|(i, _)| world.proved_swap(*i))
    {
        for sides in pairs(world, s.sides) {
            let Some((old, new, cost, fewer)) = ordered(world, sides) else {
                continue;
            };
            let head = (world.body_at(old)).and_then(|b| Pattern::of(b)?.head(world));
            if let Some(head) = head {
                let rule = Rule {
                    swap: i,
                    old,
                    new,
                    cost,
                    fewer,
                };
                out.entry(head).or_default().push(rule);
            }
        }
    }
    // The cheapest first, then by the source, so the choice is the same in every build.
    for rs in out.values_mut() {
        let at = |r: &Rule| {
            let s = &world.swaps[r.swap];
            (s.module.clone(), s.line)
        };
        rs.sort_by(|a, b| dearest(&a.cost, &b.cost).then_with(|| at(a).cmp(&at(b))));
    }
    out
}

/// Orders two costs by their deepest difference.
fn dearest(a: &Cost, b: &Cost) -> std::cmp::Ordering {
    let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let of = |c: &Cost, k| c.get(k).copied().unwrap_or(0);
    (keys.into_iter())
        .map(|k| of(a, k).cmp(&of(b, k)))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// The two sides at each list of type arguments the program has both at.
fn pairs(world: &World, sides: [FnId; 2]) -> Vec<[FnId; 2]> {
    let [left, right] = sides.map(|s| world.summaries().instances(s));
    if left.is_empty() && right.is_empty() {
        return vec![sides];
    }
    (left.iter())
        .filter_map(|(args, l)| {
            let (_, r) = right.iter().find(|(of, _)| of == args)?;
            Some([*l, *r])
        })
        .collect()
}

/// The side to replace, the one that replaces it and what that one costs, if one is
/// cheaper and neither does more than allocate.
fn ordered(world: &World, [left, right]: [FnId; 2]) -> Option<(FnId, FnId, Cost, [usize; 2])> {
    let count = |f: FnId| {
        let body = world.body_at(f)?;
        let given = (body.params.iter())
            .filter(|p| matches!(body.names[p.index()].ty, Type::Fn(..)))
            .map(|p| (*p, Given::Any))
            .collect();
        Tally::of(world, body, &given).ok()
    };
    let (l, r) = (count(left), count(right));

    let (l, r) = (l?, r?);
    if cheaper(&r, &l) {
        Some((left, right, r.clone(), fewer(&l, &r)))
    } else if cheaper(&l, &r) {
        Some((right, left, l.clone(), fewer(&r, &l)))
    } else {
        None
    }
}

/// Whether the call `rhs` reads a value that owns memory.
fn heap(rhs: &Rhs, body: &Body) -> bool {
    let of = |a: &Arg| a.root().is_none_or(|n| body.names[n.index()].heap);
    matches!(rhs, Rhs::Call { args, .. } if args.iter().any(|(a, _)| of(a)))
}

/// How many loops and arrays fewer than `old` the side `new` has.
fn fewer(old: &Cost, new: &Cost) -> [usize; 2] {
    let of = |c: &Cost, kind| -> usize {
        (c.iter().filter(|(k, _)| k.1 == kind))
            .map(|(_, n)| n)
            .sum()
    };
    [Kind::Loop, Kind::Array].map(|k| of(old, k) - of(new, k))
}

/// What a function parameter is bound to.
#[derive(Clone)]
enum Given {
    /// Any function, which only allocates.
    Any,
    Target(Target),
    /// A lambda of a body, with what the functions it captures are.
    Lambda(String, Vec<(String, Given)>),
}

type Env = HashMap<Name, Given>;

/// What keeps a side from being replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// It prints, writes or reads what is not its own.
    Shows,
    Fails,
    Endless,
    /// A call whose body is not known, or a function that calls itself.
    Unknown,
}

/// What the build did with a theorem at one call of a body.
pub(crate) struct Use {
    /// The theorem, by its place in [`World::swaps`].
    pub(crate) swap: usize,
    pub(crate) line: usize,
    /// How many loops and arrays fewer the body has, or why the code stays.
    pub(crate) did: Result<[usize; 2], Stop>,
}

/// Counts what a body and every body it calls do. It ends without an answer at anything
/// but an allocation that another part of the program could see.
struct Tally<'w> {
    world: &'w World,
    cost: Cost,
    open: Vec<FnId>,
    left: usize,
}

impl<'w> Tally<'w> {
    fn of(world: &'w World, body: &Body, env: &Env) -> Result<Cost, Stop> {
        let mut t = Tally {
            world,
            cost: Cost::new(),
            open: body.id.into_iter().collect(),
            left: READ,
        };
        t.rows(&body.stmts, body, env, 0)?;
        Ok(t.cost)
    }

    fn add(&mut self, kind: Kind, depth: usize) {
        *self
            .cost
            .entry((std::cmp::Reverse(depth), kind))
            .or_default() += 1;
    }

    fn rows(&mut self, ss: &[St], body: &Body, env: &Env, depth: usize) -> Result<(), Stop> {
        for s in ss {
            self.left = self.left.checked_sub(1).ok_or(Stop::Unknown)?;
            match s {
                St::Trap => return Err(Stop::Fails),
                St::Check(c) if c.runs() => return Err(Stop::Fails),
                St::Store { place, .. } if place.global().is_some() => return Err(Stop::Shows),
                St::Drop(n, ..) | St::Row { name: n, .. }
                    if !body.names[n.index()].runs.is_empty() =>
                {
                    return Err(Stop::Shows)
                }
                St::Loop { .. } if crate::verdict::open_loop(s, body).is_some() => {
                    return Err(Stop::Endless)
                }
                St::Let(_, rhs) | St::Do { rhs, .. } => self.rhs(rhs, body, env, depth)?,
                _ => {}
            }
            let deeper = matches!(s, St::Loop { .. });
            if deeper {
                self.add(Kind::Loop, depth);
            }
            for l in s.lists() {
                self.rows(l, body, env, depth + usize::from(deeper))?;
            }
        }
        Ok(())
    }

    fn rhs(&mut self, rhs: &Rhs, body: &Body, env: &Env, depth: usize) -> Result<(), Stop> {
        let (kind, targets) = match rhs {
            Rhs::Read(p) | Rhs::Take(p) => return p.global().map_or(Ok(()), |_| Err(Stop::Shows)),
            Rhs::Prim(..) if crate::verdict::backtracks(rhs) => return Err(Stop::Fails),
            Rhs::Prim(..) => return Ok(()),
            Rhs::Make(Ctor::Closure(_), _) => return Err(Stop::Unknown),
            Rhs::Make(ctor, _) => {
                if matches!(ctor, Ctor::Array) {
                    self.add(Kind::Array, depth);
                }
                return Ok(());
            }
            Rhs::Val(_) => return Ok(()),
            Rhs::Call {
                awaits: Some(_), ..
            } => return Err(Stop::Shows),
            Rhs::Call { kind, targets, .. } => (kind, targets),
        };
        match kind {
            Callee::Value(n) => {
                let to = env.get(n).ok_or(Stop::Unknown)?;
                // What a lambda calls is counted in its body.
                if !matches!(to, Given::Lambda(..)) {
                    self.add(Kind::Call, depth);
                }
                return self.given(to, depth);
            }
            Callee::Fn(_) if !crate::verdict::unstated(self.world, self.types(), body, rhs) => {
                let id = (self.world.summaries().runs(rhs)).ok_or(Stop::Unknown)?;
                if let Some(of) = self.world.body_at(id) {
                    let inner = bound(of, targets, body, env).ok_or(Stop::Unknown)?;
                    return self.body(id, of, &inner, depth);
                }
            }
            Callee::Bound | Callee::Fork(_) | Callee::Method | Callee::Projection => {
                return Err(Stop::Unknown)
            }
            _ => {}
        }
        if rhs.copies(&body.names).is_some() && heap(rhs, body) {
            self.add(Kind::Array, depth);
        }
        let does = self.world.call_effects(rhs).ok_or(Stop::Unknown)?;
        if crate::verdict::call_traps(self.world, body, rhs) {
            Err(Stop::Fails)
        } else if does.has(Effect::Unbounded) {
            Err(Stop::Endless)
        } else if !does.minus(Effects::of(Effect::Alloc)).is_pure() {
            Err(Stop::Shows)
        } else {
            Ok(())
        }
    }

    fn types(&self) -> &'w HashMap<String, vyrn_frontend::ast::TypeDecl> {
        self.world.ownership.proto.types()
    }

    fn body(&mut self, id: FnId, of: &Body, env: &Env, depth: usize) -> Result<(), Stop> {
        // A function that calls itself has no count.
        if self.open.contains(&id) {
            return Err(Stop::Unknown);
        }
        self.open.push(id);
        self.rows(&of.stmts, of, env, depth)?;
        self.open.pop();
        Ok(())
    }

    fn given(&mut self, g: &Given, depth: usize) -> Result<(), Stop> {
        let (name, fns) = match g {
            Given::Any => return Ok(()),
            Given::Target(Target::Fn(name)) => (name, &[][..]),
            Given::Lambda(name, fns) => (name, &fns[..]),
            Given::Target(_) => return Err(Stop::Unknown),
        };
        let id = self.world.fn_id(name).ok_or(Stop::Unknown)?;
        let of = self.world.body_at(id).ok_or(Stop::Unknown)?;
        let mut env = Env::new();
        for p in &of.params {
            let i = &of.names[p.index()];
            if let Some((_, g)) = fns.iter().find(|(n, _)| *n == i.source) {
                env.insert(*p, g.clone());
            }
        }
        self.body(id, of, &env, depth)
    }
}

/// What the function parameters of `of` are at a call that binds them to `targets` in
/// `body`, whose own are `env`.
fn bound(of: &Body, targets: &[Target], body: &Body, env: &Env) -> Option<Env> {
    let takes = |p: &&Name| matches!(of.names[p.index()].ty, Type::Fn(..));
    let takes: Vec<Name> = of.params.iter().filter(takes).copied().collect();
    if takes.len() != targets.len() {
        return None;
    }
    (takes.into_iter().zip(targets))
        .map(|(p, t)| Some((p, given(t, body, env)?)))
        .collect()
}

fn given(t: &Target, body: &Body, env: &Env) -> Option<Given> {
    match t {
        Target::Param(n, _) => env.get(n).cloned(),
        Target::Fn(_) => Some(Given::Target(t.clone())),
        Target::Lambda(key, caps, _, fns) => {
            let captured = |(name, ty): &(String, Type)| {
                if !matches!(ty, Type::Fn(..)) && !fns.iter().any(|(n, _)| n == name) {
                    return Some(None);
                }
                let known = fns.iter().find(|(n, _)| n == name);
                let g = match known {
                    Some((_, t)) => given(t, body, env)?,
                    // A name spelled once is the parameter the lambda captured.
                    None => {
                        let mut of =
                            (0..body.names.len()).filter(|i| body.names[*i].source == *name);
                        let (n, None) = (of.next()?, of.next()) else {
                            return None;
                        };
                        env.get(&Name(n as u32))?.clone()
                    }
                };
                Some(Some((name.clone(), g)))
            };
            let mut held = caps.iter().map(captured).collect::<Option<Vec<_>>>()?;
            // One with no captures of its own stands in the lambda's list alone.
            for (n, t) in fns {
                if !held.iter().flatten().any(|(of, _)| of == n) {
                    held.push(Some((n.clone(), given(t, body, env)?)));
                }
            }
            Some(Given::Lambda(
                key.clone(),
                held.into_iter().flatten().collect(),
            ))
        }
        Target::Value(_) => None,
    }
}

/// The rows of one side, each value by the name it is bound to.
struct Pattern<'a> {
    body: &'a Body,
    lets: HashMap<Name, &'a Rhs>,
    out: Name,
}

impl<'a> Pattern<'a> {
    /// `None` for a side with a branch or a loop of its own.
    fn of(body: &'a Body) -> Option<Self> {
        let mut lets = HashMap::new();
        let (last, list) = placed::whole(body).split_last()?;
        for s in list {
            match s {
                St::Let(n, rhs) => _ = lets.insert(*n, rhs),
                St::Drop(..) | St::Row { .. } => {}
                St::Check(c) if !c.runs() => {}
                _ => return None,
            }
        }
        match last {
            St::Return {
                value: Some(Val::Name(out)),
                ..
            } => Some(Pattern {
                body,
                lets,
                out: *out,
            }),
            _ => None,
        }
    }

    fn head(&self, world: &World) -> Option<FnId> {
        match self.lets.get(&self.out)? {
            rhs @ Rhs::Call {
                kind: Callee::Fn(_),
                ..
            } => world.summaries().runs(rhs),
            _ => None,
        }
    }
}

/// Where the rows of a side stand in a list, and what its parameters are there.
#[derive(Default, Debug)]
struct Found {
    /// The rows but the last, which the other side needs no more.
    at: Vec<usize>,
    /// What they bind.
    inner: Vec<Name>,
    args: HashMap<Name, Arg>,
    fns: HashMap<Name, (Target, Vec<(Arg, Capability)>)>,
}

struct Match<'a> {
    world: &'a World,
    of: &'a Pattern<'a>,
    list: &'a [St],
}

impl Match<'_> {
    fn rhs(&self, want: &Rhs, have: &Rhs, before: usize, f: &mut Found) -> Option<()> {
        match (want, have) {
            (
                Rhs::Call {
                    callee: wc,
                    kind: wk,
                    args: wa,
                    targets: wt,
                    solved: ws,
                    awaits: None,
                    write_back: false,
                    ..
                },
                Rhs::Call {
                    callee: hc,
                    kind: hk,
                    args: ha,
                    targets: ht,
                    solved: hs,
                    awaits: None,
                    write_back: false,
                    ..
                },
            ) => {
                let same = match (wk, hk) {
                    (Callee::Fn(_), Callee::Fn(_)) => {
                        let runs = |r| self.world.summaries().runs(r);
                        runs(want).is_some() && runs(want) == runs(have)
                    }
                    (Callee::Builtin, Callee::Builtin) => wc == hc && ws == hs,
                    _ => false,
                };
                let reads = |a: &[(Arg, Capability)]| a.iter().all(|(_, c)| *c == Capability::Read);
                let split = |a: &[(Arg, Capability)], ts: &[Target]| {
                    a.len()
                        .checked_sub(ts.iter().map(crate::core::forwards).sum())
                };
                let (wn, hn) = (split(wa, wt)?, split(ha, ht)?);
                if !same || !reads(wa) || !reads(ha) || wt.len() != ht.len() || wn != hn {
                    return None;
                }
                for ((w, _), (h, _)) in wa[..wn].iter().zip(&ha[..hn]) {
                    self.arg(w, h, before, f)?;
                }
                let mut given = &ha[hn..];
                for (w, h) in wt.iter().zip(ht) {
                    let (own, rest) = given.split_at(crate::core::forwards(h));
                    given = rest;
                    match (w, h) {
                        (_, Target::Param(..) | Target::Value(_)) => return None,
                        (Target::Param(n, _), _) => {
                            let to = (h.clone(), own.to_vec());
                            let was = f.fns.entry(*n).or_insert_with(|| to.clone());
                            if was.0 != to.0 || !alike(&was.1, &to.1) {
                                return None;
                            }
                        }
                        (Target::Fn(w), Target::Fn(h)) if w == h => {}
                        _ => return None,
                    }
                }
                Some(())
            }
            (Rhs::Prim(wo, wv, wt), Rhs::Prim(ho, hv, ht))
                if wo == ho && wt == ht && wv.len() == hv.len() =>
            {
                for (w, h) in wv.iter().zip(hv) {
                    self.arg(&Arg::Val(w.clone()), &Arg::Val(h.clone()), before, f)?;
                }
                Some(())
            }
            (Rhs::Read(w), Rhs::Read(h)) => self.place(w, h, before, f),
            _ => None,
        }
    }

    fn place(&self, w: &Place, h: &Place, before: usize, f: &mut Found) -> Option<()> {
        match (w, h) {
            (Place::Field(w, a), Place::Field(h, b)) if a == b => self.place(w, h, before, f),
            (Place::Name(_), Place::Name(_)) => {
                self.arg(&Arg::Place(w.clone()), &Arg::Place(h.clone()), before, f)
            }
            _ => None,
        }
    }

    fn arg(&self, want: &Arg, have: &Arg, before: usize, f: &mut Found) -> Option<()> {
        let Some(w) = plain(want) else {
            return (want == have).then_some(());
        };
        if self.of.body.params.contains(&w) {
            let was = f.args.entry(w).or_insert_with(|| have.clone());
            return same(was, have).then_some(());
        }
        let want = self.of.lets.get(&w)?;
        let h = plain(have)?;
        let made = |s: &St| matches!(s, St::Let(n, _) if *n == h);
        let at = (0..before).rev().find(|i| made(&self.list[*i]))?;
        let St::Let(_, rhs) = &self.list[at] else {
            return None;
        };
        self.rhs(want, rhs, at, f)?;
        if !f.at.contains(&at) {
            f.at.push(at);
            f.inner.push(h);
        }
        Some(())
    }
}

/// The whole name `a` is, if it is one.
fn plain(a: &Arg) -> Option<Name> {
    match a {
        Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) => Some(*n),
        _ => None,
    }
}

fn same(a: &Arg, b: &Arg) -> bool {
    a == b || plain(a).is_some() && plain(a) == plain(b)
}

fn alike(a: &[(Arg, Capability)], b: &[(Arg, Capability)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((a, _), (b, _))| same(a, b))
}

/// `body` with the cheaper side of each theorem that fits; `None` where none does.
pub(super) fn swapped(body: &Body, world: &World) -> Option<Body> {
    swapped_with(body, world, &mut Vec::new())
}

/// What the build does in `body` with the proved theorems that fit it.
pub(crate) fn uses(body: &Body, world: &World) -> Vec<Use> {
    let mut log = Vec::new();
    if swapped_with(body, world, &mut log).is_none() {
        log.retain(|u| u.did.is_err());
    }
    log
}

fn swapped_with(body: &Body, world: &World, log: &mut Vec<Use>) -> Option<Body> {
    if world.swaps.is_empty() || world.rules().is_empty() {
        return None;
    }
    let mut new = body.clone();
    let mut stmts = std::mem::take(&mut new.stmts);
    let mut steps = STEPS;
    in_list(&mut stmts, &mut new, &mut steps, world, log);
    new.stmts = stmts;

    (steps < STEPS && releases_once(&new, world)).then_some(new)
}

fn in_list(
    list: &mut Vec<St>,
    body: &mut Body,
    steps: &mut usize,
    world: &World,
    log: &mut Vec<Use>,
) {
    let mut i = 0;
    while i < list.len() {
        while *steps > 0 {
            let Some((from, rows, moved)) = step(list, i, body, world, log) else {
                break;
            };
            *steps -= 1;
            let gone = from.at.iter().filter(|k| **k < i).count();
            let n = rows.len();
            let end = moved.len();
            list.splice(i..=i, rows.into_iter().chain(moved));
            let mut k = 0;
            list.retain(|_| {
                k += 1;
                !from.at.contains(&(k - 1))
            });
            drop_all(list, &from.inner);
            i = (i - gone + n)
                .saturating_sub(1)
                .min(list.len().saturating_sub(1 + end));
        }
        for l in list[i].lists_mut() {
            in_list(l, body, steps, world, log);
        }
        i += 1;
    }
}

/// Leaves out every release of `names`, which nothing makes any more.
fn drop_all(list: &mut Vec<St>, names: &[Name]) {
    list.retain(|s| !matches!(s, St::Drop(n, ..) | St::Row { name: n, .. } if names.contains(n)));
    for s in list {
        for l in s.lists_mut() {
            drop_all(l, names);
        }
    }
}

/// The rows that replace `list[i]` where it ends the dearer side of a theorem, and the
/// releases of what they read that stood before it. The rows of the found side to leave
/// out are among them.
fn step(
    list: &[St],
    i: usize,
    body: &mut Body,
    world: &World,
    log: &mut Vec<Use>,
) -> Option<(Found, Vec<St>, Vec<St>)> {
    let St::Let(to, rhs @ Rhs::Call { .. }) = &list[i] else {
        return None;
    };
    let head = world.summaries().runs(rhs)?;
    for rule in world.rules().get(&head)? {
        let (old, new) = (world.body_at(rule.old)?, world.body_at(rule.new)?);
        let Some(of) = Pattern::of(old) else { continue };
        let m = Match {
            world,
            of: &of,
            list,
        };
        let mut f = Found::default();

        if m.rhs(of.lets[&of.out], rhs, i, &mut f).is_none() {
            continue;
        }
        let Some(moved) = still(list, i, &f, body) else {
            continue;
        };
        let (swap, line) = (rule.swap, body.names[to.index()].line);
        let mut say = |did| log.push(Use { swap, line, did });
        if let Err(stop) = quiet(&f, [old, new], body, world) {
            say(Err(stop));
            continue;
        }
        let Some(rows) = put(&f, *to, old, new, body) else {
            continue;
        };
        say(Ok(rule.fewer));
        f.at.extend(moved.iter().copied());
        let moved = moved.iter().map(|k| list[*k].clone()).collect();
        return Some((f, rows, moved));
    }
    None
}

/// The releases among the rows of the found side that have to wait for its end, if nothing
/// else reads what its rows bind and no row between them changes what they read.
fn still(list: &[St], i: usize, f: &Found, body: &Body) -> Option<Vec<usize>> {
    let release = |s: &St| matches!(s, St::Drop(..) | St::Row { .. });
    for n in &f.inner {
        let mut uses = 0;
        for (s, _) in rows(list).filter(|(s, _)| !release(s)) {
            each(s, &mut |m| uses += usize::from(m == *n));
        }
        // The row that binds it names it too.
        if uses != 2 {
            return None;
        }
    }
    let given = f
        .fns
        .values()
        .flat_map(|(_, args)| args.iter().map(|(a, _)| a));
    let read: Vec<Name> = f.args.values().chain(given).filter_map(Arg::root).collect();
    let lent = |n: &Name| body.names[n.index()].borrow && !body.params.contains(n);
    let from = f.at.iter().min().copied().unwrap_or(i);
    let mut wait = Vec::new();
    for k in (from..i).filter(|k| !f.at.contains(k)) {
        if let St::Drop(n, ..) = &list[k] {
            if f.inner.contains(n) {
                continue;
            }
            // What a borrow is of is released after what reads the borrow.
            if read.contains(n) || read.iter().any(lent) {
                wait.push(k);
            }
            continue;
        }
        let side = Side::of(std::slice::from_ref(&list[k]), body);
        let heap = side.stores.iter().any(|n| body.names[n.index()].heap);
        if read.iter().any(|n| side.stores.contains(n)) || heap && read.iter().any(lent) {
            return None;
        }
    }
    Some(wait)
}

/// Whether both sides do no more than allocate with the functions `f` found.
fn quiet(f: &Found, sides: [&Body; 2], body: &Body, world: &World) -> Result<(), Stop> {
    for side in sides {
        let mut env = Env::new();
        for (p, q) in sides[0].params.iter().zip(&side.params) {
            if let Some((t, _)) = f.fns.get(p) {
                let to = given(t, body, &Env::new()).ok_or(Stop::Unknown)?;
                env.insert(*q, to);
            }
        }
        Tally::of(world, side, &env)?;
    }
    Ok(())
}

/// The rows of `new` with the parameters `f` found.
fn put(f: &Found, to: Name, old: &Body, new: &Body, body: &mut Body) -> Option<Vec<St>> {
    let mut targets = Vec::new();
    let mut args = Vec::new();
    for (p, q) in old.params.iter().zip(&new.params) {
        match (f.fns.get(p), f.args.get(p)) {
            (Some((t, own)), _) => {
                targets.push((*q, t.clone()));
                args.extend(own.iter().cloned());
            }
            (None, Some(a)) => args.push((a.clone(), Capability::Read)),
            // The dearer side does not name it, so nothing says what it is here.
            (None, None) => return None,
        }
    }
    Some(placed::side(new, &targets, args, to, body)?.rows)
}
