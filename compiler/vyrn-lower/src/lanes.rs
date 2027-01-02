//! The rules of a loop over a value that implements `Lanes`, whose turns may run at once.
//!
//! Such a loop means what it does run in order. It may run in any order where no turn touches
//! what another writes, so [`refused`] lets a turn write only elements of arrays from outside
//! the loop, and [`Windows`] gives each such array a window per turn: with the turn's number
//! `i`, the elements from `c * i + d` up to `c * i + d + c`. The windows of two turns share no
//! element. A proof row before each access of a written array states that it is in its turn's
//! window ([`Raises::Lane`]), and the typed judgment refuses a program that keeps one. Turns
//! may also share a [`Total`].

use std::cell::RefCell;
use std::collections::BTreeSet;
use vyrn_frontend::hash::QuickMap;

use crate::fixpoint::closure;
use crate::totals::{totals, Total};
use crate::World;
use vyrn_frontend::ast::{BinOp, Capability, FnId, Type};
use vyrn_frontend::core::check::{Atom, Check, Guard, Operand, Raises, Side, Verdict};
use vyrn_frontend::core::{
    rows, Arg, Body, Lanes, Lit, Name, NameInfo, Old, Op, Place, Rhs, Said, St, Use, Val,
};
use vyrn_frontend::prelude::{Away, Spec, LENGTH};
use vyrn_frontend::rule;
use vyrn_frontend::types;

/// A name and the fields from it to an array.
pub type Path = (Name, Vec<String>);

/// The windows of the arrays one loop writes.
pub struct Windows<'a> {
    turn: Name,
    /// What each name of a turn is bound to, where no row writes it later.
    lets: QuickMap<Name, Rhs>,
    /// The names a turn binds.
    inner: BTreeSet<Name>,
    /// The names a turn writes or binds.
    changes: BTreeSet<Name>,
    of: Vec<Window>,
    /// The arrays whose elements are totals. A turn may have the ones it updates to itself, which
    /// a proof then says ([`Raises::Near`]).
    totals: Vec<Total>,
    /// The arrays whose elements a turn stores with no proof that they are its own
    /// ([`Spec::Claims`]).
    claimed: Vec<Path>,
    /// The place each name reads: an access through a borrow is one of the place.
    reads: &'a Reads,
}

/// The elements of one array a turn has to itself: `each` of them, from `each` times the
/// turn's number plus `from`.
struct Window {
    array: Path,
    each: Each,
    from: Vec<(i64, Val)>,
}

/// How many elements a turn has: a number, or a number times a value every turn shares, as
/// the row of `w` elements of `out[y * w + x]`.
#[derive(Clone, PartialEq)]
enum Each {
    Num(i64),
    Of(i64, Place),
}

/// The most elements a turn's `Each::Of` may have. A loop has as many turns at most, so the
/// product of the two does not wrap.
const WIDEST: i64 = 1 << 31;

/// The place each name of a frame reads.
pub type Reads = QuickMap<Name, Place>;

/// The windows of a loop, and those of the `Lanes` loops around it.
pub struct Nest<'a> {
    pub windows: Windows<'a>,
    pub outer: Option<&'a Nest<'a>>,
}

impl<'a> Nest<'a> {
    /// The windows of each loop, the innermost first.
    pub fn each(&'a self) -> impl Iterator<Item = &'a Windows<'a>> {
        std::iter::successors(Some(self), |n| n.outer).map(|n| &n.windows)
    }
}

/// The place each name of `b` reads. A name of a value with heap is a borrow of it, as a
/// copy of one is a call.
pub fn reads(b: &Body) -> Reads {
    reads_of(&b.names, &b.stmts)
}

/// [`reads`] of some rows. A second name for a borrow reads the first.
pub(crate) fn reads_of(names: &[NameInfo], ss: &[St]) -> Reads {
    rows(ss)
        .filter_map(|(s, _)| match s {
            St::Let(n, Rhs::Read(p)) => Some((*n, p.clone())),
            St::Let(n, Rhs::Val(Val::Name(m))) if names[n.index()].borrow => {
                Some((*n, Place::Name(*m)))
            }
            St::Let(n, rhs) => Some((*n, asks_element(rhs)?)),
            _ => None,
        })
        .collect()
}

/// The element that a call of `at` reads. An editor's program keeps the call where a build puts
/// the body of a type's own `at` in its place.
fn asks_element(rhs: &Rhs) -> Option<Place> {
    let Rhs::Call { callee, args, .. } = rhs else {
        return None;
    };
    match &args[..] {
        [(Arg::Val(Val::Name(of)), _), (Arg::Val(i), _)]
            if callee == vyrn_frontend::project::AT =>
        {
            Some(Place::Elem(Box::new(Place::Name(*of)), i.clone()))
        }
        _ => None,
    }
}

