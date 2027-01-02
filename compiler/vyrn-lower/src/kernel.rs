//! The linear judgment: over a [`Body`] in the named
//! core, every owned name is consumed exactly once on every path from its
//! binding. Consumed means passed to a `consume` parameter, returned, stored
//! into a place, moved into another name, or dropped. A second consume (double
//! free), a path with none (leak) and a use after one (use after free) are
//! refused with the name and the line. The kernel knows no surface language
//! and derives no release: a `Drop` the body lacks where one is owed is a
//! refusal, not a runtime leak.
//!
//! Ownership and release are separate questions. [`Kernel::owned`] answers
//! whether the body owns a name (every value);
//! [`Kernel::releases`] answers whether it owes a release (heap
//! only). A value that owes a release moves at every take; one that owes none
//! moves only into a `consume` parameter ([`Kernel::moves`]).
//!
//! The walk is a forward dataflow solver over the structured core. Its
//! [`State`] holds five relations per name: gone, static, hole, alias and
//! dead. A join is the end of an `if` or a `match`, and a back edge is the
//! end of a loop's body or a `continue`. Each refusal is a rule row (`MOVED`,
//! `JOIN_HOLE`, ...), judged where a name is used, where a scope ends, where
//! edges join ([`Kernel::agree`]) and at a back edge. The first rule that
//! holds refuses the statement; in recover mode the walk steps over it.
//!
//! - Joins: every owned name and hole is in the same state on every edge that
//!   reaches a join. A diverged edge reaches no join.
//! - Loops: a name bound outside has the same state at the back edge as at
//!   entry; a name bound inside is consumed before the back edge; every
//!   `break` agrees. The body is walked again from its entry, widened by
//!   every back edge, until no back edge widens it.
//! - Holes: `consume x.f` leaves `x` held with a hole at `.f`. An overlapping
//!   read or take is refused, a store fills it, a drop releases the rest. An
//!   element hole is `.[]`, any index.
//! - Static: a name bound to a literal releases nothing until a store gives it
//!   a value; a loop that stores is judged again from that state. A literal
//!   lives in the data segment with an all-ones `cap`, behind a block header
//!   of class 0, which `free` ignores.
//! - Borrows: a name the body does not own whose type owns heap. A read out of
//!   a place is an alias of it: a take of the alias is refused (the place owns
//!   the buffer), and a write to the place, including a `modify` argument, ends
//!   the alias. A borrow with no place carries a
//!   [`vyrn_frontend::core::BorrowKind`] instead (a parameter, a second name for one,
//!   a capture); a take of one is refused. A read of module state is an alias
//!   of the global. Every other unowned name is invisible here.

use std::collections::BTreeSet;
use std::sync::Arc;

use vyrn_frontend::ast::{Capability, FnId, NodeId};
use vyrn_frontend::core::{
    Arg, Arm, Body, BorrowKind, Name, NameInfo, Old, Op, Payload, Place, ReadFrom, Rhs, Site,
    Spelled, St, Target, Test, Use, Val, Walk,
};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::diagnostics::Fix;
use vyrn_frontend::guard;
use vyrn_frontend::movecheck::Refusal;
use vyrn_frontend::own::{Exit, StateCallees};
use vyrn_frontend::prelude::{self, Away, Spec};
use vyrn_frontend::rule;
use vyrn_frontend::rules::Rule;

use crate::rules::exit_words;

mod state;
use state::State;

/// A release the plan owes and did not place: `name` is still held where the
/// exit at `site` runs, or on one edge of the join at `site`, or at the end
/// of arm `arm` of the switch at `site`.
#[derive(Debug, Clone)]
pub struct Missing {
    pub exit: Exit,
    pub site: NodeId,
    pub name: Name,
    pub kind: MissingKind,
    /// The holes in `name` where the release runs, each as `.f.g` or `.[]`, so
    /// the row walks the rest. Empty for a whole name and a sub-place row.
    pub holes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingKind {
    /// At an exit: the plan's placed-release rows.
    Exit,
    /// On one edge of a join, by Rule N: the plan's edge table.
    Edge { edge: u32 },
    /// A sub-place released on one edge of a join because another edge took
    /// it, so both edges reach the join with the same hole: the edge table.
    EdgePlace { edge: u32, path: String },
    /// An arm's payload binder the arm never moved: the plan's arm table.
    ArmBinder { arm: u32 },
    /// A store whose place is still held: the plan's store table. Keyed by
    /// `site` alone; the place may be module state, so `name` means nothing.
    Store,
    /// A written `drop` whose path has other holes than the binding's set:
    /// the plan's drop table, keyed by the `drop`.
    Drop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Refuse a held name at an exit.
    Judge,
    /// Record it as a missing release, treat it as released, and go on.
    Place,
}

/// Where the names of a scope end.
#[derive(Clone, Copy)]
enum End {
    /// An exit of a block, at the node the plan keys the exit's rows by.
    Exit(Exit, NodeId),
    /// The end of arm `u32` of the switch at the node, for the arm's binders.
    Arm(NodeId, u32),
    /// The end of edge `u32` of the branch at the node, for what the edge bound.
    Edge(NodeId, u32),
}

/// Where two states must agree on every owned name ([`Kernel::agree`]).
#[derive(Clone, Copy)]
enum Point<'c> {
    /// Two live edges into one join.
    Join,
    /// A loop's back edge, the body's end or a `continue`, against the
    /// entry of the loop `ctx`.
    Back(&'c LoopCtx),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Own {
    Held,
    /// Consumed, or not yet bound: nothing to release.
    Gone,
    /// Bound to a literal, or an owing name bound to a value made from no
    /// parts: nothing to release until a store replaces it, or a call that
    /// takes it by `modify` may have.
    Static,
}

/// Whether two paths under one name are equal or one is under the other.
/// The empty path is the whole name.
fn overlaps(a: &str, b: &str) -> bool {
    a.is_empty()
        || b.is_empty()
        || a == b
        || a.strip_prefix(b).is_some_and(|r| r.starts_with('.'))
        || b.strip_prefix(a).is_some_and(|r| r.starts_with('.'))
}

/// Whether skipping `r` skips `h`: equal, or `h` under `r`. One direction,
/// unlike [`overlaps`]: skipping `.line.text` still walks the rest of `.line`.
fn covers(r: &str, h: &str) -> bool {
    r == h || h.strip_prefix(r).is_some_and(|x| x.starts_with('.'))
}

/// What an alias reads out of: a name of this body, or module state.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Root {
    N(Name),
    G(String),
}

/// The place a borrow reads, resolved through every alias on its root, and
/// the name it was read through. A write through an alias ends neither it
/// nor any alias on its chain.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Alias {
    root: Root,
    /// The path a refusal spells, less the payloads on the way.
    path: String,
    /// The path with them, as a hole is spelled ([`Payload::Hole`]), where there
    /// are any.
    hole: Option<String>,
    via: Option<Name>,
    /// Whether the root is a slot no source names (`Builder::lends_owned`), so
    /// a refusal is worded by another place the alias may read.
    unnamed: bool,
}

impl Alias {
    /// The place's path as a hole is spelled.
    fn at(&self) -> &str {
        self.hole.as_deref().unwrap_or(&self.path)
    }

    /// The place `path` under this one, read through `via`.
    fn under(&self, path: &str, via: Name) -> Alias {
        let longer = |p: &String| [p, path].concat();
        Alias {
            root: self.root.clone(),
            path: longer(&self.path),
            hole: self.hole.as_ref().map(longer),
            via: Some(via),
            unnamed: self.unnamed,
        }
    }
}

/// The places an alias may read: one, or after a join each place an edge reads.
#[derive(Clone, Debug)]
struct Sources {
    first: Alias,
    more: Vec<Alias>,
}

impl Sources {
    fn one(first: Alias) -> Sources {
        let more = Vec::new();
        Sources { first, more }
    }

    fn iter(&self) -> impl Iterator<Item = &Alias> {
        std::iter::once(&self.first).chain(&self.more)
    }
}

/// The root name of a place and the path under it; `None` for module state.
pub fn root_of(p: &Place) -> Option<(Name, String)> {
    match root(p) {
        (Root::N(n), path) => Some((n, path)),
        (Root::G(_), _) => None,
    }
}

/// The root of a place and the path under it, spelled `.f` per field and
/// `.[]` per element or key.
pub fn root(p: &Place) -> (Root, String) {
    match p {
        Place::Name(n) => (Root::N(*n), String::new()),
        Place::Global(g) => (Root::G(g.clone()), String::new()),
        Place::Field(b, f) => {
            let (r, mut path) = root(b);
            path.push('.');
            path.push_str(f);
            (r, path)
        }
        Place::Elem(b, _) | Place::Key(b, _) => {
            let (r, mut path) = root(b);
            path.push_str(".[]");
            (r, path)
        }
    }
}

/// Whether `k` is `n` or a name `n` was read through.
fn chained(st: &State, n: Option<Name>, k: Name) -> bool {
    std::iter::successors(n, |n| st.alias(*n).and_then(|x| x.via)).any(|n| n == k)
}

/// Where a function hands its `modify` parameters back
/// ([`Kernel::params_filled`]).
const RETURNS: &str = "the function ends";

/// A path as a sentence spells it: `.[]` reads `[..]`, any index.
fn spell(path: &str) -> String {
    path.replace(".[]", "[..]")
}

/// A write point of one row, where the judgment ends the borrows that read
/// what the row writes.
enum Write<'s> {
    Store(&'s Place),
    Take(&'s Place),
    /// A value handed on, and whether a declared `consume` parameter takes
    /// it. It writes the name where the take moves it ([`Kernel::moves`]).
    Hand(&'s Val, bool),
    Release(Name),
    /// The callee may replace or free what the argument names.
    Modify(&'s Arg),
    /// The callee may store into these globals
    /// ([`crate::effects::writes_state`]).
    State(Vec<vyrn_frontend::ast::Name>),
}

/// Whether a store at `rel`, a path under a container's header, lands in an
/// element. An element store moves no header (`fieldstore.rs`).
pub fn in_element(rel: &str) -> bool {
    rel.starts_with(".[]")
}

/// Every write point of the row `s` in judgment order, without the rows of a
/// list inside `s`. The state walk and [`writes`] share it so they agree.
/// `frame` is the body's row in the effect judgment.
fn writes_of<'s>(
    s: &'s St,
    names: &[NameInfo],
    frame: Option<FnId>,
    state: &StateCallees,
) -> Vec<Write<'s>> {
    let mut w = match s {
        // A second name for a borrow reads it; nothing is handed on.
        St::Let(n, Rhs::Val(Val::Name(m)))
            if names[n.index()].borrow && names[m.index()].borrow =>
        {
            vec![]
        }
        St::Let(_, r) | St::Do { rhs: r, .. } => match r {
            Rhs::Val(v) => vec![Write::Hand(v, false)],
            Rhs::Make(_, vs) => vs.iter().map(|v| Write::Hand(v, false)).collect(),
            Rhs::Take(p) => vec![Write::Take(p)],
            Rhs::Call { args, kind, .. } => {
                let consumed = args.iter().filter(|(_, c)| *c == Capability::Consume);
                let modified = args.iter().filter(|(_, c)| *c == Capability::Modify);
                let state = writes_state_of(state, frame, r);
                (consumed.filter_map(|(a, _)| Some(Write::Hand(a.val()?, kind.declared()))))
                    .chain(modified.map(|(a, _)| Write::Modify(a)))
                    .chain((!state.is_empty()).then_some(Write::State(state)))
                    .collect()
            }
            Rhs::Read(_) | Rhs::Prim(..) => vec![],
        },
        St::Store { place, value, .. } => {
            let mut w = vec![Write::Hand(value, false), Write::Store(place)];
            if let Place::Key(_, k) = place {
                w.push(Write::Hand(k, false));
            }
            w
        }
        St::Drop(n, ..) | St::Row { name: n, .. } => vec![Write::Release(*n)],
        St::Return { value: Some(v), .. } => vec![Write::Hand(v, false)],
        St::Switch { on, consuming, .. } if *consuming => vec![Write::Hand(on, false)],
        _ => vec![],
    };
    let gs = release_state(crate::core::runs(s, names), frame, state);
    if !gs.is_empty() {
        w.push(Write::State(gs));
    }
    w
}

/// The globals the call row `r` may store into: its callee's.
fn writes_state_of(
    state: &StateCallees,
    frame: Option<FnId>,
    r: &Rhs,
) -> Vec<vyrn_frontend::ast::Name> {
    state_of(r.callees(), frame, state)
}

/// The globals the functions `runs` may store into, by the effect
/// judgment of the frame `frame`.
fn release_state<'c>(
    runs: impl IntoIterator<Item = &'c str>,
    frame: Option<FnId>,
    state: &StateCallees,
) -> Vec<vyrn_frontend::ast::Name> {
    state_of(runs, frame, state)
}

/// The globals calls of `callees` may store into, by the effect judgment of
/// the frame `frame`: the declared releases a row runs, or a call's callees.
fn state_of<'c>(
    callees: impl IntoIterator<Item = &'c str>,
    frame: Option<FnId>,
    state: &StateCallees,
) -> Vec<vyrn_frontend::ast::Name> {
    let mut gs = (callees.into_iter())
        .map(|c| crate::effects::writes_state(state, frame, c))
        .reduce(|mut gs, more| {
            gs.extend(more);
            gs
        })
        .unwrap_or_default();
    gs.sort_unstable();
    gs.dedup();
    gs
}

/// Whether a row of `ss` writes the place at `path` under `on` where the
/// judgment would end a borrow of it ([`writes_of`]), or a closure captures
/// it. The builder asks this to hoist a header. A write through `on` itself
/// counts only where it overlaps `path`; a write through another alias counts
/// wherever it lands.
///
/// A name `ss` binds by a read of `on`, or by a switch over one, counts as
/// `on`, and so may a borrow of a place bound outside `ss`. A store into an
/// element of `on` does not count ([`in_element`]), nor does a release or
/// `return` followed only by exits. A call that stores into module state
/// counts for any name, since a name does not record the global it reads;
/// for a global, only a call that `state` says stores into it. Before
/// `augment` holds the effect judgment `state` is empty, and `augment`
/// rebuilds every body where that could differ.
pub fn writes(
    ss: &[St],
    on: Root,
    path: &str,
    names: &[NameInfo],
    frame: Option<FnId>,
    state: &StateCallees,
) -> bool {
    walk_writes(ss, on, path, names, frame, state, false)
}

/// Whether a row of `ss` hands the place `path` under `on`, or a name that may
/// alias it, to a `modify` parameter, or a closure captures an alias: [`writes`]
/// counting only `modify` write points. The judgment ends every borrow of the
/// place there. A field beside it is another place.
pub fn modifies(ss: &[St], on: Root, path: &str, names: &[NameInfo]) -> bool {
    walk_writes(ss, on, path, names, None, &StateCallees::default(), true)
}

/// Whether a row of `ss` hands anything to a `modify` parameter.
pub fn lends(ss: &[St]) -> bool {
    ss.iter().any(|s| match s {
        St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } => args.iter().any(|(_, c)| *c == Capability::Modify),
        St::If { then, els, .. } => lends(then) || lends(els),
        St::Block { body, .. } | St::Loop { body, .. } => lends(body),
        St::Switch { arms, .. } => arms.iter().any(|a| lends(&a.body)),
        _ => false,
    })
}

fn walk_writes(
    ss: &[St],
    on: Root,
    path: &str,
    names: &[NameInfo],
    frame: Option<FnId>,
    state: &StateCallees,
    modify: bool,
) -> bool {
    let mut inside = Vec::new();
    ss.iter()
        .for_each(|s| crate::core::names_bound(s, &mut inside));
    let alias = match on {
        Root::N(n) => vec![n],
        Root::G(_) => Vec::new(),
    };
    let mut w = Writes {
        on,
        path,
        frame,
        state,
        alias,
        elem: Vec::new(),
        inside,
        names,
        depth: 0,
        modify,
    };
    w.list(ss)
}

struct Writes<'a> {
    on: Root,
    /// The place under `on` asked about; empty for the whole of it.
    path: &'a str,
    frame: Option<FnId>,
    state: &'a StateCallees,
    /// `on` where it is a name, and every borrow bound so far by a read of
    /// `on` or of one of these.
    alias: Vec<Name>,
    /// Those of `alias` that read inside an element of `on`.
    elem: Vec<Name>,
    inside: Vec<Name>,
    names: &'a [NameInfo],
    /// How many loops inside `ss` enclose the row being asked about.
    depth: usize,
    /// Whether only a `modify` argument is a write ([`modifies`]).
    modify: bool,
}