/// The path of `p` up to its first element, and that element's index where it has one.
/// `None` where `p` is module state.
pub(crate) fn path<'p>(reads: &'p Reads, p: &'p Place) -> Option<(Path, Option<&'p Val>)> {
    match p {
        // A name is bound by one row and reads a place of names bound before it, so this ends.
        Place::Name(n) => match reads.get(n) {
            Some(q) => path(reads, q),
            None => Some(((*n, Vec::new()), None)),
        },
        Place::Global(_) => None,
        Place::Field(b, f) => {
            let (mut at, i) = path(reads, b)?;
            if i.is_none() {
                at.1.push(f.clone());
            }
            Some((at, i))
        }
        Place::Elem(b, i) | Place::Key(b, i) => {
            let (at, outer) = path(reads, b)?;
            Some((at, outer.or(Some(i))))
        }
    }
}

/// The path as the source spells it.
fn spelled(b: &Body, at: &Path) -> String {
    let fields = at.1.iter().map(String::as_str);
    let root = std::iter::once(b.names[at.0.index()].source.as_str());
    root.chain(fields).collect::<Vec<_>>().join(".")
}

/// Whether one of the two paths leads through the other.
pub(crate) fn meet(a: &Path, b: &Path) -> bool {
    a.0 == b.0 && a.1.iter().zip(&b.1).all(|(x, y)| x == y)
}

/// The names the rows of `ss` bind.
pub(crate) fn bound(ss: &[St]) -> BTreeSet<Name> {
    let mut out = BTreeSet::new();
    for (s, _) in rows(ss) {
        s.operands(&mut |v, u| {
            if let (Val::Name(n), Use::Bind) = (v, u) {
                out.insert(*n);
            }
        });
        if let St::Switch { arms, .. } = s {
            out.extend(arms.iter().flat_map(|a| a.binds.iter().copied()));
        }
    }
    out
}

/// Each place the row `s` writes.
pub(crate) fn written(s: &St, f: &mut dyn FnMut(&Place)) {
    let rhs = match s {
        St::Store { place, .. } => return f(place),
        St::Let(_, rhs) | St::Do { rhs, .. } => rhs,
        _ => return,
    };
    let args = match rhs {
        Rhs::Take(p) => return f(p),
        Rhs::Call { args, .. } => args,
        _ => return,
    };
    for (a, c) in args {
        match a {
            _ if *c != Capability::Modify => {}
            Arg::Place(p) => f(p),
            Arg::Val(Val::Name(n)) => f(&Place::Name(*n)),
            Arg::Val(_) => {}
        }
    }
}

/// `v` as a sum of terms, each a name with its factor, or `1` for a number: through the names
/// `lets` binds, which are those of the turn. A name of any other value is a term itself.
fn sum(lets: &QuickMap<Name, Rhs>, v: &Val, by: i64, out: &mut Vec<(i64, Val)>) {
    let add = |out: &mut Vec<(i64, Val)>, v: Val, k: i64| match out.iter_mut().find(|t| t.1 == v) {
        Some(t) => t.0 = t.0.saturating_add(k),
        None => out.push((k, v)),
    };
    let one = |v: &Val| match v {
        Val::Lit(Lit::Int(k)) => Some(*k),
        Val::Name(n) => match lets.get(n) {
            Some(Rhs::Val(Val::Lit(Lit::Int(k)))) => Some(*k),
            _ => None,
        },
        _ => None,
    };
    match v {
        Val::Lit(Lit::Int(k)) => add(out, Val::Lit(Lit::Int(1)), k.saturating_mul(by)),
        Val::Name(n) => match lets.get(n) {
            Some(Rhs::Val(v)) => sum(lets, v, by, out),
            Some(Rhs::Prim(Op::Bin(BinOp::Add), vs, _)) => {
                vs.iter().for_each(|v| sum(lets, v, by, out))
            }
            Some(Rhs::Prim(Op::Bin(BinOp::Sub), vs, _)) if vs.len() == 2 => {
                sum(lets, &vs[0], by, out);
                sum(lets, &vs[1], by.saturating_neg(), out);
            }
            Some(Rhs::Prim(Op::Bin(BinOp::Mul), vs, _)) if vs.len() == 2 => {
                match (one(&vs[0]), one(&vs[1])) {
                    (Some(k), _) => sum(lets, &vs[1], by.saturating_mul(k), out),
                    (_, Some(k)) => sum(lets, &vs[0], by.saturating_mul(k), out),
                    _ => add(out, v.clone(), by),
                }
            }
            _ => add(out, v.clone(), by),
        },
        _ => add(out, v.clone(), by),
    }
}