impl Writes<'_> {
    fn aliased(&self, r: &Root) -> bool {
        match r {
            Root::N(k) => self.alias.contains(k),
            Root::G(_) => *r == self.on,
        }
    }

    /// Whether a write rooted at `r` may land under `on`.
    fn under(&self, r: &Root) -> bool {
        self.aliased(r)
            || matches!(r, Root::N(k) if {
                let info = &self.names[k.index()];
                info.borrow && info.borrow_kind.is_none() && !self.inside.contains(k)
            })
    }

    /// Whether a write at `path` under `r` may land on the place asked about:
    /// through `on` itself, where the paths overlap, or through a name that
    /// may alias it. A store into an element moves no header ([`in_element`]).
    fn hits(&self, r: &Root, path: &str, store: bool) -> bool {
        if *r == self.on {
            return overlaps(self.path, path)
                && !(store && path.strip_prefix(self.path).is_some_and(in_element));
        }
        self.under(r)
            && !(store
                && (matches!(r, Root::N(k) if self.elem.contains(k))
                    || (self.aliased(r) && in_element(path))))
    }

    /// Whether `s` copies the elements of the place asked about back from a device, which writes the
    /// header of an array it only reads.
    fn brings_home(&self, s: &St) -> bool {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            return false;
        };
        let Rhs::Call { callee, args, .. } = rhs else {
            return false;
        };
        let hits = args.iter().any(|(a, _)| match a {
            Arg::Val(v) => matches!(v, Val::Name(k) if self.under(&Root::N(*k))),
            Arg::Place(p) => {
                let (r, path) = root(p);
                self.hits(&r, &path, false)
            }
        });
        let op = || prelude::intrinsic_op(callee).map(|o| &o.spec);
        hits && matches!(op(), Some(Spec::Away(Away::Home)))
    }

    fn list(&mut self, ss: &[St]) -> bool {
        let depth = self.depth;
        ss.iter().enumerate().any(|(i, s)| {
            let tail = matches!(s, St::Drop(..) | St::Row { .. } | St::Return { .. })
                && ss[i + 1..].iter().all(|t| match t {
                    St::Drop(..) | St::Row { .. } | St::Return { .. } | St::Trap => true,
                    St::Break { .. } => depth == 0,
                    _ => false,
                });
            !tail && self.st(s)
        })
    }

    fn st(&mut self, s: &St) -> bool {
        let hit = writes_of(s, self.names, self.frame, self.state)
            .into_iter()
            .any(|w| match w {
                Write::Modify(Arg::Val(v)) => matches!(v, Val::Name(k) if self.under(&Root::N(*k))),
                Write::Modify(Arg::Place(p)) => {
                    let (r, path) = root(p);
                    self.hits(&r, &path, false)
                }
                _ if self.modify => false,
                Write::Store(p) => {
                    let (r, path) = root(p);
                    self.hits(&r, &path, true)
                }
                Write::Take(p) => {
                    let (r, path) = root(p);
                    self.hits(&r, &path, false)
                }
                Write::Hand(v, _) => matches!((v, &self.on), (Val::Name(k), Root::N(n)) if k == n),
                Write::Release(k) => self.alias.contains(&k),
                Write::State(gs) => match &self.on {
                    Root::N(_) => true,
                    Root::G(g) => gs.iter().any(|w| **w == *g),
                },
            });
        if hit {
            return true;
        }
        if !self.modify && self.brings_home(s) {
            return true;
        }
        match s {
            St::Let(k, r) => {
                let from = match r {
                    Rhs::Read(p) => Some(root(p)),
                    Rhs::Val(Val::Name(j)) => Some((Root::N(*j), String::new())),
                    _ => None,
                };
                if let Some((r, path)) = from {
                    if self.aliased(&r) && self.names[k.index()].borrow {
                        self.alias.push(*k);
                        if matches!(r, Root::N(j) if self.elem.contains(&j)) || in_element(&path) {
                            self.elem.push(*k);
                        }
                    }
                }
                matches!(r, Rhs::Prim(Op::Closure(_), vs, _)
                    if vs.iter().any(|v| matches!(v, Val::Name(k) if self.alias.contains(k))))
            }
            St::If { then, els, .. } => {
                let t = self.list(then);
                t || self.list(els)
            }
            St::Block { body, .. } => self.list(body),
            St::Loop { body, .. } => {
                self.depth += 1;
                let w = self.list(body);
                self.depth -= 1;
                w
            }
            St::Switch { on, arms, .. } => {
                let over = matches!(on, Val::Name(k) if self.alias.contains(k));
                arms.iter().any(|a| {
                    // A binder read out of the scrutinee is its address
                    // whatever it holds ([`Kernel::read_out`]).
                    if over {
                        let names = self.names;
                        let binders = (a.binds.iter().filter(|b| names[b.index()].borrow))
                            .copied()
                            .chain(a.reads(on).iter().filter_map(|r| match r {
                                St::Let(b, _) => Some(*b),
                                _ => None,
                            }));
                        let binders: Vec<Name> = binders.collect();
                        if matches!(on, Val::Name(k) if self.elem.contains(k)) {
                            self.elem.extend(&binders);
                        }
                        self.alias.extend(binders);
                    }
                    self.list(&a.body)
                })
            }
            _ => false,
        }
    }
}

struct Kernel<'b> {
    body: &'b Body,
    state: &'b StateCallees,
    mode: Mode,
    missing: Vec<Missing>,
    /// Every refusal this body earns, in walk order, so the driver can merge
    /// with the checker's by binding and line.
    refusals: Vec<Refusal>,
    /// Whether a refused statement is stepped over. Only a body known to be
    /// refused is walked so, because the step copies the state per statement.
    recover: bool,
    /// The line of the statement being judged and its taker, recorded
    /// against every name it consumes.
    here: usize,
    /// Whether the statement being judged is a call that waits, so another task
    /// may store into module state before it ends.
    waits: bool,
    /// The statement being judged ([`NameInfo::stmt`]).
    stmt: NodeId,
    by: By,
    /// Where each part of the record literal being judged goes
    /// ([`NameInfo::fields`]), and the part being judged: its
    /// index plus one, or zero for none.
    made: Vec<String>,
    part: std::cell::Cell<usize>,
    takes: std::cell::Cell<Taker>,
    /// Whether the name consumed is leaving its scope rather than being
    /// taken. The report then records no taker; the enclosing `return` would
    /// otherwise lend it its words.
    ending: std::cell::Cell<bool>,
    /// Whether the taker is a builtin call, which disposes of a must-use
    /// value rather than moving it.
    builtin: bool,
    how: TookHow,
    /// The first take of each name on any path, for the per-binding memory
    /// report. It outlives the paths, unlike `State::taker`.
    took: std::cell::RefCell<Vec<Option<Took>>>,
    /// The names a `St::Row` already in the body reclaims, and the holes it
    /// walks around. With the [`Missing`] rows, the report can say
    /// "reclaimed at block exit".
    released: std::cell::RefCell<Vec<Option<Vec<String>>>>,
    loops: Vec<LoopCtx>,
    /// The `match` arms open around the statement, innermost last: site,
    /// index, binders. A binder still held at an exit inside the arm is the
    /// arm's row too: the emitters key that table by the arm, and no exit row
    /// can name an arm binder.
    arms: Vec<(NodeId, u32, Vec<Name>)>,
    /// The binders an arm binds as a read out of its scrutinee
    /// ([`vyrn_frontend::core::Arm::reads`]): an alias whether or not the value owns
    /// heap, because the emitter holds the payload's address.
    read_out: Vec<bool>,
    /// The names whose block has ended, which lost their taker there. A
    /// taker is read only for a row's operand ([`Kernel::stmt`]) or a name
    /// whose facts differ at a join ([`State::differs`]), so the check covers
    /// every read.
    ended: Vec<bool>,
    /// The names that hold a position in a place ([`vyrn_frontend::prelude::POSITIONS`]),
    /// each an alias of that place.
    positions: Vec<Name>,
    /// Whether the row before this one opened a region with an `else`.
    opened: bool,
    /// The names held where the innermost open region with an `else` began. The `else` has
    /// each of them, so none may lose its value in the region.
    outside: Vec<bool>,
    /// What takes a value of one of those: the name the row says, and its line.
    taken_out: std::cell::RefCell<Vec<(Name, usize)>>,
}

/// What took one name, for the memory report.
#[derive(Clone, Debug)]
pub struct Took {
    pub line: usize,
    /// The taker. The report words a `return` and a `drop` itself
    /// ([`Took::how`]).
    pub by: By,
    pub how: TookHow,
    /// For a must-use value a builtin call is the disposal, not a move.
    pub builtin: bool,
}

/// What takes the operands of the statement being judged. A refusal names
/// it by its [`Display`](std::fmt::Display), in the checker's words.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum By {
    /// A `let` of a value, or a store into a name the reader wrote.
    Binding(Arc<str>),
    /// The container temporary of a `for x in consume xs` loop.
    ForConsume,
    /// A `let` of a value into a compiler temporary.
    Value,
    /// A call, by the callee's spelling.
    Call(Arc<str>),
    /// A prefix `consume`.
    Consume,
    /// An array, map, record or variant literal.
    Literal,
    /// A store into a field (`f`), or a record literal's part (`R.f`).
    Field(Arc<str>),
    /// A store into module state.
    Global(Arc<str>),
    /// A store into an element or a key of a named container.
    Container(Arc<str>),
    /// A store into a place no written name roots.
    Store,
    Return,
    Match,
    /// A written `drop`.
    Drop,
    /// The release of a borrowed name, written or placed. Only
    /// [`Kernel::drop`] sets it, around its call of [`Kernel::alias_take`].
    Release,
    /// A read, an operation or a placed release: nothing takes.
    Nothing,
}

impl vyrn_frontend::rules::IntoHole for By {
    fn hole(&self) -> vyrn_frontend::rules::Hole {
        vyrn_frontend::rules::Hole::Text(self.to_string())
    }
}

impl std::fmt::Display for By {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            By::Binding(n) => write!(f, "the binding `{n}`"),
            By::ForConsume => f.write_str("the `for .. in consume` loop"),
            By::Value => f.write_str("a value"),
            By::Call(c) => write!(f, "`{c}(..)`"),
            By::Consume => f.write_str("`consume`"),
            By::Literal => f.write_str("a literal"),
            By::Field(p) => write!(f, "the field `{p}`"),
            By::Global(g) => write!(f, "module state `{g}`"),
            By::Container(n) => write!(f, "`{n}`"),
            By::Store => f.write_str("a store"),
            By::Return => f.write_str("a `return`"),
            By::Match => f.write_str("a `match`"),
            By::Drop => f.write_str("`drop`"),
            By::Release => f.write_str("a `drop`"),
            By::Nothing => Ok(()),
        }
    }
}

/// The constructs the report gives their own sentence; the rest are worded
/// by [`Took::by`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TookHow {
    Return,
    Drop,
    Other,
}

/// How a write is worded in a refusal: one that another task makes, where `waits`
/// holds, or this line's.
fn written(waits: bool) -> &'static str {
    match waits {
        true => "may be written by another task during this `await`",
        false => "is written here",
    }
}

/// The place that the result of `rhs` is a position in.
fn position_of(rhs: &Rhs) -> Option<Place> {
    let Rhs::Call {
        callee,
        kind: vyrn_frontend::core::Callee::Builtin | vyrn_frontend::core::Callee::Reserved,
        args,
        ..
    } = rhs
    else {
        return None;
    };
    if !vyrn_frontend::prelude::POSITIONS.contains(&callee.as_str()) {
        return None;
    }
    match &args.first()?.0 {
        Arg::Place(p) => Some(p.clone()),
        Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
        Arg::Val(Val::Lit(_)) => None,
    }
}

fn taker_of(rhs: &Rhs) -> Taker {
    match rhs {
        Rhs::Call { kind, .. } if kind.declared() => Taker::Declared,
        Rhs::Call { kind, .. } if kind.ctor() => Taker::Constructs,
        _ => Taker::Stores,
    }
}

/// How the taker of the statement being judged takes what it is handed; one
/// rule, which `movecheck` words differently for each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Taker {
    /// A parameter the author declared `consume`: it is PASSED to it.
    Declared,
    /// A builtin's sink, a store, a literal: the value is STORED into it.
    Stores,
    /// A variant constructor: the value is PUT INTO what it makes.
    Constructs,
    /// A `modify` parameter: the value is PASSED to it, and written.
    Modifies,
    /// A store into a part: the value is WRITTEN THROUGH it.
    Writes,
}

struct LoopCtx {
    entry: State,
    /// Each `break`'s state, in walk order, and at the same index its node.
    breaks: Vec<State>,
    break_sites: Vec<NodeId>,
    /// Every `continue`'s state, checked against the entry after the widen:
    /// a `continue` after the store that promotes a `Static` name is a back
    /// edge to the widened entry.
    continues: Vec<State>,
    bound_inside: Vec<Name>,
    /// Each store into a name inside the loop, in walk order: the name and
    /// where the reader wrote its target, `(line, col)`.
    stores: Vec<(Name, usize, usize)>,
}

pub fn check(body: &Body, state: &StateCallees) -> Result<(), Refusal> {
    run(body, state, Mode::Judge, false)
        .map(|_| ())
        .map_err(|mut rs| rs.remove(0))
}

/// What one placement run found: the releases owed and not placed, what took
/// each name, and which names a release already in the body reclaims.
pub struct Placement {
    pub missing: Vec<Missing>,
    pub took: Vec<Option<Took>>,
    pub released: Vec<Option<Vec<String>>>,
}

/// The releases the plan owes this body and did not place. `Err` holds every
/// refusal no placement repairs (a double free, a use after release).
/// `state` is the effect judgment's [`crate::effects::writes_state`] table.
pub fn placement(body: &Body, state: &StateCallees) -> Result<Placement, Vec<Refusal>> {
    match run(body, state, Mode::Place, false) {
        Ok(m) => Ok(m),
        // Refused: walk it again, stepping over each refused statement, so
        // the body states every mistake it has and not only the first.
        Err(one) => Err(match run(body, state, Mode::Place, true) {
            Ok(_) => one,
            Err(all) => all,
        }),
    }
}

fn run(
    body: &Body,
    state: &StateCallees,
    mode: Mode,
    recover: bool,
) -> Result<Placement, Vec<Refusal>> {
    let mut k = Kernel {
        body,
        state,
        mode,
        missing: Vec::new(),
        refusals: Vec::new(),
        recover,
        loops: Vec::new(),
        arms: Vec::new(),
        here: 0,
        waits: false,
        stmt: NodeId::NONE,
        by: By::Nothing,
        made: Vec::new(),
        part: std::cell::Cell::new(0),
        takes: std::cell::Cell::new(Taker::Stores),
        how: TookHow::Other,
        ending: std::cell::Cell::new(false),
        builtin: false,
        took: std::cell::RefCell::new(vec![None; body.names.len()]),
        released: std::cell::RefCell::new(vec![None; body.names.len()]),
        read_out: vec![false; body.names.len()],
        ended: vec![false; body.names.len()],
        positions: Vec::new(),
        opened: false,
        outside: Vec::new(),
        taken_out: std::cell::RefCell::new(Vec::new()),
    };
    let mut st = State::default();
    for p in &body.params {
        let i = &body.names[p.index()];
        // Ownership, not release: a `consume` record of `Int64`s is owned.
        if i.releases || !i.borrow || k.body.owes(*p).is_some() {
            st.set_own(*p, Own::Held);
        }
    }
    let walked = k.stmts(&body.stmts, &mut st);
    k.also(walked);
    if !st.ended {
        // The plan releases the parameters at the body's own block.
        let site = match body.stmts.first() {
            Some(St::Block { site, .. }) => *site,
            _ => NodeId::NONE,
        };
        let filled = k.params_filled(&st, RETURNS);
        k.also(filled);
        let live = k.leaving(&st);
        let ended = k.scope_end(&mut st, &live, End::Exit(Exit::Block, site));
        k.also(ended);
    }
    match k.refusals.is_empty() {
        true => Ok(Placement {
            missing: k.missing,
            took: k.took.into_inner(),
            released: k.released.into_inner(),
        }),
        // One write may end a position that a statement uses twice.
        false => {
            let mut said = vyrn_frontend::hash::QuickSet::default();
            (k.refusals).retain(|r| {
                said.insert((
                    r.diagnostic.line,
                    r.diagnostic.col,
                    r.diagnostic.message.clone(),
                ))
            });
            Err(k.refusals)
        }
    }
}

impl<'b> Kernel<'b> {
    /// Whether the body owns what `n` holds. Everything but
    /// a borrow is owned, including a heapless value and static data.
    fn owned(&self, n: Name) -> bool {
        let i = &self.body.names[n.index()];
        i.releases || !i.borrow
    }