impl<'a> Windows<'a> {
    /// The windows of the loop over `body` in `b`: an array's first write says where a turn's
    /// elements start and how many it has, what its index multiplies the turn's number by.
    pub fn of(b: &Body, reads: &'a Reads, lanes: Lanes, body: &[St]) -> Windows<'a> {
        let mut changes = BTreeSet::new();
        for (s, _) in rows(body) {
            written(s, &mut |p| changes.extend(p.root()));
        }
        let lets: QuickMap<Name, Rhs> = (rows(body))
            .filter_map(|(s, _)| match s {
                St::Let(n, rhs) => Some((*n, rhs.clone())),
                _ => None,
            })
            .filter(|(n, _)| *n != lanes.turn && !changes.contains(n))
            .collect();
        let inner = bound(body);
        changes.extend(inner.iter().copied());
        let mut out = Windows {
            turn: lanes.turn,
            lets,
            inner,
            changes,
            of: Vec::new(),
            totals: totals(&b.names, reads, body),
            claimed: rows(body).filter_map(|(s, _)| claim(reads, s)).collect(),
            reads,
        };
        for (s, _) in rows(body) {
            written(s, &mut |p| {
                let Some((array, Some(i))) = path(reads, p) else {
                    return;
                };
                let known = |w: &Window| w.array == array;
                if out.inner.contains(&array.0)
                    || out.claimed.contains(&array)
                    || out.of.iter().any(known)
                {
                    return;
                }
                let w = out.window(array, i);
                out.of.push(w);
            });
        }
        out
    }

    /// The total each element of the array `at` is.
    fn total(&self, at: &Path) -> Option<&Total> {
        self.totals.iter().find(|t| t.at == *at)
    }

    /// The window of `array` that element `i` of it says.
    fn window(&self, array: Path, i: &Val) -> Window {
        let mut from = Vec::new();
        sum(&self.lets, i, 1, &mut from);
        let turn = Val::Name(self.turn);
        let each = match from.iter().find(|t| t.1 == turn) {
            Some((k, _)) => Each::Num((*k).max(1)),
            None => (from.iter().find_map(|t| self.row(t)))
                .map_or(Each::Num(1), |(k, _, w)| Each::Of(k, w)),
        };
        // A turn of more elements says where in them it is by numbers and names of its
        // own, and one of a single element has only numbers to add.
        from.retain(|(k, v)| match v {
            Val::Name(n) => *k != 0 && *n != self.turn && !self.changes.contains(n),
            _ => *k != 0 && each == Each::Num(1),
        });
        Window { array, each, from }
    }

    /// The term `k * v` as `k` times a product of the turn's number and a value every turn
    /// shares: `k`, that value's name, and its place.
    fn row(&self, (k, v): &(i64, Val)) -> Option<(i64, Name, Place)> {
        let Val::Name(n) = v else { return None };
        let Some(Rhs::Prim(Op::Bin(BinOp::Mul), vs, _)) = self.lets.get(n) else {
            return None;
        };
        let turn = Val::Name(self.turn);
        let by = match &vs[..] {
            [t, Val::Name(w)] | [Val::Name(w), t] if *t == turn => *w,
            _ => return None,
        };
        Some((*k, by, self.shared(by)?)).filter(|(k, ..)| *k > 0)
    }

    /// The place the name `n` has its value from, where no turn writes it.
    fn shared(&self, n: Name) -> Option<Place> {
        let place = match self.lets.get(&n) {
            Some(Rhs::Val(Val::Name(m))) => return self.shared(*m),
            Some(Rhs::Read(p)) => p.clone(),
            Some(_) => return None,
            None => Place::Name(n),
        };
        let fields = |mut p: &Place| loop {
            match p {
                Place::Field(b, _) => p = b,
                Place::Name(n) => return !self.changes.contains(n),
                _ => return false,
            }
        };
        fields(&place).then_some(place)
    }

    /// What element `i` of `base` must meet to be in its turn's window. An array from outside
    /// that the loop only reads has a window per index, which the index itself says: a proved
    /// row then bounds what a turn reads of it ([`Raises::Near`]).
    pub fn guard(&self, b: &Body, base: &Place, i: &Val) -> Option<(Raises, Guard)> {
        let (at, None) = path(self.reads, base)? else {
            return None;
        };
        if self.claimed.contains(&at) {
            return None;
        }
        let own;
        let (raises, w) = match self.of.iter().find(|w| w.array == at) {
            Some(w) if self.total(&at).is_some() => (Raises::Near, w),
            Some(w) => (Raises::Lane, w),
            None if self.inner.contains(&at.0) || self.of.iter().any(|w| meet(&w.array, &at)) => {
                return None
            }
            None => {
                own = self.window(at.clone(), i);
                (Raises::Near, &own)
            }
        };
        let term = |(k, v): &(i64, Val)| (*k, Operand::of(v.clone()));
        let one = |k: i64| (k, Val::Lit(Lit::Int(1)));
        // The turn's first element, and how many it has.
        let (first, size) = match &w.each {
            Each::Num(k) => ((*k, Val::Name(self.turn)), one(*k)),
            Each::Of(k, place) => {
                let mut terms = Vec::new();
                sum(&self.lets, i, 1, &mut terms);
                let own = (terms.iter())
                    .find_map(|t| Some((t, self.row(t)?)))
                    .filter(|(_, r)| (r.0, &r.2) == (*k, place));
                match own {
                    Some((t, (k, by, _))) => (t.clone(), (k, Val::Name(by))),
                    // An index with no such product is in no turn's row.
                    None => (one(0), one(0)),
                }
            }
        };
        let index = Side::sum((1, Operand::of(i.clone())), []);
        let from = |past: Option<&(i64, Val)>| {
            let rest: Vec<_> = w.from.iter().chain(past).map(term).collect();
            Side::sum(term(&first), rest)
        };
        let atom = |l: Side, op, r: Side| Atom {
            l,
            op,
            r,
            ty: Type::Int,
        };
        let source = |n: Name| b.names[n.index()].source.as_str();
        let array = spelled(b, &at);
        let name = |p: &Place| match (p, p.root()) {
            (Place::Field(_, f), Some(n)) => format!("{}.{f}", source(n)),
            (_, n) => n.map_or("", source).to_string(),
        };
        let times = |k: i64, what: String| match k {
            1 => what,
            k => format!("{k} * {what}"),
        };
        let turn = source(self.turn);
        let each = match &w.each {
            Each::Num(k) => times(*k, turn.to_string()),
            Each::Of(k, p) => times(*k, format!("{turn} * {}", name(p))),
        };
        let mut start = format!("{array}[{each}");
        for (k, v) in &w.from {
            let what = match v {
                Val::Name(n) => times(k.abs(), source(*n).to_string()),
                _ => k.unsigned_abs().to_string(),
            };
            start += if *k < 0 { " - " } else { " + " };
            start += &what;
        }
        let says = match &w.each {
            Each::Num(1) => format!("`{start}]`"),
            Each::Num(k) => format!("`{start}]` to `{start} + {}]`", k - 1),
            Each::Of(k, p) => format!("the {} elements from `{start}]`", times(*k, name(p))),
        };
        let mut atoms = vec![
            atom(from(None), BinOp::LtEq, index.clone()),
            atom(index, BinOp::Lt, from(Some(&size))),
        ];
        if let Each::Of(..) = w.each {
            let most = Side::sum(term(&one(WIDEST)), []);
            atoms.insert(0, atom(Side::sum(term(&size), []), BinOp::LtEq, most));
        }
        let guard = Guard::Clause {
            atoms,
            or: Vec::new(),
            products: Vec::new(),
            says: says.into(),
        };
        Some((raises, guard))
    }
}

/// A translator, and the type passed to it, if any.
pub type Translator = (String, Option<Type>);

/// The functions that may answer turns a device's lanes run ([`Spec::DeviceTurns`]).
#[derive(Default)]
pub struct Devices {
    /// Each translator the program names for such turns under one type, and whether a row may
    /// answer turns of it.
    of: Vec<(Translator, Vec<bool>)>,
    /// The function that hosts the device of each.
    by: Vec<String>,
    hosts: Vec<String>,
}

impl Devices {
    pub fn of(world: &World) -> Devices {
        let mut seeds: Vec<(Translator, Vec<FnId>)> = Vec::new();
        let (mut by, mut hosts) = (Vec::new(), Vec::<String>::new());
        for id in (0..world.fn_rows().len()).map(FnId::nth) {
            let Some(b) = world.body_at(id) else {
                continue;
            };
            for host in crate::sends::hosts(b) {
                if !hosts.iter().any(|h| h == host) {
                    hosts.push(host.to_string());
                }
            }
            for (with, given, host) in crate::sends::translators(b) {
                // The body of a generic function runs as its instances alone.
                if given.is_some_and(types::mentions_param) {
                    continue;
                }
                let with = (with.to_string(), given.cloned());
                match seeds.iter_mut().find(|(n, _)| *n == with) {
                    Some((_, at)) => at.push(id),
                    None => {
                        seeds.push((with, vec![id]));
                        by.push(host.to_string());
                    }
                }
            }
        }
        let calls = match seeds.is_empty() {
            true => Vec::new(),
            false => world.runners(),
        };
        let of = seeds.into_iter();
        Devices {
            of: (of.map(|(n, at)| (n, closure(calls.len(), at, |f| &calls[f.index()])))).collect(),
            by,
            hosts,
        }
    }

    /// The function that hosts the device of the turns whose `jobs` is `jobs`.
    pub fn host(&self, jobs: i64) -> &str {
        &self.by[(-1 - jobs) as usize]
    }

    /// The functions that host a device.
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.hosts.iter().map(String::as_str)
    }

    /// The `jobs` that says a loop's turns are lanes of a kernel the translator `with` writes
    /// under the type `given`.
    pub fn jobs(&self, with: &str, given: Option<&Type>) -> Option<i64> {
        let is = |(n, of): &Translator| n == with && of.as_ref() == given;
        let at = self.of.iter().position(|(n, _)| is(n))?;
        Some(-1 - at as i64)
    }

    /// The translators that may write the turns `lanes` of `b`, each with its [`Devices::jobs`].
    /// Turns no call of `b` answers may be any translator's.
    pub fn runs(&self, world: &World, b: &Body, lanes: Lanes) -> Vec<(i64, Translator)> {
        let made = |n: Name| {
            rows(&b.stmts).find_map(|(s, _)| match s {
                St::Let(m, rhs) if *m == n => Some(rhs),
                _ => None,
            })
        };
        let of = || {
            let Some(Rhs::Call { args, .. }) = made(lanes.jobs) else {
                return None;
            };
            let run = match args.first()? {
                (Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)), _) => made(*n)?,
                _ => return None,
            };
            world.called(run)
        };
        let by = of();
        (self.of.iter().enumerate())
            .filter(|(_, (_, reach))| by.is_none_or(|f| reach.get(f.index()) == Some(&true)))
            .map(|(at, (with, _))| (-1 - at as i64, with.clone()))
            .collect()
    }
}