    /// Whether a store of `value` into `place` releases a must-use value
    /// still there: a held name, a `modify` parameter's value, or a part that
    /// is no hole. A name bound to a value made from no parts is `Static` and
    /// holds none, and a write-back ([`Old::Transferred`]) keeps the old value
    /// in the new one.
    fn displaces_must_use(&self, st: &State, place: &Place, value: &Val, old: Old) -> bool {
        let linear = |n: &Name| self.body.names[n.index()].linear.is_some();
        let must_use = matches!(value, Val::Name(m) if linear(m))
            || matches!(place, Place::Name(n) if linear(n));
        must_use
            && old != Old::Transferred
            && match place {
                Place::Name(n) => {
                    st.own(*n) == Own::Held || self.body.names[n.index()].is_modify_param()
                }
                _ => {
                    old != Old::Nothing
                        && root_of(place).is_none_or(|(n, path)| {
                            !Self::holes_in(st, n, &path).contains(&String::new())
                        })
                }
            }
    }

    /// Whether a placed release of `n` would abandon a must-use temporary.
    fn abandoned(&self, n: Name) -> bool {
        let i = &self.body.names[n.index()];
        i.is_temp() && !i.for_consume && self.body.owes(n).is_some()
    }

    /// Whether a held `n` owes a release at an exit: it owns heap.
    fn releases(&self, n: Name) -> bool {
        self.body.names[n.index()].releases
    }

    /// Whether a take of `n` moves it. A value that owes a release always
    /// moves; one that owes none moves only into a `consume` parameter and is
    /// copied elsewhere.
    fn moves(&self, n: Name, consume: bool) -> bool {
        consume || !self.owned(n) || self.releases(n) || self.body.owes(n).is_some()
    }

    /// The must-use refusal of `n`, said at its binding, whichever path
    /// broke it: [`Rule::NeverDisposed`], or with `twice`
    /// [`Rule::DisposedTwice`].
    fn obligation(&self, n: Name, twice: bool) -> Refusal {
        let i = &self.body.names[n.index()];
        let declared = i.linear.as_ref().map_or("", |l| l.by.as_ref());
        let ([ty], [by]) = self.body.speech().say([&i.ty], [declared]);
        let a = match ty.starts_with(['A', 'E', 'I', 'O', 'U', 'a', 'e', 'i', 'o', 'u']) {
            true => "an",
            false => "a",
        };
        let s = self.src(n);
        if let Some(of) = &i.unreached {
            return Self::placed(
                self.refuse(i.line, rule!(LeftUnreached, s, of)),
                i.binder.as_ref(),
            );
        }
        let note = match declared {
            _ if i.is_temp() => rule!(OwedTemporary, ty),
            _ if s == "_" => rule!(OwedUnnamed, ty, release = "drop t"),
            d if vyrn_frontend::types::home_key(&i.ty).as_deref() == Some(d) => {
                rule!(OwedDeclared, ty, s)
            }
            _ => rule!(OwedHeld, by, ty, s),
        };
        let rule = match twice {
            true => rule!(DisposedTwice, s, a, ty),
            false => rule!(NeverDisposed, s, a, ty),
        };
        let d = Diagnostic::refusal(i.line, 0, "movecheck", rule).with_note(note.render());
        let r = Refusal {
            diagnostic: d.in_file(self.body.file.clone()),
            body: self.body.name.clone(),
        };
        Self::placed(r, i.binder.as_ref())
    }

    /// Marks `n` consumed and keeps its taker for the wording.
    fn gone(&self, st: &mut State, n: Name) {
        self.leaves_outside(n, n);
        st.set_own(n, Own::Gone);
        st.keep_holes(n, |_| false);
        let by = match self
            .part
            .get()
            .checked_sub(1)
            .and_then(|i| self.made.get(i))
        {
            Some(field) => By::Field(field.as_str().into()),
            None => self.by.clone(),
        };
        // A literal's part is stored into its field, whatever the statement.
        let takes = match self.part.get() {
            0 => self.takes.get(),
            _ => Taker::Stores,
        };
        let key = (self.stmt, n);
        let named = self.body.ends.get(&key).copied();
        let spelled = named.or_else(|| self.body.consumed.get(&key).copied());
        let copy = named.map(Spelled::copy);
        st.set_taker(n, Some((self.here, by.clone(), takes, spelled, copy)));
        // The report's copy, one per binding across paths. A placed release
        // or scope end takes nothing, and a rebind clears the row, so the row
        // is the last take not followed by a rebind.
        if by != By::Nothing && !self.ending.get() {
            self.took.borrow_mut()[n.index()] = Some(Took {
                line: self.here,
                by,
                how: self.how,
                builtin: self.builtin,
            });
        }
    }

    /// Notes that `n`, or a part of it, loses its value, for the region with an `else` it
    /// stands outside of. The row that takes it says `said`.
    fn leaves_outside(&self, n: Name, said: Name) {
        let outside = self.outside.get(n.index()) == Some(&true);
        let mut taken = self.taken_out.borrow_mut();
        if outside && self.releases(n) && !taken.iter().any(|(t, _)| *t == said) {
            taken.push((said, self.here));
        }
    }

    /// The body of a region with an `else`.
    fn undoable(&mut self, body: &[St], st: &mut State, end: End) -> Result<(), Refusal> {
        let held = (0..self.body.names.len()).map(|i| st.own(Name(i as u32)) != Own::Gone);
        let around = std::mem::replace(&mut self.outside, held.collect());
        let before = self.taken_out.take();
        let walked = self.stmts_at(body, st, end);
        self.outside = around;
        for (n, line) in self.taken_out.replace(before) {
            if guard!(ElseTakes, true) {
                let r = self.refuse(line, rule!(ElseTakes, name = self.src(n)));
                self.refusals.push(r);
            }
        }
        walked
    }

    /// Clears the report's taker of `n`, which holds a value of its own.
    fn rebound(&self, n: Name) {
        self.took.borrow_mut()[n.index()] = None;
    }

    /// Like [`Kernel::gone`], but nothing took `n`: a later mention of it is
    /// an unbound name, not a use after a take.
    fn unbind(&self, st: &mut State, n: Name) {
        st.set_own(n, Own::Gone);
        st.keep_holes(n, |_| false);
        st.set_taker(n, None);
    }

    /// Whether `n` is gone by a take this body made. A heapless name with no
    /// taker was never bound (a `match`'s unit result, an arm's temporary).
    fn used_up(&self, st: &State, n: Name) -> bool {
        st.own(n) == Own::Gone && (self.releases(n) || st.taker(n).is_some())
    }

    /// The name a refusal quotes: for a temporary minted for a read of a
    /// place, the path the reader wrote ([`NameInfo::path`]);
    /// otherwise the source spelling. No program contains `@borrow`.
    fn src(&self, n: Name) -> &str {
        let i = &self.body.names[n.index()];
        i.path.as_deref().unwrap_or(&i.source)
    }

    fn info(&self, n: Name) -> String {
        let i = &self.body.names[n.index()];
        format!("`{}` (line {})", i.source, i.line)
    }

    fn borrowed(&self, n: Name) -> bool {
        self.body.names[n.index()].borrow
    }

    /// Whether `n` is a payload binder read out of a scrutinee the frame
    /// owns. Its payload is the frame's to hand on (`vyxProcessElem` in
    /// `std/vyx.vyrn`), and the name it is handed to reads nothing.
    fn gives(&self, st: &State, n: Name) -> bool {
        self.read_out[n.index()]
            && matches!(st.alias(n),
                Some(Alias { via: Some(m), .. }) if self.owned(*m))
    }

    /// A payload binder handed on, or its part at `under` taken, leaves a
    /// hole in the scrutinee, which the scrutinee's release walks around. The
    /// hand-off takes the value apart, so it is refused where another module
    /// declares the release ([`vyrn_frontend::declared::hole_walk`]).
    fn leaves_payload(&self, st: &mut State, n: Name, under: &str) -> Result<(), Refusal> {
        let payload = match &self.body.names[n.index()].payload {
            None => return Ok(()),
            Some(Payload::Sealed(t)) => {
                let what = format!("handing `{}` on", self.src(n));
                let t = self.body.spelled(t);
                return Err(self.refuse(self.here, rule!(TakenApart, what, t)));
            }
            Some(Payload::Hole(p)) => p,
        };
        let Some(Alias {
            root: Root::N(r),
            path,
            ..
        }) = st.alias(n)
        else {
            return Ok(());
        };
        let (r, hole) = (*r, format!("{path}{payload}{under}"));
        let dead: Vec<(Name, String)> = (st.aliases())
            .filter(|(k, x)| {
                *k != n
                    && x.root == Root::N(r)
                    && overlaps(x.at(), &hole)
                    && !self.copied(*k)
                    && !chained(st, Some(n), *k)
            })
            .map(|(k, x)| (k, self.alias_text(x)))
            .collect();
        self.bury(st, dead, false, || self.src(r).to_string());
        if !st.holes(r).contains(&hole) {
            self.leaves_outside(r, n);
            st.hole_taken((r, hole.clone(), self.here, Vec::new()));
            st.add_hole(r, hole);
        }
        Ok(())
    }

    /// The first payload binder live in `st` that reads the hole `h` of `n`.
    fn payload_binder(&self, st: &State, n: Name, h: &str) -> Option<Name> {
        (st.aliases())
            .filter_map(|(b, a)| match (&self.body.names[b.index()].payload, a) {
                (
                    Some(Payload::Hole(p)),
                    Alias {
                        root: Root::N(r),
                        path,
                        ..
                    },
                ) if *r == n && format!("{path}{p}") == h => Some(b),
                _ => None,
            })
            .min()
    }

    /// A payload hole one arm left is a hole on every arm of the switch: the
    /// other arms hold another variant, whose release never reaches it.
    fn mirror_payloads(&self, entry: &State, on: &Val, arms: &[Arm], outs: &mut [State]) {
        let Val::Name(s) = on else {
            return;
        };
        let (root, prefix) = match entry.alias(*s) {
            Some(Alias {
                root: Root::N(r),
                path,
                ..
            }) => (*r, path.clone()),
            Some(_) => return,
            None => (*s, String::new()),
        };
        let mut left: Vec<String> = Vec::new();
        for (arm, out) in arms.iter().zip(outs.iter()) {
            for b in &arm.binds {
                if let Some(Payload::Hole(p)) = &self.body.names[b.index()].payload {
                    let h = format!("{prefix}{p}");
                    if out.holes(root).contains(&h) {
                        left.push(h);
                    }
                }
            }
        }
        for out in outs.iter_mut().filter(|o| o.own(root) == Own::Held) {
            for h in &left {
                if !out.holes(root).contains(h) {
                    out.add_hole(root, h.clone());
                }
            }
        }
    }

    /// The alias a binding of `p` would be, resolved through every alias on
    /// its root: after `let mt = h.meta`, `mt[0]` reads `h.meta.[]`.
    fn src_of(&self, st: &State, p: &Place) -> Alias {
        self.srcs_of(st, p).first
    }

    /// Every alias a binding of `p` would be: one a place its root may read.
    fn srcs_of(&self, st: &State, p: &Place) -> Sources {
        let (root, path) = root(p);
        let of = |root, path, via| {
            Sources::one(Alias {
                root,
                path,
                hole: None,
                via,
                unnamed: via.is_some_and(|n| self.slot(n)),
            })
        };
        let n = match root {
            Root::N(n) => n,
            Root::G(_) => return of(root, path, None),
        };
        let Some(reads) = st.reads(n) else {
            return of(root, path, Some(n));
        };
        Sources {
            first: reads.first.under(&path, n),
            more: reads.more.iter().map(|a| a.under(&path, n)).collect(),
        }
    }

    /// Whether `n` is a slot `Builder::lends_owned` made.
    fn slot(&self, n: Name) -> bool {
        (self.body.names[n.index()].binding).is_some_and(NodeId::is_made)
    }

    /// The source of an alias, spelled for a refusal: `h.meta`, `xs[..]`.
    fn src_text(&self, st: &State, n: Name) -> String {
        match st.alias(n) {
            Some(a) => self.alias_text(a),
            None => self.src(n).to_string(),
        }
    }

    fn alias_text(&self, a: &Alias) -> String {
        format!("{}{}", self.root_text(&a.root), spell(&a.path))
    }

    /// The place `a` reads as the program can write it. `w.a` names no field where
    /// `a` is one of a payload of `w`, so such a place is spelled through the
    /// nearest name on the way: `p.a` after `Box(p, _) =>`.
    fn source_text(&self, st: &State, a: &Alias) -> String {
        let up = |v: &Name| st.alias(*v).and_then(|b| b.via);
        let mut names = std::iter::successors(a.via.filter(|_| a.hole.is_some()), up);
        let near = names.find_map(|v| {
            let info = &self.body.names[v.index()];
            let written = Some(&info.source).filter(|s| !s.starts_with('@'));
            let from = st.alias(v).map_or("", |b| &b.path);
            let rest = a.path.strip_prefix(from)?;
            Some(format!(
                "{}{}",
                info.path.as_ref().or(written)?,
                spell(rest)
            ))
        });
        near.unwrap_or_else(|| self.alias_text(a))
    }

    fn root_text(&self, r: &Root) -> String {
        match r {
            Root::N(m) => self.src(*m).to_string(),
            Root::G(g) => self.body.spelled(g).to_string(),
        }
    }

    /// A callee as the reader spelled it. An impl method is named by its
    /// protocol member, so an instance and the generic body word one refusal
    /// alike.
    fn callee_text<'c>(&'c self, callee: &'c str) -> &'c str {
        let member = vyrn_frontend::types::impl_method_member(callee).unwrap_or(callee);
        self.body.spelled(member.trim_start_matches('@'))
    }

    /// A place, spelled for a refusal: `t.xs`, `xs[..]`.
    fn place_text(&self, p: &Place) -> String {
        match p {
            Place::Name(n) => self.src(*n).to_string(),
            Place::Global(g) => self.body.spelled(g).to_string(),
            Place::Field(b, f) => format!("{}.{f}", self.place_text(b)),
            Place::Elem(b, _) | Place::Key(b, _) => format!("{}[..]", self.place_text(b)),
        }
    }

    /// Ends every alias that reads a place overlapping the one `w` writes
    /// ([`overlaps`]), less the chain the write goes through. A copying take
    /// writes nothing; a store into a binding writes its own slot; a store
    /// into an element ends no header a `while` walks ([`in_element`]). A
    /// `modify` argument writes what it reads and ends a walked borrow
    /// whatever it holds.
    fn end(&self, st: &mut State, w: Write) {
        self.end_by(st, w, false);
    }

    /// Ends every borrow of the globals `gs`, which another task may write during a wait
    /// where `waits` holds.
    fn end_state(&self, st: &mut State, gs: &[vyrn_frontend::ast::Name], waits: bool) {
        for g in gs {
            let whole = Arg::Place(Place::Global(g.to_string()));
            self.end_by(st, Write::Modify(&whole), waits);
        }
    }

    /// [`Kernel::end`] for a write that another task makes during a wait, where
    /// `waits` holds.
    fn end_by(&self, st: &mut State, w: Write, waits: bool) {
        // A call that may store into a global writes the whole of it, as a
        // `modify` argument naming it would: the judgment names no place
        // under a global.
        if let Write::State(gs) = w {
            return self.end_state(st, &gs, self.waits);
        }
        let name;
        let p = match w {
            Write::Store(p) | Write::Take(p) => p,
            Write::Hand(Val::Name(n), consume)
                if self.owned(*n) && st.alias(*n).is_none() && self.moves(*n, consume) =>
            {
                name = Place::Name(*n);
                &name
            }
            Write::Release(n) | Write::Modify(&Arg::Val(Val::Name(n))) => {
                name = Place::Name(n);
                &name
            }
            Write::Modify(Arg::Place(p)) => p,
            Write::Hand(..) | Write::Modify(_) | Write::State(_) => return,
        };
        let by_call = matches!(w, Write::Modify(_));
        let store = matches!(w, Write::Store(_));
        let (targets, whole) = match p {
            Place::Name(n) if !by_call => {
                let a = Alias {
                    root: Root::N(*n),
                    path: String::new(),
                    hole: None,
                    unnamed: false,
                    via: None,
                };
                (Sources::one(a), Some(*n))
            }
            _ => (self.srcs_of(st, p), None),
        };
        // A write through an alias is that alias's own, and its chain's.
        let first = root_of(p).map(|(n, _)| n);
        let dead: Vec<(Name, String)> = (st.aliases())
            .filter(|(k, x)| {
                let info = &self.body.names[k.index()];
                let copied = self.copied(*k) && !(by_call && info.walked.is_some());
                let written = targets.iter().any(|a| {
                    let element = store
                        && info.walked == Some(Walk::While)
                        && a.path.strip_prefix(x.path.as_str()).is_some_and(in_element);
                    // A write of one element moves none, so each position holds.
                    let kept = self.positions.contains(k)
                        && (a.path.strip_prefix(x.path.as_str())).is_some_and(|r| r.contains('['));
                    x.root == a.root && !element && !kept && overlaps(&x.path, &a.path)
                });
                !copied && written && !chained(st, first, *k)
            })
            .map(|(k, x)| (k, self.source_text(st, x)))
            .collect();
        // Spelled as the reader wrote it: `t.xs[..]`, not `t.xs[][..]`.
        self.bury(st, dead, waits, || match whole {
            Some(n) => self.src(n).to_string(),
            None => self.alias_text(&targets.first),
        });
    }