/// The loop of a body as a function of its own, for a thread that runs some of its turns.
pub struct Outline {
    /// The body of the loop alone. Its parameters are the names the loop reads from outside,
    /// the counter and the count of turns among them.
    pub body: Body,
    pub lanes: Lanes,
    /// The parameters' places, a borrow's being the one it reads.
    pub paths: Vec<(Name, Path)>,
    /// The arrays the turns write, then those of which a turn reads only what is near it.
    pub parts: Vec<Part>,
}

/// An array of which each turn touches only the elements of its spans.
pub struct Part {
    pub array: Path,
    /// Whether the turns write it. It then has one span, or none where its elements are totals
    /// that more than one turn updates, by this operator.
    pub written: bool,
    pub total: Option<BinOp>,
    /// Whether two threads may write one element at once: each update of the total gives it
    /// one value, or the program drops what such threads wrote ([`Spec::Claims`]).
    pub open: bool,
    pub spans: Vec<Stretch>,
}

/// The elements from `times * by * i + from` for turn `i`, `times * by` of them.
#[derive(Clone, PartialEq)]
pub struct Stretch {
    pub times: i64,
    /// What `times` multiplies, where a turn's count of elements is no literal.
    pub by: Option<Path>,
    pub from: Vec<(i64, Val)>,
}

/// The loop of `b` whose turns are `lanes` as an [`Outline`]. `None` where a thread cannot have
/// what it reads: module state, or an element borrowed before the loop.
pub fn outline(b: &Body, lanes: Lanes) -> Option<Outline> {
    let mut stmts = alone(&b.stmts, b, lanes)?;
    let Some(St::Loop {
        body, lanes: at, ..
    }) = stmts.last_mut()
    else {
        return None;
    };
    *at = None;
    let body = &std::mem::take(body);
    let reads = reads(b);
    let windows = Windows::of(b, &reads, lanes, body);
    let joins = joins(b, body);
    let mut inner = bound(&stmts);
    inner.extend(bound(body));
    let mut params = BTreeSet::from([lanes.counter, lanes.count]);
    let mut state = false;
    for (s, _) in rows(&stmts).chain(rows(body)) {
        s.operands(&mut |v, _| {
            if let Val::Name(n) = v {
                params.insert(*n);
            }
        });
        each_place(s, &mut |p| state |= p.global().is_some());
    }
    params.retain(|n| !inner.contains(n) && !joins.contains(n));
    let paths: Option<Vec<(Name, Path)>> = (params.iter())
        .map(|n| match path(&reads, &Place::Name(*n))? {
            (at, None) => Some((*n, at)),
            _ => None,
        })
        .collect();
    let stretch = |w: &Window| {
        let (times, by) = match &w.each {
            Each::Num(k) => (*k, None),
            Each::Of(k, p) => match path(&reads, p)? {
                (at, None) => (*k, Some(at)),
                _ => return None,
            },
        };
        let from = w.from.clone();
        Some(Stretch { times, by, from })
    };
    let apart = |at: &Path, c: &Check, run: &[St]| match &c.guard {
        Guard::Index(base, i) if path(&reads, base).is_some_and(|(p, _)| p == *at) => {
            let want = windows.guard(b, base, i);
            run.iter().filter_map(check).any(|c| {
                c.verdict == Verdict::Proved
                    && want
                        .as_ref()
                        .is_some_and(|(r, g)| (*r, g) == (c.rule, &c.guard))
            })
        }
        _ => true,
    };
    let mut met = Vec::new();
    checked(body, &mut |run| {
        for t in &windows.totals {
            if !run.iter().filter_map(check).all(|c| apart(&t.at, c, run)) {
                met.push(t.at.clone());
            }
        }
    });
    let parts: Option<Vec<Part>> = (windows.of.iter())
        .map(|w| {
            let total = windows.total(&w.array).filter(|_| met.contains(&w.array));
            Some(Part {
                array: w.array.clone(),
                written: true,
                total: total.map(|t| t.op),
                open: total.is_some_and(Total::steady),
                spans: match total {
                    Some(_) => Vec::new(),
                    None => vec![stretch(w)?],
                },
            })
        })
        .collect();
    let (paths, mut parts) = (paths.filter(|_| !state)?, parts?);
    for array in &windows.claimed {
        if !parts.iter().any(|p| p.array == *array) {
            parts.push(Part {
                array: array.clone(),
                written: true,
                total: None,
                open: true,
                spans: Vec::new(),
            });
        }
    }
    // The arrays only read, each with the stretch of every read, or none where a read may be
    // anywhere.
    let mut near: Vec<(Path, Option<Vec<Stretch>>)> = Vec::new();
    checked(body, &mut |run| {
        let checks = || run.iter().filter_map(check);
        for c in checks() {
            let Guard::Index(base, i) = &c.guard else {
                continue;
            };
            let Some((Raises::Near, want)) = windows.guard(b, base, i) else {
                continue;
            };
            let Some((at, None)) = path(&reads, base) else {
                continue;
            };
            if windows.total(&at).is_some() {
                continue;
            }
            let proved = checks()
                .any(|c| c.rule == Raises::Near && c.verdict == Verdict::Proved && c.guard == want);
            let new = stretch(&windows.window(at.clone(), i)).filter(|_| proved);
            match near.iter_mut().find(|(p, _)| *p == at) {
                Some((_, held)) => match (&mut *held, new) {
                    (Some(all), Some(s)) if all.contains(&s) => {}
                    (Some(all), Some(s)) if all.len() < MOST => all.push(s),
                    _ => *held = None,
                },
                None => near.push((at, new.map(|s| vec![s]))),
            }
        }
    });
    whole(b, &reads, body, &mut |at, length, _| {
        if !length || !near.iter().any(|(p, _)| *p == at) {
            near.retain(|(p, _)| !meet(p, &at));
        }
    });
    let body = body.clone();
    if let Some(St::Loop { body: at, .. }) = stmts.last_mut() {
        *at = body;
    }
    let apart: Vec<Path> = near.iter().map(|(p, _)| p.clone()).collect();
    parts.extend(near.into_iter().filter_map(|(array, spans)| {
        let alone = apart.iter().filter(|p| meet(p, &array)).count() == 1;
        let spans = spans.filter(|_| alone)?;
        Some(Part {
            array,
            written: false,
            total: None,
            open: false,
            spans,
        })
    }));
    Some(Outline {
        body: Body {
            params: params.into_iter().collect(),
            stmts,
            released: None,
            ensures: None,
            unmet: None,
            post: Vec::new(),
            bounds: Vec::new(),
            ..b.clone()
        },
        lanes,
        paths,
        parts,
    })
}

/// The loop whose turns are `lanes`, after the rows just before it that borrow a container it
/// walks ([`vyrn_frontend::core::NameInfo::walked`]).
fn alone(ss: &[St], b: &Body, lanes: Lanes) -> Option<Vec<St>> {
    for (i, s) in ss.iter().enumerate() {
        if matches!(s, St::Loop { lanes: Some(l), .. } if *l == lanes) {
            let walks = |s: &&St| match s {
                St::Let(n, Rhs::Read(_)) => b.names[n.index()].walked.is_some(),
                _ => false,
            };
            let held = ss[..i].iter().rev().take_while(walks).count();
            return Some(ss[i - held..=i].to_vec());
        }
        if let Some(found) = s.lists().find_map(|l| alone(l, b, lanes)) {
            return Some(found);
        }
    }
    None
}

/// Whether `callee` is [`Spec::Claims`].
pub fn claims(callee: &str) -> bool {
    let op = vyrn_frontend::prelude::intrinsic_op(callee);
    op.is_some_and(|o| matches!(o.spec, Spec::Claims))
}

/// The array the row `s` claims an element of.
fn claim(reads: &Reads, s: &St) -> Option<Path> {
    asked_of(reads, s, |spec| matches!(spec, Spec::Claims))
}

/// The array of which the row `s` asks where it is or how many elements it has, which reads none.
pub fn asks_where(reads: &Reads, s: &St) -> Option<Path> {
    asked_of(reads, s, |spec| {
        matches!(spec, Spec::Away(Away::Home | Away::Count))
    })
}

/// The arrays from outside the loop `body` of `b` that a row of it asks where they are, and whether
/// it writes an element of each.
pub fn asked(b: &Body, body: &[St]) -> Vec<(Path, bool)> {
    if !rows(body).any(|(s, _)| asks(s)) {
        return Vec::new();
    }
    let (reads, inner) = (reads(b), bound(body));
    let mut out: Vec<(Path, bool)> = Vec::new();
    for at in rows(body).filter_map(|(s, _)| asks_where(&reads, s)) {
        if !inner.contains(&at.0) && !out.iter().any(|(p, _)| *p == at) {
            out.push((at, false));
        }
    }
    for (s, _) in rows(body) {
        if let St::Store { place, .. } = s {
            if let Some((at, Some(_))) = path(&reads, place) {
                let of = out.iter_mut().filter(|(p, _)| *p == at);
                of.for_each(|(_, written)| *written = true);
            }
        }
    }
    out
}

/// Whether the row `s` asks where an array is. Allocates nothing.
fn asks(s: &St) -> bool {
    let (St::Let(_, Rhs::Call { callee, .. })
    | St::Do {
        rhs: Rhs::Call { callee, .. },
        ..
    }) = s
    else {
        return false;
    };
    let op = vyrn_frontend::prelude::intrinsic_op(callee);
    matches!(op.map(|o| &o.spec), Some(Spec::Away(Away::Home)))
}

/// The array the row `s` gives first to an intrinsic `is` holds of.
fn asked_of(reads: &Reads, s: &St, is: fn(&Spec) -> bool) -> Option<Path> {
    let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
        return None;
    };
    let Rhs::Call { callee, args, .. } = rhs else {
        return None;
    };
    let op = || vyrn_frontend::prelude::intrinsic_op(callee);
    let (a, _) = args.first().filter(|_| op().is_some_and(|o| is(&o.spec)))?;
    let named;
    let p = match a {
        Arg::Place(p) => p,
        Arg::Val(Val::Name(n)) => {
            named = Place::Name(*n);
            &named
        }
        Arg::Val(_) => return None,
    };
    let (at, _) = path(reads, p)?;
    Some(at)
}