    /// Whether `n` holds a copy: an owned name aliases nothing, but a payload
    /// binder is the payload's address ([`Kernel::read_out`]), and a position
    /// means nothing without its place ([`Kernel::positions`]).
    fn copied(&self, n: Name) -> bool {
        self.owned(n) && !self.read_out[n.index()] && !self.positions.contains(&n)
    }

    /// Ends the aliases `dead`, each beside the place it reads, at a write here of
    /// the place spelled `what`. One ended before stays ended there.
    fn bury(
        &self,
        st: &mut State,
        dead: Vec<(Name, String)>,
        waits: bool,
        what: impl FnOnce() -> String,
    ) {
        if dead.is_empty() {
            return;
        }
        let what = what();
        for (k, src) in dead {
            if st.dead(k).is_none() {
                st.set_dead(k, Some((self.here, what.clone(), src, waits)));
            }
        }
    }

    /// Records a release the plan owes on the path `st`. The row runs where
    /// it is recorded, so the module state its declared releases store into
    /// is written there ([`writes_of`] for a row already in the body).
    fn owe(&mut self, st: &mut State, m: Missing) {
        let runs = &self.body.names[m.name.index()].runs;
        let gs = release_state(runs.iter().map(String::as_str), self.body.id, self.state);
        self.end(st, Write::State(gs));
        // The value is gone after the row, as after a `St::Drop`. Where its own
        // scope ends, only a name bound before it is read again.
        let outlives = |k: Name| match m.kind {
            MissingKind::Edge { .. } => true,
            MissingKind::Exit if matches!(m.exit, Exit::Return | Exit::Try) => false,
            MissingKind::Exit | MissingKind::ArmBinder { .. } => k.index() < m.name.index(),
            MissingKind::EdgePlace { .. } | MissingKind::Store | MissingKind::Drop => false,
        };
        if (st.aliases()).any(|(k, a)| a.root == Root::N(m.name) && outlives(k)) {
            self.end(st, Write::Release(m.name));
        }
        self.missing.push(m);
    }

    /// Refuses a call that is handed a `modify` or `consume` argument and, at
    /// another position, a place overlapping it ([`overlaps`], through every
    /// alias): the callee could write or free the one and read the other. A
    /// `modify` argument is compared with every other argument; two `consume`
    /// positions are the take rule's, since the second take is refused. A
    /// part a `take` moved out needs no comparison: while its hole is open,
    /// the reads of the rest of the call refuse the whole name and an
    /// overlapping place first (`WHOLE_WITH_HOLE`, `READ_IN_HOLE`). A
    /// rebuilding builtin's receiver (`write_back`) is put back, not consumed
    /// ([`Kernel::take_arg`]).
    fn exclusive(
        &self,
        st: &State,
        callee: &str,
        args: &[(Arg, Capability)],
        write_back: bool,
    ) -> Result<(), Refusal> {
        let place = |a: &Arg| match a {
            Arg::Place(p) => Some(self.srcs_of(st, p)),
            Arg::Val(Val::Name(n)) => Some(self.srcs_of(st, &Place::Name(*n))),
            Arg::Val(_) => None,
        };
        let exclusive = (args.iter().enumerate()).filter(|(i, (_, c))| match c {
            Capability::Modify => true,
            Capability::Consume => !(write_back && *i == 0),
            Capability::Read => false,
        });
        for (i, (a, cap)) in exclusive {
            let Some(at) = place(a) else {
                continue;
            };
            let meets =
                |o: &Alias| (at.iter()).any(|a| o.root == a.root && overlaps(&o.path, &a.path));
            let overlap = (args.iter().enumerate()).find(|(j, (b, c))| {
                guard!(
                    ConsumedAndPassed,
                    *j != i
                        && (*cap == Capability::Modify || *c != Capability::Consume)
                        && !matches!(b, Arg::Val(Val::Name(n)) if self.positions.contains(n))
                        && place(b).is_some_and(|b| b.iter().any(meets))
                )
            });
            let Some((_, (b, _))) = overlap else {
                continue;
            };
            if *cap == Capability::Modify {
                let (path, fname) = (self.arg_text(st, a), self.callee_text(callee));
                let root = match a {
                    Arg::Place(p) => self.root_text(&root(p).0),
                    _ => path.clone(),
                };
                let r = rule!(ModifyAliased, path, fname, root);
                return Err(self.refuse(self.here, r));
            }
            let (s, o) = (self.arg_text(st, a), self.arg_text(st, b));
            let by = &self.by;
            let r = self.refuse(self.here, rule!(ConsumedAndPassed, s, by, o));
            let (r, fix) = match a {
                Arg::Val(Val::Name(n)) if st.alias(*n).is_none() => {
                    (self.on(self.stmt, *n, r), self.copy_at(*n))
                }
                Arg::Val(Val::Name(n)) => (self.on(self.stmt, *n, r), None),
                _ => (r, None),
            };
            return Err(Self::fixed(r, fix));
        }
        Ok(())
    }

    /// An argument, spelled for a refusal.
    fn arg_text(&self, st: &State, a: &Arg) -> String {
        match a {
            Arg::Place(p) => self.place_text(p),
            Arg::Val(Val::Name(n)) => self.src_text(st, *n),
            Arg::Val(_) => String::new(),
        }
    }

    /// Refuses an argument that reads a global the call `call` may store into. The
    /// callee reads its arguments until it returns, so its store into the global ends
    /// the borrow while it is still read, as it does for a `for` over the global. An
    /// argument the callee only reads, and before its first wait
    /// ([`StateCall::held`](vyrn_frontend::own::StateCall::held)), is read before another
    /// task runs, so only the callee's own stores end its borrow.
    fn state_args(
        &self,
        st: &State,
        args: &[(Arg, Capability)],
        targets: &[Target],
        call: &vyrn_frontend::own::StateCall,
    ) -> Result<(), Refusal> {
        let ended = |gs: &[vyrn_frontend::ast::Name], waits: bool| {
            let mut after = st.clone();
            self.end_state(&mut after, gs, waits);
            after
        };
        let after = ended(&call.stores, self.waits);
        let held = call.held.as_deref().filter(|_| self.waits);
        let early = held.map(|held| (held, ended(&call.own, false)));
        let what = format!("read by {}", self.by);
        for (i, (a, cap)) in
            (args.iter().enumerate()).filter(|(_, (_, c))| *c != Capability::Consume)
        {
            // A `modify` argument goes back into the state when the call returns.
            let early = early.as_ref().filter(|_| *cap != Capability::Modify);
            let lent = early.filter(|(held, _)| {
                let slot = crate::held::slot(targets, args.len(), i);
                crate::held::taken(held.iter().map(|h| h.0), slot).is_some_and(|p| !held[p].1)
            });
            let (after, gs, waits) = match lent {
                Some((_, after)) => (after, &call.own, false),
                None => (&after, &call.stores, self.waits),
            };
            let n = match a {
                Arg::Val(Val::Name(n)) => *n,
                Arg::Place(p) => match root(p) {
                    (Root::N(n), _) => n,
                    (Root::G(g), _) if guard!(StateRead, gs.iter().any(|w| **w == *g)) => {
                        let s = self.place_text(p);
                        let place = self.body.spelled(&g);
                        let here = self.here;
                        let written = written(waits);
                        let r = rule!(StateRead, place, written, s, here, what = &what);
                        return Err(self.refuse(self.here, r));
                    }
                    (Root::G(_), _) => continue,
                },
                Arg::Val(_) => continue,
            };
            self.alias_read(after, n, &what)?;
        }
        Ok(())
    }

    fn ends(&self, st: &mut State, s: &St) {
        for w in writes_of(s, &self.body.names, self.body.id, self.state) {
            self.end(st, w);
        }
    }

    /// Refuses a read of an alias whose place was written since, at the write,
    /// in the checker's two-line form.
    fn alias_read(&self, st: &State, n: Name, what: &str) -> Result<(), Refusal> {
        let Some((l, place, src, waits)) = st.dead(n).filter(|_| guard!(AliasRead, true)) else {
            return Ok(());
        };
        // A value read through a position ends where the position does.
        let given = self.positions.contains(&n)
            || self
                .positions
                .iter()
                .any(|p| st.dead(*p).is_some_and(|d| d.0 == *l))
                && self.src(n).starts_with('@');
        if given {
            return Err(self.refuse(*l, rule!(GivenPlaceChanged, place)));
        }
        // The way out copies the place the alias reads, where it was bound.
        let at = self.body.names[n.index()].line;
        let (s, here) = (self.src(n), self.here);
        // An operand that is the written place itself ([`Builder::settle`]).
        let info = &self.body.names[n.index()];
        let operand = info.source.starts_with('@') && matches!(info.read_from, ReadFrom::Name(_));
        if operand && s == place.as_str() && guard!(OperandChanged, true) {
            let r = self.refuse(at, rule!(OperandChanged, s, what));
            let r = self.on(self.body.names[n.index()].stmt, n, r);
            return Err(Self::fixed(r, self.copy_at_binding(n)));
        }
        let written = written(*waits);
        // Only a lambda's capture of module state has the state's own name
        // ([`crate::core`]'s `lent_state`), and a copy written there would run per call.
        let own = self.body.spelled(&info.source) == place.as_str();
        if info.read_from == ReadFrom::Module && !info.bound_by_let && own {
            let by = &self.by;
            return Err(self.refuse(*l, rule!(StateCaptured, place, written, here, by)));
        }
        let r = self.refuse(*l, rule!(AliasRead, place, written, s, here, what, src, at));
        Err(Self::fixed(r, self.copy_at_binding(n)))
    }

    /// Refuses a take of an alias, since the place it reads owns the buffer.
    /// Worded per exit as `movecheck.rs` words it.
    fn alias_take(&self, st: &State, n: Name, write_back: bool) -> Refusal {
        let (mut s, src, by) = (self.src(n), self.src_text(st, n), &self.by);
        let (ret, by_call) = (*by == By::Return, matches!(by, By::Call(_)));
        // A temporary is named by the place it reads when the reader can see
        // it (`sink(if c { d.title } else { "" })`); an element or another
        // temporary is quoted in the sentence below instead.
        if s.starts_with('@') && !src.starts_with('@') && !src.contains("[..]") {
            s = &src;
        }
        // Module state read whole: the module-state sentence.
        if let Some(Alias {
            root: Root::G(g),
            path,
            ..
        }) = st.alias(n)
        {
            if path.is_empty() {
                // Only a return has a way out: the caller gets a copy.
                let g = self.body.spelled(g);
                let r = match by_call {
                    _ if ret => rule!(ReturnedModuleState, s = g),
                    true => rule!(ModuleStatePassed, g, by),
                    false => rule!(ModuleStateConsumed, g, by),
                };
                let refusal = self.refuse_on(n, r, Vec::new());
                return if ret {
                    self.copying(n, refusal)
                } else {
                    refusal
                };
            }
            // A projection of module state is module state; the only way out
            // is the copy.
            let r = match ret {
                true => rule!(ReturnedModuleState, s),
                false => rule!(TakenModuleState, may_not = self.may_not(s), s),
            };
            return self.copying(n, self.refuse_on(n, r, Vec::new()));
        }
        // A loop variable is worded as the loop variable, not its element.
        if let Some(of) = &self.body.names[n.index()].loop_var {
            return self.param_take(n, &BorrowKind::LoopVar { of: of.clone() });
        }
        // A borrowed root is worded by its declaration (a `read` or `modify`
        // parameter, a loop variable), where the way out is written. An owned
        // root, a `drop` and an unnamed temporary keep the place's sentence.
        if *by != By::Release && !write_back && !s.starts_with('@') {
            // The nearest name on the chain: `p.name` in `for p in ps` is a
            // loop variable however the parameter behind `ps` was declared.
            let mut m = st.alias(n).and_then(|a| a.via);
            let root = match st.alias(n) {
                Some(Alias {
                    root: Root::N(r), ..
                }) => Some(*r),
                _ => None,
            };
            while let Some(k) = m.or(root) {
                let info = &self.body.names[k.index()];
                if let Some(b) = &info.borrow_kind {
                    return self.param_take(n, b);
                }
                if let Some(of) = &info.loop_var {
                    return self.param_take(n, &BorrowKind::LoopVar { of: of.clone() });
                }
                if m.is_none() {
                    break;
                }
                m = st.alias(k).and_then(|a| a.via);
            }
        }
        // Only an unnamed temporary keeps the place in the sentence; for any
        // other name the menu's `.copy()` names the place.
        let what = if s.starts_with('@') {
            format!("read out of `{src}`, a place that owns it")
        } else {
            "read out of a place that owns it".to_string()
        };
        let minted = self.body.names[n.index()].path.is_some();
        // A named binding a call takes is refused at the binding, so the
        // `.copy()` lands where the read is. A minted name has no binding.
        if write_back && by_call && !minted {
            let here = self.here;
            let at = self.body.names[n.index()].line;
            let r = self.refuse(at, rule!(RebuiltBorrow, s, src, here, by));
            let r = self.on(self.body.names[n.index()].stmt, n, r);
            return Self::fixed(r, self.copy_at_binding(n));
        }
        // A `drop` names no place: both ways out are about the binding.
        if *by == By::Release {
            // In `movecheck::Borrow::what`'s words: a second name for a
            // parameter where the alias reads one (`let ops = self.ops` in a
            // `read self` method, `examples/mustuse_abandoned.vyrn`).
            let kind = match st.alias(n) {
                Some(Alias {
                    root: Root::N(m), ..
                }) => self.body.names[m.index()]
                    .borrow_kind
                    .as_ref()
                    .map(|b| b.what(s)),
                _ => None,
            }
            .unwrap_or_else(|| "read out of a place that owns it".to_string());
            return self.refuse_on(n, rule!(DroppedBorrow, s, kind), Vec::new());
        }
        // An export's return: `wasi-min.js` frees every String an export
        // hands back, so the copy is the one way out.
        // [`Kernel::param_take`] says the same for a parameter.
        if ret && self.body.export {
            let more = vec![rule!(CopyForJs, s)];
            let r = self.refuse_on(n, rule!(ReturnedToJs, s, what), more);
            return self.copying(n, r);
        }
        // The clause [`Kernel::param_take`] and the checker use for a
        // return: the exit is wrong, not the read.
        let r = match ret {
            true => rule!(ReturnedBorrow, s, what),
            false => rule!(TakenBorrow, may_not = self.may_not(s), what),
        };
        let more = self.place_fixes(st, n);
        let copy = !more.is_empty();
        let refusal = self.refuse_on(n, r, more);
        if copy {
            self.copying(n, refusal)
        } else {
            refusal
        }
    }

    /// The ways out of a take of a place read, in `movecheck::Borrow::fixes`'s
    /// words: first the take, which allocates nothing, where this
    /// frame owns the root; then the copy. Empty for a temporary with neither
    /// a path nor a readable place, whose refusal quotes the place.
    fn place_fixes(&self, st: &State, n: Name) -> Vec<Rule> {
        let own_name = self.src(n).to_string();
        let read = self.src_text(st, n);
        let path = match &self.body.names[n.index()].path {
            Some(p) => p.clone(),
            // An unnamed temporary is spelled by the place it reads.
            None if own_name.starts_with('@')
                && !read.starts_with('@')
                && !read.contains("[..]") =>
            {
                read
            }
            None if own_name.starts_with('@') => return Vec::new(),
            None => own_name,
        };
        let path = &path;
        // An element has no take (`check_take` refuses one), so for a declared
        // `consume` taker the menu names copy and `swapRemove` instead
        // (`movecheck::refuse_projected_arg`), and for any other taker copy
        // alone. Only an element path has `[`; an alias's path has `.[]`
        // where the reader's text has none (`b.name` after `let b = ps[1]`).
        let element = path.contains('[') || st.alias(n).is_some_and(|a| a.path.contains(".[]"));
        let root = match st.alias(n) {
            Some(Alias {
                root: Root::N(m), ..
            }) if self.body.names[n.index()].path.is_some() || self.src(n).starts_with('@') => {
                self.src(*m)
            }
            _ => path.as_str(),
        };
        if self.takes.get() == Taker::Declared && path.contains('[') {
            let container = vyrn_frontend::project::element_container(path);
            return vec![rule!(CopyForCallee, path), rule!(SwapRemove, container)];
        }
        let takeable = root != path && !element && self.root_owns(st, n);
        let mut fixes = Vec::new();
        if takeable {
            fixes.push(rule!(ConsumePrefix, path, root));
        }
        fixes.push(rule!(CopyBoth, path));
        fixes
    }