/// Calls `f` with each run of rows of `ss` that are all checks, or with one row that is none.
fn checked(ss: &[St], f: &mut dyn FnMut(&[St])) {
    for run in ss.chunk_by(|a, b| matches!((a, b), (St::Check(_), St::Check(_)))) {
        f(run);
    }
    for l in ss.iter().flat_map(St::lists) {
        checked(l, f);
    }
}

fn check(s: &St) -> Option<&Check> {
    match s {
        St::Check(c) => Some(c),
        _ => None,
    }
}

/// The most stretches a [`Part`] has.
const MOST: usize = 8;

/// Calls `f` with each path from outside that a row of `body` reads whole, whether it reads
/// only its length, and the line. A borrow stands for the place it reads, so only its uses
/// read the array.
fn whole(b: &Body, reads: &Reads, body: &[St], f: &mut dyn FnMut(Path, bool, usize)) {
    let borrows = |n: Name| b.names[n.index()].borrow || b.names[n.index()].heap;
    for (s, _) in rows(body) {
        if claim(reads, s).is_some() || matches!(s, St::Let(_, rhs) if asks_element(rhs).is_some())
        {
            continue;
        }
        let line = crate::verdict::line_of(s, b).unwrap_or(0);
        if let Some(at) = asks_where(reads, s) {
            f(at, true, line);
            continue;
        }
        let mut read = |p: &Place| match (path(reads, p), p) {
            (Some((mut at, None)), Place::Field(_, name)) if name == LENGTH => {
                at.1.pop();
                f(at, true, line);
            }
            (Some((at, None)), _) => f(at, false, line),
            _ => {}
        };
        match s {
            St::Let(n, Rhs::Read(_)) if borrows(*n) => {}
            St::Let(_, Rhs::Read(p) | Rhs::Take(p)) => read(p),
            St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } => {
                for (a, _) in args {
                    if let Arg::Place(p) = a {
                        read(p);
                    }
                }
            }
            _ => {}
        }
        s.operands(&mut |v, u| {
            if let (Val::Name(n), Use::Read | Use::Hand | Use::Key) = (v, u) {
                if reads.contains_key(n) && !borrows(*n) {
                    return;
                }
                if let Some((at, None)) = path(reads, &Place::Name(*n)) {
                    f(at, false, line);
                }
            }
        });
    }
}

/// Calls `f` with each place the row `s` itself names.
pub(crate) fn each_place(s: &St, f: &mut dyn FnMut(&Place)) {
    let rhs = match s {
        St::Store { place, .. } => return f(place),
        St::Let(_, rhs) | St::Do { rhs, .. } => rhs,
        _ => return,
    };
    match rhs {
        Rhs::Read(p) | Rhs::Take(p) => f(p),
        Rhs::Call { args, .. } => args.iter().for_each(|(a, _)| {
            if let Arg::Place(p) = a {
                f(p)
            }
        }),
        _ => {}
    }
}

/// What a turn of a `Lanes` loop of `b` does that another turn may see, apart from the elements
/// [`Windows`] tells apart: a write of anything but an element, a read of a written array whole,
/// and a jump out of the loop.
pub fn refused(b: &Body) -> Vec<Said> {
    let mut out = Vec::new();
    // Every body is asked, and few have such a loop.
    if !any_row(b, |s| matches!(s, St::Loop { lanes: Some(_), .. })) {
        return out;
    }
    for f in b.frames() {
        for (s, _) in rows(&f.stmts) {
            if let St::Loop {
                body,
                lanes: Some(lanes),
                ..
            } = s
            {
                turn(f, body, *lanes, &mut out);
            }
        }
    }
    out
}

/// Whether a row of `b` or of a lambda of it is one `test` looks for. Allocates nothing.
pub(crate) fn any_row(b: &Body, test: fn(&St) -> bool) -> bool {
    fn any(ss: &[St], test: fn(&St) -> bool) -> bool {
        (ss.iter()).any(|s| test(s) || s.lists().any(|l| any(l, test)))
    }
    any(&b.stmts, test) || b.lambdas.iter().any(|l| any_row(l, test))
}

/// The names no row binds and only rows of `body` use: the value an `if` or a `match` in it
/// leaves, which its arms store.
pub(crate) fn joins(b: &Body, body: &[St]) -> BTreeSet<Name> {
    let uses = |ss: &[St]| {
        let mut out = QuickMap::default();
        for (s, _) in rows(ss) {
            s.operands(&mut |v, _| {
                if let Val::Name(n) = v {
                    *out.entry(*n).or_insert(0usize) += 1;
                }
            });
        }
        out
    };
    let (every, within) = (uses(&b.stmts), uses(body));
    let bound = bound(&b.stmts);
    let given = |n: &Name| bound.contains(n) || b.params.contains(n);
    let made = |n: &Name| b.names[n.index()].source.starts_with('@') && !given(n);
    (within.into_iter())
        .filter(|(n, k)| made(n) && every.get(n) == Some(k))
        .map(|(n, _)| n)
        .collect()
}

/// Calls `f` with the line of each `break` in `ss` that leaves the loop around `ss`. The one
/// that ends the count has no line.
fn leaves(ss: &[St], f: &mut dyn FnMut(usize)) {
    for s in ss {
        match s {
            St::Break { line, .. } if *line > 0 => f(*line),
            St::Loop { .. } => {}
            _ => s.lists().for_each(|l| leaves(l, f)),
        }
    }
}

fn turn(b: &Body, body: &[St], lanes: Lanes, out: &mut Vec<Said>) {
    let reads = &reads(b);
    let windows = Windows::of(b, reads, lanes, body);
    let inner = bound(body);
    let source = |n: Name| b.names[n.index()].source.clone();
    let found = RefCell::new(out);
    let say = |line: usize, rule| {
        let said = Said::line(line, rule);
        let mut out = found.borrow_mut();
        if !out.contains(&said) {
            out.push(said);
        }
    };
    leaves(body, &mut |line| {
        say(line, rule!(LaneLeaves, what = "break"))
    });
    let joins = joins(b, body);
    let own = |n: Name| n == lanes.counter || inner.contains(&n) || joins.contains(&n);
    for (s, _) in rows(body) {
        let line = match s {
            St::Store { line, .. } => *line,
            _ => crate::verdict::line_of(s, b).unwrap_or(0),
        };
        written(s, &mut |p| match path(reads, p) {
            Some((at, Some(_))) if !matches!(p, Place::Key(..)) || own(at.0) => {}
            Some((at, _)) if own(at.0) => {}
            Some((at, _)) => say(line, rule!(LaneStore, name = source(at.0))),
            None => {
                let name = p.global().unwrap_or_default().to_string();
                say(line, rule!(LaneStore, name))
            }
        });
        if !windows.claimed.is_empty() && claim(reads, s).is_none() {
            each_place(s, &mut |p| {
                let Some((at, Some(_))) = path(reads, p) else {
                    return;
                };
                if !windows.claimed.contains(&at) {
                    return;
                }
                let name = source(at.0);
                match s {
                    St::Store {
                        old: Old::Nothing, ..
                    } => {}
                    St::Store { .. } => say(line, rule!(LaneClaimed, name)),
                    _ => say(line, rule!(LaneWhole, name)),
                }
            });
        }
        if let St::Return { line, is_try, .. } = s {
            let what = if *is_try { "?" } else { "return" };
            say(*line, rule!(LaneLeaves, what));
        }
    }
    // A name from before the loop for an element of a written array: its row checked the index
    // before any turn ran, so nothing says whose element it is. Nor does anything say which
    // place a name has that an `if` or a `match` before the loop chose.
    let mut chosen: QuickMap<Name, Vec<Name>> = QuickMap::default();
    for (s, _) in rows(&b.stmts) {
        if let St::Store {
            place: Place::Name(to),
            value: Val::Name(v),
            ..
        } = s
        {
            if b.names[to.index()].borrow {
                chosen.entry(*to).or_default().push(*v);
            }
        }
    }
    let element = |n: Name| {
        let borrows = b.names[n.index()].borrow || b.names[n.index()].heap;
        if inner.contains(&n) || joins.contains(&n) || !borrows {
            return None;
        }
        let (mut from, mut met) = (vec![(n, false)], BTreeSet::new());
        while let Some((n, picked)) = from.pop() {
            let place = Place::Name(n);
            let Some((at, i)) = path(reads, &place) else {
                continue;
            };
            let mut written = windows.of.iter().map(|w| &w.array).chain(&windows.claimed);
            if (picked || i.is_some()) && written.any(|w| meet(w, &at)) {
                return Some(at);
            }
            if met.insert(at.0) {
                let more = chosen.get(&at.0).into_iter().flatten();
                from.extend(more.map(|v| (*v, true)));
            }
        }
        None
    };
    for (s, _) in rows(body) {
        s.operands(&mut |v, _| {
            let Val::Name(n) = v else { return };
            if let Some(at) = element(*n) {
                let line = match s {
                    St::Store { line, .. } => *line,
                    _ => crate::verdict::line_of(s, b).unwrap_or(0),
                };
                let array = spelled(b, &at);
                // The nearest name the reader wrote.
                let mut said = *n;
                while let (true, Some(p)) = (source(said).starts_with('@'), reads.get(&said)) {
                    let Some(root) = p.root() else { break };
                    said = root;
                }
                say(line, rule!(LaneElement, name = source(said), array));
            }
        });
    }
    whole(b, reads, body, &mut |at, length, line| {
        let mut written = windows.of.iter().map(|w| &w.array).chain(&windows.claimed);
        let own = length && written.clone().any(|w| *w == at);
        if !own && written.any(|w| meet(w, &at)) {
            say(line, rule!(LaneWhole, name = source(at.0)));
        }
    });
}