    /// Whether this frame owns the root of the place `n` reads, so a prefix
    /// take is an answer rather than a second refusal.
    fn root_owns(&self, st: &State, n: Name) -> bool {
        matches!(
            st.alias(n),
            Some(Alias { root: Root::N(m), .. })
                if self.body.names[m.index()].borrow_kind.is_none()
        )
    }

    /// `<name> may not be <verb> <taker>` for every refusal that names a
    /// taker, with the [`Taker`]'s verb in `movecheck`'s words (#501).
    fn may_not(&self, s: &str) -> String {
        let by = &self.by;
        if *by == By::Literal {
            // A record literal's part names its field; an array, map or
            // variant has none and is "the literal".
            return match self
                .part
                .get()
                .checked_sub(1)
                .and_then(|i| self.made.get(i))
            {
                Some(field) => {
                    let field = By::Field(field.as_str().into());
                    format!("`{s}` may not be stored into {field}")
                }
                None => format!("`{s}` may not be stored into the literal"),
            };
        }
        if *by == By::Consume {
            return format!("`{s}` may not be consumed");
        }
        if !matches!(by, By::Call(_)) && self.takes.get() != Taker::Writes {
            return format!("`{s}` may not be stored into {by}");
        }
        match self.takes.get() {
            Taker::Declared => {
                format!("`{s}` may not be passed to a `consume` parameter via {by}")
            }
            Taker::Constructs => format!("`{s}` may not be put into {by}"),
            Taker::Stores => format!("`{s}` may not be stored into {by}"),
            Taker::Writes => format!("`{s}` may not be written through {by}"),
            Taker::Modifies => format!("`{s}` may not be passed to a `modify` parameter via {by}"),
        }
    }

    /// The refusal of `rule` at `line`.
    fn refuse(&self, line: usize, rule: Rule) -> Refusal {
        self.refuse_with(line, rule, Vec::new())
    }

    /// The refusal of `rule` at `line`, with the ways out `more` under the
    /// row's own ([`crate::rules::refusal`]).
    fn refuse_with(&self, line: usize, rule: Rule, more: Vec<Rule>) -> Refusal {
        Refusal {
            diagnostic: crate::rules::refusal(line, rule, more).in_file(self.body.file.clone()),
            body: self.body.name.clone(),
        }
    }

    /// The edit that copies `n` where the current statement takes it, if the
    /// reader's text places that take ([`Body::ends`]).
    fn copy_at(&self, n: Name) -> Option<Fix> {
        self.copy_in(self.stmt, n)
    }

    /// The edit that copies `n` where the statement that made it reads it out
    /// of a place, if the reader's text places that read.
    fn copy_at_binding(&self, n: Name) -> Option<Fix> {
        self.copy_in(self.body.names[n.index()].stmt, n)
    }

    fn copy_in(&self, stmt: NodeId, n: Name) -> Option<Fix> {
        self.body.ends.get(&(stmt, n)).map(|s| s.copy())
    }

    /// The refusal of `rule` at the current statement's use of `n`, with
    /// the ways out `more`.
    fn refuse_on(&self, n: Name, rule: Rule, more: Vec<Rule>) -> Refusal {
        self.on(self.stmt, n, self.refuse_with(self.here, rule, more))
    }

    /// `r` on the reader's spelling of `n` in `stmt` ([`Body::ends`]).
    fn on(&self, stmt: NodeId, n: Name, r: Refusal) -> Refusal {
        Self::placed(r, self.body.ends.get(&(stmt, n)))
    }

    /// `r` at the column of `spelled`, where it sits on `r`'s line.
    fn placed(mut r: Refusal, spelled: Option<&Spelled>) -> Refusal {
        let d = &mut r.diagnostic;
        if let Some(s) = spelled.filter(|s| s.line == d.line) {
            d.col = s.col;
        }
        r
    }

    /// `r`, with the edit that copies `n` where it is taken: a take written
    /// `consume n` also loses its keyword ([`Body::consumes`]).
    fn copying(&self, n: Name, r: Refusal) -> Refusal {
        match self.body.consumes.get(&(self.stmt, n, String::new())) {
            Some(fixes) => Refusal {
                diagnostic: r.diagnostic.with_fixes(fixes.clone()),
                ..r
            },
            None => Self::fixed(r, self.copy_at(n)),
        }
    }

    /// `r`, with the edit `fix`, if there is one.
    fn fixed(r: Refusal, fix: Option<Fix>) -> Refusal {
        Refusal {
            diagnostic: r.diagnostic.with_fixes(fix.into_iter().collect()),
            ..r
        }
    }

    /// A use at `path` after a consume, in the checker's wordings: "already
    /// consumed by" for a `consume` parameter, naming the path read; "was
    /// moved here", at the move, for any other taker, naming the storage that
    /// moved, as `movecheck::check_read` does; and "after it was released".
    fn used_after(&self, st: &State, n: Name, what: &str, path: &str) -> Refusal {
        if self.body.owes(n).is_some() {
            return self.obligation(n, true);
        }
        let s = self.src(n);
        let read = format!("{s}{}", spell(path));
        let here = self.here;
        // Where this statement's spelling of `n` is the take's, the use is a
        // later spelling, which [`Body::ends`] does not hold.
        let taken = st.taker(n).and_then(|t| t.3.as_ref());
        let key = (self.stmt, n);
        let spelled = (self.body.ends.get(&key))
            .or_else(|| self.body.consumed.get(&key))
            .filter(|s| Some(*s) != taken);
        let used = |rule| Self::placed(self.refuse(here, rule), spelled);
        match st.taker(n) {
            // A declared `consume` parameter and a `drop` carry no `.copy()`
            // menu; every other taker does, a builtin sink included. A linear
            // value is worded as `consume` even under a builtin (`close(s)`)
            // ([`NameInfo::linear`]).
            Some((l, by, t, ..))
                if *t == Taker::Declared
                    || *by == By::Drop
                    || self.body.names[n.index()].linear.is_some() =>
            {
                // A written `drop` is worded as a `consume` parameter, but the
                // note is about a read, so a second `drop` omits it.
                let r = match what {
                    "dropped" => rule!(DroppedAfterConsume, read, by, l),
                    _ => rule!(Consumed, read, what, by, l),
                };
                used(r)
            }
            Some((l, by, _, at, copy)) if *by != By::Nothing => {
                let r = self.refuse(*l, rule!(Moved, s, by, here, what));
                Self::placed(Self::fixed(r, *copy), at.as_ref())
            }
            _ => used(rule!(Released, s, what)),
        }
    }

    fn hole_line(&self, st: &State, n: Name, path: &str) -> usize {
        self.hole_take(st, n, path)
            .map_or(self.body.names[n.index()].line, |t| t.2)
    }

    /// `r`, with the edits that replace the `consume` that made the hole `path`
    /// of `n` by a copy.
    fn copying_hole(&self, st: &State, n: Name, path: &str, r: Refusal) -> Refusal {
        let fixes = self.hole_take(st, n, path).map(|t| t.3.clone());
        Refusal {
            diagnostic: r.diagnostic.with_fixes(fixes.unwrap_or_default()),
            ..r
        }
    }

    fn hole_take<'s>(
        &self,
        st: &'s State,
        n: Name,
        path: &str,
    ) -> Option<&'s (Name, String, usize, Vec<Fix>)> {
        st.hole_take(n, path)
    }

    /// Every name in `names` still held is a leak where the scope ends:
    /// refused when judging, recorded and released when placing. Every
    /// caller passes `names` in creation order (`bound_here`, `bound_inside`,
    /// [`Kernel::leaving`], an arm's binders).
    fn scope_end(&mut self, st: &mut State, names: &[Name], end: End) -> Result<(), Refusal> {
        self.ending.set(true);
        let mark = self.missing.len();
        let out = (names.iter()).try_for_each(|n| self.name_end(st, *n, end));
        // At a block's exit, newest binding first, the unwind order: inner
        // frames first and parameters last, as an owned `consume` parameter
        // requires.
        if matches!(end, End::Exit(..) | End::Edge(..)) {
            self.missing[mark..].reverse();
        }
        self.ending.set(false);
        out
    }

    /// The names `st` holds that a way out of the frame releases or refuses,
    /// in creation order. Any other name leaves with the path.
    fn leaving(&self, st: &State) -> Vec<Name> {
        let owed = |n: &Name| self.releases(*n) || self.body.owes(*n).is_some();
        st.live().filter(owed).collect()
    }

    /// Refuses an exit with a `modify` parameter, or a part of one, still
    /// taken: the caller goes on to read and release its place.
    fn params_filled(&self, st: &State, at: &str) -> Result<(), Refusal> {
        for n in &self.body.params {
            if !self.owned(*n) || !self.body.names[n.index()].is_modify_param() {
                continue;
            }
            let hole = match st.own(*n) {
                Own::Gone => Some(""),
                _ => st.holes(*n).first().map(String::as_str),
            };
            if let Some(h) = hole.filter(|_| guard!(ModifyLeftEmpty, true)) {
                let s = format!("{}{}", self.src(*n), spell(h));
                return Err(self.refuse(self.here, rule!(ModifyLeftEmpty, s, at)));
            }
        }
        Ok(())
    }

    fn name_end(&mut self, st: &mut State, n: Name, end: End) -> Result<(), Refusal> {
        // The caller releases a `modify` parameter ([`Kernel::params_filled`]).
        if !self.owned(n) || self.body.names[n.index()].is_modify_param() {
            return Ok(());
        }
        if st.own(n) == Own::Static {
            self.gone(st, n);
        }
        if st.own(n) != Own::Held {
            return Ok(());
        }
        // No row repairs a must-use value left held: the reader disposes of it.
        // A cancelled task disposes of everything it holds, and a loop that
        // took its container disposes of it: each element is the turn's, or
        // the exit's refusal ([`NameInfo::unreached`]).
        let disposed =
            matches!(end, End::Exit(Exit::Cancel, _)) || self.body.names[n.index()].for_consume;
        if guard!(NeverDisposedScope, self.body.owes(n).is_some() && !disposed) {
            self.refusals.push(self.obligation(n, false));
            self.unbind(st, n);
            return Ok(());
        }
        // A heapless name leaves its scope with no row placed.
        if !self.releases(n) {
            self.unbind(st, n);
            return Ok(());
        }
        let row = match (self.mode, end) {
            (Mode::Judge, _) | (_, End::Arm(NodeId::NONE, _)) => None,
            (Mode::Place, End::Arm(site, arm)) => {
                Some((Exit::Block, site, MissingKind::ArmBinder { arm }))
            }
            (Mode::Place, End::Edge(site, edge)) => {
                Some((Exit::Block, site, MissingKind::Edge { edge }))
            }
            // Each arm's return is an exit of its own (`Builder::return_through`),
            // so a row reaches no sibling arm. An arm's binder has the arm's row.
            (Mode::Place, End::Exit(exit, site)) => Some(match self.arms.last() {
                Some((s, arm, binds)) if *s != NodeId::NONE && binds.contains(&n) => {
                    (Exit::Block, *s, MissingKind::ArmBinder { arm: *arm })
                }
                _ => (exit, site, MissingKind::Exit),
            }),
        };
        let Some((exit, site, kind)) = row else {
            let info = self.info(n);
            return Err(match end {
                End::Exit(exit, _) => {
                    let exit = exit_words(exit);
                    self.refuse(self.here, rule!(HeldAtExit, info, exit))
                }
                End::Edge(..) => {
                    let exit = exit_words(Exit::Block);
                    self.refuse(self.here, rule!(HeldAtExit, info, exit))
                }
                End::Arm(..) => self.refuse(self.here, rule!(HeldAtArmEnd, info)),
            });
        };
        // The row carries this path's holes, which may differ from the
        // binding's set on another path.
        let holes = self.holes_owned(st, n);
        let m = Missing {
            exit,
            site,
            name: n,
            kind,
            holes,
        };
        self.owe(st, m);
        self.gone(st, n);
        Ok(())
    }

    /// A release of `n` that walks around `holes`, which must equal the
    /// state's holes: reaching a taken place is a double free, skipping a held
    /// one a leak, which a placed row (`at`) repairs with the state's set.
    fn drop(
        &mut self,
        st: &mut State,
        n: Name,
        holes: &[String],
        at: Option<(Exit, NodeId, MissingKind)>,
    ) -> Result<(), Refusal> {
        if guard!(ReleasedUnowned, !self.owned(n)) {
            // A release is a take, so releasing a borrow is refused.
            // A `for x in consume xs` loop's take lands on the
            // container's release, so it is worded as the loop, not a `drop`
            // ([`NameInfo::for_consume`]).
            if st.alias(n).is_some() {
                let form = if self.body.names[n.index()].for_consume {
                    By::ForConsume
                } else {
                    By::Release
                };
                let by = std::mem::replace(&mut self.by, form);
                let r = self.alias_take(st, n, false);
                self.by = by;
                return Err(r);
            }
            let info = self.info(n);
            return Err(self.refuse(self.here, rule!(ReleasedUnowned, info)));
        }
        // A heapless release frees nothing; the plan places such a row where
        // its edge table wants one, and the ownership state still ends.
        if !self.releases(n) {
            self.unbind(st, n);
            return Ok(());
        }
        if guard!(ConsumedDrop, st.own(n) == Own::Gone) {
            // A written `drop` is worded as one; a placed release as a release.
            let what = if self.by == By::Drop {
                "dropped"
            } else {
                "released"
            };
            return Err(self.used_after(st, n, what, ""));
        }
        if st.own(n) == Own::Held {
            let state = self.holes_owned(st, n);
            // Every place that left must be under a hole the row skips.
            if let Some(h) =
                (state.iter()).find(|h| guard!(DropWithHole, !holes.iter().any(|r| covers(r, h))))
            {
                // A written `drop` releases by type and cannot skip a hole, so
                // its menu names the write-back and the deletion. A placed
                // release is worded as a release.
                let r = match self.by == By::Drop {
                    true => rule!(
                        DropWithHole,
                        s = self.src(n),
                        h = spell(h),
                        l = self.hole_line(st, n, h)
                    ),
                    false => {
                        let h = format!("{}{}", self.src(n), spell(h));
                        rule!(ReleasedWithHole, info = self.info(n), h)
                    }
                };
                return Err(self.refuse(self.here, r));
            }
            // Every hole the row skips must be under a place that left. The
            // plan gives the row this path's set; only a row the plan did
            // not key can skip more.
            if let Some(r) = (holes.iter()).find(|r| !state.iter().any(|h| covers(h, r))) {
                match (self.mode, at) {
                    (Mode::Place, Some((exit, site, kind))) => self.missing.push(Missing {
                        exit,
                        site,
                        name: n,
                        kind,
                        holes: state,
                    }),
                    _ => {
                        let what = format!(
                            "a release of {} around `{}{}`, which its path holds",
                            self.info(n),
                            self.src(n),
                            spell(r)
                        );
                        return Err(self.refuse(self.here, rule!(KernelDefect, what)));
                    }
                }
            }
        }
        self.gone(st, n);
        Ok(())
    }

    /// A read of a name: it must be held, whole, and an alias's place
    /// unwritten.
    fn read(&self, st: &State, v: &Val) -> Result<(), Refusal> {
        self.read_at(st, v, "")?;
        match v {
            Val::Name(n) => self.whole(st, *n),
            Val::Lit(_) => Ok(()),
        }
    }

    /// Refuses a use of `n` as a whole while a `consume` hole is open in it.
    fn whole(&self, st: &State, n: Name) -> Result<(), Refusal> {
        match st.holes(n).first().filter(|_| guard!(WholeWithHole, true)) {
            Some(path) => {
                let (l, here) = (self.hole_line(st, n, path), self.here);
                let r = self.refuse(
                    l,
                    rule!(WholeWithHole, s = self.src(n), path = spell(path), here, l),
                );
                Err(self.copying_hole(st, n, path, r))
            }
            None => Ok(()),
        }
    }

    /// [`Kernel::read`], with the path read for the wording.
    fn read_at(&self, st: &State, v: &Val, path: &str) -> Result<(), Refusal> {
        if let Val::Name(n) = v {
            if guard!(ConsumedRead, self.owned(*n) && self.used_up(st, *n)) {
                return Err(self.used_after(st, *n, "used", path));
            }
            self.alias_read(st, *n, "used")?;
        }
        Ok(())
    }

    /// Refuses a borrow captured by a closure that outlives the call it is
    /// written at, since the closure leaves the owner's frame. The
    /// borrow is worded by its kind, or else by its alias's root. A release's
    /// receiver is refused too: the closure's copy releases by calling that release.
    fn escaping_capture(&self, st: &State, caps: &[Name], line: usize) -> Result<(), Refusal> {
        for c in caps {
            if guard!(TakenReceiverCapture, self.body.released == Some(*c)) {
                return Err(self.refuse(line, rule!(TakenReceiver, s = self.src(*c))));
            }
            if !guard!(EscapingCapture, self.borrowed(*c)) {
                continue;
            }
            let s = self.src(*c);
            let (what, fixes) = match &self.body.names[c.index()].borrow_kind {
                Some(b) => (b.what(s), b.fixes(s, self.body.names[c.index()].copies())),
                None => (
                    match st.alias(*c) {
                        Some(Alias {
                            root: Root::N(m), ..
                        }) => self.body.names[m.index()]
                            .borrow_kind
                            .as_ref()
                            .map(|b| b.what(s)),
                        _ => None,
                    }
                    .unwrap_or_else(|| "read out of a place that owns it".to_string()),
                    Vec::new(),
                ),
            };
            return Err(self.refuse_with(line, rule!(EscapingCapture, s, what), fixes));
        }
        Ok(())
    }

    /// Refuses a take of a `read` or `modify` parameter, a second name for
    /// one, or a capture: another frame owns it.
    /// None has a place, so the alias table does not see them.
    fn param_take(&self, n: Name, b: &BorrowKind) -> Refusal {
        let (s, capture) = (self.src(n), matches!(b, BorrowKind::Capture));
        let (ret, export) = (self.by == By::Return, self.body.export);
        let (what, info) = (b.what(s), &self.body.names[n.index()]);
        // A linear value is worded as `consume` even under a builtin
        // (`close(s)`), as [`Kernel::used_after`] words it.
        let takes = self.takes.get();
        if info.linear.is_some() && takes == Taker::Stores {
            self.takes.set(Taker::Declared);
        }
        let r = match () {
            _ if ret && capture => rule!(ReturnedCapture, s),
            _ if ret && export => rule!(ReturnedToJs, s, what),
            _ if ret => rule!(ReturnedBorrow, s, what),
            _ => rule!(TakenBorrow, may_not = self.may_not(s), what),
        };
        self.takes.set(takes);
        // The ways out, as `movecheck::Borrow::fixes` and `fixes_here` name
        // them. The value a constructor makes owns what it is given: only the
        // copy. An `export extern fn` signature refuses `consume`, so only a
        // copy is left.
        let more = match () {
            _ if self.takes.get() == Taker::Constructs && !capture => {
                vec![rule!(CopyToOwn, s)]
            }
            _ if ret && capture => vec![rule!(CopyForCaller, s)],
            _ if capture => vec![],
            _ if export && ret => vec![rule!(CopyForJs, s)],
            _ if export => vec![rule!(CopyFromJs, s)],
            _ => b.fixes(s, info.copies()),
        };
        let refusal = self.refuse_on(n, r, more);
        // Every menu above names the copy, except a capture's taken in place
        // and a stream's, which has none.
        if (ret || !capture) && info.copies() {
            self.copying(n, refusal)
        } else {
            refusal
        }
    }

    /// The kind of borrow `n` is, where a take of it is refused by that kind
    /// ([`Kernel::param_take`]).
    fn kind_of_borrow(&self, n: Name) -> Option<&BorrowKind> {
        let i = &self.body.names[n.index()];
        i.borrow_kind.as_ref().filter(|_| self.borrowed(n))
    }

    /// Refuses, as a take, a write into a part of a borrow, or a `modify`
    /// argument of one. Through a second name for a parameter it would replace
    /// or release the caller's heap (#501). Through a name read out of a place
    /// it would change the owner, which may be immutable, and a callee that
    /// grows the buffer frees it under the owner.
    fn write(&self, st: &State, n: Name) -> Result<(), Refusal> {
        if self.body.params.contains(&n) {
            return Ok(());
        }
        match self.kind_of_borrow(n) {
            Some(b @ BorrowKind::Param { .. }) if guard!(TakenBorrowWrite, true) => {
                Err(self.param_take(n, b))
            }
            _ if guard!(WrittenAlias, st.alias(n).is_some()) => Err(self.alias_write(st, n)),
            _ => Ok(()),
        }
    }

    /// The refusal of a write into the alias `n`, at the `let` that binds it,
    /// where the `.copy()` goes.
    fn alias_write(&self, st: &State, n: Name) -> Refusal {
        let (s, here) = (self.src(n), self.here);
        // A name bound to all of another (`let mut u = x` in `for x in xs`) is
        // copied by that name.
        let whole = st.alias(n).and_then(|a| {
            let of = st.alias(a.via?)?;
            let same = of.root == a.root && of.path == a.path;
            let via = self.src(a.via?);
            (same && !via.starts_with('@')).then(|| via.to_string())
        });
        // Such a name takes no change itself, so only the copy is offered.
        let place = whole.is_none();
        let src = whole.unwrap_or_else(|| self.src_text(st, n));
        let info = &self.body.names[n.index()];
        let by = match &self.by {
            By::Call(_) => self.by.to_string(),
            _ => "a store".to_string(),
        };
        let copy = (info.copies()).then(|| rule!(CopyToChange, src = src, s));
        let more = copy
            .into_iter()
            .chain(place.then(|| rule!(ChangePlace, src = src)));
        let rule = rule!(WrittenAlias, s, src, here, by);
        let r = self.refuse_with(info.line, rule, more.collect());
        let r = self.on(info.stmt, n, r);
        if info.copies() {
            Self::fixed(r, self.copy_at_binding(n))
        } else {
            r
        }
    }

    /// A take of a name: it must be held, and is gone afterwards. An alias is
    /// never taken.
    fn take(&self, st: &mut State, v: &Val) -> Result<(), Refusal> {
        self.take_arg(st, v, false, false)
    }

    /// [`Kernel::take`]. The receiver of a rebuilding builtin (`out.push(v)`,
    /// `write_back`) changes no owner, since the store after the call puts it
    /// back, so it may be a `modify` parameter
    /// ([`vyrn_frontend::core::Rhs::Call::write_back`], `prelude::rebuilds`).
    fn take_arg(
        &self,
        st: &mut State,
        v: &Val,
        write_back: bool,
        consume: bool,
    ) -> Result<(), Refusal> {
        if let Val::Name(n) = v {
            if guard!(TakenReceiver, self.body.released == Some(*n)) {
                let r = rule!(TakenReceiver, s = self.src(*n));
                return Err(self.refuse_on(*n, r, Vec::new()));
            }
            if !write_back {
                if let Some(b) = self
                    .kind_of_borrow(*n)
                    .filter(|_| guard!(TakenBorrow, true))
                {
                    return Err(self.param_take(*n, b));
                }
            }
            if st.alias(*n).is_some() {
                self.alias_read(st, *n, "used")?;
                if guard!(
                    TakenBorrowAlias,
                    self.moves(*n, consume) && !self.gives(st, *n)
                ) {
                    return Err(self.alias_take(st, *n, write_back));
                }
                // A payload binder handed on moves that part, whatever takes
                // it (#572).
                if consume || self.body.names[n.index()].heap {
                    self.leaves_payload(st, *n, "")?;
                }
                return Ok(());
            }
            if self.owned(*n) {
                self.held_whole(st, *n)?;
                if self.moves(*n, consume) {
                    self.gone(st, *n);
                }
            }
        }
        Ok(())
    }

    /// Refuses a whole take of `n` that a take or a hole already reached.
    fn held_whole(&self, st: &State, n: Name) -> Result<(), Refusal> {
        if guard!(ConsumedTake, self.used_up(st, n)) {
            return Err(self.used_after(st, n, "used", ""));
        }
        self.whole(st, n)
    }

    /// The indices a place reads, and the root: held, and not under a hole.
    fn place(&self, st: &State, p: &Place) -> Result<(), Refusal> {
        self.indices(st, p)?;
        let Some((n, path)) = root_of(p) else {
            return Ok(());
        };
        self.read_at(st, &Val::Name(n), &path)?;
        if self.owned(n) {
            if let Some(h) = st
                .holes(n)
                .iter()
                .find(|hp| guard!(ReadInHole, overlaps(hp, &path)))
            {
                // Both lines name the storage that moved, not the longer path
                // read, as in `used_after` and `movecheck::check_use`.
                let (s, here) = (self.src(n), self.here);
                let r = self.refuse(
                    self.hole_line(st, n, h),
                    rule!(ReadInHole, s, h = spell(h), here),
                );
                return Err(self.copying_hole(st, n, h, r));
            }
        }
        Ok(())
    }

    fn indices(&self, st: &State, p: &Place) -> Result<(), Refusal> {
        match p {
            Place::Name(_) | Place::Global(_) => Ok(()),
            Place::Field(b, _) => self.indices(st, b),
            Place::Elem(b, i) | Place::Key(b, i) => {
                self.indices(st, b)?;
                self.read(st, i)
            }
        }
    }

    /// A take out of a sub-place: the root keeps a hole there. Under an
    /// alias the take reaches the place the alias reads, so it is judged as
    /// a take of the alias whole ([`Kernel::take_arg`]).
    fn take_place(&self, st: &mut State, p: &Place) -> Result<(), Refusal> {
        self.place(st, p)?;
        let Some((n, path)) = root_of(p).filter(|(_, path)| !path.is_empty()) else {
            return Ok(());
        };
        if st.alias(n).is_some() {
            if guard!(TakenBorrowPlace, !self.gives(st, n)) {
                return Err(self.alias_take(st, n, false));
            }
            return self.leaves_payload(st, n, &path);
        }
        if self.owned(n) {
            self.leaves_outside(n, n);
            let fixes = self.body.consumes.get(&(self.stmt, n, path.clone()));
            st.hole_taken((
                n,
                path.clone(),
                self.here,
                fixes.cloned().unwrap_or_default(),
            ));
            st.add_hole(n, path);
        }
        Ok(())
    }

    /// Records a store whose place this path still holds. The row is keyed by
    /// the store's node alone, so a synthesized store (a global's
    /// initializer, a desugar's temporary, a `place at` rewrite) records
    /// nothing.
    ///
    /// `holes` are the holes inside the stored place, spelled relative to it
    /// (`.f`): the release of the displaced value walks around them. A place
    /// that is itself a hole holds nothing, and a hole under an element
    /// cannot be walked around, so neither records a row: the first is empty
    /// and the second leaks rather than frees twice.
    fn owe_store(&mut self, site: &Site, holes: Vec<String>) {
        if self.mode != Mode::Place || holes.iter().any(|h| h.is_empty() || h.contains("[]")) {
            return;
        }
        let Site::Node(at) = site else {
            return;
        };
        if std::env::var("VYRN_KERNEL_TRACE").is_ok() {
            eprintln!(
                "owe-store: {} line {} site {:?}",
                self.body.name, self.here, at
            );
        }
        self.missing.push(Missing {
            exit: Exit::Block,
            site: *at,
            name: Name(0),
            kind: MissingKind::Store,
            holes,
        });
    }

    /// The holes inside the place `path` of `n`, relative to it: `""` when
    /// the place is itself a hole, `.g` for a hole at `path.g`.
    fn holes_in(st: &State, n: Name, path: &str) -> Vec<String> {
        (st.holes(n).iter())
            .filter_map(|hp| hp.strip_prefix(path))
            .filter(|rest| rest.is_empty() || rest.starts_with('.'))
            .map(str::to_string)
            .collect()
    }

    /// A store into a sub-place fills the hole there, and anything under it.
    /// A store under a hole writes into what left.
    fn store_place(&self, st: &mut State, p: &Place) -> Result<(), Refusal> {
        self.indices(st, p)?;
        let Some((n, path)) = root_of(p) else {
            return Ok(());
        };
        // Not `read`: the root may have a hole open, and this store is what
        // fills it (`p.xs = @push(consume p.xs, v)`).
        self.read_at(st, &Val::Name(n), "")?;
        if !self.owned(n) {
            return Ok(());
        }
        if let Some(h) = (st.holes(n).iter()).find(|hp| {
            guard!(
                StoreUnderHole,
                path.strip_prefix(hp.as_str())
                    .is_some_and(|r| r.starts_with('.'))
            )
        }) {
            let (s, here) = (self.src(n), self.here);
            let r = rule!(StoreUnderHole, s, h = spell(h), here, path = spell(&path));
            return Err(self.refuse(self.hole_line(st, n, h), r));
        }
        st.keep_holes(n, |hp| !overlaps(hp, &path));
        Ok(())
    }

    fn rhs(&self, st: &mut State, r: &Rhs) -> Result<(), Refusal> {
        match r {
            Rhs::Val(v) => self.take(st, v),
            Rhs::Read(p) => self.place(st, p),
            Rhs::Take(p) => self.take_place(st, p),
            Rhs::Call {
                callee,
                args,
                write_back,
                kind,
                targets,
                ..
            } => {
                // Reads first, takes after, so one call may read and take the
                // same receiver (`dup.append(dup)`).
                for f in r.called() {
                    self.read(st, &Val::Name(f))?;
                }
                self.exclusive(st, callee, args, *write_back)?;
                for (a, cap) in args {
                    match a {
                        Arg::Place(p) => self.place(st, p)?,
                        Arg::Val(v) if !matches!(cap, Capability::Consume) => self.read(st, v)?,
                        Arg::Val(_) => {}
                    }
                    if *cap == Capability::Modify {
                        let root = match a {
                            Arg::Place(p) => root_of(p).map(|(n, _)| n),
                            Arg::Val(Val::Name(n)) => Some(*n),
                            Arg::Val(_) => None,
                        };
                        if let Some(n) = root {
                            let takes = self.takes.replace(Taker::Modifies);
                            let r = self.write(st, n);
                            self.takes.set(takes);
                            r?;
                            // The callee may store a value of its own there.
                            if st.own(n) == Own::Static {
                                st.set_own(n, Own::Held);
                            }
                        }
                    }
                }
                let stores = (r.callees())
                    .find_map(|c| crate::effects::state_call(self.state, self.body.id, c));
                if let Some(c) = stores {
                    self.state_args(st, args, targets, c)?;
                }
                for (i, (a, cap)) in args.iter().enumerate() {
                    if let (Arg::Val(v), Capability::Consume) = (a, cap) {
                        // Only a declared `consume` parameter moves a heapless
                        // value; a builtin sink or constructor copies it.
                        self.take_arg(st, v, *write_back && i == 0, kind.declared())?;
                    }
                }
                Ok(())
            }
            Rhs::Prim(_, vs, _) => {
                for v in vs {
                    self.read(st, v)?;
                }
                Ok(())
            }
            Rhs::Make(_, vs) => {
                // `part` lets a refusal name the field each part goes into.
                for (i, v) in vs.iter().enumerate() {
                    self.part.set(i + 1);
                    let r = self.take(st, v);
                    self.part.set(0);
                    r?;
                }
                Ok(())
            }
        }
    }

    /// A statement list that is not a source block: what it binds ends with
    /// it, at site 0.
    /// The cancellation edge of an awaited call, where it leaves: after the
    /// call took its arguments and before the row binds the result. Its rows
    /// run on a copy of the state, then the frame exits as a `return` does.
    fn cancel(&mut self, st: &State, rhs: &Rhs) -> Result<(), Refusal> {
        let Rhs::Call {
            awaits: Some(c), ..
        } = rhs
        else {
            return Ok(());
        };
        let row = (self.here, self.stmt, self.by.clone(), self.takes.get());
        let mut edge = st.clone();
        self.stmts(&c.rows, &mut edge)?;
        self.here = c.line;
        self.params_filled(&edge, "a cancelled wait ends the function")?;
        let live = self.leaving(&edge);
        self.scope_end(&mut edge, &live, End::Exit(Exit::Cancel, c.site))?;
        (self.here, self.stmt, self.by) = (row.0, row.1, row.2);
        self.takes.set(row.3);
        self.waits = true;
        Ok(())
    }

    fn stmts(&mut self, stmts: &[St], st: &mut State) -> Result<(), Refusal> {
        self.stmts_at(stmts, st, End::Exit(Exit::Block, NodeId::NONE))
    }

    fn also(&mut self, r: Result<(), Refusal>) {
        if let Err(r) = r {
            self.refusals.push(r);
        }
    }

    fn stmts_at(&mut self, stmts: &[St], st: &mut State, end: End) -> Result<(), Refusal> {
        let mut bound_here: Vec<Name> = Vec::new();
        for (i, s) in stmts.iter().enumerate() {
            if st.ended {
                // Code after a return, break or continue never runs.
                break;
            }
            let before = i.checked_sub(1).map(|i| &stmts[i]);
            self.opened = before.is_some_and(|s| crate::attempts::opens(s).is_some());
            if !self.recover {
                self.stmt(s, st, &mut bound_here)?;
                continue;
            }
            // A refused statement is undone: its half-judged state (a
            // receiver never handed back, a temporary never bound) would
            // earn refusals about machinery, not the program.
            let before = st.clone();
            let bound = bound_here.len();
            let missing = self.missing.len();
            let one = self.stmt(s, st, &mut bound_here);
            if one.is_err() {
                *st = before;
                bound_here.truncate(bound);
                self.missing.truncate(missing);
                // The binding stands, or later statements would be refused
                // for using a name never bound.
                if let St::Let(n, _) = s {
                    if self.owned(*n) {
                        st.set_own(*n, Own::Held);
                        bound_here.push(*n);
                    }
                }
                // A refused store into a join's temporary leaves it filled,
                // or the join and the `let` after it would be refused for
                // reading a temporary the reader never wrote.
                if let St::Store {
                    place: Place::Name(n),
                    ..
                } = s
                {
                    if self.releases(*n) {
                        st.set_own(*n, Own::Held);
                    }
                }
            }
            self.also(one);
        }
        if !st.ended {
            self.scope_end(st, &bound_here, end)?;
            // `scope_end` left each binding gone; `stmt` panics on a row that
            // names one before a `let` binds it again.
            for n in &bound_here {
                st.set_taker(*n, None);
                self.ended[n.index()] = true;
            }
        }
        Ok(())
    }

    /// What a right-hand side takes its operands with, in the checker's words.
    fn by_of(&self, rhs: &Rhs, bound: Option<Name>) -> By {
        match rhs {
            Rhs::Val(_) => match bound {
                Some(n) if !self.src(n).starts_with('@') => By::Binding(self.src(n).into()),
                // The reader wrote the loop, not its container temporary.
                Some(n) if self.body.names[n.index()].for_consume => By::ForConsume,
                _ => By::Value,
            },
            Rhs::Call { callee, .. } => By::Call(self.callee_text(callee).into()),
            Rhs::Take(_) => By::Consume,
            Rhs::Make(..) => By::Literal,
            Rhs::Read(_) | Rhs::Prim(..) => By::Nothing,
        }
    }

    fn stmt(&mut self, s: &St, st: &mut State, bound_here: &mut Vec<Name>) -> Result<(), Refusal> {
        let (ended, body) = (&mut self.ended, self.body);
        s.operands(&mut |v, how| match v {
            Val::Name(n) if how == Use::Bind => ended[n.index()] = false,
            Val::Name(n) if ended[n.index()] => panic!(
                "kernel: a row of `{}` names `{}` (line {}) after its block ended",
                body.name,
                body.names[n.index()].source,
                body.names[n.index()].line
            ),
            _ => {}
        });
        // The line and taker every consumption in this statement records.
        self.how = match s {
            St::Return { .. } => TookHow::Return,
            St::Drop(_, _, line, _) if *line > 0 => TookHow::Drop,
            _ => TookHow::Other,
        };
        self.builtin = match s {
            St::Let(_, Rhs::Call { kind, .. })
            | St::Do {
                rhs: Rhs::Call { kind, .. },
                ..
            } => kind.stores(),
            _ => false,
        };
        self.waits = matches!(
            s,
            St::Let(_, rhs) | St::Do { rhs, .. } if matches!(rhs, Rhs::Call { awaits: Some(_), .. })
        );
        match s {
            St::Let(n, rhs) => {
                self.here = self.body.names[n.index()].line;
                self.stmt = self.body.names[n.index()].stmt;
                self.by = self.by_of(rhs, Some(*n));
                self.takes.set(taker_of(rhs));
                self.made = self.body.names[n.index()].fields.clone();
                self.rebound(*n);
                self.released.borrow_mut()[n.index()] = None;
            }
            St::Store {
                place, line, site, ..
            } => {
                if let Place::Name(n) = place {
                    self.rebound(*n);
                    self.released.borrow_mut()[n.index()] = None;
                }
                self.here = *line;
                self.stmt = site.node();
                self.takes.set(Taker::Stores);
                self.by = match place {
                    Place::Name(n) if !self.src(*n).starts_with('@') => {
                        By::Binding(self.src(*n).into())
                    }
                    Place::Field(_, f) => By::Field(f.as_str().into()),
                    // An element or key store names its container, as the
                    // checker does.
                    Place::Global(g) => By::Global(self.body.spelled(g).into()),
                    p => match root_of(p) {
                        Some((n, _)) if !self.src(n).starts_with('@') => {
                            By::Container(self.src(n).into())
                        }
                        _ => By::Store,
                    },
                };
            }
            St::Return { line, site, .. } => {
                self.here = *line;
                self.stmt = *site;
                self.by = By::Return;
                self.takes.set(Taker::Stores);
            }
            St::Do {
                rhs, line, site, ..
            } => {
                self.here = *line;
                self.stmt = *site;
                self.takes.set(taker_of(rhs));
                self.by = self.by_of(rhs, None);
            }
            St::Switch { line, .. } => {
                self.here = *line;
                self.by = By::Match;
            }
            // A written `drop` has a line; a placed release has line 0, stands
            // at the binding, and records no taker.
            St::Drop(n, _, line, _) if *line > 0 => {
                self.here = *line;
                self.by = By::Drop;
            }
            // A placed row: "reclaimed at block exit", with its holes.
            St::Row { name: n, holes, .. } => {
                self.here = self.body.names[n.index()].line;
                self.by = By::Nothing;
                self.released.borrow_mut()[n.index()] = Some(holes.clone());
            }
            St::Drop(n, ..) => {
                self.here = self.body.names[n.index()].line;
                self.by = By::Nothing;
            }
            _ => {}
        }
        self.judge(s, st, bound_here)?;
        // A switch and a `return` end their take's writes before arms and exit.
        if !matches!(s, St::Switch { .. } | St::Return { .. }) {
            self.ends(st, s);
        }
        // After the call's own writes: its result is a position in the place as it left it.
        if let St::Let(n, rhs) = s {
            let reads = match rhs {
                Rhs::Val(Val::Name(m)) if self.positions.contains(m) => st.reads(*m).cloned(),
                _ => position_of(rhs).map(|of| self.srcs_of(st, &of)),
            };
            if reads.is_some() {
                st.set_alias(*n, reads);
                self.positions.push(*n);
            }
        }
        Ok(())
    }

    fn judge(&mut self, s: &St, st: &mut State, bound_here: &mut Vec<Name>) -> Result<(), Refusal> {
        match s {
            St::Let(n, rhs) => {
                // A literal names the data segment until a store gives it a
                // buffer. `Static` is about a release, so a heapless name is
                // never `Static`. A `Make` of literals is not static: `[4, 5]`
                // and a record with a thunk (`examples/lazyfield.vyrn`)
                // allocate, and treating them as static leaks them.
                // A value made from no parts (`None`, `[]`) holds no
                // must-use part, so an owing name bound to one is `Static`
                // and a store over it displaces nothing. So is the slot of
                // `Builder::lends_owned`, which an exit before its store reaches.
                let empty = match rhs {
                    Rhs::Make(_, parts) => parts.is_empty(),
                    Rhs::Call { kind, args, .. } => kind.ctor() && args.is_empty(),
                    _ => false,
                };
                let is_static = self.releases(*n)
                    && (matches!(rhs, Rhs::Val(Val::Lit(_)))
                        || empty && (self.body.owes(*n).is_some() || self.slot(*n)));
                // A closure that outlives its call may not hold a borrow.
                // The core marks which closures escape
                // ([`NameInfo::closure_escapes`]).
                if matches!(rhs, Rhs::Prim(Op::Closure(_), ..)) {
                    let i = &self.body.names[n.index()];
                    if let Some(reads) = i.closure_reads.clone() {
                        self.escaping_capture(st, &reads, i.line)?;
                    }
                }
                // An alias: a borrow read out of a place, or a second name for
                // a borrow, which is not a take of it.
                st.set_dead(*n, None);
                st.set_alias(*n, None);
                match rhs {
                    Rhs::Read(p) if self.borrowed(*n) || self.read_out[n.index()] => {
                        let mut reads = self.srcs_of(st, p);
                        if let Some(Payload::Hole(h)) = &self.body.names[n.index()].payload {
                            for a in std::iter::once(&mut reads.first).chain(&mut reads.more) {
                                a.hole = Some([a.at(), h].concat());
                            }
                        }
                        st.set_alias(*n, Some(reads));
                    }
                    // A read of module state is an alias whatever it holds:
                    // the rule is about a global's lifetime, not heap.
                    Rhs::Read(p @ Place::Global(_)) if self.owned(*n) => {
                        st.set_alias(*n, Some(self.srcs_of(st, p)));
                    }
                    Rhs::Val(Val::Name(m)) if self.borrowed(*n) && self.borrowed(*m) => {
                        self.read(st, &Val::Name(*m))?;
                        st.set_alias(*n, Some(self.srcs_of(st, &Place::Name(*m))));
                        return Ok(());
                    }
                    // A call that hands its argument back names that argument.
                    Rhs::Call { callee, args, .. }
                        if self.borrowed(*n) && vyrn_frontend::movecheck::hands_back(callee) =>
                    {
                        let of = match args.first() {
                            Some((Arg::Place(p), _)) => Some(self.srcs_of(st, p)),
                            Some((Arg::Val(Val::Name(m)), _)) => {
                                Some(self.srcs_of(st, &Place::Name(*m)))
                            }
                            _ => None,
                        };
                        st.set_alias(*n, of);
                    }
                    _ => {}
                }
                self.rhs(st, rhs)?;
                self.cancel(st, rhs)?;
                if self.owned(*n) {
                    st.set_own(*n, if is_static { Own::Static } else { Own::Held });
                    st.keep_holes(*n, |_| false);
                    bound_here.push(*n);
                    if let Some(l) = self.loops.last_mut() {
                        l.bound_inside.push(*n);
                    }
                }
            }
            St::Store {
                place,
                value,
                old,
                site,
                line,
                col,
                ..
            } => {
                // A borrow's binding rebound to another borrow (`t = d.title`
                // after `let t = s.name`): the alias travels, as at a `let`.
                if let (Place::Name(n), Val::Name(m)) = (place, value) {
                    let position = self.positions.contains(m);
                    if (self.borrowed(*n) || position) && st.alias(*m).is_some() {
                        self.read(st, value)?;
                        if position {
                            self.positions.push(*n);
                        }
                        st.set_alias(*n, st.reads(*m).cloned());
                        st.set_dead(*n, None);
                        return Ok(());
                    }
                }
                // The write-back of the place desugar puts the alias
                // back into the place it reads: no owner changes, and the
                // alias ends. A path through an element or a key erases the
                // index, so it names no one place: `xs[0] = xs[1]` is a take
                // of an alias, refused.
                if let Val::Name(m) = value {
                    let into = self.src_of(st, place);
                    let back = st.alias(*m).is_some_and(|a| {
                        a.root == into.root && a.path == into.path && !a.path.contains(".[]")
                    });
                    if back {
                        self.read(st, value)?;
                        let place = self.place_text(place);
                        st.set_dead(*m, Some((self.here, place.clone(), place, false)));
                        return Ok(());
                    }
                }
                // Said and judged on: the store still takes the value, so
                // nothing else is refused about it.
                if guard!(
                    StoreOverMustUse,
                    self.displaces_must_use(st, place, value, *old)
                ) {
                    let s = self.place_text(place);
                    self.refusals
                        .push(self.refuse(self.here, rule!(StoreOverMustUse, s)));
                }
                if let Some((n, path)) = root_of(place) {
                    if !path.is_empty() {
                        let takes = self.takes.replace(Taker::Writes);
                        let r = self.write(st, n);
                        self.takes.set(takes);
                        r?;
                    }
                }
                // Read before the take ends the temporary: a store gives its
                // target the value's state, `Static` included, as a `let` does.
                let fresh_static = match value {
                    Val::Lit(_) => true,
                    Val::Name(m) => self.releases(*m) && st.own(*m) == Own::Static,
                };
                self.take(st, value)?;
                if let Place::Name(n) = place {
                    // A borrow's binding given a fresh value is no alias.
                    if self.borrowed(*n) {
                        st.set_alias(*n, None);
                        st.set_dead(*n, None);
                    }
                }
                match place {
                    // A store over a heapless name rebinds it.
                    Place::Name(n) if self.owned(*n) && !self.releases(*n) => {
                        st.set_own(*n, Own::Held);
                    }
                    Place::Name(n) if self.releases(*n) => {
                        // A store over a name not `Gone` owes the release of
                        // its value. `Static` counts: the emitters free a
                        // literal like any other value.
                        let holes = Self::holes_in(st, *n, "");
                        if *old == Old::Pending
                            && self.mode == Mode::Place
                            && st.own(*n) != Own::Gone
                        {
                            self.owe_store(site, holes);
                        } else if st.own(*n) == Own::Held
                            && *old != Old::Released
                            && *old != Old::Transferred
                        {
                            // `Pending` is decided here. The builder states no
                            // other `Old` over a name that releases, and the
                            // plan releases only where the first walk held.
                            if *old == Old::Pending && self.mode == Mode::Place {
                                self.owe_store(site, holes);
                            } else {
                                let what = format!("a store over {}, still held", self.info(*n));
                                return Err(self.refuse(self.here, rule!(KernelDefect, what)));
                            }
                        }
                        if st.own(*n) == Own::Gone && *old == Old::Released {
                            let what = format!("a release before a store over {}", self.info(*n));
                            return Err(self.refuse(self.here, rule!(KernelDefect, what)));
                        }
                        st.set_own(*n, if fresh_static { Own::Static } else { Own::Held });
                        // The new value is whole.
                        st.keep_holes(*n, |_| false);
                        for l in &mut self.loops {
                            l.stores.push((*n, *line, *col));
                        }
                    }
                    // A `modify` parameter owes the release of the value it
                    // held, like one of its fields.
                    Place::Name(n) if self.body.names[n.index()].is_modify_param() => {
                        if *old == Old::Pending {
                            let holes = Self::holes_in(st, *n, "");
                            self.owe_store(site, holes);
                        }
                    }
                    Place::Name(_) => {}
                    other => {
                        // Read before the store fills them: the displaced
                        // value's release walks around the holes (#468).
                        let holes = root_of(other)
                            .map(|(n, path)| Self::holes_in(st, n, &path))
                            .unwrap_or_default();
                        self.store_place(st, other)?;
                        // The map keeps the key it is handed.
                        if let Place::Key(_, k) = other {
                            self.take(st, k)?;
                        }
                        // The kernel tracks whole names, so the rule is over
                        // the root: module state and a `modify` parameter
                        // always owe the release, any other root while held.
                        if *old == Old::Pending {
                            // The alias table's root, not the place's: the
                            // place desugar stores through a temporary.
                            let owes = match self.src_of(st, other).root {
                                Root::G(_) => true,
                                Root::N(n) => {
                                    self.body.names[n.index()].is_modify_param()
                                        || (self.owned(n) && st.own(n) != Own::Gone)
                                }
                            };
                            if owes {
                                self.owe_store(site, holes);
                            }
                        }
                    }
                }
            }
            // A release of a payload binder the frame may hand on is the
            // hand-off ([`Kernel::equalize`] places one on an edge).
            St::Drop(n, ..) if self.gives(st, *n) => {
                self.alias_read(st, *n, "used")?;
                self.leaves_payload(st, *n, "")?;
            }
            // A placed release of a must-use temporary abandons it: no
            // position took it, and only a loop takes one by releasing it.
            St::Drop(n, _, 0, _) if guard!(NeverDisposedDropped, self.abandoned(*n)) => {
                self.refusals.push(self.obligation(*n, false));
                self.unbind(st, *n);
            }
            // A written `drop` releases by type, so the plan gives the row
            // this path's holes unless the type declares its release.
            St::Drop(n, site, line, row) => {
                let mut holes = self.body.drop_holes(*n, row).to_vec();
                // Not a part that left: it says that the value was taken apart.
                holes.retain(|h| h.strip_prefix('.') != Some(vyrn_frontend::declared::APART));
                let at = match (site, row) {
                    (Site::Node(at), None) if *line > 0 => {
                        Some((Exit::Block, *at, MissingKind::Drop))
                    }
                    _ => None,
                };
                self.drop(st, *n, &holes, at)?;
            }
            St::Row {
                name,
                holes,
                exit,
                site,
            } => {
                self.drop(st, *name, holes, Some((*exit, *site, MissingKind::Exit)))?;
            }
            St::If {
                cond,
                then,
                els,
                site,
            } => {
                self.read(st, cond)?;
                self.branch(st, |k, entry| {
                    let mut a = entry.clone();
                    k.stmts_at(then, &mut a, End::Edge(*site, 0))?;
                    let mut b = entry.clone();
                    k.stmts_at(els, &mut b, End::Edge(*site, 1))?;
                    Ok((vec![a, b], *site))
                })?;
            }
            St::Switch {
                on,
                arms,
                consuming,
                carries,
                owns,
                ..
            } => {
                // The arms free the boxes of what they own, so nobody else may release it.
                if let (Val::Name(n), true, false) = (on, *owns, *consuming) {
                    let info = &self.body.names[n.index()];
                    if info.borrow || info.releases {
                        let what = format!("a switch that frees the boxes of {}", self.info(*n));
                        return Err(self.refuse(self.here, rule!(KernelDefect, what)));
                    }
                }
                if *consuming {
                    match on {
                        Val::Name(n) if self.body.released == Some(*n) => {
                            self.held_whole(st, *n)?;
                            self.gone(st, *n);
                        }
                        _ => self.take(st, on)?,
                    }
                    self.ends(st, s);
                } else {
                    self.read(st, on)?;
                }
                let join = arms.first().map_or(NodeId::NONE, |a| a.site);
                self.branch(st, |k, entry| {
                    let mut outs = Vec::new();
                    for (edge, arm) in (0..).zip(arms) {
                        for r in arm.reads(on) {
                            if let St::Let(b, _) = r {
                                k.read_out[b.index()] = true;
                            }
                        }
                        let Arm {
                            binds,
                            body,
                            site,
                            index,
                            test,
                            ..
                        } = arm;
                        let mut a = entry.clone();
                        for b in binds {
                            if k.owned(*b) {
                                a.set_own(*b, Own::Held);
                                // A `break` or `continue` in the arm leaves its scope.
                                if let Some(l) = k.loops.last_mut() {
                                    l.bound_inside.push(*b);
                                }
                            }
                        }
                        // The default arm binds no payload, so the switch took the
                        // value from it whole. A release at its head frees it.
                        if let (true, Test::Else, Some(St::Drop(n, ..))) =
                            (*consuming, test, body.first())
                        {
                            if *on == Val::Name(*n) {
                                a.set_own(*n, Own::Held);
                            }
                        }
                        // The binders' scope is the arm: its `scope_end` checks them.
                        if *carries {
                            k.arms.push((*site, *index, binds.clone()));
                        }
                        let walked = k.stmts_at(body, &mut a, End::Edge(join, edge));
                        if *carries {
                            k.arms.pop();
                        }
                        walked?;
                        if !a.ended {
                            k.scope_end(&mut a, binds, End::Arm(*site, *index))?;
                        }
                        outs.push(a);
                    }
                    k.mirror_payloads(entry, on, arms, &mut outs);
                    Ok((outs, join))
                })?;
            }
            St::Block { site, body, .. } => {
                let end = End::Exit(Exit::Block, *site);
                match self.opened {
                    true => self.undoable(body, st, end)?,
                    false => self.stmts_at(body, st, end)?,
                }
            }
            St::Loop { body, .. } => {
                // The body is walked from the loop's entry, then again from
                // the entry widened by every back edge (the body's end and
                // each `continue`), until a walk widens nothing. Each walk's
                // refusals replace the last walk's, or each would be said
                // twice. A widen that changes the entry turns a `Static` name
                // `Held` or ends an alias, so there are at most twice as many
                // walks as the body has names, plus one.
                let (mut entry, mark) = (st.clone(), self.refusals.len());
                let (mut a, mut ctx) = loop {
                    self.refusals.truncate(mark);
                    let mut a = entry.clone();
                    self.loops.push(LoopCtx {
                        entry,
                        breaks: Vec::new(),
                        break_sites: Vec::new(),
                        continues: Vec::new(),
                        bound_inside: Vec::new(),
                        stores: Vec::new(),
                    });
                    let walked = self.stmts(body, &mut a);
                    let mut ctx = self.loops.pop().expect("the walk's own loop");
                    walked?;
                    let back = (!a.ended).then_some(&a);
                    let mut wider = false;
                    for at in back.into_iter().chain(&ctx.continues) {
                        wider |= ctx.entry.widen(at);
                    }
                    if !wider {
                        break (a, ctx);
                    }
                    entry = ctx.entry;
                };
                // The body's end and every `continue` must find the entry state.
                for c in &ctx.continues {
                    self.back(c, &ctx)?;
                }
                if !a.ended {
                    let end = End::Exit(Exit::Block, NodeId::NONE);
                    self.scope_end(&mut a, &ctx.bound_inside, end)?;
                    self.back(&a, &ctx)?;
                }
                if ctx.breaks.is_empty() {
                    st.ended = true;
                } else {
                    // Each `break` is an edge of the join after the loop; the
                    // builder states its drops before the `break`.
                    let sites = &ctx.break_sites;
                    self.equalize(&mut ctx.breaks, &|i| (sites[i], 0));
                    *st = self.join(&ctx.breaks)?;
                }
            }
            // Outside a loop the path ends; `typed::loops` refuses it.
            St::Break { .. } | St::Continue { .. } if self.loops.is_empty() => st.ended = true,
            St::Break { site, .. } => {
                let inside = self.loops.last().expect("a loop").bound_inside.clone();
                self.scope_end(st, &inside, End::Exit(Exit::Break, *site))?;
                let ctx = self.loops.last_mut().expect("a loop");
                ctx.breaks.push(st.clone());
                ctx.break_sites.push(*site);
                st.ended = true;
            }
            St::Continue { site, .. } => {
                let inside = self.loops.last().expect("a loop").bound_inside.clone();
                self.scope_end(st, &inside, End::Exit(Exit::Continue, *site))?;
                // Judged by the loop, after it widens its entry.
                self.loops
                    .last_mut()
                    .expect("a loop")
                    .continues
                    .push(st.clone());
                st.ended = true;
            }
            St::Return {
                value,
                site,
                is_try,
                ..
            } => {
                if let Some(v) = value {
                    self.take(st, v)?;
                    self.ends(st, s);
                }
                let exit = if *is_try { Exit::Try } else { Exit::Return };
                let filled = self.params_filled(st, RETURNS);
                self.also(filled);
                let live = self.leaving(st);
                self.scope_end(st, &live, End::Exit(exit, *site))?;
                st.ended = true;
            }
            St::Do { rhs, .. } => {
                self.rhs(st, rhs)?;
                self.cancel(st, rhs)?;
            }
            St::Trap => st.ended = true,
            St::Check(_) => {}
        }
        Ok(())
    }

    /// Rule N in placement mode: where one live edge of a join took
    /// a name another holds, the holding edges release it into the plan's
    /// edge table. In judging mode `join` refuses the disagreement.
    /// Walks a branch's arms from `st` and joins them into `st`. `walk`
    /// walks each arm from a copy of it and returns the edges in arm order,
    /// with the node that keys their rows. On a refusal, `st` is the entry,
    /// as if no arm had run.
    fn branch(
        &mut self,
        st: &mut State,
        walk: impl FnOnce(&mut Self, &State) -> Result<(Vec<State>, NodeId), Refusal>,
    ) -> Result<(), Refusal> {
        let (mut edges, site) = walk(self, st)?;
        self.equalize(&mut edges, &|i| (site, i as u32));
        *st = self.join(&edges)?;
        Ok(())
    }

    /// Rule N at a join: each live edge of `edges` releases what another
    /// edge took and it still holds, as rows keyed by `key(i)`, the node and
    /// edge number the builder states edge `i`'s drops at
    /// ([`MissingKind::Edge`], [`MissingKind::EdgePlace`]).
    fn equalize(&mut self, edges: &mut [State], key: &dyn Fn(usize) -> (NodeId, u32)) {
        // One live edge agrees with itself.
        if self.mode != Mode::Place || edges.iter().filter(|e| !e.ended).nth(1).is_none() {
            return;
        }
        let live: Vec<usize> = (0..edges.len()).filter(|i| !edges[*i].ended).collect();
        // A name every live edge has alike is owed nothing here, and only a
        // must-use or a heap name is owed anything.
        let owed = |n: &Name| self.releases(*n) || self.body.owes(*n).is_some();
        let held = |n: &Name| live.iter().any(|i| edges[*i].own(*n) != Own::Gone);
        let names: BTreeSet<Name> = (live.iter().skip(1))
            .flat_map(|i| edges[live[0]].differs(&edges[*i]))
            .filter(|n| owed(n) && held(n))
            .collect();
        // A must-use value disposed of on one edge only is refused, not
        // repaired, and the holding edges let it go.
        for n in &names {
            let gone = live.iter().any(|i| edges[*i].own(*n) == Own::Gone);
            if guard!(NeverDisposedJoin, gone && self.body.owes(*n).is_some()) {
                self.refusals.push(self.obligation(*n, false));
                for i in &live {
                    if edges[*i].own(*n) != Own::Gone {
                        self.unbind(&mut edges[*i], *n);
                    }
                }
            }
        }
        if (0..edges.len()).any(|i| key(i).0 == NodeId::NONE) {
            return;
        }
        for n in names {
            // A heapless name needs no edge row; `join` reconciles it.
            if !self.releases(n) {
                continue;
            }
            let held: Vec<usize> = live
                .iter()
                .copied()
                .filter(|i| edges[*i].own(n) != Own::Gone)
                .collect();
            // Rule N one level down: an edge lacking another's hole releases
            // that sub-place. An edge whose own hole overlaps the path is
            // left to the judgment.
            let mut union: Vec<String> = held
                .iter()
                .flat_map(|i| self.holes_owned(&edges[*i], n))
                .collect();
            union.sort();
            union.dedup();
            for i in &held {
                for h in &union {
                    let mine = self.holes_owned(&edges[*i], n);
                    if mine.iter().any(|hp| overlaps(hp, h)) {
                        continue;
                    }
                    // A row cannot spell a payload, so it releases the binder.
                    let (site, edge) = key(*i);
                    let (name, kind) = match self.payload_binder(&edges[*i], n, h) {
                        Some(b) => (b, MissingKind::Edge { edge }),
                        None => (
                            n,
                            MissingKind::EdgePlace {
                                edge,
                                path: h.clone(),
                            },
                        ),
                    };
                    self.owe(
                        &mut edges[*i],
                        Missing {
                            exit: Exit::Block,
                            site,
                            name,
                            kind,
                            holes: Vec::new(),
                        },
                    );
                    edges[*i].add_hole(n, h.clone());
                }
            }
            // The edge release takes nothing: a later refusal names what took
            // `n` on the edge that took it, not the statement judged last.
            let Some(taken) = (live.iter())
                .find(|i| edges[**i].own(n) == Own::Gone)
                .map(|i| edges[*i].taker(n).cloned())
            else {
                continue;
            };
            for i in held {
                let holes = self.holes_owned(&edges[i], n);
                let (site, edge) = key(i);
                self.owe(
                    &mut edges[i],
                    Missing {
                        exit: Exit::Block,
                        site,
                        name: n,
                        kind: MissingKind::Edge { edge },
                        holes,
                    },
                );
                self.unbind(&mut edges[i], n);
                edges[i].set_taker(n, taken.clone());
            }
        }
    }

    fn holes_owned(&self, st: &State, n: Name) -> Vec<String> {
        self.holes_of(st, n)
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// Refuses a name bound outside the loop `ctx` that the back edge `at`
    /// does not have as the loop's entry has it.
    fn back(&self, at: &State, ctx: &LoopCtx) -> Result<(), Refusal> {
        let outside = at.differs(&ctx.entry).into_iter();
        (outside.filter(|n| !ctx.bound_inside.contains(n)))
            .try_for_each(|n| self.agree(Point::Back(ctx), at, &ctx.entry, n))
    }

    /// Refuses the first way the name `n` differs between `a` and `b` that
    /// `point` rules out. At a join, `a` and `b` are two live edges, and a
    /// heapless name may differ: a later use of it is refused instead. At a
    /// back edge, `a` is the back edge and `b` the widened entry, and a back
    /// edge `Static` where the entry is `Held` owes less and agrees.
    fn agree(&self, point: Point, a: &State, b: &State, n: Name) -> Result<(), Refusal> {
        if !self.owned(n) {
            return Ok(());
        }
        let (oa, ob, heap) = (a.own(n), b.own(n), self.releases(n));
        // equalize releases a name one edge took on every edge that holds
        // it, so two edges disagree only at a join the builder gave no site.
        if matches!(point, Point::Join) && heap && (oa == Own::Gone) != (ob == Own::Gone) {
            let what = format!("a join where {} is gone on one edge only", self.info(n));
            return Err(self.refuse(self.here, rule!(KernelDefect, what)));
        }
        // A back edge that took `n` where the loop's entry still has it.
        let took = matches!(point, Point::Back(_))
            && guard!(LoopMoved, oa == Own::Gone && ob != Own::Gone);
        if guard!(NeverDisposedEdge, took && self.body.owes(n).is_some()) {
            return Err(self.obligation(n, false));
        }
        if took {
            return match a.taker(n) {
                Some((l, by, _, at, _)) if *by != By::Nothing => {
                    let r = self.refuse(*l, rule!(LoopMoved, s = self.src(n), by));
                    Err(Self::placed(r, at.as_ref()))
                }
                _ if !heap => Ok(()),
                // A release inside a loop of a name from outside it is an
                // edge release, which carries the take it repairs.
                _ => {
                    let what = format!("a back edge where nothing took {}", self.info(n));
                    Err(self.refuse(self.here, rule!(KernelDefect, what)))
                }
            };
        }
        let info = || self.info(n);
        match point {
            _ if !heap => return Ok(()),
            Point::Join if oa == Own::Gone => return Ok(()),
            Point::Back(ctx)
                if guard!(
                    LoopBound,
                    oa != ob && !(oa == Own::Static && ob == Own::Held)
                ) =>
            {
                // The store that bound `n` inside the loop.
                let (line, col) = (ctx.stores.iter().rev())
                    .find(|s| s.0 == n)
                    .map_or((self.here, 0), |s| (s.1, s.2));
                let mut r = self.refuse(line, rule!(LoopBound, info = info()));
                r.diagnostic.col = col;
                return Err(r);
            }
            _ => {}
        }
        let (ha, hb) = (self.holes_of(a, n), self.holes_of(b, n));
        if !guard!(JoinHole, ha != hb) {
            return Ok(());
        }
        // A hole a turn made would be taken again next turn. Only a prefix
        // `consume` makes a hole, so the taker is always `consume`.
        let made = ha.iter().find(|h| !hb.contains(h));
        Err(match (point, made) {
            (Point::Join, _) => self.refuse(self.here, rule!(JoinHole, info = info())),
            (Point::Back(_), Some(h)) => {
                let r = rule!(LoopHole, s = self.src(n), h = spell(h));
                let r = self.refuse(self.hole_line(a, n, h), r);
                self.copying_hole(a, n, h, r)
            }
            (Point::Back(_), None) => self.refuse(self.here, rule!(LoopHoleAt, info = info())),
        })
    }

    fn holes_of<'s>(&self, st: &'s State, n: Name) -> Vec<&'s str> {
        st.holes(n).iter().map(String::as_str).collect()
    }

    /// The state after a join, where every live edge agrees on every name
    /// ([`Kernel::agree`]). An alias ended or bound on any edge is so after
    /// the join. A heap name is `Held` unless every edge has it `Static`. A
    /// heapless name is gone if an edge took it, held if an edge holds it,
    /// and has every edge's holes.
    fn join(&self, edges: &[State]) -> Result<State, Refusal> {
        let live: Vec<&State> = edges.iter().filter(|s| !s.ended).collect();
        let Some(first) = live.first() else {
            let mut out = edges[0].clone();
            out.ended = true;
            return Ok(out);
        };
        let mut joined = (*first).clone();
        for other in &live[1..] {
            joined.merge_aliases(other);
            for n in first.differs(other) {
                self.agree(Point::Join, first, other, n)?;
                if !self.owned(n) {
                    continue;
                }
                if self.releases(n) {
                    if first.own(n) != other.own(n) {
                        joined.set_own(n, Own::Held);
                    }
                    continue;
                }
                let taken = (live.iter())
                    .filter(|s| s.own(n) == Own::Gone)
                    .find_map(|s| s.taker(n));
                match taken {
                    Some(t) => {
                        joined.set_own(n, Own::Gone);
                        joined.set_taker(n, Some(t.clone()));
                    }
                    // An edge that never bound it does not count.
                    None if live.iter().any(|s| s.own(n) != Own::Gone) => {
                        joined.set_own(n, Own::Held);
                    }
                    None => {}
                }
                for h in self.holes_owned(other, n) {
                    if !joined.holes(n).contains(&h) {
                        joined.add_hole(n, h);
                    }
                }
            }
        }
        Ok(joined)
    }
}
