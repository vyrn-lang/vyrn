//! The named core: every intermediate value has a name, every
//! access is a place, and every release the ownership plan decided is an
//! explicit [`St::Drop`]. The kernel (`kernel.rs`) checks over it that every
//! owned name is consumed exactly once on every path.
//!
//! The core takes three inputs it does not derive: the checker's type for
//! every expression ([`crate::NodeTypes`]), the plan's decisions
//! ([`vyrn_frontend::own::ReleasePlan`] and the placed [`Release`] rows), and
//! [`vyrn_frontend::declared::Owned`]. Where the plan placed a release a `Drop`
//! stands; where it did not, nothing stands, and the kernel decides whether
//! that is a leak. A construct this pass does not lower returns a [`Gap`], and
//! the instance counts as unlowered.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use vyrn_frontend::hash::{QuickMap, QuickSet};

use crate::effects::Waiting;
use vyrn_frontend::ast::Bound;
use vyrn_frontend::ast::{
    ArmBody, At, BinOp, Binder, Block, CallForm, Capability, Expr, FnId, Function, Head, Id,
    Intrinsic, Kind, LambdaBody, Literal, Mark, MethodId, MethodSig, NodeId, NodeMap, NodeSet,
    Pattern, Program, Sign, SourceBody, Speech, Step, Stmt, Turns, Type, TypeDecl, UnOp, Values,
    TUPLE,
};
use vyrn_frontend::declared::{CapsOf, NameMemo, Owned};
use vyrn_frontend::diagnostics::{Diagnostic, Fix};
use vyrn_frontend::effects::Walked;
use vyrn_frontend::layout::{self, Leaf, Width};
use vyrn_frontend::movecheck::{Judgment, JudgmentKey, Refusal};
use vyrn_frontend::own::{Bucket, DropKind, EdgeRow, Exit, Linear, MemoryRow, Ownership, Release};
use vyrn_frontend::prelude;
use vyrn_frontend::prelude::LayoutPart;
pub use vyrn_frontend::prelude::Spec;
use vyrn_frontend::prelude::{Operator, Role};
use vyrn_frontend::project::is_place_read;

use crate::fact_flow::Built;
use crate::kernel::{MissingKind, Root};
use crate::totals::Cell;
use crate::world::{Fns, Stated};
use crate::{Instance, NodeTypes, OutsideBody, World};
use vyrn_frontend::core::check::{Ensures, Guard, Invariant, Promise, Raises, Verdict};
use vyrn_frontend::core::{
    count_reads, names_in, rows, Arg, Arm, AtRead, Await, Body, BorrowKind, Callee, Cand, Copied,
    Ctor, Facts, Forked, Lanes, Lit, Memory, Name, NameInfo, NotOwned, Old, Op, Opaque, Payload,
    Place, ReadFrom, Rhs, Said, Site, Span, Spelled, St, Target, Test, Use, Val, Walk,
};
use vyrn_frontend::rule;
use vyrn_frontend::rules::{DeclName, Rule};

/// The path a field read takes out of its unnamed receiver: `.q.s` for
/// `mk().q.s`. `None` under an element. A `forced` read is a receiver of its
/// own ([`Builder::place`]): `.s` for `h.f.s` where `f` is `lazy`.
fn taken_path(e: &Expr, forced: &impl Fn(&Expr) -> bool) -> Option<String> {
    match e {
        Expr::Field { expr, field, .. } if !forced(e) => {
            Some(format!("{}.{field}", taken_path(expr, forced)?))
        }
        Expr::Call { name, .. } if name == vyrn_frontend::project::AT => None,
        _ => Some(String::new()),
    }
}

/// The borrow a parameter's capability makes; `None` for `consume`.
/// `lambda` marks a lambda's parameter.
fn param_borrow(cap: Capability, name: &str, lambda: bool) -> Option<BorrowKind> {
    let cap = match cap {
        Capability::Read => "read",
        Capability::Modify => "modify",
        Capability::Consume => return None,
    };
    Some(BorrowKind::Param {
        cap,
        of: name.to_string(),
        lambda,
    })
}

/// Whether `f` writes a `consume` of `name` or of a part of it.
fn empties(f: &Function, name: &str) -> bool {
    let Some(body) = f.body.written() else {
        return false;
    };
    let mut found = false;
    vyrn_frontend::ast::each_expr(body, &mut |e| {
        if let Expr::Consume { place, .. } = e {
            found |= vyrn_frontend::ast::place_path(place).is_some_and(|(root, _)| root == name);
        }
        !found
    });
    found
}

/// The number a `std/runtime/memory` function answers that asks only for a width: of an
/// address, or of the fields of the `intrinsic type` a literal names.
fn width_of(e: &Expr, w: Width) -> Option<Lit> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let bytes = i64::from(w.bytes());
    let n = match (
        name.strip_prefix(vyrn_frontend::loader::MEM_PREFIX)?,
        args.as_slice(),
    ) {
        ("addrBytes", []) => bytes,
        ("addrShift", []) => bytes.trailing_zeros().into(),
        // Of 64-bit addresses, the highest an `Int64` holds.
        ("addrMax", []) => ((1i128 << (8 * bytes)) - 1).min(i64::MAX.into()) as i64,
        ("fieldBytes", [Expr::Str(ty, _)]) => layout::header_size(ty, w)?.into(),
        _ => return None,
    };
    Some(Lit::Int(n))
}

/// A `std/runtime/memory` access to the header part `"T.f"` of the value at `base`, which
/// [`layout::header_part`] states: the primitive that reads or writes it, `None`
/// for the part's address alone, then the base, the part's offset and the stored
/// value. The core builder lowers it to that primitive at base plus the offset, so
/// its row holds no name. A part the layouts do not state, or one of another width
/// than the primitive's, stays a call the emitter refuses.
#[allow(clippy::type_complexity)]
fn part_at<'e>(
    name: &str,
    args: &'e [Expr],
    types: &dyn vyrn_frontend::types::Decls,
) -> Option<(Option<&'static str>, &'e Expr, u32, Option<&'e Expr>)> {
    let (Expr::Str(part, _), v) = (args.get(1)?, args.get(2)) else {
        return None;
    };
    let (prim, part_is) = match name.strip_prefix(vyrn_frontend::loader::MEM_PREFIX)? {
        "partAt" => (None, None),
        "load8At" => (Some("load8"), Some(LayoutPart::One(Leaf::I8))),
        "load32At" => (Some("load32"), Some(LayoutPart::One(Leaf::I32))),
        "load64At" => (Some("load64"), Some(LayoutPart::One(Leaf::I64))),
        "loadAddrAt" => (Some("loadAddr"), Some(LayoutPart::Addr)),
        "store8At" => (Some("store8"), Some(LayoutPart::One(Leaf::I8))),
        "store32At" => (Some("store32"), Some(LayoutPart::One(Leaf::I32))),
        "store64At" => (Some("store64"), Some(LayoutPart::One(Leaf::I64))),
        "storeAddrAt" => (Some("storeAddr"), Some(LayoutPart::Addr)),
        _ => return None,
    };
    let (off, is) = layout::header_part(part, Width::of(types))?;
    (part_is.is_none_or(|p| is == p)).then_some((prim, &args[0], off, v))
}

/// The literal a literal expression is; `None` for any other expression.
/// This is the one statement of which forms are literals.
/// [`Builder::rhs_inner`] also names the five because its match is
/// exhaustive on purpose, and asks here for the answer.
fn lit_of(e: &Expr) -> Option<Lit> {
    Some(match e {
        Expr::Int(v, _) => Lit::Int(*v),
        Expr::Byte(v, _) => Lit::Byte(*v),
        Expr::Float(v, _) => Lit::Float(*v),
        Expr::Bool(v, _) => Lit::Bool(*v),
        Expr::Str(s, _) => Lit::Str(s.clone()),
        _ => return None,
    })
}

/// The type of the literal `l`; `None` where a literal alone does not say it.
fn lit_ty(l: &Lit) -> Option<Type> {
    Some(match l {
        Lit::Int(_) => Type::Int,
        Lit::Byte(_) => Type::IntN {
            bits: 8,
            signed: false,
        },
        Lit::Float(_) => Type::Float,
        Lit::Bool(_) => Type::Bool,
        Lit::Str(_) => Type::string(),
        Lit::Const(_) | Lit::Opaque(_) => return None,
    })
}

fn lit_of_literal(l: &Literal) -> Lit {
    match l {
        // An `Int` row holds a `UInt64`'s bits.
        Literal::Int(n) => Lit::Int(*n as i64),
        Literal::Bool(b) => Lit::Bool(*b),
        Literal::Str(s) => Lit::Str(s.clone()),
    }
}

/// The place of the first arm of the `match` `m` whose pattern is a written `_`.
fn wild_arm(m: &Expr) -> Option<usize> {
    let Expr::Match { arms, .. } = m else {
        return None;
    };
    (arms.iter()).position(|a| matches!(a.pattern, Pattern::Wild(_)))
}

/// `v` in the pattern around the payload the `match` `m` reads.
fn within(m: &Expr, v: &str) -> String {
    match m {
        Expr::Match { nest: Some(n), .. } => match &n.within {
            Some(around) => around.replacen("{}", v, 1),
            None => v.to_string(),
        },
        _ => v.to_string(),
    }
}

/// The store of `value` in the result name `res` of a construct whose branches
/// each make it.
fn stored_in(res: Name, value: Val, line: usize) -> St {
    St::Store {
        place: Place::Name(res),
        value,
        old: Old::Nothing,
        line,
        col: 0,
        site: Site::None,
        releases: false,
        holes: Vec::new(),
    }
}

/// Takes the `let` of each of `slots` out of the lists under `s`, into `kept`. A
/// loop's own stay in its turn.
fn lift_kept(s: &mut St, slots: &[Name], kept: &mut Vec<St>) {
    if matches!(s, St::Loop { .. }) {
        return;
    }
    for list in s.lists_mut() {
        for i in (0..list.len()).rev() {
            match &mut list[i] {
                St::Let(n, _) if slots.contains(n) => kept.push(list.remove(i)),
                s => lift_kept(s, slots, kept),
            }
        }
    }
}

/// Puts the rows `f` answers for a name stored into `res` in place of the store.
fn relend(ss: &mut Vec<St>, res: Name, f: &mut dyn FnMut(Name, usize) -> Option<Vec<St>>) {
    let mut i = 0;
    while i < ss.len() {
        match &mut ss[i] {
            St::Store {
                place: Place::Name(n),
                value: Val::Name(v),
                line,
                ..
            } if *n == res => {
                let Some(rows) = f(*v, *line) else {
                    i += 1;
                    continue;
                };
                let len = rows.len();
                ss.splice(i..=i, rows);
                i += len;
            }
            s => {
                s.lists_mut().for_each(|l| relend(l, res, f));
                i += 1;
            }
        }
    }
}

/// Calls `f` on every row of `ss` and every row under it, in program order,
/// each before the rows it holds.
fn each_row_mut(ss: &mut [St], f: &mut dyn FnMut(&mut St)) {
    for s in ss {
        f(s);
        s.lists_mut().for_each(|l| each_row_mut(l, f));
    }
}

/// A construct this pass does not lower. The instance is neither accepted nor
/// refused; the corpus test counts these by `what`.
#[derive(Debug, Clone)]
pub struct Gap {
    pub what: &'static str,
    /// A callee's or a binding's name; empty when `what` says it all.
    pub detail: String,
    pub line: usize,
    /// Set when this is a rule the program breaks rather than a gap: the
    /// refusal, which the placer reports as it reports the kernel's. A rule
    /// about a keyword lives here because the kernel has none
    /// (`consume make()` and `make()` are one value to it).
    pub rule: Option<Box<Diagnostic>>,
}

/// A place argument as the source wrote it: `a` or `a.f`.
fn written(e: &Expr) -> String {
    match e {
        Expr::Var { name, .. } => name.clone(),
        Expr::Field { expr, field, .. } => format!("{}.{field}", written(expr)),
        _ => String::new(),
    }
}

/// Whether `rhs` is a validated type's constructor over a literal, which
/// hands the literal back.
fn over_a_literal(rhs: &Rhs) -> bool {
    matches!(rhs, Rhs::Call { kind: Callee::Named | Callee::Proven, args, .. }
        if matches!(args.as_slice(), [(Arg::Val(Val::Lit(l)), _)] if !matches!(l, Lit::Opaque(_))))
}

/// Whether the block of `e`'s value is a callee's
/// ([`NameInfo::receiver_malloc`]).
fn mallocs(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. } if !name.starts_with('@'))
}

/// A field read or an element read, whatever its receiver: the reads whose
/// receiver [`Builder::place`] binds to a temporary when it names no place.
fn reads_a_part(e: &Expr) -> bool {
    match e {
        Expr::Field { .. } => true,
        Expr::Call { name, args, .. } => name == "@at" && args.len() == 2,
        _ => false,
    }
}

/// Refuses a `consume` whose operand names no place. `by_loop` picks the
/// wording for `for x in consume xs` over a prefix `consume`
/// (`movecheck::TakeForm`). Both rules are syntactic, so they hold for
/// heapless types too.
fn take_names_a_place(
    e: &Expr,
    places: &QuickSet<String>,
    line: usize,
    by_loop: bool,
) -> Result<(), Gap> {
    if vyrn_frontend::ast::place_path(e).is_some() {
        return Ok(());
    }
    if let Some((_, path)) = vyrn_frontend::project::element_path(e, places) {
        let container = vyrn_frontend::project::element_container(&path);
        let more = vec![rule!(SwapRemove, container)];
        return refuse(rule!(ElementTaken, path), more, line);
    }
    let rule = match by_loop {
        true => rule!(LoopTakesNothing),
        false => rule!(ConsumeTakesNothing),
    };
    refuse(rule, Vec::new(), line)
}

/// The scrutinee a binder borrows: its name, where the construct does not
/// own it. `None` where it does, whose payloads are the construct's to give.
fn borrow_root(sv: &Val, owns: bool) -> Option<Name> {
    match sv {
        Val::Name(n) if !owns => Some(*n),
        _ => None,
    }
}

/// The sites of the candidate constructs that are their value's last owner,
/// decided over the first build's core.
///
/// A construct takes its value where nothing reads the name after it (a
/// payload binder is a name of its own) and where the binding and the
/// construct stand under the same loops, so one value is not taken twice. A
/// [`Cand::Switch`] takes where no path from the switch reads the name again,
/// so a switch in each branch of an `if` takes; a [`Cand::Loop`] where the
/// last read is deeper than the binding, so inside the loop.
///
/// A read of a borrow reads the names it was bound out of. A borrow of the
/// switch's own payload does not count against that switch, whose take gives
/// the payload away, nor against a switch in another branch, which no path
/// joins to it. A borrow of a part of the payload read after the switch does
/// count: the take releases the payload where its arm ends.
///
/// The key of a [`Cand::Join`] is answered where the join may not take: a
/// path reads the scrutinee again, or a turn of a loop would. So is the
/// [`NodeId::made`] of a switch on a temporary it does not take, which the
/// frame releases after the last read.
///
/// A release row is not a read. The rows are derived from the take; letting
/// a row decide the take made the answer depend on rows the placer had just
/// added, and the second build then seeded a different take.
fn last_owner(top: &Body) -> NodeSet {
    let mut out = NodeSet::default();
    for f in top.frames() {
        if f.cands.is_empty() {
            continue;
        }
        let mut w = Reads {
            names: &f.names,
            cands: &f.cands,
            deep: vec![0; f.names.len()],
            bound: vec![usize::MAX; f.names.len()],
            handed: vec![false; f.names.len()],
            lenders: vec![Vec::new(); f.names.len()],
            switches: Vec::new(),
            open: Vec::new(),
            left: Vec::new(),
        };
        w.stmts(&f.stmts, 0);
        for p in &f.params {
            w.bound[p.index()] = 0;
        }
        for (site, n, kind) in &f.cands {
            let takes = match kind {
                Cand::Switch => {
                    let at = (w.switches.iter()).find(|s| s.site == *site && s.on == *n);
                    at.is_some_and(|s| !s.read_after && w.bound[n.index()] == s.depth)
                }
                Cand::Loop => {
                    w.bound[n.index()] != usize::MAX && w.deep[n.index()] > w.bound[n.index()]
                }
                Cand::Elem => w.handed[n.index()],
                Cand::Join(switch) => {
                    let at = (w.switches.iter()).find(|s| s.site == *switch && s.on == *n);
                    at.is_none_or(|s| s.read_after || w.bound[n.index()] != s.depth)
                }
            };
            if takes {
                out.insert(*site);
            } else if f.names[n.index()].is_temp()
                && (w.switches.iter()).any(|s| s.kept && s.site == *site && s.on == *n)
            {
                out.insert(site.made());
            }
        }
    }
    out
}

/// The receiver, inside `value`, of the rebuilding call whose result a store
/// into `name` and its `steps` puts back where it came from: `p.xs` in
/// `p.xs = p.xs.push(v)`. The call hands its receiver's buffer to its result,
/// so any other store would leave the buffer in two places. In a chain of such
/// calls the receiver is gone before a later argument runs, so that argument
/// may not read `name`, nor call what could.
fn put_back<'s>(
    value: &Expr,
    name: &str,
    steps: impl DoubleEndedIterator<Item = &'s Step>,
) -> Option<NodeId> {
    let rebuilds =
        |e: &Expr| matches!(e, Expr::Call { name: f, .. } if vyrn_frontend::prelude::rebuilds(f));
    let Expr::Call { args, .. } = value else {
        return None;
    };
    let (recv, more) = args.split_first().filter(|_| rebuilds(value))?;
    if !rebuilds(recv) {
        return is_place(recv, name, steps).then(|| recv.id());
    }
    let mut reads = false;
    for a in more {
        vyrn_frontend::ast::each_expr_in(a, &mut |e| {
            reads |= match e {
                Expr::Var { name: n, .. } => n == name,
                Expr::Call { name: f, .. } => f != vyrn_frontend::project::AT,
                _ => false,
            };
            !reads
        });
    }
    put_back(recv, name, steps).filter(|_| !reads)
}

/// The `+` that is `value`, where a store into `name` and its `steps` puts its
/// result back where its first operand came from: `p.s + a + b` in
/// `p.s = p.s + a + b`. `None` where the call in `p.s + a + f()` may write `name`,
/// as any call may where `name` is module `state`: the sum before it is made first.
fn appends_to<'s>(
    value: &Expr,
    name: &str,
    state: bool,
    steps: impl DoubleEndedIterator<Item = &'s Step>,
) -> Option<NodeId> {
    let writes = |e: &Expr| {
        vyrn_frontend::ast::calls_with(e, &|args| {
            state || (args.iter()).any(|a| vyrn_frontend::ast::mentions_place(a, name))
        })
    };
    let mut first = value;
    while let Expr::Binary {
        op: BinOp::Add,
        lhs,
        rhs,
        ..
    } = first
    {
        let joined = matches!(&**lhs, Expr::Binary { op: BinOp::Add, .. });
        if joined && writes(rhs) {
            return None;
        }
        first = lhs;
    }
    (!std::ptr::eq(first, value) && is_place(first, name, steps)).then(|| value.id())
}

/// Whether `e` is the place `steps` reach from `name`.
fn is_place<'s>(
    mut e: &Expr,
    name: &str,
    steps: impl DoubleEndedIterator<Item = &'s Step>,
) -> bool {
    use vyrn_frontend::project::{AT, ELEM};
    for step in steps.rev() {
        e = match (e, step) {
            (Expr::Field { expr, field, .. }, Step::Field(f, _)) if field == f => expr,
            (Expr::Call { name: at, args, .. }, Step::Index(i))
                if (at == AT || at == ELEM) && args.len() == 2 && same_index(&args[1], i) =>
            {
                &args[0]
            }
            _ => return false,
        };
    }
    matches!(e, Expr::Var { name: n, .. } if n == name)
}

/// Whether two indices of one statement name one element: they read alike and
/// call nothing, because a second call may answer another index.
fn same_index(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Var { name: a, .. }, Expr::Var { name: b, .. }) => a == b,
        (
            Expr::Field {
                expr: a, field: f, ..
            },
            Expr::Field {
                expr: b, field: g, ..
            },
        ) => f == g && same_index(a, b),
        (
            Expr::Binary {
                op: o,
                lhs: a,
                rhs: x,
                ..
            },
            Expr::Binary {
                op: p,
                lhs: b,
                rhs: y,
                ..
            },
        ) => o == p && same_index(a, b) && same_index(x, y),
        (Expr::Int(..) | Expr::Str(..) | Expr::Byte(..), _) => a == b,
        _ => false,
    }
}

/// The name a place is rooted at, as a value. `None` for module state.
fn root_name(p: &Place) -> Option<Val> {
    match p {
        Place::Name(n) => Some(Val::Name(*n)),
        Place::Global(_) => None,
        Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => root_name(b),
    }
}

/// One frame's reads: the loop depth of each name's last read, the loop depth
/// it was bound at, and every switch over a bare name. See [`last_owner`].
struct Reads<'a> {
    names: &'a [NameInfo],
    cands: &'a [(NodeId, Name, Cand)],
    deep: Vec<usize>,
    bound: Vec<usize>,
    /// Whether the name was handed on rather than only read ([`Cand::Elem`]).
    handed: Vec<bool>,
    lenders: Vec<Vec<Lender>>,
    switches: Vec<Switched>,
    /// The switches on a path to the row being read, by their place in
    /// `switches`. One in another branch of an `if` or a `match` is not.
    open: Vec<usize>,
    /// The switches the branches read so far opened, which are open again after
    /// the last branch.
    left: Vec<usize>,
}

/// A name a borrow was bound out of, and the switch whose payload it is, by its
/// place in [`Reads::switches`], with how much of that payload it reads.
type Lender = (Name, Option<usize>, Lent);

/// How much of a switch's payload a borrow reads.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lent {
    /// The binder itself.
    Binder,
    /// A name the payload was handed to whole, which owns it where the switch
    /// takes, so a part read through that name is the name's.
    Handed,
    /// A part of it, which the arm's end releases where the switch takes.
    Part,
}

/// A switch over the bare name `on`, under `depth` loops.
struct Switched {
    site: NodeId,
    on: Name,
    depth: usize,
    /// The switches on `on` that every path to this one passed: a payload one of
    /// them lent is read out of what this one would take.
    earlier: Vec<usize>,
    /// Whether a path from the switch reads `on` again.
    read_after: bool,
    /// Whether the row being read follows the arms.
    closed: bool,
    /// Whether such a row reads a part of what the switch lent.
    kept: bool,
}

impl Reads<'_> {
    fn stmts(&mut self, stmts: &[St], depth: usize) {
        for st in stmts {
            // A release the plan placed is not the core's: see [`last_owner`]. The
            // reader's own `drop` has a line.
            if matches!(st, St::Row { .. } | St::Drop(_, _, 0, _)) {
                continue;
            }
            st.operands(&mut |v, u| {
                let Val::Name(n) = *v else { return };
                if u == Use::Bind {
                    self.bound[n.index()] = depth;
                    return;
                }
                for &i in &self.open {
                    let s = &mut self.switches[i];
                    let again = |(m, by, lent): &Lender| {
                        s.on == *m
                            && by.is_none_or(|j| {
                                s.earlier.contains(&j) || *lent == Lent::Part && s.closed && j == i
                            })
                    };
                    let lent = self.lenders[n.index()].iter().any(again);
                    s.kept |= lent && s.closed;
                    s.read_after |= lent || s.on == n;
                }
                let n = n.index();
                self.deep[n] = depth;
                self.handed[n] |= matches!(u, Use::Hand | Use::Key);
            });
            self.lend(st, None);
            // The reader's `drop` hands the value on; a placed release has
            // line 0 and is the plan's.
            if let St::Drop(n, _, line, _) = st {
                self.handed[n.index()] |= *line > 0;
            }
            // A loop over `consume g` takes `g` into its container, and a
            // union the record that crosses into it ([`Builder::into_union`]).
            if let St::Let(t, Rhs::Val(Val::Name(n))) = st {
                let (t, n) = (&self.names[t.index()], n.index());
                self.handed[n] |= t.for_consume || t.is_temp() && t.ty != self.names[n].ty;
            }
            // A take out of a sub-place hands that part on, so what is left
            // is this turn's: `out.push(consume p.value)` in a `for p in ..`.
            if let St::Let(_, Rhs::Take(p))
            | St::Do {
                rhs: Rhs::Take(p), ..
            } = st
            {
                if let Some(Val::Name(n)) = root_name(p) {
                    self.handed[n.index()] = true;
                }
            }
            let St::Switch { on, arms, .. } = st else {
                let inner = depth + usize::from(matches!(st, St::Loop { .. }));
                let (before, left) = (self.open.len(), self.left.len());
                for l in st.lists() {
                    self.stmts(l, inner);
                    self.left.extend(self.open.drain(before..));
                }
                self.open.extend(self.left.drain(left..));
                continue;
            };
            let at = self.switches.len();
            if let (Val::Name(n), Some(a)) = (on, arms.first()) {
                let same = |i: &usize| self.switches[*i].on == *n;
                let earlier = self.open.iter().copied().filter(same).collect();
                self.open.push(at);
                self.switches.push(Switched {
                    site: a.site,
                    on: *n,
                    depth,
                    earlier,
                    read_after: false,
                    closed: false,
                    kept: false,
                });
            }
            let (before, left) = (self.open.len(), self.left.len());
            for a in arms {
                for b in &a.binds {
                    self.bound[b.index()] = depth;
                }
                // The rows that read a binder out of the scrutinee
                // are the binder's, not a read of the scrutinee.
                let (reads, rest) = a.body.split_at(a.reads(on).len());
                reads.iter().for_each(|r| self.lend(r, Some(at)));
                // A temporary's binders have no such row.
                if let Val::Name(on) = on {
                    for b in &a.binds {
                        let from = &mut self.lenders[b.index()];
                        if from.is_empty() && self.names[b.index()].borrow {
                            from.push((*on, Some(at), Lent::Binder));
                        }
                    }
                }
                self.stmts(rest, depth);
                self.left.extend(self.open.drain(before..));
            }
            self.open.extend(self.left.drain(left..));
            if let Some(s) = self.switches.get_mut(at) {
                s.closed = true;
            }
        }
    }

    /// Records what the borrow `st` binds or stores into was bound out of, `by`
    /// the switch whose payload it reads.
    fn lend(&mut self, st: &St, by: Option<usize>) {
        let n = match st {
            St::Let(n, _) => *n,
            St::Store {
                place: Place::Name(n),
                ..
            } => *n,
            _ => return,
        };
        // A payload binder is the payload's address, whatever it owns.
        if by.is_none() && !self.names[n.index()].borrow {
            return;
        }
        let whole = |r: &Rhs| matches!(r, Rhs::Val(_) | Rhs::Read(Place::Name(_)));
        // A binder of a switch on a payload reads a part of that payload, unless
        // that switch takes the payload in its turn ([`Takes::Part`]).
        let takes = |s: &Switched| {
            (self.cands.iter()).any(|c| (c.0, c.1, c.2) == (s.site, s.on, Cand::Switch))
        };
        let part = match by {
            Some(at) => self.switches.get(at).is_none_or(|s| !takes(s)),
            None => matches!(st, St::Let(_, r) if !whole(r)),
        };
        let on = |l: Lent| match (l, part) {
            (Lent::Binder, true) => Lent::Part,
            (Lent::Binder, false) => Lent::Handed,
            (l, _) => l,
        };
        let mut from = std::mem::take(&mut self.lenders[n.index()]);
        st.operands(&mut |v, u| match v {
            Val::Name(m) if u != Use::Bind && *m != n => {
                from.push((*m, by, Lent::Binder));
                let more = self.lenders[m.index()].iter();
                from.extend(more.map(|(m, by, l)| (*m, *by, on(*l))));
            }
            _ => {}
        });
        from.sort_unstable_by_key(|(m, by, l)| (m.index(), *by, *l));
        from.dedup();
        self.lenders[n.index()] = from;
    }
}

/// Whether the `match` `e` is a given member's, which builds each case it takes
/// apart again ([`vyrn_frontend::ctor::REBUILT`]).
fn rebuilds(e: &Expr) -> bool {
    let Expr::Match { arms, .. } = e else {
        return false;
    };
    let ours = |b: &Binder| b.name.starts_with(vyrn_frontend::ctor::REBUILT);
    arms.iter()
        .any(|a| matches!(&a.pattern, Pattern::Variant(_, bs, _) if bs.iter().any(ours)))
}

/// How a construct takes a scrutinee that is a name.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    /// A `?` or a part's read borrows it.
    Never,
    /// A `match` takes it where it is the name's last owner.
    Last,
    /// A `match` a nested pattern made takes the payload it reads where, too,
    /// the `match` around it took the whole.
    Part,
}

impl Takes {
    /// How the `match` `e` does.
    fn of(e: &Expr) -> Takes {
        match e {
            Expr::Match { nest: Some(n), .. } if n.within.is_some() => Takes::Part,
            _ => Takes::Last,
        }
    }
}

/// The kind of an expression, for a gap's detail: [`crate::kind`], except that
/// the five literals answer as one and a builtin call is named apart.
fn expr_kind(e: &Expr) -> &'static str {
    match e {
        Expr::Int(_, _)
        | Expr::Byte(_, _)
        | Expr::Float(_, _)
        | Expr::Bool(_, _)
        | Expr::Str(_, _) => "literal",
        Expr::Call { name, .. } if name.starts_with('@') => "builtin call",
        _ => crate::kind(e),
    }
}

/// `v` as an argument its call takes.
fn held(v: Val) -> (Arg, Capability) {
    (Arg::Val(v), Capability::Consume)
}

/// The call that builds the case `name` of `to` over its stored fields.
fn case_value(name: &str, args: Vec<(Arg, Capability)>, to: &Type) -> Rhs {
    Rhs::Call {
        callee: name.into(),
        args,
        write_back: false,
        kind: Callee::Ctor,
        ret: Some(to.clone()),
        solved: Vec::new(),
        targets: Vec::new(),
        awaits: None,
    }
}

fn gap<T>(what: &'static str, line: usize) -> Result<T, Gap> {
    Err(Gap {
        what,
        detail: String::new(),
        line,
        rule: None,
    })
}

fn gap_d<T>(what: &'static str, detail: &str, line: usize) -> Result<T, Gap> {
    Err(Gap {
        what,
        detail: detail.to_string(),
        line,
        rule: None,
    })
}

/// A rule the program breaks. Lowering stops as at a gap, and the placer
/// reports `rule` at `line`, with the ways out `more`, as it reports the
/// kernel's refusals.
fn refuse<T>(rule: Rule, more: Vec<Rule>, line: usize) -> Result<T, Gap> {
    refused(crate::rules::refusal(line, rule, more))
}

/// The refusal `d`, which the program breaks.
fn refused<T>(d: Diagnostic) -> Result<T, Gap> {
    Err(Gap {
        what: "a rule the program breaks",
        detail: String::new(),
        line: d.line,
        rule: Some(Box::new(d)),
    })
}

/// Every builtin the row specifies, by name: each
/// [`vyrn_frontend::prelude::Builtin::spec`], then a [`Spec::Routes`] row per
/// route, then each intrinsic's operation ([`prelude::intrinsic_ops`]).
///
/// The emitter answers each from the row alone
/// (`vyrn_codegen::direct::Fn_::core_call`), so a name added here needs an
/// emission there. The codegen test `builtin_rows_all_emit` refuses a
/// [`Spec::Bits`] row with no instruction.
pub fn builtin_rows() -> &'static [(&'static str, Spec)] {
    static ROWS: std::sync::OnceLock<Vec<(&'static str, Spec)>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| {
        let all = prelude::builtins();
        let specs = all.iter().filter_map(|b| Some((b.name, b.spec.clone()?)));
        let routes = all
            .iter()
            .flat_map(|b| (b.gen_route.iter()).map(|f| (b.name, Spec::Routes(*f))));
        let ops = prelude::intrinsic_ops().iter().flat_map(|o| {
            let gen = o.gen_route.map(|g| (o.name, Spec::Routes(g)));
            std::iter::once((o.name, o.spec.clone())).chain(gen)
        });
        specs.chain(routes).chain(ops).collect()
    })
}

/// The callee an operator's operands are arguments of: a String `+` is
/// `@concat`, and every other operator reads its operands the same way.
const OPERANDS: &str = "@concat";
/// The reserved callee of a `+` stored back where its first operand came from
/// ([`Builder::str_append`]).
pub const APPEND: &str = "@strAppend";
/// The reserved callee of a structural copy.
pub const COPY: &str = "@copy";

/// [`COPY`] of a value that holds a type with an `impl Copy` of its own. Its row
/// states no clause: that `copy` answers what it likes, so nothing shows that
/// the copy is its receiver.
pub const COPY_PARTS: &str = "@copyParts";

/// The name a program writes for the row `callee`: a copy is `copy` whether or not a
/// part of the value has its own.
pub fn written_row(callee: &str) -> &str {
    match callee {
        COPY | COPY_PARTS => prelude::method_surface(COPY),
        c => c,
    }
}

/// `@copyFrom` of elements that hold a type with an `impl Copy` of its own,
/// which states no clause either.
pub const COPY_FROM_PARTS: &str = "@copyFromParts";

/// The row [`builtin_rows`] holds for `name`. A routed name has a row per
/// route; a generator host's build takes [`vyrn_frontend::loader::routed_builtin`]'s.
pub fn builtin_row(name: &str, gen_host: bool) -> Option<&'static Spec> {
    // The rows sorted by name, and where each name's are.
    type ByName = (
        Vec<&'static (&'static str, Spec)>,
        QuickMap<&'static str, std::ops::Range<usize>>,
    );
    static BY_NAME: std::sync::OnceLock<ByName> = std::sync::OnceLock::new();
    let (rows, at) = BY_NAME.get_or_init(|| {
        let mut rows: Vec<_> = builtin_rows().iter().collect();
        rows.sort_by_key(|(n, _)| *n);
        let mut at = QuickMap::with_capacity_and_hasher(rows.len(), Default::default());
        for (i, (n, _)) in rows.iter().enumerate() {
            at.entry(*n).or_insert(i..i).end = i + 1;
        }
        (rows, at)
    });
    let rows = &rows[at.get(name)?.clone()];
    let routed = vyrn_frontend::loader::routed_builtin(name, gen_host);
    let answers = |s: &Spec| {
        routed.is_none_or(|f| matches!(s, Spec::Routes(g) | Spec::Traps(Some(g)) if *g == f))
    };
    rows.iter().map(|(_, s)| s).find(|s| answers(s))
}

/// The shapes among `body`'s rows that no emitter reads from the core, in
/// source order, each once; empty means the rows carry the body end to end.
/// Tags: `Call:<who>:<name>` for a callee the emitter's function table does
/// not answer, `Read:<kind>` and `Take:<kind>` for a place, `Opaque:<what>`
/// for a row that names no value, and `Lambda`. `tests/all/coredrive.rs` ranks
/// them.
pub fn gaps(body: &Body) -> Vec<String> {
    let mut out = Vec::new();
    for (s, _) in rows(&body.stmts) {
        if let St::Let(_, r) | St::Do { rhs: r, .. } = s {
            gaps_rhs(body, r, &mut out);
        }
        s.operands(&mut |v, _| {
            if let Val::Lit(Lit::Opaque(k)) = v {
                out.push(format!("Opaque:{k:?}"));
            }
        });
    }
    let mut seen = vyrn_frontend::hash::QuickSet::default();
    out.retain(|t| seen.insert(t.clone()));
    out
}

/// Ends every list of `ss` at its `trap`, because nothing after one runs.
/// An `if` or a `switch` whose every arm ends at one is a `trap` too.
///
/// Builders extend a list after a `panic` in value position (the join's
/// store, the call it feeds, an arm's releases), and a builder cannot cut its
/// own list because its caller extends it afterwards.
fn cut(ss: &mut Vec<St>) {
    ss.iter_mut().flat_map(St::lists_mut).for_each(cut);
    if let Some(i) = ss.iter().position(traps) {
        ss.truncate(i + 1);
    }
}

/// Whether every path through `s` ends at a `trap`. A `loop` or a `block`
/// may be left by a `break` before its last row, so neither is one.
fn traps(s: &St) -> bool {
    let ends = |ss: &[St]| ss.last().is_some_and(traps);
    match s {
        St::Trap => true,
        St::If { then, els, .. } => ends(then) && ends(els),
        St::Switch { arms, .. } => !arms.is_empty() && arms.iter().all(|a| ends(&a.body)),
        _ => false,
    }
}

/// Whether every path through `ss` ends in a `return` or a `trap`: the rule
/// "must return T on all paths", stated once for a function and a lambda.
/// A row after one that ends is never reached. A loop may run zero times or
/// be left by a `break`, so it ends nothing.
pub(crate) fn returns(ss: &[St]) -> bool {
    ends(ss, false)
}

/// Whether every path through `ss` leaves the block it is in: by a `return`, a
/// `trap` or, where `jumps`, a `break` or a `continue`.
fn ends(ss: &[St], jumps: bool) -> bool {
    ss.iter().any(|s| match s {
        St::Return { .. } | St::Trap => true,
        St::Break { .. } | St::Continue { .. } => jumps,
        St::If { then, els, .. } => ends(then, jumps) && ends(els, jumps),
        St::Switch { arms, .. } => !arms.is_empty() && arms.iter().all(|a| ends(&a.body, jumps)),
        St::Block { body, .. } => ends(body, jumps),
        St::Let(..)
        | St::Do { .. }
        | St::Store { .. }
        | St::Drop(..)
        | St::Row { .. }
        | St::Loop { .. }
        | St::Check(_) => false,
    })
}

vyrn_frontend::body_scope_descent!(ReturnVisit, return_block, return_stmt, return_expr);

/// Whether `s` holds a `return` of its own frame, outside any lambda.
fn holds_return(s: &Stmt) -> bool {
    struct Seen(bool);
    impl ReturnVisit<'_> for Seen {
        const SCOPED: bool = false;

        fn stmt(&mut self, s: &Stmt, _: &vyrn_frontend::hash::QuickSet<String>) {
            self.0 |= matches!(s, Stmt::Return { .. });
        }

        fn expr(&mut self, e: &Expr, _: &vyrn_frontend::hash::QuickSet<String>) -> bool {
            !matches!(e, Expr::Lambda { .. })
        }
    }
    let mut seen = Seen(false);
    return_stmt(s, &mut Default::default(), &mut seen);
    seen.0
}

/// The refusal of a frame that can end without the value it owes, which
/// `said` states from the type owed.
fn falls_through(body: &mut Body, owes: &Type, said: impl FnOnce(String) -> Said) {
    if *owes != Type::Unit && !returns(&body.stmts) {
        body.refused.push(said(owes.to_string()));
    }
}

/// The tags of a right-hand side the emitter has no reader for.
fn gaps_rhs(body: &Body, r: &Rhs, out: &mut Vec<String>) {
    match r {
        // A take of a key has no reader; every other place read or take has.
        Rhs::Take(Place::Key(..)) => out.push("Take:Key".into()),
        Rhs::Call { callee, kind, .. } => {
            // The emitter reads a declared function, a constructor, a builtin
            // with a row, and a call through a stored value (one call to its
            // signature's dispatcher). A call through a `fn`-typed parameter
            // waits on the specialization. A routed name has a row under
            // either host, so the host is not read.
            if !matches!(
                kind,
                Callee::Fn(_) | Callee::Bound | Callee::Ctor | Callee::Named | Callee::Proven
            ) && builtin_row(callee, false).is_none()
                && !kind.value().is_some_and(|n| !body.params.contains(&n))
            {
                let tag = match kind {
                    Callee::Value(_) => "Value".to_string(),
                    k => format!("{k:?}"),
                };
                out.push(format!("Call:{tag}:{callee}"));
            }
        }
        Rhs::Prim(Op::Closure(_), ..) => out.push("Lambda".into()),
        // A part the emitter cannot place is the emitter's own screen, not a gap.
        Rhs::Val(_) | Rhs::Read(_) | Rhs::Take(_) | Rhs::Prim(..) | Rhs::Make(..) => {}
    }
}

/// Builds the core of one instance against `world`, `program`'s analysis:
/// its plan and its function table. The first build records candidates and
/// takes nothing; where [`last_owner`] names any, a second build takes them.
pub fn build(program: &Program, world: &crate::World, inst: &Instance<'_>) -> Result<Body, Gap> {
    let own = &world.ownership;
    build_in(
        program,
        inst,
        own,
        &own.proto,
        &world.fns,
        &mut Default::default(),
    )
}

/// [`build`] with the caller's function table and name memo, and the table
/// `proto` it decides with: `own.proto`, or its [`Owned::as_written`].
pub(crate) fn build_in(
    program: &Program,
    inst: &Instance<'_>,
    own: &Ownership,
    proto: &Owned,
    fns: &Fns,
    names: &mut NameMemo,
) -> Result<Body, Gap> {
    build_from(program, own, proto, fns, names, &Source::Instance(inst))
}

/// The name of the one projection `f`, where its own is that of every type's.
pub(crate) fn projection_id(f: &Function) -> String {
    let module = f.module.as_deref().unwrap_or_default();
    format!("{}@{module}:{}:{}", f.name, f.line, f.col)
}

/// A projection of [`Lowered::places`] with its body, built.
pub(crate) type Projection<'l, 'a> = (&'l crate::PlaceBody<'a>, Result<Body, Gap>);

/// Builds each `impl` projection's body once, numbered in `fns`. A projection
/// is inlined at its site and no instance builds it, so the judgment reads
/// these bodies and [`augment`] types them.
pub(crate) fn build_places<'l, 'a>(
    program: &Program,
    lowered: &'l crate::Lowered<'a>,
    own: &Ownership,
    fns: &mut Fns,
) -> Vec<Projection<'l, 'a>> {
    let mut names = NameMemo::default();
    (lowered.places.iter())
        .map(|p| {
            let inst = Instance {
                func: p.func,
                func_id: p.id,
                type_args: Vec::new(),
                subst: Default::default(),
                facts: p.facts.clone(),
                releases: Vec::new(),
                calls: Vec::new(),
            };
            let mut body = build_in(program, &inst, own, &own.proto, fns, &mut names);
            if let Ok(b) = &mut body {
                fns.number(b);
            }
            (p, body)
        })
        .collect()
}

/// The place in reading order of each expression of `facts`, by id.
fn places_of(facts: &NodeTypes<'_>) -> NodeMap<usize> {
    let ids = facts.exprs.iter().map(|(e, _)| e.id());
    ids.zip(0..).collect()
}

/// What a body is built from. The setup of each kind is [`seeded`]'s match.
enum Source<'s, 'a> {
    /// A function instance.
    Instance(&'s Instance<'a>),
    /// The body of a `test` or a `bench`: a block with no parameters, typed
    /// as a function returning Unit.
    Block(&'s OutsideBody<'a>),
    /// The module-state initializer: every module-scope `let` is a store into
    /// its global, run once at `_start` into an empty place. Its name is
    /// empty, the name the checker records a lambda written in it under
    /// (`StoredLambda::defined_in`), so a call through that lambda's type is
    /// judged over this frame.
    Globals(&'s NodeTypes<'a>),
    /// One module-state initializer or `where` predicate, for the typed
    /// judgment alone: it places no row and is never emitted. A predicate has
    /// `binds` (its `value` or its record's fields) and sees no module state.
    /// `facts` holds every root's; a refusal belongs to the root it is in.
    Expr {
        facts: &'s NodeTypes<'a>,
        /// Where each of `facts.exprs` stands ([`places_of`]).
        at: &'s NodeMap<usize>,
        file: Option<vyrn_frontend::ast::Name>,
        binds: Option<&'s [(String, Type)]>,
        e: &'a Expr,
    },
}

/// Builds the body of `source`. The first build records candidates and takes
/// nothing; where [`last_owner`] names any, a second build takes them. A root
/// takes nothing, and the backend measures its frame, so only a function
/// instance or a block is seeded and measured here.
fn build_from<'a>(
    program: &'a Program,
    own: &'a Ownership,
    proto: &'a Owned,
    fns: &'a Fns,
    names: &mut NameMemo,
    source: &Source<'_, 'a>,
) -> Result<Body, Gap> {
    let none = NodeSet::default();
    let b1 = vyrn_frontend::prof::phase("placer: build: first");
    let first = seeded(program, own, proto, fns, names, source, &none)?;
    drop(b1);
    let fname = match source {
        Source::Instance(inst) => &inst.func.name,
        Source::Block(ob) => ob.name.split('@').next().unwrap_or_default(),
        Source::Globals(_) | Source::Expr { .. } => return Ok(first),
    };
    // Only a constant argument folds a type the checker never saw.
    let folded = match source {
        Source::Instance(i) if i.subst.values().any(|a| a.norm().is_some()) => {
            Some(crate::spell(first.spelled(fname), &i.type_args))
        }
        _ => None,
    };
    frame_holds(&first, proto.types(), fname, folded)?;
    let seed = last_owner(&first);
    if seed.is_empty() {
        return Ok(first);
    }
    let _b2 = vyrn_frontend::prof::phase("placer: build: seeded");
    seeded(program, own, proto, fns, names, source, &seed)
}

/// Refuses the first local of `body` whose type holds a constant its
/// parameter refuses, which only an instance that folded constants builds
/// (`folded` spells it), or whose own layout is
/// past [`vyrn_frontend::trap::FRAME_LIMIT`]: no frame of `fname` can hold
/// it. A parameter is its caller's storage, so the caller's local is refused.
/// The backend still refuses a frame whose locals pass the limit only
/// together, because it alone decides which slots share bytes.
fn frame_holds(
    body: &Body,
    types: &QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    fname: &str,
    folded: Option<String>,
) -> Result<(), Gap> {
    let max = vyrn_frontend::trap::FRAME_LIMIT;
    let locals = (body.names.iter().enumerate())
        .filter(|(i, _)| !body.params.iter().any(|p| p.index() == *i));
    for (_, n) in locals {
        let fault = |_: &String| vyrn_frontend::types::type_const_fault(&n.ty, types);
        if let (Some(r), Some(call)) = (folded.as_ref().and_then(fault), &folded) {
            let name = body.spelled(fname);
            return refuse(r, vec![rule!(AtInstance, call, name)], n.line);
        }
        if layout::frame_bound(&n.ty, types).is_some_and(|b| b <= u64::from(max)) {
            continue;
        }
        let bytes = match layout::shape_of(&n.ty, types).layout() {
            Ok(l) if l.size <= max => continue,
            Ok(l) => l.size.to_string(),
            Err(_) => format!("more than {}", u32::MAX),
        };
        let (name, ty) = (fname, &n.ty);
        return refuse(
            rule!(InlineTooLarge, name, bytes, ty, max),
            Vec::new(),
            n.line,
        );
    }
    Ok(())
}

/// Whether the program reads the pattern of `=~` as an island, which needs the
/// std root's `regex.syntax`.
fn islanded(program: &Program) -> bool {
    let regex = vyrn_frontend::gen::REGEX_ISLAND;
    program.islands.iter().any(|i| i.ty == regex)
}

/// The refusals the typed judgment states over the checker's answers at the
/// expressions of `facts`: a literal that does not fit, a shift by a constant out of
/// range, and at a node the checker typed `Err` whose operands it typed, the
/// rule the node breaks (an operator, a field, a construction, a variant, a
/// record literal, or a call's arity, type arguments and arguments).
/// `islanded` says whether the island check reads the pattern of `=~`.
fn judged(facts: &NodeTypes<'_>, own: &Ownership, sp: &Speech, islanded: bool) -> Vec<Said> {
    let decls = own.proto.types();
    let recorded = |e: &Expr| facts.types.get(&e.id()).filter(|t| **t != Type::Err);
    let resolved = |e: &Expr| recorded(e).map(|t| vyrn_frontend::types::resolve(t, decls));
    // Rules over a literal as written, whatever the checker typed it, so that
    // `vyrn check` refuses what the build would.
    let constant = |e: &Expr| -> Option<Rule> {
        use vyrn_frontend::checker::{int_literal_value, literal_value, misfit};
        let fault = |kind, v, e: &Expr| match resolved(e)? {
            Type::IntN { bits, signed } => misfit(kind, v, bits, signed),
            // Every size holds what 8 bits do.
            ty => misfit(kind, v, 8, ty.open_int()?).map(|_| rule!(LiteralOpenMisfit, kind, v, ty)),
        };
        match e {
            Expr::Int(n, _) => fault("integer", literal_value(*n), e),
            Expr::Unary {
                op: vyrn_frontend::ast::UnOp::Neg,
                expr,
                ..
            } if matches!(**expr, Expr::Int(_, _)) => fault("integer", int_literal_value(e)?, e),
            Expr::Byte(v, _) => fault("byte", i128::from(*v), e),
            Expr::Binary {
                op: BinOp::Match,
                rhs,
                ..
            } => Some(match &**rhs {
                // The island check states a row of the grammar, when the std root
                // holds the grammar.
                Expr::Str(pat, _) => match vyrn_frontend::regex::compile(pat).err()? {
                    vyrn_frontend::regex::Refusal::Grammar(_) if islanded => return None,
                    vyrn_frontend::regex::Refusal::NotRegular => return None,
                    err => {
                        let err = err.to_string();
                        rule!(InvalidRegex, pat, err)
                    }
                },
                _ => rule!(MatchNeedsPattern),
            }),
            // A literal operand takes a sized sibling's type
            // (`Checker::expr`'s `adapt_int_literal`), the left one first.
            Expr::Binary { lhs, rhs, .. } => {
                [(lhs, rhs), (rhs, lhs)].into_iter().find_map(|(l, o)| {
                    let v = int_literal_value(l).filter(|_| resolved(l) == Some(Type::Int))?;
                    fault("integer", v, o)
                })
            }
            Expr::ArrayLit { elems, .. } => {
                let limit = vyrn_frontend::trap::ARRAY_LIT_LIMIT;
                let len = elems.len();
                if len > limit {
                    return Some(rule!(ArrayLiteralTooLong, len, limit));
                }
                match resolved(e)?.as_inline() {
                    Some((Intrinsic::BoundedArray, _, n)) if len > n => {
                        Some(rule!(BoundedArrayOverflow, len, n))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    };
    let refusal = |e: &Expr| -> Option<Rule> {
        if let Expr::Binary {
            op: BinOp::Shl | BinOp::Shr,
            rhs,
            ..
        } = e
        {
            let bits = match resolved(e)? {
                Type::IntN { bits, .. } => i64::from(bits),
                _ => 64,
            };
            let Some(vyrn_frontend::consteval::ConstVal::Int(amt)) =
                vyrn_frontend::consteval::eval(rhs, &QuickMap::default())
            else {
                return None;
            };
            return (amt < 0 || amt >= bits).then(|| rule!(ShiftOutOfRange, amt, bits));
        }
        if let Some(s) = constant(e) {
            return Some(s);
        }
        if facts.types.get(&e.id()) != Some(&Type::Err) {
            return None;
        }
        match e {
            Expr::Unary { op, expr, .. } => {
                let ([t], []) = sp.say([&resolved(expr)?], []);
                let r = match op {
                    UnOp::Neg => rule!(NegNeedsNumber, t),
                    UnOp::Not => rule!(NotNeedsBool, t),
                    UnOp::BitNot => rule!(BitNotNeedsInteger, t),
                };
                Some(r)
            }
            Expr::Field { expr, field, .. } => Some(match resolved(expr)? {
                Type::Record(_) => {
                    let ty = sp.ty(recorded(expr)?).to_string();
                    rule!(NoField, ty, field)
                }
                ref t if t.is_string() && field == prelude::LENGTH => rule!(StringLength),
                Type::Enum(_) => {
                    let ty = sp.ty(recorded(expr)?).to_string();
                    rule!(FieldOnSum, field, ty)
                }
                other => {
                    let ([other], []) = sp.say([&other], []);
                    rule!(FieldOnNonRecord, field, other)
                }
            }),
            Expr::TryConstruct { name, args, .. } | Expr::Call { name, args, .. }
                if decls.contains_key(name) =>
            {
                let base = &decls[name].base;
                let tries = matches!(e, Expr::TryConstruct { .. });
                let union = !decls[name].members.is_empty();
                let ([], [name]) = sp.say([], [name]);
                if union {
                    return Some(rule!(UnionConstruct, name));
                }
                if tries && !base.is_scalar() {
                    return Some(rule!(TryConstructNotScalar, name));
                }
                let [arg] = &args[..] else {
                    let got = args.len();
                    return Some(match tries {
                        true => rule!(TryConstructArity, name, got),
                        false => rule!(ConstructArity, name, got),
                    });
                };
                let ([base, aty], []) = sp.say([base, recorded(arg)?], []);
                Some(rule!(ConstructFrom, name, base, aty))
            }
            // Fields in written order, so the refusal names the first one the
            // reader sees; a missing field only once every value typed.
            Expr::StructLit { name, fields, .. } if name == TUPLE => fields
                .iter()
                .try_for_each(|(_, v)| recorded(v).map(|_| ()))
                .and(None),
            Expr::StructLit { name, fields, .. } => {
                if !decls.contains_key(name) {
                    return Some(vyrn_frontend::sums::unknown_type(name));
                }
                let named = Type::Named(name.clone().into());
                let declared = vyrn_frontend::types::record_fields(&named, decls);
                let ([], [name]) = sp.say([], [name]);
                let Some(declared) = declared else {
                    return Some(rule!(NotRecordType, name));
                };
                for (k, (field, _)) in fields.iter().enumerate() {
                    if !declared.iter().any(|f| &f.name == field) {
                        return Some(rule!(RecordNoField, name, field));
                    }
                    if fields[..k].iter().any(|(g, _)| g == field) {
                        return Some(rule!(FieldSetTwice, field));
                    }
                }
                fields
                    .iter()
                    .try_for_each(|(_, v)| recorded(v).map(|_| ()))?;
                let f = declared
                    .iter()
                    .find(|f| fields.iter().all(|(g, _)| *g != f.name))?;
                Some(rule!(MissingField, field = f.name, name))
            }
            Expr::Call {
                args,
                type_args,
                form,
                ..
            } => {
                let d = call_decl(own, e.id())?;
                let ([], [shown]) = sp.say([], [&d.shown]);
                // Counts are of what the reader wrote after the dot (#577). A
                // callee with no parameters has no receiver slot.
                let dot = usize::from(form.has_receiver() && !d.params.is_empty());
                if d.params.len() != args.len() {
                    let (most, got) = (d.params.len() - dot, args.len() - dot);
                    let want = match d.defaults {
                        0 => most.to_string(),
                        n => format!("{} to {most}", most - n),
                    };
                    return Some(rule!(CallArity, shown, want, got));
                }
                // A type argument to a callee that declares none would look
                // honoured if accepted.
                if !type_args.is_empty() && d.type_params == 0 {
                    return Some(rule!(NoTypeParams, shown));
                }
                if type_args.len() > d.type_params {
                    let (want, got) = (d.type_params, type_args.len());
                    return Some(rule!(TypeArity, name = shown, want, got));
                }
                // The first argument its parameter does not take. A `fn`
                // parameter's is the checker's `check_fn_arg`.
                args.iter()
                    .zip(&d.params)
                    .enumerate()
                    .skip(usize::from(d.recv))
                    .find_map(|(i, (a, pty))| {
                        let aty = recorded(a)?;
                        let fits = matches!(pty, Type::Fn(..))
                            || vyrn_frontend::types::coercible(aty, pty, &sp.reads(decls));
                        (!fits).then(|| {
                            let shown = DeclName(&d.shown);
                            match i.checked_sub(dot) {
                                Some(k) => {
                                    rule!(FnValueArgType, name = shown, arg = k + 1, pty, aty)
                                }
                                None => rule!(ReceiverType, shown, pty, aty),
                            }
                        })
                    })
            }
            _ => None,
        }
    };
    facts
        .exprs
        .iter()
        .filter_map(|(e, line)| Some(Said::of(*line as usize, e, refusal(e)?)))
        .collect()
}

/// The calls in `facts` whose solved type argument fails `@Decodable`, the
/// bound of `fromJson`'s row. The checker holds a call to every bound a
/// protocol declares. A type argument that fails as written (`Array<T>`) is
/// named as written, so every instance gives one sentence.
fn unbound(facts: &NodeTypes<'_>, own: &Ownership, program: &Program, sp: &Speech) -> Vec<Said> {
    use vyrn_frontend::prelude::{signature, DECODABLE};
    let decls = own.proto.types();
    let fails = |t: &Type, bound: &str| {
        bound == DECODABLE && vyrn_frontend::codec::decodable(t, decls).is_err()
    };
    let sentence = |shown: &str, t: &Type| {
        if let Some(p) = vyrn_frontend::any::inside(t, decls) {
            return rule!(AnyUncoded, shown, p, ty = t.clone());
        }
        // The codec names the offender by its declaration where it has one.
        let off = match vyrn_frontend::codec::decodable(t, decls) {
            Err(off) => sp.name(&off),
            Ok(()) => sp.ty(t).to_string(),
        };
        rule!(NotCodable, shown, off)
    };
    facts
        .exprs
        .iter()
        .filter_map(|(e, _)| {
            let Expr::Call { name, .. } = e else {
                return None;
            };
            let intrinsic = program.intrinsics().iter().find(|f| f.name == *name);
            let bounds = &intrinsic.or_else(|| signature(name))?.type_bounds;
            if bounds.is_empty() {
                return None;
            }
            let written = node_solved(own, e.id()).unwrap_or_default();
            let shown = prelude::method_surface(name).trim_start_matches('@');
            let solved = facts.solved.get(&e.id())?;
            // A call no source spells, as `@str` of an interpolation hole, is refused at its
            // one argument, the value whose type fails.
            let subject = match e {
                Expr::Call { name, args, .. } if name.starts_with('@') && args.len() == 1 => {
                    &args[0]
                }
                e => e,
            };
            solved.iter().find_map(|(tp, t)| {
                let Bound::Type(t) = t else { return None };
                let w = (written.iter().find(|(p, _)| p == tp))
                    .and_then(|(_, w)| w.ty())
                    .unwrap_or(t);
                if [t, w]
                    .iter()
                    .any(|t| *vyrn_frontend::types::resolved(t, decls) == Type::Err)
                {
                    return None;
                }
                bounds.get(tp)?.iter().map(|b| &b.protocol).find_map(|b| {
                    let named = [w, t].into_iter().find(|t| fails(t, b))?;
                    Some(Said::of(e.line(), subject, sentence(shown, named)))
                })
            })
        })
        .collect()
}

/// The fields of a record type, by name and type, in declaration order;
/// `None` for any other type.
fn fields_of(t: &Type, decls: &QuickMap<String, TypeDecl>) -> Option<Vec<(String, Type)>> {
    let fs = vyrn_frontend::types::record_fields(t, decls)?;
    Some(fs.iter().map(|f| (f.name.clone(), f.ty.clone())).collect())
}

/// Whether a record of type `from` reaches a slot of record type `to` only by
/// [`Builder::fit`]'s rebuild: `from` has more fields. The checker admits
/// `to`'s fields as a subset of `from`'s, and two records of one field set
/// share a layout, so a field count tells the two apart. Width applies at
/// the top of a value only, so no field of either needs a rebuild. A record
/// with a rule is one its literal checked, so any other record is rebuilt as
/// that literal.
fn wider(from: &Type, to: &Type, decls: &QuickMap<String, TypeDecl>) -> bool {
    use vyrn_frontend::types::record_fields;
    if from == to {
        return false;
    }
    match (record_fields(from, decls), record_fields(to, decls)) {
        (Some(ff), Some(tf)) => {
            ff.len() != tf.len() || vyrn_frontend::validate::required(from, to, decls).is_some()
        }
        _ => false,
    }
}

/// How a function value misses the `fn` type of its slot, a call's parameter
/// or a stored slot; each words it for its slot.
enum Misfit {
    /// The value takes this many parameters, and the slot passes that many.
    Arity(usize, usize),
    /// The value's parameter, and what the slot passes it.
    Param(Type, Type),
    /// What the value returns, and what the slot returns.
    Returns(Type, Type),
}

/// The first way a value misses `slot`: its arity, then each of `params`
/// (`None` where the slot types them, as it does a lambda's), then `ret`
/// (`None` where the slot does not ask). A slot that returns `Unit` or a type
/// parameter takes any return. A lambda's body is the top of the value it
/// returns; a function's own types sit inside its `fn` type, so a record
/// there matches only an interchangeable one.
fn misfit(
    arity: usize,
    params: Option<&[Type]>,
    ret: Option<&Type>,
    slot: &Type,
    decls: &dyn vyrn_frontend::types::Decls,
) -> Option<Misfit> {
    use vyrn_frontend::types::{coercible, interchangeable, resolve};
    let Type::Fn(ptys, sret) = resolve(slot, decls) else {
        return None;
    };
    if arity != ptys.len() {
        return Some(Misfit::Arity(arity, ptys.len()));
    }
    let mut both = params.into_iter().flatten().zip(&ptys);
    if let Some((a, b)) = both.find(|(a, b)| !interchangeable(b, a, decls)) {
        return Some(Misfit::Param(a.clone(), b.clone()));
    }
    let got = ret.filter(|_| {
        !matches!(
            *sret,
            Type::Unit | Type::Param(_) | Type::App(Head::Param(_), _)
        )
    })?;
    let fits = match params {
        None => coercible(got, &sret, decls),
        Some(_) => interchangeable(got, &sret, decls),
    };
    (!fits).then(|| Misfit::Returns(got.clone(), *sret))
}

/// The refusal of a call to `name` whose `fn` argument does not fit its
/// parameter. `target` is the function it calls: for one through an impl, `xs.map(f)`, the
/// member the checker chose. `solved` is the instance as far as the checker solved it; for
/// a body as written it names its own type parameters. `bound` answers
/// whether a name is a binding, which a function of that name does not
/// shadow.
#[allow(clippy::too_many_arguments)]
fn fn_slot(
    program: &Program,
    fns: &Fns,
    (name, target): (&str, &str),
    args: &[Expr],
    line: usize,
    solved: &[(String, Bound)],
    types: &NodeMap<Type>,
    decls: &QuickMap<String, TypeDecl>,
    bound: &dyn Fn(&str) -> bool,
    sp: &Speech,
) -> Option<Said> {
    use vyrn_frontend::types::{resolve, substitute};
    let recorded = |e: &Expr| types.get(&e.id()).filter(|t| **t != Type::Err);
    let (_, f) = fns.declared(program, target)?;
    let ([], [callee]) = sp.say([], [prelude::method_surface(name).trim_start_matches('@')]);
    let subst: QuickMap<String, Bound> = solved.iter().cloned().collect();
    let mut slots = f.params.iter().zip(args).enumerate();
    slots.find_map(|(i, (p, arg))| {
        let slot = substitute(&p.ty, &subst);
        let Type::Fn(ptys, _) = &slot else {
            return None;
        };
        let n = i + 1;
        let want = ptys.len();
        // A value of `fn` type, named `subject` in the arity sentence and
        // `owner` in the parameter one.
        let value = |subject: &str, owner: &str, vptys: &[Type]| {
            let r = match misfit(vptys.len(), Some(vptys), None, &slot, &sp.reads(decls))? {
                Misfit::Arity(got, _) => rule!(ValueArity, subject, got, callee, n, want),
                Misfit::Param(a, b) => {
                    let ([a, b], []) = sp.say([&a, &b], []);
                    rule!(ValueParam, owner, a, callee, b)
                }
                Misfit::Returns(..) => return None,
            };
            Some(r)
        };
        let says = match arg {
            Expr::Lambda {
                params,
                body,
                line: at,
                col,
                ..
            } => {
                let got = match body {
                    LambdaBody::Expr(e) => recorded(e),
                    LambdaBody::Block(_) => None,
                };
                let says = match misfit(params.len(), None, got, &slot, &sp.reads(decls))? {
                    Misfit::Arity(got, _) => {
                        match vyrn_frontend::types::takes_parts(params, ptys, &sp.reads(decls)) {
                            Some((ty, names)) => {
                                let ([ty], []) = sp.say([ty], []);
                                rule!(LambdaTuple, got, ty, names)
                            }
                            None => rule!(LambdaArgArity, got, callee, n, want),
                        }
                    }
                    Misfit::Returns(t, r) => {
                        let ([t, r], []) = sp.say([&t, &r], []);
                        rule!(LambdaReturns, t, callee, r)
                    }
                    Misfit::Param(..) => return None,
                };
                return Some(Said::at(*at, *col, says));
            }
            Expr::Var { name: vn, .. } if bound(vn) => match recorded(arg)
                .map(|t| resolve(t, decls))
            {
                Some(Type::Fn(vptys, _)) => value(&format!("`{vn}`"), &format!("`{vn}`"), &vptys),
                _ => None,
            },
            Expr::Var { name: vn, .. } => {
                let (_, g) = fns.declared(program, vn)?;
                if !g.type_params.is_empty() {
                    return Some(Said::of(line, arg, rule!(GenericFnArg, vn)));
                }
                let vptys: Vec<Type> = g.params.iter().map(|p| p.ty.clone()).collect();
                let ([], [vn]) = sp.say([], [vn]);
                match misfit(vptys.len(), Some(&vptys), None, &slot, &sp.reads(decls))? {
                    Misfit::Arity(got, _) => Some(rule!(FnArity, vn, got, callee, n, want)),
                    Misfit::Param(a, b) => {
                        let ([a, b], []) = sp.say([&a, &b], []);
                        let owner = format!("`{vn}`");
                        Some(rule!(ValueParam, owner, a, callee, b))
                    }
                    Misfit::Returns(..) => None,
                }
            }
            other => {
                let aty = recorded(other)?;
                match resolve(aty, decls) {
                    Type::Fn(vptys, _) => value("this", "this function value", &vptys),
                    _ => {
                        let at = match other.line() {
                            0 => line,
                            l => l,
                        };
                        let ([aty], []) = sp.say([aty], []);
                        return Some(Said::of(at, other, rule!(NotFnArg, callee, n, aty)));
                    }
                }
            }
        };
        says.map(|says| Said::of(line, arg, says))
    })
}

/// The refusal of a value stored in a slot of `fn` type `exp` that it does
/// not fit: a lambda whose body returns `lambda`, or the function `f`. The
/// checker refuses a lambda's parameter count itself.
fn stored_slot(
    lambda: Option<&Type>,
    f: Option<&Function>,
    exp: &Type,
    decls: &QuickMap<String, TypeDecl>,
    sp: &Speech,
) -> Option<Rule> {
    let says = match (lambda, f) {
        (Some(got), _) => {
            let Type::Fn(ptys, _) = vyrn_frontend::types::resolve(exp, decls) else {
                return None;
            };
            match misfit(ptys.len(), None, Some(got), exp, &sp.reads(decls))? {
                Misfit::Returns(t, r) => {
                    let ([t, exp, r], []) = sp.say([&t, exp, &r], []);
                    rule!(LambdaReturnsSlot, t, exp, r)
                }
                Misfit::Arity(..) | Misfit::Param(..) => return None,
            }
        }
        (None, Some(f)) => {
            let vptys: Vec<Type> = f.params.iter().map(|p| p.ty.clone()).collect();
            match misfit(
                vptys.len(),
                Some(&vptys),
                Some(&f.ret),
                exp,
                &sp.reads(decls),
            )? {
                Misfit::Arity(got, want) => {
                    let ([exp], [name]) = sp.say([exp], [&f.name]);
                    rule!(FnAritySlot, name, got, exp, want)
                }
                Misfit::Param(a, b) => {
                    let ([exp, a, b], [name]) = sp.say([exp, &a, &b], [&f.name]);
                    let owner = format!("`{name}`");
                    rule!(ValueParam, owner, a, callee = exp, b)
                }
                Misfit::Returns(t, r) => {
                    let ([exp, t, r], [name]) = sp.say([exp, &t, &r], [&f.name]);
                    rule!(FnReturnsSlot, name, t, exp, r)
                }
            }
        }
        (None, None) => return None,
    };
    Some(says)
}

fn seeded<'a>(
    program: &'a Program,
    own: &'a Ownership,
    proto: &'a Owned,
    fns: &'a Fns,
    names: &mut NameMemo,
    source: &Source<'_, 'a>,
    seed: &NodeSet,
) -> Result<Body, Gap> {
    let mut b = Builder::new(program, own, proto, fns, names, source, seed);
    let mut out = Vec::new();
    match source {
        Source::Instance(inst) => {
            let f: &Function = inst.func;
            // A parameter's type is the instance's, not the declaration's:
            // `map<Int64, Int64>`'s `f` is `fn(Int64) -> Int64`, the shape
            // stored sources are keyed by. Every other type comes substituted
            // in the rows.
            let subst: QuickMap<String, Bound> = inst.subst.clone().into_iter().collect();
            b.frame.ret = Some(vyrn_frontend::types::substitute(&f.ret, &subst));
            // A declared release (`impl Owned for T { fn release(consume self) }`)
            // owns what `self` holds, under the type `T` stands for: the end of
            // the body releases the parts it left, and not `self` again. An
            // intrinsic type stands for itself, and its release frees it.
            let is_release = b.proto.is_release_fn(&f.name);
            for p in &f.params {
                let mut pty = vyrn_frontend::types::substitute(&p.ty, &subst);
                // A `modify` parameter the body empties with a `consume` is the
                // body's own until the exit, where the kernel asks for a value
                // in it ([`crate::kernel`]).
                let kept = p.capability == Capability::Consume;
                let emptied = p.capability == Capability::Modify && empties(f, &p.name);
                let mut owned = (kept || emptied) && b.owns(&pty);
                if is_release {
                    let held = vyrn_frontend::types::resolved(&pty, b.proto.types()).into_owned();
                    owned &= b.proto.declares_release(&held).is_none() && held != pty;
                    pty = held;
                    owned &= b.owns(&pty);
                }
                let n = b.name(&p.name, pty, owned, f.line);
                if is_release {
                    b.body.released = Some(n);
                    b.body.names[n.index()].borrow = false;
                }
                // A `read` or `modify` parameter is never taken; the
                // kernel needs the capability to word the refusal. A linear
                // one is a borrow whatever its heap: the caller keeps the
                // obligation, so a take of a heapless stream is refused too.
                if !owned && b.body.names[n.index()].linear.is_some() {
                    b.body.names[n.index()].borrow = true;
                }
                b.body.names[n.index()].borrow_kind = param_borrow(p.capability, &p.name, false);
                b.body.names[n.index()].mutable = p.capability == Capability::Modify;
                b.body.names[n.index()].most = p.most();
                b.body.names[n.index()].binder = Spelled::binder(p.line, p.col, &p.name);
                b.enter(p.name.to_string(), n);
                b.keyed(n, p.id());
                b.body.params.push(n);
            }
            // A const parameter an instance leaves open is an `Int64` the
            // caller does not pass: a parameter after the written ones, so a
            // generic body is judged over every constant.
            // A refined kind's clause holds of the constant.
            let mut assumed = Vec::new();
            for tp in
                (f.type_params.iter()).filter(|tp| !matches!(tp.kind, Kind::Type | Kind::Ctor))
            {
                if !b.consts.contains_key(&tp.name) {
                    let ty = match (&tp.kind, &tp.refined) {
                        (Kind::Bool, _) => Type::Bool,
                        (Kind::Enum, Some(e)) => Type::Named(e.clone().into()),
                        _ => Type::Int,
                    };
                    let n = b.name(&tp.name, ty, false, f.line);
                    b.enter(tp.name.clone(), n);
                    b.body.params.push(n);
                    let types = b.proto.types();
                    let pred = (tp.refined.as_ref()).and_then(|r| types.get(r)?.predicate.as_ref());
                    let atoms = pred.and_then(|e| {
                        vyrn_frontend::core::check::value_atoms(e, types, &program.orders).ok()
                    });
                    let at = |k: usize| (k == 0).then_some(Val::Name(n));
                    assumed.extend(atoms.iter().flatten().filter_map(|a| a.with(&at)));
                }
            }
            // Every call row checks a clause, so it holds at entry as a promise
            // of its parameter. A clause the checker refused states nothing.
            use vyrn_frontend::core::check as fc;
            let params = &b.body.params;
            let param = |k: usize| params.get(k).map(|n| Val::Name(*n));
            let (types, orders) = (b.proto.types(), &program.orders);
            let clauses = || f.params.iter().filter_map(|p| p.clause.as_ref());
            let mut atoms = (fc::clauses(f, types, orders)
                .unwrap_or_default()
                .into_iter())
            .peekable();
            let facts = match orders.is_empty() || clauses().next().is_none() {
                true => Vec::new(),
                false => fc::requirements(f, types, orders).unwrap_or_default(),
            };
            let opaque = match clauses().any(|e| fc::opaque_in(e, orders)) {
                true => fc::opaques(f, types, orders).unwrap_or_default(),
                false => Vec::new(),
            };
            // A constant no name holds, `N / 8`, is a number in each instance, and those
            // are judged: the open body goes without the comparison.
            let open = |c: &str| b.lookup(c);
            let mut promises = Vec::new();
            for (k, p) in f.params.iter().enumerate() {
                let atoms: Vec<_> = match atoms.next_if(|(j, _)| *j == k) {
                    Some((_, atoms)) => (atoms.into_iter())
                        .filter_map(|a| a.with(&param))
                        .filter_map(|mut a| {
                            a.instance(&subst);
                            a.opened(&open).then_some(a)
                        })
                        .collect(),
                    None => Vec::new(),
                };
                let facts: Vec<_> = (facts.iter().filter(|r| r.param == k))
                    .map(|r| r.fact.clone())
                    .collect();
                let opaque: Vec<_> = (opaque.iter().filter(|(j, _)| *j == Some(k)))
                    .filter_map(|(_, s)| {
                        Some(fc::Stated {
                            atom: s.atom.with(&param)?,
                            ..s.clone()
                        })
                    })
                    .collect();
                if atoms.is_empty() && facts.is_empty() && opaque.is_empty() {
                    continue;
                }
                let says = vyrn_frontend::trap::clause(b.body.spelled(&f.name), &p.name).into();
                let promise = Promise {
                    line: p.line,
                    atoms,
                    facts,
                    opaque,
                    says,
                };
                promises.push((params[k], promise));
            }
            // A record whose rule no build checks holds it wherever a body
            // receives one: each literal proved it.
            assumed.extend((params.iter()).flat_map(|n| {
                let ty = &b.body.names[n.index()].ty;
                let d = match ty {
                    Type::Named(t) => b.proto.types().get(t.as_str()).filter(|d| d.proved),
                    _ => None,
                };
                let atoms = d.and_then(|d| {
                    vyrn_frontend::core::check::record_atoms(d, b.proto.types(), &program.orders)
                        .ok()
                });
                let at = |_: usize| Some(Val::Name(*n));
                atoms.into_iter().flatten().filter_map(move |a| a.with(&at))
            }));
            b.body.assumes = assumed;
            b.body.promises = promises;
            // A clause the checker refused states nothing, and neither does
            // one whose bound the instance's types do not meet. Only a
            // function with a clause spells its name, which costs an
            // allocation.
            b.body.unmet = match f.clause_bounds.is_empty() {
                true => None,
                false => vyrn_frontend::proved::unmet(program, f, &|tp| inst.subst.get(tp)),
            };
            let stated = f.ret_clause.is_some() && b.body.unmet.is_none();
            if stated {
                let func = b.body.spelled(&f.name).to_string();
                b.body.ensures = vyrn_frontend::core::check::Ensures::of(
                    f,
                    b.proto.types(),
                    &program.orders,
                    &func,
                )
                .unwrap_or(None);
                if let Some(e) = &mut b.body.ensures {
                    e.instance(&subst);
                }
                let mut post = quantified(program, b.proto.types(), f);
                b.instance(&mut post);
                b.body.post = post;
                b.body.bounded = !b.body.post.is_empty();
            }
            b.olds(&mut out);
            // The placer serves every given body its stored row.
            let body = f
                .body
                .written()
                .unwrap_or_else(|| panic!("`{}` is given and built", f.name));
            rebound(body, &mut b.frame.rebound);
            b.block(body, &mut out)?;
            cut(&mut out);
            b.body.stmts = out;
            if stated {
                let decls = b.proto.types();
                let implied = vyrn_frontend::core::check::implications(f, decls, &program.orders);
                b.body.implied = implied.unwrap_or_default();
                // A proof states each opaque atom of the result clause as
                // the implication from nothing.
                if !f.proof.is_empty() {
                    let opaque = vyrn_frontend::core::check::opaques(f, decls, &program.orders);
                    // A fact clause of the result is a predicate call as
                    // any other to the prover.
                    let facts = vyrn_frontend::core::check::guarantees(f, decls, &program.orders);
                    let facts =
                        (facts.unwrap_or_default().into_iter()).map(|g| (None, g.0.stated(0)));
                    let plain = (opaque.unwrap_or_default().into_iter())
                        .chain(facts)
                        .filter(|(k, _)| k.is_none())
                        .map(|(_, s)| vyrn_frontend::core::check::Implied {
                            when: Vec::new(),
                            says: s.says.clone(),
                            then: vec![s],
                        });
                    b.body.implied.extend(plain);
                }
                let atoms = b.body.implied.iter_mut();
                let atoms = atoms.flat_map(|i| i.when.iter_mut().chain(&mut i.then));
                solve_atoms(program, atoms, &|n| match n.index().checked_sub(1) {
                    None => Some(f.ret.clone()),
                    Some(k) => Some(f.params.get(k % f.params.len().max(1))?.ty.clone()),
                });
                let atoms = b.body.implied.iter_mut();
                let atoms = atoms.flat_map(|i| i.when.iter_mut().chain(&mut i.then));
                atoms.for_each(|a| a.instance(&subst));
            }
            if !f.proof.is_empty() || b.body.bounded {
                let decls = b.proto.types();
                let opaque = vyrn_frontend::core::check::opaques(f, decls, &program.orders);
                let facts = vyrn_frontend::core::check::requirements(f, decls, &program.orders);
                let facts = (facts.unwrap_or_default().into_iter()).map(|r| r.fact.stated(r.param));
                b.body.needs = (opaque.unwrap_or_default().into_iter())
                    .filter_map(|(k, s)| k.map(|_| s))
                    .chain(facts)
                    .collect();
                b.body.needs.iter_mut().for_each(|a| a.instance(&subst));
            }
            b.body.laws = laws(program, b.proto.types(), &b.body);
            if !f.proof.is_empty() {
                b.body.requires = requires(program, b.proto.types(), &b.body);
            }
            let law_implied = b.body.laws.iter().flat_map(|l| &l.implied);
            let implied: Vec<_> = b.body.implied.iter().chain(law_implied).cloned().collect();
            let invariants: Vec<_> = (rows(&b.body.stmts))
                .filter_map(|(s, _)| match s {
                    St::Loop {
                        invariant: Some(inv),
                        ..
                    } => Some(inv.opaque.clone()),
                    _ => None,
                })
                .flatten()
                .collect();
            let required = b.body.requires.iter().flat_map(|(_, ss)| ss);
            let needs: Vec<_> = (b.body.needs.iter().chain(&invariants).chain(required))
                .cloned()
                .collect();
            b.body.implied_fns = implied_fns(program, &implied, &needs);
            b.body.claims = crate::claims::of(program, &b.body.implied_fns);
            b.body.called = called_posts(program, b.proto.types(), &b.body);
            if !f.proof.is_empty() || b.body.bounded || program.proved.contains(&b.body.file) {
                b.body.ensured = ensured(program, b.proto.types(), &b.body);
            }
            let before = program.orders.name(vyrn_frontend::order::Known::Before);
            b.body.before = before.map(str::to_string);
            let name = b.body.spelled(&f.name).to_string();
            falls_through(&mut b.body, &f.ret, |owes| {
                let rule = rule!(FunctionFallsThrough, name, owes);
                Said::at(f.line, f.col, rule)
            });
        }
        Source::Block(ob) => {
            b.frame.ret = Some(Type::Unit);
            rebound(ob.block, &mut b.frame.rebound);
            b.block(ob.block, &mut out)?;
            cut(&mut out);
            b.body.stmts = out;
        }
        Source::Globals(_) => {
            for g in program.globals.iter().filter(|g| g.held.is_none()) {
                let v = b.val_at(&g.init, g.ty.as_ref(), g.line, &mut out)?;
                out.push(St::Store {
                    place: Place::Global(g.name.clone()),
                    value: v,
                    old: Old::Nothing,
                    line: g.line,
                    col: 0,
                    site: Site::None,
                    releases: false,
                    holes: Vec::new(),
                });
            }
            cut(&mut out);
            b.body.stmts = out;
        }
        Source::Expr { binds, e, .. } => {
            b.closed = binds.is_some();
            for (name, ty) in binds.unwrap_or_default() {
                let n = b.name(name, ty.clone(), false, e.line());
                b.enter(name.clone(), n);
                b.body.params.push(n);
            }
            // A gap under a refusal the builder states is that refusal, as in
            // [`Builder::stmt_list`].
            if let Err(g) = b.val(e, &mut out) {
                if b.body.refused.is_empty() && b.body.mistyped.is_empty() {
                    return Err(g);
                }
            }
            b.body.stmts = out;
        }
    }
    Ok(b.body)
}

/// The module-state initializers as a body ([`Source::Globals`]), against
/// `world` as [`build`] is.
pub fn build_module_state<'a>(
    program: &'a Program,
    world: &'a crate::World,
    facts: &NodeTypes<'a>,
) -> Result<Body, Gap> {
    module_state_in(program, &world.ownership, &world.fns, facts)
}

/// [`build_module_state`] with the caller's function table.
pub(crate) fn module_state_in<'a>(
    program: &'a Program,
    own: &'a Ownership,
    fns: &'a Fns,
    facts: &NodeTypes<'a>,
) -> Result<Body, Gap> {
    build_from(
        program,
        own,
        &own.proto,
        fns,
        &mut NameMemo::default(),
        &Source::Globals(facts),
    )
}

/// The body of a `test` or a `bench` ([`Source::Block`]), against `world`
/// as [`build`] is.
pub fn build_outside<'a>(
    program: &'a Program,
    world: &'a crate::World,
    ob: &OutsideBody<'a>,
) -> Result<Body, Gap> {
    outside_in(
        program,
        &world.ownership,
        &world.fns,
        &mut NameMemo::default(),
        ob,
    )
}

/// [`build_outside`] with the caller's function table and name memo.
pub(crate) fn outside_in<'a>(
    program: &'a Program,
    own: &'a Ownership,
    fns: &'a Fns,
    names: &mut NameMemo,
    ob: &OutsideBody<'a>,
) -> Result<Body, Gap> {
    build_from(program, own, &own.proto, fns, names, &Source::Block(ob))
}

/// A `for` whose every element leaves through the loop variable
/// ([`Body::loop_buffers`]): the container, its length, and the counter,
/// which steps past an element as the turn binds it.
#[derive(Clone)]
struct Unreached {
    it: Name,
    n: Name,
    i: Name,
    elem: Type,
    line: usize,
    /// For a must-use element, the loop variable and the container as the
    /// reader wrote them, which a refusal of the unreached elements names.
    words: Option<(String, String)>,
}

/// Whether `e` reads `root` or a place inside it.
fn reads_of(e: &Expr, root: &str) -> bool {
    match e {
        Expr::Var { name, .. } => name == root,
        Expr::Field { expr, .. } => reads_of(expr, root),
        _ => false,
    }
}

/// How an operator calls an impl member ([`Builder::operator_impl`]).
struct Operated {
    callee: String,
    solved: Vec<(String, Bound)>,
    ret: Type,
    /// Whether the member takes the right operand first.
    swap: bool,
    /// Whether the operator answers the member's negation.
    negate: bool,
}

/// `Int64` arithmetic over the fields of `self` ([`Builder::plain`]).
enum Plain {
    Int(i64),
    /// The fields from `self` to a scalar or to a sequence's length.
    Field(Vec<String>),
    Bin(BinOp, Box<[Plain; 2]>),
    /// The condition, then the value of each side.
    If(Box<[Plain; 3]>),
}

impl Plain {
    /// The most parts a member read in place has. A call is about as large.
    const MOST: usize = 12;
}

struct Builder<'a> {
    program: &'a Program,
    own: &'a Ownership,
    /// The function table a frame reads its row from ([`Body::id`]). A
    /// worker only reads it.
    fns: &'a Fns,
    proto: &'a Owned,
    names: &'a mut NameMemo,
    /// The bounds of the function's type parameters; `None` for a body that
    /// is no function.
    bounds: Option<&'a vyrn_frontend::ast::Bounds>,
    types: &'a NodeMap<Type>,
    /// The producer type of every typed expression, before the destination's
    /// coercion (see [`Rhs`]); `types` holds what the value must end up as.
    produced: &'a NodeMap<Type>,
    solved: &'a NodeMap<Vec<(String, Bound)>>,
    placed: QuickMap<(Exit, NodeId), Vec<&'a Release>>,
    /// The instance's const parameters, by name, each read as its constant.
    consts: QuickMap<String, Bound>,
    /// The instance's solution, by parameter name: `T.unit()` calls the impl
    /// member of the type or constructor it fixes `T` to.
    statics: Option<&'a BTreeMap<String, Bound>>,
    body: Body,
    frame: Frame<'a>,
    temps: u32,
    /// The constructs this build may take their named scrutinee at, as
    /// [`last_owner`] decided over the previous build. Empty on the first.
    seed: &'a NodeSet,
    /// A `where` predicate's body: it sees its binds and no module state.
    closed: bool,
    /// Whether the body's types are the checker's: every body but an instance
    /// that binds a type parameter to another type, whose slots hold the
    /// substituted types and whose values hold the checker's. A slot rule that
    /// compares the two ([`Body::mistyped`]) is judged only where they agree.
    written: bool,
}

/// An operand that reads a place at the row that uses it, which stands after
/// every later operand's rows ([`Builder::in_order`]).
#[derive(Clone, Copy)]
struct Operand<'a> {
    /// Which of the lists handed to [`Builder::in_order`] holds it, and where.
    slot: (usize, usize),
    /// How many rows stood before the next operand's.
    at: usize,
    e: &'a Expr,
    /// Whether the use takes the value rather than reads it.
    takes: bool,
}

/// What an operand list holds: a value, or an argument.
trait Holds {
    /// The value it reads.
    fn val(&mut self) -> Option<&mut Val>;
    /// The place it passes.
    fn place(&mut self) -> Option<&mut Place>;
}

impl Holds for Val {
    fn val(&mut self) -> Option<&mut Val> {
        Some(self)
    }
    fn place(&mut self) -> Option<&mut Place> {
        None
    }
}

impl Holds for (Arg, Capability) {
    fn val(&mut self) -> Option<&mut Val> {
        match &mut self.0 {
            Arg::Val(v) => Some(v),
            Arg::Place(_) => None,
        }
    }
    fn place(&mut self) -> Option<&mut Place> {
        match &mut self.0 {
            Arg::Place(p) => Some(p),
            Arg::Val(_) => None,
        }
    }
}

/// The state of the body a [`Builder`] is building: its scopes, loops,
/// pending temporaries and names. A lambda's body is built in a frame of its
/// own, which [`Builder::lambda_frame`] swaps in whole and swaps back.
#[derive(Default)]
struct Frame<'a> {
    /// The arm the call being built takes of each place an `if` picks, by the
    /// `if` ([`Builder::branches`]).
    picked: NodeMap<&'a Expr>,
    /// The `s + a + b` being built that its statement stores back into `s`
    /// ([`appends_to`]).
    appends: Option<NodeId>,
    /// The names the body stores into whole ([`rebound`]).
    rebound: vyrn_frontend::hash::QuickSet<String>,
    scope: Vec<(String, Name)>,
    /// The statement being built ([`NameInfo::stmt`]).
    stmt: NodeId,
    /// The plan keys a release by the node that owns the value: a `Stmt::Let`,
    /// a parameter, or the construct that owns a temporary.
    by_binding: NodeMap<Name>,
    /// An unnamed receiver minted for a field or element read, with the node
    /// that produced it, so the read can release it when the plan says the
    /// frame owns it.
    pending_receiver: Option<(Name, NodeId, bool)>,
    /// The receiver the statement being built puts back ([`put_back`]).
    puts_back: Option<NodeId>,
    /// Whether the store being built is an arm of a place an `if` picks.
    in_arm: bool,
    /// The place of [`Frame::puts_back`] where such an arm knows it: reading
    /// the receiver again would pick again.
    back_at: Option<Place>,
    /// How many non-lending calls and operators enclose the expression being
    /// built. The compiled backends drain argument temporaries at each, so a
    /// receiver borrowed under one can be freed there.
    drain: u32,
    /// The scrutinee expression being built, which is read and not taken.
    scrutinee: Option<NodeId>,
    /// Temporaries the expression being built has read and must release once
    /// it is bound (`read_val`, `call`, `rhs`, `bind`).
    after: Vec<Name>,
    /// What `rhs` left for the binding that follows it.
    after_of_rhs: Vec<Name>,
    /// The owning temporaries evaluated for a consumer that has not run yet,
    /// which a `?` in a later operand releases on its failure exit
    /// ([`Builder::leave_try`]). An `rhs` and a join arm truncate it to its
    /// length at entry, and so does a statement: one of an inlined projection
    /// runs inside an expression. A lambda frame starts it empty.
    held: Vec<Name>,
    /// The check `rhs` owes a record literal of a validated type, with its
    /// line: [`Builder::bind`] states it after the literal's row.
    owed: Option<(String, usize)>,
    /// The streams the enclosing `for` loops walk, innermost last. A `return`
    /// or a `?` inside closes all of them (the direct backend's cursor
    /// stack); the loop's end closes its own.
    stream_loops: Vec<Name>,
    /// One entry per enclosing loop, innermost last: the `for` whose elements
    /// no turn reached yet, or `None`. A `return`, a `?` and a `break` release
    /// them ([`Builder::release_unreached`]).
    walks: Vec<Option<Unreached>>,
    /// One entry per enclosing loop: the name count when its body opened. A
    /// name below the innermost entry is bound outside the loop, so handing
    /// it out of a join arm frees it once per turn ([`Builder::alias_out`]).
    loop_marks: Vec<usize>,
    /// The name count when a turn of the innermost `parallel` loop around the statement being
    /// built began, and whether the program waits for the turns of one around it.
    at_once: Option<(usize, bool)>,
    /// What gives the totals of an `await parallel` to their places, once the call after the loop
    /// has waited for its turns.
    landing: Vec<St>,
    /// The record names whose groups an enclosing statement list holds open
    /// across the statement being built. A nested list leaves their check to
    /// the list that holds them ([`Builder::stmt_list`]).
    held_groups: Vec<Name>,
    /// A join's result, and the name an arm handed out of it from outside the
    /// enclosing loop. [`Builder::loop_alias`] refuses where something owns
    /// the result and releases it once per turn.
    loop_aliased: QuickMap<Name, (String, Option<Spelled>)>,
    /// Whether the value being lowered is a rebind's. The slot is released by
    /// its final value, so the temporary the value passes through owns
    /// nothing and the back edge repeats no release (`std/html.vyrn`'s
    /// `attrKey`).
    rebinding: bool,
    /// The `match` or `if` lowered next is a statement: nothing takes its
    /// value, so each arm is a statement too ([`Builder::discard`]).
    unused: bool,
    /// Whether the argument position being lowered may keep what it is
    /// handed: `Some(false)` where it provably only borrows, `Some(true)`
    /// where it may store it, `None` outside an argument. Only the lambda
    /// arms read it.
    call_keeps: Option<bool>,
    /// [`NameInfo::closure_reads`] for the lambda [`Builder::rhs`] has just
    /// built, waiting for the name [`Builder::bind`] gives it.
    pending_closure: Option<Vec<Name>>,
    /// Whether the row [`Builder::rhs`] has just built is a copy the reader
    /// did not write ([`Builder::copy_rhs`]), waiting for the name
    /// [`Builder::bind`] gives it.
    pending_copy: bool,
    /// The slots [`Builder::lends_owned`] bound that no row of the builder
    /// releases yet.
    kept: Vec<Name>,
    /// The operands lowered so far of the expressions being built that a later
    /// operand could write ([`Builder::operand`]), innermost last.
    operands: Vec<Operand<'a>>,
    /// The receivers of the projections being inlined, innermost last. A
    /// projection declares `read self`, so no construct of its body is its
    /// receiver's last owner ([`Builder::takes_scrutinee`]).
    reading: Vec<Name>,
    /// How many names there were where the innermost open region with an `else` began. The
    /// `else` reads each of them, so no `match` in the region is its last owner.
    outside: usize,
    /// How many `region`s enclose the statement. An arena buffer cannot
    /// grow, so an append inside one is the `concat` call.
    region: u32,
    /// The frame's declared result, which a `?` on an `Option` fails with
    /// `None` of. `None` for module state, an outside block and an untyped
    /// lambda.
    ret: Option<Type>,
}

impl<'a> Builder<'a> {
    /// A builder for the body of `source`. The row is an instance's own
    /// ([`Fns::instance_id`]), not the first row under its name: a projection
    /// can share a function's name. The type parameters' bounds in scope are
    /// an instance's, `None` for a body that is no instance.
    fn new(
        program: &'a Program,
        own: &'a Ownership,
        proto: &'a Owned,
        fns: &'a Fns,
        names: &'a mut NameMemo,
        source: &Source<'a, 'a>,
        seed: &'a NodeSet,
    ) -> Self {
        let all = match source {
            Source::Instance(inst) => &inst.facts,
            Source::Block(ob) => &ob.facts,
            Source::Globals(facts) | Source::Expr { facts, .. } => *facts,
        };
        let filtered;
        let (facts, file) = match source {
            Source::Instance(inst) => (&inst.facts, inst.func.module.clone()),
            Source::Block(ob) => (&ob.facts, None),
            Source::Globals(facts) => (*facts, None),
            Source::Expr {
                facts, at, file, e, ..
            } => {
                let mut mine = Vec::new();
                vyrn_frontend::ast::node_ids(e, &mut mine);
                // A root at a time: a program has as many as it has rules.
                fn of<T: Clone>(mine: &NodeSet, all: &NodeMap<T>) -> NodeMap<T> {
                    let rows = mine.iter().filter_map(|n| Some((*n, all.get(n)?.clone())));
                    rows.collect()
                }
                let mine: NodeSet = mine.into_iter().collect();
                let mut read: Vec<usize> = mine.iter().filter_map(|n| at.get(n)).copied().collect();
                read.sort_unstable();
                filtered = NodeTypes {
                    exprs: read.into_iter().map(|i| facts.exprs[i]).collect(),
                    types: of(&mine, &facts.types),
                    produced: of(&mine, &facts.produced),
                    solved: of(&mine, &facts.solved),
                };
                (&filtered, file.clone())
            }
        };
        let (rows, bounds, id, name, export) = match source {
            Source::Instance(inst) => (
                Some(inst.func_id),
                Some(&inst.func.type_bounds),
                fns.instance_id(inst),
                inst.spelling().into_owned(),
                inst.func.is_export_extern,
            ),
            Source::Block(ob) => (Some(ob.id), None, fns.id(&ob.name), ob.name.clone(), false),
            Source::Globals(_) | Source::Expr { .. } => {
                (None, None, fns.id(""), String::new(), false)
            }
        };
        // The plan's own rows, not the instance's copy: the copy predates the
        // rows [`augment`] places. The copy adds only the substituted type a
        // `Deep` walks, and nothing below reads a kind.
        let mut placed: QuickMap<(Exit, NodeId), Vec<&Release>> = QuickMap::default();
        for r in rows
            .and_then(|id| own.releases.get(&id))
            .into_iter()
            .flatten()
        {
            placed.entry((r.exit, r.site)).or_default().push(r);
        }
        let sp = program.spellings.speech(file.as_deref());
        let (refused, mistyped) = (
            unbound(facts, own, program, &sp),
            judged(facts, own, &sp, islanded(program)),
        );
        let consts = match source {
            Source::Instance(inst) => (inst.subst.iter())
                // A shared constant stays open: the body binds it.
                .filter(|(_, a)| match a {
                    Bound::Type(_) | Bound::Ctor(_) => false,
                    Bound::Const(n) => n.constant().is_some(),
                    Bound::Bool(_) | Bound::Variant(..) => true,
                })
                .map(|(p, a)| (p.clone(), a.clone()))
                .collect(),
            _ => QuickMap::default(),
        };
        let statics = match source {
            Source::Instance(inst) => Some(&inst.subst),
            _ => None,
        };
        Builder {
            program,
            own,
            fns,
            proto,
            names,
            bounds,
            types: &all.types,
            produced: &all.produced,
            solved: &all.solved,
            placed,
            consts,
            statics,
            body: Body {
                id,
                name,
                spellings: program.spellings.clone(),
                file,
                export,
                names: Vec::new(),
                params: Vec::new(),
                assumes: Vec::new(),
                released: None,
                ensures: None,
                unmet: None,
                olds: Vec::new(),
                post: Vec::new(),
                bounded: false,
                called: Vec::new(),
                ensured: Vec::new(),
                implied: Vec::new(),
                needs: Vec::new(),
                requires: Vec::new(),
                laws: Vec::new(),
                heads: Vec::new(),
                implied_fns: Vec::new(),
                starts: Vec::new(),
                claims: Vec::new(),
                before: None,
                promises: Vec::new(),
                stmts: Vec::new(),
                lambdas: Vec::new(),
                bounds: Vec::new(),
                indexed: Vec::new(),
                cands: Vec::new(),
                loop_buffers: Vec::new(),
                unbound_drops: Vec::new(),
                refused,
                mistyped,
                ends: QuickMap::default(),
                consumes: QuickMap::default(),
                consumed: QuickMap::default(),
            },
            frame: Frame::default(),
            temps: 0,
            seed,
            closed: false,
            written: match source {
                Source::Instance(inst) => std::iter::zip(&inst.func.type_params, &inst.type_args)
                    .all(|(tp, a)| tp.bound() == *a),
                _ => true,
            },
        }
    }

    fn owns(&self, ty: &Type) -> bool {
        self.proto.owns_heap(ty) || self.proto.must_use(ty) || self.proto.release_kind(ty).is_some()
    }

    /// Whether the value a name holds is the name's to release at a store: a
    /// name that releases it at the end of the frame, or a `modify` parameter,
    /// whose slot the caller keeps but whose old value the store replaces.
    fn slot_owns(&self, n: Name) -> bool {
        let info = &self.body.names[n.index()];
        info.releases || (info.is_modify_param() && self.owns(&info.ty))
    }

    fn name(&mut self, source: impl Into<String>, ty: Type, releases: bool, line: usize) -> Name {
        let (heap, linear, runs, copies) = self.proto.name_facts(&ty, self.names);
        self.body.names.push(NameInfo {
            releases,
            heap,
            borrow: heap && !releases,
            stmt: self.frame.stmt,
            linear,
            runs,
            copies,
            ..NameInfo::plain(source.into(), ty, line)
        });
        Name((self.body.names.len() - 1) as u32)
    }

    /// The path a reader wrote for a place read, as the checker quotes it
    /// (`p.name`, `xs[i]`), with a renamed global as its module wrote it.
    /// `None` where the expression names no place.
    fn reader_path(&self, e: &Expr) -> Option<String> {
        let (root, path) = vyrn_frontend::ast::place_path(e)
            .or_else(|| vyrn_frontend::project::element_path(e, &self.own.place_names))
            .or_else(|| self.stepped_path(e))?;
        // `path` starts with `root`.
        Some(format!("{}{}", self.written(&root), &path[root.len()..]))
    }

    /// [`vyrn_frontend::ast::place_path`] of a call of `Iterate`'s `nth`
    /// that reads its element in place.
    fn stepped_path(&self, e: &Expr) -> Option<(String, String)> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let [recv, _] = self.stepped(name, args)?;
        let (root, path) = vyrn_frontend::ast::place_path(recv)
            .or_else(|| vyrn_frontend::project::element_path(recv, &self.own.place_names))?;
        Some((root, format!("{path}.{name}(..)")))
    }

    /// The variable `name` as the reader wrote it: a binding as itself, module
    /// state as its module wrote it.
    fn written<'n>(&'n self, name: &'n str) -> &'n str {
        match self.lookup(name) {
            Some(_) => name,
            None => self.body.spelled(name),
        }
    }

    /// `orderBefore<O>(a, b)` as rows: a Bool that `a`'s first key unequal
    /// to `b`'s decides, by the key's primitive `<` in its direction, and
    /// that is false where every key ties.
    fn before(
        &mut self,
        order: &vyrn_frontend::order::Order,
        args: &'a [Expr],
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let [a, b] = args else {
            return gap("an order comparison of other than two values", line);
        };
        let (mut x, at) = (self.val(a, out)?, out.len());
        let y = self.val(b, out)?;
        let (slot, takes) = ((0, 0), false);
        self.settle(
            &mut x,
            Operand {
                slot,
                at,
                e: a,
                takes,
            },
            out,
        );
        let (Val::Name(a), Val::Name(b)) = (x, y) else {
            return gap("an order comparison of a literal", line);
        };
        let r = self.temp(Type::Bool, line);
        let store = |v: bool| St::Store {
            place: Place::Name(r),
            value: Val::Lit(Lit::Bool(v)),
            old: Old::Nothing,
            line,
            col: 0,
            site: Site::None,
            releases: false,
            holes: Vec::new(),
        };
        let decls = self.proto.types();
        let keys: Vec<(Option<String>, bool, Type)> = (order.keys().iter())
            .map(|k| {
                let ty = order
                    .key_type(k, decls)
                    .expect("`order::name` checked each key");
                (k.field().map(str::to_string), k.desc, ty)
            })
            .collect();
        let mut rows = vec![store(false)];
        for (field, desc, ty) in keys.into_iter().rev() {
            let mut key = |of: Name, rows: &mut Vec<St>| match &field {
                None => of,
                Some(f) => {
                    let n = self.name("@borrow", ty.clone(), false, line);
                    let place = Place::Field(Box::new(Place::Name(of)), f.clone());
                    rows.push(St::Let(n, Rhs::Read(place)));
                    n
                }
            };
            let mut here = Vec::new();
            let (x, y) = (key(a, &mut here), key(b, &mut here));
            let (lo, hi) = if desc { (y, x) } else { (x, y) };
            let mut lt = |l: Name, h: Name, rows: &mut Vec<St>| {
                let c = self.temp(Type::Bool, line);
                let cmp = vec![Val::Name(l), Val::Name(h)];
                rows.push(St::Let(
                    c,
                    Rhs::Prim(Op::Bin(BinOp::Lt), cmp, Some(Type::Bool)),
                ));
                Val::Name(c)
            };
            let before = lt(lo, hi, &mut here);
            let mut els = Vec::new();
            let after = lt(hi, lo, &mut els);
            els.push(St::If {
                cond: after,
                then: vec![store(false)],
                els: rows,
                site: NodeId::NONE,
            });
            here.push(St::If {
                cond: before,
                then: vec![store(true)],
                els,
                site: NodeId::NONE,
            });
            rows = here;
        }
        out.extend(rows);
        Ok(Rhs::Val(Val::Name(r)))
    }

    /// The `@borrow` a read of a place binds, carrying the path the reader
    /// wrote ([`NameInfo::path`]).
    fn borrow_name(&mut self, e: &'a Expr, ty: Type, line: usize) -> Name {
        let n = self.borrow_temp(ty, line);
        self.body.names[n.index()].path = self.reader_path(e);
        self.spell_take(e, n);
        n
    }

    /// A name for a borrow of a part somebody else owns.
    fn borrow_temp(&mut self, ty: Type, line: usize) -> Name {
        self.name("@borrow", ty, false, line)
    }

    /// The snapshot of the keys of the map `m` whose key and value types are
    /// `(k, v)`, the array `m.keys()` hands back, bound to a temporary.
    fn keys_of(&mut self, m: Val, (k, v): (Type, Type), line: usize, out: &mut Vec<St>) -> Name {
        let ity = Type::array(k.clone());
        let snapshot = self.temp(ity.clone(), line);
        out.push(St::Let(
            snapshot,
            Rhs::Call {
                callee: "@keys".into(),
                args: vec![(Arg::Val(m), Capability::Read)],
                write_back: false,
                kind: Callee::Builtin,
                ret: Some(ity),
                solved: vec![
                    ("K".to_string(), Bound::Type(k)),
                    ("V".to_string(), Bound::Type(v)),
                ],
                targets: Vec::new(),
                awaits: None,
            },
        ));
        snapshot
    }

    /// Records where `e`, taken as `n`, ends in the reader's text
    /// ([`Body::ends`]): a name, a field or an element, in the root module's own source.
    fn spell_take(&mut self, e: &Expr, n: Name) {
        if self.frame.stmt == NodeId::NONE || !self.body.names[n.index()].heap {
            return;
        }
        if let Some(at) = self.spelled(e) {
            self.body.ends.entry((self.frame.stmt, n)).or_insert(at);
        }
    }

    /// Where the reader spelled `e`, a name, a field or an element, in the
    /// root module's own source.
    fn spelled(&self, e: &Expr) -> Option<Spelled> {
        let (end, root) = match e {
            Expr::Var { name, id, .. } => (id.col() + name.chars().count(), id),
            Expr::Field { field, id, .. } => (id.col() + field.chars().count(), id),
            // An element is spelled at its `]`.
            Expr::Call { name, id, .. } if name == "@at" => (id.col() + 1, id),
            _ => return None,
        };
        let spelled =
            root.col() > 0 && root.0.unit() < NodeId::EXPANDED && self.body.file.is_none();
        let mut first = e;
        loop {
            first = match first {
                Expr::Field { expr, .. } => expr,
                Expr::Call { name, args, .. } if name == "@at" && !args.is_empty() => &args[0],
                _ => break,
            };
        }
        let col = match first {
            Expr::Var { line, id, .. } if *line == e.line() => id.col(),
            _ => 0,
        };
        spelled.then(|| Spelled {
            line: e.line(),
            col,
            end,
        })
    }

    /// The edits that replace `consume PLACE` by `PLACE.copy()` where the
    /// reader wrote it on one line of the root module's own source: delete the
    /// keyword at column `kw` of `kw_line`, copy past the place. Empty where the text does
    /// not place the take.
    fn uncopy(&self, place: &Expr, (kw_line, kw): (usize, usize)) -> Vec<Fix> {
        let mut root = place;
        while let Expr::Field { expr, .. } = root {
            root = expr;
        }
        match (self.spelled(place), root) {
            (Some(Spelled { line, end, .. }), Expr::Var { line: l, id, .. })
                if kw > 0 && *l == line && line == kw_line =>
            {
                vec![
                    Fix::Unconsume {
                        line,
                        col: kw,
                        len: id.col().saturating_sub(kw),
                    },
                    Fix::Copy { line, col: end },
                ]
            }
            _ => Vec::new(),
        }
    }

    /// Records the edits that replace `consume n`, the keyword at `kw`, by
    /// `n.copy()` ([`Body::consumes`], under the empty path).
    fn uncopy_name(&mut self, place: &Expr, n: Name, kw: (usize, usize)) {
        let fixes = self.uncopy(place, kw);
        let key = (self.frame.stmt, n, String::new());
        self.body.consumes.entry(key).or_insert(fixes);
        if let Some(at) = self
            .spelled(place)
            .filter(|_| self.frame.stmt != NodeId::NONE)
        {
            self.body.consumed.entry((self.frame.stmt, n)).or_insert(at);
        }
    }

    /// [`Builder::keyed`] for a `let` the reader wrote.
    fn keyed_let(&mut self, n: Name, s: &Stmt) {
        self.keyed(n, s.id());
        let info = &mut self.body.names[n.index()];
        info.bound_by_let = true;
        (info.mutable, info.annotation, info.binder) = match s {
            Stmt::Let {
                name,
                mutable,
                ty,
                line,
                col,
                ..
            } => (
                *mutable,
                ty.as_ref().filter(|t| **t != info.ty).cloned(),
                Spelled::binder(*line, *col, name),
            ),
            _ => (false, None, None),
        };
    }

    /// Records the plan's key for a name, and the name for the key.
    fn keyed(&mut self, n: Name, binding: NodeId) {
        assert_ne!(binding, NodeId::NONE, "a binding keyed by no node");
        self.body.names[n.index()].binding = Some(binding);
        self.frame.by_binding.insert(binding, n);
    }

    /// Refuses binding, by a `let` or an argument temporary, a join whose arm
    /// handed out a name bound outside the enclosing loop: the binding
    /// releases it every turn ([`Builder::alias_out`]).
    fn loop_alias(&self, rhs: &Rhs, line: usize) -> Result<(), Gap> {
        let Rhs::Val(Val::Name(m)) = rhs else {
            return Ok(());
        };
        let Some((a, end)) = self.frame.loop_aliased.get(m) else {
            return Ok(());
        };
        let fixes = end.map(Spelled::copy).into_iter().collect();
        refuse(rule!(HandedOutOfLoopArm, a), Vec::new(), line).map_err(|g| Gap {
            rule: g.rule.map(|d| Box::new(d.with_fixes(fixes))),
            ..g
        })
    }

    /// Whether a `let` binds a value this frame owns, read off the lowered
    /// `Rhs`. Where the type owns heap or carries an obligation, the frame
    /// still does not own:
    ///
    ///   - a static value (a literal, a nullary constructor) in an immutable
    ///     binding; a `mut` slot is released by its final value, so
    ///     `let mut acc: String = ""` owns;
    ///   - a read of a place, or a second name for a borrow.
    ///
    /// A rebind states the same rule at the store (`Stmt::Assign`).
    fn owned_binding(&self, rhs: &Rhs, ty: &Type, static_value: bool, mutable: bool) -> bool {
        if !self.owns(ty) {
            return false;
        }
        if static_value && !mutable {
            return false;
        }
        match rhs {
            Rhs::Read(_) => false,
            Rhs::Val(Val::Name(m)) => !self.body.names[m.index()].borrow,
            _ => true,
        }
    }

    /// Whether the `let` `s` of type `ty` is a copy (#501): a `let mut` the
    /// body stores into whole, bound to a borrow of a type that owns heap.
    /// The binding owns its value, so its stores and exit release on every
    /// path, where a borrow would release the owner's value or nothing. A
    /// type with `impl Copy` keeps the borrow.
    fn copies(&self, s: &Stmt, ty: &Type) -> bool {
        let Stmt::Let {
            name,
            value,
            mutable,
            ..
        } = s
        else {
            return false;
        };
        let borrow = match value {
            Expr::Var { name: m, .. } => self
                .lookup(m)
                .is_some_and(|m| self.body.names[m.index()].borrow),
            e => (is_place_read(e) && !self.forces(e)) || self.lends(e),
        };
        *mutable
            && borrow
            && self.frame.rebound.contains(name)
            && self.owns(ty)
            && (self.program.impls)
                .method(
                    Role::Copy.name(),
                    ty,
                    Role::Copy.member(0),
                    self.proto.types(),
                )
                .is_none()
    }

    /// Why a `let` binds a value this frame does not own. It asks
    /// [`Builder::owned_binding`]'s facts in the report's order: what the
    /// type releases first, then who owns the storage.
    fn report_reason(
        &self,
        rhs: &Rhs,
        ty: &Type,
        static_value: bool,
        mutable: bool,
        lends: bool,
    ) -> Option<NotOwned> {
        // A must-use type reaching a `let` is discharged on every path, so
        // "nothing reclaims it" is the wrong sentence about one.
        if self.proto.release_kind(ty).is_none() {
            return Some(match self.proto.linear_kind(ty) {
                Some(l) => NotOwned::MustUse(l),
                None => NotOwned::NoRelease {
                    heap: self.proto.owns_heap(ty),
                },
            });
        }
        // A `mut` slot is released by its final value.
        if static_value && !mutable {
            return Some(NotOwned::Static);
        }
        if lends {
            return Some(NotOwned::Borrow("a view into its argument".into()));
        }
        match rhs {
            Rhs::Read(_) => Some(NotOwned::Borrow("read out of a place that owns it".into())),
            Rhs::Val(Val::Name(m)) if self.body.names[m.index()].borrow => {
                Some(NotOwned::Borrow("a borrow of somebody else's value".into()))
            }
            _ => None,
        }
    }

    /// Whether a call's result points into one of its arguments, so the name
    /// bound to it is a borrow: a lending prelude row (`at`, `bytes`), a
    /// projection an `impl` declares, or `Iterate`'s `nth` of a built-in type
    /// ([`Self::stepped`]).
    fn lends(&self, e: &Expr) -> bool {
        match e {
            Expr::Call { name, args, .. } => {
                if let Some([recv, _]) = self.stepped(name, args) {
                    // An unnamed receiver hands back a copy.
                    return (is_place_read(recv) && !self.forces(recv)) || self.lends(recv);
                }
                !self.by_dot(name, args, e)
                    && (self.lends_name(name) && !self.copies_a_part(e)
                        || self.hands_back_a_borrow(name, args))
            }
            _ => false,
        }
    }

    /// Whether a call whose result is its argument (`blackBox`,
    /// `movecheck::hands_back`) hands back a borrow: it does when the
    /// argument is a place read or a lending call. An owned temporary is
    /// taken instead, and the result owns it. Either way one release stands
    /// for the value.
    fn hands_back_a_borrow(&self, name: &str, args: &[Expr]) -> bool {
        vyrn_frontend::movecheck::hands_back(name)
            && args
                .first()
                .is_some_and(|a| is_place_read(a) || self.lends(a))
    }

    /// Whether a call by this name lends: `a[i]` and its seeded element row, a
    /// lending prelude row, a projection no function shadows. A call that
    /// hands its argument back depends on the argument ([`Self::lends`]).
    fn lends_name(&self, name: &str) -> bool {
        name == vyrn_frontend::project::AT
            || name == vyrn_frontend::project::ELEM
            || prelude::lends(name)
            || self.own.place_names.contains(name)
    }

    /// The member `name` of the protocol that `recv`'s bound names, where
    /// `recv` is a bounded type parameter of the body as written. The checker
    /// dispatched the call through that bound, not through the first
    /// protocol that declares `name`.
    fn protocol_member(
        &self,
        name: &str,
        recv: &Expr,
        via: Option<&str>,
    ) -> Option<(MethodId, &'a MethodSig)> {
        let (Type::Param(t) | Type::App(Head::Param(t), _)) = node_ty(self.own, recv.id())? else {
            return None;
        };
        self.bounded_member(name, &t, via)
    }

    /// The member `name` of a bound of the type or constructor parameter
    /// `t`, or of a protocol a bound requires, only of `via` where the call names it.
    fn bounded_member(
        &self,
        name: &str,
        t: &str,
        via: Option<&str>,
    ) -> Option<(MethodId, &'a MethodSig)> {
        let bound = self.bounds?.get(t)?;
        let of = |held: &dyn Fn(&str, &str) -> bool| {
            let named =
                |p: &str| via.is_none_or(|v| v == p) && bound.iter().any(|b| held(&b.protocol, p));
            self.program.every_protocol(named).find_map(|(i, p)| {
                let j =
                    (named(&p.name)).then(|| p.methods.iter().position(|m| m.name == name))??;
                let id = MethodId {
                    protocol: i,
                    member: j as u32,
                };
                Some((id, &p.methods[j]))
            })
        };
        of(&|b, p| b == p).or_else(|| of(&|b, p| prelude::grants(&self.program.protocols, b, p)))
    }

    /// The projection `name` that `recv`'s type declares. Another type's
    /// projection of that name is no callee here: `at(c, path, 1, 1)` on a
    /// `Code` is the `at` builtin while `std/json` declares an `at`.
    fn placed(&self, name: &str, recv: Option<&Expr>) -> Option<&'a Function> {
        // No projection of the name: no type key to build.
        self.projection(name)?;
        let rty = self.ty_of(recv?).ok()?;
        (self.program.impls.place(&rty, name, self.proto.types())).map(|(_, f)| f)
    }

    /// Whether `e` reads a place its owner keeps: one named in full, or one that a
    /// projection yields, as `m.parts().a`.
    fn yields_a_place(&self, e: &Expr) -> bool {
        is_place_read(e)
            || match e {
                Expr::Field { expr, .. } => self.yields_a_place(expr),
                Expr::Call { name, args, .. } => self.placed(name, args.first()).is_some(),
                _ => false,
            }
    }

    fn projection(&self, name: &str) -> Option<&'a Function> {
        self.program
            .impls
            .iter()
            .flat_map(|i| i.places.iter())
            .find(|p| p.name == name)
    }

    /// A projection's body, stated as rows at the access site. A
    /// projection is inlined where it is called, so its rows belong to the
    /// site. The tree is [`vyrn_frontend::project::site`]'s, the one the
    /// checker typed, so each row lands on the node an emitter asks about.
    ///
    /// Answers the yielded place, so `s[h].next` walks what `at` yields after
    /// its prologue. `None` leaves the site as it was, where:
    ///
    /// - no compile scope is open: outside one the expansion leaks its tree,
    ///   which the LSP would pay per keystroke;
    /// - no projection answers for the receiver's type;
    /// - the projection is optional, which
    ///   [`Builder::optional_if_let`] states;
    /// - the receiver has no recorded type.
    fn inlined(
        &mut self,
        method: &str,
        recv: &'a Expr,
        args: &'a [Expr],
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Option<Place>, Gap> {
        if !self.program.expansions.is_shared() {
            return Ok(None);
        }
        let Ok(rty) = self.ty_of(recv) else {
            return Ok(None);
        };
        // By the receiver's type: two `impl`s may declare a projection of one
        // name.
        let p = match self.program.expansions.site(
            &self.program.impls,
            self.proto.types(),
            Some(&rty),
            method,
            recv,
            args,
            line,
        ) {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(None),
            Err(e) => return gap_d("a projection this site cannot inline", &e, line),
        };
        self.prologue(&p.prologue, line, out)?;
        // The yield is a borrow of the receiver (`-> read T`), so read it
        // through `Builder::place`: `Builder::rhs`'s field arm would take a
        // heap field out of the receiver. `check_places` refuses a yield that
        // is no place, so reaching this gap is a defect in that rule.
        if !is_place_read(&p.place) {
            return gap_d("a projection whose yield is not a place", method, line);
        }
        self.place(&p.place, out).map(Some)
    }

    /// Runs what stands before the place a projection yields at the site on `line`. A refusal
    /// names the site, not the line of the projection's own module.
    fn prologue(
        &mut self,
        stmts: impl IntoIterator<Item = &'a Stmt>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let first = self.body.names.len();
        for s in stmts {
            self.stmt(s, out)?;
        }
        for n in &mut self.body.names[first..] {
            n.line = line;
        }
        Ok(())
    }

    /// Notes `a[i]` of a type `of` with its own `at`, where [`Builder::inlined`] expands none.
    fn indexes(&mut self, of: &Type, recv: &Expr, line: usize) {
        if self.program.expansions.is_shared() {
            return;
        }
        if let Some((_, f)) = self.program.impls.place(of, "at", self.proto.types()) {
            let col = recv.col();
            self.body.indexed.push(((line, col), projection_id(f)));
        }
    }

    /// `if let Some(x) = s.tryAt(h)` over an optional projection,
    /// stated at the site. The body splits into four parts at a miss test
    /// ([`vyrn_frontend::project::optional_inline`]) and no `Option` exists on
    /// either path, so the site is a two-way branch on the miss test with the
    /// source's `else` on the true edge, not a switch.
    ///
    /// Answers whether this site is one, under [`Builder::inlined`]'s
    /// conditions.
    fn optional_if_let(
        &mut self,
        e: &'a Expr,
        sid: NodeId,
        out: &mut Vec<St>,
    ) -> Result<bool, Gap> {
        let Some((pattern, scrutinee, then_block, else_block)) = e.as_if_let() else {
            return Ok(false);
        };
        if !self.program.expansions.is_shared() {
            return Ok(false);
        }
        let line = e.line();
        let Expr::Call { name, args, .. } = scrutinee else {
            return Ok(false);
        };
        let Some(recv) = args.first() else {
            return Ok(false);
        };
        let Ok(rty) = self.ty_of(recv) else {
            return Ok(false);
        };
        let Some((_, f)) = self.program.impls.place(&rty, name, self.proto.types()) else {
            return Ok(false);
        };
        if !vyrn_frontend::project::is_optional(f) {
            return Ok(false);
        }
        let p = match self.program.expansions.optional_site(
            &self.program.impls,
            self.proto.types(),
            Some(&rty),
            name,
            recv,
            &args[1..],
            line,
        ) {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(false),
            Err(e) => return gap_d("an optional projection this site cannot inline", &e, line),
        };
        let held = match recv {
            Expr::Var { name, .. } => self.lookup(name),
            _ => None,
        };
        if let Some(n) = held {
            self.frame.reading.push(n);
        }
        let r = self.optional_body(p, pattern, then_block, else_block, sid, name, line, out);
        if held.is_some() {
            self.frame.reading.pop();
        }
        r
    }

    /// [`Builder::optional_if_let`]'s four parts, once the site is one.
    #[allow(clippy::too_many_arguments)]
    fn optional_body(
        &mut self,
        p: &'a vyrn_frontend::project::OptionalProjection,
        pattern: &Pattern,
        then_block: &'a Block,
        else_block: &'a Block,
        sid: NodeId,
        name: &str,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<bool, Gap> {
        self.prologue(&p.prologue, line, out)?;
        let cond = self.read_val(&p.miss, out)?;
        // The true edge is the miss: the source's `else`, the branch's edge 0.
        let mut miss = Vec::new();
        self.block(else_block, &mut miss)?;
        self.edge_drops(sid, 0, &mut miss)?;
        let mut hit = Vec::new();
        let mark = self.frame.scope.len();
        for s in &p.hit {
            self.stmt(s, &mut hit)?;
        }
        // The binder borrows the yielded place (`-> read Option<T>`); read it
        // through [`Builder::place`] for [`Builder::inlined`]'s reason.
        if let Pattern::Variant(_, binds, _) = pattern {
            if let Some(bind) = binds.first() {
                if !is_place_read(&p.place) {
                    return gap_d("a projection whose yield is not a place", name, line);
                }
                let ty = self.ty_of(&p.place)?.into_owned();
                let place = self.place(&p.place, &mut hit)?;
                let n = self.name(bind.name.as_str(), ty, false, line);
                hit.push(St::Let(n, Rhs::Read(place)));
                self.enter(bind.name.clone(), n);
            }
        }
        self.block(then_block, &mut hit)?;
        self.edge_drops(sid, 1, &mut hit)?;
        self.frame.scope.truncate(mark);
        out.push(St::If {
            cond,
            then: miss,
            els: hit,
            site: sid,
        });
        Ok(true)
    }

    /// Makes the join `res` of an `if` or a `match` a borrow when an arm
    /// yields one (`if c { parts[0] } else { "Bool" }`). The construct's rows
    /// are `out` from `at`, and `outer` is the name count before its arms were
    /// lowered. Where another arm owns its value, the frame keeps that value
    /// for `res` to read ([`Builder::lends_owned`]), so the kernel refuses a
    /// take of the join as it refuses one of the borrow.
    fn join_borrows(
        &mut self,
        res: Name,
        yields: &[Val],
        (at, outer): (usize, usize),
        key: NodeId,
        out: &mut Vec<St>,
    ) {
        self.lifts_kept(at, out);
        if !yields.iter().any(|v| self.borrows(v)) {
            return;
        }
        let owned = |v: &Val| matches!(v, Val::Name(n) if self.body.names[n.index()].releases);
        if yields.iter().any(owned) && self.joins_payloads(yields, key.made()) {
            return;
        }
        let whole = |v: &Val| matches!(v, Val::Name(n) if self.joins_whole(*n));
        if yields.iter().any(whole) {
            self.lends_owned(res, outer, key, at, out);
        }
        self.body.names[res.index()].releases = false;
        self.body.names[res.index()].borrow = true;
        // The first build gives a join of one switch's payloads on as it gives a
        // payload ([`Builder::bind`] names the join), since the second owns each that the switch may take.
        if self.seed.is_empty() {
            let mut lent = (yields.iter()).filter_map(|v| match v {
                Val::Name(n) if self.borrows(v) => Some(self.body.names[n.index()].lent),
                _ => None,
            });
            let one = lent.next().flatten();
            let one = one.filter(|l| lent.all(|m| m == Some(*l)));
            self.body.names[res.index()].lent = one;
        }
        // A refusal of the join names the first value it may hold.
        let first = yields.iter().find_map(|v| match v {
            Val::Name(n) if self.borrows(v) => Some(*n),
            _ => None,
        });
        self.named_as(res, first);
    }

    /// Moves each value that a join inside an arm of the construct `out[at]` keeps
    /// out of the arm, because its slot is the frame's: the arms join with it.
    fn lifts_kept(&mut self, at: usize, out: &mut Vec<St>) {
        if !self.frame.kept.is_empty() {
            let mut kept = Vec::new();
            for s in &mut out[at..] {
                lift_kept(s, &self.frame.kept, &mut kept);
            }
            out.splice(at..at, kept);
        }
    }

    /// Releases the values [`Builder::lends_owned`] kept for the rows of `out`
    /// from `at`, where `v`, what the rows made, owns no heap and so reads
    /// out of none of them.
    fn ends_kept(&mut self, v: &Val, at: usize, out: &mut Vec<St>) {
        let heap = matches!(v, Val::Name(n) if self.body.names[n.index()].heap);
        if self.frame.kept.is_empty() || heap {
            return;
        }
        let done: Vec<Name> = (out[at..].iter())
            .filter_map(|s| match s {
                St::Let(n, _) if self.frame.kept.contains(n) => Some(*n),
                _ => None,
            })
            .collect();
        self.frame.kept.retain(|n| !done.contains(n));
        out.extend(done.iter().map(|n| St::Drop(*n, Site::None, 0, None)));
    }

    /// Whether each borrow in `yields` is a payload the frame may hand on, so the
    /// join may own it: its scrutinee is the frame's, or a payload of one that is.
    /// Each switch on the way is a [`Cand::Join`] of `key`, which [`last_owner`]
    /// answers where one may not.
    fn joins_payloads(&mut self, yields: &[Val], key: NodeId) -> bool {
        if self.seed.contains(&key) {
            return false;
        }
        let mark = self.body.cands.len();
        for v in yields {
            let Val::Name(mut n) = *v else { continue };
            if !self.body.names[n.index()].borrow {
                continue;
            }
            while self.body.names[n.index()].borrow {
                let Some((site, on)) = self.body.names[n.index()].lent else {
                    self.body.cands.truncate(mark);
                    return false;
                };
                self.body.cands.push((key, on, Cand::Join(site)));
                n = on;
            }
            if !self.body.names[n.index()].releases {
                self.body.cands.truncate(mark);
                return false;
            }
        }
        true
    }

    /// Whether an arm's value `n` reads out of no place, so a join that borrows
    /// needs a read of it: an owned value, or a borrow the frame was handed whole.
    fn joins_whole(&self, n: Name) -> bool {
        let i = &self.body.names[n.index()];
        let handed = matches!(i.borrow_kind, Some(BorrowKind::Capture));
        i.releases || i.borrow && (handed || self.body.params.contains(&n))
    }

    /// Makes each arm's store of a whole value ([`Builder::joins_whole`]) into
    /// the join `res` a store of a borrow of it. A name bound before the
    /// construct lends itself, and so does one the frame borrows. A value
    /// an arm made moves into an `Option` bound before the construct, which is
    /// `None` on every other path and which the frame releases with its block.
    fn lends_owned(&mut self, res: Name, outer: usize, key: NodeId, at: usize, out: &mut Vec<St>) {
        let ty = self.body.names[res.index()].ty.clone();
        let keeps = Type::option(ty.clone());
        let sum = vyrn_frontend::sums::option();
        let [(empty, _), (full, _)] = sum.variants;
        let mut kept = None;
        let mut rows = out.split_off(at);
        let mut each = |v: Name, line: usize| -> Option<Vec<St>> {
            if !self.joins_whole(v) {
                return None;
            }
            let read = self.name("@v", ty.clone(), false, line);
            if v.index() < outer || self.body.names[v.index()].borrow {
                return Some(vec![
                    St::Let(read, Rhs::Read(Place::Name(v))),
                    stored_in(res, Val::Name(read), line),
                ]);
            }
            let slot = *kept.get_or_insert_with(|| {
                let n = self.name("@kept", keeps.clone(), true, line);
                self.keyed(n, key.made());
                self.frame.kept.push(n);
                n
            });
            let some = self.temp(keeps.clone(), line);
            self.body.names[read.index()].payload = Some(Payload::Hole(format!(".{full}.0")));
            let arm = |test, binds, body, index| Arm {
                frees: Some(Vec::new()),
                binds,
                body,
                test: Test::Tag(test),
                site: NodeId::NONE,
                index,
            };
            Some(vec![
                St::Let(some, case_value(full, vec![held(Val::Name(v))], &keeps)),
                stored_in(slot, Val::Name(some), line),
                St::Switch {
                    on: Val::Name(slot),
                    arms: vec![
                        arm(
                            1,
                            vec![read],
                            vec![
                                St::Let(read, Rhs::Read(Place::Name(slot))),
                                stored_in(res, Val::Name(read), line),
                            ],
                            0,
                        ),
                        arm(0, Vec::new(), vec![St::Trap], 1),
                    ],
                    consuming: false,
                    carries: false,
                    owns: false,
                    site: NodeId::NONE,
                    line,
                },
            ])
        };
        relend(&mut rows, res, &mut each);
        if let Some(slot) = kept {
            out.push(St::Let(slot, case_value(empty, Vec::new(), &keeps)));
        }
        out.append(&mut rows);
    }

    /// Whether a construct on `e` only reads a value the frame made for it, whose type
    /// says how it is released.
    fn reads_made(&self, e: &'a Expr) -> bool {
        !matches!(e, Expr::Consume { .. })
            && self.ty_of(e).is_ok_and(|t| self.kept_whole(&t))
            && self.made_scrutinee(e)
    }

    /// Ends the value `on` ([`Builder::reads_made`]) with the construct whose rows end
    /// `out`, unless the result `res` reads out of it: the rows from the one that binds it
    /// are a block of their own, closed at `site`.
    fn ends_whole(
        &mut self,
        on: Option<Name>,
        res: Name,
        site: NodeId,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let made = |t: Name| {
            out.iter()
                .rposition(|s| matches!(s, St::Let(n, _) if *n == t))
        };
        let at = on
            .filter(|_| !self.body.names[res.index()].borrow)
            .and_then(made);
        if let Some(at) = at {
            let mut body = out.split_off(at);
            self.drops_at(Exit::Block, site, &mut body)?;
            out.push(St::Block {
                site,
                body,
                memory: Memory::Around,
            });
        }
        Ok(())
    }

    /// Makes a refusal about the temporary `t` quote what the reader wrote for `n`.
    fn named_as(&mut self, t: Name, n: Option<Name>) {
        let Some(info) = n.map(|n| &self.body.names[n.index()]) else {
            return;
        };
        let written = Some(&info.source).filter(|s| !s.starts_with('@'));
        self.body.names[t.index()].path = info.path.as_ref().or(written).cloned();
    }

    /// Whether a value is a borrow.
    fn borrows(&self, v: &Val) -> bool {
        match v {
            Val::Name(n) => self.body.names[n.index()].borrow,
            Val::Lit(_) => false,
        }
    }

    /// The validated type the value `e` of `from` crosses into at a
    /// destination of `to`, where the core states the crossing as `to`'s
    /// constructor (`validate::required`). A borrowed heap value is left out:
    /// the constructor would take what a plain binding borrows. So is a
    /// record, which crosses as a literal of `to` ([`Builder::fit`]).
    fn checked(&self, from: &Type, to: &Type, e: &Expr) -> Option<String> {
        vyrn_frontend::validate::required(from, to, self.proto.types())
            .filter(|d| !matches!(d.base, Type::Record(_)))
            .filter(|_| !(self.owns(from) && (is_place_read(e) || self.lends(e))))
            .map(|d| d.name.clone())
    }

    /// The constructor of the validated type `to` over name `n`, which checks
    /// the type's rule.
    fn constructed(to: &TypeDecl, n: Name) -> Rhs {
        Rhs::Call {
            callee: to.name.clone(),
            args: vec![(Arg::Val(Val::Name(n)), Capability::Consume)],
            write_back: false,
            kind: Callee::Named,
            ret: Some(Type::Named(to.name.as_str().into())),
            solved: Vec::new(),
            targets: Vec::new(),
            awaits: None,
        }
    }

    /// Whether the checker proved `e` a value of `to`
    /// ([`vyrn_frontend::validate::proven`]), with this body's scope resolving
    /// a name. The emitter reads the answer as [`Callee::Proven`].
    fn proven(&self, e: &Expr, to: &Type) -> bool {
        let resolve = |x: &Expr| match x {
            Expr::Var { name, .. } => self
                .lookup(name)
                .map(|n| self.body.names[n.index()].ty.clone()),
            _ => None,
        };
        vyrn_frontend::validate::proven(e, to, self.proto.types(), &resolve)
    }

    /// [`Builder::checked`] of `e` at its own type.
    fn crossing(&self, e: &Expr, to: &Type) -> Option<String> {
        let from = self.ty_of(e).ok()?;
        self.checked(&from, to, e)
    }

    /// The value `e` takes at a destination of `to`: where it crosses into a
    /// validated type ([`Builder::crossing`]), the type's constructor bound to
    /// a temporary; otherwise `e`'s own value, as the destination holds it
    /// ([`Builder::fit`]). `to` is `None` where the builder knows no type.
    fn val_at(
        &mut self,
        e: &'a Expr,
        to: Option<&Type>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        match to.and_then(|to| self.crossing(e, to)) {
            Some(t) => Ok(Val::Name(self.checked_temp(&t, e, line, out)?)),
            None => {
                let v = self.val(e, out)?;
                self.fit(v, to, line, out)
            }
        }
    }

    /// The owned value `v` at a slot of type `to`. A wider record is rebuilt
    /// as a `to` literal: each of `to`'s fields is taken out of `v`, and `v`
    /// is released around the holes, so its extra fields are freed.
    ///
    /// A borrowed crossing is the emitter's view (`vyrn_codegen::Rung::Rebuild`),
    /// which copies the fields and owns nothing. A value crossing into a
    /// validated `to` is its constructor's, but a borrowed heap value, which
    /// the constructor would take, keeps the check the emitter runs.
    fn fit(
        &mut self,
        v: Val,
        to: Option<&Type>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        let Some(to) = to else { return Ok(v) };
        let n = match &v {
            Val::Name(n) => *n,
            // The case of an `any P` holds a literal under its type.
            Val::Lit(l) => match lit_ty(l).filter(|_| vyrn_frontend::any::of(to).is_some()) {
                Some(ty) => {
                    let t = self.name("@literal", ty, false, line);
                    self.body.names[t.index()].borrow = false;
                    self.body.names[t.index()].not_owned = Some(NotOwned::Static);
                    out.push(St::Let(t, Rhs::Val(v)));
                    t
                }
                None => return Ok(v),
            },
        };
        let v = Val::Name(n);
        let decls = self.proto.types();
        if let Some(r) = self.into_union(n, to, line, out)? {
            return Ok(Val::Name(r));
        }
        let from = &self.body.names[n.index()].ty;
        let ruled = vyrn_frontend::validate::required(from, to, decls);
        if let Some(d) = ruled.filter(|d| !matches!(d.base, Type::Record(_))) {
            if self.owns(from) && self.body.names[n.index()].borrow {
                return Ok(v);
            }
            let r = self.temp(to.clone(), line);
            self.bind(r, Self::constructed(d, n), out);
            if let Some(h) = self.frame.held.iter_mut().find(|h| **h == n) {
                *h = r;
            }
            return Ok(Val::Name(r));
        }
        if !wider(from, to, decls) {
            return Ok(v);
        }
        let from = from.clone();
        let owns = self.owns(&from);
        if owns && self.body.names[n.index()].borrow {
            return Ok(v);
        }
        let (Some(ff), Some(tf)) = (fields_of(&from, decls), fields_of(to, decls)) else {
            return Ok(v);
        };
        let taken: Vec<String> = (tf.iter())
            .filter(|(_, t)| self.owns(t))
            .map(|(f, _)| f.clone())
            .collect();
        if !vyrn_frontend::declared::skippable(self.proto, &from, &taken, self.body.file.as_deref())
        {
            return gap(
                "a record with a declared release crossing into another record type",
                line,
            );
        }
        let rule = ruled.map(|d| d.name.clone());
        let mut parts = Vec::new();
        for (f, _) in &tf {
            let Some((_, gty)) = ff.iter().find(|(g, _)| g == f) else {
                return gap_d("a record crossing that lacks a field of its slot", f, line);
            };
            let place = Place::Field(Box::new(Place::Name(n)), f.clone());
            let t = self.temp(gty.clone(), line);
            out.push(St::Let(
                t,
                match taken.contains(f) {
                    true => Rhs::Take(place),
                    false => Rhs::Read(place),
                },
            ));
            parts.push(Val::Name(t));
        }
        let spelled = match vyrn_frontend::types::decl_name(to) {
            Some(s) => s.to_string(),
            None => to.to_string(),
        };
        let r = self.temp(to.clone(), line);
        let fields = tf.into_iter().map(|(f, _)| f).collect();
        out.push(St::Let(r, Rhs::Make(Ctor::Record(spelled, fields), parts)));
        out.extend(rule.map(|to| rule_check(to, r, line)));
        if owns {
            let holes = taken.iter().map(|f| format!(".{f}")).collect();
            out.push(St::Drop(n, Site::None, 0, Some(holes)));
        }
        if let Some(h) = self.frame.held.iter_mut().find(|h| **h == n) {
            *h = r;
        }
        Ok(Val::Name(r))
    }

    /// Whether a value of `from` changes to be one of the union of records
    /// `to`: `from` is a record, or a union of fewer cases.
    fn crosses(&self, from: &Type, to: &Type) -> bool {
        let decls = self.proto.types();
        if from == to || !vyrn_frontend::types::is_union(to, decls) {
            return false;
        }
        if vyrn_frontend::any::case(from, to, decls).is_some() {
            return true;
        }
        let Type::Enum(cases) = &*vyrn_frontend::types::resolved(to, decls) else {
            return false;
        };
        match &*vyrn_frontend::types::resolved(from, decls) {
            Type::Enum(vs) => vs.len() < cases.len(),
            Type::Record(_) => true,
            _ => false,
        }
    }

    /// The case of `to`, an `any P`, that holds `n`'s value; `None` where `to`
    /// is none, or `n` is one already.
    fn any_case(&self, n: Name, to: &Type) -> Option<String> {
        let from = &self.body.names[n.index()].ty;
        vyrn_frontend::any::case(from, to, self.proto.types())
    }

    /// The value `n` as one of the union of records `to`, where its type is a
    /// case of `to` or a union of fewer cases; `None` where it needs no change.
    /// Its fields move beside the tag, so a borrow of a value that owns heap is
    /// handed on whole: the judgment refuses it, or finds its owner
    /// ([`last_owner`]).
    fn into_union(
        &mut self,
        n: Name,
        to: &Type,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Option<Name>, Gap> {
        use vyrn_frontend::types::{case_fields, decl_name, resolved};
        if let Some(case) = self.any_case(n, to) {
            let ty = &self.body.names[n.index()].ty;
            // A borrow is viewed as the union, as a borrowed record is below.
            let rhs = match self.owns(ty) && self.body.names[n.index()].borrow {
                true => Rhs::Val(Val::Name(n)),
                false => case_value(&case, vec![held(Val::Name(n))], to),
            };
            let r = self.temp(to.clone(), line);
            out.push(St::Let(r, rhs));
            if let Some(h) = self.frame.held.iter_mut().find(|h| **h == n) {
                *h = r;
            }
            return Ok(Some(r));
        }
        if !self.crosses(&self.body.names[n.index()].ty, to) {
            return Ok(None);
        }
        let from = self.body.names[n.index()].ty.clone();
        let decls = self.proto.types();
        let had = resolved(&from, decls);
        let owns = self.owns(&from);
        let whole = self.kept_whole(&from);
        if owns && self.body.names[n.index()].borrow {
            let r = self.temp(to.clone(), line);
            out.push(St::Let(r, Rhs::Val(Val::Name(n))));
            return Ok(Some(r));
        }
        let r = match &*had {
            Type::Enum(vs) => {
                let r = self.temp(to.clone(), line);
                let mut arms = Vec::new();
                for (i, v) in vs.iter().enumerate() {
                    let binds: Vec<Name> = (v.payload.iter())
                        .map(|t| self.temp(t.clone(), line))
                        .collect();
                    let vals = binds.iter().map(|b| held(Val::Name(*b))).collect();
                    let c = self.temp(to.clone(), line);
                    let body = vec![
                        St::Let(c, case_value(&v.name, vals, to)),
                        St::Store {
                            place: Place::Name(r),
                            value: Val::Name(c),
                            old: Old::Nothing,
                            line,
                            col: 0,
                            site: Site::None,
                            releases: false,
                            holes: Vec::new(),
                        },
                    ];
                    arms.push(Arm {
                        binds,
                        frees: Some(Vec::new()),
                        body,
                        test: Test::Tag(i as u64),
                        site: NodeId::NONE,
                        index: i as u32,
                    });
                }
                out.push(St::Switch {
                    on: Val::Name(n),
                    arms,
                    consuming: true,
                    carries: false,
                    owns: true,
                    site: NodeId::NONE,
                    line,
                });
                // The arms store into a join, which a reader binds as it does
                // an `if`'s.
                let joined = self.temp(to.clone(), line);
                out.push(St::Let(joined, Rhs::Val(Val::Name(r))));
                joined
            }
            _ => {
                let Some(name) = decl_name(&from) else {
                    return Ok(None);
                };
                let (mut vals, mut holes) = (Vec::new(), Vec::new());
                for f in case_fields(&from, decls) {
                    let place = Place::Field(Box::new(Place::Name(n)), f.name.clone());
                    let x = self.temp(f.ty.clone(), line);
                    let read = match self.owns(&f.ty) {
                        true => {
                            holes.push(format!(".{}", f.name));
                            Rhs::Take(place)
                        }
                        false => Rhs::Read(place),
                    };
                    out.push(St::Let(x, read));
                    vals.push(held(Val::Name(x)));
                }
                let r = self.temp(to.clone(), line);
                out.push(St::Let(r, case_value(name, vals, to)));
                if whole {
                    holes.push(format!(".{}", vyrn_frontend::declared::APART));
                }
                if owns {
                    out.push(St::Drop(n, Site::None, 0, Some(holes)));
                }
                r
            }
        };
        if let Some(h) = self.frame.held.iter_mut().find(|h| **h == n) {
            *h = r;
        }
        Ok(Some(r))
    }

    /// [`Builder::check`] bound to a temporary of the validated type `to`.
    /// A constructor hands its argument back, so over a literal the temporary
    /// is static data, as the literal is.
    fn checked_temp(
        &mut self,
        to: &str,
        value: &'a Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Name, Gap> {
        let rhs = self.check(to, value, line, out)?;
        let t = self.temp(Type::Named(to.into()), line);
        if over_a_literal(&rhs) {
            self.body.names[t.index()].releases = false;
            self.body.names[t.index()].not_owned = Some(NotOwned::Static);
        }
        self.bind(t, rhs, out);
        Ok(t)
    }

    /// The constructor of the validated type `to` over `value`.
    fn check(
        &mut self,
        to: &str,
        value: &'a Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let ty = Type::Named(to.into());
        self.call(to, std::slice::from_ref(value), line, Some(ty), None, out)
    }

    /// A must-use temporary `t` owes its disposal, so its refusal quotes `e`,
    /// what made it, where `e` starts.
    fn quote(&mut self, t: Name, e: &Expr) {
        if self.body.names[t.index()].linear.is_none() {
            return;
        }
        let summary = vyrn_frontend::checker::pred_summary;
        let made = match e {
            Expr::Call {
                name, args, form, ..
            } => {
                let surface = prelude::method_surface(name).trim_start_matches('@');
                let f = self.body.spelled(surface);
                match (form.has_receiver(), args.first()) {
                    (true, Some(r)) => format!("{}.{f}(..)", summary(r)),
                    _ => format!("{f}(..)"),
                }
            }
            _ => summary(e),
        };
        let (line, col) = e.start();
        let info = &mut self.body.names[t.index()];
        info.binder = Spelled::binder(line, col, &made);
        info.path = Some(made);
    }

    /// Binds each `old(..)` operand of the result clause to a name where the
    /// body starts, so a return's check reads the value the call started with.
    fn olds(&mut self, out: &mut Vec<St>) {
        let olds = self
            .body
            .ensures
            .as_ref()
            .map(|e| e.olds())
            .unwrap_or_default();
        for (k, part, ty) in olds {
            let p = self.body.params[k];
            let rhs = match part.as_deref() {
                None => Rhs::Val(Val::Name(p)),
                Some(part) => {
                    let mut place = Place::Name(p);
                    for f in part.split('.') {
                        place = Place::Field(Box::new(place), f.to_string());
                    }
                    Rhs::Read(place)
                }
            };
            let info = &self.body.names[p.index()];
            let said = match &part {
                Some(part) => format!("old({}.{part})", info.source),
                None => format!("old({})", info.source),
            };
            // No program spells the name, and an integer owns nothing.
            let n = self.name(&said, ty, false, info.line);
            out.push(St::Let(n, rhs));
            self.body.olds.push(n);
        }
    }

    fn temp(&mut self, ty: Type, line: usize) -> Name {
        self.temps += 1;
        let owned = self.owns(&ty);
        self.name(format!("@t{}", self.temps), ty, owned, line)
    }

    /// Binds `n` to `rhs`, then releases the temporaries `rhs`'s reads queued:
    /// argument temporaries the caller frees, and String temporaries the
    /// reading site frees. They were the result's operands, so they
    /// go after it.
    fn bind(&mut self, n: Name, rhs: Rhs, out: &mut Vec<St>) {
        if matches!(rhs, Rhs::Prim(Op::Closure(_), ..)) {
            self.body.names[n.index()].closure_reads = self.frame.pending_closure.take();
        }
        let implicit = std::mem::take(&mut self.frame.pending_copy);
        self.body.names[n.index()].implicit_copy =
            implicit && rhs.copies(&self.body.names) == Some(Copied::Value);
        let owed = match (&rhs, self.frame.owed.take()) {
            (Rhs::Make(Ctor::Record(r, _), _), Some((to, line))) if *r == to => Some((to, line)),
            _ => None,
        };
        if let (Rhs::Val(Val::Name(m)), true) = (&rhs, self.seed.is_empty()) {
            self.body.names[n.index()].lent = self.body.names[m.index()].lent;
        }
        self.note_read(n, &rhs);
        out.push(St::Let(n, rhs));
        // A validated record literal the checker did not prove is checked
        // whole once it is made: its constructor reads it.
        if let Some((to, line)) = owed {
            out.push(rule_check(to, n, line));
        }
        for t in std::mem::take(&mut self.frame.after_of_rhs) {
            out.push(St::Drop(t, Site::None, 0, None));
        }
    }

    /// States what `n`, bound to `rhs`, was read out of.
    fn note_read(&mut self, n: Name, rhs: &Rhs) {
        self.body.names[n.index()].read_from = match rhs {
            Rhs::Read(p) => {
                let mut p = p;
                loop {
                    p = match p {
                        Place::Name(k) => break ReadFrom::Name(*k),
                        Place::Global(_) => break ReadFrom::Module,
                        Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => b,
                    };
                }
            }
            Rhs::Val(Val::Name(k)) => ReadFrom::Name(*k),
            _ => ReadFrom::Unstated,
        };
    }

    /// The names in scope that the clause `e` reads, each once, in the order
    /// `e` first reads them.
    fn clause_names(&self, e: &Expr) -> Vec<(String, Name)> {
        let mut names: Vec<(String, Name)> = Vec::new();
        vyrn_frontend::ast::each_expr_in(e, &mut |x| {
            if let Expr::Var { name, .. } = x {
                let n = self
                    .lookup(name)
                    .filter(|_| names.iter().all(|(m, _)| m != name));
                names.extend(n.map(|n| (name.clone(), n)));
            }
            true
        });
        names
    }

    /// Gives each call of the quantifiers `qs` the type arguments of the
    /// instance the body is.
    fn instance(&self, qs: &mut [vyrn_frontend::core::check::Bounded]) {
        if let Some(subst) = (!qs.is_empty()).then(|| self.subst()).flatten() {
            qs.iter_mut().for_each(|q| q.instance(&subst));
        }
    }

    /// The type arguments of the instance the body is, where it is one.
    fn subst(&self) -> Option<QuickMap<String, Bound>> {
        let given = self.statics.filter(|s| !s.is_empty())?;
        Some(given.iter().map(|(p, b)| (p.clone(), b.clone())).collect())
    }

    /// The invariant `e` of the `while` on `line` with body `body`, over the
    /// names in scope at the loop's head; `None` where the checker refused it.
    fn invariant(
        &mut self,
        e: &vyrn_frontend::ast::Rules,
        body: &Block,
        line: usize,
    ) -> Option<Box<Invariant>> {
        let mut names = self.clause_names(e);
        for p in vyrn_frontend::core::check::olds_in(e) {
            let of = |n: &Name| self.body.names[n.index()].source == p;
            let Some(param) = self.body.params.iter().copied().find(of) else {
                continue;
            };
            let said = vyrn_frontend::core::check::old_name(&p);
            let known = self.body.starts.iter().find(|(q, _)| *q == param);
            let start = match known {
                Some((_, n)) => *n,
                None => {
                    let ty = self.body.names[param.index()].ty.clone();
                    let n = self.name(&said, ty, false, line);
                    self.body.starts.push((param, n));
                    n
                }
            };
            names.push((said, start));
        }
        let typed: Vec<(String, Type)> = (names.iter())
            .map(|(s, n)| (s.clone(), self.body.names[n.index()].ty.clone()))
            .collect();
        let end = body.stmts.last().map_or(line, Stmt::line);
        let f = self
            .body
            .id
            .and_then(|g| self.program.functions.get(g.index()));
        let inv = Invariant::of(
            e,
            line,
            end,
            &typed,
            f.is_some_and(|f| !f.proof.is_empty()),
            self.proto.types(),
            &self.program.orders,
        )
        .ok()?;
        let at = |j: usize| names.get(j).map(|(_, n)| Val::Name(*n));
        let mut inv = inv.with(&at).map(Box::new)?;
        let names = &self.body.names;
        let ty = |n: Name| names.get(n.index()).map(|n| n.ty.clone());
        let callee = |n: &str| signature(self.program, n);
        (inv.bounded.iter_mut()).for_each(|q| q.solve(&callee, &ty));
        solve_atoms(self.program, inv.opaque.iter_mut(), &ty);
        self.instance(&mut inv.bounded);
        if let Some(subst) = (!inv.opaque.is_empty()).then(|| self.subst()).flatten() {
            inv.opaque.iter_mut().for_each(|a| a.instance(&subst));
        }
        self.body.bounded |= !inv.bounded.is_empty();
        Some(inv)
    }

    fn lookup(&self, name: &str) -> Option<Name> {
        self.bound_as(name).next_back()
    }

    /// Puts `n` in scope as `name`, hiding each name of that spelling.
    fn enter(&mut self, name: String, n: Name) {
        let hides = self.bound_as(&name).count() as u32;
        let info = &mut self.body.names[n.index()];
        // An `as` name is a second spelling of a binding, which keeps its own.
        if info.source == name {
            info.hides = hides;
        }
        self.frame.scope.push((name, n));
    }

    /// The names in scope that the source spells `name`, outermost first.
    fn bound_as<'s>(&'s self, name: &'s str) -> impl DoubleEndedIterator<Item = Name> + 's {
        (self.frame.scope.iter())
            .filter(move |(n, _)| n == name)
            .map(|(_, i)| *i)
    }

    /// The producer type of a node, before the destination's coercion (see
    /// [`Rhs`]). `None` where the checker typed no row: the judgment counts
    /// such a store rather than guessing.
    fn produced(&self, e: &Expr) -> Option<Type> {
        self.produced
            .get(&e.id())
            .cloned()
            // Fills only a projection expanded at the site, which has no row;
            // `ty_of` refuses everything else.
            .or_else(|| self.ty_of(e).ok().map(Cow::into_owned))
    }

    /// The machine operator `op` over `vals`, typed `ret`. Outside a generic
    /// body the checker types an operator by its operands' base. An instance
    /// types `v + v` by what it solved `T` to: a refinement type there takes
    /// the base's result through its constructor, which checks the rule.
    fn operated(
        &mut self,
        op: Op,
        vals: Vec<Val>,
        ret: Option<Type>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Rhs {
        let ruled = match &ret {
            Some(t @ Type::Named(n)) if vyrn_frontend::types::built_in_key(t).is_none() => {
                vyrn_frontend::validate::of(self.proto.types().get(n.as_str()))
            }
            _ => None,
        };
        let Some(d) = ruled else {
            return Rhs::Prim(op, vals, ret);
        };
        let base = d.base.clone();
        let t = self.temp(base.clone(), line);
        self.bind(t, Rhs::Prim(op, vals, Some(base)), out);
        Self::constructed(d, t)
    }

    fn ty_of(&self, e: &Expr) -> Result<Cow<'a, Type>, Gap> {
        match self.types.get(&e.id()) {
            Some(t) => Ok(Cow::Borrowed(t)),
            // A call to a projection the checker expanded at the site
            // (`people.tryAt(h)`): its declared result, under the
            // receiver's type arguments.
            None if matches!(e, Expr::Call { name, args, .. }
                if !args.is_empty() && self.projection(name).is_some()) =>
            {
                let Expr::Call { name, args, .. } = e else {
                    unreachable!()
                };
                let p = self.projection(name).unwrap();
                let rty = self.ty_of(&args[0])?;
                Ok(Cow::Owned(
                    match self.program.impls.place(&rty, name, self.proto.types()) {
                        Some((imp, f)) => vyrn_frontend::types::under_head(imp, &rty, &f.ret),
                        None => p.ret.clone(),
                    },
                ))
            }
            None => gap_d(
                "an expression the checker did not type",
                &match e {
                    Expr::Var { name, .. } => format!("var {name}"),
                    Expr::Call { name, .. } => format!("call {name}"),
                    _ => expr_kind(e).to_string(),
                },
                e.line(),
            ),
        }
    }

    /// The releases the plan placed at one exit, as drops, in the plan's order.
    fn drops_at(&self, exit: Exit, site: NodeId, out: &mut Vec<St>) -> Result<(), Gap> {
        self.drops_at_but(exit, site, None, out)
    }

    /// [`Builder::drops_at`] with one binding left held: the place a `return`
    /// hands a read of ([`Builder::return_exit`]).
    fn drops_at_but(
        &self,
        exit: Exit,
        site: NodeId,
        keep: Option<Name>,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let Some(rows) = self.placed.get(&(exit, site)) else {
            return Ok(());
        };
        for r in rows {
            match self.frame.by_binding.get(&r.binding) {
                // The core states no row for a name it does not own: a payload
                // binder of a non-consuming construct names its scrutinee's
                // payload, released once at the scrutinee. A consuming loop's
                // container keeps its row, because the row is the loop's take,
                // which the kernel judges.
                Some(n)
                    if !self.body.names[n.index()].releases
                        && !self.body.names[n.index()].for_consume => {}
                Some(n) if keep == Some(*n) => {}
                Some(n) => {
                    // The row's own set (a placer row), else the binding's.
                    let holes = if let Some(h) = &r.holes {
                        h.iter().map(|h| format!(".{h}")).collect()
                    } else {
                        self.body.names[n.index()].holes.clone()
                    };
                    out.push(St::Row {
                        name: *n,
                        holes,
                        exit,
                        site,
                    });
                }
                // The first build may give a join the payload that the second,
                // which the row is from, keeps a slot beside.
                None if r.binding.is_made() => {}
                None => {
                    return gap_d(
                        "a placed release of a binding this slice did not name",
                        &r.name,
                        r.line as usize,
                    )
                }
            }
        }
        Ok(())
    }

    /// The `return` that leaves by the exit `site`: the streams closed, the exit's
    /// releases, and the return.
    /// The releases skip the binding the returned value reads out of
    /// (`return d.s`), so the kernel refuses such a return as a return, not
    /// as a write around a live alias.
    fn return_exit(
        &mut self,
        v: Option<Val>,
        site: NodeId,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        self.leave_loops(out);
        self.drops_at_but(Exit::Return, site, self.reads_out_of(&v), out)?;
        out.push(St::Return {
            value: v,
            site,
            is_try: false,
            line,
        });
        Ok(())
    }

    /// The binding of this frame a returned place read reads out of.
    fn reads_out_of(&self, v: &Option<Val>) -> Option<Name> {
        let Some(Val::Name(n)) = v else { return None };
        let info = &self.body.names[n.index()];
        if !info.borrow {
            return None;
        }
        let path = info.path.as_deref()?;
        let end = path.find(['.', '[']).unwrap_or(path.len());
        self.lookup(&path[..end])
    }

    /// Lowers a `return` of an `if` or a `match` by ending each arm with the
    /// return, so the kernel judges each arm's value as returned, not as a
    /// store into a minted result no reader wrote.
    ///
    /// Each arm's return is an exit of its own, keyed by the arm's value: the arms hold
    /// different names, and rows under one key would release in each what any owes.
    ///
    /// `Ok(false)` for any other shape. A `match` with a block arm
    /// is left whole: a block arm carries its own exits.
    fn return_through(&mut self, e: &'a Expr, line: usize, out: &mut Vec<St>) -> Result<bool, Gap> {
        match e {
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch: Some(else_branch),
                line: at,
                id: _,
            } => {
                let site = e.id();
                let c = self.condition(cond, "if", *at, out)?;
                let mut t = Vec::new();
                self.arm_returns(then_branch, line, &mut t)?;
                let mut f = Vec::new();
                self.arm_returns(else_branch, line, &mut f)?;
                out.push(St::If {
                    cond: c,
                    then: t,
                    els: f,
                    site,
                });
                Ok(true)
            }
            Expr::Match {
                scrutinee,
                arms,
                line: mline,
                ..
            } if arms.iter().all(|a| matches!(a.body, ArmBody::Expr(_))) => {
                let sty = self.ty_of(scrutinee)?;
                let rt = vyrn_frontend::types::resolve(&sty, self.proto.types());
                if rt.is_scalar() {
                    self.match_literals(e, Some(line), out)?;
                    return Ok(true);
                }
                if matches!(rt, Type::Record(_)) {
                    self.match_record(e, Some(line), out)?;
                    return Ok(true);
                }
                let mid = e.id();
                let (sv, consuming) =
                    self.scrutinee(scrutinee, mid, Takes::of(e), rebuilds(e), out)?;
                let owns = self.owns_boxes(scrutinee, mid, (&sv, consuming));
                let held = self.frame.held.len();
                let mut core_arms = Vec::new();
                for (i, arm) in arms.iter().enumerate() {
                    self.frame.held.truncate(held);
                    let mut body = Vec::new();
                    let mark = self.frame.scope.len();
                    let binds = self.bind_pattern(
                        &arm.pattern,
                        &sty,
                        &rt,
                        consuming,
                        *mline,
                        borrow_root(&sv, owns),
                        &mut body,
                    )?;
                    self.name_success(&arm.pattern, &binds, scrutinee);
                    self.alias(&arm.alias);
                    let ArmBody::Expr(ae) = &arm.body else {
                        return gap("a block arm under a returned match", *mline);
                    };
                    let v = self.arm_value(ae, line, &mut body)?;
                    let frees = self.arm_frees(mid, i as u32, &binds, &mut body);
                    self.edge_drops(mid, i as u32, &mut body)?;
                    // Every arm returns, so the scrutinee's release goes here:
                    // nothing reaches the statement after the switch.
                    self.drops_at(Exit::Scrutinee, mid, &mut body)?;
                    self.return_exit(Some(v), ae.id(), line, &mut body)?;
                    self.frame.scope.truncate(mark);
                    core_arms.push(Arm {
                        binds,
                        frees: Some(frees),
                        body,
                        test: self.arm_test(&arm.pattern, &rt, *mline)?,
                        site: mid,
                        index: i as u32,
                    });
                }
                let taken = consuming.then_some(&sv);
                self.covers(&mut core_arms, taken, &rt, e, *mline, out)?;
                out.push(St::Switch {
                    on: sv,
                    arms: core_arms,
                    consuming,
                    carries: true,
                    owns,
                    site: mid,
                    line: *mline,
                });
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// One arm of a returned `if` or `match`: its value, and the return that
    /// carries it out. A nested `if`/`match` carries the exit on down.
    fn arm_returns(&mut self, e: &'a Expr, line: usize, out: &mut Vec<St>) -> Result<(), Gap> {
        // What this arm holds for its exits is none of the next one's.
        let held = self.frame.held.len();
        if self.return_through(e, line, out)? {
            self.frame.held.truncate(held);
            return Ok(());
        }
        let v = self.arm_value(e, line, out)?;
        self.frame.held.truncate(held);
        self.return_exit(Some(v), e.id(), line, out)
    }

    /// The value of an arm of a returned `if` or `match`, as the type the frame
    /// returns. It is read as a statement of its own, so a refusal finds the arm's
    /// spelling of a name and not another's.
    fn arm_value(&mut self, e: &'a Expr, line: usize, out: &mut Vec<St>) -> Result<Val, Gap> {
        let outer = std::mem::replace(&mut self.frame.stmt, e.id());
        let v = self.val(e, out);
        let ret = self.frame.ret.clone();
        let v = v.and_then(|v| self.fit(v, ret.as_ref(), line, out));
        self.frame.stmt = outer;
        v
    }

    fn block(&mut self, blk: &'a Block, out: &mut Vec<St>) -> Result<(), Gap> {
        self.block_with(blk, Vec::new(), out)
    }

    /// A source block, opened with `head` already in it: a `for` binds its
    /// variable inside the body's block, so the variable's scope ends at
    /// the block's site and a row for it can be keyed there.
    fn block_with(&mut self, blk: &'a Block, head: Vec<St>, out: &mut Vec<St>) -> Result<(), Gap> {
        let mark = self.frame.scope.len();
        let site = blk.id();
        let mut body = head;
        self.stmt_list(&blk.stmts, &mut body)?;
        self.drops_at(Exit::Block, site, &mut body)?;
        self.frame.scope.truncate(mark);
        out.push(St::Block {
            site,
            body,
            memory: Memory::Around,
        });
        Ok(())
    }

    /// The statements of a list.
    ///
    /// A run of statements that each store into a field of one record name
    /// with a `where` rule is a group ([`crate::typed::groups`]): the rule is
    /// checked once, after the run's last statement. A statement that ends
    /// the path ends the run with no check. A branch's store into a group
    /// open before the branch continues that group ([`Builder::held_stmt`]).
    fn stmt_list(&mut self, ss: &'a [Stmt], out: &mut Vec<St>) -> Result<(), Gap> {
        // Per open group: the record name, its type and the line of its last
        // statement.
        let mut open: Vec<(Name, String, usize)> = Vec::new();
        for (i, s) in ss.iter().enumerate() {
            let (scope, at) = (self.frame.scope.len(), out.len());
            // A statement the checker refused, or one that reads a name typed
            // `Err` (a use of a refused binding), states nothing, and the
            // rows after it are judged. The last of a list that may return ends
            // it, so the frame does not fall through.
            let ends = || i + 1 == ss.len() && holds_return(s);
            if self.own.record.trapped.contains(&s.id()) {
                self.refused_stmt(s, out, scope, at, ends());
            } else if let Err(g) = self.held_stmt(s, &open, out) {
                // The checker typed an unknown name or a shrink of a fixed
                // array `Err` and went on, so a gap may come before the
                // builder meets it.
                let (mut named, mut shrunk, mut poisoned) = (Vec::new(), Vec::new(), false);
                vyrn_frontend::ast::exprs_one(s, &mut |e, locals| {
                    let local = matches!(e, Expr::Var { name, .. } if locals.contains(name));
                    if let Expr::Var { name, .. } | Expr::Call { name, .. } = e {
                        poisoned |= !locals.contains(name)
                            && self
                                .lookup(name)
                                .is_some_and(|n| self.body.names[n.index()].ty == Type::Err);
                    }
                    let typed = self.types.get(&e.id());
                    if !local && matches!(typed, None | Some(Type::Err)) {
                        named.extend(self.unknown_of(e));
                        if let Expr::Call {
                            name, args, line, ..
                        } = e
                        {
                            shrunk.extend(self.shrink_of(name, args, *line));
                        }
                    }
                });
                shrunk.retain(|s| !self.body.mistyped.contains(s));
                if poisoned && named.is_empty() && shrunk.is_empty() {
                    self.refused_stmt(s, out, scope, at, ends());
                } else {
                    self.body.refused.extend(named);
                    self.body.mistyped.extend(shrunk);
                    if self.body.refused.is_empty() && self.body.mistyped.is_empty() {
                        return Err(g);
                    }
                    // The body is refused, so nothing after its trap is judged.
                    self.refused_stmt(s, out, scope, at, true);
                }
            }
            // An `if` whose condition the instance decides leaves one branch. Where that
            // returns, nothing reaches the statements after it.
            let left = matches!(s, Stmt::If { cond, .. } if self.decided(cond).is_some())
                && self::ends(&out[at..], true);
            let members = self.grouped_in(&out[at..], !open.is_empty());
            let (kept, closed): (Vec<_>, Vec<_>) =
                (open.into_iter()).partition(|(c, ..)| members.iter().any(|(m, ..)| m == c));
            let checks = (closed.into_iter()).map(|(c, to, line)| rule_check(to, c, line));
            let n = out.len();
            out.splice(at..at, checks);
            let at = at + out.len() - n;
            let line = s.line();
            open = kept;
            open.retain(|(c, to, _)| {
                members.iter().any(|(m, _, own)| m == c && *own)
                    || !self.close_on_edges(&mut out[at..], *c, to, line)
            });
            open.iter_mut().for_each(|g| g.2 = line);
            for (c, to, own) in members {
                if own && !open.iter().any(|(o, ..)| *o == c) {
                    open.push((c, to, line));
                }
            }
            let ends = matches!(
                out.last(),
                Some(St::Return { .. } | St::Break { .. } | St::Continue { .. } | St::Trap)
            );
            if ends || left {
                open.clear();
            }
            if left {
                break;
            }
        }
        let held = &self.frame.held_groups;
        out.extend(
            (open.into_iter())
                .filter(|(c, ..)| !held.contains(c))
                .map(|(c, to, line)| rule_check(to, c, line)),
        );
        Ok(())
    }

    /// Builds `s` with the groups `open` held for the lists it nests: a
    /// branch's store into a held group joins it, and the holding list checks
    /// it after `s`. A loop holds none, because its body checks before it
    /// turns.
    fn held_stmt(
        &mut self,
        s: &'a Stmt,
        open: &[(Name, String, usize)],
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let held = match s {
            Stmt::While { .. } | Stmt::ForIn { .. } => Vec::new(),
            _ => (self.frame.held_groups.iter().copied())
                .chain(open.iter().map(|g| g.0))
                .collect(),
        };
        let outer = std::mem::replace(&mut self.frame.held_groups, held);
        let r = self.stmt(s, out);
        self.frame.held_groups = outer;
        r
    }

    /// Closes the held group of `c` on each edge of the last branch in `ss`
    /// that stores into it: every `if` and `match` arm that falls through
    /// ends with a check of its own, at its last store into `c` or at `line`.
    /// So each path is judged with its own facts, and a path that leaves the
    /// rule false is refused, not trapped. Answers whether a branch did.
    fn close_on_edges(&self, ss: &mut [St], c: Name, to: &str, line: usize) -> bool {
        let stores = |b: &Self, rs: &[St]| b.grouped_in(rs, true).iter().any(|(m, ..)| *m == c);
        let Some(i) = (0..ss.len()).rev().find(|&i| {
            matches!(ss[i], St::If { .. } | St::Switch { .. }) && stores(self, &ss[i..=i])
        }) else {
            return false;
        };
        let edges: Vec<&mut Vec<St>> = match &mut ss[i] {
            St::If { then, els, .. } => vec![then, els],
            St::Switch { arms, .. } => arms.iter_mut().map(|a| &mut a.body).collect(),
            _ => Vec::new(),
        };
        for list in edges {
            let ends = matches!(
                list.last(),
                Some(St::Return { .. } | St::Break { .. } | St::Continue { .. } | St::Trap)
            );
            if ends {
                continue;
            }
            let mut last = line;
            for (r, _) in rows(list) {
                crate::typed::row_stores(r, &self.body.names, &mut |place, l, _, _, _| {
                    if group_of(self.proto, &self.body.names, place).is_some_and(|(m, _)| m == c) {
                        last = l;
                    }
                });
            }
            list.push(rule_check(to.to_string(), c, last));
        }
        true
    }

    /// Drops the rows refused statement `s` built from `at` and the names it
    /// bound from `scope`; a name it binds is typed `Err`. Where `ends`, a
    /// trap stands for it, so a `return` in it is not read as falling through
    /// ([`returns`]), and nothing after it runs ([`cut`]).
    fn refused_stmt(&mut self, s: &Stmt, out: &mut Vec<St>, scope: usize, at: usize, ends: bool) {
        out.truncate(at);
        if ends {
            out.push(St::Trap);
        }
        self.frame.scope.truncate(scope);
        if let Stmt::Let {
            name,
            line,
            mutable,
            ..
        } = s
        {
            let n = self.name(name, Type::Err, false, *line);
            self.body.names[n.index()].mutable = *mutable;
            self.enter(name.clone(), n);
        }
    }

    /// The record names `rows` store into a field of as a group member
    /// ([`grouped`]), each once, with the record's type and whether a row
    /// outside any nested block stores into it. The rows of a loop are left
    /// out, and those of a nested block unless `blocks`: a block checks the
    /// groups it opens and joins the ones held open around it, and a loop
    /// checks its own before it turns.
    fn grouped_in(&self, rows: &[St], blocks: bool) -> Vec<(Name, String, bool)> {
        type Members = Vec<(Name, String, bool)>;
        fn walk(b: &Builder, ss: &[St], own: bool, blocks: bool, out: &mut Members) {
            for s in ss {
                crate::typed::row_stores(s, &b.body.names, &mut |place, _, _, _, _| {
                    if let Some((c, to)) = group_of(b.proto, &b.body.names, place) {
                        match out.iter_mut().find(|(m, ..)| *m == c) {
                            Some(m) => m.2 |= own,
                            None => out.push((c, to, own)),
                        }
                    }
                });
                let block = matches!(s, St::Block { .. });
                if !matches!(s, St::Loop { .. }) && (blocks || !block) {
                    s.lists()
                        .for_each(|l| walk(b, l, own && !block, blocks, out));
                }
            }
        }
        let mut out = Vec::new();
        walk(self, rows, true, blocks, &mut out);
        out
    }

    /// A store into `name base.. leaf`, whole: the place is stated before the
    /// value, so an index of the path runs first and an element's bounds check
    /// runs at the store.
    ///
    /// A user container at the root yields the place of its first step from
    /// `atSet`: the checker expanded the store
    /// ([`vyrn_frontend::project::Expansions::store_index`]), whose prologue
    /// runs here and whose store names the place. The rest of the path and
    /// the value are the source's.
    ///
    /// The path's own indices below the root are bound to temps, root to leaf.
    /// A value built from the place's own value (`s.xs = s.xs.push(v)`) is
    /// moved out first, which leaves a hole the store fills ([`put_back`]).
    #[allow(clippy::too_many_arguments)]
    fn store(
        &mut self,
        sid: NodeId,
        name: &str,
        base: &'a [Step],
        leaf: &'a Step,
        value: &'a Expr,
        line: usize,
        col: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let Some((k, blk)) = self.program.expansions.stored_step(base, leaf) else {
            let (root, rty) = self.named_place(name, line)?;
            let steps: Vec<At> = base.iter().map(Step::at).collect();
            let mut tmp = name.to_string();
            let at = self.walk(root, rty, &steps, true, &mut tmp, line, out)?;
            return self.store_leaf(sid, name, base, leaf, value, at, None, line, col, out);
        };
        let Some((last, prologue)) = blk.stmts.split_last() else {
            return gap("an `atSet` expansion with no store", line);
        };
        self.prologue(prologue, line, out)?;
        self.store_yielded(sid, name, base, leaf, k, last, value, line, col, out)
    }

    /// The store `last` at the end of the expansion of step `k` of a store's
    /// path. Where the expansion picks its place by an `if`, each arm stores
    /// into its own.
    #[allow(clippy::too_many_arguments)]
    fn store_yielded(
        &mut self,
        sid: NodeId,
        name: &str,
        base: &'a [Step],
        leaf: &'a Step,
        k: usize,
        last: &'a Stmt,
        value: &'a Expr,
        line: usize,
        col: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let (into, b, l, value) = match last {
            // A scalar the expansion bound before its arms is read there.
            Stmt::Store {
                name,
                base,
                leaf,
                value: v @ Expr::Var { name: held, .. },
                ..
            } if held.starts_with(vyrn_frontend::project::HELD) => (name, base, leaf, v),
            Stmt::Store {
                name, base, leaf, ..
            } => (name, base, leaf, value),
            Stmt::If {
                cond,
                then_block,
                else_block: Some(else_block),
                ..
            } => {
                let cond = self.condition(cond, "if", line, out)?;
                let (scope, held) = (self.frame.scope.len(), self.frame.held.len());
                let mut arms = [then_block, else_block].into_iter().map(|b| {
                    let [s] = b.stmts.as_slice() else {
                        return gap("an `atSet` arm that is no store", line);
                    };
                    let mut arm = Vec::new();
                    let (v, outer) = (value, std::mem::replace(&mut self.frame.in_arm, true));
                    let r = self.store_yielded(sid, name, base, leaf, k, s, v, line, col, &mut arm);
                    self.frame.in_arm = outer;
                    r?;
                    self.frame.scope.truncate(scope);
                    self.frame.held.truncate(held);
                    Ok(arm)
                });
                let (then, els) = (arms.next(), arms.next());
                let (Some(then), Some(els)) = (then.transpose()?, els.transpose()?) else {
                    return gap("an `atSet` branch without two arms", line);
                };
                let site = NodeId::default();
                out.push(St::If {
                    cond,
                    then,
                    els,
                    site,
                });
                return Ok(());
            }
            _ => return gap("an `atSet` expansion whose store is no place", line),
        };
        // A second projected step is the expansion's own, which the checker
        // typed and expanded in turn.
        if self.program.expansions.stored_step(b, l).is_some() {
            return self.store(sid, into, b, l, value, line, col, out);
        }
        let (root, rty) = self.named_place(name, line)?;
        let steps: Vec<At> = b.iter().chain([l]).map(Step::at).collect();
        // The steps up to the element `atSet` yields: the receiver's own and
        // the projection's. The expansion appends the source's steps after the
        // projected one.
        let Some(yielded) = steps.len().checked_sub(base.len() - k).map(|n| &steps[..n]) else {
            return gap("an `atSet` expansion shorter than the store", line);
        };
        let (eroot, ety) = self.named_place(into, line)?;
        // The place the leaf writes into, and for `c[i] = v` on a user container
        // the place `atSet` yields, which is the element itself.
        let mut tmp = into.clone();
        let (place, ty) = self.walk(eroot, ety, yielded, false, &mut tmp, line, out)?;
        let (at, whole) = match base.get(k + 1..) {
            // The leaf is the projected step: the receiver's type is the one
            // the leaf's index is judged against.
            None => ((root, self.path_ty(rty, &base[..k], line)?), Some(place)),
            Some(rest) => {
                let rest: Vec<At> = rest.iter().map(Step::at).collect();
                (
                    self.walk(place, ty, &rest, true, &mut tmp, line, out)?,
                    None,
                )
            }
        };
        self.store_leaf(sid, name, base, leaf, value, at, whole, line, col, out)
    }

    /// The leaf of a store: `at` is the place it steps into, and `whole` the
    /// element itself where a user container's `atSet` yields it.
    #[allow(clippy::too_many_arguments)]
    fn store_leaf(
        &mut self,
        sid: NodeId,
        name: &str,
        base: &'a [Step],
        leaf: &'a Step,
        value: &'a Expr,
        at: (Place, Type),
        whole: Option<Place>,
        line: usize,
        col: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let quoted = self.quoted(name, base);
        let nested = !base.is_empty();
        if self.frame.in_arm && self.frame.puts_back.is_some() {
            self.frame.back_at = Some(match &whole {
                Some(place) => place.clone(),
                None => {
                    let (place, ty) = at.clone();
                    let mut tmp = format!("{name}[]back");
                    self.walk(place, ty, &[leaf.at()], false, &mut tmp, line, out)?
                        .0
                }
            });
        }
        match leaf {
            Step::Field(field, _) => self.set_field(at, &quoted, field, value, sid, line, col, out),
            Step::Index(index) => self.index_set(
                at, name, &quoted, index, value, sid, nested, whole, line, col, out,
            ),
            Step::Member(_) => gap("a store through a member with no expansion", line),
        }
    }

    /// Binds the operand `e` of a store to a temp `name` and answers it.
    fn bind_temp(
        &mut self,
        name: &str,
        e: &'a Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        self.bind_let(None, name, e, None, false, line, out)?;
        match self.lookup(name) {
            Some(n) => Ok(Val::Name(n)),
            None => gap_d("a store operand out of scope", name, line),
        }
    }

    /// The place `steps` name inside `place`, whose type is `ty`. Each index but
    /// a literal is bound to a temp `{tmp}[]idx`, so a step's index runs once,
    /// before the next step's; the last is read where it stands unless
    /// `bind_last`. `tmp` names the path so far.
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        mut place: Place,
        mut ty: Type,
        steps: &[At<'a>],
        bind_last: bool,
        tmp: &mut String,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(Place, Type), Gap> {
        for (k, step) in steps.iter().enumerate() {
            let next = self.step_ty(&ty, step, line)?;
            match *step {
                At::Field(field, _) => {
                    place = Place::Field(Box::new(place), field.to_string());
                    *tmp = format!("{tmp}.{field}[]");
                }
                At::Index(index) => {
                    let bound = (bind_last || k + 1 < steps.len())
                        && !matches!(index, Expr::Int(..))
                        && self.ty_of(index).is_ok_and(|t| !self.owns(&t));
                    let at = if bound {
                        self.bind_temp(&format!("{tmp}[]idx"), index, line, out)?
                    } else if self.by_entry(&ty) {
                        self.val(index, out)?
                    } else {
                        self.read_val(index, out)?
                    };
                    *tmp = format!("{tmp}[]");
                    place = match self.by_entry(&ty) {
                        true => Place::Key(Box::new(place), at),
                        false => Place::Elem(Box::new(place), at),
                    };
                }
                At::Member(_) => return gap("a member with no expansion as a place", line),
            }
            ty = next;
        }
        Ok((place, ty))
    }

    /// The place `recv` names, which a call writes where it lies. A step through
    /// a user container is replaced by the place its `atSet` yields
    /// ([`vyrn_frontend::project::Expansions::modify_site`]), whose prologue runs
    /// first. The steps after it walk from the place it yields.
    fn modify_place(
        &mut self,
        recv: &'a Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(Place, Type), Gap> {
        let Some((_, root, steps)) = vyrn_frontend::parser::place_steps(recv) else {
            return gap("a `modify` argument that is no place", line);
        };
        let ty = |e: &Expr| self.ty_of(e).ok().map(Cow::into_owned);
        let site = self.program.expansions.modify_site(
            &self.program.impls,
            self.proto.types(),
            recv,
            ty,
            line,
        );
        let (place, ty, steps) = match site {
            Ok(Some((after, p))) => {
                // The branch that picks an arm ran what stands before it.
                let mut at = &p.place;
                if !self.picks(at) {
                    self.prologue(&p.prologue, line, out)?;
                }
                while let Some(arm) = self.frame.picked.get(&at.id()) {
                    at = arm;
                }
                let (place, ty) = self.modify_place(at, line, out)?;
                (place, ty, &steps[steps.len() - after..])
            }
            Ok(None) => {
                let (place, ty) = self.named_place(root, line)?;
                (place, ty, &steps[..])
            }
            Err(e) => return gap_d("a projection this site cannot inline", &e, line),
        };
        self.elements(&ty, steps, root, line)?;
        self.walk(place, ty, steps, true, &mut root.to_string(), line, out)
    }

    /// Refuses a `modify` argument whose `steps` from `root`, of type `ty`, pass
    /// an index that names no element a store may change: a map's entry, which may
    /// be missing, or a byte of a `String`.
    fn elements(
        &mut self,
        ty: &Type,
        steps: &[At<'_>],
        root: &str,
        line: usize,
    ) -> Result<(), Gap> {
        let mut ty = ty.clone();
        for step in steps {
            let decls = self.proto.types();
            if matches!(step, At::Index(_))
                && self
                    .program
                    .impls
                    .place(&ty, "atSet", self.proto.types())
                    .is_none()
            {
                let shape = vyrn_frontend::types::resolve(&ty, decls);
                let refusal = match prelude::keyed(Role::IndexStore, &shape) {
                    _ if shape == Type::Err => None,
                    Some((key, _)) => (key.names_entry()).then(|| rule!(ModifyEntry, root)),
                    None => {
                        let ([other], []) = self.body.speech().say([&ty], []);
                        Some(rule!(IndexStoreNoContainer, name = root, other))
                    }
                };
                if let Some(r) = refusal {
                    self.body.mistyped.push(Said::line(line, r));
                    return gap("a `modify` argument that is no element", line);
                }
            }
            ty = self.step_ty(&ty, step, line)?;
        }
        Ok(())
    }

    /// The type of the place `step` names inside a place of type `ty`.
    fn step_ty(&mut self, ty: &Type, step: &At<'_>, line: usize) -> Result<Type, Gap> {
        match *step {
            At::Field(field, _) => self.field_ty(ty, field, line).inspect_err(|_| {
                self.refuse_field(ty, field, line);
            }),
            At::Index(_) => {
                // A user container's element is the place its `atSet` yields,
                // which only a store expanded at its projected step states
                // ([`Builder::store`]); elsewhere it is judged as the element
                // place it names.
                let next = match self.program.impls.place(ty, "atSet", self.proto.types()) {
                    Some((imp, f)) => vyrn_frontend::types::under_head(imp, ty, &f.ret),
                    None => self.elem_ty(ty, line)?,
                };
                // A map entry is no place: it reads as the `Option` a lookup
                // answers, which the leaf refuses.
                Ok(match self.by_entry(ty) {
                    true => Type::option(next),
                    false => next,
                })
            }
            At::Member(_) => gap("a member with no expansion as a place", line),
        }
    }

    /// The type of the place `steps` name inside a place of type `ty`.
    fn path_ty(&mut self, mut ty: Type, steps: &[Step], line: usize) -> Result<Type, Gap> {
        for step in steps {
            ty = self.step_ty(&ty, &step.at(), line)?;
        }
        Ok(ty)
    }

    /// Records the refusal of a path through `field` where the type of the
    /// place has none: the typed judgment's, which a field read has no node
    /// to state.
    fn refuse_field(&mut self, ty: &Type, field: &str, line: usize) {
        let decls = self.proto.types();
        let sp = self.body.speech();
        let refusal = match vyrn_frontend::types::resolve(ty, decls) {
            Type::Err => return,
            Type::Record(_) => {
                let ty = sp.ty(ty).to_string();
                rule!(NoField, ty, field)
            }
            Type::Enum(_) => {
                let ty = sp.ty(ty).to_string();
                rule!(FieldOnSum, field, ty)
            }
            other => {
                let ([other], []) = sp.say([&other], []);
                rule!(FieldOnNonRecord, field, other)
            }
        };
        self.body.mistyped.push(Said::line(line, refusal));
    }

    /// The place `name base..` as the reader wrote it, as the checker quotes it
    /// (`ps[0]`, `r.xs`): the root as [`Builder::written`] spells it.
    fn quoted(&self, name: &str, base: &[Step]) -> String {
        vyrn_frontend::project::path_text(self.written(name), base)
    }

    fn stmt(&mut self, s: &'a Stmt, out: &mut Vec<St>) -> Result<(), Gap> {
        let held = self.frame.held.len();
        let outer = std::mem::replace(&mut self.frame.stmt, s.id());
        let r = self.stmt_rows(s, out);
        self.frame.stmt = outer;
        self.frame.held.truncate(held);
        r?;
        match self.frame.owed.take() {
            Some((to, line)) => gap_d("an unbound check of a record refinement type", &to, line),
            None => Ok(()),
        }
    }

    /// The rows of `let name = value`, and the name in scope. `s` is the
    /// statement, which keys the binding's plan; `None` for a temp the builder
    /// binds itself ([`Builder::store_place`]).
    #[allow(clippy::too_many_arguments)]
    fn bind_let(
        &mut self,
        s: Option<&'a Stmt>,
        name: &str,
        value: &'a Expr,
        annotation: Option<&Type>,
        mutable: bool,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        if let Some(vty) = node_ty(self.own, value.id()) {
            let decls = self.proto.types();
            let refusal = match annotation {
                Some(t) if !vyrn_frontend::types::coercible(&vty, t, &self.reads()) => {
                    Some(rule!(InitMismatch, name, declared = t, vty))
                }
                _ if *vyrn_frontend::types::resolved(&vty, decls) == Type::Unit => {
                    Some(rule!(BindUnit, name))
                }
                _ => None,
            };
            let col = match s {
                Some(Stmt::Let { col, .. }) => *col,
                _ => 0,
            };
            self.body
                .mistyped
                .extend(refusal.map(|r| Said::at(line, col, r)));
        }
        let start = out.len();
        let ty = self.ty_of(value)?.into_owned();
        // A crossing gives the value to the type's constructor, and so does a name
        // this frame owns, which the `let` moves.
        let moved = match value {
            Expr::Var { name, .. } => (self.lookup(name)).is_some_and(|n| {
                let info = &self.body.names[n.index()];
                info.releases && !info.borrow
            }),
            _ => false,
        };
        let check = annotation.and_then(|t| match moved {
            true => vyrn_frontend::validate::required(&ty, t, self.proto.types())
                .filter(|d| !matches!(d.base, Type::Record(_)))
                .map(|d| d.name.clone()),
            false => self.checked(&ty, t, value),
        });
        // A `let mut left: Int64 = port` holds an `Int64`: a store into it
        // owes `Port`'s rule nothing.
        let base = |t: &&Type| {
            let decls = self.proto.types();
            let same = vyrn_frontend::types::resolved(&ty, decls)
                == vyrn_frontend::types::resolved(t, decls);
            mutable && check.is_none() && same
        };
        let ty = annotation.filter(base).cloned().unwrap_or(ty);
        let copied = check.is_none() && s.is_some_and(|s| self.copies(s, &ty));
        // Nothing may take module state: `let t = g`, `let t = consume g`
        // and `let t = consume g.f` bind a read of the place.
        let read = match value {
            Expr::Consume { place, .. } if self.in_module_state(place) => &**place,
            _ => value,
        };
        let global = self.in_module_state(read);
        let union = annotation.filter(|t| self.crosses(&ty, t));
        let operand = name.starts_with(vyrn_frontend::project::OPERAND);
        if check.is_none()
            && union.is_none()
            && !copied
            && (global || operand && moved || !matches!(read, Expr::Var { .. }))
            && is_place_read(read)
            && !self.forces(read)
        {
            let mark = self.frame.after.len();
            let place = self.place(read, out)?;
            let n = self.name(name, ty.clone(), false, line);
            if operand {
                self.body.names[n.index()].path = self.reader_path(read);
            }
            let rhs = Rhs::Read(place);
            self.body.names[n.index()].not_owned =
                self.report_reason(&rhs, &ty, false, false, self.lends(read));
            if std::ptr::eq(read, value) {
                self.spell_take(read, n);
            }
            self.note_read(n, &rhs);
            out.push(St::Let(n, rhs));
            self.release_receiver(read, out, true);
            self.drop_since(mark, out);
            self.enter(name.to_string(), n);
            self.keyed_binding(n, s, value);
            return Ok(());
        }
        // A crossing into a validated type is its constructor:
        // `let a: Age = n` is `let a = Age(n)`.
        let (rhs, ty) = match check {
            Some(to) => (self.check(&to, value, line, out)?, Type::Named(to.into())),
            None if copied => {
                let outer = std::mem::take(&mut self.frame.after);
                let rhs = self.copy_of(value, out);
                self.frame.after_of_rhs = std::mem::replace(&mut self.frame.after, outer);
                match union {
                    Some(to) => {
                        let t = self.temp(ty.clone(), line);
                        out.push(St::Let(t, rhs?));
                        let v = self.fit(Val::Name(t), Some(to), line, out)?;
                        (Rhs::Val(v), to.clone())
                    }
                    None => (rhs?, ty),
                }
            }
            None => match union.or(annotation.filter(|t| wider(&ty, t, self.proto.types()))) {
                Some(t) => {
                    let v = self.val(value, out)?;
                    let v = self.fit(v, Some(t), line, out)?;
                    let ty = match v {
                        Val::Name(m) => self.body.names[m.index()].ty.clone(),
                        Val::Lit(_) => ty,
                    };
                    (Rhs::Val(v), ty)
                }
                None => (self.rhs(value, out)?, ty),
            },
        };
        // A literal, or a nullary constructor: nothing allocated it.
        let static_value = match &rhs {
            Rhs::Val(Val::Lit(l)) => !matches!(l, Lit::Opaque(_)),
            _ if over_a_literal(&rhs) => true,
            Rhs::Call {
                kind: Callee::Ctor,
                args,
                callee,
                ..
            } if args.is_empty() => !self.ends_case(&ty, callee),
            Rhs::Val(Val::Name(m)) => {
                matches!(self.body.names[m.index()].not_owned, Some(NotOwned::Static))
            }
            _ => false,
        };
        // A lending call binds a borrow whatever its type says; the
        // `Rhs` does not carry that. A copy lends nothing.
        let lends = !copied && self.lends(value);
        let owned = !lends && self.owned_binding(&rhs, &ty, static_value, mutable);
        let reason = self.report_reason(&rhs, &ty, static_value, mutable, lends);
        if owned {
            self.loop_alias(&rhs, line)?;
        }
        // Not owned is not borrowed: static data and a heapless value
        // are nobody's borrow.
        let borrow = !owned && (lends || matches!(&rhs, Rhs::Val(v) if self.borrows(v)));
        let n = self.name(name, ty, owned, line);
        self.body.names[n.index()].borrow = borrow && self.body.names[n.index()].heap;
        self.body.names[n.index()].not_owned = reason;
        self.record_fields(n, value);
        // `let t = s` on a `read` parameter makes `t` a second name
        // for it, with its words.
        if let Rhs::Val(Val::Name(m)) = &rhs {
            if self.body.names[n.index()].borrow {
                self.body.names[n.index()].borrow_kind =
                    self.body.names[m.index()].borrow_kind.clone();
            }
        }
        self.bind(n, rhs, out);
        // The unnamed receiver of the part read: released after the
        // read where the plan says this frame owns it.
        if reads_a_part(value) {
            self.release_receiver(value, out, false);
        }
        self.ends_kept(&Val::Name(n), start, out);
        self.enter(name.to_string(), n);
        self.keyed_binding(n, s, value);
        Ok(())
    }

    /// Keys a name by the `let` that binds it. A temp with no statement is
    /// keyed by its value's node: the emitter tells a binding from an operand
    /// temporary by the key.
    fn keyed_binding(&mut self, n: Name, s: Option<&Stmt>, value: &Expr) {
        self.body.names[n.index()].value_col = start_col(value);
        self.body.names[n.index()].value_span = Span::of(value);
        match s {
            Some(s) => self.keyed_let(n, s),
            None => {
                self.keyed(n, value.id());
                self.body.names[n.index()].bound_by_let = true;
            }
        }
    }

    fn stmt_rows(&mut self, s: &'a Stmt, out: &mut Vec<St>) -> Result<(), Gap> {
        let sid = s.id();
        match s {
            Stmt::Let {
                name,
                value,
                line,
                ty: annotation,
                mutable,
                clause,
                ..
            } => {
                // The names the clause reads, before the binding shadows one.
                let names = clause.as_ref().map_or(Vec::new(), |c| self.clause_names(c));
                self.bind_let(
                    Some(s),
                    name,
                    value,
                    annotation.as_ref(),
                    *mutable,
                    *line,
                    out,
                )?;
                // A clause the checker refused states nothing.
                if let (Some(_), Some(n)) = (clause, self.lookup(name)) {
                    let typed: Vec<(String, Type)> = (names.iter())
                        .map(|(s, m)| (s.clone(), self.body.names[m.index()].ty.clone()))
                        .collect();
                    let (decls, orders) = (self.proto.types(), &self.program.orders);
                    let at = |j: usize| match j {
                        0 => Some(Val::Name(n)),
                        j => names.get(j - 1).map(|(_, m)| Val::Name(*m)),
                    };
                    let bound = &self.body.names[n.index()].ty;
                    let promise = Promise::of(s, Some(bound), self.bounds, &typed, decls, orders);
                    if let Some(p) = promise.ok().flatten().and_then(|p| p.with(&at)) {
                        self.body.promises.push((n, p));
                    }
                }
            }
            Stmt::Assign {
                name,
                value,
                line,
                id,
            } => {
                if !self.known(name, *line, |name| rule!(AssignUnknown, name)) {
                    return Ok(());
                }
                let to = match self.lookup(name) {
                    Some(n) => Some(self.body.names[n.index()].ty.clone()),
                    None => self.named_place(name, *line).ok().map(|(_, t)| t),
                };
                let vty = node_ty(self.own, value.id()).filter(|_| self.written);
                if let (Some(to), Some(vty)) = (&to, vty) {
                    if !vyrn_frontend::types::coercible(vty, to, &self.reads()) {
                        let name = self.written(name);
                        let refusal = rule!(AssignMismatch, name, to, vty);
                        self.body.mistyped.push(Said::at(*line, id.col(), refusal));
                    }
                }
                let n = self.lookup(name);
                // A crossing into a validated type is its constructor.
                let check = match &to {
                    Some(to) => self.checked(&*self.ty_of(value)?, to, value),
                    None => None,
                };
                if let (Some(n), None) = (n, &check) {
                    if self.accumulates(n, name, value, sid, out)? {
                        return Ok(());
                    }
                }
                self.frame.rebinding = true;
                let outer =
                    std::mem::replace(&mut self.frame.puts_back, put_back(value, name, [].iter()));
                self.frame.appends = (check.is_none() && self.frame.region == 0)
                    .then(|| appends_to(value, name, self.lookup(name).is_none(), [].iter()))
                    .flatten();
                let v = match check {
                    Some(to) => self.checked_temp(&to, value, *line, out).map(Val::Name),
                    None => self
                        .val(value, out)
                        .and_then(|v| self.fit(v, to.as_ref(), *line, out)),
                };
                self.frame.rebinding = false;
                self.frame.puts_back = outer;
                self.frame.appends = None;
                let mut v = v?;
                // `to` is the type of `n`'s slot, where `n` is a name.
                let ty = match (n, to) {
                    (Some(_), Some(to)) => to,
                    _ => self.ty_of(value)?.into_owned(),
                };
                // A slot that owns its value keeps owning: a borrow stored
                // into it is copied, as `let mut` binds one (`copies`), and
                // the store releases the old value. A `modify` parameter's
                // slot is the caller's, and the borrow's place is not. A
                // store of the slot's own name is not copied: the kernel
                // refuses `s = s` on a `modify` parameter, and a copy would
                // hide it.
                if let (Some(n), Val::Name(m)) = (n, &v) {
                    if self.slot_owns(n) && *m != n && self.body.names[m.index()].borrow {
                        let rhs = self.copy_rhs(v.clone(), value)?;
                        let t = self.temp(ty.clone(), *line);
                        self.bind(t, rhs, out);
                        v = Val::Name(t);
                    }
                }
                // The rule for a store to a name or module state: the plan
                // says whether it releases the old value. A value that
                // mentions the place may hand the old buffer back
                // (`xs = xs.push(v)`), so the release stands down, unless the
                // plan proved every mention a read argument that cannot hand
                // it back (`store_is_fresh`), or the value is a String
                // concatenation, which builds a fresh buffer (`s = s + x`).
                // The hand-back is read off the statement, so it is the
                // core's answer; the rest of what a store displaces is the
                // kernel's.
                let mentions = vyrn_frontend::ast::mentions_place(value, name);
                let fresh_str = self.fresh_str(&ty, value);
                let handed_back = mentions && !fresh_str && !self.store_is_fresh(value, name);
                let fresh = n.is_none() && self.fresh_state(name);
                let releases = !handed_back && !fresh && self.own.placed.stores.contains_key(&sid);
                // Module state owns what it holds and nothing may `consume`
                // it, so a store into one releases what it replaces whenever
                // that owns heap.
                let (place, owes) = match n {
                    None => (Place::Global(name.clone()), self.owns(&ty) && !fresh),
                    Some(n) => (Place::Name(n), self.slot_owns(n)),
                };
                // The hand-back comes before the place's obligation: a name
                // that owes no release still hands its buffer back, and the
                // word tells the two reasons apart.
                let old = if handed_back {
                    Old::Transferred
                } else if !owes {
                    Old::Nothing
                } else if releases {
                    Old::Released
                } else {
                    Old::Pending
                };
                out.push(St::Store {
                    place,
                    value: v,
                    old,
                    line: *line,
                    col: id.col(),
                    site: Site::Node(sid),
                    releases,
                    holes: if releases {
                        (self.own.placed.stores.get(&sid).cloned()).unwrap_or_default()
                    } else {
                        Vec::new()
                    },
                });
            }
            Stmt::Store {
                name,
                base,
                leaf,
                value,
                line,
                id,
            } => {
                let given = base.iter().chain([leaf]).find_map(|s| match s {
                    Step::Member(at) => Some(at),
                    _ => None,
                });
                if let Some(at) = given {
                    let Some(run) = self.program.expansions.stored(at) else {
                        return gap("a store through a member the checker did not expand", *line);
                    };
                    return run.stmts.iter().try_for_each(|s| self.stmt(s, out));
                }
                let known = match base.first().unwrap_or(leaf) {
                    Step::Field(..) => {
                        self.known(name, *line, |name| rule!(FieldAssignUnknown, name))
                    }
                    Step::Index(_) | Step::Member(_) => {
                        self.known(name, *line, |name| rule!(IndexAssignUnknown, name))
                    }
                };
                if !known {
                    return Ok(());
                }
                let steps = base.iter().chain([leaf]);
                self.frame.appends = (self.frame.region == 0)
                    .then(|| appends_to(value, name, self.lookup(name).is_none(), steps.clone()))
                    .flatten();
                let outer =
                    std::mem::replace(&mut self.frame.puts_back, put_back(value, name, steps));
                self.store(sid, name, base, leaf, value, *line, id.col(), out)?;
                self.frame.puts_back = outer;
                self.frame.appends = None;
            }
            Stmt::Return { value, line, id: _ } => {
                let vty = match value {
                    Some(e) => node_ty(self.own, e.id()),
                    None => Some(&Type::Unit),
                };
                if let (Some(vty), Some(ret), true) = (vty, &self.frame.ret, self.written) {
                    if !vyrn_frontend::types::coercible(vty, ret, &self.reads()) {
                        let refusal = rule!(ReturnMismatch, ret, vty);
                        self.body.mistyped.push(match value {
                            Some(e) => Said::of(*line, e, refusal),
                            None => Said::line(*line, refusal),
                        });
                    }
                }
                if let Some(e) = value {
                    if self.return_through(e, *line, out)? {
                        return Ok(());
                    }
                }
                let v = match (value, self.frame.ret.clone()) {
                    (Some(e), Some(r)) => Some(self.val_at(e, Some(&r), *line, out)?),
                    (Some(e), None) => Some(self.val(e, out)?),
                    (None, _) => None,
                };
                self.return_exit(v, sid, *line, out)?;
            }
            Stmt::Break { line, id: _ } => {
                if let Some(Some(u)) = self.frame.walks.last().cloned() {
                    self.release_unreached(&u, out);
                }
                self.edge_drops(sid, 0, out)?;
                self.drops_at(Exit::Break, sid, out)?;
                out.push(St::Break {
                    site: sid,
                    line: *line,
                });
            }
            Stmt::Continue { line, id: _ } => {
                self.drops_at(Exit::Continue, sid, out)?;
                out.push(St::Continue {
                    site: sid,
                    line: *line,
                });
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                line,
                id: _,
            } => {
                if let Some(holds) = self.decided(cond) {
                    return match (holds, else_block) {
                        (true, _) => self.block(then_block, out),
                        (false, Some(b)) => self.block(b, out),
                        (false, None) => Ok(()),
                    };
                }
                let c = self.condition(cond, "if", *line, out)?;
                let mut t = Vec::new();
                self.block(then_block, &mut t)?;
                self.edge_drops(sid, 0, &mut t)?;
                let mut e = Vec::new();
                if let Some(blk) = else_block {
                    self.block(blk, &mut e)?;
                }
                self.edge_drops(sid, 1, &mut e)?;
                out.push(St::If {
                    cond: c,
                    then: t,
                    els: e,
                    site: sid,
                });
            }
            Stmt::While {
                cond,
                invariant,
                body,
                line,
                id: _,
            } => {
                let invariant = (invariant.as_ref()).and_then(|e| self.invariant(e, body, *line));
                let mut l = Vec::new();
                let scope = self.frame.scope.len();
                let mut c = self.condition(cond, "while", *line, &mut l)?;
                // What the condition binds ends before the branch on it.
                let binds = |(_, n): &(String, Name)| self.body.names[n.index()].releases;
                if self.frame.scope[scope..].iter().any(binds) {
                    let res = self.temp(Type::Bool, *line);
                    l.push(stored_in(res, c, *line));
                    c = Val::Name(res);
                    self.drops_at(Exit::Block, sid, &mut l)?;
                    let body = std::mem::take(&mut l);
                    l.push(St::Block {
                        site: sid,
                        body,
                        memory: Memory::Around,
                    });
                }
                self.frame.scope.truncate(scope);
                // The condition's exit is a `break` keyed by the loop's node,
                // so the join after the loop states its drops (Rule N).
                let mut stop = Vec::new();
                self.edge_drops(sid, 0, &mut stop)?;
                stop.push(St::Break {
                    site: sid,
                    line: *line,
                });
                l.push(St::If {
                    cond: c,
                    then: Vec::new(),
                    els: stop,
                    site: NodeId::NONE,
                });
                self.frame.loop_marks.push(self.body.names.len());
                self.frame.walks.push(None);
                let r = self.block(body, &mut l);
                self.frame.walks.pop();
                self.frame.loop_marks.pop();
                r?;
                self.hoist_headers(&mut l, *line, out);
                out.push(St::Loop {
                    body: l,
                    site: sid,
                    invariant,
                    lanes: None,
                });
            }
            Stmt::ForIn {
                var,
                iter,
                body,
                line,
                turns,
                col: _,
                id: _,
            } => {
                let consuming = &(*turns == Turns::Consume);
                let mut ity = self.ty_of(iter)?.into_owned();
                if let Some(ends) = iter.as_range() {
                    return self.for_range(var, ends, ity, body, *line, sid, out);
                }
                let lanes =
                    vyrn_frontend::types::lanes_impl(&self.program.impls, &ity, self.proto.types());
                if let (Turns::AtOnce | Turns::Awaited, None)
                | (Turns::Borrow | Turns::Consume, Some(_)) = (turns, &lanes)
                {
                    let ([t], []) = self.body.speech().say([&ity], []);
                    let refusal = match turns {
                        Turns::AtOnce | Turns::Awaited => rule!(ParallelNeedsLanes, t),
                        _ => rule!(ForOverLanes, t),
                    };
                    self.body.mistyped.push(Said::of(*line, iter, refusal));
                    return gap("a loop over what it does not walk", *line);
                }
                if let Some((_, members)) = lanes {
                    let awaited = *turns == Turns::Awaited;
                    let run = (iter, ity, members);
                    return self.for_lanes(var, run, awaited, body, *line, sid, out);
                }
                // A user container's element is what its `nth` projection
                // yields. A `for` over a map walks a snapshot of its keys, the
                // array `m.keys()` hands back, so the body may store into it.
                let elem = self.elem_ty(&ity, *line).ok();
                let keys = elem.as_ref().and_then(|_| {
                    let decls = self.proto.types();
                    match &*vyrn_frontend::types::resolved(&ity, &decls) {
                        ref map_ty if let Some((k, v)) = map_ty.map_of() => {
                            Some((k.clone(), v.clone()))
                        }
                        _ => None,
                    }
                });
                let elem = match &keys {
                    Some((k, _)) => Some(k.clone()),
                    None => elem,
                };
                let projected = elem.is_none();
                let Some(ety) = elem.or_else(|| self.projected_elem(&ity)) else {
                    let t = vyrn_frontend::types::resolve(&ity, self.proto.types());
                    if t != Type::Err {
                        let ([t], []) = self.body.speech().say([&t], []);
                        let refusal = rule!(ForNeedsIterable, t);
                        self.body.mistyped.push(Said::of(*line, iter, refusal));
                    } else {
                        // What is wrong with the container says so itself.
                        self.val(iter, out)?;
                    }
                    return gap("a `for` over what no loop walks", *line);
                };
                if *consuming {
                    take_names_a_place(iter, &self.own.place_names, *line, true)?;
                }
                // `owner` is the name the element rule below asks about: the
                // named container where the loop borrows it.
                let mut owner = None;
                let it = match iter {
                    Expr::Var { name, .. } if self.lookup(name).is_some() => {
                        let n = self.lookup(name).unwrap();
                        let pulled = vyrn_frontend::types::resolved(&ity, &self.proto.types())
                            .stream_of()
                            .is_some();
                        if *consuming {
                            let t = self.temp(ity.clone(), *line);
                            out.push(St::Let(t, Rhs::Val(Val::Name(n))));
                            self.keyed(t, sid);
                            t
                        } else if pulled {
                            // A stream is pulled to its end and closed by the
                            // loop through its own name (below), so the loop
                            // takes it as `close` does.
                            self.consume_names_a_borrow(iter, *line, None)?;
                            n
                        } else {
                            // The loop reads the container through a borrow,
                            // so the kernel refuses a store over the name in
                            // the body (`ys = []` would free the buffer the
                            // loop still walks).
                            let t = self.borrow_name(iter, ity.clone(), *line);
                            if keys.is_none() {
                                owner = Some(n);
                                self.body.names[t.index()].walked = Some(Walk::For);
                            }
                            out.push(St::Let(t, Rhs::Read(Place::Name(n))));
                            t
                        }
                    }
                    _ if !*consuming && self.yields_a_place(iter) && !self.forces(iter) => {
                        // `for p in e.path`: the loop walks a container
                        // somebody else owns.
                        let place = self.place(iter, out)?;
                        // No drain encloses the receiver temporary, so it
                        // stays held and the judgment sees it.
                        self.frame.pending_receiver = None;
                        let t = self.borrow_name(iter, ity.clone(), *line);
                        if keys.is_none() {
                            self.body.names[t.index()].walked = Some(Walk::For);
                        }
                        out.push(St::Let(t, Rhs::Read(place)));
                        t
                    }
                    _ => {
                        match self.val(iter, out)? {
                            // The construct owns the temporary; the plan keys
                            // its release rows by the statement.
                            Val::Name(t) => {
                                self.keyed(t, sid);
                                t
                            }
                            // A String literal is static: its name owns nothing.
                            lit => {
                                let t = self.name("@lit", ity.clone(), false, *line);
                                out.push(St::Let(t, Rhs::Val(lit)));
                                t
                            }
                        }
                    }
                };
                // Whatever spelling brought the container here, the loop took
                // it, and a refusal about the take names the loop.
                if *consuming {
                    self.body.names[it.index()].for_consume = true;
                }
                let it = match keys {
                    Some((k, v)) => {
                        ity = Type::array(k.clone());
                        let snapshot = self.keys_of(Val::Name(it), (k, v), *line, out);
                        // A map the loop took is done with once its keys are copied.
                        if self.body.names[it.index()].releases {
                            self.body.names[it.index()].binding = None;
                            out.push(St::Drop(it, Site::None, 0, None));
                        }
                        self.keyed(snapshot, sid);
                        snapshot
                    }
                    None => it,
                };
                let streaming = vyrn_frontend::types::resolved(&ity, self.proto.types())
                    .stream_of()
                    .is_some();
                if streaming {
                    self.frame.stream_loops.push(it);
                    // The loop takes a stream it is handed unnamed.
                    if self.body.names[it.index()].is_temp() {
                        self.body.names[it.index()].for_consume = true;
                    }
                }
                // `for x in xs` walks a named index: the length read once
                // before the loop, and a counter from zero that steps right
                // after the element is read, so a `continue` needs no step. A
                // stream is pulled and has neither.
                let before = out.len();
                let counter = if streaming {
                    None
                } else {
                    let n = self.temp(Type::Int, *line);
                    let len = self.length_of(it, &ity, *line, out)?;
                    out.push(St::Let(n, len));
                    let i = self.temp(Type::Int, *line);
                    out.push(St::Let(i, Rhs::Val(Val::Lit(Lit::Int(0)))));
                    Some((n, i))
                };
                let mut l = Vec::new();
                // The `if .. else break` a `while` has at its top. Without it
                // the path after the `for` is dead to the judgment, and the
                // placer rewrote hole sets from the other join edge alone
                // (`std/vyx`'s `vyxMergeImports`).
                let (cond, index) = match counter {
                    Some((n, i)) => {
                        let c = self.temp(Type::Bool, *line);
                        l.push(St::Let(
                            c,
                            Rhs::Prim(
                                Op::Bin(BinOp::Lt),
                                vec![Val::Name(i), Val::Name(n)],
                                Some(Type::Bool),
                            ),
                        ));
                        (Val::Name(c), Val::Name(i))
                    }
                    // A stream is pulled: one call answers whether an element
                    // came, and its name stands for the element below.
                    None => {
                        let c = self.temp(Type::Bool, *line);
                        l.push(St::Let(
                            c,
                            Rhs::Call {
                                callee: "@pull".into(),
                                args: vec![(Arg::Val(Val::Name(it)), Capability::Modify)],
                                write_back: false,
                                kind: Callee::Reserved,
                                ret: Some(Type::Bool),
                                solved: Vec::new(),
                                targets: Vec::new(),
                                awaits: None,
                            },
                        ));
                        (Val::Name(c), Val::Name(c))
                    }
                };
                // The exit is a `break` keyed by the loop's node, as a
                // `while`'s is, so the join after the loop states its drops.
                let mut stop = Vec::new();
                self.edge_drops(sid, 0, &mut stop)?;
                stop.push(St::Break { site: sid, line: 0 });
                l.push(St::If {
                    cond,
                    then: Vec::new(),
                    els: stop,
                    site: NodeId::NONE,
                });
                // Each turn owns its element where the element type owns heap
                // and either the container is a stream (a pulled element has
                // no other owner), or the variable is handed on in the body
                // ([`last_owner`], `Cand::Elem`) out of an unnamed container
                // this frame owns. A named container outlives the loop, so
                // `for r in ns` only borrows; a lender's result is somebody
                // else's buffer.
                let ekey = body.id();
                let ic = &self.body.names[owner.unwrap_or(it).index()];
                let loops_alone = !ic.borrow && !ic.bound_by_let;
                // A projection yields a place in the container, never its own
                // element. A loop that takes its container owns each
                // element, which a `match` in the body may take apart.
                let owned = self.owns(&ety)
                    && !projected
                    && (streaming || loops_alone && (self.seed.contains(&ekey) || *consuming));
                // Where every element left through the variable, the
                // container's release frees the buffer alone, and nothing
                // where the elements lie in the value itself (`Array<T, N>`).
                // A wrong answer here frees somebody else's storage.
                let mut unreached = None;
                if owned && !streaming {
                    self.body.loop_buffers.push(sid);
                    let words = self.proto.must_use(&ety).then(|| {
                        let of =
                            vyrn_frontend::ast::place_path(iter).map_or("..".into(), |(_, p)| p);
                        (var.clone(), of)
                    });
                    unreached = counter.map(|(n, i)| Unreached {
                        it,
                        i,
                        n,
                        elem: ety.clone(),
                        line: *line,
                        words,
                    });
                }
                // Before the variable: each turn binds its own element, so it
                // may leave a join arm; the container, below the mark, may not.
                self.frame.loop_marks.push(self.body.names.len());
                let x = self.name(var, ety, owned, *line);
                self.body.names[x.index()].owns_part = owned;
                self.body.cands.push((ekey, x, Cand::Elem));
                // The container outlives the loop, so a refusal names the
                // variable as a loop variable, as the checker does. A projected
                // element is refused as the place it is: `consume` cannot hand
                // it over.
                if !*consuming && !projected && self.body.names[x.index()].borrow {
                    let of = vyrn_frontend::ast::place_path(iter)
                        .map(|(r, _)| r)
                        .unwrap_or_default();
                    self.body.names[x.index()].loop_var = Some(of);
                }
                // The variable has no node of its own; the body that binds it
                // keys it.
                self.keyed(x, ekey);
                let mut head = Vec::new();
                let place = match counter {
                    Some((_, i)) if projected => {
                        self.for_element(iter, &ity, it, i, *line, &mut head)?
                    }
                    _ => Place::Elem(Box::new(Place::Name(it)), index),
                };
                head.push(St::Let(x, Rhs::Read(place)));
                if let Some((_, i)) = counter {
                    self.step(i, &mut head);
                }
                let mark = self.frame.scope.len();
                self.enter(var.clone(), x);
                self.frame.walks.push(unreached);
                let r = self.block_with(body, head, &mut l);
                self.frame.walks.pop();
                self.frame.loop_marks.pop();
                r?;
                self.frame.scope.truncate(mark);
                // The rows that count the turns read the headers the loop does.
                let mut walk = out.split_off(before);
                walk.push(St::Loop {
                    body: l,
                    site: sid,
                    invariant: None,
                    lanes: None,
                });
                // A loop that takes its container leaves no header to read twice.
                if !*consuming {
                    self.hoist_headers(&mut walk, *line, out);
                }
                out.append(&mut walk);
                if streaming {
                    self.frame.stream_loops.pop();
                    // Pulled to its end or left by a `break`, the stream is
                    // closed here by its last owner, the loop. A binding's
                    // stream is always disposed of here, so a later use is a
                    // second disposal ([`Body::owes`]).
                    let owed = self.body.owes(it).is_some();
                    let held = self.body.names[it.index()].releases;
                    if held && (owed || self.taken_by_loop(it, sid)) {
                        out.push(St::Drop(it, Site::None, 0, None));
                    }
                } else if *consuming && self.taken_by_loop(it, sid) {
                    // The loop is the container's last owner and releases it,
                    // keyed by the loop so emitters read the judgment rather
                    // than the source's `consume`.
                    out.push(St::Drop(it, Site::Node(sid), 0, None));
                }
                self.drops_at(Exit::Scrutinee, sid, out)?;
            }
            Stmt::Drop { name, line, id: _ } => {
                let Some(n) = self.lookup(name) else {
                    self.body.unbound_drops.push((name.clone(), *line));
                    return Ok(());
                };
                // An ordinary drop inside a `region` too: `free` refuses an
                // arena block by its class word. A drop of a type that
                // declares its release runs that release, which walks no hole.
                let ty = &self.body.names[n.index()].ty;
                let whole = self.proto.declares_release(ty).is_some();
                let row = match whole {
                    true => Some(Vec::new()),
                    false => self.own.placed.drops.get(&sid).cloned(),
                };
                out.push(St::Drop(n, Site::Node(sid), *line, row));
            }
            Stmt::Expr(e, _) if self.optional_if_let(e, sid, out)? => {}
            Stmt::Expr(e, _) => {
                self.discard(e, sid, out)?;
                if matches!(e, Expr::Call { name, .. } if name == vyrn_frontend::loader::TURNS_LANDED)
                {
                    out.append(&mut self.frame.landing);
                }
            }
            // The arena owns only what `direct.rs`'s `arena_route` routes into
            // it, and the closing brace is the runtime's, so the body is an
            // ordinary block here.
            Stmt::Region { open, body, .. } => {
                if let Some(open) = open {
                    self.stmt(open, out)?;
                }
                let arena = u32::from(open.is_none());
                let undone = out
                    .last()
                    .is_some_and(|s| crate::attempts::opens(s).is_some());
                let outside = match undone {
                    true => self.body.names.len(),
                    false => self.frame.outside,
                };
                let around = std::mem::replace(&mut self.frame.outside, outside);
                self.frame.region += arena;
                let r = self.block(body, out);
                self.frame.region -= arena;
                self.frame.outside = around;
                r?;
                if let Some(St::Block { memory, .. }) = out.last_mut() {
                    *memory = match open {
                        None => Memory::Arena,
                        Some(_) => Memory::Placed,
                    };
                }
            }
        }
        Ok(())
    }

    /// Lowers `e` as a statement, of node `sid`: nothing takes its value, so a
    /// value it makes ends here and one it only names stays where it is.
    fn discard(&mut self, e: &'a Expr, sid: NodeId, out: &mut Vec<St>) -> Result<(), Gap> {
        // A part, or a name, takes nothing, and an unnamed receiver is released
        // whole.
        let named = matches!(e, Expr::Var { name, .. } if self.lookup(name).is_some());
        if named || (reads_a_part(e) && self.deferred_of(e).is_none()) {
            let mark = self.frame.after.len();
            let rhs = Rhs::Read(self.place(e, out)?);
            out.push(St::Do {
                rhs,
                line: e.line(),
                col: start_col(e),
                end: e.end(),
                site: sid,
            });
            if let Some((r, _, malloc)) = self.frame.pending_receiver.take() {
                self.drop_receiver(r, malloc, Vec::new(), out);
            }
            self.drop_since(mark, out);
            return Ok(());
        }
        let joins = matches!(e, Expr::Match { .. } | Expr::IfExpr { .. });
        let ty = self.ty_of(e).map_or(Type::Unit, Cow::into_owned);
        self.frame.unused = joins;
        let rhs = self.rhs(e, out)?;
        // A made layout is built in the place of a name.
        let made = matches!(
            rhs,
            Rhs::Make(..)
                | Rhs::Call {
                    kind: Callee::Ctor,
                    ..
                }
        );
        if !joins && (self.owns(&ty) || self.frame.owed.is_some() || made) {
            let owns = self.owns(&ty);
            let t = self.temp(ty, e.line());
            self.quote(t, e);
            self.body.names[t.index()].value_col = start_col(e);
            self.body.names[t.index()].value_span = Span::of(e);
            // A result that is part of an argument stays its owner's, and so
            // does module state read whole.
            let lent = self.lends(e) || matches!(&rhs, Rhs::Val(v) if self.borrows(v));
            if lent {
                let info = &mut self.body.names[t.index()];
                (info.releases, info.borrow) = (false, info.heap);
            }
            self.bind(t, rhs, out);
            let ends = !matches!(e, Expr::Call { name, .. } if self.never_returns(name));
            if owns && !lent && ends {
                out.push(St::Drop(t, Site::Node(sid), 0, None));
            }
        } else {
            // A bare value does nothing: a Unit `match` or `if` yields
            // a join no arm writes.
            if !matches!(rhs, Rhs::Val(_)) {
                out.push(St::Do {
                    rhs,
                    line: e.line(),
                    col: start_col(e),
                    end: e.end(),
                    site: sid,
                });
            }
            for t in std::mem::take(&mut self.frame.after_of_rhs) {
                out.push(St::Drop(t, Site::None, 0, None));
            }
        }
        Ok(())
    }

    /// Whether a call of `name` never returns: a stamped `panic`, or an intrinsic that
    /// answers `Never`.
    fn never_returns(&self, name: &str) -> bool {
        name == vyrn_frontend::ast::PANIC_AT
            || (self.program.intrinsics().iter()).any(|f| f.ret == Type::Never && f.name == name)
    }

    /// An interpolation `e`: one `@concat` row ([`Spec::Joins`]) that reads
    /// its pieces in written order. A hole that renders a `String` is that
    /// String, read and not copied. Every piece keys its release at
    /// `(@concat, 0)`, as the left operand of a String `+` does.
    fn join(&mut self, e: &'a Expr, pieces: &'a [Expr], out: &mut Vec<St>) -> Result<Rhs, Gap> {
        self.frame.drain += 1;
        let mut args = Vec::with_capacity(pieces.len());
        let from = self.frame.operands.len();
        for p in pieces {
            let p = match p {
                Expr::Call { name, args, .. } if name == "@str" => match args.as_slice() {
                    [s] if self.ty_of(s).is_ok_and(|t| {
                        vyrn_frontend::types::resolved(&t, self.proto.types()).is_string()
                    }) =>
                    {
                        s
                    }
                    _ => p,
                },
                _ => p,
            };
            let v = self.read_arg(p, out, OPERANDS, 0)?;
            self.operand((0, args.len()), p, &v, false, out.len());
            args.push((Arg::Val(v), Capability::Read));
        }
        self.in_order(from, [&mut args], out);
        self.frame.drain -= 1;
        Ok(Rhs::Call {
            callee: OPERANDS.into(),
            args,
            write_back: false,
            kind: Callee::Builtin,
            ret: self.produced(e),
            solved: Vec::new(),
            targets: Vec::new(),
            awaits: None,
        })
    }

    /// `s + a + b` on Strings that the statement stores back into `s`, a name or
    /// any other place: one `@strAppend` row that reads `s` and each part in
    /// written order. The store after it releases what `s` held, so the emitter
    /// may grow that buffer instead.
    fn str_append(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        let (mut pieces, mut first) = (Vec::new(), e);
        while let Expr::Binary { lhs, rhs, .. } = first {
            pieces.push(&**rhs);
            first = lhs;
        }
        pieces.push(first);
        self.frame.drain += 1;
        let mut args = Vec::with_capacity(pieces.len());
        let from = self.frame.operands.len();
        for p in pieces.into_iter().rev() {
            let v = self.read_arg(p, out, OPERANDS, usize::from(!args.is_empty()))?;
            self.operand((0, args.len()), p, &v, false, out.len());
            args.push((Arg::Val(v), Capability::Read));
        }
        self.in_order(from, [&mut args], out);
        self.frame.drain -= 1;
        Ok(Rhs::Call {
            callee: APPEND.into(),
            args,
            write_back: false,
            kind: Callee::Reserved,
            ret: Some(Type::string()),
            solved: Vec::new(),
            targets: Vec::new(),
            awaits: None,
        })
    }

    /// Whether the store value is a String concatenation, which builds a fresh
    /// buffer, so `s = s + x` displaces the old one rather than handing it
    /// back.
    fn fresh_str(&self, ty: &Type, value: &Expr) -> bool {
        vyrn_frontend::types::resolved(ty, self.proto.types()).is_string()
            && matches!(
                value,
                Expr::Binary {
                    op: vyrn_frontend::ast::BinOp::Add,
                    ..
                }
            )
    }

    /// What the store being built into a part of a place displaces. The
    /// write-back form (`p.xs.push(v)` is `p.xs = @push(p.xs, v)`) hands the
    /// part's own value back, as `xs = xs.push(v)` does for a name.
    fn old_for(&self, ty: &Type, releases: bool) -> Old {
        if !self.owns(ty) {
            Old::Nothing
        } else if self.frame.puts_back.is_some() {
            Old::Transferred
        } else if releases {
            Old::Released
        } else {
            // The kernel answers over the root, the one place a sub-place's
            // ownership can be read from.
            Old::Pending
        }
    }

    /// Releases the payload binders the kernel found still held where this
    /// arm ends. The first build states none, so [`crate::kernel::placement`]
    /// reports every held binder, and the second build reads the rows back
    /// out of [`Ownership::placed`].
    fn arm_frees(
        &mut self,
        site: NodeId,
        arm: u32,
        binds: &[Name],
        out: &mut Vec<St>,
    ) -> Vec<Name> {
        let mut frees: Vec<Name> = Vec::new();
        let Some(rows) = self.own.placed.arms.get(&(site, arm)).cloned() else {
            return frees;
        };
        for b in binds {
            let src = self.body.names[b.index()].source.clone();
            if let Some((_, holes)) = rows.iter().find(|(n, _)| *n == src) {
                self.body.names[b.index()].holes = holes.iter().map(|h| format!(".{h}")).collect();
                out.push(St::Drop(*b, Site::None, 0, None));
                frees.push(*b);
            }
        }
        frees
    }

    /// The rows a `return` or a `?` runs for every enclosing `for`, innermost
    /// first: the elements no turn reached, then the stream it walks, closed.
    fn leave_loops(&mut self, out: &mut Vec<St>) {
        for u in self.frame.walks.clone().iter().rev().flatten() {
            self.release_unreached(u, out);
        }
        for it in self.frame.stream_loops.iter().rev() {
            if self.body.names[it.index()].releases {
                out.push(St::Drop(*it, Site::None, 0, None));
            }
        }
    }

    /// Releases the elements of `u`'s container from its counter to its
    /// length, which no turn bound: the rows a `return`, a `?` or a `break`
    /// runs before its own. The element the turn bound is the body's.
    fn release_unreached(&mut self, u: &Unreached, out: &mut Vec<St>) {
        let c = self.temp(Type::Bool, u.line);
        let mut l = vec![
            St::Let(
                c,
                Rhs::Prim(
                    Op::Bin(BinOp::Lt),
                    vec![Val::Name(u.i), Val::Name(u.n)],
                    Some(Type::Bool),
                ),
            ),
            St::If {
                cond: Val::Name(c),
                then: Vec::new(),
                els: vec![St::Break {
                    site: NodeId::NONE,
                    line: 0,
                }],
                site: NodeId::NONE,
            },
        ];
        let e = self.temp(u.elem.clone(), u.line);
        if let Some((v, of)) = &u.words {
            self.body.names[e.index()].path = Some(v.clone());
            self.body.names[e.index()].unreached = Some(of.clone());
        }
        l.push(St::Let(
            e,
            Rhs::Read(Place::Elem(Box::new(Place::Name(u.it)), Val::Name(u.i))),
        ));
        self.step(u.i, &mut l);
        l.push(St::Drop(e, Site::None, 0, None));
        out.push(St::Loop {
            body: l,
            site: NodeId::NONE,
            invariant: None,
            lanes: None,
        });
    }

    /// Rule N: the drops one edge of a join owes.
    fn edge_drops(&mut self, join: NodeId, edge: u32, out: &mut Vec<St>) -> Result<(), Gap> {
        let Some(ers) = self.own.placed.edges.get(&join).cloned() else {
            return Ok(());
        };
        for row in ers.iter().filter(|r| r.edge == edge) {
            let EdgeRow {
                name, path, holes, ..
            } = row;
            // `d.line`: a sub-place the other edge took, released on this one
            // as a take into a temporary dropped at once, so the kernel sees
            // the hole.
            // The innermost of the spelling may be the arm's own binder.
            let owed = |n: &Name| self.body.names[n.index()].hides == row.hides;
            let Some(n) = self.bound_as(name).find(owed) else {
                return gap_d("an edge release of a name out of scope", name, 0);
            };
            let mut place = Place::Name(n);
            let mut ty = self.body.names[n.index()].ty.clone();
            for f in path {
                ty = self.field_ty(&ty, f, 0)?;
                place = Place::Field(Box::new(place), f.clone());
            }
            let at = Site::Edge(join, edge);
            if !path.is_empty() {
                let t = self.temp(ty, self.body.names[n.index()].line);
                // Spelled as the sub-place, so a reader gets the row's name.
                self.body.names[t.index()].source = format!("{name}.{}", path.join("."));
                out.push(St::Let(t, Rhs::Take(place)));
                out.push(St::Drop(t, at, 0, None));
            } else {
                // The row's own set, even when empty: the name's is what some
                // other edge took.
                let holes = holes.iter().map(|h| format!(".{h}")).collect();
                out.push(St::Drop(n, at, 0, Some(holes)));
            }
        }
        Ok(())
    }

    /// A store into `field` of the place `base`, which the reader wrote as
    /// `quoted`.
    #[allow(clippy::too_many_arguments)]
    fn set_field(
        &mut self,
        base: (Place, Type),
        quoted: &str,
        field: &str,
        value: &'a Expr,
        sid: NodeId,
        line: usize,
        col: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        self.field_store(&base.1, quoted, field, value, line)?;
        let (base, bty) = base;
        let fty = self.field_ty(&bty, field, line)?;
        let v = self.val_at(value, Some(&fty), line, out)?;
        let releases = self.own.placed.stores.contains_key(&sid);
        out.push(St::Store {
            place: Place::Field(Box::new(base), field.to_string()),
            value: v,
            old: self.old_for(&fty, releases),
            line,
            col,
            site: Site::Node(sid),
            releases,
            holes: if releases {
                (self.own.placed.stores.get(&sid).cloned()).unwrap_or_default()
            } else {
                Vec::new()
            },
        });
        Ok(())
    }

    /// The program's types as the body's module reads them.
    fn reads(&self) -> vyrn_frontend::types::Read<'_> {
        self.body.speech().reads(self.proto.types())
    }

    /// The rules of a store into `name.field`, as the reader wrote `name`, whose
    /// place has type `bty`: the place has the field, and the field takes the
    /// value. A root without the
    /// field is a refused gap. A validated record's field is `typed::stores`'s.
    fn field_store(
        &mut self,
        bty: &Type,
        name: &str,
        field: &str,
        value: &Expr,
        line: usize,
    ) -> Result<(), Gap> {
        let decls = self.proto.types();
        let fields = vyrn_frontend::types::record_fields(bty, decls);
        let refusal = match bty {
            Type::Err => return Ok(()),
            _ => match fields
                .as_ref()
                .map(|fs| fs.iter().find(|f| f.name == field))
            {
                None => rule!(NotRecordNoField, name, field),
                Some(None) => rule!(RecordNoField, name, field),
                Some(Some(f)) => {
                    let fty = &f.ty;
                    let Some(vty) = node_ty(self.own, value.id()) else {
                        return Ok(());
                    };
                    let validated = vyrn_frontend::types::ruled(fty, decls);
                    let fits = match validated {
                        true => vyrn_frontend::types::assignable(&vty, fty, &self.reads()),
                        false => vyrn_frontend::types::coercible(&vty, fty, &self.reads()),
                    };
                    if fits {
                        return Ok(());
                    }
                    let refusal = match validated {
                        true => rule!(FieldValidated, field, fty),
                        false => rule!(FieldMismatch, field, fty, vty),
                    };
                    self.body.mistyped.push(Said::of(line, value, refusal));
                    return Ok(());
                }
            },
        };
        self.body.mistyped.push(Said::line(line, refusal));
        gap("a store into a field its root has not", line)
    }

    /// The rules of a store into `name[index]`, as the reader wrote `name`,
    /// whose place has type `bty`: the place is a container, the index is its
    /// key type, and the element takes the value. A root that is no container is a refused gap.
    fn index_store(
        &mut self,
        bty: &Type,
        name: &str,
        index: &Expr,
        value: &Expr,
        line: usize,
    ) -> Result<(), Gap> {
        let decls = self.proto.types();
        let reads = self.reads();
        let coercible = |a: &Type, b: &Type| vyrn_frontend::types::coercible(a, b, &reads);
        let (ity, vty) = (node_ty(self.own, index.id()), node_ty(self.own, value.id()));
        let sp = self.body.speech();
        let mut shape = vyrn_frontend::types::resolve(bty, decls);
        let keyed = prelude::keyed(Role::IndexStore, &shape);
        let refusal = match keyed {
            _ if shape == Type::Err => None,
            Some((kp, vp)) if kp.names_entry() => {
                let (key, val) = (kp.take(&mut shape), vp.take(&mut shape));
                let k = ity.map(|t| vyrn_frontend::types::resolve(&t, decls));
                match (k, vty) {
                    // Both at their base, as a lookup takes its key.
                    (Some(k), _)
                        if k != Type::Err
                            && !coercible(&k, &vyrn_frontend::types::resolve(&key, decls)) =>
                    {
                        let ([key, k], []) = sp.say([&key, &k], []);
                        Some((rule!(MapStoreKey, name, key, k), index))
                    }
                    (_, Some(v)) if !coercible(&v, &val) => {
                        Some((rule!(MapStoreValue, name, val, v), value))
                    }
                    _ => None,
                }
            }
            _ => {
                let (key, elem) = match keyed {
                    Some((kp, ip)) => (kp.take(&mut shape), ip.take(&mut shape)),
                    None => match self.program.impls.place(bty, "atSet", self.proto.types()) {
                        Some((imp, f)) => (
                            (f.params.get(1)).map_or(Type::Int, |p| {
                                vyrn_frontend::types::under_head(imp, bty, &p.ty)
                            }),
                            vyrn_frontend::types::under_head(imp, bty, &f.ret),
                        ),
                        None => {
                            let ([other], []) = sp.say([&shape], []);
                            let refusal = rule!(IndexStoreNoContainer, name, other);
                            self.body.mistyped.push(Said::line(line, refusal));
                            return gap("a store into an element of what has none", line);
                        }
                    },
                };
                let i = ity.filter(|i| {
                    !coercible(i, &key) && *vyrn_frontend::types::resolved(i, decls) != Type::Err
                });
                match (i, vty) {
                    (Some(i), _) if key == Type::Int => {
                        let ([i], []) = sp.say([&i], []);
                        Some((rule!(ArrayIndexType, i), index))
                    }
                    (Some(i), _) => {
                        let ([key, i], []) = sp.say([&key, &i], []);
                        Some((rule!(IndexStoreKey, name, key, i), index))
                    }
                    (None, Some(v)) if !coercible(&v, &elem) => {
                        let ([elem, v], []) = sp.say([&elem, &v], []);
                        Some((rule!(ElementMismatch, name, elem, v), value))
                    }
                    _ => None,
                }
            }
        };
        self.body
            .mistyped
            .extend(refusal.map(|(r, at)| Said::of(line, at, r)));
        Ok(())
    }

    /// A store into the element or the entry of the place `base` at `index`, a
    /// part of the root `name` that the reader wrote as `quoted`. `whole` is
    /// the place `atSet` yields where `index` is a user container's own;
    /// without it, a user container below the root (`nested`) is a gap.
    #[allow(clippy::too_many_arguments)]
    fn index_set(
        &mut self,
        base: (Place, Type),
        name: &str,
        quoted: &str,
        index: &'a Expr,
        value: &'a Expr,
        sid: NodeId,
        nested: bool,
        whole: Option<Place>,
        line: usize,
        col: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        self.index_store(&base.1, quoted, index, value, line)?;
        let (base, bty) = base;
        let mut place = match whole {
            Some(p) => p,
            None if nested && self.projected(&bty) => {
                return gap("a user container below the root of a store", line);
            }
            None => {
                let at = match self.by_entry(&bty) {
                    true => self.val(index, out)?,
                    false => self.read_val(index, out)?,
                };
                match self.by_entry(&bty) {
                    true => Place::Key(Box::new(base), at),
                    false => Place::Elem(Box::new(base), at),
                }
            }
        };
        // A user container's element type is the value's.
        let ety = match self.elem_ty(&bty, line) {
            Ok(t) => t,
            Err(_) => self.ty_of(value)?.into_owned(),
        };
        // A crossing into a validated element is its constructor, proven or
        // not.
        let mark = out.len();
        let v = match self.checked(&self.ty_of(value)?.into_owned(), &ety, value) {
            Some(to) => Val::Name(self.checked_temp(&to, value, line, out)?),
            None => {
                let v = self.val(value, out)?;
                self.fit(v, Some(&ety), line, out)?
            }
        };
        // A key that owns heap is moved into the map by the store, so it is
        // read after the value; no copy of it exists to read before. Refused
        // where the value changes it, as a scalar index is read first.
        match (&place, index) {
            (Place::Key(_, Val::Name(k)), Expr::Var { name: key, .. })
                if self.owns(&self.body.names[k.index()].ty)
                    && crate::kernel::modifies(&out[mark..], Root::N(*k), "", &self.body.names) =>
            {
                let refusal = rule!(MapKeyChanged, name, key);
                self.body.refused.push(Said::of(line, index, refusal));
            }
            _ => self.pin(&mut place, mark, index, out),
        }
        let site = Site::Node(sid);
        let releases = self.own.placed.stores.contains_key(&sid);
        out.push(St::Store {
            place,
            value: v,
            old: self.old_for(&ety, releases),
            line,
            col,
            site,
            releases,
            holes: if releases {
                (self.own.placed.stores.get(&sid).cloned()).unwrap_or_default()
            } else {
                Vec::new()
            },
        });
        Ok(())
    }

    /// Whether a binding or module state answers `name`. Where none does,
    /// records the refusal `rule` states of the name.
    fn known(&mut self, name: &str, line: usize, rule: fn(DeclName) -> Rule) -> bool {
        if self.answers(name) {
            return true;
        }
        let refusal = rule(DeclName(name));
        self.body.refused.push(Said::line(line, refusal));
        false
    }

    /// The condition of an `if` or a `while`, read. A condition that is not
    /// Bool is refused; one typed `Err` is refused where its name is.
    fn condition(
        &mut self,
        cond: &'a Expr,
        word: &str,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        let t = self.ty_of(cond)?.into_owned();
        let bool = *vyrn_frontend::types::resolved(&t, self.proto.types()) == Type::Bool;
        if !bool && t != Type::Err {
            let ([t], []) = self.body.speech().say([&t], []);
            let refusal = rule!(ConditionNotBool, word, t);
            self.body.mistyped.push(Said::of(line, cond, refusal));
        }
        self.read_val(cond, out)
    }

    /// Whether the argument `a`, read as `v`, is a value of a built-in type that owns no
    /// heap and has no release, such as a number or a vector: a copy of one is as good as
    /// the one it copies, so a `consume` parameter leaves the caller's, as an element of a
    /// literal does. A written `consume n` gives it up. A record or a union moves, because
    /// its declaration may make it a right that is used once.
    fn copied_in(&self, a: &Expr, v: &Val) -> bool {
        let Val::Name(n) = v else { return false };
        let ty = &self.body.names[n.index()].ty;
        let declared = matches!(
            *vyrn_frontend::types::represented(ty, self.proto.types()),
            Type::Named(_) | Type::Record(_) | Type::Enum(_) | Type::Union(_)
        );
        !declared
            && !matches!(a, Expr::Consume { .. })
            && !self.proto.owns_heap(ty)
            && self.proto.linear_kind(ty).is_none()
    }

    /// The value of a condition over the const parameters alone, in an instance that
    /// solved them: the `if` it decides has one branch there. A condition that names none
    /// is the program's own text and stays.
    fn decided(&self, e: &Expr) -> Option<bool> {
        fn num(b: &Builder, e: &Expr, named: &mut bool) -> Option<i128> {
            match e {
                Expr::Int(n, _) => Some(i128::from(*n)),
                Expr::Var { .. } => match b.const_of(e)? {
                    Lit::Int(n) => {
                        *named = true;
                        Some(i128::from(n))
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        let mut named = false;
        let holds = match e {
            Expr::Var { .. } => match self.const_of(e)? {
                Lit::Bool(b) => {
                    named = true;
                    b
                }
                _ => return None,
            },
            Expr::Binary { op, lhs, rhs, .. } => {
                let (a, b) = (num(self, lhs, &mut named)?, num(self, rhs, &mut named)?);
                match op {
                    BinOp::Lt => a < b,
                    BinOp::LtEq => a <= b,
                    BinOp::Gt => a > b,
                    BinOp::GtEq => a >= b,
                    BinOp::Eq => a == b,
                    BinOp::NotEq => a != b,
                    _ => return None,
                }
            }
            _ => return None,
        };
        named.then_some(holds)
    }

    /// The constant a read of a const parameter no binding shadows is.
    fn const_of(&self, e: &Expr) -> Option<Lit> {
        let Expr::Var { name, .. } = e else {
            return None;
        };
        match self
            .consts
            .get(name)
            .filter(|_| self.lookup(name).is_none())?
        {
            Bound::Const(n) => Some(Lit::Int(n.constant()?.try_into().ok()?)),
            Bound::Bool(b) => Some(Lit::Bool(*b)),
            _ => None,
        }
    }

    fn answers(&self, name: &str) -> bool {
        self.lookup(name).is_some()
            || self.consts.contains_key(name)
            || !self.closed && self.program.globals.iter().any(|g| g.name == name)
    }

    /// The refusal of `e` where it names nothing: a variable no binding or
    /// module state answers, or `T?(..)` of an undeclared type.
    fn unknown_of(&self, e: &Expr) -> Option<Said> {
        match e {
            Expr::Var { name, line, id: _ } if !self.answers(name) => {
                let refusal = rule!(UnknownVariable, name = DeclName(name));
                Some(Said::of(*line, e, refusal))
            }
            Expr::TryConstruct { name, line, .. } if !self.proto.types().contains_key(name) => {
                Some(Said::of(*line, e, vyrn_frontend::sums::unknown_type(name)))
            }
            _ => None,
        }
    }

    /// The refusal of call `name(args)` by the receiver rule of `pop` and
    /// `swapRemove`: the array they shrink is growable, and its root is a
    /// `mut` name. A receiver that is no place, or whose root is not `mut`, is
    /// refused elsewhere (the checker's `mut_array_receiver`,
    /// [`crate::typed::stores`]).
    fn shrink_of(&self, name: &str, args: &[Expr], line: usize) -> Option<Said> {
        let shrinking = prelude::builtin(name).map(|b| b.shape());
        if !matches!(
            shrinking,
            Some(prelude::ShapeMap::DropsLast | prelude::ShapeMap::SwapsOut(_))
        ) {
            return None;
        }
        let (op, recv) = (&name[1..], args.first()?);
        let (_, root, _) = vyrn_frontend::parser::place_steps(recv)?;
        let mutable = match self.lookup(root) {
            Some(n) => self.body.names[n.index()].mutable,
            None => self
                .program
                .globals
                .iter()
                .any(|g| g.name == root && g.mutable),
        };
        // A variable is no typed node; a field or an element is.
        let ty = match recv {
            Expr::Var { .. } => self.named_place(root, line).ok().map(|(_, ty)| ty),
            _ => self.ty_of(recv).ok().map(Cow::into_owned),
        };
        let ty = ty.filter(|_| mutable)?;
        let resolved = vyrn_frontend::types::resolve(&ty, self.proto.types());
        let t = self.body.speech().ty(&resolved).to_string();
        let refusal = match resolved {
            Type::App(Head::Intrinsic(Intrinsic::Array), _)
            | Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _)
            | Type::Err => return None,
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), _) => rule!(ShrinkFixedArray, op, t),
            _ => rule!(ShrinkNeedsArray, op, t),
        };
        Some(Said::of(line, recv, refusal))
    }

    fn unknown_at(&mut self, e: &Expr) {
        self.body.refused.extend(self.unknown_of(e));
    }

    /// A name as a place: a binding of this body, or module state with its
    /// declared type.
    fn named_place(&self, name: &str, line: usize) -> Result<(Place, Type), Gap> {
        if let Some(n) = self.lookup(name) {
            return Ok((Place::Name(n), self.body.names[n.index()].ty.clone()));
        }
        match self.program.globals.iter().find(|g| &g.name == name) {
            Some(g) => match g
                .ty
                .clone()
                .or_else(|| node_ty(self.own, g.init.id()).cloned())
            {
                Some(t) => Ok((Place::Global(name.to_string()), t)),
                None => gap_d("a global the checker did not type", name, line),
            },
            None => gap("a place that is not a binding", line),
        }
    }

    /// Binds, once before the loop, the header of every heap container the
    /// loop `l` indexes and no row of it rebuilds ([`crate::kernel::writes`]),
    /// and points the loop's element and length reads at it. The container is
    /// a name, module state, or a field of one. The header is a borrow the
    /// loop walks, so the kernel keeps its alias. A heapless container is a
    /// value, read in place each turn. For module state, a call that stores
    /// into it counts as a write.
    fn hoist_headers(&mut self, l: &mut Vec<St>, line: usize, out: &mut Vec<St>) {
        let mut places = Vec::new();
        header_reads(l, None, &mut places);
        if places.is_empty() {
            return;
        }
        // A header an inner loop hoisted is hoisted again here, and the inner
        // borrow reads the outer one's parts.
        l.iter().flat_map(St::rows).for_each(|(s, _)| match s {
            St::Let(h, Rhs::Read(p))
                if self.body.names[h.index()].walked == Some(Walk::While) && fixed(p) =>
            {
                places.push(p.clone())
            }
            _ => {}
        });
        let mut read: Vec<(Root, String, Place)> = (places.into_iter())
            .map(|p| {
                let (r, fields) = crate::kernel::root(&p);
                (r, fields, p)
            })
            .collect();
        read.sort_unstable_by(|(a, pa, _), (b, pb, _)| {
            let by_root = match (a, b) {
                (Root::N(x), Root::N(y)) => x.cmp(y),
                (Root::G(x), Root::G(y)) => x.cmp(y),
                (Root::N(_), Root::G(_)) => std::cmp::Ordering::Less,
                (Root::G(_), Root::N(_)) => std::cmp::Ordering::Greater,
            };
            by_root.then_with(|| pa.cmp(pb))
        });
        read.dedup_by(|a, b| a.2 == b.2);
        let decls = self.proto.types();
        'read: for (r, fields, from) in read {
            let (mut ty, mut path, mut heap) = match &r {
                Root::N(n) => {
                    let info = &self.body.names[n.index()];
                    // A `for` reads the header of what it walks once already.
                    if binds(l, *n) || fields.is_empty() && info.walked == Some(Walk::For) {
                        continue;
                    }
                    let path = info.path.clone().unwrap_or_else(|| info.source.clone());
                    (info.ty.clone(), path, info.heap)
                }
                Root::G(g) => match self.named_place(g, line) {
                    Ok((Place::Global(_), ty)) => {
                        let heap = self.proto.owns_heap(&ty);
                        (ty, self.body.spelled(g).to_string(), heap)
                    }
                    _ => continue,
                },
            };
            for f in fields.split('.').skip(1) {
                let Ok(t) = self.field_ty(&ty, f, line) else {
                    continue 'read;
                };
                heap = self.proto.owns_heap(&t);
                path = format!("{path}.{f}");
                ty = t;
            }
            // Slots in place own no heap where their elements own none, and are walked
            // where they lie all the same.
            let walked = match &*vyrn_frontend::types::represented(&ty, &decls) {
                Type::App(Head::Intrinsic(Intrinsic::Array), _) => heap,
                Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => true,
                _ => false,
            };
            if !walked {
                continue;
            }
            // A write to what a `for` borrowed is one to its header.
            let lent = out.iter().rev().find_map(|s| match (s, &r) {
                (St::Let(t, Rhs::Read(p)), Root::N(n)) if t == n => Some(crate::kernel::root(p)),
                _ => None,
            });
            let lent = lent.map(|(r, at)| (r, format!("{at}{fields}")));
            let written = std::iter::once((r, fields)).chain(lent).any(|(r, fields)| {
                let (names, id) = (&self.body.names, self.body.id);
                crate::kernel::writes(l, r, &fields, names, id, &self.own.state_callees)
            });
            if written {
                continue;
            }
            let h = self.name("@borrow", ty, false, line);
            let info = &mut self.body.names[h.index()];
            (info.walked, info.path) = (Some(Walk::While), Some(path));
            info.borrow = true;
            header_reads(l, Some((&from, h)), &mut Vec::new());
            out.push(St::Let(h, Rhs::Read(from)));
        }
        self.hoist_tests(l, out);
    }

    /// Moves out of the loop `l` each test of a length it holds in a header, such as
    /// `far.length == 0`, and each `if` on one whose sides pick between such values.
    /// Neither traps and nothing in the loop moves what they read, so a container that
    /// keeps its elements in one of two arrays decides which one once.
    fn hoist_tests(&self, l: &mut Vec<St>, out: &mut Vec<St>) {
        let names = &self.body.names;
        let mut t = Tests::default();
        let header = |h: Name| names[h.index()].walked == Some(Walk::While) && !binds(l, h);
        for (s, _) in l.iter().flat_map(St::rows) {
            t.row(s, l, &header);
        }
        if t.moved.is_empty() {
            return;
        }
        take_rows(l, &mut |s| t.takes(s));
        // An `if` reads the one test; any other row keeps its own name for it.
        let mut read = QuickSet::default();
        each_row_mut(l, &mut |s| match s {
            St::If {
                cond: Val::Name(c), ..
            } => *c = t.same.get(c).copied().unwrap_or(*c),
            s => s.operands(&mut |v, _| {
                if let Val::Name(n) = v {
                    read.insert(*n);
                }
            }),
        });
        out.append(&mut t.moved);
        let mut again: Vec<_> = (t.same.into_iter())
            .filter(|(n, _)| read.contains(n))
            .collect();
        again.sort_unstable();
        out.extend((again.into_iter()).map(|(n, t)| St::Let(n, Rhs::Val(Val::Name(t)))));
    }

    /// The element place a `for` over the user container `it` reads at the
    /// counter `i`: its `place nth` stated at the site, as
    /// [`Builder::inlined`] states any projection.
    fn for_element(
        &mut self,
        iter: &Expr,
        ity: &Type,
        it: Name,
        i: Name,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Place, Gap> {
        if !self.program.expansions.is_shared() {
            return Ok(Place::Elem(Box::new(Place::Name(it)), Val::Name(i)));
        }
        let p = match self.program.expansions.for_element(
            &self.program.impls,
            self.proto.types(),
            ity,
            iter,
            line,
        ) {
            Ok(Some(p)) => p,
            Ok(None) => return gap("a `for` over a container with no `nth`", line),
            Err(e) => return gap_d("a projection this site cannot inline", &e, line),
        };
        let mark = self.frame.scope.len();
        self.frame
            .scope
            .push((vyrn_frontend::project::FOR_RECV.to_string(), it));
        self.frame
            .scope
            .push((vyrn_frontend::project::FOR_INDEX.to_string(), i));
        let r = self
            .prologue(&p.prologue, line, out)
            .and_then(|()| self.place(&p.place, out));
        self.frame.scope.truncate(mark);
        r
    }

    /// A call of `member`, a flattened member of an `impl` for `ty`, on `recv`, which
    /// answers how many turns a `for` over it takes.
    fn counted(&self, member: String, recv: Val, ty: &Type) -> Rhs {
        let solved = self.impl_args(&member, [Some(Cow::Borrowed(ty))], None, &[]);
        Rhs::Call {
            kind: (self.fn_id(&member).filter(|_| solved.is_some()))
                .map_or(Callee::Method, Callee::Fn),
            callee: member,
            args: vec![(Arg::Val(recv), Capability::Read)],
            write_back: false,
            ret: Some(Type::Int),
            solved: solved.unwrap_or_default(),
            targets: Vec::new(),
            awaits: None,
        }
    }

    /// The length a `for` over `it` walks to: a header read for a built-in
    /// container, the `Iterate` impl's `size` for a user one.
    fn length_of(
        &mut self,
        it: Name,
        ity: &Type,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let decls = self.proto.types();
        let field = |f: &str| Rhs::Read(Place::Field(Box::new(Place::Name(it)), f.to_string()));
        Ok(match vyrn_frontend::types::resolve(ity, &decls) {
            ref t if t.is_string() => field(prelude::BYTE_LENGTH),
            t if t.is_seq() || matches!(t, Type::App(Head::Intrinsic(Intrinsic::Map), _)) => {
                field(prelude::LENGTH)
            }
            _ => match vyrn_frontend::types::iterate_impl(
                &self.program.impls,
                ity,
                self.proto.types(),
            ) {
                Some((_, size, _)) => match self.plain(&size, ity) {
                    Some(e) => self.state_plain(&e, &Place::Name(it), line, out),
                    None => self.counted(size, Val::Name(it), ity),
                },
                None => return gap("a `for` over a container with no length", line),
            },
        })
    }

    /// `for var in a..b { body }`, the ends read once, in that order. The counter
    /// steps right after `var` takes it, so a `continue` needs no step, and it
    /// stops at `b`, so it never passes the type's last value.
    fn for_range(
        &mut self,
        var: &str,
        (a, b): (&'a Expr, &'a Expr),
        ty: Type,
        body: &'a Block,
        line: usize,
        sid: NodeId,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let mark = self.frame.after.len();
        let mut end = |me: &mut Self, e| -> Result<Name, Gap> {
            let v = me.read_val(e, out)?;
            let v = me.fit(v, Some(&ty), line, out)?;
            let n = me.temp(ty.clone(), line);
            out.push(St::Let(n, Rhs::Val(v)));
            Ok(n)
        };
        let i = end(self, a)?;
        let n = end(self, b)?;
        self.drop_since(mark, out);
        self.for_count(var, (i, n), ty, body, line, sid, None, out)
    }

    /// `parallel var in run { body }` over a value that implements `Lanes`: a count from 0 to
    /// what `turns`, its flattened member, answers, on as many threads as `jobs` does.
    #[allow(clippy::too_many_arguments)]
    fn for_lanes(
        &mut self,
        var: &str,
        (iter, ity, [turns, jobs]): (&'a Expr, Type, [String; 2]),
        awaited: bool,
        body: &'a Block,
        line: usize,
        sid: NodeId,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let mark = self.frame.after.len();
        let run = self.read_val(iter, out)?;
        let count = self.counted(turns, run.clone(), &ity);
        let most = self.counted(jobs, run, &ity);
        let jobs = self.temp(Type::Int, line);
        out.push(St::Let(jobs, most));
        let n = self.temp(Type::Int, line);
        out.push(St::Let(n, count));
        let i = self.temp(Type::Int, line);
        out.push(St::Let(i, Rhs::Val(Val::Lit(Lit::Int(0)))));
        self.drop_since(mark, out);
        self.for_count(
            var,
            (i, n),
            Type::Int,
            body,
            line,
            sid,
            Some((jobs, awaited)),
            out,
        )
    }

    /// The loop of [`Builder::for_range`] from the value of `i` up to that of `n`. Its
    /// turns may run at once, on as many threads as `jobs` holds, where that is given.
    #[allow(clippy::too_many_arguments)]
    fn for_count(
        &mut self,
        var: &str,
        (i, n): (Name, Name),
        ty: Type,
        body: &'a Block,
        line: usize,
        sid: NodeId,
        jobs: Option<(Name, bool)>,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let mut l = Vec::new();
        let c = self.temp(Type::Bool, line);
        let test = Rhs::Prim(
            Op::Bin(BinOp::Lt),
            vec![Val::Name(i), Val::Name(n)],
            Some(Type::Bool),
        );
        l.push(St::Let(c, test));
        let mut stop = Vec::new();
        self.edge_drops(sid, 0, &mut stop)?;
        stop.push(St::Break { site: sid, line: 0 });
        l.push(St::If {
            cond: Val::Name(c),
            then: Vec::new(),
            els: stop,
            site: NodeId::NONE,
        });
        self.frame.loop_marks.push(self.body.names.len());
        let x = self.name(var, ty.clone(), false, line);
        let mut head = vec![St::Let(x, Rhs::Val(Val::Name(i)))];
        self.step(i, &mut head);
        let mark = self.frame.scope.len();
        self.enter(var.to_string(), x);
        self.frame.walks.push(None);
        let around = self.frame.at_once;
        // A device that runs a loop inside a turn runs the turn.
        let waited = jobs.is_some_and(|(_, a)| a) || around.is_some_and(|(_, a)| a);
        if jobs.is_some() {
            let mark = self.frame.loop_marks.last();
            self.frame.at_once = mark.map(|m| (*m, waited));
        }
        let r = self.block_with(body, head, &mut l);
        self.frame.at_once = around;
        self.frame.walks.pop();
        self.frame.loop_marks.pop();
        self.frame.scope.truncate(mark);
        r?;
        let before = out.len();
        self.hoist_headers(&mut l, line, out);
        let held = match jobs {
            Some(_) => self.totals(&mut l, line, before, out),
            None => Vec::new(),
        };
        out.push(St::Loop {
            body: l,
            site: sid,
            invariant: None,
            lanes: jobs.map(|(jobs, _)| Lanes {
                awaited: waited,
                turn: x,
                counter: i,
                count: n,
                jobs,
            }),
        });
        let mut give = Vec::new();
        for c in held {
            let v = self.temp(c.ty.clone(), line);
            give.push(St::Let(v, Rhs::Read(crate::totals::element(&c))));
            give.push(St::Store {
                place: c.place,
                value: Val::Name(v),
                old: Old::Nothing,
                line,
                col: 0,
                site: Site::None,
                releases: false,
                holes: Vec::new(),
            });
        }
        match jobs {
            Some((_, true)) => self.frame.landing = give,
            _ => out.extend(give),
        }
        self.drops_at(Exit::Scrutinee, sid, out)
    }

    /// Puts each total of the loop over `l` that is no element into an array of its own
    /// ([`crate::totals::cells`]), which rows at `at` of `out` make: the borrows of what the
    /// loop walks stay next to it.
    fn totals(&mut self, l: &mut Vec<St>, line: usize, at: usize, out: &mut Vec<St>) -> Vec<Cell> {
        let mut reads = crate::lanes::reads_of(&self.body.names, out);
        reads.extend(crate::lanes::reads_of(&self.body.names, l));
        let mut names = std::mem::take(&mut self.body.names);
        let held = crate::totals::cells(
            &mut names,
            &reads,
            &self.body.params,
            l,
            // A loop whose turns run at once around this one holds the totals from outside it.
            self.frame.at_once.map_or(0, |(mark, _)| mark),
            &mut |names, said, ty| {
                names.push(NameInfo {
                    mutable: true,
                    ..NameInfo::plain(said, ty, line)
                });
                Name((names.len() - 1) as u32)
            },
        );
        self.body.names = names;
        let mut made = Vec::new();
        for c in &held {
            let v = self.temp(c.ty.clone(), line);
            made.push(St::Let(v, Rhs::Read(c.place.clone())));
            made.push(St::Let(c.array, Rhs::Make(Ctor::Array, vec![Val::Name(v)])));
        }
        out.splice(at..at, made);
        held
    }

    /// `i = i + 1`, for the counter of a `for`.
    fn step(&mut self, i: Name, out: &mut Vec<St>) {
        let NameInfo { line, ty, .. } = &self.body.names[i.index()];
        let (line, ty) = (*line, ty.clone());
        let t = self.temp(ty.clone(), line);
        out.push(St::Let(
            t,
            Rhs::Prim(
                Op::Bin(BinOp::Add),
                vec![Val::Name(i), Val::Lit(Lit::Int(1))],
                Some(ty),
            ),
        ));
        out.push(St::Store {
            place: Place::Name(i),
            value: Val::Name(t),
            old: Old::Nothing,
            line,
            col: 0,
            site: Site::None,
            releases: false,
            holes: Vec::new(),
        });
    }

    fn projected_elem(&self, ity: &Type) -> Option<Type> {
        let (imp, nth) = self.program.impls.place(ity, "nth", self.proto.types())?;
        Some(vyrn_frontend::types::under_head(imp, ity, &nth.ret))
    }

    /// Whether a projection answers for `ty`'s element place.
    fn projected(&self, ty: &Type) -> bool {
        self.program
            .impls
            .place(ty, "atSet", self.proto.types())
            .is_some()
    }

    /// The type arguments of a call to `f`, a function `imp` flattened, on a
    /// receiver of type `recv`, in `f`'s order: the impl head's parameters
    /// solved against the receiver. Empty for a function with none; `None`
    /// where the program declares no `f` or the receiver leaves a parameter
    /// unsolved.
    fn impl_args<'t>(
        &self,
        f: &str,
        args: impl IntoIterator<Item = Option<Cow<'t, Type>>>,
        ret: Option<&Type>,
        checked: &[(String, Bound)],
    ) -> Option<Vec<(String, Bound)>> {
        self.member_args(f, args, ret, checked, None)
    }

    /// [`Builder::impl_args`] of a static member, whose call has no receiver:
    /// `on` is what the type it is called on fixes.
    fn member_args<'t>(
        &self,
        f: &str,
        args: impl IntoIterator<Item = Option<Cow<'t, Type>>>,
        ret: Option<&Type>,
        checked: &[(String, Bound)],
        on: Option<&QuickMap<String, Bound>>,
    ) -> Option<Vec<(String, Bound)>> {
        let (_, g) = self.declared(f)?;
        if g.type_params.is_empty() {
            return Some(Vec::new());
        }
        let mut subst = crate::member_args(g, args, ret, checked, self.proto.types());
        subst.extend(
            on.into_iter()
                .flatten()
                .map(|(p, b)| (p.clone(), b.clone())),
        );
        crate::solve_consts(g, &self.program.impls, self.proto.types(), &mut subst);
        (g.type_params.iter())
            .map(|p| Some((p.name.clone(), subst.get(&p.name)?.clone())))
            .collect()
    }

    /// The first function the program declares under `name`, with its row.
    fn declared(&self, name: &str) -> Option<(FnId, &'a Function)> {
        self.fns.declared(self.program, name)
    }

    fn fn_id(&self, name: &str) -> Option<FnId> {
        self.declared(name).map(|(id, _)| id)
    }

    fn by_entry(&self, ty: &Type) -> bool {
        let decls = self.proto.types();
        prelude::by_entry(&vyrn_frontend::types::resolved(ty, &decls))
    }

    fn field_ty(&self, ty: &Type, field: &str, line: usize) -> Result<Type, Gap> {
        let decls = self.proto.types();
        match &*vyrn_frontend::types::resolved(ty, &decls) {
            Type::Record(fields) => fields
                .iter()
                .find(|f| f.name == field)
                .map(|f| f.ty.clone())
                .ok_or(Gap {
                    what: "a field the record does not have",
                    detail: field.to_string(),
                    line,
                    rule: None,
                }),
            t if let Some(of) = prelude::column(t, field) => Ok(Type::array(of.clone())),
            _ => gap("a field of a non-record", line),
        }
    }

    fn elem_ty(&self, ty: &Type, line: usize) -> Result<Type, Gap> {
        let decls = self.proto.types();
        let t = vyrn_frontend::types::resolved(ty, &decls);
        match (t.elem().or(t.stream_of()), &*t) {
            (Some(e), _) => Ok(e.clone()),
            // A `for` over a String yields each byte as an `Int64`, the
            // checker's type; `s[i]` is a `UInt8` and never reaches here.
            (None, t) if t.is_string() => Ok(Type::Int),
            (None, t) => match prelude::keyed(Role::IndexStore, t) {
                Some((_, item)) => Ok(item.of(t)),
                None => gap_d("an element of a non-container", &t.to_string(), line),
            },
        }
    }

    /// Whether a construct owns the boxes its binders come out of
    /// ([`St::Switch`]'s `owns`): it took a named scrutinee, or it switches
    /// on a value the frame made. A branch may yield a part of another value, and the
    /// value `v` it made is then a borrow.
    fn owns_boxes(&self, e: &'a Expr, site: NodeId, (v, consuming): (&Val, bool)) -> bool {
        // A value the frame releases whole after the construct, or after the last
        // read of what the construct lent, frees its boxes then.
        let whole = || self.ty_of(e).is_ok_and(|t| self.kept_whole(&t));
        let made = || self.made_scrutinee(e) && !self.borrows(v);
        consuming || made() && !self.seed.contains(&site.made()) && !whole()
    }

    /// Whether the frame made the value a construct switches on: anything but
    /// a name, a place or a call that hands one of them back. `m[k]` on a `Map` is a place: its `Option<V>`
    /// borrows the entry, so its binders borrow too (#463).
    fn made_scrutinee(&self, e: &'a Expr) -> bool {
        use vyrn_frontend::ast::place_path;
        use vyrn_frontend::project::element_path;
        place_path(e).is_none()
            && element_path(e, &self.own.place_names).is_none()
            && !self.lends(e)
    }

    /// The scrutinee of a `match`, `if let` or `?`: the value it switches on,
    /// and whether the construct consumed it.
    fn scrutinee(
        &mut self,
        e: &'a Expr,
        construct: NodeId,
        takes: Takes,
        rebuilds: bool,
        out: &mut Vec<St>,
    ) -> Result<(Val, bool), Gap> {
        let (v, consuming) = self.scrutinee_val(e, construct, takes, out)?;
        if consuming && !rebuilds {
            self.takes_apart(e)?;
        }
        Ok((v, consuming))
    }

    /// Refuses the pattern on `e`, which it takes, where another module declares
    /// the release of the value or of a case it may be.
    fn takes_apart(&self, e: &'a Expr) -> Result<(), Gap> {
        let module = self.body.file.as_deref();
        let Some(t) = self.proto.released_elsewhere(&*self.ty_of(e)?, module) else {
            return Ok(());
        };
        let text = match e {
            Expr::Consume { place, .. } => {
                vyrn_frontend::ast::place_path(place).map(|(_, p)| format!("consume {p}"))
            }
            _ => vyrn_frontend::ast::place_path(e).map(|(_, p)| p),
        };
        let text = text.unwrap_or_else(|| "match".to_string());
        self.taken_apart(&text, &t, (e.line(), start_col(e)))
    }

    /// Whether a pattern on a value of `ty` takes it only by a written `consume`:
    /// the value, or a case it may be, declares its release, which runs unless
    /// the source says that the parts go elsewhere.
    fn kept_whole(&self, ty: &Type) -> bool {
        self.proto.released_whole(ty, &|_| true).is_some()
    }

    /// Refuses `text`, spelled from `at` (line, column), which takes apart a
    /// value of `t`, a type another module declares the release of
    /// ([`vyrn_frontend::declared::hole_walk`]).
    fn taken_apart<T>(&self, text: &str, t: &Type, at: (usize, usize)) -> Result<T, Gap> {
        let t = self.body.speech().ty(t).to_string();
        let what = format!("`{text}`");
        let d = crate::rules::refusal(at.0, rule!(TakenApart, what, t), Vec::new());
        refused(match at.1 {
            0 => d,
            col => d.at(col, col + text.len() - 1),
        })
    }

    /// [`Builder::scrutinee`]'s value, and whether the construct takes it.
    fn scrutinee_val(
        &mut self,
        e: &'a Expr,
        construct: NodeId,
        takes: Takes,
        out: &mut Vec<St>,
    ) -> Result<(Val, bool), Gap> {
        if !matches!(e, Expr::Var { .. }) && is_place_read(e) {
            // A field or an element: the construct borrows it, and its
            // binders borrow what they name. A key's temporary (`m[k()]`) ends
            // with the read, before an arm can leave the function; a receiver
            // this frame owns outlives the arms that borrow it.
            let mark = self.frame.after.len();
            let v = self.read_val(e, out)?;
            let read = self.frame.after.split_off(mark);
            for t in read {
                match self.body.names[t.index()].arg_drop {
                    Some(_) => self.frame.after.push(t),
                    None => out.push(St::Drop(t, Site::None, 0, None)),
                }
            }
            return Ok((v, false));
        }
        match e {
            Expr::Var { name, .. } if self.lookup(name).is_some() => {
                let n = self.lookup(name).unwrap();
                // A release's receiver is read here: only `consume` takes it.
                if !self.takes_scrutinee(n, takes) || self.body.released == Some(n) {
                    return Ok((Val::Name(n), false));
                }
                // Recorded as a candidate; only a site [`last_owner`] seeded
                // takes it.
                self.body.cands.push((construct, n, Cand::Switch));
                if !self.seed.contains(&construct) || self.body.names[n.index()].borrow {
                    return Ok((Val::Name(n), false));
                }
                let t = self.temp(self.body.names[n.index()].ty.clone(), e.line());
                out.push(St::Let(t, Rhs::Val(Val::Name(n))));
                self.named_as(t, Some(n));
                self.keyed(t, construct);
                Ok((Val::Name(t), true))
            }
            Expr::Consume { place, line, id } => match &**place {
                Expr::Var { name, .. } => {
                    let Some(n) = self.lookup(name) else {
                        // `consume` of module state: the same read and refusal.
                        let v = self.global_read(place, name, *line, out)?;
                        if let Val::Name(t) = v {
                            self.keyed(t, construct);
                        }
                        return Ok((v, false));
                    };
                    // The one whole take of a release's receiver: the switch
                    // takes it itself, and any other take of it is refused.
                    if self.body.released == Some(n) {
                        return Ok((Val::Name(n), true));
                    }
                    self.uncopy_name(place, n, (*line, id.col()));
                    let t = self.temp(self.body.names[n.index()].ty.clone(), *line);
                    out.push(St::Let(t, Rhs::Val(Val::Name(n))));
                    self.named_as(t, Some(n));
                    self.keyed(t, construct);
                    Ok((Val::Name(t), self.taken_by(t, construct)))
                }
                _ => {
                    let Val::Name(t) = self.take_prefix(place, id.col(), *line, out)? else {
                        return gap("a `consume` of a literal", *line);
                    };
                    self.keyed(t, construct);
                    Ok((Val::Name(t), self.taken_by(t, construct)))
                }
            },
            _ => {
                let outer = self.frame.scrutinee.replace(e.id());
                let v = self.val(e, out);
                self.frame.scrutinee = outer;
                match v? {
                    Val::Name(t) => {
                        self.keyed(t, construct);
                        let whole = self.kept_whole(&self.body.names[t.index()].ty);
                        Ok((Val::Name(t), !whole && self.taken_by(t, construct)))
                    }
                    Val::Lit(l) => Ok((Val::Lit(l), false)),
                }
            }
        }
    }

    /// Whether this construct is a candidate to take its named scrutinee:
    /// every owned, heap-owning named scrutinee of a `match` is, and
    /// [`last_owner`] decides which construct is its last owner. A part is a
    /// candidate while it is still a borrow: the first build takes nothing, so
    /// only the second knows whether the `match` around it took the whole.
    ///
    /// Too wide an answer is a refusal, never a double free: the take is
    /// stated in the core, so the kernel refuses a later read.
    fn takes_scrutinee(&self, n: Name, takes: Takes) -> bool {
        let info = &self.body.names[n.index()];
        let owned = match takes {
            Takes::Never => false,
            // A `modify` parameter leaves only by a written `consume`.
            Takes::Last => info.releases && !info.borrow && !info.is_modify_param(),
            Takes::Part => self.owns(&info.ty),
        };
        let read = self.frame.reading.contains(&n) || n.index() < self.frame.outside;
        owned && info.heap && !read && !self.kept_whole(&info.ty)
    }

    /// Whether the construct took the temporary `t` it owns: the payloads
    /// moved into the arms' binders and the boxes were freed there. Where it
    /// did not, the binders borrowed and the value is released whole. Records
    /// the candidate; only a site [`last_owner`] seeded takes.
    /// A value that is a borrow in the first build may be the frame's in the second
    /// ([`Cand::Elem`]), so the candidate is recorded for both.
    fn taken_by(&mut self, t: Name, construct: NodeId) -> bool {
        self.body.cands.push((construct, t, Cand::Switch));
        self.body.names[t.index()].releases && self.seed.contains(&construct)
    }

    /// [`Builder::taken_by`] at a `for`: whether the loop is the last owner of
    /// its container, so it releases it where it ends ([`Cand::Loop`]).
    fn taken_by_loop(&mut self, it: Name, sid: NodeId) -> bool {
        self.body.cands.push((sid, it, Cand::Loop));
        self.seed.contains(&sid)
    }

    /// Which tag a pattern tests for, in the scrutinee's variant list. `??`'s
    /// pair names a tag: 1 succeeds and 0 fails, for every sum.
    fn arm_test(&self, p: &Pattern, rt: &Type, line: usize) -> Result<Test, Gap> {
        let Pattern::Variant(v, ..) = p else {
            return Ok(match p {
                Pattern::Wild(_) | Pattern::Other => Test::Else,
                _ => Test::Tag(u64::from(matches!(p, Pattern::Success(_)))),
            });
        };
        let Type::Enum(variants) = rt else {
            return gap("a variant pattern on a non-enum", line);
        };
        match variants.iter().position(|x| x.name == *v) {
            Some(at) => Ok(Test::Tag(at as u64)),
            None => gap("a variant the enum does not have", line),
        }
    }

    /// Refuses a `match` whose arms do not take each variant of `sty` once:
    /// a tag twice, or, with no default arm, a variant no arm takes. A
    /// `match` with no arm also gets a `trap` ahead of the switch, so the
    /// kernel never joins a switch no edge leaves. A refusal sits on `m`, the
    /// `match`. The default arm of a `match` that takes `on` binds no payload,
    /// so it releases `on` first where a variant left to it owns one.
    fn covers(
        &mut self,
        arms: &mut [Arm],
        on: Option<&Val>,
        rt: &Type,
        m: &Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<(), Gap> {
        let Type::Enum(variants) = rt else {
            return gap("a variant pattern on a non-enum", line);
        };
        if arms.is_empty() {
            out.push(St::Trap);
        }
        let mut taken = vec![false; variants.len()];
        for a in arms.iter() {
            if let Test::Tag(t) = a.test {
                let Some(seen) = taken.get_mut(t as usize) else {
                    return gap("a variant the enum does not have", line);
                };
                if *seen {
                    let v = self.body.speech().name(&variants[t as usize].name);
                    self.body
                        .refused
                        .push(Said::of(line, m, rule!(DuplicateArm, v)));
                    return Ok(());
                }
                *seen = true;
            }
        }
        let nest = match m {
            Expr::Match { nest, .. } => nest.as_deref(),
            _ => None,
        };
        let wild = wild_arm(m);
        let rest = arms.iter_mut().find(|a| a.test == Test::Else);
        if let Some(rest) = rest.filter(|_| wild.is_none()) {
            if nest.is_some_and(|n| n.leaves) && !ends(&rest.body, true) {
                (self.body.refused).push(Said::of(line, m, rule!(LetElseFalls)));
            }
            let mut left = variants.iter().zip(&taken).filter(|(_, t)| !**t);
            match on {
                Some(Val::Name(n)) => {
                    if left.any(|(v, _)| v.payload.iter().any(|p| self.owns(p))) {
                        rest.body.insert(0, St::Drop(*n, Site::None, 0, None));
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        let left = variants.iter().zip(&taken).find(|(_, t)| !**t);
        let left = left.map(|(v, _)| self.body.speech().name(&v.name).to_string());
        let refusal = match (left, wild) {
            (Some(v), Some(_)) => rule!(WildListed, v = within(m, &v)),
            (Some(v), None) => rule!(MissingVariant, v = within(m, &v)),
            (None, Some(_)) => rule!(PatternUnreached),
            (None, None) => return Ok(()),
        };
        self.body.refused.push(Said::of(line, m, refusal));
        Ok(())
    }

    /// [`Builder::covers`] of the `match` `m` on a scalar of type `sty`, whose base
    /// is `rt`. A type whose rule lists its values, or a `Bool`, has an arm for
    /// each and no `_`; any other ends in a `_`.
    fn covers_literals(&mut self, m: &Expr, sty: &Type, rt: &Type, line: usize) {
        let Expr::Match { arms, .. } = m else { return };
        let mut taken: Vec<&Values> = Vec::new();
        let mut twice = None;
        // A range may take a part of another, which two single values never do.
        let mut ranged = false;
        let mut dead = false;
        for a in arms {
            if let Pattern::Literals(ls, _) = &a.pattern {
                for l in ls {
                    ranged |= matches!(l, Values::Range(..));
                    let span = l.span().filter(|_| ranged);
                    dead |= span.is_some_and(|s| Values::gap(s, taken.iter().copied()).is_none());
                    match taken.contains(&l) {
                        true => twice = twice.or(Some(l)),
                        false => taken.push(l),
                    }
                }
            }
        }
        let all = match sty {
            Type::Named(n) => (self.proto.types().get(n.as_str()))
                .and_then(|d| vyrn_frontend::types::predicate_literals(d.predicate.as_ref()?, rt)),
            _ => None,
        };
        let all = all.or_else(|| {
            (*rt == Type::Bool).then(|| vec![Literal::Bool(true), Literal::Bool(false)])
        });
        let left = match &all {
            Some(all) => {
                let one = all.iter().map(|l| Values::One(l.clone()));
                Some({ one }.find(|l| !taken.iter().any(|t| t.covers(l))))
            }
            None if ranged => (self.window(sty, rt)).map(|w| Values::gap(w, taken.into_iter())),
            None => None,
        };
        let wild = wild_arm(m);
        let early = wild.is_some_and(|at| at + 1 < arms.len());
        let els = arms.last().is_some_and(|a| a.pattern == Pattern::Other);
        let refusal = match (left, wild) {
            _ if twice.is_some() => {
                rule!(DuplicateArm, v = twice.expect("the guard's").to_string())
            }
            _ if dead => rule!(PatternUnreached),
            _ if els => return,
            _ if early => rule!(PatternUnreached),
            (Some(Some(l)), Some(_)) if all.is_some() => {
                rule!(WildListed, v = within(m, &l.to_string()))
            }
            (Some(None), Some(_)) => rule!(PatternUnreached),
            (Some(Some(l)), None) => rule!(MissingLiteral, v = within(m, &l.to_string())),
            (None, None) => {
                let ([sty], []) = self.body.speech().say([sty], []);
                rule!(MatchOpen, sty, v = within(m, "_"))
            }
            (Some(None), None) | (_, Some(_)) => return,
        };
        (self.body.refused).push(Said::of(line, m, refusal));
    }

    /// The first and the last integer a value of type `sty` may be, whose base is
    /// `rt`: its rule's bounds within the base's. `None` for what is no integer.
    fn window(&self, sty: &Type, rt: &Type) -> Option<(i128, i128)> {
        let (lo, end) = crate::model::bounds(rt).filter(|_| *rt != Type::Bool)?;
        let rule = match sty {
            Type::Named(n) => self.proto.types().get(n.as_str()),
            _ => None,
        };
        let rule = rule.and_then(|d| d.predicate.as_ref());
        // A rule's bound is an `Int64`, which spells no upper half of a `UInt64`.
        let rule = rule.filter(|_| end <= 1 << 63);
        let (min, max) = rule.map_or((None, None), |r| vyrn_frontend::types::predicate_bounds(r));
        let (min, max) = (min.map(i128::from), max.map(i128::from));
        Some((
            lo.max(min.unwrap_or(lo)),
            (end - 1).min(max.unwrap_or(end - 1)),
        ))
    }

    /// Lowers the `match` `m` on a scalar as the `if` chain that compares it with
    /// each arm's literals in turn, so a proof reads an arm as it reads a branch.
    /// The last arm takes what is left. With `ret`, a `return`'s line,
    /// each arm ends in the return; without it each stores its value in the name
    /// this answers.
    fn match_literals(
        &mut self,
        m: &'a Expr,
        ret: Option<usize>,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let Expr::Match {
            scrutinee,
            arms,
            line,
            ..
        } = m
        else {
            return gap("a scalar `match` that is none", m.line());
        };
        let unused = std::mem::take(&mut self.frame.unused);
        let line = *line;
        let ty = self.ty_of(m)?.into_owned();
        let sty = self.ty_of(scrutinee)?.into_owned();
        let rt = vyrn_frontend::types::resolve(&sty, self.proto.types());
        let mid = m.id();
        self.covers_literals(m, &sty, &rt, line);
        let res = match ret {
            None => Some(self.temp(ty.clone(), line)),
            Some(_) => None,
        };
        let on = self.compared(scrutinee, mid, out)?;
        let outer = self.body.names.len();
        let held = self.frame.held.len();
        let mut yields = Vec::new();
        let mut chain = Vec::new();
        for (i, arm) in arms.iter().enumerate() {
            let mut test = Vec::new();
            let cond = match &arm.pattern {
                Pattern::Literals(ls, at) if i + 1 < arms.len() => {
                    Some((self.takes_one(&on, &rt, ls, line, &mut test), at.0))
                }
                _ => None,
            };
            self.frame.held.truncate(held);
            let mut body = Vec::new();
            let alias = self.frame.scope.len();
            self.alias(&arm.alias);
            let mark = self.frame.scope.len();
            match (&arm.body, res) {
                (ArmBody::Expr(e), _) if unused => self.discard(e, e.id(), &mut body)?,
                (ArmBody::Expr(e), Some(res)) => {
                    let v = self.val(e, &mut body)?;
                    let v = self.fit(v, Some(&ty), line, &mut body)?;
                    if let Some(a) = self.alias_out(e, &v, outer) {
                        self.frame.loop_aliased.insert(res, a);
                    }
                    yields.push(v.clone());
                    body.push(stored_in(res, v, line));
                }
                (ArmBody::Expr(e), None) => {
                    let at = ret.expect("no result, so a return");
                    let v = self.arm_value(e, at, &mut body)?;
                    self.drops_at(Exit::Scrutinee, mid, &mut body)?;
                    self.return_exit(Some(v), e.id(), at, &mut body)?;
                }
                (ArmBody::Block(b), _) => self.block(b, &mut body)?,
            }
            if let Some((_, site)) = cond {
                self.edge_drops(site, 0, &mut body)?;
            }
            // What the arm's value binds ends at the edge that runs it, which
            // for the last arm is stated below.
            let binds = self.frame.scope.split_off(mark);
            self.frame.scope.truncate(alias);
            chain.push((test, cond, body, binds));
        }
        let mark = self.frame.scope.len();
        let mut rest = Vec::new();
        for (mut test, cond, body, binds) in chain.into_iter().rev() {
            let Some((cond, site)) = cond else {
                rest = body;
                self.frame.scope.extend(binds);
                continue;
            };
            self.edge_drops(site, 1, &mut rest)?;
            self.frame.scope.truncate(mark);
            test.push(St::If {
                cond,
                then: body,
                els: rest,
                site,
            });
            rest = test;
        }
        let at = out.len();
        out.extend(rest);
        let Some(res) = res else {
            return Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Trapped))));
        };
        self.join_borrows(res, &yields, (at, outer), mid, out);
        self.drops_at(Exit::Scrutinee, mid, out)?;
        Ok(Rhs::Val(Val::Name(res)))
    }

    /// Lowers the `match` `m` on a record as its one arm, whose binders read the
    /// fields of a place, or take them out of a value the construct owns. A tuple
    /// written there is not built: each binder is of its part, read where it is a
    /// place, as a `match` on that part alone reads it. An `else`
    /// under it never runs, so it is not lowered. With `ret`, a `return`'s line,
    /// the arm ends in the return; without it the arm stores its value in the name
    /// this answers.
    fn match_record(
        &mut self,
        m: &'a Expr,
        ret: Option<usize>,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let Expr::Match {
            scrutinee,
            arms: _,
            line,
            ..
        } = m
        else {
            return gap("a record `match` that is none", m.line());
        };
        let unused = std::mem::take(&mut self.frame.unused);
        let (line, mid) = (*line, m.id());
        let sty = self.ty_of(scrutinee)?.into_owned();
        let Some((arm, binds)) = self.record_arm(m, &sty, line) else {
            out.push(St::Trap);
            return Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Trapped))));
        };
        let ty = self.ty_of(m)?.into_owned();
        let res = match ret {
            None => Some(self.temp(ty.clone(), line)),
            Some(_) => None,
        };
        let parts = match &**scrutinee {
            Expr::StructLit { name, fields, .. } if name == TUPLE => Some(fields),
            _ => None,
        };
        let from = match parts {
            Some(_) => None,
            None => Some(self.apart(scrutinee, mid, out)?),
        };
        let made = self.reads_made(scrutinee);
        let whole = match &from {
            Some((Place::Name(t), _)) if made => Some(*t),
            _ => None,
        };
        let outer = self.body.names.len();
        let held = self.frame.held.len();
        let mark = self.frame.scope.len();
        let mut body = Vec::new();
        let fields = vyrn_frontend::types::case_fields(&sty, self.proto.types());
        for (i, (b, f)) in binds.iter().zip(fields).enumerate() {
            let (rhs, owned) = match (&from, parts.map(|ps| &ps[i].1)) {
                (_, Some(e)) if is_place_read(e) && !self.forces(e) => {
                    (Rhs::Read(self.place(e, &mut body)?), false)
                }
                (_, Some(e)) => {
                    let v = self.val_at(e, Some(&f.ty), line, &mut body)?;
                    (Rhs::Val(v), self.owns(&f.ty))
                }
                (None, None) => return gap("a record `match` of no parts", line),
                (Some(_), None) if b.name == "_" => continue,
                (Some((from, takes)), None) => {
                    let place = Place::Field(Box::new(from.clone()), f.name);
                    let owns = self.owns(&f.ty);
                    match *takes && (owns || self.kept_whole(&sty)) {
                        true => (Rhs::Take(place), owns),
                        false => (Rhs::Read(place), false),
                    }
                }
            };
            let reason = self.report_reason(&rhs, &f.ty, false, false, false);
            let at = if b.line == 0 { line } else { b.line };
            let n = self.name(b.name.as_str(), f.ty, owned, at);
            self.body.names[n.index()].not_owned = reason;
            self.keyed(n, b.id());
            self.bind(n, rhs, &mut body);
            self.enter(b.name.clone(), n);
            // The binder holds the part now, as a `let` does.
            self.frame.held.truncate(held);
        }
        self.alias(&arm.alias);
        let mut yielded = None;
        match (&arm.body, res) {
            (ArmBody::Expr(e), _) if unused => self.discard(e, e.id(), &mut body)?,
            (ArmBody::Expr(e), Some(res)) => {
                let v = self.val(e, &mut body)?;
                let v = self.fit(v, Some(&ty), line, &mut body)?;
                if let Some(a) = self.alias_out(e, &v, outer) {
                    self.frame.loop_aliased.insert(res, a);
                }
                yielded = Some(v.clone());
                body.push(stored_in(res, v, line));
            }
            (ArmBody::Expr(e), None) => {
                let at = ret.expect("no result, so a return");
                let v = self.arm_value(e, at, &mut body)?;
                self.drops_at(Exit::Scrutinee, mid, &mut body)?;
                self.return_exit(Some(v), e.id(), at, &mut body)?;
            }
            (ArmBody::Block(b), _) => self.block(b, &mut body)?,
        }
        self.drops_at(Exit::Block, mid, &mut body)?;
        self.frame.held.truncate(held);
        self.frame.scope.truncate(mark);
        let at = out.len();
        out.push(St::Block {
            site: mid,
            body,
            memory: Memory::Around,
        });
        let Some(res) = res else {
            return Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Trapped))));
        };
        self.join_borrows(res, yielded.as_slice(), (at, outer), mid, out);
        self.drops_at(Exit::Scrutinee, mid, out)?;
        self.ends_whole(whole, res, scrutinee.id(), out)?;
        Ok(Rhs::Val(Val::Name(res)))
    }

    /// The arm of the `match` `m` on the record `sty` that runs, and its
    /// binders. `None` where no arm names the record, which is refused, as is
    /// each arm past the first.
    fn record_arm(
        &mut self,
        m: &'a Expr,
        sty: &Type,
        line: usize,
    ) -> Option<(&'a vyrn_frontend::ast::MatchArm, &'a [Binder])> {
        let Expr::Match { arms, .. } = m else {
            return None;
        };
        let v = match vyrn_frontend::types::decl_name(sty) {
            Some(name) => self.body.speech().name(name).to_string(),
            None => "(..)".to_string(),
        };
        let mut found = None;
        let mut refusal = None;
        for a in arms {
            let fault = match (&a.pattern, found) {
                (Pattern::Variant(_, binds, _), None) => {
                    found = Some((a, &binds[..]));
                    continue;
                }
                (Pattern::Variant(..), Some(_)) => rule!(DuplicateArm, v = v.as_str()),
                (Pattern::Wild(_), Some(_)) => rule!(PatternUnreached),
                (Pattern::Wild(_), None) => rule!(WildListed, v = within(m, &v)),
                _ => continue,
            };
            refusal.get_or_insert(fault);
        }
        if found.is_none() {
            refusal.get_or_insert(rule!(MissingVariant, v = within(m, &v)));
        }
        (self.body.refused).extend(refusal.map(|r| Said::of(line, m, r)));
        found
    }

    /// The place whose fields the `match` `m` on the record `e` binds, and
    /// whether the binders take them: a value the frame makes gives its parts
    /// up, as does a payload the patterns around this one took. Any other name or
    /// place is read.
    fn apart(&mut self, e: &'a Expr, m: NodeId, out: &mut Vec<St>) -> Result<(Place, bool), Gap> {
        let mut root = e;
        loop {
            root = match root {
                Expr::Field { expr, .. } => expr,
                Expr::Call { name, args, .. } if name == "@at" && args.len() == 2 => &args[0],
                _ => break,
            };
        }
        if let (Expr::Var { name, .. }, true) = (root, is_place_read(e)) {
            let part = name.starts_with('@') && std::ptr::eq(root, e);
            let taken = part
                && self
                    .lookup(name)
                    .map(|n| &self.body.names[n.index()])
                    .is_some_and(|i| i.releases && !self.kept_whole(&i.ty));
            return Ok((self.place(e, out)?, taken));
        }
        let outer = self.frame.scrutinee.replace(e.id());
        let v = self.val(e, out);
        self.frame.scrutinee = outer;
        match v? {
            Val::Name(mut t) => {
                // `consume p` is the name `p`, which keeps its own key.
                if self.body.names[t.index()].binding.is_some() {
                    let taken = self.temp(self.ty_of(e)?.into_owned(), e.line());
                    out.push(St::Let(taken, Rhs::Val(Val::Name(t))));
                    self.named_as(taken, Some(t));
                    t = taken;
                }
                self.keyed(t, m);
                let info = &self.body.names[t.index()];
                let written = matches!(e, Expr::Consume { .. });
                let taken = info.releases && (written || !self.kept_whole(&info.ty));
                if taken {
                    self.takes_apart(e)?;
                }
                Ok((Place::Name(t), taken))
            }
            Val::Lit(_) => gap("a record that is a literal", e.line()),
        }
    }

    /// The value a `match` on a scalar compares, read once: a name or a place is
    /// borrowed, and a value the frame makes is released after the construct.
    fn compared(&mut self, e: &'a Expr, m: NodeId, out: &mut Vec<St>) -> Result<Val, Gap> {
        if is_place_read(e) {
            return self.read_val(e, out);
        }
        let outer = self.frame.scrutinee.replace(e.id());
        let v = self.val(e, out);
        self.frame.scrutinee = outer;
        let v = v?;
        if let Val::Name(t) = v {
            self.keyed(t, m);
        }
        Ok(v)
    }

    /// Whether one of `ls` takes `on`, a value of the scalar `rt`, tested until one
    /// does.
    fn takes_one(
        &mut self,
        on: &Val,
        rt: &Type,
        ls: &[Values],
        line: usize,
        out: &mut Vec<St>,
    ) -> Val {
        let [l, more @ ..] = ls else {
            return Val::Lit(Lit::Bool(false));
        };
        if more.is_empty() {
            return self.takes(on, rt, l, line, out);
        }
        let res = self.temp(Type::Bool, line);
        let cond = self.takes(on, rt, l, line, out);
        let mut els = Vec::new();
        let v = self.takes_one(on, rt, more, line, &mut els);
        els.push(stored_in(res, v, line));
        out.push(St::If {
            cond,
            then: vec![stored_in(res, Val::Lit(Lit::Bool(true)), line)],
            els,
            site: NodeId::NONE,
        });
        Val::Name(res)
    }

    /// Whether `l` takes `on`: an `==`, or `lo <= on && on <= hi` as an `if` lowers
    /// it, without a side every value of `rt` is on.
    fn takes(&mut self, on: &Val, rt: &Type, l: &Values, line: usize, out: &mut Vec<St>) -> Val {
        let res = self.temp(Type::Bool, line);
        let test = |op, n: &Literal| {
            let vals = vec![on.clone(), Val::Lit(lit_of_literal(n))];
            Rhs::Prim(Op::Bin(op), vals, Some(Type::Bool))
        };
        let (lo, hi) = match l {
            Values::One(l) => {
                out.push(St::Let(res, test(BinOp::Eq, l)));
                return Val::Name(res);
            }
            Values::Range(lo, hi) => (*lo, *hi),
        };
        let above = test(BinOp::GtEq, &Literal::Int(lo));
        let below = test(BinOp::LtEq, &Literal::Int(hi));
        let (min, end) = crate::model::bounds(rt).unwrap_or(crate::model::WORD);
        if lo == min || hi == end - 1 {
            out.push(St::Let(res, if lo == min { below } else { above }));
            return Val::Name(res);
        }
        let first = self.temp(Type::Bool, line);
        out.push(St::Let(first, above));
        let last = self.temp(Type::Bool, line);
        out.push(St::If {
            cond: Val::Name(first),
            then: vec![St::Let(last, below), stored_in(res, Val::Name(last), line)],
            els: vec![stored_in(res, Val::Lit(Lit::Bool(false)), line)],
            site: NodeId::NONE,
        });
        Val::Name(res)
    }

    /// Makes a refusal about the value `a ?? b` hands on quote it as `a`, the
    /// scrutinee the reader wrote.
    fn name_success(&mut self, p: &Pattern, binds: &[Name], mut scrutinee: &Expr) {
        let (Pattern::Success(_), [n]) = (p, binds) else {
            return;
        };
        // Only a borrow of heap is ever refused.
        let info = &self.body.names[n.index()];
        if info.borrow && self.owns(&info.ty) {
            // A call that hands its argument back is that argument.
            while let Expr::Call { name, args, .. } = scrutinee {
                match args.first() {
                    Some(of) if vyrn_frontend::movecheck::hands_back(name) => scrutinee = of,
                    _ => break,
                }
            }
            self.body.names[n.index()].path = self.reader_path(scrutinee);
        }
    }

    /// Binds a pattern's names: owned binders when the match consumed its
    /// scrutinee, borrowed places otherwise. `from` is the scrutinee's name
    /// where the construct did not consume it: a binder over a borrow carries
    /// the borrow's kind, so `match o { Some(v) => take(v) }` over a `read`
    /// parameter is refused.
    #[allow(clippy::too_many_arguments)]
    fn bind_pattern(
        &mut self,
        p: &Pattern,
        sty: &Type,
        rt: &Type,
        consuming: bool,
        line: usize,
        from: Option<Name>,
        out: &mut Vec<St>,
    ) -> Result<Vec<Name>, Gap> {
        let decls = self.proto.types();
        // Each binder with its type, its node and the line it is spelled on.
        let (payloads, variant): (Vec<(String, Type, NodeId, usize)>, String) = match p {
            Pattern::Literals(..) => return gap("a literal pattern on a non-scalar", line),
            Pattern::Fields(_) => return gap("a pattern the checker refused", line),
            Pattern::Wild(_) | Pattern::Other => (Vec::new(), String::new()),
            // `??`'s pair names a tag: variant 1 succeeds, 0 fails.
            Pattern::Success(n) | Pattern::Failure(n) => match rt {
                Type::Enum(vs) if vs.len() == 2 => {
                    let at = usize::from(matches!(p, Pattern::Success(_)));
                    let ps = vs[at]
                        .payload
                        .first()
                        .map(|t| vec![(n.name.clone(), t.clone(), n.id(), n.line)])
                        .unwrap_or_default();
                    (ps, vs[at].name.clone())
                }
                _ => return gap("a `??` pattern on a scrutinee with no two tags", line),
            },
            Pattern::Variant(v, names, _) => match rt {
                Type::Enum(variants) => {
                    let Some(var) = variants.iter().find(|x| x.name == *v) else {
                        return gap("a variant the enum does not have", line);
                    };
                    if var.payload.len() != names.len() {
                        return gap("a variant pattern with the wrong arity", line);
                    }
                    let ps = names
                        .iter()
                        .zip(var.payload.iter().cloned())
                        .map(|(n, t)| (n.name.clone(), t, n.id(), n.line))
                        .collect();
                    (ps, var.name.clone())
                }
                _ => return gap("a variant pattern on a non-enum", line),
            },
        };
        let mut binds = Vec::new();
        for (i, (name, ty, key, at)) in payloads.into_iter().enumerate() {
            let owned = consuming && self.owns(&ty);
            let t = vyrn_frontend::types::resolved(&ty, &decls);
            let layout = matches!(
                &*t,
                Type::Record(_) | Type::Enum(_) | Type::App(Head::Intrinsic(Intrinsic::Map), _)
            ) || t.is_seq();
            // A binder a desugar made is spelled nowhere: the match's line.
            let n = self.name(&name, ty, owned, if at == 0 { line } else { at });
            self.body.names[n.index()].owns_part = owned;
            // The placer keys a binder's exit rows (a `return`, `break` or
            // `continue` inside the arm) by this address. Keyed owned or not:
            // the first build takes nothing, so the second build's rows need
            // a name to land on; [`Builder::drops_at`] skips a borrowed one.
            self.keyed(n, key);
            if !owned && !consuming {
                if let Some(m) = from {
                    if let Some(k) = self.body.names[m.index()].borrow_kind.clone() {
                        self.body.names[n.index()].borrow_kind = Some(k);
                    }
                    // A scrutinee that is a place read has no kind to pass
                    // on, so the binder is `Place` (`return match d.tag {
                    // Word(s) => s, .. }`). An owned scrutinee's payloads are
                    // the frame's to give.
                    if self.body.names[m.index()].borrow
                        && self.body.names[n.index()].borrow_kind.is_none()
                    {
                        self.body.names[n.index()].borrow_kind = Some(BorrowKind::Place);
                    }
                    // A binder of a layout or a heap value reads the scrutinee
                    // for the arm's extent ([`Arm::reads`]), so the kernel
                    // refuses a write to it meanwhile.
                    if layout || self.body.names[n.index()].borrow {
                        // The walk skips a payload hole on its live tag, and
                        // only a release another module declares cannot skip
                        // one ([`vyrn_frontend::declared::hole_walk`]).
                        let at = format!("{variant}.{i}");
                        let module = self.body.file.as_deref();
                        let walk = vyrn_frontend::declared::hole_walk(self.proto, sty, &at, module);
                        self.body.names[n.index()].payload = Some(match walk {
                            Ok(()) => Payload::Hole(format!(".{at}")),
                            Err(t) => Payload::Sealed(t.as_ref().unwrap_or(sty).to_string()),
                        });
                        out.push(St::Let(n, Rhs::Read(Place::Name(m))));
                    }
                }
            }
            // `_` never enters the scope, but its payload is real and a
            // consumed scrutinee's arm still owes its release.
            if name != "_" {
                self.enter(name, n);
            }
            binds.push(n);
        }
        Ok(binds)
    }

    /// Puts each other name of a payload in scope, for the binder it stands for.
    fn alias(&mut self, alias: &[(Binder, String)]) {
        for (b, of) in alias {
            let n = self.lookup(of).expect("an alias names a payload");
            self.body.names[n.index()].path = Some(b.name.clone());
            self.enter(b.name.clone(), n);
        }
    }

    /// An expression in a read position: an operand, a condition, an index, a
    /// `read` argument. A heap place is borrowed, not moved. A String
    /// temporary (`@str`, `@concat`, a string `+`) is freed by the reading
    /// site, so its drop is queued after the consuming binding.
    fn read_val(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Val, Gap> {
        self.read_at(e, out, None)
    }

    /// The operator a call of `name` on `args` is, where its receiver is a
    /// built-in type the language gives the member `name` of a protocol
    /// whose form is an operator.
    fn member_operator(&self, name: &str, args: &[Expr]) -> Option<Sign> {
        if !prelude::operates(name) {
            return None;
        }
        let t = self.ty_of(args.first()?).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        let key = vyrn_frontend::types::built_in_key(&t)?;
        (prelude::BUILT_IN.iter())
            .filter(|&&(_, k)| k == key)
            .find_map(|&(p, _)| prelude::member_operator(p, name))
    }

    /// The receiver of a call of the length member `name` on `args`, where
    /// the language gives the receiver's built-in type that member.
    fn measured(&self, name: &str, args: &'a [Expr]) -> Option<&'a Expr> {
        let role = prelude::measured_by(name)?;
        let [recv] = args else { return None };
        let t = self.ty_of(recv).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        prelude::built_in(role.name(), &t).then_some(recv)
    }

    /// The receiver of a call of `Owned`'s `release` on `args`, where the
    /// language gives the receiver's built-in type its `Owned`.
    fn released(&self, name: &str, args: &'a [Expr]) -> Option<&'a Expr> {
        let owned = Role::Owned;
        let [recv] = args else { return None };
        if name != owned.member(0) {
            return None;
        }
        let t = self.ty_of(recv).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        prelude::built_in(owned.name(), &t).then_some(recv)
    }

    /// The index among `Fallible`'s members of a call of `name` on `args`
    /// whose receiver's built-in type the language gives its `Fallible`:
    /// 0 `isSuccess`, 1 `success`, 2 `failure`.
    fn fallible(&self, name: &str, args: &[Expr]) -> Option<u32> {
        let fallible = Role::Fallible;
        let m = (0..3).find(|&i| fallible.member(i) == name)?;
        let [recv] = args else { return None };
        let t = self.ty_of(recv).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        prelude::built_in(fallible.name(), &t).then_some(m as u32)
    }

    /// The `Fallible` member `m` ([`Builder::fallible`]) of `recv`, called at
    /// `d`: a switch on the tag, as `?`'s. `isSuccess` answers which arm ran;
    /// `success` and `failure` read their arm's payload, a copy where it owns
    /// heap, because the receiver is only read, and trap in the other arm.
    fn fallible_member(
        &mut self,
        m: u32,
        recv: &'a Expr,
        d: &'a Expr,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let fallible = Role::Fallible;
        let ity = self.ty_of(recv)?.into_owned();
        let ret = self.ty_of(d)?.into_owned();
        let decls = self.proto.types();
        let r = vyrn_frontend::types::resolve(&ity, &decls);
        let tid = d.id();
        let res = self.temp(ret.clone(), line);
        let (sv, consuming) = self.scrutinee(recv, tid, Takes::Never, false, out)?;
        let owns = self.owns_boxes(recv, tid, (&sv, consuming));
        let mut arms = Vec::new();
        for tag in [0u32, 1] {
            let mut body = Vec::new();
            let mark = self.frame.scope.len();
            // The arm whose payload the member reads: tag 1 holds the
            // success, tag 0 the failure.
            let reads = match m {
                0 => None,
                1 => Some(tag == 1),
                _ => Some(tag == 0),
            };
            let mut binds = Vec::new();
            let value = match reads {
                None if !consuming => Val::Lit(Lit::Bool(tag == 1)),
                // The arm of a taken value binds its part, so that it releases it.
                None | Some(true) => {
                    let binder = Binder {
                        id: Id::of(recv.id()),
                        ..Binder::synthetic("@part")
                    };
                    let pattern = match tag {
                        1 => Pattern::Success(binder),
                        _ => Pattern::Failure(binder),
                    };
                    let from = borrow_root(&sv, owns);
                    binds =
                        self.bind_pattern(&pattern, &ity, &r, consuming, line, from, &mut body)?;
                    match binds.first() {
                        _ if m == 0 => Val::Lit(Lit::Bool(tag == 1)),
                        Some(&b) if self.owns(&ret) => {
                            let copy = self.copy_rhs(Val::Name(b), d)?;
                            let c = self.temp(ret.clone(), line);
                            body.push(St::Let(c, copy));
                            Val::Name(c)
                        }
                        Some(&b) => Val::Name(b),
                        None => Val::Lit(Lit::Opaque(Opaque::Unbound)),
                    }
                }
                Some(false) => {
                    let (asked, held) = match m {
                        1 => (fallible.member(1), "failure"),
                        _ => (fallible.member(2), "success"),
                    };
                    let said = format!("`{asked}()` called on a {held}");
                    let mut args = vec![(Arg::Val(Val::Lit(Lit::Str(said))), Capability::Read)];
                    if let Some(file) = &self.body.file {
                        let at = format!("{file}:{line}");
                        args.push((Arg::Val(Val::Lit(Lit::Str(at))), Capability::Read));
                    }
                    body.push(St::Do {
                        rhs: Rhs::Call {
                            callee: vyrn_frontend::ast::PANIC_AT.into(),
                            args,
                            write_back: false,
                            kind: Callee::Builtin,
                            ret: Some(Type::Never),
                            solved: Vec::new(),
                            targets: Vec::new(),
                            awaits: None,
                        },
                        line,
                        col: 0,
                        end: (0, 0),
                        site: NodeId::NONE,
                    });
                    body.push(St::Trap);
                    self.frame.scope.truncate(mark);
                    arms.push(Arm {
                        frees: Some(Vec::new()),
                        binds,
                        body,
                        test: Test::Tag(tag.into()),
                        site: tid,
                        index: tag,
                    });
                    continue;
                }
            };
            body.push(St::Store {
                place: Place::Name(res),
                value,
                old: Old::Nothing,
                line,
                col: 0,
                site: Site::None,
                releases: false,
                holes: Vec::new(),
            });
            let frees = self.arm_frees(tid, tag, &binds, &mut body);
            self.frame.scope.truncate(mark);
            arms.push(Arm {
                frees: Some(frees),
                binds,
                body,
                test: Test::Tag(tag.into()),
                site: tid,
                index: tag,
            });
        }
        out.push(St::Switch {
            on: sv,
            arms,
            consuming,
            carries: false,
            owns,
            site: tid,
            line,
        });
        Ok(Rhs::Val(Val::Name(res)))
    }

    /// The receiver and index of a call of `Iterate`'s `nth` on `args`,
    /// where the language gives the receiver's built-in type its `Iterate`.
    fn stepped<'e>(&self, name: &str, args: &'e [Expr]) -> Option<&'e [Expr; 2]> {
        let iterate = Role::Iterate;
        let two: &[Expr; 2] = args.try_into().ok()?;
        if name != iterate.member(1) {
            return None;
        }
        let t = self.ty_of(&two[0]).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        prelude::built_in(iterate.name(), &t).then_some(two)
    }

    /// The receiver of a call of `Iterate`'s `size` on `args`, where the
    /// language gives the receiver's built-in type its `Iterate`.
    fn walked(&self, name: &str, args: &'a [Expr]) -> Option<&'a Expr> {
        let [recv] = args else { return None };
        let iterate = Role::Iterate;
        if name != iterate.member(0) {
            return None;
        }
        let t = self.ty_of(recv).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        prelude::built_in(iterate.name(), &t).then_some(recv)
    }

    /// The function a call of `name` on `args` runs where the receiver's
    /// built-in impl routes that member to a body (`prelude::intrinsic_ops`).
    fn routed_member(&self, name: &str, args: &[Expr]) -> Option<&'static str> {
        let member = |o: &&prelude::IntrinsicOp| {
            vyrn_frontend::types::impl_method_member(o.name) == Some(name)
        };
        let mut ops = prelude::intrinsic_ops().iter().filter(member).peekable();
        ops.peek()?;
        let t = self.ty_of(args.first()?).ok()?;
        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
        let key = vyrn_frontend::types::built_in_key(&t);
        // An impl for `Int<N>` serves each size.
        let family = (t.int_size()).map(|(signed, _)| match signed {
            true => Intrinsic::Int.key(),
            false => Intrinsic::UInt.key(),
        });
        let of = |o: &prelude::IntrinsicOp| {
            let k = Some(o.name.split_once('$')?.1.split_once('$')?.0);
            (k == key || k == family).then_some(())
        };
        ops.find(|o| of(o).is_some()).and_then(|o| o.route(false))
    }

    /// A read in an argument position, with the position it fills. An
    /// operator is a call (`a + b` is `@concat(a, b)`), so its operands come
    /// through here too.
    fn read_arg(
        &mut self,
        e: &'a Expr,
        out: &mut Vec<St>,
        callee: &str,
        ix: usize,
    ) -> Result<Val, Gap> {
        let of = self.own.arg_caps.named(callee);
        self.read_at(e, out, Some((callee, of, ix)))
    }

    fn read_at(
        &mut self,
        e: &'a Expr,
        out: &mut Vec<St>,
        at: Option<(&str, CapsOf, usize)>,
    ) -> Result<Val, Gap> {
        let start = out.len();
        let v = self.read_val_inner(e, out)?;
        self.ends_kept(&v, start, out);
        // The argument-drop key, here rather than in `call`, which sees
        // neither an operator nor a `lazy` field read.
        if let (Val::Name(t), Some((callee, of, ix))) = (&v, at) {
            let t = *t;
            if self.arg_released(e, t, callee, of, ix) {
                self.body.names[t.index()].arg_drop = Some(e.id());
            }
        }
        Ok(v)
    }

    /// Whether `name` is module state this program stores once, over nothing.
    fn fresh_state(&self, name: &str) -> bool {
        let fresh = Some(vyrn_frontend::ast::Held::Fresh);
        let globals = &self.program.globals;
        globals.iter().any(|g| g.name == name && g.held == fresh)
    }

    /// Whether a store whose value mentions the place it writes into hands
    /// nothing back, because every mention is a read the value cannot hand
    /// back. A function whose result is not spelled `read`/`modify` returns
    /// an owned value; the kernel refuses returning a borrow of a parameter.
    fn store_is_fresh(&self, value: &'a Expr, name: &str) -> bool {
        // A heapless value has nothing to hand back.
        if !self.ty_of(value).is_ok_and(|t| self.proto.owns_heap(&t)) {
            return false;
        }
        self.read_only_mentions(value, name, false)
    }

    /// Whether every mention of `root` in `e` is a read that cannot hand
    /// `root`'s own storage back, or moves a part of the place out, which the
    /// kernel notes as a hole of the old value. With `part`, `root` is a payload
    /// name of a `match` on the place, itself such a part.
    fn read_only_mentions(&self, e: &Expr, root: &str, part: bool) -> bool {
        use vyrn_frontend::movecheck as mc;
        if !vyrn_frontend::ast::mentions_place(e, root) {
            return true;
        }
        let read = match e {
            Expr::Var { .. } => part,
            Expr::Consume { place, .. } => {
                reads_of(place, root) && (part || !matches!(**place, Expr::Var { .. }))
            }
            // A call that forwards none of its arguments builds its result
            // afresh (`xs[j].copy()`), whatever it reads.
            Expr::Call { name, .. }
                if !mc::call_may_forward(
                    name,
                    &self.own.place_names,
                    self.program.intrinsics(),
                ) =>
            {
                true
            }
            // A closure answers no storage it captures, so a lambda argument
            // hands nothing back unless the call's value can hold a closure.
            Expr::Call { name, args, .. } => args.iter().all(|a| {
                if matches!(a, Expr::Lambda { .. }) {
                    return !self.may_hold_closure(e);
                }
                if !reads_of(a, root) {
                    return self.read_only_mentions(a, root, part);
                }
                self.calls_value(name)
                    || self.declares(name)
                        && !name.starts_with('@')
                        && prelude::signature(name).is_none()
            }),
            // An operator's member reads its operands and answers a value of
            // its own, so an operand that is the place itself is a read.
            Expr::Binary { op, lhs, rhs, .. } => {
                let reads = prelude::operator(Sign::Bin(*op)).is_some();
                [lhs, rhs]
                    .into_iter()
                    .all(|x| reads && reads_of(x, root) || self.read_only_mentions(x, root, part))
            }
            Expr::Unary { op, expr, .. } => {
                prelude::operator(Sign::Un(*op)).is_some() && reads_of(expr, root)
                    || self.read_only_mentions(expr, root, part)
            }
            Expr::StructLit { fields, .. } => fields
                .iter()
                .all(|(_, v)| self.read_only_mentions(v, root, part)),
            Expr::ArrayLit { elems, .. } | Expr::TryConstruct { args: elems, .. } => {
                elems.iter().all(|v| self.read_only_mentions(v, root, part))
            }
            Expr::MapLit { entries, .. } => (entries.iter()).all(|(k, v)| {
                [k, v]
                    .into_iter()
                    .all(|v| self.read_only_mentions(v, root, part))
            }),
            // What a call answers inside its `Ok` or `Some`.
            Expr::Try { expr, .. } => self.read_only_mentions(expr, root, part),
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch,
                ..
            } => [Some(cond), Some(then_branch), else_branch.as_ref()]
                .into_iter()
                .flatten()
                .all(|v| self.read_only_mentions(v, root, part)),
            // A payload name of a `match` on the place is a part of it.
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let of_root = reads_of(scrutinee, root);
                (of_root || self.read_only_mentions(scrutinee, root, part))
                    && arms.iter().all(|arm| {
                        let Some(v) = arm.body.as_expr() else {
                            return false;
                        };
                        let alias = arm.alias.iter().map(|(b, _)| b);
                        let mut parts = arm.pattern.binders().iter().chain(alias);
                        self.read_only_mentions(v, root, part)
                            && (!of_root
                                || parts.all(|b| self.read_only_mentions(v, &b.name, true)))
                    })
            }
            _ => false,
        };
        // A heapless mention hands nothing back (`Frag { start: f.start }`).
        read || self.ty_of(e).is_ok_and(|t| !self.proto.owns_heap(&t))
    }

    /// Whether the value of `e` may hold a closure, and so what one captured.
    fn may_hold_closure(&self, e: &Expr) -> bool {
        use vyrn_frontend::types::{reaches, Reach};
        self.ty_of(e).map_or(true, |t| {
            reaches(&t, self.proto.types(), &|t| match t {
                Type::Fn(..) | Type::Lazy(_) | Type::App(Head::Intrinsic(Intrinsic::Stream), _) => {
                    Reach::Yes
                }
                _ => Reach::Parts,
            })
        })
    }

    /// The types of the fields the case `name` of the union of records `ty`
    /// stores, where the checker typed a literal of the record as the union.
    fn case_in<'t>(&'t self, ty: &'t Type, name: &str) -> Option<Cow<'t, [Type]>> {
        let decls = self.proto.types();
        let own = vyrn_frontend::types::decl_name(ty) == Some(name);
        if own || !vyrn_frontend::types::is_union(ty, decls) {
            return None;
        }
        match vyrn_frontend::types::resolved(ty, decls) {
            Cow::Borrowed(Type::Enum(vs)) => {
                Some(Cow::Borrowed(&vs.iter().find(|v| v.name == name)?.payload))
            }
            Cow::Owned(Type::Enum(vs)) => {
                let v = vs.into_iter().find(|v| v.name == name)?;
                Some(Cow::Owned(v.payload))
            }
            _ => None,
        }
    }

    /// The union value `name { field: .. }` builds in place, whose stored
    /// fields have the types `case`: the fields in the order they are written,
    /// stored in the order they are declared. A field with one value holds
    /// nothing and does nothing.
    fn case_literal(
        &mut self,
        name: &str,
        case: &[Type],
        fields: &'a [(String, Expr)],
        to: &Type,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let of = Type::Named(name.into());
        let mut args = vec![held(Val::Lit(Lit::Opaque(Opaque::Unbound))); case.len()];
        let from = self.frame.operands.len();
        for (f, a) in fields {
            let at = vyrn_frontend::types::stored_at(&of, f, self.proto.types());
            if let Some(k) = at {
                let v = self.val_at(a, Some(&case[k]), line, out)?;
                self.operand((0, k), a, &v, true, out.len());
                args[k] = held(v);
            }
        }
        self.in_order(from, [&mut args], out);
        Ok(case_value(name, args, to))
    }

    /// Whether the program declares a callable of this name: a function, a
    /// method, a projection, or a seeded builtin.
    fn declares(&self, name: &str) -> bool {
        self.declared(name).is_some()
            || self
                .program
                .impls
                .iter()
                .any(|i| i.methods.iter().any(|m| m.name == name))
            || self.projection(name).is_some()
            || prelude::signature(name).is_some()
    }

    /// Whether the temporary this frame minted for an argument position is
    /// the caller's to release after the call. It must be an allocation
    /// ([`NameInfo::releases`], or a forced `lazy` field), and
    /// [`vyrn_frontend::movecheck::arg_verdict`] decides what the callee does
    /// with it.
    fn arg_released(&self, e: &'a Expr, t: Name, callee: &str, of: CapsOf, ix: usize) -> bool {
        use vyrn_frontend::movecheck as mc;
        // A named value is nobody's temporary: `f(s)` hands over what `s`
        // owns, and the binding keeps the row.
        if matches!(e, Expr::Var { .. } | Expr::Consume { .. }) {
            return false;
        }
        // A forced `lazy` field read is a call returning a fresh owned value.
        // This pass binds a borrow for it because the read names
        // a place, but the caller still frees the value.
        let info = &self.body.names[t.index()];
        let forced = self.forces_a_thunk(e);
        if !info.releases && !forced {
            return false;
        }
        // `blackBox` of a borrow built nothing to free; of an owned
        // temporary, it took it, and its result frees it.
        if let Expr::Call { name, args, .. } = e {
            if self.hands_back_a_borrow(name, args) {
                return false;
            }
        }
        let ty = if forced {
            match self.forced_ty(e) {
                Some(t) => t,
                None => return false,
            }
        } else {
            info.ty.clone()
        };
        if self.proto.release_kind(&ty).is_none() {
            return false;
        }
        // The producer as `arg_verdict` partitions it: a call's name, `None`
        // for the allocating operator, else a name no user function can have.
        let producer = match e {
            Expr::Call { name, .. } => Some(name.clone()),
            Expr::Binary { op: BinOp::Add, .. } => None,
            Expr::Match { .. } => Some("@match".to_string()),
            Expr::StructLit { .. } => Some("@record".to_string()),
            Expr::ArrayLit { .. } => Some("@heapify".to_string()),
            Expr::Field { .. } => Some("@lazy".to_string()),
            _ => Some("@build".to_string()),
        };
        // A view LENDS, unless the element it hands out is a heap-free copy.
        let decls = self.proto.types();
        let views = mc::lends_result(callee, &self.own.place_names);
        let view_copies = views && {
            let t = vyrn_frontend::types::resolved(&ty, &decls);
            let et = t.stream_of().or(t.elem());
            et.is_some_and(|et| !self.proto.owns_heap(et))
        };
        let s = mc::ArgTemp {
            callee: callee.to_string(),
            ix,
            producer,
            views,
            view_copies,
            constructs: vyrn_frontend::sums::of_variant(callee).is_some(),
            cap: self.own.arg_caps.at(of, ix),
        };
        if mc::arg_verdict(&s) == mc::ArgVerdict::Released {
            return true;
        }
        self.calls_value(callee)
    }

    /// Whether a call to `callee` goes through a function value in scope or in
    /// module state. Every target reads every argument and keeps nothing: a
    /// named function by `Checker::reads_every_param`, a lambda by its frame's
    /// `read` parameters. As in `examples/rpc.vyrn`'s `cb(Done(..))`.
    fn calls_value(&self, callee: &str) -> bool {
        let decls = self.proto.types();
        let is_fn =
            |ty: &Type| matches!(&*vyrn_frontend::types::resolved(ty, &decls), Type::Fn(..));
        if let Some(n) = self.lookup(callee) {
            return is_fn(&self.body.names[n.index()].ty);
        }
        self.declared(callee).is_none() && self.state_fn(callee).is_some()
    }

    /// The type of the module state `name` where it holds a function value.
    fn state_fn(&self, name: &str) -> Option<Type> {
        let ty = global_ty(self.program, self.own, name)?;
        let of = vyrn_frontend::types::resolved(&ty, self.proto.types());
        matches!(&*of, Type::Fn(..)).then(|| ty.clone())
    }

    /// The type a forced `lazy` field read yields, where it owns heap.
    fn forced_ty(&self, e: &Expr) -> Option<Type> {
        self.deferred_of(e).filter(|t| self.proto.owns_heap(t))
    }

    /// The `T` of a read of a `lazy T` field.
    fn deferred_of(&self, e: &Expr) -> Option<Type> {
        let Expr::Field {
            expr: base, field, ..
        } = e
        else {
            return None;
        };
        let decls = self.proto.types();
        let bt = self.ty_of(base).ok()?;
        let Type::Record(fields) = &*vyrn_frontend::types::resolved(&bt, &decls) else {
            return None;
        };
        let f = fields.iter().find(|f| &f.name == field)?;
        vyrn_frontend::types::deferred(&f.ty).cloned()
    }

    /// The impl member `lhs op rhs` calls, by the types of both operands, its
    /// type arguments and its result, and whether the call swaps the operands
    /// and negates the answer, as its row of `prelude::OPERATORS` says.
    fn operator_impl(&self, o: Option<&Operator>, lhs: &Expr, rhs: &Expr) -> Option<Operated> {
        let o = o?;
        let impls = &self.program.impls;
        if !impls.any_of(o.protocol) {
            return None;
        }
        let (l, r) = (self.ty_of(lhs).ok()?, self.ty_of(rhs).ok()?);
        let (l, r) = if o.swap { (r, l) } else { (l, r) };
        let (imp, f, ret) = impls.taking(o.protocol, o.member, &l, &r, self.proto.types())?;
        let callee = imp.member(&f.name)?;
        let solved = self.impl_args(&callee, [Some(l), Some(r)], None, &[])?;
        Some(Operated {
            callee,
            solved,
            ret,
            swap: o.swap,
            negate: o.negate,
        })
    }

    /// The impl member `op x` calls, its type arguments and its result, as
    /// [`Builder::operator_impl`] answers them for two operands.
    fn unary_impl(&self, o: Option<&Operator>, x: &Expr) -> Option<Operated> {
        let o = o?;
        let impls = &self.program.impls;
        if !impls.any_of(o.protocol) {
            return None;
        }
        let ty = self.ty_of(x).ok()?;
        let (imp, f, ret) = impls.unary(o.protocol, o.member, &ty, self.proto.types())?;
        let callee = imp.member(&f.name)?;
        let solved = self.impl_args(&callee, [Some(ty)], None, &[])?;
        Some(Operated {
            callee,
            solved,
            ret,
            swap: o.swap,
            negate: o.negate,
        })
    }

    /// The call of the in-place member `by` on `to`, which it writes the
    /// operator's answer into, and `rest`, its other operands.
    fn write_into(
        &self,
        by: Operated,
        to: Name,
        rest: &[Val],
        e: &Expr,
        site: NodeId,
    ) -> Result<St, Gap> {
        let vals = std::iter::once(Val::Name(to)).chain(rest.iter().cloned());
        let mut rhs = self.member_call(by.callee, by.solved, Type::Unit, vals, e.line())?;
        if let Rhs::Call { args, .. } = &mut rhs {
            args[0].1 = Capability::Modify;
        }
        Ok(St::Do {
            rhs,
            line: e.line(),
            col: start_col(e),
            end: e.end(),
            site,
        })
    }

    /// States `total = total + x` as the operator's in-place member on `total`,
    /// where its type has one: the store ends the old value, so nothing reads
    /// it again. `x` may not read `total`, which the member is writing, by its
    /// name or through a local that reads out of it. False, with nothing
    /// stated, where the store is an ordinary one.
    fn accumulates(
        &mut self,
        n: Name,
        name: &str,
        value: &'a Expr,
        sid: NodeId,
        out: &mut Vec<St>,
    ) -> Result<bool, Gap> {
        let Expr::Binary { op, lhs, rhs, .. } = value else {
            return Ok(false);
        };
        let own =
            matches!(&**lhs, Expr::Var { name: l, .. } if l == name) && !self.operand_views(rhs, n);
        if !own || self.frame.region > 0 || !self.slot_owns(n) {
            return Ok(false);
        }
        let Some(by) = self.operator_impl(prelude::in_place(Sign::Bin(*op)), lhs, rhs) else {
            return Ok(false);
        };
        let new = self.operator_impl(prelude::operator(Sign::Bin(*op)), lhs, rhs);
        if new.is_none_or(|new| new.ret != self.body.names[n.index()].ty) {
            return Ok(false);
        }
        let mark = self.frame.after.len();
        self.frame.drain += 1;
        let x = self.read_arg(rhs, out, OPERANDS, 1)?;
        self.frame.drain -= 1;
        out.push(self.write_into(by, n, &[x], value, sid)?);
        self.drop_since(mark, out);
        Ok(true)
    }

    /// Whether a name `e` mentions is `n`, or a borrow that may read out of it.
    fn operand_views(&self, e: &Expr, n: Name) -> bool {
        let mut found = false;
        vyrn_frontend::ast::each_expr_in(e, &mut |x| {
            if let Expr::Var { name, .. } = x {
                found |= self.lookup(name).is_some_and(|m| self.may_view(m, n));
            }
            !found
        });
        found
    }

    /// Whether `m` is `n`, or a borrow that may read out of it: each step
    /// goes to the name a borrow was read from. A parameter borrows from the
    /// caller, who passed nothing else of what `n` holds; a borrow no binding
    /// states the source of may read anything.
    fn may_view(&self, m: Name, n: Name) -> bool {
        let mut m = m;
        loop {
            let info = &self.body.names[m.index()];
            if m == n || !info.borrow {
                return m == n;
            }
            m = match (info.read_from, &info.borrow_kind) {
                (ReadFrom::Name(k), _) => k,
                (ReadFrom::Module, _) => return false,
                (_, Some(BorrowKind::Param { .. } | BorrowKind::Capture)) => return false,
                _ => return true,
            };
        }
    }

    /// The value of an operator that has an in-place member, `by`, where its
    /// first operand `e` is a temporary this frame would release: the member
    /// writes the answer there, and the temporary is the answer. `ret` is the
    /// operator's own result, which the temporary must be a value of. A
    /// region's temporaries are the arena's, so nothing grows one there.
    fn in_place(
        &mut self,
        by: Operated,
        ret: &Type,
        e: &Expr,
        operands: &[Val],
        out: &mut Vec<St>,
    ) -> Result<Option<Val>, Gap> {
        let Some(&Val::Name(t)) = operands.first() else {
            return Ok(None);
        };
        let info = &mut self.body.names[t.index()];
        let named = matches!(e, Expr::Var { .. } | Expr::Consume { .. });
        let ours = !named && info.releases && self.frame.after.contains(&t);
        if !ours || info.ty != *ret || self.frame.region > 0 {
            return Ok(None);
        }
        (info.arg_drop, info.mutable) = (None, true);
        self.frame.after.retain(|n| *n != t);
        out.push(self.write_into(by, t, &operands[1..], e, NodeId::NONE)?);
        Ok(Some(Val::Name(t)))
    }

    /// The `FromString` member that builds the string literal `e`, where its
    /// type's impl has one that does work: a built-in impl, whose member is
    /// intrinsic, and a member that only returns its parameter
    /// ([`vyrn_frontend::types::Impls::builds_nothing`]) leave the literal as it is.
    fn literal_impl(&self, e: &Expr) -> Option<String> {
        let Expr::Str(..) = e else { return None };
        let ty = self.ty_of(e).ok()?;
        let (role, impls) = (Role::FromString, &self.program.impls);
        let (name, member) = (role.name(), role.member(0));
        if !impls.has_member(name, &ty, member, self.proto.types())
            || impls.builds_nothing(name, &ty, member, self.proto.types())
        {
            return None;
        }
        impls.method(name, &ty, member, self.proto.types())
    }

    /// The call that builds the array literal `e`, where its type has a
    /// `FromItems` impl.
    fn array_call(&self, e: &Expr) -> Option<&'a Expr> {
        let ty = self.ty_of(e).ok()?;
        self.program.expansions.from_items_at(e, &ty)
    }

    /// The call of the impl member `f` at the type arguments `solved`, on the
    /// operands the caller has read.
    fn member_call(
        &self,
        f: String,
        solved: Vec<(String, Bound)>,
        ret: Type,
        operands: impl IntoIterator<Item = Val>,
        line: usize,
    ) -> Result<Rhs, Gap> {
        let Some(id) = self.fn_id(&f) else {
            return gap_d("an operator whose impl member has no body", &f, line);
        };
        Ok(Rhs::Call {
            callee: f,
            args: (operands.into_iter())
                .map(|v| (Arg::Val(v), Capability::Read))
                .collect(),
            write_back: false,
            kind: Callee::Fn(id),
            ret: Some(ret),
            solved,
            targets: Vec::new(),
            awaits: None,
        })
    }

    /// The function `e` calls where it is `x.length` on a type whose
    /// `impl Length` answers it, which the checker types as the member's call.
    /// A function of the program named `length` is another one.
    fn length_member(&self, e: &Expr) -> Option<String> {
        let Expr::Field { expr, field, .. } = e else {
            return None;
        };
        let (impls, length) = (&self.program.impls, Role::Length.name());
        if field != prelude::LENGTH || !impls.any_of(length) {
            return None;
        }
        impls.method(length, &*self.ty_of(expr).ok()?, field, self.proto.types())
    }

    /// The value of `recv.length` where `recv` is a place and [`Builder::plain`]
    /// answers for the member.
    fn stated_length(
        &mut self,
        member: &str,
        recv: &'a Expr,
        out: &mut Vec<St>,
    ) -> Result<Option<Rhs>, Gap> {
        if vyrn_frontend::ast::place_path(recv).is_none() || self.forces(recv) {
            return Ok(None);
        }
        let ty = self.ty_of(recv)?.into_owned();
        let Some(body) = self.plain(member, &ty) else {
            return Ok(None);
        };
        let place = self.place(recv, out)?;
        let v = self.state_plain(&body, &place, recv.line(), out);
        Ok(Some(v))
    }

    /// The member `f` of a type `ty` as [`Plain`] arithmetic, where it takes `self`
    /// alone and returns that and nothing else: a length that is a sum of its parts'.
    /// The site reads it in place, so a loop reads the parts once and a proof
    /// sees what the length is made of. `None` for any other body, which a call runs.
    fn plain(&self, f: &str, ty: &Type) -> Option<Plain> {
        let (_, g) = self.declared(f)?;
        let ([p], [Stmt::Return { value: Some(e), .. }]) =
            (&g.params[..], &g.body.written()?.stmts[..])
        else {
            return None;
        };
        if p.capability != Capability::Read || g.ret != Type::Int || g.ret_clause.is_some() {
            return None;
        }
        let mut left = Plain::MOST;
        let (e, t) = self.plain_expr(e, f, ty, &mut left)?;
        (t == Type::Int).then_some(e)
    }

    /// `e`, in the body of the member `f` of `ty`, with its type; `left` counts down
    /// the parts it may still have.
    fn plain_expr(&self, e: &Expr, f: &str, ty: &Type, left: &mut usize) -> Option<(Plain, Type)> {
        *left = left.checked_sub(1)?;
        let mut part = |e: &Expr| self.plain_expr(e, f, ty, left);
        Some(match e {
            Expr::Int(n, _) => (Plain::Int(*n), Type::Int),
            Expr::Var { name, .. } => {
                let solved = self.impl_args(f, [Some(Cow::Borrowed(ty))], None, &[])?;
                let (_, b) = solved.iter().find(|(p, _)| p == name)?;
                let Bound::Const(n) = b else { return None };
                let n = i64::try_from(n.constant()?).ok()?;
                (Plain::Int(n), Type::Int)
            }
            Expr::Field { .. } => {
                let (root, path) = vyrn_frontend::ast::place_path(e)?;
                let path: Vec<String> = path.split('.').skip(1).map(str::to_string).collect();
                if root != "self" {
                    return None;
                }
                let mut at = ty.clone();
                for (k, field) in path.iter().enumerate() {
                    let decls = self.proto.types();
                    let whole = vyrn_frontend::types::resolve(&at, &decls);
                    if k + 1 == path.len() && field == prelude::LENGTH && whole.is_seq() {
                        at = Type::Int;
                    } else {
                        at = self.field_ty(&at, field, 0).ok()?;
                    }
                }
                (at == Type::Int).then_some((Plain::Field(path), at))?
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let ty = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul => Type::Int,
                    BinOp::Lt
                    | BinOp::LtEq
                    | BinOp::Gt
                    | BinOp::GtEq
                    | BinOp::Eq
                    | BinOp::NotEq => Type::Bool,
                    _ => return None,
                };
                let ((a, s), (b, t)) = (part(lhs)?, part(rhs)?);
                if s != Type::Int || t != Type::Int {
                    return None;
                }
                (Plain::Bin(*op, Box::new([a, b])), ty)
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch: Some(els),
                ..
            } => {
                let ((c, k), (a, s), (b, t)) = (part(cond)?, part(then_branch)?, part(els)?);
                if (k, s, t) != (Type::Bool, Type::Int, Type::Int) {
                    return None;
                }
                (Plain::If(Box::new([c, a, b])), Type::Int)
            }
            _ => return None,
        })
    }

    /// The value of `e` over `recv`, its rows in `out`.
    fn state_plain(&mut self, e: &Plain, recv: &Place, line: usize, out: &mut Vec<St>) -> Rhs {
        let val = |this: &mut Self, e: &Plain, out: &mut Vec<St>| match e {
            Plain::Int(n) => Val::Lit(Lit::Int(*n)),
            e => {
                let ty = match e {
                    Plain::Bin(op, _) if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) => {
                        Type::Bool
                    }
                    _ => Type::Int,
                };
                let rhs = this.state_plain(e, recv, line, out);
                let t = this.temp(ty, line);
                out.push(St::Let(t, rhs));
                Val::Name(t)
            }
        };
        match e {
            Plain::Int(n) => Rhs::Val(Val::Lit(Lit::Int(*n))),
            Plain::Field(path) => Rhs::Read(
                (path.iter()).fold(recv.clone(), |p, f| Place::Field(Box::new(p), f.clone())),
            ),
            Plain::Bin(op, ab) => {
                let args = vec![val(self, &ab[0], out), val(self, &ab[1], out)];
                let ret = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul => Type::Int,
                    _ => Type::Bool,
                };
                Rhs::Prim(Op::Bin(*op), args, Some(ret))
            }
            Plain::If(parts) => {
                let [c, a, b] = &**parts;
                let cond = val(self, c, out);
                let res = self.temp(Type::Int, line);
                let arm = |this: &mut Self, e: &Plain| {
                    let mut l = Vec::new();
                    let v = val(this, e, &mut l);
                    l.push(stored_in(res, v, line));
                    l
                };
                let (then, els) = (arm(self, a), arm(self, b));
                out.push(St::If {
                    cond,
                    then,
                    els,
                    site: NodeId::NONE,
                });
                Rhs::Val(Val::Name(res))
            }
        }
    }

    /// Whether reading `e` forces a `lazy` field at some step. Such a read
    /// names a part of a fresh value, not a place, though
    /// [`is_place_read`] answers by its spelling.
    fn forces(&self, e: &Expr) -> bool {
        match e {
            Expr::Field { expr, .. } => self.deferred_of(e).is_some() || self.forces(expr),
            Expr::Call { args, .. } if reads_a_part(e) => self.forces(&args[0]),
            _ => false,
        }
    }

    /// Forces a read of a `lazy T` field: borrows the stored
    /// nullary closure out of the field and calls through it. The result is
    /// fresh on every read; its release is keyed by the read (`arg_released`).
    fn force(&mut self, e: &'a Expr, inner: Type, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        let Expr::Field { expr, field, .. } = e else {
            return gap("a forced read of no field", e.line());
        };
        let place = Place::Field(Box::new(self.place(expr, out)?), field.clone());
        let thunk = Type::Fn(Vec::new(), Box::new(inner.clone()));
        let n = self.name("@thunk", thunk, false, e.line());
        let callee = format!("@thunk{}", n.0);
        self.body.names[n.index()].source = callee.clone();
        self.body.names[n.index()].path = self.reader_path(e);
        out.push(St::Let(n, Rhs::Read(place)));
        // The thunk borrows the receiver until the call has run, and the
        // result owns nothing of it: the receiver goes once the result is
        // bound.
        if let Some((r, ..)) = self.frame.pending_receiver.take() {
            self.frame.after.push(r);
        }
        Ok(Rhs::Call {
            callee,
            args: Vec::new(),
            write_back: false,
            kind: Callee::Value(n),
            ret: Some(inner),
            solved: Vec::new(),
            targets: Vec::new(),
            awaits: None,
        })
    }

    fn forces_a_thunk(&self, e: &Expr) -> bool {
        self.forced_ty(e).is_some()
    }

    fn read_val_inner(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Val, Gap> {
        let e = self.unconverted(e);
        let ty = self.ty_of(e).ok().map(Cow::into_owned);
        let owns = ty.as_ref().is_some_and(|t| self.owns(t));
        let is_place = match e {
            Expr::Field { .. } => self.deferred_of(e).is_none(),
            Expr::Call { name, args, .. } => name == "@at" && args.len() == 2,
            _ => false,
        };
        match e {
            _ if owns && is_place => {
                let place = self.place(e, out)?;
                let t = self.borrow_name(e, ty.unwrap(), e.line());
                out.push(St::Let(t, Rhs::Read(place)));
                self.release_receiver(e, out, true);
                Ok(Val::Name(t))
            }
            Expr::Var { .. } => self.val(e, out),
            Expr::Lambda { .. } => self.lambda(e, out),
            _ if owns => {
                let v = self.val(e, out)?;
                if let Val::Name(t) = v {
                    // `consume x` is `x`, whose own binding releases it.
                    let named = matches!(e, Expr::Consume { .. })
                        && self.body.names[t.index()].binding.is_some();
                    if self.body.names[t.index()].releases
                        && !named
                        && !self.frame.after.contains(&t)
                    {
                        self.frame.after.push(t);
                    }
                }
                Ok(v)
            }
            _ => self.val(e, out),
        }
    }

    /// Frees the unnamed receiver of a field or element read after the read,
    /// where this frame owns it: a receiver is pending only where
    /// [`Builder::place`] minted an owned name for it. The hole is the field
    /// the read took; a scalar read leaves none.
    ///
    /// `borrowed` says the consumer borrows a heap value out of the receiver
    /// (`f(x).rhs.startsWith("{")`), so the receiver must outlive the
    /// consumer: its free is an argument-temporary drop keyed by the
    /// producing node, which the backends free after the consuming call or
    /// operator. Outside such a drain the receiver stays held and the
    /// judgment refuses it.
    fn release_receiver(&mut self, e: &'a Expr, out: &mut Vec<St>, borrowed: bool) {
        let Some((r, producer, malloc)) = self.frame.pending_receiver.take() else {
            return;
        };
        let took = self.ty_of(e).is_ok_and(|t| self.owns(&t));
        if borrowed && took {
            if self.own.placed.producers.contains(&producer) {
                if !self.frame.after.contains(&r) {
                    self.body.names[r.index()].arg_drop = Some(producer);
                    self.frame.after.push(r);
                }
            } else if self.frame.drain > 0 {
                self.body.names[r.index()].producer = Some(producer);
            }
            return;
        }
        // An element's receiver is `@at`'s argument, and its release is keyed
        // as an argument temporary's.
        if let (false, Expr::Call { name, args, .. }) = (took, e) {
            if self.arg_released(&args[0], r, name, self.own.arg_caps.named(name), 0) {
                self.body.names[r.index()].arg_drop = Some(producer);
            }
        }
        // A heap value taken out leaves a hole the release walks around. An
        // element cannot be skipped, so its receiver stays held and the
        // kernel reports it.
        let holes: Vec<String> = match (took, e) {
            (false, _) => Vec::new(),
            (true, Expr::Field { .. }) => match taken_path(e, &|x| self.deferred_of(x).is_some()) {
                Some(path) => vec![path],
                None => return,
            },
            (true, _) => return,
        };
        self.drop_receiver(r, malloc, holes, out);
    }

    /// The place of `recv`, the receiver of a member called by name, and the
    /// name it stands under with its block's origin where nothing else names
    /// it. The caller releases that name ([`Builder::read_out`]).
    fn received(
        &mut self,
        recv: &'a Expr,
        out: &mut Vec<St>,
    ) -> Result<(Place, Option<(Name, bool)>), Gap> {
        let outer = self.frame.pending_receiver.take();
        let place = self.place(recv, out)?;
        let held = std::mem::replace(&mut self.frame.pending_receiver, outer);
        Ok((place, held.map(|(r, _, malloc)| (r, malloc))))
    }

    /// The name `v`, the value of `recv`, stands under with its block's
    /// origin, where its lowering minted an owned one: `made` names stood
    /// before it.
    fn minted(&self, v: &Val, made: usize, recv: &Expr) -> Option<(Name, bool)> {
        let Val::Name(t) = *v else { return None };
        let own = t.index() >= made && self.body.names[t.index()].releases;
        own.then(|| (t, mallocs(recv)))
    }

    /// `read`, a value of type `ty` that borrows nothing of `receiver`, with
    /// the receiver released once the value is bound.
    fn read_out(
        &mut self,
        read: Rhs,
        ty: Type,
        receiver: Option<(Name, bool)>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Rhs {
        let Some((r, malloc)) = receiver else {
            return read;
        };
        let t = self.temp(ty, line);
        out.push(St::Let(t, read));
        self.drop_receiver(r, malloc, Vec::new(), out);
        Rhs::Val(Val::Name(t))
    }

    /// Releases the unnamed receiver `r` of a part read, around `holes`.
    fn drop_receiver(&mut self, r: Name, malloc: bool, holes: Vec<String>, out: &mut Vec<St>) {
        self.body.names[r.index()].holes = holes;
        self.body.names[r.index()].receiver_malloc = malloc;
        out.push(St::Drop(r, Site::None, 0, None));
    }

    /// Records [`NameInfo::fields`] on the name a record literal is bound to.
    /// Called at both binding sites: a reader's `let` and an inline
    /// literal's temporary.
    fn record_fields(&mut self, n: Name, value: &Expr) {
        if let Expr::StructLit {
            name: t, fields, ..
        } = value
        {
            let of = match t == TUPLE {
                true => String::new(),
                false => format!("{}.", self.body.spelled(t)),
            };
            let fields = fields.iter().map(|(f, _)| format!("{of}{f}"));
            self.body.names[n.index()].fields = fields.collect();
        }
    }

    /// An expression in a take position: a `let`, a `return`, a store, a part
    /// of a literal, a `consume` argument.
    /// The value of `e`. A name the lowering of `e` made, and no inner expression placed, stands
    /// at `e` ([`NameInfo::value_span`]).
    fn val(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Val, Gap> {
        let (made, at) = (self.body.names.len(), out.len());
        let v = self.val_here(e, out)?;
        self.ends_kept(&v, at, out);
        if let Val::Name(t) = v {
            let info = &mut self.body.names[t.index()];
            if t.index() >= made && info.value_span == Span::NONE {
                info.value_span = Span::of(e);
            }
        }
        Ok(v)
    }

    /// `e` without the conversions to the type it already has. `Int32(n)` of an
    /// `Int32` is `n`: std writes such a one where a type's width follows the target.
    fn unconverted(&self, mut e: &'a Expr) -> &'a Expr {
        while let Expr::Call { name, args, .. } = e {
            let ([of], Some(to)) = (
                args.as_slice(),
                vyrn_frontend::types::numeric_conv_target(name),
            ) else {
                break;
            };
            let from = self.ty_of(of);
            if !from.is_ok_and(|t| *vyrn_frontend::types::resolved(&t, self.proto.types()) == to) {
                break;
            }
            // What stands beside it may write a local that is mutable, and the conversion is
            // its value from before.
            let local = match of {
                Expr::Var { name, .. } => self.lookup(name),
                _ => None,
            };
            if local.is_some_and(|n| self.body.names[n.index()].mutable) {
                break;
            }
            e = of;
        }
        e
    }

    fn val_here(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Val, Gap> {
        let e = self.unconverted(e);
        // The rebind flag covers this expression only: in
        // `n = n + size(if c { names } else { .. })` the join still owns.
        let rebinding = std::mem::take(&mut self.frame.rebinding);
        if let Some(l) = (lit_of(e).filter(|_| self.literal_impl(e).is_none()))
            .or_else(|| self.schema(e))
            .or_else(|| self.const_of(e))
            .or_else(|| width_of(e, Width::of(self.proto.types())))
        {
            return Ok(Val::Lit(l));
        }
        match e {
            Expr::Var { name, line, id: _ } => match self.lookup(name) {
                Some(n) => {
                    self.spell_take(e, n);
                    Ok(Val::Name(n))
                }
                // A variant const parameter reads as its instance's variant.
                None if let Some(Bound::Variant(_, v)) = self.consts.get(name) => {
                    let (v, ty) = (v.clone(), self.ty_of(e)?.into_owned());
                    self.nullary(&v, ty, *line, out)
                }
                // A nullary constructor (`None`, a fieldless variant) parses
                // as a bare name. Like a literal, it owns and borrows nothing.
                None if self.is_nullary(name) => {
                    let ty = self.ty_of(e)?.into_owned();
                    self.nullary(name, ty, *line, out)
                }
                // A function's name stored as a value: the closure enum's
                // variant for it, which captures and owns nothing.
                None if self.concrete_fn(name)
                    && self.types.get(&e.id()).is_some_and(|t| {
                        matches!(
                            &*vyrn_frontend::types::resolved(t, self.proto.types()),
                            Type::Fn(..)
                        )
                    }) =>
                {
                    let ty = self.types[&e.id()].clone();
                    let f = self.declared(name).map(|(_, f)| f);
                    let decls = self.proto.types();
                    let refusal = stored_slot(None, f, &ty, &decls, &self.body.speech());
                    self.body
                        .mistyped
                        .extend(refusal.map(|r| Said::of(*line, e, r)));
                    let t = self.name("@closure", ty, false, *line);
                    self.body.names[t.index()].borrow = false;
                    self.body.names[t.index()].not_owned = Some(NotOwned::Static);
                    let made = Ctor::Closure(Target::Fn(name.clone()));
                    out.push(St::Let(t, Rhs::Make(made, Vec::new())));
                    Ok(Val::Name(t))
                }
                // A function's name as a value (`sortWith(es, byCount)`), or
                // a type's as an argument (`fromJson(Bag, src)`): static, and
                // the checker types neither as an expression. A name it typed
                // `Err` stood where a value goes (`let j = Json`), and the
                // statement refuses it as unknown.
                None if (self.declared(name).is_some()
                    || self.program.contracts.iter().any(|c| &c.name == name)
                    || self.proto.types().contains_key(name))
                    && self.types.get(&e.id()) != Some(&Type::Err) =>
                {
                    Ok(Val::Lit(Lit::Opaque(Opaque::Static)))
                }
                // Nothing may take module state, so a read of it
                // is a borrow in any position.
                None => self.global_read(e, name, *line, out),
            },
            Expr::Consume { place, line, id } => match &**place {
                Expr::Var { name, .. } => match self.lookup(name) {
                    Some(n) => {
                        self.uncopy_name(place, n, (*line, id.col()));
                        Ok(Val::Name(n))
                    }
                    // `consume <module state>`: a borrow whose take the
                    // kernel refuses.
                    None => self.global_read(place, name, *line, out),
                },
                _ => self.take_prefix(place, id.col(), *line, out),
            },
            Expr::Lambda { .. } => self.lambda(e, out),
            // A case with no stored field is a nullary constructor.
            Expr::StructLit { name, line, .. }
                if let Ok(ty) = self.ty_of(e)
                    && self.case_in(&ty, name).is_some_and(|fs| fs.is_empty()) =>
            {
                let ty = ty.into_owned();
                let t = self.no_parts(name, &ty, *line);
                out.push(St::Let(t, case_value(name, Vec::new(), &ty)));
                self.hold(t);
                Ok(Val::Name(t))
            }
            _ => {
                let ty = self.ty_of(e)?.into_owned();
                if is_place_read(e) && self.owns(&ty) && !self.forces(e) {
                    // `best = m.name`: a borrow (`movecheck::names_a_place`),
                    // so a take of it needs a `.copy()`.
                    let place = self.place(e, out)?;
                    let t = self.borrow_name(e, ty, e.line());
                    out.push(St::Let(t, Rhs::Read(place)));
                    self.release_receiver(e, out, true);
                    return Ok(Val::Name(t));
                }
                let rhs = self.rhs(e, out)?;
                // A `panic` leaves no value to name: every row that reads
                // this one follows the `trap`, and [`cut`] drops it.
                if let Rhs::Val(v @ Val::Lit(Lit::Opaque(Opaque::Trapped))) = rhs {
                    return Ok(v);
                }
                // An `if` or `match` expression whose arm yields a borrow
                // yields a borrow (`movecheck::names_a_place`).
                let borrows = matches!(&rhs, Rhs::Val(v) if self.borrows(v));
                let t = if self.lends(e) || borrows {
                    let t = self.borrow_name(e, ty, e.line());
                    if let Rhs::Val(Val::Name(n)) = &rhs {
                        if self.reader_path(e).is_none() {
                            self.named_as(t, Some(*n));
                        }
                    }
                    t
                } else {
                    // `size(if c { names } else { [..] })`: the temporary owns
                    // the result as a `let` would ([`Builder::loop_alias`]).
                    if !rebinding && self.owns(&ty) {
                        self.loop_alias(&rhs, e.line())?;
                    }
                    self.temp(ty, e.line())
                };
                self.quote(t, e);
                self.record_fields(t, e);
                self.bind(t, rhs, out);
                self.hold(t);
                if reads_a_part(e) {
                    self.release_receiver(e, out, false);
                }
                Ok(Val::Name(t))
            }
        }
    }

    /// The nullary constructor `name` of `ty`, bound to a temporary.
    fn nullary(
        &mut self,
        name: &str,
        ty: Type,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        let rhs = match vyrn_frontend::types::is_union(&ty, self.proto.types()) {
            true => case_value(name, Vec::new(), &ty),
            false => self.call(name, &[], line, Some(ty.clone()), None, out)?,
        };
        let t = self.no_parts(name, &ty, line);
        out.push(St::Let(t, rhs));
        self.hold(t);
        Ok(Val::Name(t))
    }

    /// Whether the case `name` of `ty` declares its release.
    fn ends_case(&self, ty: &Type, name: &str) -> bool {
        let named = |t: &Type| vyrn_frontend::types::decl_name(t) == Some(name);
        self.proto.released_whole(ty, &named).is_some()
    }

    /// The temporary for the case `name` of `ty`, which stores nothing. Like a
    /// literal, it owns and borrows nothing, unless the case declares its release.
    fn no_parts(&mut self, name: &str, ty: &Type, line: usize) -> Name {
        if self.ends_case(ty, name) {
            return self.temp(ty.clone(), line);
        }
        let t = self.name("@nullary", ty.clone(), false, line);
        self.body.names[t.index()].borrow = false;
        self.body.names[t.index()].not_owned = Some(NotOwned::Static);
        t
    }

    /// A lambda literal as a closure value. Captures are reads of
    /// the enclosing names, which the enclosing frame still owns; a stored
    /// closure snapshots them and owns its snapshot. A literal a
    /// call's target names is monomorphized away ([`Builder::targets_of`]).
    /// The body is its own frame ([`Builder::lambda_frame`]).
    fn lambda(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Val, Gap> {
        let caps = self.kept_captures(e, out)?;
        let ty = self.ty_of(e).map_or(Type::Unit, Cow::into_owned);
        let t = self.name("@lambda", ty.clone(), self.owns(&ty), e.line());
        // Taken from the cell, so a nested or sibling lambda asks its own
        // position ([`NameInfo::closure_reads`]).
        self.body.names[t.index()].closure_reads = self.closure_reads(e, &caps);
        let key = self.lambda_frame(e, &caps)?;
        out.push(St::Let(t, Rhs::Prim(Op::Closure(key), caps, Some(ty))));
        self.hold(t);
        Ok(Val::Name(t))
    }

    /// Builds the lambda's own frame, judged like a function's, and answers
    /// its key. Captures are borrowed inputs and parameters are `read`.
    /// The plan keys its bindings' rows by the lambda's nodes
    /// under the enclosing function's id. An expression body is a `return`
    /// at the expression.
    fn lambda_frame(&mut self, e: &'a Expr, caps: &[Val]) -> Result<String, Gap> {
        let Expr::Lambda {
            params,
            body,
            line,
            col,
            id: _,
        } = e
        else {
            return gap("a lambda frame of no lambda literal", e.line());
        };
        // The arms of a place an `if` picks build one source expression twice,
        // and the frame reads its captures by name.
        let key = lambda_spelling(&self.body.name, *line, *col);
        let twice = self.frame.in_arm || !self.frame.picked.is_empty();
        if twice && self.body.lambdas.iter().any(|l| l.name == key) {
            return Ok(key);
        }
        let decls = self.proto.types();
        let (ptys, ret): (Vec<Type>, Option<Type>) = match self.ty_of(e).ok() {
            // A `lazy T` field's initializer is a nullary closure.
            Some(t) if vyrn_frontend::types::deferred(&t).is_some() => {
                (Vec::new(), vyrn_frontend::types::deferred(&t).cloned())
            }
            Some(t) => match vyrn_frontend::types::resolve(&t, &decls) {
                Type::Fn(ptys, r) => {
                    // A body its slot does not take. [`fn_slot`] covers a
                    // call's parameter; this covers every other slot.
                    if let LambdaBody::Expr(x) = body {
                        let got = self
                            .ty_of(x)
                            .ok()
                            .map(Cow::into_owned)
                            .filter(|g| *g != Type::Err);
                        let sp = self.body.speech();
                        let refusal =
                            got.and_then(|g| stored_slot(Some(&g), None, &t, &decls, &sp));
                        self.body
                            .mistyped
                            .extend(refusal.map(|r| Said::at(*line, *col, r)));
                    }
                    (ptys, Some(*r))
                }
                _ => return gap("a lambda the checker did not type as a function", *line),
            },
            // An untyped literal, an argument of a monomorphized generic: each
            // parameter takes the type of its first use in the typed body.
            None => {
                let vars = mentions_in_lambda(body);
                let ptys = params
                    .iter()
                    .map(|p| {
                        vars.iter()
                            .find(|v| matches!(v, Expr::Var { name, .. } if *name == p.name))
                            .and_then(|v| self.types.get(&v.id()))
                            .cloned()
                            .unwrap_or(Type::Unit)
                    })
                    .collect();
                (ptys, None)
            }
        };
        if ptys.len() != params.len() {
            return gap("a lambda with the wrong arity for its type", *line);
        }
        let file = self.body.file.clone();
        let spellings = self.body.spellings.clone();
        let export = self.body.export;
        let outer = std::mem::replace(
            &mut self.body,
            Body {
                id: None,
                name: String::new(),
                file,
                spellings,
                export,
                names: Vec::new(),
                params: Vec::new(),
                assumes: Vec::new(),
                released: None,
                ensures: None,
                unmet: None,
                olds: Vec::new(),
                post: Vec::new(),
                bounded: false,
                called: Vec::new(),
                ensured: Vec::new(),
                implied: Vec::new(),
                needs: Vec::new(),
                requires: Vec::new(),
                laws: Vec::new(),
                heads: Vec::new(),
                implied_fns: Vec::new(),
                starts: Vec::new(),
                claims: Vec::new(),
                before: None,
                promises: Vec::new(),
                stmts: Vec::new(),
                lambdas: Vec::new(),
                bounds: Vec::new(),
                indexed: Vec::new(),
                cands: Vec::new(),
                loop_buffers: Vec::new(),
                unbound_drops: Vec::new(),
                refused: Vec::new(),
                mistyped: Vec::new(),
                ends: QuickMap::default(),
                consumes: QuickMap::default(),
                consumed: QuickMap::default(),
            },
        );
        self.body.name = key;
        self.body.id = self.fns.id(&self.body.name);
        let mut rebound_names = vyrn_frontend::hash::QuickSet::default();
        if let LambdaBody::Block(b) = body {
            rebound(b, &mut rebound_names);
        }
        let outer_frame = std::mem::replace(
            &mut self.frame,
            Frame {
                ret,
                rebound: rebound_names,
                ..Frame::default()
            },
        );
        for c in caps {
            let Val::Name(n) = c else {
                continue;
            };
            let info = &outer.names[n.index()];
            let (source, ty, most) = (info.source.clone(), info.ty.clone(), info.most);
            let m = self.name(&source, ty, false, *line);
            self.body.names[m.index()].most = most;
            // A capture is the enclosing frame's; the kernel refuses a take.
            self.body.names[m.index()].borrow_kind = Some(BorrowKind::Capture);
            self.enter(source, m);
            self.body.params.push(m);
        }
        for (p, pt) in params.iter().zip(ptys) {
            let m = self.name(&p.name, pt, false, *line);
            self.body.names[m.index()].borrow_kind = param_borrow(Capability::Read, &p.name, true);
            self.enter(p.name.clone(), m);
            self.body.params.push(m);
        }
        let mut stmts = Vec::new();
        let r = match body {
            LambdaBody::Block(b) => self.block(b, &mut stmts),
            LambdaBody::Expr(x) => self.val(x, &mut stmts).and_then(|v| {
                let ret = self.frame.ret.clone();
                let v = self.fit(v, ret.as_ref(), *line, &mut stmts)?;
                self.return_exit(Some(v), x.id(), *line, &mut stmts)
            }),
        };
        cut(&mut stmts);
        self.body.stmts = stmts;
        if let (Some(owes), LambdaBody::Block(_)) = (self.frame.ret.clone(), body) {
            falls_through(&mut self.body, &owes, |owes| {
                Said::of(*line, e, rule!(LambdaFallsThrough, owes))
            });
        }
        let frame = std::mem::replace(&mut self.body, outer);
        self.frame = outer_frame;
        r?;
        let key = frame.name.clone();
        self.body.lambdas.push(frame);
        Ok(key)
    }

    /// The names of this body a lambda mentions, as a place or as a callee
    /// (`n -> f(n) + 1` captures `f`), in [`lambda_captures`]'s order, each
    /// resolved by [`Builder::lookup`], not a shadowed one (#483). Not
    /// `ast::mentions_place`: it answers `true` for every name in a block
    /// body, and a capture is a read.
    fn captures(&self, e: &Expr) -> Vec<Val> {
        self.captures_beside(e, &[])
    }

    /// [`Builder::captures`], with the module state the call lends the lambda
    /// ([`Builder::lent_state`]).
    fn captures_beside(&self, e: &Expr, state: &[Name]) -> Vec<Val> {
        let Expr::Lambda { params, body, .. } = e else {
            return Vec::new();
        };
        let locals = params.iter().map(|p| p.name.clone()).collect();
        let bound = |n: &str| {
            let of = |s: &&Name| self.body.names[s.index()].source == n;
            self.lookup(n).or_else(|| state.iter().find(of).copied())
        };
        lambda_captures(body, locals, &|n| bound(n).is_some())
            .iter()
            .filter_map(|n| bound(n).map(Val::Name))
            .collect()
    }

    /// A name for each module state the lambda `a` reads, where the clause of its
    /// parameter `p` lets it use none: the call reads the state once and the lambda
    /// captures it.
    fn lent_state(&mut self, p: &vyrn_frontend::ast::Param, a: &Expr) -> Result<Vec<Name>, Gap> {
        let program = self.program;
        let (Expr::Lambda { params, body, .. }, true) = (a, lends_state(p, a)) else {
            return Ok(Vec::new());
        };
        let locals = params.iter().map(|p| p.name.clone()).collect();
        let state = lambda_captures(body, locals, &|n| {
            self.lookup(n).is_none() && program.globals.iter().any(|g| g.name == n)
        });
        if state.is_empty() {
            return Ok(Vec::new());
        }
        let mentions = mentions_in_lambda(body);
        let mut out = Vec::with_capacity(state.len());
        for g in state {
            let of = |v: &&&Expr| matches!(v, Expr::Var { name, .. } if *name == g);
            // State a call changes in place has no type of its own there, and is not read.
            let Some((ty, line)) = (mentions.iter().filter(of))
                .find_map(|v| Some((self.ty_of(v).ok()?.into_owned(), v.line())))
            else {
                continue;
            };
            out.push(self.name(&g, ty, false, line));
        }
        Ok(out)
    }

    /// The captures of a closure that is a value: [`Builder::captures`], but where
    /// the body reads nothing of a captured record except fields that own no heap,
    /// each such field, read here, takes the record's place. A closure keeps what it
    /// captures, so it then keeps no copy of the rest, and no borrow of the record.
    fn kept_captures(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Vec<Val>, Gap> {
        let Expr::Lambda { params, body, .. } = e else {
            return Ok(Vec::new());
        };
        let captured = self.captures(e);
        let owner = |v: &Val| match v {
            Val::Name(n) => self.owns(&self.body.names[n.index()].ty),
            Val::Lit(_) => false,
        };
        if !captured.iter().any(owner) {
            return Ok(captured);
        }
        let locals = params.iter().map(|p| p.name.clone()).collect();
        let fields = field_reads(body, locals, &|root, x| {
            (self.lookup(root)).is_some_and(|n| owner(&Val::Name(n)))
                && !self.forces(x)
                && self.length_member(x).is_none()
                && self.ty_of(x).is_ok_and(|t| !self.owns(&t))
        });
        let mut caps = Vec::new();
        for v in captured {
            let source = match &v {
                Val::Name(n) => self.body.names[n.index()].source.clone(),
                Val::Lit(_) => String::new(),
            };
            let of: Vec<_> = fields.iter().filter(|(root, ..)| *root == source).collect();
            if of.is_empty() {
                caps.push(v);
            }
            for (_, path, x) in of {
                let ty = self.ty_of(x)?.into_owned();
                let place = self.place(x, out)?;
                let t = self.temp(ty, x.line());
                self.body.names[t.index()].source.clone_from(path);
                out.push(St::Let(t, Rhs::Read(place)));
                caps.push(Val::Name(t));
            }
        }
        Ok(caps)
    }

    /// The capture that stands for the field `e` reads ([`Builder::kept_captures`]).
    fn captured_field(&self, e: &Expr) -> Option<Name> {
        let mut root = e;
        while let Expr::Field { expr, .. } = root {
            root = expr;
        }
        // Every field read asks this, so it compares the path in place and spells none.
        let in_scope = matches!(root, Expr::Var { name, .. } if self.lookup(name).is_some());
        (!in_scope)
            .then(|| self.frame.scope.iter().rev().find(|(n, _)| spells(n, e)))
            .flatten()
            .map(|(_, n)| *n)
    }

    /// [`NameInfo::closure_reads`] for one lambda literal.
    fn closure_reads(&mut self, e: &Expr, caps: &[Val]) -> Option<Vec<Name>> {
        if self.frame.call_keeps.take() == Some(false) {
            return None;
        }
        let Expr::Lambda { body, .. } = e else {
            return None;
        };
        // Mentions, not captures: a captured callee is no value the closure
        // holds.
        let vars = mentions_in_lambda(body);
        Some(
            caps.iter()
                .filter_map(|v| match v {
                    Val::Name(n) => Some(*n),
                    Val::Lit(_) => None,
                })
                .filter(|n| reads_place(&vars, &self.body.names[n.index()].source))
                .collect(),
        )
    }

    /// A read of module state as a value: a borrow of the global, which no
    /// frame may take. `e` is the expression that has the type.
    fn global_read(
        &mut self,
        e: &'a Expr,
        name: &str,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        self.unknown_at(e);
        let ty = self.ty_of(e)?.into_owned();
        let t = if self.owns(&ty) {
            self.borrow_name(e, ty, line)
        } else {
            self.temp(ty, line)
        };
        out.push(St::Let(t, Rhs::Read(Place::Global(name.to_string()))));
        Ok(Val::Name(t))
    }

    /// The `consume p` prefix. Its refusals are about the keyword,
    /// which the kernel does not see, so they are stated here.
    fn take_prefix(
        &mut self,
        e: &'a Expr,
        kw: usize,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Val, Gap> {
        take_names_a_place(e, &self.own.place_names, line, false)?;
        self.consume_names_a_borrow(e, line, Some(kw))?;
        if self.in_module_state(e) {
            return self.read_val(e, out);
        }
        self.take_place(e, out, (line, kw))
    }

    /// Whether `e` is module state or a place inside it. Nothing may take module
    /// state, so `consume g.f` reads the place, as `consume g` does, and the
    /// kernel refuses the read where an owner receives it. A take would leave
    /// a hole that the audited teardown frees again (#469).
    fn in_module_state(&self, e: &Expr) -> bool {
        vyrn_frontend::ast::place_path(e).is_some_and(|(root, _)| {
            self.lookup(&root).is_none() && self.program.globals.iter().any(|g| g.name == root)
        })
    }

    /// Refuses a prefix `consume` of a borrow (a `read` or `modify` parameter,
    /// a capture), which would hand somebody else's buffer away. Stated at
    /// the keyword: the write-back of `s.dense.push(i)` has none and changes
    /// no owner. The
    /// refusal names the root, as `movecheck::check_take` does; a heapless
    /// root is no borrow. Where the keyword sits at column `kw`, the edits
    /// copy the place instead ([`Builder::uncopy`]).
    fn consume_names_a_borrow(
        &self,
        e: &'a Expr,
        line: usize,
        kw: Option<usize>,
    ) -> Result<(), Gap> {
        let Some((root, path)) = vyrn_frontend::ast::place_path(e) else {
            return Ok(());
        };
        let Some(n) = self.lookup(&root) else {
            return Ok(());
        };
        let info = &self.body.names[n.index()];
        match &info.borrow_kind {
            // The sentence names the root; the fixes name the path.
            Some(k) if info.borrow => {
                let what = k.what(&root);
                let more = k.fixes(&path, info.copies());
                let kw = kw.filter(|_| info.copies());
                let fixes = kw.map_or_else(Vec::new, |kw| self.uncopy(e, (line, kw)));
                let d = crate::rules::refusal(line, rule!(ConsumedBorrow, root, what), more);
                refused(d.with_fixes(fixes))
            }
            _ => Ok(()),
        }
    }

    /// Answers a join arm's yield of a name bound outside the construct
    /// (`let rel = if p == "" { st } else { p + "/" + st }`) and outside the
    /// enclosing loop. The yield moves the name, and the kernel releases it
    /// on the edges that do not; inside a loop the move would repeat every
    /// turn, and the `let` that owns the result refuses
    /// ([`Builder::loop_alias`]). A rebind hands the name back and is not
    /// refused.
    ///
    /// `mark` is the name count before the arms were lowered, which tells an
    /// outside name from a payload binder minted inside the arm.
    fn alias_out(&self, e: &Expr, v: &Val, mark: usize) -> Option<(String, Option<Spelled>)> {
        let Val::Name(m) = v else { return None };
        let m = m.index();
        // Only an owning name can be freed twice. A loop variable is minted
        // above the loop mark, so each turn's element is its own.
        (m < mark
            && self.body.names[m].releases
            && self.frame.loop_marks.last().is_some_and(|lm| m < *lm))
        .then(|| (self.body.names[m].source.clone(), self.spelled(e)))
    }

    /// Notes the operand `e`, lowered to `v`, at `slot`. Only a `mut` name or a
    /// place stands as itself; every other operand has a value of its own.
    fn operand(&mut self, slot: (usize, usize), e: &'a Expr, v: &Val, takes: bool, at: usize) {
        if matches!(v, Val::Name(n) if self.body.names[n.index()].mutable) {
            self.frame.operands.push(Operand { slot, at, e, takes });
        }
    }

    /// Ends the operand lists `lists`, whose operands stand in the frame from
    /// `from` on. The operands of an expression are evaluated in written
    /// order, so one that names what the rows of a later one write takes its
    /// value before them. Where nothing writes it, the use reads it in place.
    fn in_order<T: Holds, const N: usize>(
        &mut self,
        from: usize,
        lists: [&mut [T]; N],
        out: &mut Vec<St>,
    ) {
        let first = self.frame.operands.get(from).map_or(out.len(), |o| o.at);
        if crate::kernel::lends(&out[first..]) {
            for k in from..self.frame.operands.len() {
                let o = self.frame.operands[k];
                let (rows, to) = (out.len(), &mut lists[o.slot.0][o.slot.1]);
                if let Some(v) = to.val() {
                    self.settle(v, o, out);
                } else if let Some(p) = to.place() {
                    self.pin(p, o.at, o.e, out);
                }
                let more = out.len() - rows;
                (self.frame.operands[k + 1..].iter_mut()).for_each(|o| o.at += more);
            }
        }
        self.frame.operands.truncate(from);
    }

    /// Names the value the operand `v` has at `o.at` where a later row writes
    /// it. A value that owns heap is not copied: the name borrows it, or takes
    /// it where the use does, and the judgment refuses the write under it.
    fn settle(&mut self, v: &mut Val, o: Operand<'a>, out: &mut Vec<St>) {
        let Val::Name(n) = *v else { return };
        let rows = &out[o.at..];
        if !self.body.names[n.index()].mutable
            || !crate::kernel::lends(rows)
            || !crate::kernel::modifies(rows, Root::N(n), "", &self.body.names)
        {
            return;
        }
        let ty = self.body.names[n.index()].ty.clone();
        let (t, read) = match self.owns(&ty) && !o.takes {
            true => {
                let t = self.borrow_temp(ty, o.e.line());
                let source = self.body.names[n.index()].source.clone();
                if matches!(o.e, Expr::Var { name, .. } if *name == source) {
                    self.spell_take(o.e, t);
                }
                self.body.names[t.index()].path = Some(source);
                (t, Rhs::Read(Place::Name(n)))
            }
            false => (self.temp(ty, o.e.line()), Rhs::Val(Val::Name(n))),
        };
        self.note_read(t, &read);
        out.insert(o.at, St::Let(t, read));
        *v = Val::Name(t);
    }

    /// Settles the indices and keys of `place`, the place of `e`, which the
    /// rows from `at` on may write ([`Builder::settle`]).
    fn pin(&mut self, place: &mut Place, at: usize, e: &'a Expr, out: &mut Vec<St>) {
        let (Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _)) = &mut *place else {
            return;
        };
        self.pin(b, at, e, out);
        if let Place::Elem(_, i) | Place::Key(_, i) = place {
            let (slot, takes) = ((0, 0), false);
            self.settle(i, Operand { slot, at, e, takes }, out);
        }
    }

    /// `consume x.f`, a move out of a sub-place, with the line and column of
    /// the keyword. The value leaves into an owned name, and the base keeps a
    /// hole its release walks around. This is where a binding's holes are
    /// stated.
    fn take_place(
        &mut self,
        e: &'a Expr,
        out: &mut Vec<St>,
        kw: (usize, usize),
    ) -> Result<Val, Gap> {
        let ty = self.ty_of(e)?.into_owned();
        let place = self.place(e, out)?;
        self.frame.pending_receiver = None;
        if let Some((n, path)) = crate::kernel::root_of(&place) {
            let fixes = self.uncopy(e, kw);
            let key = (self.frame.stmt, n, path.clone());
            self.body.consumes.entry(key).or_insert(fixes);
            let bty = &self.body.names[n.index()].ty;
            let module = self.body.file.as_deref();
            match vyrn_frontend::declared::hole_walk(self.proto, bty, &path, module) {
                Err(Some(t)) => {
                    let p = vyrn_frontend::ast::place_path(e).map_or_else(String::new, |(_, p)| p);
                    return self.taken_apart(&format!("consume {p}"), &t, kw);
                }
                Ok(()) if path.len() > 1 => {
                    let hs = &mut self.body.names[n.index()].holes;
                    if !hs.contains(&path) {
                        hs.push(path);
                        hs.sort();
                    }
                }
                _ => {}
            }
        }
        let t = self.temp(ty, e.line());
        out.push(St::Let(t, Rhs::Take(place)));
        self.hold(t);
        Ok(Val::Name(t))
    }

    /// The String `jsonSchema<T>()` renders from `T`'s declaration at compile
    /// time, at the arguments `T` is written with.
    fn schema(&self, e: &Expr) -> Option<Lit> {
        let Expr::Call {
            name, type_args, ..
        } = e
        else {
            return None;
        };
        let [vyrn_frontend::ast::Arg::Type(ty)] = type_args.as_slice() else {
            return None;
        };
        if name != "jsonSchema" {
            return None;
        }
        let types = self.proto.types();
        let decl = vyrn_frontend::types::instance(ty, types)?;
        Some(Lit::Str(vyrn_frontend::types::json_schema_string(
            &decl, types,
        )))
    }

    /// The row `x.toString()` is, where `x::Show.toString()` names the call: the checker
    /// types both by it.
    fn row_named(&self, form: &CallForm, name: &str) -> Option<String> {
        let CallForm::Protocol(p) = form else {
            return None;
        };
        prelude::protocol_named(&self.program.protocols, p)?;
        prelude::named_row(p, name).map(str::to_string)
    }

    /// The `impl Show` function a `print`, `@str` or `value` of one argument
    /// calls, where the program declares it.
    fn render_callee(&self, name: &str, args: &[Expr]) -> Option<String> {
        let [a] = args else { return None };
        if crate::argument_role(name) != Some(Role::Show) {
            return None;
        }
        let t = self.ty_of(a).ok()?;
        let base = vyrn_frontend::types::resolve(&t, self.proto.types());
        vyrn_frontend::types::show_dispatch(&self.program.impls, &t, &base, self.proto.types())
            .filter(|f| self.declared(f).is_some())
    }

    /// The box of a tag's hole `e`: the case of the union `to` whose one field
    /// has `e`'s type, else the case whose integer holds each value of it, else
    /// the `String` case with `e`'s text. A case owns what it holds, so a
    /// `String` read out of a place is copied first (#512). `None` in a generic
    /// body, where each instance picks.
    fn hole(
        &mut self,
        e: &'a Expr,
        args: &'a [Expr],
        line: usize,
        to: Option<Type>,
        out: &mut Vec<St>,
    ) -> Result<Option<Rhs>, Gap> {
        let decls = self.proto.types();
        let written = self.ty_of(e)?;
        let of = vyrn_frontend::types::resolve(&written, decls);
        let (Some(to), false) = (to, matches!(of, Type::Param(_))) else {
            return Ok(None);
        };
        let Type::Enum(cases) = vyrn_frontend::types::resolve(&to, decls) else {
            return gap("a hole boxed into no union", line);
        };
        let case = |fits: &dyn Fn(&Type) -> bool| {
            cases.iter().find_map(|c| match c.payload.as_slice() {
                [held] if fits(&vyrn_frontend::types::resolved(held, decls)) => {
                    Some((c.name.clone(), held.clone()))
                }
                _ => None,
            })
        };
        let text = self.render_callee(vyrn_frontend::ast::TAG_VALUE, args);
        if let (None, Some((name, _))) = (&text, case(&|held| *held == of)) {
            let v = if of.is_string() && (vyrn_frontend::project::is_place_read(e) || self.lends(e))
            {
                let copy = self.call(COPY, args, line, Some(Type::string()), None, out)?;
                let c = self.temp(Type::string(), line);
                self.bind(c, copy, out);
                Val::Name(c)
            } else {
                self.val(e, out)?
            };
            return Ok(Some(case_value(&name, vec![held(v)], &to)));
        }
        let inside = |held: &Type| match (crate::model::bounds(held), crate::model::bounds(&of)) {
            (Some(h), Some(o)) => h.0 <= o.0 && o.1 <= h.1,
            _ => false,
        };
        if let (None, Some((name, int))) = (&text, case(&inside)) {
            let v = self.val(e, out)?;
            let t = self.temp(int.clone(), line);
            out.push(St::Let(
                t,
                Rhs::Prim(Op::Conv(int.clone()), vec![v], Some(int)),
            ));
            return Ok(Some(case_value(&name, vec![held(Val::Name(t))], &to)));
        }
        let Some((name, _)) = case(&|held| held.is_string()) else {
            return gap("a hole's union with no case for text", line);
        };
        let shown = self.call(
            text.as_deref().unwrap_or("@str"),
            args,
            line,
            Some(Type::string()),
            None,
            out,
        )?;
        let t = self.temp(Type::string(), line);
        self.bind(t, shown, out);
        Ok(Some(case_value(&name, vec![held(Val::Name(t))], &to)))
    }

    /// `@copy` of the read `e`. The copy drains its operand as a call does: a
    /// temporary the read left (`pieces()` of `pieces()[0]`) is dropped once
    /// the copy is bound.
    fn copy_of(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        self.frame.drain += 1;
        let v = self.read_at(e, out, None);
        self.frame.drain -= 1;
        self.copy_rhs(v?, e)
    }

    /// The copy of `v`, the value of `e`: the type's `impl Copy` where it has
    /// one, `@copy` otherwise.
    fn copy_rhs(&mut self, v: Val, e: &Expr) -> Result<Rhs, Gap> {
        self.frame.pending_copy = true;
        let copied = self.answered(Role::Copy, e);
        let (callee, kind, solved) = match copied {
            Some((id, f, solved)) => (f, Callee::Fn(id), solved),
            None => {
                let row = match self.copies_by_impl(e)? {
                    true => COPY_PARTS,
                    false => COPY,
                };
                (row.to_string(), Callee::Reserved, Vec::new())
            }
        };
        Ok(Rhs::Call {
            callee,
            args: vec![(Arg::Val(v), Capability::Read)],
            write_back: false,
            kind,
            ret: Some(self.ty_of(e)?.into_owned()),
            solved,
            targets: Vec::new(),
            awaits: None,
        })
    }

    /// Whether a copy of the value of `e` runs an `impl Copy` of a part.
    fn copies_by_impl(&self, e: &Expr) -> Result<bool, Gap> {
        Ok(self.proto.runs_copy(&*self.ty_of(e)?))
    }

    /// Whether `e` is a heap element of a temporary (`pieces()[0]`) or a
    /// heap field under one (`pieces()[0].s`), stated as `@copy` of the read
    /// (#537): the temporary is released whole after the consumer, so the
    /// taker must own a copy. A type with `impl Copy` is copied by the impl
    /// only where the borrow has no lowering: an element itself, not a field
    /// under one and not a scrutinee, which both stay borrows.
    fn copies_a_part(&self, e: &Expr) -> bool {
        let mut at = e;
        while let Expr::Field { expr, .. } = at {
            at = expr;
        }
        matches!(at, Expr::Call { name, args, .. }
            if name == vyrn_frontend::project::AT && args.len() == 2 && !is_place_read(&args[0]))
            && self.ty_of(e).is_ok_and(|t| {
                self.owns(&t)
                    && ((self.program.impls)
                        .method(
                            Role::Copy.name(),
                            &t,
                            Role::Copy.member(0),
                            self.proto.types(),
                        )
                        .is_none()
                        || (std::ptr::eq(at, e) && self.frame.scrutinee != Some(e.id())))
            })
    }

    /// Whether `name(args)` at `e` is a read that owns no heap: an element of
    /// a builtin array, a String's byte, or a map's entry, whose `Option` the
    /// runtime's lookup builds. A receiver that is no place is bound to a
    /// temporary and released after the read, as a field's is.
    fn reads_an_element(&self, name: &str, args: &[Expr], e: &Expr) -> bool {
        name == vyrn_frontend::project::AT
            && args.len() == 2
            && self.ty_of(e).is_ok_and(|t| !self.owns(&t))
            && self.ty_of(&args[0]).is_ok_and(|t| {
                let t = vyrn_frontend::types::represented(&t, self.proto.types());
                matches!(&*t, Type::App(Head::Intrinsic(Intrinsic::Map), _)) || t.is_seq()
            })
    }

    /// An expression as the right-hand side of a `let`. The temporaries its
    /// own reads queued are left in `after_of_rhs` for the binding that
    /// follows; an enclosing expression's are kept aside meanwhile, so a
    /// nested read cannot drop what an outer one is about to read.
    fn rhs(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        if let Some(joined) = self.branches(e, out)? {
            return Ok(joined);
        }
        let outer = std::mem::take(&mut self.frame.after);
        let held = self.frame.held.len();
        let mut r = match e {
            Expr::Call {
                mark: Mark::Fork, ..
            } => self.fork(e, out),
            _ => self.rhs_inner(e, out),
        };
        match &mut r {
            Ok(Rhs::Call { awaits, .. })
                if matches!(
                    e,
                    Expr::Call {
                        mark: Mark::Await,
                        ..
                    }
                ) =>
            {
                match self.leave_cancel(e, held) {
                    Ok(c) => *awaits = Some(Box::new(c)),
                    Err(g) => r = Err(g),
                }
            }
            Ok(Rhs::Call { .. }) => {}
            Ok(_) => self.awaits_nothing(e),
            Err(_) => {}
        }
        self.frame.held.truncate(held);
        let mine = std::mem::replace(&mut self.frame.after, outer);
        self.frame.after_of_rhs = mine;
        r
    }

    /// The call `e` where it writes an element that an `if` picks: a branch
    /// whose arms each make the call on their own place, and the name the two
    /// results join in. `None` where every place is one.
    fn branches(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Option<Rhs>, Gap> {
        let Expr::Call { args, line, .. } = e else {
            return Ok(None);
        };
        if !self.program.expansions.picks() {
            return Ok(None);
        }
        let Some((k, prologue, pick)) =
            (args.iter().enumerate()).find_map(|(k, a)| self.unpicked(a).map(|(p, e)| (k, p, e)))
        else {
            return Ok(None);
        };
        // The branch runs before the arguments, so none may do work first.
        if args[..k].iter().any(vyrn_frontend::project::calls) {
            self.body
                .mistyped
                .push(Said::line(*line, rule!(PickedAfterCall)));
            return gap("a call before the place an `if` picks", *line);
        }
        let Some((cond, places)) = vyrn_frontend::project::choice(pick) else {
            return gap("a pick that is no `if`", *line);
        };
        self.prologue(prologue, *line, out)?;
        let ty = self.ty_of(e)?.into_owned();
        let res = (ty != Type::Unit).then(|| self.temp(ty.clone(), *line));
        let cond = self.condition(cond, "if", *line, out)?;
        let mark = self.body.names.len();
        let (scope, held) = (self.frame.scope.len(), self.frame.held.len());
        let mut arms = [Vec::new(), Vec::new()];
        let mut yields = Vec::new();
        for (arm, place) in arms.iter_mut().zip(places) {
            self.frame.picked.insert(pick.id(), place);
            match res {
                None => self.discard(e, e.id(), arm)?,
                Some(res) => {
                    let v = self.val(e, arm)?;
                    yields.push(v.clone());
                    arm.push(St::Store {
                        place: Place::Name(res),
                        value: v,
                        old: Old::Nothing,
                        line: *line,
                        col: 0,
                        site: Site::None,
                        releases: false,
                        holes: Vec::new(),
                    });
                }
            }
            self.frame.scope.truncate(scope);
            self.frame.held.truncate(held);
        }
        self.frame.picked.remove(&pick.id());
        let at = out.len();
        let ([then, els], site) = (arms, NodeId::default());
        out.push(St::If {
            cond,
            then,
            els,
            site,
        });
        Ok(Some(Rhs::Val(match res {
            Some(res) => {
                self.join_borrows(res, &yields, (at, mark), site, out);
                Val::Name(res)
            }
            None => Val::Name(self.temp(ty, *line)),
        })))
    }

    /// The first `if` on the way to the place a `modify` argument `recv`
    /// names whose arm is not picked, and the statements that run before it.
    /// An `if` the program wrote as the argument is a value and picks no place.
    fn unpicked(&self, recv: &'a Expr) -> Option<(Vec<&'a Stmt>, &'a Expr)> {
        let mut before = Vec::new();
        let mut at = recv;
        loop {
            if !std::ptr::eq(at, recv) && vyrn_frontend::project::choice(at).is_some() {
                at = match self.frame.picked.get(&at.id()) {
                    Some(arm) => arm,
                    None => return Some((before, at)),
                };
                before.clear();
                continue;
            }
            let ty = |e: &Expr| self.ty_of(e).ok().map(Cow::into_owned);
            let p = (self.program.expansions).modified(
                &self.program.impls,
                self.proto.types(),
                at,
                ty,
            )?;
            before.extend(&p.prologue);
            at = &p.place;
        }
    }

    /// Whether the way to the place `at` passes an `if` whose arm is picked.
    fn picks(&self, mut at: &'a Expr) -> bool {
        if self.frame.picked.is_empty() {
            return false;
        }
        let ty = |e: &Expr| self.ty_of(e).ok().map(Cow::into_owned);
        loop {
            if self.frame.picked.contains_key(&at.id()) {
                return true;
            }
            match (self.program.expansions).modified(
                &self.program.impls,
                self.proto.types(),
                at,
                ty,
            ) {
                Some(p) => at = &p.place,
                None => return false,
            }
        }
    }

    /// `fork f(..)` at `e`: the call, built as a call on its own, whose task
    /// owns every argument, so each is taken as a `consume` parameter takes
    /// it ([`Callee::Fork`]). A call that cannot start a task and a `modify`
    /// argument, which the task may outlive, are refused where they stand.
    fn fork(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        let Expr::Call { args, line, .. } = e else {
            unreachable!("`Builder::rhs` forks only a call");
        };
        let r = self.rhs_inner(e, out)?;
        let forked = match &r {
            Rhs::Call {
                kind,
                write_back: false,
                awaits: None,
                ..
            } => Forked::of(*kind),
            _ => None,
        };
        let (
            Some(kind),
            Rhs::Call {
                callee,
                args: taken,
                solved,
                targets,
                ..
            },
        ) = (forked, &r)
        else {
            let callee = match &r {
                Rhs::Call { callee, .. } => prelude::method_surface(callee),
                _ => "",
            };
            let refusal = rule!(ForkNoWait, callee = DeclName(callee));
            (self.body.refused).push(Said::of(*line, e, refusal));
            return Ok(r);
        };
        if let Some(i) = taken.iter().position(|(_, c)| *c == Capability::Modify) {
            let place = args.get(i).map_or_else(String::new, written);
            let refusal = rule!(ForkModify, arg = i + 1, callee = DeclName(callee), place);
            (self.body.refused).push(Said::of(*line, e, refusal));
        }
        // A call specialized over a function value reads the value's captures where the
        // caller holds them, and the task may outlive the caller.
        if !targets.is_empty() {
            let refusal = rule!(ForkTakesValue, callee = DeclName(callee));
            (self.body.refused).push(Said::of(*line, e, refusal));
        }
        // The task takes the temporaries a read argument would have released after the row.
        for (a, _) in taken {
            if let Arg::Val(Val::Name(t)) = a {
                self.frame.after.retain(|n| n != t);
            }
        }
        Ok(Rhs::Call {
            callee: callee.clone(),
            args: (taken.iter())
                .map(|(a, c)| match c {
                    Capability::Modify => (a.clone(), *c),
                    _ => (a.clone(), Capability::Consume),
                })
                .collect(),
            write_back: false,
            kind: Callee::Fork(kind),
            ret: self.produced(e),
            solved: solved.clone(),
            targets: targets.clone(),
            awaits: None,
        })
    }

    /// The cancellation edge of the awaited call at `site`, built while its
    /// row is: the rows a `?`'s failure exit runs ([`Builder::leave_try`]),
    /// over the temporaries held before the call (the first `held`), then the
    /// call's own read temporaries, which its binding would release, then the
    /// plan's releases.
    fn leave_cancel(&mut self, call: &Expr, held: usize) -> Result<Await, Gap> {
        let site = call.id();
        let mut rows = Vec::new();
        self.leave_loops(&mut rows);
        for &t in &self.frame.held[..held] {
            if self.body.names[t.index()].binding.is_none() {
                rows.push(St::Drop(t, Site::None, 0, None));
            }
        }
        for &t in &self.frame.after {
            rows.push(St::Drop(t, Site::None, 0, None));
        }
        self.drops_at(Exit::Cancel, site, &mut rows)?;
        Ok(Await {
            rows,
            site,
            line: call.line(),
            bound: self.of_a_bound(call),
        })
    }

    /// Whether `call` is of a member of a type parameter's bound: `x.f()` with
    /// `x: T`, or `T.f()`.
    fn of_a_bound(&self, call: &Expr) -> bool {
        let Expr::Call { name, args, .. } = call else {
            return false;
        };
        let member = |x: &Expr| self.protocol_member(name, x, None).is_some();
        args.first().is_some_and(member)
            || (name.split_once('.'))
                .is_some_and(|(t, _)| self.bounds.is_some_and(|b| b.contains_key(t)))
    }

    /// Refuses the `await` on `e` where the core states the call as no call
    /// row, such as an element read or a trap: it waits for nothing. Every
    /// other mark goes to its call row ([`Builder::rhs`]).
    fn awaits_nothing(&mut self, e: &Expr) {
        if let Expr::Call {
            mark: Mark::Await,
            name,
            line,
            ..
        } = e
        {
            if self.of_a_bound(e) {
                return;
            }
            let callee = prelude::method_surface(name);
            (self.body.refused).push(Said::of(*line, e, rule!(AwaitNoWait, callee)));
        }
    }

    /// Releases the temporaries queued in `after` since `mark`, where no
    /// `rhs` drains them: a place read's key (`m["k".copy()]`) or an operand.
    fn drop_since(&mut self, mark: usize, out: &mut Vec<St>) {
        for t in self.frame.after.split_off(mark) {
            out.push(St::Drop(t, Site::None, 0, None));
        }
    }

    /// Holds the temporary `t` until its consumer runs, where it owns heap.
    fn hold(&mut self, t: Name) {
        if self.body.names[t.index()].releases {
            self.frame.held.push(t);
        }
    }

    /// The rows a `?`'s failure exit runs before its return: the enclosing
    /// loops, the held temporaries, then the plan's releases. A keyed
    /// temporary (a scrutinee) is the plan's.
    fn leave_try(&mut self, tid: NodeId, out: &mut Vec<St>) -> Result<(), Gap> {
        self.leave_loops(out);
        for &t in &self.frame.held {
            if self.body.names[t.index()].binding.is_none() {
                out.push(St::Drop(t, Site::None, 0, None));
            }
        }
        self.drops_at(Exit::Try, tid, out)
    }

    /// `a && b` as `if a { b } else { false }`, and `a || b` as
    /// `if a { true } else { b }`, storing into a `Bool` temporary on each
    /// edge. The checker refuses any operand but `Bool`. The plan keys the
    /// edge rows by the operator's expression `site`: the right operand may
    /// take a name the other edge still holds.
    fn short_circuit(
        &mut self,
        op: BinOp,
        lhs: &'a Expr,
        rhs: &'a Expr,
        site: NodeId,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let res = self.temp(Type::Bool, line);
        let store = |value| stored_in(res, value, line);
        // The left operand runs where the expression does, and the emitter
        // drains its temporaries at the operator (`Fn_::binary`).
        self.frame.drain += 1;
        let cond = self.read_val(lhs, out)?;
        let (mark, scope) = (self.frame.after.len(), self.frame.scope.len());
        let mut taken = Vec::new();
        let v = self.read_val(rhs, &mut taken)?;
        taken.push(store(v));
        // The right operand's temporaries are released on its edge, the only
        // path that evaluates it, and what it binds ends there.
        self.drop_since(mark, &mut taken);
        self.frame.drain -= 1;
        let decided = vec![store(Val::Lit(Lit::Bool(op == BinOp::Or)))];
        let (mut then, mut els) = if op == BinOp::And {
            (taken, decided)
        } else {
            (decided, taken)
        };
        self.edge_drops(site, 0, &mut then)?;
        self.edge_drops(site, 1, &mut els)?;
        self.frame.scope.truncate(scope);
        out.push(St::If {
            cond,
            then,
            els,
            site,
        });
        Ok(Rhs::Val(Val::Name(res)))
    }

    fn rhs_inner(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Rhs, Gap> {
        let e = self.unconverted(e);
        match e {
            // Named again because this match is exhaustive on purpose: a new
            // `Expr` variant must fail to compile. `lit_of` says what each is.
            Expr::Str(s, _) if self.literal_impl(e).is_some() => {
                let f = self.literal_impl(e).unwrap_or_default();
                let ty = self.ty_of(e)?.into_owned();
                let solved =
                    self.impl_args(&f, vec![Some(Cow::Owned(Type::string()))], Some(&ty), &[]);
                let (Some(id), Some(solved)) = (self.fn_id(&f), solved) else {
                    return gap_d(
                        "a string literal whose `FromString` member has no body",
                        &f,
                        e.line(),
                    );
                };
                Ok(Rhs::Call {
                    callee: f,
                    args: vec![(Arg::Val(Val::Lit(Lit::Str(s.clone()))), Capability::Read)],
                    write_back: false,
                    kind: Callee::Fn(id),
                    ret: Some(ty),
                    solved,
                    targets: Vec::new(),
                    awaits: None,
                })
            }
            Expr::Int(_, _)
            | Expr::Byte(_, _)
            | Expr::Float(_, _)
            | Expr::Bool(_, _)
            | Expr::Str(_, _) => match lit_of(e) {
                Some(l) => Ok(Rhs::Val(Val::Lit(l))),
                None => gap("a literal form `lit_of` does not answer", e.line()),
            },
            // A `let` builds a nullary constructor in its own slot, as it
            // builds `Some(v)`; [`Builder::nullary`] names one elsewhere.
            Expr::Var { name, line, id: _ }
                if self.lookup(name).is_none() && self.is_nullary(name) =>
            {
                let ty = self.ty_of(e)?.into_owned();
                self.call(name, &[], *line, Some(ty), None, out)
            }
            Expr::Var { .. } | Expr::Consume { .. } => Ok(Rhs::Val(self.val(e, out)?)),
            Expr::Forall { line, .. } | Expr::Bounded { line, .. } => {
                gap("a quantifier, which the checker refuses in a body", *line)
            }
            Expr::Unary { op, expr, line, .. } => {
                let sign = Sign::Un(*op);
                if let Some(by) = self.unary_impl(prelude::operator(sign), expr) {
                    self.frame.drain += 1;
                    let v = [self.read_arg(expr, out, OPERANDS, 0)?];
                    self.frame.drain -= 1;
                    if let Some(at) = self.unary_impl(prelude::in_place(sign), expr) {
                        if let Some(v) = self.in_place(at, &by.ret, expr, &v, out)? {
                            return Ok(Rhs::Val(v));
                        }
                    }
                    return self.member_call(by.callee, by.solved, by.ret, v, *line);
                }
                let v = self.read_val(expr, out)?;
                Ok(self.operated(Op::Un(*op), vec![v], self.produced(e), *line, out))
            }
            Expr::Binary {
                op,
                lhs,
                rhs,
                line,
                id: _,
            } => {
                // `&&` and `||` are control flow: the right operand may not run.
                if matches!(op, BinOp::And | BinOp::Or) {
                    return self.short_circuit(*op, lhs, rhs, e.id(), *line, out);
                }
                // An operator drains its operands' temporaries in both
                // compiled backends (`binary`, `gen_binary`).
                self.frame.drain += 1;
                // A String `+` is `@concat`, and a comparison and a `=~` read
                // operands the same way, so an allocating operand is an
                // argument at `(@concat, side)`. A `+` concatenates where its
                // own type has std/types/builtins' `Add` and is no number.
                let concat = matches!(op, BinOp::Add)
                    && self.ty_of(e).is_ok_and(|t| {
                        let t = vyrn_frontend::types::resolved(&t, self.proto.types());
                        prelude::built_in(Role::Add.name(), &t) && !t.is_numeric()
                    });
                if concat && self.frame.appends.take_if(|a| *a == e.id()).is_some() {
                    self.frame.drain -= 1;
                    return self.str_append(e, out);
                }
                let sign = Sign::Bin(*op);
                let by = self.operator_impl(prelude::operator(sign), lhs, rhs);
                let compares = op.compare().is_some() || by.is_some();
                let mut a = if concat || compares || matches!(op, BinOp::Match) {
                    self.read_arg(lhs, out, OPERANDS, 0)?
                } else {
                    self.read_val(lhs, out)?
                };
                let at = out.len();
                let b = if concat || compares {
                    self.read_arg(rhs, out, OPERANDS, 1)?
                } else {
                    self.read_val(rhs, out)?
                };
                let (slot, takes) = ((0, 0), false);
                self.settle(
                    &mut a,
                    Operand {
                        slot,
                        at,
                        e: lhs,
                        takes,
                    },
                    out,
                );
                self.frame.drain -= 1;
                if let Some(by) = by {
                    if let Some(at) = self.operator_impl(prelude::in_place(sign), lhs, rhs) {
                        let vals = [a.clone(), b.clone()];
                        if let Some(v) = self.in_place(at, &by.ret, lhs, &vals, out)? {
                            return Ok(Rhs::Val(v));
                        }
                    }
                    let negate = by.negate;
                    let vals = if by.swap { [b, a] } else { [a, b] };
                    let call = self.member_call(by.callee, by.solved, by.ret, vals, *line)?;
                    if !negate {
                        return Ok(call);
                    }
                    let t = self.temp(Type::Bool, *line);
                    self.bind(t, call, out);
                    return Ok(Rhs::Prim(
                        Op::Un(UnOp::Not),
                        vec![Val::Name(t)],
                        self.produced(e),
                    ));
                }
                Ok(self.operated(Op::Bin(*op), vec![a, b], self.produced(e), *line, out))
            }
            Expr::Field { expr, field, .. } => {
                if let Some(n) = self.captured_field(e) {
                    return Ok(Rhs::Val(Val::Name(n)));
                }
                if let Some(inner) = self.deferred_of(e) {
                    return Ok(self.force(e, inner, out)?);
                }
                if let Some(member) = self.length_member(e) {
                    if let Some(v) = self.stated_length(&member, expr, out)? {
                        return Ok(v);
                    }
                    let recv = std::slice::from_ref(&**expr);
                    return self.call(&member, recv, e.line(), Some(Type::Int), None, out);
                }
                if self.copies_a_part(e) {
                    return self.copy_of(e, out);
                }
                let fty = self.ty_of(e)?;
                let place = self.place(expr, out)?;
                if let Some((r, _, _)) = self.frame.pending_receiver {
                    self.body.names[r.index()].receiver = Some(e.id());
                }
                if self.owns(&fty) {
                    // `let sels = parse(q).sels`: the binding takes the field
                    // out of the unnamed receiver; the kernel sees the rest
                    // held.
                    return Ok(Rhs::Take(Place::Field(Box::new(place), field.clone())));
                }
                Ok(Rhs::Read(Place::Field(Box::new(place), field.clone())))
            }
            Expr::Call {
                form: _,
                given: _,
                mark: _,
                name,
                args,
                line,
                type_args: _,
                id: _,
            } if self.never_returns(name) => {
                let mut r = self.call(name, args, *line, self.produced(e), None, out)?;
                // The loader stamps the file alone, so a body's recheck key
                // holds no absolute line; the site's line is the call's.
                if let Rhs::Call { args, .. } = &mut r {
                    if let [_, (Arg::Val(Val::Lit(Lit::Str(at))), _)] = &mut args[..] {
                        *at = format!("{at}:{line}");
                    }
                }
                out.push(St::Do {
                    rhs: r,
                    line: *line,
                    col: 0,
                    end: (0, 0),
                    site: NodeId::NONE,
                });
                out.push(St::Trap);
                Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Trapped))))
            }
            Expr::Call { name, args, .. } if name == OPERANDS => self.join(e, args, out),
            // `xs[i]` of a heapless element, a String's byte and a map entry
            // are reads, not calls.
            Expr::Call {
                form,
                given: _,
                mark: _,
                name,
                args,
                line,
                type_args,
                id: _,
            } => {
                let row = self.row_named(form, name);
                let name = row.as_ref().unwrap_or(name);
                // A refused call types no call over it: its own rows hold the
                // refusal, and no finished program holds this value. A refused
                // name ends its statement instead ([`Builder::stmt_list`]).
                let refused = |e: &Expr| {
                    matches!(e, Expr::Call { .. }) && self.types.get(&e.id()) == Some(&Type::Err)
                };
                if let Some(recv) = args.first().filter(|r| refused(e) && refused(r)) {
                    self.val(recv, out)?;
                    return Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Unbound))));
                }
                if self.reads_an_element(name, args, e) {
                    return Ok(Rhs::Read(self.place(e, out)?));
                }
                if self.copies_a_part(e) {
                    return self.copy_of(e, out);
                }
                // A builtin whose argument names its callee is a call to that
                // function where the program declares it.
                if let Some((f, fwd)) =
                    vyrn_frontend::loader::routed_callee(name, type_args, args, |a| {
                        self.ty_of(a).ok().map(Cow::into_owned)
                    })
                    .filter(|(f, _)| self.declared(f).is_some() && !self.by_dot(name, args, e))
                {
                    return self.call(&f, fwd, *line, self.produced(e), None, out);
                }
                if let (vyrn_frontend::ast::TAG_VALUE, [hole]) = (name.as_str(), args.as_slice()) {
                    if let Some(boxed) = self.hole(hole, args, *line, self.produced(e), out)? {
                        return Ok(boxed);
                    }
                }
                // A render of a type the language does not render calls its
                // `impl Show`. `print` releases the String after.
                let rendered = self.render_callee(name, args);
                if let Some(f) = rendered.filter(|_| !self.by_dot(name, args, e)) {
                    let r = self.call(&f, args, *line, Some(Type::string()), None, out)?;
                    if name == "@str" {
                        return Ok(r);
                    }
                    let t = self.temp(Type::string(), *line);
                    out.push(St::Let(t, r));
                    self.frame.after.push(t);
                    return Ok(Rhs::Call {
                        callee: name.clone(),
                        args: vec![(Arg::Val(Val::Name(t)), Capability::Read)],
                        write_back: false,
                        kind: Callee::Reserved,
                        ret: self.produced(e),
                        solved: Vec::new(),
                        targets: Vec::new(),
                        awaits: None,
                    });
                }
                if let Some(l) = self.schema(e) {
                    return Ok(Rhs::Val(Val::Lit(l)));
                }
                // `schemaOf<T>()` is the `Schema` literal it stands for, whose
                // nodes the checker typed (`project::schema_at`).
                if let Some(lit) = self.program.expansions.schema_at(e) {
                    return self.rhs(lit, out);
                }
                let id = e.id();
                // Every call, accepted ones too: the solve binds a caller's
                // own type parameter where a slot names it (#566).
                let solved = self.solved.get(&id).map_or(&[][..], Vec::as_slice);
                let bound = |v: &str| {
                    self.lookup(v).is_some() || self.program.globals.iter().any(|g| g.name == v)
                };
                let decls = self.proto.types();
                let member = self.own.record.node_substs.get(&id);
                let member = member.map(|(f, _)| f).filter(|f| *f != name);
                let member = member.filter(|f| self.declared(f).is_some());
                let at = fn_slot(
                    self.program,
                    self.fns,
                    (name, member.unwrap_or(name)),
                    args,
                    *line,
                    solved,
                    &self.types,
                    &decls,
                    &bound,
                    &self.body.speech(),
                );
                // A member through a bound has its own name here, which may also be a function's
                // of some module.
                let at = at.filter(|_| member.is_some() || !self.by_receiver(name, args, e));
                self.body.mistyped.extend(at);
                let mut r = self.call(name, args, *line, self.produced(e), Some(e), out)?;
                // A builtin that takes a function reads its instance, as a
                // declared function's specialization does.
                let instance = |k: &Callee, t: &[Target]| match k {
                    Callee::Fn(_) => true,
                    Callee::Builtin => !t.is_empty(),
                    _ => false,
                };
                if let Rhs::Call {
                    kind,
                    callee,
                    args: passed,
                    solved,
                    targets,
                    ..
                } = &mut r
                {
                    if !instance(kind, targets) {
                        return Ok(r);
                    }
                    // A dispatched call solved its impl member's own parameters;
                    // the checker's are the protocol member's.
                    if let Some(s) = self.solved.get(&e.id()).filter(|_| callee == name) {
                        *solved = s.clone();
                    }
                    let consts = solved.iter().any(|(_, a)| a.norm().is_some());
                    let fns = &self.program.functions;
                    let target = consts
                        .then(|| fns.iter().find(|f| f.name == *callee))
                        .flatten();
                    if let Some(f) = target {
                        let at = |n: &String| solved.iter().find(|(p, _)| p == n);
                        let mut targs: Vec<Bound> = (f.type_params.iter())
                            .filter_map(|p| Some(at(&p.name)?.1.clone()))
                            .collect();
                        let hidden = match targs.len() == f.type_params.len() {
                            true => crate::share(&self.own.record, self.program, f, &mut targs),
                            false => Vec::new(),
                        };
                        for (p, t) in f.type_params.iter().zip(targs) {
                            if let Some((_, a)) = solved.iter_mut().find(|(n, _)| *n == p.name) {
                                *a = t;
                            }
                        }
                        // A constant, or the caller's shared parameter the body binds.
                        for h in hidden {
                            let v = match (h.constant(), h.as_param()) {
                                (Some(c), _) => Val::Lit(Lit::Int(c as i64)),
                                (None, Some(p)) => match self.lookup(p) {
                                    Some(n) => Val::Name(n),
                                    None => {
                                        return gap_d("an open constant no name binds", p, *line)
                                    }
                                },
                                (None, None) => return gap("an open constant", *line),
                            };
                            passed.push((Arg::Val(v), Capability::Read));
                        }
                    }
                    let subst: QuickMap<String, Bound> = solved.iter().cloned().collect();
                    for t in targets.iter_mut() {
                        if let Target::Lambda(_, _, slot, _) = t {
                            *slot = vyrn_frontend::types::substitute(slot, &subst);
                        }
                    }
                }
                Ok(r)
            }
            Expr::TryConstruct { name, args, .. } => {
                self.unknown_at(e);
                let mut vs = Vec::new();
                let from = self.frame.operands.len();
                for a in args {
                    let v = self.val(a, out)?;
                    self.operand((0, vs.len()), a, &v, true, out.len());
                    vs.push(v);
                }
                self.in_order(from, [&mut vs], out);
                Ok(Rhs::Make(Ctor::Try(name.clone()), vs))
            }
            // A part crosses into its slot's type as a stored value does.
            // The literal of a type with a `FromItems` or a `FromArray` impl is the call the
            // checker typed (`project::from_items`).
            Expr::ArrayLit { .. } if let Some(call) = self.array_call(e) => self.rhs(call, out),
            Expr::ArrayLit { elems, line, id: _ } => {
                let ety = self
                    .ty_of(e)
                    .ok()
                    .and_then(|t| self.elem_ty(&t, *line).ok());
                let mut vs = Vec::new();
                let from = self.frame.operands.len();
                for a in elems {
                    let v = self.val_at(a, ety.as_ref(), *line, out)?;
                    self.operand((0, vs.len()), a, &v, true, out.len());
                    vs.push(v);
                }
                self.in_order(from, [&mut vs], out);
                Ok(Rhs::Make(Ctor::Array, vs))
            }
            Expr::StructLit {
                name, fields, line, ..
            } => {
                let ty = self.ty_of(e).ok();
                if let Some(to) = &ty {
                    let case = self.case_in(to, name).map(Cow::into_owned);
                    if let Some(case) = case {
                        return self.case_literal(name, &case, fields, to, *line, out);
                    }
                }
                let mut vs = Vec::new();
                let from = self.frame.operands.len();
                for (f, a) in fields {
                    let fty = ty.as_ref().and_then(|t| self.field_ty(t, f, *line).ok());
                    let v = self.val_at(a, fty.as_ref(), *line, out)?;
                    self.operand((0, vs.len()), a, &v, true, out.len());
                    vs.push(v);
                }
                self.in_order(from, [&mut vs], out);
                let to = Type::Named(name.clone().into());
                // A tuple's constructor is its type, which has no name.
                let name = match (name.as_str(), &ty) {
                    (TUPLE, Some(t)) => &t.to_string(),
                    _ => name,
                };
                if self
                    .proto
                    .types()
                    .get(name)
                    .is_some_and(|d| d.predicate.is_some())
                    && !self.proven(e, &to)
                {
                    self.frame.owed = Some((name.clone(), *line));
                }
                Ok(Rhs::Make(
                    Ctor::Record(
                        name.clone(),
                        fields.iter().map(|(f, _)| f.clone()).collect(),
                    ),
                    vs,
                ))
            }
            Expr::MapLit {
                entries,
                line,
                id: _,
            } => {
                let (kty, vty) = match self
                    .ty_of(e)
                    .map(|t| vyrn_frontend::types::resolve(&t, self.proto.types()))
                {
                    Ok(t) if t.map_of().is_some() => t
                        .into_map()
                        .map_or((None, None), |(k, v)| (Some(k), Some(v))),
                    _ => (None, None),
                };
                let mut vs = Vec::new();
                let from = self.frame.operands.len();
                for (k, v) in entries {
                    for (e, ty) in [(k, &kty), (v, &vty)] {
                        let v = self.val_at(e, ty.as_ref(), *line, out)?;
                        self.operand((0, vs.len()), e, &v, true, out.len());
                        vs.push(v);
                    }
                }
                self.in_order(from, [&mut vs], out);
                Ok(Rhs::Make(Ctor::Map, vs))
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch,
                line,
                id: _,
            } => {
                let ty = self.ty_of(e)?.into_owned();
                if let (Some(holds), Some(eb)) = (self.decided(cond), else_branch) {
                    let taken = if holds { then_branch } else { eb };
                    let v = self.val(taken, out)?;
                    return Ok(Rhs::Val(self.fit(v, Some(&ty), *line, out)?));
                }
                let unused = std::mem::take(&mut self.frame.unused);
                // The plan keys an if-expression's edge rows by the expression.
                let site = e.id();
                let res = self.temp(ty.clone(), *line);
                let c = self.condition(cond, "if", *line, out)?;
                let mark = self.body.names.len();
                let held = self.frame.held.len();
                let yields;
                let mut t = Vec::new();
                let scope = self.frame.scope.len();
                if unused {
                    let Some(eb) = else_branch else {
                        return gap("an `if` expression without `else`", *line);
                    };
                    self.discard(then_branch, then_branch.id(), &mut t)?;
                    self.edge_drops(site, 0, &mut t)?;
                    self.frame.scope.truncate(scope);
                    self.frame.held.truncate(held);
                    let mut f = Vec::new();
                    self.discard(eb, eb.id(), &mut f)?;
                    self.edge_drops(site, 1, &mut f)?;
                    self.frame.scope.truncate(scope);
                    out.push(St::If {
                        cond: c,
                        then: t,
                        els: f,
                        site,
                    });
                    return Ok(Rhs::Val(Val::Name(res)));
                }
                let tv = self.val(then_branch, &mut t)?;
                let tv = self.fit(tv, Some(&ty), *line, &mut t)?;
                let mut aliased = self.alias_out(then_branch, &tv, mark);
                let then_v = tv.clone();
                t.push(St::Store {
                    place: Place::Name(res),
                    value: tv,
                    old: Old::Nothing,
                    line: *line,
                    col: 0,
                    site: Site::None,
                    releases: false,
                    holes: Vec::new(),
                });
                self.edge_drops(site, 0, &mut t)?;
                self.frame.scope.truncate(scope);
                let mut f = Vec::new();
                self.frame.held.truncate(held);
                match else_branch {
                    Some(eb) => {
                        let ev = self.val(eb, &mut f)?;
                        let ev = self.fit(ev, Some(&ty), *line, &mut f)?;
                        aliased = aliased.or(self.alias_out(eb, &ev, mark));
                        let else_v = ev.clone();
                        f.push(St::Store {
                            place: Place::Name(res),
                            value: ev,
                            old: Old::Nothing,
                            line: *line,
                            col: 0,
                            site: Site::None,
                            releases: false,
                            holes: Vec::new(),
                        });
                        self.edge_drops(site, 1, &mut f)?;
                        self.frame.scope.truncate(scope);
                        yields = [then_v, else_v];
                        if let Some(a) = aliased {
                            self.frame.loop_aliased.insert(res, a);
                        }
                    }
                    None => return gap("an `if` expression without `else`", *line),
                }
                let at = out.len();
                out.push(St::If {
                    cond: c,
                    then: t,
                    els: f,
                    site,
                });
                self.join_borrows(res, &yields, (at, mark), site, out);
                Ok(Rhs::Val(Val::Name(res)))
            }
            Expr::Match {
                scrutinee,
                arms,
                line,
                ..
            } => {
                let ty = self.ty_of(e)?.into_owned();
                let sty = self.ty_of(scrutinee)?;
                let rt = vyrn_frontend::types::resolve(&sty, self.proto.types());
                if rt.is_scalar() {
                    return self.match_literals(e, None, out);
                }
                if matches!(rt, Type::Record(_)) {
                    return self.match_record(e, None, out);
                }
                let unused = std::mem::take(&mut self.frame.unused);
                let mid = e.id();
                let res = self.temp(ty.clone(), *line);
                let (sv, consuming) =
                    self.scrutinee(scrutinee, mid, Takes::of(e), rebuilds(e), out)?;
                let entry = self.frame.entry.take();
                let owns = self.owns_boxes(scrutinee, mid, (&sv, consuming));
                let outer = self.body.names.len();
                let held = self.frame.held.len();
                let mut core_arms = Vec::new();
                let mut yields = Vec::new();
                for (i, arm) in arms.iter().enumerate() {
                    self.frame.held.truncate(held);
                    let mut body = Vec::new();
                    let mark = self.frame.scope.len();
                    let binds = self.bind_pattern(
                        &arm.pattern,
                        &sty,
                        &rt,
                        consuming,
                        *line,
                        borrow_root(&sv, owns),
                        &mut body,
                    )?;
                    self.name_success(&arm.pattern, &binds, scrutinee);
                    if let Val::Name(on) = sv {
                        for b in &binds {
                            let info = &mut self.body.names[b.index()];
                            info.lent = info.borrow.then_some((mid, on));
                        }
                    }
                    self.alias(&arm.alias);
                    match &arm.body {
                        ArmBody::Expr(ae) if unused => self.discard(ae, ae.id(), &mut body)?,
                        ArmBody::Expr(ae) => {
                            let v = self.val(ae, &mut body)?;
                            let v = self.fit(v, Some(&ty), *line, &mut body)?;
                            if let Some(a) = self.alias_out(ae, &v, outer) {
                                self.frame.loop_aliased.insert(res, a);
                            }
                            yields.push(v.clone());
                            body.push(St::Store {
                                place: Place::Name(res),
                                value: v,
                                old: Old::Nothing,
                                line: *line,
                                col: 0,
                                site: Site::None,
                                releases: false,
                                holes: Vec::new(),
                            });
                        }
                        ArmBody::Block(blk) => self.block(blk, &mut body)?,
                    }
                    let frees = self.arm_frees(mid, i as u32, &binds, &mut body);
                    self.edge_drops(mid, i as u32, &mut body)?;
                    self.frame.scope.truncate(mark);
                    core_arms.push(Arm {
                        binds,
                        frees: Some(frees),
                        body,
                        test: self.arm_test(&arm.pattern, &rt, *line)?,
                        site: mid,
                        index: i as u32,
                    });
                }
                let taken = consuming.then_some(&sv);
                self.covers(&mut core_arms, taken, &rt, e, *line, out)?;
                let whole = borrow_root(&sv, false).filter(|_| self.reads_made(scrutinee));
                out.push(St::Switch {
                    on: sv,
                    arms: core_arms,
                    consuming,
                    carries: false,
                    owns,
                    site: mid,
                    line: *line,
                });
                self.join_borrows(res, &yields, (out.len() - 1, outer), mid, out);
                self.drops_at(Exit::Scrutinee, mid, out)?;
                self.ends_whole(whole, res, mid, out)?;
                Ok(Rhs::Val(Val::Name(res)))
            }
            Expr::Try { expr, line, id: _ } => {
                let ty = self.ty_of(e)?.into_owned();
                let ity = self.ty_of(expr)?.into_owned();
                let tid = e.id();
                let res = self.temp(ty, *line);
                let (sv, consuming) = self.scrutinee(expr, tid, Takes::Never, false, out)?;
                let owns = self.owns_boxes(expr, tid, (&sv, consuming));
                let decls = self.proto.types();
                // An intrinsic impl tests the tag; any other asks its own.
                let r = vyrn_frontend::types::resolve(&ity, &decls);
                if !prelude::built_in(Role::Fallible.name(), &r) {
                    return self.fallible_try(ity, sv, owns, res, tid, out);
                }
                // Failure: the exit's drops, then the propagated value leaves.
                let mut fail = Vec::new();
                let mark = self.frame.scope.len();
                // Each binder is keyed by a node of the `?`: the error by the
                // `?` itself, the value by its operand.
                let fb = self.bind_pattern(
                    &Pattern::Failure(Binder {
                        id: Id::of(tid),
                        ..Binder::synthetic("@err")
                    }),
                    &ity,
                    &r,
                    consuming,
                    *line,
                    borrow_root(&sv, owns),
                    &mut fail,
                )?;
                // The value takes the failure before the drops free what holds it:
                // a record or a union is read where the operand keeps it.
                let value = self.fail_value(fb.first().copied(), *line, &mut fail)?;
                self.leave_try(tid, &mut fail)?;
                fail.push(St::Return {
                    value,
                    site: tid,
                    is_try: true,
                    line: *line,
                });
                self.frame.scope.truncate(mark);
                let mut ok = Vec::new();
                let mark = self.frame.scope.len();
                let ob = self.bind_pattern(
                    &Pattern::Success(Binder {
                        id: Id::of(expr.id()),
                        ..Binder::synthetic("@ok")
                    }),
                    &ity,
                    &r,
                    consuming,
                    *line,
                    borrow_root(&sv, owns),
                    &mut ok,
                )?;
                ok.push(St::Store {
                    place: Place::Name(res),
                    value: ob
                        .first()
                        .map(|n| Val::Name(*n))
                        .unwrap_or(Val::Lit(Lit::Opaque(Opaque::Unbound))),
                    old: Old::Nothing,
                    line: *line,
                    col: 0,
                    site: Site::None,
                    releases: false,
                    holes: Vec::new(),
                });
                let ok_frees = self.arm_frees(tid, 1, &ob, &mut ok);
                let fail_frees = self.arm_frees(tid, 0, &fb, &mut fail);
                self.frame.scope.truncate(mark);
                out.push(St::Switch {
                    on: sv,
                    arms: vec![
                        Arm {
                            frees: Some(fail_frees),
                            binds: fb,
                            body: fail,
                            test: Test::Tag(0),
                            site: tid,
                            index: 0,
                        },
                        Arm {
                            frees: Some(ok_frees),
                            binds: ob,
                            body: ok,
                            test: Test::Tag(1),
                            site: tid,
                            index: 1,
                        },
                    ],
                    consuming,
                    carries: false,
                    owns,
                    site: tid,
                    line: *line,
                });
                Ok(Rhs::Val(Val::Name(res)))
            }
            Expr::Lambda { .. } => {
                let caps = self.kept_captures(e, out)?;
                // Waits for the name `bind` gives ([`Builder::pending_closure`]).
                self.frame.pending_closure = self.closure_reads(e, &caps);
                let key = self.lambda_frame(e, &caps)?;
                Ok(Rhs::Prim(Op::Closure(key), caps, self.produced(e)))
            }
        }
    }

    /// The frame's result that `?` returns for the failure the name `failure`
    /// holds; `None` is a failure of `Unit`. An intrinsic impl builds the tag-0
    /// variant, which carries the failure where it has a payload; any other
    /// impl's `fail` takes it.
    fn fail_value(
        &mut self,
        failure: Option<Name>,
        line: usize,
        out: &mut Vec<St>,
    ) -> Result<Option<Val>, Gap> {
        let Some(rt) = self.frame.ret.clone() else {
            return Ok(failure.map(Val::Name));
        };
        let v = failure.map_or(Val::Lit(Lit::Opaque(Opaque::Unbound)), Val::Name);
        let fallible = Role::Fallible;
        let decls = self.proto.types();
        let sum = match &*vyrn_frontend::types::resolved(&rt, &decls) {
            r @ Type::Enum(vs) if prelude::built_in(fallible.name(), r) => {
                vyrn_frontend::sums::of_variants(vs).map(|s| (s, vs[0].payload.first().cloned()))
            }
            _ => None,
        };
        if let Some((sum, takes)) = sum {
            if sum.variants[0].1.is_empty() {
                return Ok(Some(self.nullary(sum.failure(), rt, line, out)?));
            }
            // The return type may hold a wider failure, such as a union of more cases.
            let v = self.fit(v, takes.as_ref(), line, out)?;
            let t = self.temp(rt.clone(), line);
            out.push(St::Let(
                t,
                Rhs::Call {
                    callee: sum.failure().into(),
                    args: vec![(Arg::Val(v), Capability::Consume)],
                    write_back: false,
                    kind: Callee::Ctor,
                    ret: Some(rt),
                    solved: Vec::new(),
                    targets: Vec::new(),
                    awaits: None,
                },
            ));
            return Ok(Some(Val::Name(t)));
        }
        let Some(key) = vyrn_frontend::types::type_key(&rt) else {
            return gap("a `?` into a result with no impl key", line);
        };
        let fail =
            vyrn_frontend::types::impl_method_name(fallible.name(), &key, fallible.member(3));
        let Some(id) = self.fn_id(&fail) else {
            return gap(
                "a `?` into a result with no `fail` to take its failure",
                line,
            );
        };
        let fty = failure.map_or(Type::Unit, |n| self.body.names[n.index()].ty.clone());
        let t = self.temp(rt.clone(), line);
        out.push(St::Let(
            t,
            Rhs::Call {
                solved: (self.impl_args(&fail, [Some(Cow::Owned(fty))], Some(&rt), &[]))
                    .unwrap_or_default(),
                callee: fail,
                args: vec![(Arg::Val(v), Capability::Consume)],
                write_back: false,
                kind: Callee::Fn(id),
                ret: Some(rt),
                targets: Vec::new(),
                awaits: None,
            },
        ));
        Ok(Some(Val::Name(t)))
    }

    /// `?` on a type whose `Fallible` impl is declared: the impl's `isSuccess`
    /// chooses the arm, `success` or `failure` reads the operand, and each arm
    /// then releases it, so each accounts for the value exactly once.
    fn fallible_try(
        &mut self,
        ity: Type,
        sv: Val,
        owns: bool,
        res: Name,
        tid: NodeId,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        let line = self.body.names[res.index()].line;
        let Some(key) = vyrn_frontend::types::type_key(&ity) else {
            return gap("a `?` on a type with no impl key", line);
        };
        let fallible = Role::Fallible;
        let method = |m: usize| {
            vyrn_frontend::types::impl_method_name(fallible.name(), &key, fallible.member(m))
        };
        let (success, is_success_name) = (method(1), method(0));
        let (Some(_), Some(is_success), Some(success_id)) = (
            self.program
                .impls
                .get(fallible.name(), &ity, self.proto.types()),
            self.fn_id(&is_success_name),
            self.fn_id(&success),
        ) else {
            return gap("a `?` on a type with no `Fallible` impl", line);
        };
        // The impl's `isSuccess` chooses the arm. Both impl calls are declared
        // functions under the dispatched name and read their argument.
        let held = self.temp(Type::Bool, line);
        out.push(St::Let(
            held,
            Rhs::Call {
                solved: self
                    .impl_args(&is_success_name, [Some(Cow::Borrowed(&ity))], None, &[])
                    .unwrap_or_default(),
                callee: is_success_name,
                args: vec![(Arg::Val(sv.clone()), Capability::Read)],
                write_back: false,
                kind: Callee::Fn(is_success),
                ret: Some(Type::Bool),
                targets: Vec::new(),
                awaits: None,
            },
        ));
        let failed = self.temp(Type::Bool, line);
        out.push(St::Let(
            failed,
            Rhs::Prim(Op::Un(UnOp::Not), vec![Val::Name(held)], Some(Type::Bool)),
        ));
        // The failing arm reads the failure out, releases the operand as the
        // succeeding arm does, and returns the failure in the frame's result.
        let mut fail = Vec::new();
        let (failure_name, failure_id) = (method(2), self.fn_id(&method(2)));
        let Some(failure_id) = failure_id else {
            return gap("a `?` on a type with no `Fallible` impl", line);
        };
        let failure_ty = self.declared(&failure_name).map(|(_, g)| {
            let solved = crate::member_args(
                g,
                [Some(Cow::Borrowed(&ity))],
                None,
                &[],
                self.proto.types(),
            );
            vyrn_frontend::types::substitute(&g.ret, &solved)
        });
        let failure_ty = failure_ty.unwrap_or(Type::Unit);
        let f = self.temp(failure_ty.clone(), line);
        fail.push(St::Let(
            f,
            Rhs::Call {
                solved: (self.impl_args(&failure_name, [Some(Cow::Borrowed(&ity))], None, &[]))
                    .unwrap_or_default(),
                callee: failure_name,
                args: vec![(Arg::Val(sv.clone()), Capability::Read)],
                write_back: false,
                kind: Callee::Fn(failure_id),
                ret: Some(failure_ty),
                targets: Vec::new(),
                awaits: None,
            },
        ));
        if let Val::Name(n) = sv {
            if owns && self.body.names[n.index()].releases {
                fail.push(St::Drop(n, Site::None, 0, None));
            }
        }
        self.leave_try(tid, &mut fail)?;
        let value = self.fail_value(Some(f), line, &mut fail)?;
        fail.push(St::Return {
            value,
            site: tid,
            is_try: true,
            line,
        });
        let mut ok = Vec::new();
        let t = self.temp(self.body.names[res.index()].ty.clone(), line);
        ok.push(St::Let(
            t,
            Rhs::Call {
                solved: (self.impl_args(&success, [Some(Cow::Borrowed(&ity))], None, &[]))
                    .unwrap_or_default(),
                callee: success,
                args: vec![(Arg::Val(sv.clone()), Capability::Read)],
                write_back: false,
                kind: Callee::Fn(success_id),
                ret: Some(self.body.names[res.index()].ty.clone()),
                targets: Vec::new(),
                awaits: None,
            },
        ));
        if let Val::Name(n) = sv {
            if owns && self.body.names[n.index()].releases {
                ok.push(St::Drop(n, Site::None, 0, None));
            }
        }
        ok.push(St::Store {
            place: Place::Name(res),
            value: Val::Name(t),
            old: Old::Nothing,
            line,
            col: 0,
            site: Site::None,
            releases: false,
            holes: Vec::new(),
        });
        out.push(St::Switch {
            on: sv,
            arms: vec![
                Arm {
                    frees: Some(Vec::new()),
                    binds: Vec::new(),
                    body: fail,
                    test: Test::Holds(failed),
                    site: tid,
                    index: 0,
                },
                Arm {
                    frees: Some(Vec::new()),
                    binds: Vec::new(),
                    body: ok,
                    test: Test::Else,
                    site: tid,
                    index: 1,
                },
            ],
            consuming: false,
            carries: false,
            // Each arm releases the operand whole, and binds no part of it.
            owns: false,
            site: tid,
            line,
        });
        Ok(Rhs::Val(Val::Name(res)))
    }

    /// A place, for a read or a store. A field chain over a name, an element
    /// of one, or a temporary the expression produced (an unnamed receiver).
    fn place(&mut self, e: &'a Expr, out: &mut Vec<St>) -> Result<Place, Gap> {
        if let (Expr::Field { .. }, Some(n)) = (e, self.captured_field(e)) {
            return Ok(Place::Name(n));
        }
        match e {
            Expr::Var { name, .. } => match self.lookup(name) {
                Some(n) => Ok(Place::Name(n)),
                None => {
                    self.unknown_at(e);
                    Ok(Place::Global(name.clone()))
                }
            },
            // A `lazy` field's place holds the thunk; a read through it is a
            // read of the forced value (`h.f.n`).
            Expr::Field { expr, field, .. }
                if self.deferred_of(e).is_none() && self.length_member(e).is_none() =>
            {
                let base = self.place(expr, out)?;
                Ok(Place::Field(Box::new(base), field.clone()))
            }
            Expr::Call {
                name, args, line, ..
            } if name == "@at" && args.len() == 2 => {
                self.awaits_nothing(e);
                if let Some(p) = self.inlined("at", &args[0], &args[1..], *line, out)? {
                    return Ok(p);
                }
                let bty = self.ty_of(&args[0])?;
                self.indexes(&bty, &args[0], *line);
                let mut base = self.place(&args[0], out)?;
                // The receiver is this read's; a field read in the index would
                // release it as its own.
                let receiver = self.frame.pending_receiver.take();
                let at = out.len();
                let i = self.read_val(&args[1], out)?;
                self.pin(&mut base, at, &args[0], out);
                self.frame.pending_receiver = receiver;
                if self.by_entry(&bty) {
                    Ok(Place::Key(Box::new(base), i))
                } else {
                    Ok(Place::Elem(Box::new(base), i))
                }
            }
            Expr::Call { name, args, .. } if name == vyrn_frontend::project::ELEM => {
                let mut base = self.place(&args[0], out)?;
                let at = out.len();
                let i = self.read_val(&args[1], out)?;
                self.pin(&mut base, at, &args[0], out);
                Ok(Place::Elem(Box::new(base), i))
            }
            _ => {
                let v = self.val(e, out)?;
                match v {
                    Val::Name(mut t) => {
                        // `(consume s).n`: the receiver is a value of its own.
                        // `s` may be stored to again, and then owes a release
                        // the receiver's would stand for.
                        if self.body.names[t.index()].binding.is_some() {
                            let taken = self.temp(self.ty_of(e)?.into_owned(), e.line());
                            out.push(St::Let(taken, Rhs::Val(v)));
                            t = taken;
                        }
                        if self.body.names[t.index()].releases {
                            self.frame.pending_receiver = Some((t, e.id(), mallocs(e)));
                        }
                        Ok(Place::Name(t))
                    }
                    // A literal receiver (`"abc".byteLength`): a temporary
                    // bound to the literal gives the chain a base.
                    Val::Lit(_) => {
                        let ty = self.ty_of(e)?.into_owned();
                        let t = self.temp(ty, e.line());
                        out.push(St::Let(t, Rhs::Val(v)));
                        Ok(Place::Name(t))
                    }
                }
            }
        }
    }

    /// Whether the call `e` of `name`, which a built-in has too, is one of a protocol's
    /// member: a dot call on a receiver whose type answers it.
    fn by_dot(&self, name: &str, args: &[Expr], e: &Expr) -> bool {
        matches!(e, Expr::Call { form, .. } if form.has_receiver())
            && prelude::plain_row(name, self.program.intrinsics())
            && (self.program.protocols.iter()).any(|p| p.methods.iter().any(|m| m.name == name))
            && self.by_receiver(name, args, e)
    }

    /// Whether the call `e` of `name` is one of a method: `recv.name(..)` is the method and
    /// `name(..)` the function, where the module reaches both and the receiver's type answers
    /// the method (`Checker::calls_method`).
    fn by_receiver(&self, name: &str, args: &[Expr], e: &Expr) -> bool {
        let Expr::Call {
            form: CallForm::Method | CallForm::Protocol(_),
            ..
        } = e
        else {
            return false;
        };
        let decls = self.proto.types();
        (args.first()).is_none_or(|r| {
            // The checker picked by the type the body writes: a parameter's
            // bound answers in every instance.
            let impls = &self.program.impls;
            match node_ty(self.own, r.id()) {
                Some(t @ (Type::Param(_) | Type::App(Head::Param(_), _))) => {
                    impls.answers_dot(t, name, decls)
                }
                _ => (self.ty_of(r).ok()).is_none_or(|t| impls.answers_dot(&t, name, decls)),
            }
        }) && (self.program.spellings).reaches_method(
            &self.program.protocols,
            self.body.file.as_deref(),
            name,
        )
    }

    /// The call `name(args)` producing `ret`. `dest` is the call expression
    /// where the caller has one: a constructor's payload slots take their types
    /// from its checked type (`Some(lit)` into `Option<Key>`).
    fn call(
        &mut self,
        name: &str,
        args: &'a [Expr],
        line: usize,
        ret: Option<Type>,
        dest: Option<&'a Expr>,
        out: &mut Vec<St>,
    ) -> Result<Rhs, Gap> {
        if let Some((prim, base, off, v)) = part_at(name, args, self.proto.types()) {
            // As the call of `load64(base + k)` reads its operands.
            self.frame.drain += 1;
            let mut addr = self.read_val(base, out)?;
            if off != 0 {
                let addr_ty = Width::of(self.proto.types()).integer();
                let k = Val::Lit(Lit::Int(off.into()));
                let sum = Rhs::Prim(Op::Bin(BinOp::Add), vec![addr, k], Some(addr_ty.clone()));
                if prim.is_none() {
                    self.frame.drain -= 1;
                    return Ok(sum);
                }
                let t = self.temp(addr_ty, line);
                self.bind(t, sum, out);
                addr = Val::Name(t);
            }
            let Some(prim) = prim else {
                self.frame.drain -= 1;
                return Ok(Rhs::Val(addr));
            };
            let callee = format!("{}{prim}", vyrn_frontend::loader::MEM_PREFIX);
            let from = self.frame.operands.len();
            self.operand((0, 0), base, &addr, false, out.len());
            let mut args = vec![(Arg::Val(addr), Capability::Read)];
            if let Some(v) = v {
                let of = self.own.arg_caps.named(&callee);
                let v = self.read_at(v, out, Some((&callee, of, 1)))?;
                args.push((Arg::Val(v), Capability::Read));
            }
            self.in_order(from, [&mut args], out);
            self.frame.drain -= 1;
            return Ok(Rhs::Call {
                callee,
                args,
                write_back: false,
                kind: Callee::Builtin,
                ret,
                solved: Vec::new(),
                targets: Vec::new(),
                awaits: None,
            });
        }
        // `a[i]` asks the receiver's type for `at` before any builtin row, as
        // `Checker::call` dispatches it.
        if let (vyrn_frontend::project::AT, [recv, rest @ ..]) = (name, args) {
            if let Some(p) = self.inlined("at", recv, rest, line, out)? {
                return Ok(Rhs::Read(p));
            }
            if let Ok(of) = self.ty_of(recv).map(Cow::into_owned) {
                self.indexes(&of, recv, line);
            }
        }
        // The place a projection returns, `self.vals.nth(i)`, read where it lies.
        if let (vyrn_frontend::project::ELEM, [recv, i]) = (name, args) {
            let mut base = self.place(recv, out)?;
            let at = out.len();
            let i = self.read_val(i, out)?;
            self.pin(&mut base, at, recv, out);
            return Ok(Rhs::Read(Place::Elem(Box::new(base), i)));
        }
        if name == vyrn_frontend::order::BEFORE_BUILTIN {
            let order = (dest
                .and_then(|e| self.solved.get(&e.id()))
                .into_iter()
                .flatten())
            .find_map(|(p, t)| match t {
                Bound::Type(Type::Order(o)) if p == "O" => Some((**o).clone()),
                _ => None,
            });
            // A generic body's call keeps its row; each instance's compares.
            if let Some(order) = order {
                return self.before(&order, args, line, out);
            }
        }
        // `T.unit()` calls the impl member in an instance, and the bound's
        // member in the generic body.
        let stat = match dest {
            Some(Expr::Call {
                form: CallForm::Static(f),
                ..
            }) => Some(f.as_str()),
            _ => None,
        };
        let named = stat.and_then(|f| self.static_member(f, name));
        // A bound's member is asked before any function: `T.read(..)` never means
        // a `fn read` the program declares.
        let bounded =
            (stat.filter(|_| named.is_none())).and_then(|f| self.bounded_member(name, f, None));
        let promised = stat.and_then(|f| self.bounded_member(name, f, None));
        let name = named.as_ref().map_or(name, |(f, _)| f.as_str());
        let decls = self.proto.types();
        let via = match dest {
            Some(Expr::Call {
                form: CallForm::Protocol(p),
                ..
            }) => Some(p.as_str()),
            _ => None,
        };
        // A method call takes the capabilities of the impl it dispatches to:
        // two protocols may declare one method name with different ones.
        let method = (self.program.impls.iter())
            .any(|i| i.methods.iter().any(|m| m.name == name))
            .then(|| {
                let checked = dest.and_then(|d| self.solved.get(&d.id()));
                self.dispatched(name, args, via, ret.as_ref(), checked.map_or(&[], |c| c))
            })
            .flatten()
            .and_then(|(f, solved)| Some((self.fn_id(&f)?, f, solved)));
        // A seeded row whose result is its receiver's own type hands the
        // buffer back through the result, so the receiver is taken by the
        // call.
        let rebuilds = prelude::rebuilds(name);
        // `x.name(..)` never means the built-in that `name(x)` calls.
        let called_by_dot = dest.is_some_and(|d| self.by_dot(name, args, d));
        // Who the callee is decides each argument position's capability.
        let mut kind = Callee::Reserved;
        let mut member = None;
        // A binding of function type is asked first, as `Checker::call` asks
        // it: a `fn`-typed parameter `h` shadows a function `h` the program
        // declares, and `h(req)` is a call through the value.
        let bound = self.lookup(name).filter(|n| {
            matches!(
                &*vyrn_frontend::types::resolved(&self.body.names[n.index()].ty, decls),
                Type::Fn(..)
            )
        });
        let mut caps: Vec<Capability> = if let Some((id, sig)) = bounded {
            kind = Callee::Method;
            member = Some(id);
            sig.caps()
        } else if let Some(n) = bound {
            // A function value reads every argument: the checker refuses a
            // target that takes one otherwise (`Checker::reads_every_param`).
            kind = Callee::Value(n);
            vec![Capability::Read; args.len()]
        } else if let Some((id, f)) = self
            .declared(name)
            .filter(|_| !dest.is_some_and(|d| self.by_receiver(name, args, d)))
        {
            kind = Callee::Fn(id);
            f.params.iter().map(|p| p.capability).collect()
        } else if let Some(p) = self.placed(name, args.first()) {
            // The receiver's type declares it, so it comes before a built-in of the name.
            kind = Callee::Projection;
            p.params.iter().map(|p| p.capability).collect()
        } else if let Some((id, ..)) = method.as_ref().filter(|_| called_by_dot) {
            // So does a member an impl of that type writes.
            kind = Callee::Method;
            let m = &self.program.functions[id.index()];
            m.params.iter().map(|p| p.capability).collect()
        } else if let Some((id, sig)) = (args.first().filter(|_| called_by_dot))
            .filter(|r| !self.given(name, r))
            .and_then(|r| self.protocol_member(name, r, via))
        {
            // And one a bound of its parameter names, in a generic read as written. In an
            // instance whose type has it from the language, it is the built-in.
            kind = Callee::Method;
            member = Some(id);
            sig.caps()
        } else if prelude::signature(name).is_some()
            && !(method.is_some() && dest.is_some_and(|d| self.by_receiver(name, args, d)))
        {
            kind = Callee::Builtin;
            // The emitter turns a routed builtin into a call to its target, so
            // no `Callee::Fn` row stands for `check::clause_guards` to write a
            // clause check at. `core::check::clauses` assumes the target has no
            // parameter clause; only the prelude's route table names a target,
            // so a program cannot break the assumption.
            debug_assert!(
                prelude::builtin(name).is_none_or(|b| {
                    b.gen_route.iter().all(|r| {
                        let target = self.program.functions.iter().filter(|f| f.name == *r);
                        target.flat_map(|f| &f.params).all(|p| p.clause.is_none())
                    })
                }),
                "a route to a function with a parameter clause skips its call-site check"
            );
            let mut caps: Vec<Capability> = (0..args.len())
                .map(|i| prelude::capability(name, i).unwrap_or(Capability::Read))
                .collect();
            if rebuilds && !caps.is_empty() {
                caps[0] = Capability::Consume;
            }
            caps
        } else if let Some(f) = self.program.intrinsics().iter().find(|f| f.name == name) {
            kind = Callee::Builtin;
            f.params.iter().map(|p| p.capability).collect()
        } else if let Some((id, ..)) = method {
            kind = Callee::Method;
            let m = &self.program.functions[id.index()];
            m.params.iter().map(|p| p.capability).collect()
        } else if let Some(f) = self.routed_member(name, args) {
            // A built-in impl's member whose body `std/runtime` writes:
            // `x.hash()` on an `Int64` calls that body.
            return self.call(f, args, line, ret, dest, out);
        } else if let Some(op) = self.member_operator(name, args) {
            // A member the language gives a built-in type, called by name,
            // is its operator: `x.add(y)` on an `Int64` is `x + y`.
            let op = match op {
                Sign::Un(op) => Op::Un(op),
                Sign::Bin(op) => Op::Bin(op),
            };
            self.frame.drain += 1;
            let mut vals = Vec::with_capacity(args.len());
            let from = self.frame.operands.len();
            for (i, a) in args.iter().enumerate() {
                let v = self.read_arg(a, out, OPERANDS, i)?;
                self.operand((0, i), a, &v, false, out.len());
                vals.push(v);
            }
            self.in_order(from, [&mut vals], out);
            self.frame.drain -= 1;
            return Ok(self.operated(op, vals, ret, line, out));
        } else if let Some(recv) = self.measured(name, args) {
            // A length member called by name reads the length, as its field
            // form does: `s.byteLength()` is `s.byteLength`.
            let (place, receiver) = self.received(recv, out)?;
            let read = Rhs::Read(Place::Field(Box::new(place), name.to_string()));
            return Ok(self.read_out(read, Type::Int, receiver, line, out));
        } else if let (Some(recv), Some(d)) = (self.released(name, args), dest) {
            // `s.release()` on a built-in `Owned` is `drop s`: the receiver,
            // taken by the call, is released here.
            let n = match recv {
                Expr::Var { name, .. } if self.lookup(name).is_some() => self.lookup(name).unwrap(),
                _ => {
                    let ty = self.ty_of(recv)?.into_owned();
                    let v = self.val(recv, out)?;
                    let t = self.temp(ty, line);
                    out.push(St::Let(t, Rhs::Val(v)));
                    t
                }
            };
            let ty = &self.body.names[n.index()].ty;
            let row = self.proto.declares_release(ty).map(|_| Vec::new());
            out.push(St::Drop(n, Site::Node(d.id()), line, row));
            return Ok(Rhs::Val(Val::Lit(Lit::Opaque(Opaque::Unbound))));
        } else if let (Some(m), Some(d)) = (self.fallible(name, args), dest) {
            // `o.isSuccess()`, `o.success()` and `o.failure()` on a built-in
            // `Fallible` are the switch `?` makes, the other arm trapping.
            return self.fallible_member(m, &args[0], d, line, out);
        } else if let Some([recv, i]) = self.stepped(name, args) {
            // `nth` called by name reads the element at `i` in place, a map's
            // key in its column.
            let (place, receiver) = self.received(recv, out)?;
            let i = self.val(i, out)?;
            let read = Rhs::Read(Place::Elem(Box::new(place), i));
            // An unnamed receiver is released after the call, so an element
            // that owns heap is handed back as a copy, as `f(x)[i]` is.
            if let (Some(_), Some(d)) = (receiver, dest) {
                let item = self.ty_of(d)?.into_owned();
                if !self.owns(&item) {
                    return Ok(self.read_out(read, item, receiver, line, out));
                }
                let t = self.borrow_temp(item.clone(), line);
                out.push(St::Let(t, read));
                let copy = self.copy_rhs(Val::Name(t), d)?;
                return Ok(self.read_out(copy, item, receiver, line, out));
            }
            return Ok(read);
        } else if let Some(recv) = self.walked(name, args) {
            // `size` called by name is the length a `for` over the receiver
            // walks to.
            let ty = self.ty_of(recv)?.into_owned();
            let made = self.body.names.len();
            let it = match self.val(recv, out)? {
                Val::Name(t) => t,
                v => {
                    let t = self.temp(ty.clone(), line);
                    out.push(St::Let(t, Rhs::Val(v)));
                    t
                }
            };
            let receiver = self.minted(&Val::Name(it), made, recv);
            let read = self.length_of(it, &ty, line, out)?;
            return Ok(self.read_out(read, Type::Int, receiver, line, out));
        } else if let Some((id, sig)) =
            (args.first()).and_then(|r| self.protocol_member(name, r, via))
        {
            // A protocol member no impl answers, called on a bounded type
            // parameter in a generic read as written: its signature is what
            // a caller reads (`MethodSig::recv`).
            kind = Callee::Method;
            member = Some(id);
            sig.caps()
        } else if vyrn_frontend::sums::of_variant(name).is_some() {
            kind = Callee::Ctor;
            vec![Capability::Consume; args.len()]
        } else if vyrn_frontend::checker::reserved(name) || prelude::builtin(name).is_some() {
            // A type word, or a row that states no signature: the prelude's
            // capability where it has one, `read` elsewhere.
            (0..args.len())
                .map(|i| prelude::capability(name, i).unwrap_or(Capability::Read))
                .collect()
        } else if decls.contains_key(name) {
            kind = match args {
                [v] if decls[name].predicate.is_some()
                    && self.proven(v, &Type::Named(name.into())) =>
                {
                    Callee::Proven
                }
                _ => Callee::Named,
            };
            vec![Capability::Consume; args.len()]
        } else if name.starts_with('@') {
            vec![Capability::Read; args.len()]
        } else if prelude::intrinsic_op(name).is_some() {
            vec![Capability::Read; args.len()]
        } else if matches!(
            name,
            vyrn_frontend::checker::GEN_REFLECT
                | vyrn_frontend::checker::GEN_NEXT_INT
                | vyrn_frontend::checker::GEN_NEXT_STR
                | vyrn_frontend::checker::GEN_CODE
                | vyrn_frontend::checker::GEN_RESULT
        ) {
            // The generation host's primitives, which exist only
            // in a generator host (`Host::gen`). The host reads what it is
            // handed, so the guest keeps every argument it owns.
            vec![Capability::Read; args.len()]
        } else if let Some(ty) = self.state_fn(name) {
            // Module state of function type: borrowed out of the
            // global and called through, as a forced `lazy` field is.
            let n = self.name(name, ty, false, line);
            out.push(St::Let(n, Rhs::Read(Place::Global(name.to_string()))));
            kind = Callee::Value(n);
            vec![Capability::Read; args.len()]
        } else if name == Role::Show.member(0) && self.renders(args) {
            // `x.toString()` where the language renders `x` and no impl does
            // is `@str`.
            return self.call("@str", args, line, ret, dest, out);
        } else {
            return gap_d("a call this slice cannot attribute", name, line);
        };
        if caps.len() < args.len() {
            return gap("a call with more arguments than parameters", line);
        }
        // One plan serves every instance of a generic body, so a call through a bound takes
        // what the protocol's member takes. An impl may only read it: the call is then the
        // last that holds the value, and releases it once it has run.
        let promised = promised.or_else(|| self.protocol_member(name, args.first()?, via));
        let (mut spent, mut given_up) = (vec![false; args.len()], Vec::new());
        for (k, p) in promised.into_iter().flat_map(|(_, m)| m.caps()).enumerate() {
            if let (Capability::Consume, Some(c @ Capability::Read)) = (p, caps.get_mut(k)) {
                *c = Capability::Consume;
                spent[k] = true;
            }
        }
        // The capability row an argument's release reads: the impl a method
        // call dispatches to, the protocol member it resolved, else the name.
        let of = match (kind, method.as_ref().map(|m| m.0), member) {
            (Callee::Fn(id), ..) | (Callee::Method, Some(id), _) => CapsOf::Fn(id),
            (Callee::Method, None, Some(m)) => CapsOf::Method(m),
            (Callee::Value(_), ..) => CapsOf::None,
            _ => self.own.arg_caps.named(name),
        };
        let shrunk = self.shrink_of(name, args, line);
        self.body.mistyped.extend(shrunk);
        if let (Callee::Projection, Some(recv)) = (kind, args.first()) {
            if let Some(p) = self.inlined(name, recv, &args[1..], line, out)? {
                return Ok(Rhs::Read(p));
            }
        }
        let mut vs = Vec::new();
        let mut temps_to_drop = Vec::new();
        // The place the write-back form's receiver leaves, with the end of the
        // statements that state it.
        let mut left = None;
        // [`Rhs::Call`]'s `write_back`.
        let back = args
            .first()
            .is_some_and(|a| self.frame.puts_back == Some(a.id()));
        let write_back = rebuilds
            && back
            && caps.first() == Some(&Capability::Consume)
            && matches!(args.first(), Some(Expr::Var { .. }));
        // A call drains its arguments' temporaries after it runs, unless its
        // result points into one of them: a lending call leaves them to the
        // call or operator above (both backends' `call` drain).
        let lends_here =
            !called_by_dot && (self.lends_name(name) || self.hands_back_a_borrow(name, args));
        if vyrn_frontend::movecheck::hands_back(name)
            && !called_by_dot
            && !lends_here
            && !caps.is_empty()
            && args
                .first()
                .is_some_and(|a| self.ty_of(a).is_ok_and(|t| self.owns(&t)))
        {
            // The result is the argument: the temporary is taken and released
            // once, as the result.
            caps[0] = Capability::Consume;
        }
        // `@list([..])` moves the literal's elements into the array it builds,
        // so it takes the literal; a read would release them twice.
        if name == "@list" {
            caps.iter_mut().for_each(|c| *c = Capability::Consume);
        }
        let drains = !lends_here;
        if drains {
            self.frame.drain += 1;
        }
        // A method's targets are those of the impl member it dispatches to.
        let callee_fn = match (kind, &method) {
            (Callee::Fn(id), _) | (Callee::Method, &Some((id, ..))) => Some(id),
            _ => None,
        };
        let program = self.program;
        let params = callee_fn.map(|id| &program.functions[id.index()].params);
        let mut state = Vec::new();
        let given = params.into_iter().flatten().zip(args);
        // Most calls give no such lambda, and build no list.
        if given.clone().any(|(p, a)| lends_state(p, a)) {
            for (p, a) in given {
                state.push(self.lent_state(p, a)?);
            }
        }
        let bound = match (kind, &method) {
            (Callee::Fn(_) | Callee::Builtin, _) => self.targets_of(name, args, &state),
            (Callee::Method, Some((_, f, _))) => self.targets_of(f, args, &state),
            _ => Vec::new(),
        };
        let payload: Vec<Type> = match (callee_fn, dest) {
            (None, Some(dest)) if kind == Callee::Ctor => {
                let dest = self.ty_of(dest).ok();
                let decls = self.proto.types();
                let variants = dest
                    .as_ref()
                    .map(|d| vyrn_frontend::types::resolved(d, decls));
                match variants.as_deref() {
                    Some(Type::Enum(vs)) => {
                        (vs.iter().find(|v| v.name == name)).map(|v| v.payload.clone())
                    }
                    _ => None,
                }
                .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        for (p, a) in params.into_iter().flatten().zip(args) {
            if let Some(most) = p.most() {
                let given = self.given_fn(a)?;
                self.body.bounds.push(vyrn_frontend::effects::Bound {
                    callee: name.into(),
                    param: p.name.clone(),
                    line,
                    most,
                    given,
                });
            }
        }
        let param_ty = |k: usize| match params {
            Some(ps) => ps.get(k).map(|p| &p.ty),
            None => payload.get(k),
        };
        // A union parameter a member crosses into, at the call's instance: the
        // case holds the payload types the arguments solved.
        let at_call: &[(String, Bound)] = match &method {
            Some((.., solved)) => solved,
            None => dest
                .and_then(|d| self.solved.get(&d.id()))
                .map_or(&[], Vec::as_slice),
        };
        let union_ty = |b: &Self, v: &Val, k: usize| {
            let (Val::Name(n), Some(to)) = (v, param_ty(k)) else {
                return None;
            };
            b.crosses(&b.body.names[n.index()].ty, to).then(|| {
                let solved: QuickMap<String, Bound> = at_call.iter().cloned().collect();
                vyrn_frontend::types::substitute(to, &solved)
            })
        };
        let mut targets = Vec::new();
        // A lambda target's captures and a stored value follow the call's own
        // arguments, where [`specialize`] puts a forwarded target's.
        let mut forwarded = Vec::new();
        // The parameter of each entry of `vs`, `forwarded` and `targets`: the
        // arguments run as they are written, and a name may put one elsewhere.
        let (mut of_vs, mut of_forwarded, mut of_targets) = (Vec::new(), Vec::new(), Vec::new());
        let runs = dest.map_or(Vec::new(), |d| d.runs(args.len()));
        let placed = !runs.is_empty();
        let (from, start) = (self.frame.operands.len(), out.len());
        for at in 0..args.len() {
            let k = runs.get(at).copied().unwrap_or(at);
            let (a, cap) = (&args[k], &caps[k]);
            // Nothing follows the last, so it is read in place.
            let last = at + 1 == args.len();
            let forwards = match bound.get(k) {
                Some(Some(t @ Target::Value(_))) => {
                    targets.push(t.clone());
                    of_targets.extend(placed.then_some(k));
                    true
                }
                Some(Some(t)) => {
                    if let Target::Lambda(..) = t {
                        let lent = state.get(k).map_or(&[][..], Vec::as_slice);
                        for g in lent {
                            let source = self.body.names[g.index()].source.clone();
                            self.bind(*g, Rhs::Read(Place::Global(source)), out);
                        }
                        let vals = self.captures_beside(a, lent);
                        self.lambda_frame(a, &vals)?;
                        for v in vals {
                            if !last {
                                self.operand((1, forwarded.len()), a, &v, false, out.len());
                            }
                            forwarded.push((Arg::Val(v), Capability::Read));
                            of_forwarded.extend(placed.then_some(k));
                        }
                    }
                    targets.push(t.clone());
                    of_targets.extend(placed.then_some(k));
                    continue;
                }
                _ => false,
            };
            // Whether this position may keep a lambda literal written at it
            // (`declared::arg_cap`); an unanswered position may, the safe
            // direction. A lambda deeper in the argument gets `None` and
            // escapes: a literal retains what it is given.
            self.frame.call_keeps = matches!(a, Expr::Lambda { .. })
                .then(|| (self.own.arg_caps.at(of, k)).is_none_or(|c| c == Capability::Consume));
            let global = matches!(a, Expr::Var { name, .. }
                if self.lookup(name).is_none()
                    && self.program.globals.iter().any(|g| &g.name == name));
            // A `modify` argument that is module state (`insert(cells, v)`),
            // a field or an element (`fill(p.a)`, `r.xs.pop()`) is passed as
            // the place: the callee writes it where it lies, and a borrow of
            // it would be written through.
            if *cap == Capability::Modify && (global || !matches!(a, Expr::Var { .. })) {
                let at = self.modify_place(a, line, out)?;
                let (slot, at, takes) = ((0, vs.len()), at.0, false);
                vs.push((Arg::Place(at), *cap));
                of_vs.extend(placed.then_some(k));
                let at = out.len();
                let e = a;
                self.frame.operands.push(Operand { slot, at, e, takes });
                continue;
            }
            let crossing = param_ty(k).and_then(|to| self.crossing(a, to));
            let v = if let Some(to) = crossing {
                let t = self.checked_temp(&to, a, line, out)?;
                if self.arg_released(a, t, name, of, k) {
                    self.body.names[t.index()].arg_drop = Some(a.id());
                }
                Val::Name(t)
            } else if *cap == Capability::Consume {
                // The write-back form on module state (`books.push(b)`), a
                // field or an element: the receiver leaves the place after
                // the other arguments, which may read it, and the store after
                // the call fills it. A field of a value the body owns leaves
                // with no store too, and the kernel keeps the hole. Any other
                // place keeps its value, so a take of it is refused.
                if k == 0
                    && rebuilds
                    && (global || !matches!(a, Expr::Var { .. } | Expr::Consume { .. }))
                    && is_place_read(a)
                    && (back || self.leaves_a_hole(a))
                {
                    let place = match self.frame.back_at.take().filter(|_| back) {
                        Some(place) => place,
                        None => self.place(a, out)?,
                    };
                    self.frame.pending_receiver = None;
                    left = Some((place, out.len()));
                    continue;
                } else {
                    let v = self.val(a, out)?;
                    let union = union_ty(self, &v, k);
                    match union.as_ref().or(param_ty(k)) {
                        Some(t) => self.fit(v, Some(t), line, out)?,
                        None => {
                            let slot = self.builtin_slot(name, args, k, &v);
                            self.fit(v, slot.as_ref(), line, out)?
                        }
                    }
                }
            } else {
                let v = self.read_at(a, out, Some((name, of, k)))?;
                // A borrow keeps the check the emitter runs, and a member of
                // a union its view.
                let ruled = |n: &Name, to: &&Type| {
                    let from = &self.body.names[n.index()].ty;
                    let decls = self.proto.types();
                    vyrn_frontend::validate::required(from, to, decls).is_some() && !self.owns(from)
                };
                let to = match &v {
                    Val::Name(n) => param_ty(k).filter(|to| ruled(n, to)),
                    Val::Lit(_) => None,
                };
                self.fit(v, to, line, out)?
            };
            self.frame.call_keeps = None;
            if let Val::Name(t) = v {
                // Queue the drop `read_arg`'s key stands for. The key also
                // stands on a borrow (a forced `lazy` field); only a name
                // this frame releases is dropped.
                let info = &self.body.names[t.index()];
                if info.releases && info.arg_drop.is_some() && !self.frame.after.contains(&t) {
                    temps_to_drop.push(t);
                }
            }
            let taken = *cap == Capability::Consume && kind.declared();
            if let (Val::Name(n), true) = (&v, spent[k]) {
                given_up.push(*n);
            }
            let cap = match spent[k] || taken && self.copied_in(a, &v) {
                true => Capability::Read,
                false => *cap,
            };
            let to = match forwards {
                true => &mut forwarded,
                false => &mut vs,
            };
            // A `modify` argument is the place, and so is the receiver a
            // rebuilding call hands back: the call reads it after the others.
            if cap != Capability::Modify && !(k == 0 && rebuilds) && !last {
                let slot = (usize::from(forwards), to.len());
                self.operand(slot, a, &v, cap == Capability::Consume, out.len());
            }
            to.push((Arg::Val(v), cap));
            match forwards {
                true => of_forwarded.extend(placed.then_some(k)),
                false => of_vs.extend(placed.then_some(k)),
            }
        }
        self.in_order(from, [&mut vs, &mut forwarded], out);
        if placed {
            by_parameter(&mut vs, &of_vs);
            by_parameter(&mut forwarded, &of_forwarded);
            by_parameter(&mut targets, &of_targets);
        }
        // The function value a call goes through was read before its arguments.
        if let (Callee::Value(n), Some(a)) = (kind, args.first()) {
            let (slot, takes, mut v) = ((0, 0), false, Val::Name(n));
            let o = Operand {
                slot,
                at: start,
                e: a,
                takes,
            };
            self.settle(&mut v, o, out);
            if let Val::Name(t) = v {
                kind = Callee::Value(t);
            }
        }
        if let (Some((mut place, at)), Some(a)) = (left, args.first()) {
            if at < out.len() {
                self.pin(&mut place, at, a, out);
            }
            let t = self.temp(self.ty_of(a)?.into_owned(), a.line());
            out.push(St::Let(t, Rhs::Take(place)));
            self.hold(t);
            vs.insert(0, (Arg::Val(Val::Name(t)), Capability::Consume));
        }
        // The caller's line, which the call does not write
        // ([`vyrn_frontend::ast::Function::caller_line`]).
        if let Callee::Fn(id) = kind {
            if self.program.functions[id.index()].caller_line {
                vs.push((Arg::Val(Val::Lit(Lit::Int(line as i64))), Capability::Read));
            }
        }
        vs.extend(forwarded);
        for (a, _) in &mut vs {
            let Arg::Val(Val::Name(n)) = a else {
                continue;
            };
            if !given_up.contains(n) {
                continue;
            }
            let info = &self.body.names[n.index()];
            if info.binding.is_some() {
                let (t, v) = (self.temp(info.ty.clone(), line), Val::Name(*n));
                self.bind(t, Rhs::Val(v), out);
                *n = t;
            }
            if self.body.names[n.index()].releases {
                temps_to_drop.push(*n);
            }
        }
        if drains {
            self.frame.drain -= 1;
        }
        self.frame.after.extend(temps_to_drop);
        // `Int32(n)` and its siblings convert between scalars. The operand is
        // read above like any argument, so the keying and drains stay.
        let to = match vyrn_frontend::types::converts_open(name) {
            true => ret.clone(),
            false => vyrn_frontend::types::numeric_conv_target(name),
        };
        if let (Some(to), [(Arg::Val(v), _)]) = (to, vs.as_slice()) {
            return Ok(Rhs::Prim(Op::Conv(to), vec![v.clone()], ret));
        }
        // A method is a call after dispatch, and so is a role's row on a type
        // that declares the role: `x.copy()` of a type with `impl Copy`.
        let role = vyrn_frontend::prelude::row_role(name);
        let dispatched = match (kind, args.first(), role) {
            (Callee::Method, ..) => method,
            (Callee::Reserved, Some(r), Some(role)) => self.answered(role, r),
            _ => None,
        };
        let (callee, kind, solved) = match dispatched {
            Some((id, f, solved)) => (f, Callee::Fn(id), solved),
            // The checker solved the call `dest` is; a render's call of its
            // `impl Show` has no node, so its arguments solve it here.
            None if named.is_some() || (dest.is_none() && matches!(kind, Callee::Fn(_))) => {
                let tys = args.iter().map(|a| self.ty_of(a).ok());
                let on = named.as_ref().map(|(_, on)| on);
                let solved = self
                    .member_args(name, tys, ret.as_ref(), &[], on)
                    .unwrap_or_default();
                (name.to_string(), kind, solved)
            }
            None if name == COPY && self.copies_by_impl(&args[0])? => {
                (COPY_PARTS.to_string(), kind, Vec::new())
            }
            None if name == "@copyFrom" && self.copies_by_impl(&args[1])? => {
                (COPY_FROM_PARTS.to_string(), kind, Vec::new())
            }
            None => (name.to_string(), kind, Vec::new()),
        };
        Ok(Rhs::Call {
            callee,
            args: vs,
            write_back,
            kind,
            ret,
            solved,
            targets,
            awaits: None,
        })
    }

    /// Whether the place `e` is a field, at any depth, of a name that is no
    /// parameter, capture or loop variable. The kernel tracks the hole a take
    /// leaves there; it tracks none in module state or in an element.
    fn leaves_a_hole(&self, mut e: &Expr) -> bool {
        while let Expr::Field { expr, .. } = e {
            e = expr;
        }
        matches!(e, Expr::Var { name, .. } if (self.lookup(name))
            .is_some_and(|n| self.body.names[n.index()].borrow_kind.is_none()))
    }

    /// The type of the slot argument `k` of the builtin `name` fills, under
    /// the type arguments its receiver solves: `T` of `xs.push(v)` is the
    /// element type of `xs`. `None` where [`Builder::fit`] leaves `v` as it
    /// is: a literal, or no record at a receiver whose type names no rule.
    fn builtin_slot(&self, name: &str, args: &[Expr], k: usize, v: &Val) -> Option<Type> {
        use vyrn_frontend::types::{record_fields, walk_type};
        let Val::Name(n) = v else {
            return None;
        };
        let decls = self.proto.types();
        let recv = self.ty_of(args.first()?).ok()?;
        let mut ruled = false;
        walk_type(&recv, &mut |t| {
            ruled |= vyrn_frontend::types::ruled(t, decls);
        });
        if !ruled {
            record_fields(&self.body.names[n.index()].ty, decls)?;
        }
        let sig = prelude::signature(name)?;
        let mut subst = QuickMap::default();
        vyrn_frontend::types::solve_param(&sig.params.first()?.ty, &recv, &mut subst);
        Some(vyrn_frontend::types::substitute(
            &sig.params.get(k)?.ty,
            &subst,
        ))
    }

    /// Whether the language gives the type `recv` has in this instance the member `name`.
    fn given(&self, name: &str, recv: &Expr) -> bool {
        let types = self.proto.types();
        (self.ty_of(recv))
            .is_ok_and(|t| prelude::gives(&vyrn_frontend::types::resolved(&t, types), name))
    }

    /// The impl function the method `name` dispatches to on `recv`'s type,
    /// and its type arguments ([`Builder::impl_args`]): the one function the
    /// program declares under a name some protocol with that method mangles.
    /// A receiver that is a bounded type parameter as written dispatches
    /// through the protocol its bound names ([`Builder::protocol_member`]).
    fn dispatched(
        &self,
        name: &str,
        args: &[Expr],
        via: Option<&str>,
        ret: Option<&Type>,
        checked: &[(String, Bound)],
    ) -> Option<(String, Vec<(String, Bound)>)> {
        let recv = args.first()?;
        let rty = self.ty_of(recv).ok()?;
        let bound = (self.protocol_member(name, recv, via))
            .map(|(id, _)| self.program.protocol_of(id).name.as_str())
            .or(via);
        let (impls, types) = (&self.program.impls, self.proto.types());
        let on = impls.read_as(&rty, types, name, bound)?;
        // The checker refused a program's own member beside one the language gives the type,
        // so a call that names no protocol is the language's.
        let bound = bound.or_else(|| prelude::given_by(&self.program.protocols, &on, name));
        let operand = || Some(self.ty_of(args.get(1)?).ok()?.into_owned());
        let f = (impls.answering(&on, name, bound, operand, types)?).member(name)?;
        let rest = args[1..].iter().map(|a| self.ty_of(a).ok());
        let tys = std::iter::once(Some(Cow::Borrowed(&*on))).chain(rest);
        let solved = self.impl_args(&f, tys, ret, checked)?;
        Some((f, solved))
    }

    /// Whether `args` is one receiver `toString` renders with no impl
    /// selected here: a type the language renders (`types::renders`), or a
    /// type parameter bounded by `Show`, whose instance selects.
    fn renders(&self, args: &[Expr]) -> bool {
        use vyrn_frontend::types::{renders_written, resolved};
        let show = Role::Show.name();
        let [recv] = args else {
            return false;
        };
        if let Some(Type::Param(t)) = node_ty(self.own, recv.id()) {
            let bounds = self.bounds.and_then(|b| b.get(t));
            let protocols = &self.program.protocols;
            let grants = |b: &vyrn_frontend::ast::Bounded| {
                vyrn_frontend::prelude::grants(protocols, &b.protocol, show)
            };
            return bounds.is_some_and(|bs| bs.iter().any(grants));
        }
        let decls = self.proto.types();
        self.ty_of(recv)
            .is_ok_and(|t| renders_written(&self.program.impls, &t, &resolved(&t, decls), decls))
    }

    /// The member of `role` with a body that `recv`'s type declares an impl
    /// of, and its type arguments: the `impl Copy` function `x.copy()` calls.
    /// An intrinsic member answers nothing; its row lowers it.
    fn answered(&self, role: Role, recv: &Expr) -> Option<(FnId, String, Vec<(String, Bound)>)> {
        let impls = &self.program.impls;
        if !impls.any_of(role.name()) {
            return None;
        }
        let rty = self.ty_of(recv).ok()?;
        let f = impls.method(role.name(), &rty, role.member(0), self.proto.types())?;
        let id = self.fn_id(&f)?;
        let solved = self.impl_args(&f, [Some(rty)], None, &[])?;
        Some((id, f, solved))
    }

    /// The impl member `f.name(..)` calls in this instance: the static
    /// member `name` of the impl of the constructor `f` is bound to.
    fn static_member(&self, f: &str, name: &str) -> Option<(String, QuickMap<String, Bound>)> {
        let b = self.statics?.get(f)?;
        (self.program.impls).static_member(b, name, self.proto.types())
    }

    /// Whether the program declares `f` as a non-generic function.
    fn concrete_fn(&self, f: &str) -> bool {
        self.declared(f)
            .is_some_and(|(_, g)| g.type_params.is_empty())
    }

    /// Per argument of a call to `name`, the [`Target`] a `fn`-typed
    /// parameter is bound to: a declared function, a bound parameter of this
    /// body, a lambda literal with its captures, or a stored value
    /// forwarded as its one capture. A lambda or a parameter at a `consume`
    /// position is a stored value, so the row names its move. Empty where the
    /// callee takes no function. A parameter is `fn`-typed as written; one of
    /// an alias type takes a stored value.
    fn targets_of(&self, name: &str, args: &[Expr], state: &[Vec<Name>]) -> Vec<Option<Target>> {
        let row = || (self.program.intrinsics().iter()).find(|f| f.name == name);
        let Some(f) = self.declared(name).map(|(_, f)| f).or_else(row) else {
            return Vec::new();
        };
        if !f.params.iter().any(|p| matches!(p.ty, Type::Fn(..))) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (k, (p, a)) in f.params.iter().zip(args).enumerate() {
            if !matches!(p.ty, Type::Fn(..)) {
                out.push(None);
                continue;
            }
            let value = Target::Value(p.name.to_string());
            let t = match a {
                // At a `consume` position the literal falls to the last arm:
                // a value the kernel judges ([`NameInfo::closure_reads`]).
                Expr::Lambda { line, col, .. } if p.capability != Capability::Consume => {
                    let lent = state.get(k).map_or(&[][..], Vec::as_slice);
                    let caps = (self.captures_beside(a, lent).into_iter())
                        .filter_map(|c| match c {
                            Val::Name(n) => Some(n),
                            Val::Lit(_) => None,
                        })
                        .map(|n| {
                            let info = &self.body.names[n.index()];
                            (info.source.clone(), info.ty.clone())
                        })
                        .collect();
                    let key = lambda_spelling(&self.body.name, *line, *col);
                    Target::Lambda(key, caps, p.ty.clone(), Vec::new())
                }
                Expr::Var { name: v, .. } => match self.lookup(v) {
                    // A lambda frame's capture is a parameter no call binds.
                    Some(n)
                        if self.body.params.contains(&n)
                            && matches!(self.body.names[n.index()].ty, Type::Fn(..))
                            && self.body.names[n.index()].borrow_kind
                                != Some(BorrowKind::Capture) =>
                    {
                        AtRead::of(p.capability).map_or(value, |r| Target::Param(n, r))
                    }
                    Some(_) => value,
                    // An intrinsic keeps the function it consumes, so it takes a value.
                    None if f.is_intrinsic && p.capability == Capability::Consume => value,
                    None if self.concrete_fn(v) => Target::Fn(v.clone()),
                    None if self.declared(v).is_some() => return Vec::new(),
                    // Module state.
                    None => value,
                },
                _ => value,
            };
            out.push(Some(t));
        }
        if out.iter().all(Option::is_none) {
            return Vec::new();
        }
        out
    }

    /// The function the argument `a` gives a parameter with an `effects` clause.
    fn given_fn(&self, a: &Expr) -> Result<vyrn_frontend::effects::Given, Gap> {
        use vyrn_frontend::effects::Given;
        Ok(match a {
            Expr::Lambda { line, col, .. } => {
                Given::Lambda(lambda_spelling(&self.body.name, *line, *col).into())
            }
            Expr::Var { name, .. } => match self.lookup(name) {
                Some(n) => {
                    let info = &self.body.names[n.index()];
                    (info.most).map_or_else(|| Given::Value(info.ty.clone()), Given::Within)
                }
                None if self.declared(name).is_some() => Given::Fn(name.as_str().into()),
                None => Given::Value(self.ty_of(a)?.into_owned()),
            },
            _ => Given::Value(self.ty_of(a)?.into_owned()),
        })
    }

    /// Whether a bare name no binding holds is a sum's nullary case, `None`.
    fn is_nullary(&self, name: &str) -> bool {
        vyrn_frontend::sums::nullary(name)
    }
}

vyrn_frontend::body_scope_descent!(BodyVisit, body_block, body_stmt, body_expr);

/// The binding a place expression names: `s.id[0]` names `s`.
fn place_base(name: &str) -> &str {
    &name[..name.find(['.', '[']).unwrap_or(name.len())]
}

/// Whether `path` is the spelling [`vyrn_frontend::ast::place_path`] gives `e`.
fn spells(path: &str, e: &Expr) -> bool {
    match e {
        Expr::Var { name, .. } => name == path,
        Expr::Field { expr, field, .. } => (path.strip_suffix(field.as_str()))
            .and_then(|rest| rest.strip_suffix('.'))
            .is_some_and(|rest| spells(rest, expr)),
        _ => false,
    }
}

/// Whether a lambda body's mentions read `base` or a place under it.
fn reads_place(vars: &[&Expr], base: &str) -> bool {
    vars.iter().any(|v| match v {
        Expr::Var { name, .. } => {
            name == base
                || (name.len() > base.len()
                    && name.starts_with(base)
                    && matches!(name.as_bytes()[base.len()], b'.' | b'['))
        }
        _ => false,
    })
}

/// The captured local variables of a lambda body, in first-seen
/// order: names read in the body that are not in `locals` (the lambda's
/// parameters and its own bindings) and that `is_local` answers for as an
/// enclosing local. This is the one statement of the capture order: the
/// closure row lists its captures in it, and the lambda's frame takes them as
/// its first parameters in it.
fn lambda_captures(
    body: &LambdaBody,
    locals: vyrn_frontend::hash::QuickSet<String>,
    is_local: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    struct CapturesOf<'a> {
        out: Vec<String>,
        seen: vyrn_frontend::hash::QuickSet<String>,
        is_local: &'a dyn Fn(&str) -> bool,
    }

    impl CapturesOf<'_> {
        fn take(&mut self, n: &str, locals: &vyrn_frontend::hash::QuickSet<String>) {
            if locals.contains(n) || self.seen.contains(n) {
                return;
            }
            // The lifted function reaches module state and functions directly.
            if (self.is_local)(n) {
                self.seen.insert(n.to_string());
                self.out.push(n.to_string());
            }
        }
    }

    impl BodyVisit<'_> for CapturesOf<'_> {
        fn expr(&mut self, e: &Expr, locals: &vyrn_frontend::hash::QuickSet<String>) -> bool {
            match e {
                Expr::Var { name, .. } => self.take(place_base(name), locals),
                // A call captures a callee that names an enclosing local:
                // `|req, ps| run(req)` over a `fn`-typed `run` calls a value,
                // not a symbol. `is_local` is false for a top-level function.
                Expr::Call { name, .. } => self.take(name, locals),
                // A lambda body holds no lambda literal.
                Expr::Lambda { .. } => return false,
                _ => {}
            }
            true
        }
    }

    let mut v = CapturesOf {
        out: Vec::new(),
        seen: vyrn_frontend::hash::QuickSet::default(),
        is_local,
    };
    let mut locals = locals;
    match body {
        LambdaBody::Expr(e) => body_expr(e, &locals, &mut v),
        LambdaBody::Block(b) => body_block(b, &mut locals, &mut v),
    }
    v.out
}

/// The fields a lambda body reads of the enclosing locals it reads in no other way:
/// the local, the field's path and its first read, in first-seen order. `keeps` answers
/// for a local and one read of a field of it whether the closure may hold that field.
fn field_reads<'e>(
    body: &'e LambdaBody,
    locals: vyrn_frontend::hash::QuickSet<String>,
    keeps: &dyn Fn(&str, &Expr) -> bool,
) -> Vec<(String, String, &'e Expr)> {
    struct Reads<'e, 'k> {
        fields: Vec<(String, String, &'e Expr)>,
        whole: vyrn_frontend::hash::QuickSet<String>,
        keeps: &'k dyn Fn(&str, &Expr) -> bool,
    }

    impl<'e> BodyVisit<'e> for Reads<'e, '_> {
        fn expr(&mut self, e: &'e Expr, locals: &vyrn_frontend::hash::QuickSet<String>) -> bool {
            match e {
                Expr::Field { .. } => {
                    let Some((root, path)) = vyrn_frontend::ast::place_path(e) else {
                        return true;
                    };
                    if locals.contains(&root) || !(self.keeps)(&root, e) {
                        return true;
                    }
                    if !self.fields.iter().any(|(_, p, _)| *p == path) {
                        self.fields.push((root, path, e));
                    }
                    return false;
                }
                Expr::Var { name, .. } if !locals.contains(place_base(name)) => {
                    self.whole.insert(place_base(name).to_string());
                }
                Expr::Call { name, .. } if !locals.contains(name) => {
                    self.whole.insert(name.clone());
                }
                _ => {}
            }
            true
        }
    }

    let mut v = Reads {
        fields: Vec::new(),
        whole: vyrn_frontend::hash::QuickSet::default(),
        keeps,
    };
    let mut locals = locals;
    match body {
        LambdaBody::Expr(e) => body_expr(e, &locals, &mut v),
        LambdaBody::Block(b) => body_block(b, &mut locals, &mut v),
    }
    let whole = v.whole;
    v.fields.retain(|(root, ..)| !whole.contains(root));
    v.fields
}

/// Every `Var` node in a lambda's body, nested lambdas included, minus the
/// names the body itself binds: where an untyped parameter's type can be
/// read, and which captures the closure reads as values. A shadowed name is
/// not recorded: a capture is a read, and counting one would refuse a program
/// that reads nothing.
fn mentions_in_lambda(body: &LambdaBody) -> Vec<&Expr> {
    struct Mentions<'e>(Vec<&'e Expr>);

    impl<'e> BodyVisit<'e> for Mentions<'e> {
        fn expr(&mut self, e: &'e Expr, locals: &vyrn_frontend::hash::QuickSet<String>) -> bool {
            if let Expr::Var { name, .. } = e {
                if !locals.contains(place_base(name)) {
                    self.0.push(e);
                }
            }
            true
        }
    }

    let mut v = Mentions(Vec::new());
    let mut locals = vyrn_frontend::hash::QuickSet::default();
    match body {
        LambdaBody::Expr(e) => body_expr(e, &locals, &mut v),
        LambdaBody::Block(b) => body_block(b, &mut locals, &mut v),
    }
    v.0
}

/// The checker's type for the expression at `node`, off the record `own` is
/// lowered against. `None` for a node the checker never typed.
fn node_ty(own: &Ownership, node: NodeId) -> Option<&Type> {
    own.record.node_types.get(&node)
}

/// The type arguments the checker solved at the call `node`, as the body
/// writes them: before an instance's substitution, each parameter by its
/// written name.
fn node_solved(own: &Ownership, node: NodeId) -> Option<Vec<(String, Bound)>> {
    use vyrn_frontend::{ast::written_param, types::written_params};
    let (_, s) = own.record.node_substs.get(&node)?;
    Some(
        (s.iter())
            .map(|(p, t)| {
                let t = match t {
                    Bound::Type(t) => Bound::Type(written_params(t).unwrap_or_else(|| t.clone())),
                    c => c.clone(),
                };
                (written_param(p).to_string(), t)
            })
            .collect(),
    )
}

/// The declaration the checker recorded at the call `node` it typed `Err`
/// for the typed judgment ([`vyrn_frontend::checker::Recorded::calls`]).
fn call_decl(own: &Ownership, node: NodeId) -> Option<vyrn_frontend::checker::CallDecl> {
    own.record.calls.get(&node).cloned()
}

/// The name a lambda literal at `line` and `col` inside the body named
/// `outer` is built and emitted under, and so its key in
/// [`crate::World::body_of`].
pub fn lambda_spelling(outer: &str, line: usize, col: usize) -> String {
    format!("{outer}@lambda:{line}:{col}")
}

/// The line and column of a lambda key [`lambda_spelling`] spelled, which
/// is how a lambda source is named.
pub fn lambda_at(name: &str) -> Option<(usize, usize)> {
    let (_, at) = name.rsplit_once("@lambda:")?;
    let (line, col) = at.split_once(':')?;
    Some((line.parse().ok()?, col.parse().ok()?))
}

/// The instance of `body` whose `fn`-typed parameters are bound:
/// each parameter in `bound` leaves the parameter list, a call through it is
/// [`Callee::Bound`] to its target, and a call that passes it on names that
/// target. A lambda target's captures take the parameter's place; a call
/// through it passes them first, and a call passing it on takes them after
/// its own arguments ([`in_order`]). A lambda that captures it is specialized
/// over its target in the same way. A bound parameter read as a value is
/// made once, before its first read: its target's closure variant. `None`
/// where a pass-through names no target.
pub fn specialize(body: &Body, bound: &[(Name, Target)]) -> Option<Body> {
    if bound.iter().any(|(_, t)| matches!(t, Target::Param(..))) {
        return None;
    }
    let mut out = body.clone();
    let values: Vec<Name> = (bound.iter())
        .filter_map(|(n, t)| match t {
            Target::Value(source) => {
                out.names[n.index()].source = source.clone();
                Some(*n)
            }
            _ => None,
        })
        .collect();
    let mut caps: Vec<(Name, Vec<Name>)> = Vec::new();
    for (n, t) in bound {
        let Target::Lambda(_, cs, ..) = t else {
            continue;
        };
        let names = (cs.iter())
            .map(|(source, ty)| {
                let mut info = out.names[n.index()].clone();
                info.source = source.clone();
                info.ty = ty.clone();
                out.names.push(info);
                Name((out.names.len() - 1) as u32)
            })
            .collect();
        caps.push((*n, names));
    }
    bind_targets(&mut out.stmts, bound, &caps);
    // A `consume` parameter bound to a named function holds nothing, so its
    // release leaves with it. A lambda's stays, and the emitter declines it.
    unbind_drops(&mut out.stmts, &|n| {
        (bound.iter()).any(|(b, t)| *b == n && matches!(t, Target::Fn(_)))
    });
    let mut reads = vec![0; out.names.len()];
    count_reads(&out.stmts, &mut reads);
    let gone = |n: &Name| !values.contains(n);
    for (n, t) in bound
        .iter()
        .filter(|(n, _)| gone(n) && reads[n.index()] > 0)
    {
        let parts = (caps.iter().find(|(c, _)| c == n))
            .map(|(_, ns)| ns.iter().map(|c| Val::Name(*c)).collect())
            .unwrap_or_default();
        // A target with captures makes a value that owns its capture box, and
        // the lambda that captures it holds a copy, so it is released after.
        let release = !Vec::is_empty(&parts);
        if release {
            let info = &mut out.names[n.index()];
            (info.releases, info.heap, info.borrow, info.borrow_kind) = (true, true, false, None);
        }
        let made = St::Let(*n, Rhs::Make(Ctor::Closure(t.clone()), parts));
        let all = reads[n.index()];
        make_before_reads(
            &mut out.stmts,
            &mut vec![0; out.names.len()],
            *n,
            all,
            made,
            release,
        );
    }
    out.params = (out.params.iter())
        .flat_map(|p| match caps.iter().find(|(n, _)| n == p) {
            Some((_, names)) => names.clone(),
            None if gone(p) && bound.iter().any(|(n, _)| n == p) => Vec::new(),
            None => vec![*p],
        })
        .collect();
    Some(out)
}

/// Sorts `xs` by the parameter each belongs to, which `of` holds beside it.
fn by_parameter<T>(xs: &mut Vec<T>, of: &[usize]) {
    let mut pairs: Vec<(usize, T)> = of.iter().copied().zip(xs.drain(..)).collect();
    pairs.sort_by_key(|(k, _)| *k);
    xs.extend(pairs.into_iter().map(|(_, x)| x));
}

/// A higher-order call row's arguments in its instance's order. The row omits each
/// `fn` argument and [`specialize`] appends the forwarded captures after its own;
/// the instance takes them where the `fn` parameter stood in `types`, the callee's
/// parameters. `None` where the counts disagree.
pub fn in_order<'t>(
    types: impl Iterator<Item = &'t Type>,
    targets: &[Target],
    args: &[(Arg, Capability)],
) -> Option<Vec<(Arg, Capability)>> {
    let own = args.len().checked_sub(targets.iter().map(forwards).sum())?;
    let (own, forwarded) = args.split_at(own);
    let (mut own, mut forwarded, mut ts) = (own.iter(), forwarded.iter(), targets.iter());
    let mut out = Vec::new();
    for ty in types {
        if matches!(ty, Type::Fn(..)) {
            out.extend(forwarded.by_ref().take(forwards(ts.next()?)).cloned());
        } else {
            out.push(own.next()?.clone());
        }
    }
    (own.next().is_none() && forwarded.next().is_none()).then_some(out)
}

/// The most lambdas one [`Target`] holds, itself included. Two functions that each
/// capture both of the last level's would double the target at every level.
const HELD: usize = 16;

/// Whether the frame of the lambda `key`, specialized over `fns` so far, may be
/// specialized over `to` too. A lambda that `to` already holds may not: a function
/// that calls itself with a lambda over its own parameter would have an instance
/// per turn, without end. A captured function that is not held stays a value.
fn held_in(key: &str, to: &Target, fns: &[(String, Target)]) -> bool {
    /// Counts the lambdas `t` holds into `n`, and answers whether `key` is none.
    fn free(key: &str, t: &Target, n: &mut usize) -> bool {
        let Target::Lambda(k, _, _, fns) = t else {
            return true;
        };
        *n += 1;
        k != key && fns.iter().all(|(_, t)| free(key, t, n))
    }
    let mut n = 1;
    (fns.iter().map(|(_, t)| t).chain([to])).all(|t| free(key, t, &mut n)) && n <= HELD
}

/// How many arguments a call row lists for a `fn` argument bound to `t`.
pub(crate) fn forwards(t: &Target) -> usize {
    match t {
        Target::Lambda(_, captures, ..) => captures.len(),
        Target::Value(_) => 1,
        Target::Fn(_) | Target::Param(..) => 0,
    }
}

/// Puts `made`, the row that binds `n`, before the first of the `all` rows
/// that read `n`, in the innermost list that holds every one, and with
/// `release` a release of `n` where its borrow ends ([`borrow_end`]) and before
/// each exit until then. `reads` counts by name.
///
/// `n` is a `read` parameter ([`Builder::targets_of`] binds a lambda only
/// there), so the checker lets no row move or store it: each read is a
/// borrow, which a `let` may alias.
fn make_before_reads(
    ss: &mut Vec<St>,
    reads: &mut Vec<u32>,
    n: Name,
    all: u32,
    made: St,
    release: bool,
) {
    let mut count = |ss: &[St]| {
        reads.fill(0);
        count_reads(ss, reads);
        reads[n.index()]
    };
    let mut within = |s: &mut St| s.lists_mut().position(|l| count(l) == all);
    if let Some((i, l)) = (ss.iter_mut().enumerate()).find_map(|(i, s)| Some((i, within(s)?))) {
        if let Some(inner) = ss[i].lists_mut().nth(l) {
            make_before_reads(inner, reads, n, all, made, release);
        }
        return;
    }
    let first = |s: &St| count(std::slice::from_ref(s)) > 0;
    let i = ss.iter().position(first).unwrap_or(0);
    if release {
        let end = borrow_end(&ss[i..], n);
        let mut held: Vec<St> = ss.drain(i..=i + end).collect();
        release_on_exits(&mut held, n, false);
        held.push(St::Drop(n, Site::None, 0, None));
        ss.splice(i..i, held);
    }
    ss.insert(i, made);
}

/// The index of the last row of `ss` that names `n`, or a name a row at any
/// depth made an alias of it.
fn borrow_end(ss: &[St], n: Name) -> usize {
    let mut aliases = vec![n];
    let mut end = 0;
    let mut ns = Vec::new();
    for (i, s) in ss.iter().enumerate() {
        ns.clear();
        names_in(s, &mut ns);
        if ns.iter().any(|m| aliases.contains(m)) {
            end = i;
        }
        for (r, _) in s.rows() {
            let of = match r {
                St::Let(m, Rhs::Val(a)) => Some((*m, a.clone())),
                St::Let(m, Rhs::Read(p)) => root_name(p).map(|a| (*m, a)),
                St::Store {
                    place: Place::Name(m),
                    value,
                    ..
                } => Some((*m, value.clone())),
                _ => None,
            };
            if let Some((m, Val::Name(a))) = of {
                if aliases.contains(&a) {
                    aliases.push(m);
                }
            }
        }
    }
    end
}

/// Puts a release of `n` before each row under `ss` that leaves `ss`: a
/// `return`, or a `break` or `continue` under no loop of `ss` (`in_loop` says
/// `ss` is a loop's own list or stands in one).
fn release_on_exits(ss: &mut Vec<St>, n: Name, in_loop: bool) {
    let mut i = 0;
    while i < ss.len() {
        let leaves = match &ss[i] {
            St::Return { .. } => true,
            St::Break { .. } | St::Continue { .. } => !in_loop,
            _ => false,
        };
        if leaves {
            ss.insert(i, St::Drop(n, Site::None, 0, None));
            i += 1;
        } else {
            let inner = in_loop || matches!(ss[i], St::Loop { .. });
            ss[i]
                .lists_mut()
                .for_each(|l| release_on_exits(l, n, inner));
        }
        i += 1;
    }
}

/// Deletes from `ss`, at every depth, each release of a name `gone` answers.
fn unbind_drops(ss: &mut Vec<St>, gone: &dyn Fn(Name) -> bool) {
    ss.retain(|s| !matches!(s, St::Drop(n, ..) | St::Row { name: n, .. } if gone(*n)));
    for s in ss.iter_mut() {
        s.lists_mut().for_each(|l| unbind_drops(l, gone));
    }
}

fn bind_targets(ss: &mut [St], bound: &[(Name, Target)], caps: &[(Name, Vec<Name>)]) {
    each_row_mut(ss, &mut |s| {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            return;
        };
        // A second name for a parameter is its value, as in a written `let g = f`: the
        // names of a place are not counted as reads ([`count_reads`]).
        if let Rhs::Read(Place::Name(n)) = *rhs {
            if bound.iter().any(|(b, _)| *b == n) {
                *rhs = Rhs::Val(Val::Name(n));
            }
        }
        let Rhs::Call {
            callee,
            args,
            kind,
            targets,
            ..
        } = rhs
        else {
            return;
        };
        bind_call(callee, kind, targets, args, bound, caps);
    });
}

/// [`bind_targets`] for one call: its callee and its targets, over its arguments.
fn bind_call(
    callee: &mut String,
    kind: &mut Callee,
    targets: &mut Vec<Target>,
    args: &mut Vec<(Arg, Capability)>,
    bound: &[(Name, Target)],
    caps: &[(Name, Vec<Name>)],
) {
    let read = |n: Name| (Arg::Val(Val::Name(n)), Capability::Read);
    let held = |p: Name| {
        let names = caps.iter().find(|(n, _)| *n == p).map(|(_, ns)| ns);
        names.into_iter().flatten().copied()
    };
    let target = |p: Name| bound.iter().find(|(n, _)| *n == p).map(|(_, t)| t);
    let known = |arg: &(Arg, Capability)| match &arg.0 {
        Arg::Val(Val::Name(p)) => target(*p)
            .filter(|t| matches!(t, Target::Fn(_) | Target::Lambda(..)))
            .map(|t| (*p, t)),
        _ => None,
    };
    let own = (args.len()).saturating_sub(targets.iter().map(forwards).sum());
    let mut forwarded = args.split_off(own).into_iter();
    for t in targets.iter_mut() {
        match t {
            Target::Fn(_) => {}
            Target::Value(_) => {
                let Some(arg) = forwarded.next() else {
                    continue;
                };
                // A lambda passes on the function it captures as a value.
                match known(&arg) {
                    Some((p, to)) if arg.1 == Capability::Read => {
                        *t = to.clone();
                        args.extend(held(p).map(read));
                    }
                    _ => args.push(arg),
                }
            }
            Target::Param(p, _) => {
                let p = *p;
                let Some(to) = target(p) else { continue };
                *t = to.clone();
                // A stored value forwards itself, the parameter that
                // stays under its name.
                if matches!(to, Target::Value(_)) {
                    args.push(read(p));
                }
                args.extend(held(p).map(read));
            }
            Target::Lambda(key, cs, _, fns) => {
                for (source, ty) in std::mem::take(cs) {
                    let Some(arg) = forwarded.next() else { break };
                    match known(&arg) {
                        Some((p, to)) if held_in(key, to, fns) => {
                            if let Target::Lambda(_, inner, ..) = to {
                                cs.extend(inner.iter().cloned());
                            }
                            args.extend(held(p).map(read));
                            fns.push((source, to.clone()));
                        }
                        _ => {
                            cs.push((source, ty));
                            args.push(arg);
                        }
                    }
                }
            }
        }
    }
    if let Some(v) = kind.value() {
        match target(v) {
            Some(Target::Fn(f)) => {
                *kind = Callee::Bound;
                *callee = f.clone();
            }
            Some(to @ Target::Lambda(key, ..)) => {
                *kind = Callee::Bound;
                *callee = key.clone();
                *targets = vec![to.clone()];
                args.splice(0..0, held(v).map(read));
            }
            Some(Target::Value(source)) => *callee = source.clone(),
            _ => {}
        }
    }
}

/// The declared `release` bodies the row `s` runs where it stands: a drop or
/// a release row runs its name's, and a store runs those of the value it
/// displaces, which has the stored value's type.
pub fn released<'a>(s: &St, names: &'a [NameInfo]) -> &'a [String] {
    let n = match s {
        St::Drop(n, ..) | St::Row { name: n, .. } => *n,
        St::Store {
            value: Val::Name(n),
            old: Old::Released | Old::Pending,
            ..
        } => *n,
        _ => return &[],
    };
    &names[n.index()].runs
}

/// Hands `f` each name whose value the row `s` copies where it stands: the
/// result of a copy, the keys a map hands out and the elements an inline array
/// does, the key a tally may insert, and each capture of a closure that may
/// outlive its frame, whose block holds copies.
pub fn copied<'a>(s: &St, names: &'a [NameInfo], f: &mut dyn FnMut(&'a NameInfo)) {
    let of = |v: &Val| match v {
        Val::Name(n) => Some(&names[n.index()]),
        Val::Lit(_) => None,
    };
    let St::Let(n, rhs) = s else { return };
    match rhs {
        Rhs::Call {
            callee,
            args,
            kind: Callee::Builtin | Callee::Reserved,
            ..
        } => match (callee.as_str(), args.as_slice()) {
            (COPY | COPY_PARTS | "@copyFrom" | COPY_FROM_PARTS | "@keys" | "@toArray", _) => {
                f(&names[n.index()])
            }
            ("@tally", [_, (Arg::Val(k), _), ..]) => of(k).into_iter().for_each(f),
            _ => {}
        },
        Rhs::Prim(Op::Closure(_), vs, _) | Rhs::Make(Ctor::Closure(_), vs)
            if names[n.index()].closure_reads.is_some() =>
        {
            vs.iter().filter_map(of).for_each(f)
        }
        _ => {}
    }
}

/// [`copied`] of each row of the frame `b`, where a name's copy runs a function.
/// A frame with no such name is not walked, so it allocates nothing.
pub fn each_copied<'a>(b: &'a Body, f: &mut dyn FnMut(&'a NameInfo)) {
    if b.names.iter().any(|i| !i.copies.is_empty()) {
        rows(&b.stmts).for_each(|(s, _)| copied(s, &b.names, f));
    }
}

/// The functions the row `s` runs beside its callee: the declared releases of
/// what it releases ([`released`]) and what a copy it makes runs ([`copied`]).
pub fn runs<'a>(s: &St, names: &'a [NameInfo]) -> Vec<&'a str> {
    let mut out: Vec<&str> = released(s, names).iter().map(String::as_str).collect();
    copied(s, names, &mut |i| {
        out.extend(i.copies.iter().map(String::as_str))
    });
    out
}

/// Where the extent of each `let` of a body ends, by the list that binds it.
///
/// A name holds its value from its `let` to the last row of its list that
/// names it, itself or under it. A release names what it releases, so a name
/// that owns heap holds to its release. A name read out of a place may hold the
/// place's address, so the place's root holds as long as the name. A name
/// named outside its list ends at no row of it. A [`Memory::Placed`] block
/// reads the allocator that the row before it opened, so that row's names hold
/// through the block.
#[derive(Default)]
pub struct Extents {
    /// Each list's names with where their extents end, as a distance from the
    /// list's end, so a suffix of a list reads the same. The farthest first.
    ends: Vec<(u32, Name)>,
    /// The names of a list in `ends`, by the address the list ends at.
    of: QuickMap<*const St, std::ops::Range<usize>>,
    /// Each name's list, by the same address, and its distance in `ends`.
    end: Vec<Option<(*const St, u32)>>,
}

/// What the rows of a list say of names that rows outside it name too: how
/// often each is named, and each `(n, x)` where `n` may hold the address of
/// what `x` holds, in row order.
#[derive(Default)]
struct Outside {
    names: Vec<(Name, u32)>,
    held: Vec<(Name, Name)>,
}

impl Extents {
    /// The extents of the lists of `ss`, a body's rows, where `occurs` is its
    /// [`Body::occurrences`].
    pub fn of(ss: &[St], occurs: &[u32]) -> Extents {
        let mut out = Extents {
            end: vec![None; occurs.len()],
            ..Default::default()
        };
        out.list(ss, occurs, &mut vec![(0, 0); occurs.len()]);
        out
    }

    /// The names whose extent ends at row `i` of `ss`.
    pub fn at(&self, ss: &[St], i: usize) -> impl Iterator<Item = Name> + '_ {
        let (ends, back) = (self.list_of(ss), (ss.len() - i) as u32);
        let from = ends.partition_point(|&(e, _)| e > back);
        (ends[from..].iter().take_while(move |&&(e, _)| e == back)).map(|&(_, n)| n)
    }

    /// The row of `ss` where the extent of `n`, which a `let` of it binds, ends.
    pub fn end(&self, ss: &[St], n: Name) -> Option<usize> {
        let (of, back) = self.end[n.index()]?;
        (of == ss.as_ptr_range().end).then(|| ss.len() - back as usize)
    }

    fn list_of(&self, ss: &[St]) -> &[(u32, Name)] {
        let at = self
            .of
            .get(&ss.as_ptr_range().end)
            .filter(|_| !ss.is_empty());
        at.map_or(&[], |r| &self.ends[r.clone()])
    }

    /// Notes the lists under `ss`, then `ss`. What a list alone names is told
    /// to no list around it, so a deep nest is not read again at each depth.
    /// `seen` is the last row and the count of each name, all 0 between calls.
    fn list(&mut self, ss: &[St], occurs: &[u32], seen: &mut [(u32, u32)]) -> Outside {
        // No row of `ss`.
        const NONE: u32 = u32::MAX;
        let mut out = Outside::default();
        // The rows that hold lists, with what those say.
        let mut under: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
        let mut held: Vec<(Name, Name)> = Vec::new();
        let mut inner: Vec<(usize, Outside)> = Vec::new();
        for (i, s) in ss.iter().enumerate() {
            vyrn_frontend::prof::visit();
            inner.extend(s.lists().map(|l| (i, self.list(l, occurs, seen))));
        }
        let mut inner = inner.into_iter().peekable();
        for (i, s) in ss.iter().enumerate() {
            let placed =
                |s: &St| matches!(s, St::Block { memory, .. } if *memory == Memory::Placed);
            let to = (i + usize::from(ss.get(i + 1).is_some_and(placed))) as u32;
            let mut name = |n: Name, k: u32| {
                let e = &mut seen[n.index()];
                if e.1 == 0 {
                    out.names.push((n, 0));
                }
                *e = (to, e.1 + k);
            };
            s.operands(&mut |v, _| {
                if let Val::Name(n) = v {
                    name(*n, 1);
                }
            });
            let from = held.len();
            held.extend(holds(s));
            while let Some((_, o)) = inner.next_if(|(j, _)| *j == i) {
                o.names.iter().for_each(|&(n, k)| name(n, k));
                held.extend(o.held);
            }
            if held.len() > from {
                under.push((i, from..held.len()));
            }
        }
        let whole = |seen: &[(u32, u32)], n: Name| {
            let (to, k) = seen[n.index()];
            (k == occurs[n.index()] && to != NONE).then_some(to)
        };
        // A join may hold the address of the place its branch read, so what the
        // place lies in holds as long as the join. One named outside `ss` holds
        // no address of a place in it.
        for (i, at) in under.iter().rev() {
            let bound = matches!(&ss[*i], St::Let(..));
            if !bound && !matches!(&ss[*i], St::If { .. } | St::Switch { .. }) {
                continue;
            }
            for &(n, x) in held[at.clone()].iter().rev() {
                match whole(seen, n) {
                    Some(to) => seen[x.index()].0 = seen[x.index()].0.max(to),
                    None if bound => seen[x.index()].0 = NONE,
                    None => {}
                }
            }
        }
        let from = self.ends.len();
        for s in ss {
            if let St::Let(n, _) = s {
                if let Some(to) = whole(seen, *n) {
                    let back = ss.len() as u32 - to;
                    self.ends.push((back, *n));
                    self.end[n.index()] = Some((ss.as_ptr_range().end, back));
                }
            }
        }
        if self.ends.len() > from {
            self.ends[from..].sort_by_key(|(back, _)| std::cmp::Reverse(*back));
            self.of.insert(ss.as_ptr_range().end, from..self.ends.len());
        }
        out.held = outside(&held, |n| seen[n.index()].1 != occurs[n.index()]);
        out.names.retain_mut(|(n, k)| {
            *k = seen[n.index()].1;
            seen[n.index()] = (0, 0);
            *k != occurs[n.index()]
        });
        out
    }
}

/// The name the row `s` itself gives an address to, with the name that holds
/// what lies there.
fn holds(s: &St) -> Option<(Name, Name)> {
    match s {
        St::Store {
            place: Place::Name(n),
            value: Val::Name(x),
            ..
        } => Some((*n, *x)),
        St::Let(n, Rhs::Read(p)) => match root_name(p) {
            Some(Val::Name(r)) => Some((*n, r)),
            _ => None,
        },
        _ => None,
    }
}

/// The pairs of `held` between names that are `out` of their list, one that
/// goes through names inside it counting as one.
fn outside(held: &[(Name, Name)], out: impl Fn(Name) -> bool) -> Vec<(Name, Name)> {
    let mut through: QuickMap<Name, Vec<Name>> = QuickMap::default();
    let mut pairs = Vec::new();
    for &(n, x) in held.iter().rev() {
        let by = match out(n) {
            true => vec![n],
            false => through.get(&n).cloned().unwrap_or_default(),
        };
        match out(x) {
            true => pairs.extend(by.into_iter().map(|n| (n, x))),
            false => {
                let to = through.entry(x).or_default();
                to.extend(by);
                to.sort_unstable();
                to.dedup();
            }
        }
    }
    pairs.reverse();
    let mut met = QuickSet::default();
    pairs.retain(|p| met.insert(*p));
    pairs
}

/// The parameter every `return` of `body` yields: the parameter itself or a
/// name a `let` bound to it, where no row stores a whole value into any of
/// those names. `None` when a `return` yields anything else, so a body with
/// another result keeps its own. The emitter passes a `consume` parameter
/// this names in the caller's storage (`docs/memory.md`).
pub fn returned_param(body: &Body) -> Option<Name> {
    let from: QuickMap<Name, Name> = rows(&body.stmts)
        .filter_map(|(r, _)| match r {
            St::Let(n, Rhs::Val(Val::Name(x))) => Some((*n, *x)),
            _ => None,
        })
        .collect();
    // Each step goes from a `let` to a name bound before it, so a chain has at
    // most `from.len()` steps.
    let root = |mut n: Name| {
        for _ in 0..=from.len() {
            match from.get(&n) {
                Some(&x) => n = x,
                None => return n,
            }
        }
        n
    };
    let mut back = None;
    for (r, _) in rows(&body.stmts) {
        match r {
            St::Return {
                value: Some(Val::Name(n)),
                is_try: false,
                ..
            } if back.is_none_or(|p| p == root(*n)) => back = Some(root(*n)),
            St::Return { .. } => return None,
            _ => {}
        }
    }
    let back = back.filter(|p| body.params.contains(p))?;
    let stored = rows(&body.stmts)
        .any(|(r, _)| matches!(r, St::Store { place: Place::Name(n), .. } if root(*n) == back));
    (!stored).then_some(back)
}

/// The headers a read in `ss` walks: an element read, or a length read,
/// straight off a name, module state, or a chain of fields of one. With
/// `rebase`, each such read of the first reads the name instead. A store and
/// a take keep their place, so a store into an element writes the container
/// and not its header.
fn header_reads(ss: &mut [St], rebase: Option<(&Place, Name)>, out: &mut Vec<Place>) {
    fn place(p: &mut Place, rebase: Option<(&Place, Name)>, out: &mut Vec<Place>) {
        let header = match p {
            Place::Elem(b, _) => Some(b),
            Place::Field(b, f) if prelude::is_length(f) => Some(b),
            _ => None,
        };
        if let Some(b) = header.filter(|b| fixed(b)) {
            match rebase {
                Some((from, to)) if **b == *from => **b = Place::Name(to),
                Some(_) => {}
                None if out.contains(b) => {}
                None => out.push((**b).clone()),
            }
            return;
        }
        match p {
            Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => place(b, rebase, out),
            Place::Name(_) | Place::Global(_) => {}
        }
    }
    each_row_mut(ss, &mut |s| {
        if let St::Let(_, Rhs::Read(p))
        | St::Do {
            rhs: Rhs::Read(p), ..
        } = s
        {
            place(p, rebase, out);
        }
    });
}

/// The tests of a loop that every turn answers alike ([`Builder::hoist_tests`]).
#[derive(Default)]
struct Tests {
    /// A header the loop rebinds, by the one it is a borrow of.
    headers: QuickMap<Name, Name>,
    /// The held header each length is read of, not moved until a test needs it.
    lengths: QuickMap<Name, Name>,
    /// The names whose rows move, and the joins of the `if`s that do.
    held: QuickSet<Name>,
    /// A test that an earlier one answers, by that one's name.
    same: QuickMap<Name, Name>,
    /// How many rows of the loop store into each name, counted at the first pick.
    stores: Option<QuickMap<Name, usize>>,
    /// The rows to put before the loop, in order.
    moved: Vec<St>,
}

impl Tests {
    /// Reads the row `s` of the loop `of`.
    fn row(&mut self, s: &St, of: &[St], header: &dyn Fn(Name) -> bool) {
        match s {
            St::Let(h, Rhs::Read(Place::Name(held))) => {
                if let Some(held) = self.header(*held, header) {
                    self.headers.insert(*h, held);
                }
            }
            St::Let(n, Rhs::Read(Place::Field(b, f))) if f == prelude::LENGTH => {
                if let (Place::Name(h), false) = (&**b, self.held.contains(n)) {
                    if let Some(h) = self.header(*h, header) {
                        self.lengths.insert(*n, h);
                    }
                }
            }
            St::Let(n, Rhs::Prim(op, vs, ty)) if compares(op) => {
                let named = vs.iter().any(|v| matches!(v, Val::Name(_)));
                if !named || !vs.iter().all(|v| self.knows(v)) {
                    return;
                }
                let vs: Vec<Val> = vs.iter().map(|v| self.hold(v)).collect();
                let twin = self.moved.iter().find_map(|m| match m {
                    St::Let(t, Rhs::Prim(o, ws, _)) if o == op && *ws == vs => Some(*t),
                    _ => None,
                });
                self.held.insert(*n);
                match twin {
                    Some(t) => {
                        self.same.insert(*n, t);
                    }
                    None => (self.moved).push(St::Let(*n, Rhs::Prim(op.clone(), vs, ty.clone()))),
                }
            }
            St::Let(n, Rhs::Val(Val::Name(j))) if self.held.contains(j) => {
                let of = self.same.get(j).copied().unwrap_or(*j);
                self.held.insert(*n);
                self.same.insert(*n, of);
            }
            St::If {
                cond: cond @ Val::Name(c),
                then,
                els,
                site,
            } if self.held.contains(c) => {
                let (Some((j, a)), Some((k, z))) =
                    (self.picks(then, of, header), self.picks(els, of, header))
                else {
                    return;
                };
                let stores = self.stores.get_or_insert_with(|| {
                    let mut n = QuickMap::default();
                    for (s, _) in of.iter().flat_map(St::rows) {
                        if let St::Store {
                            place: Place::Name(j),
                            ..
                        } = s
                        {
                            *n.entry(*j).or_default() += 1;
                        }
                    }
                    n
                });
                if j != k || stores.get(&j) != Some(&2) {
                    return;
                }
                let cond = self.hold(cond);
                let mut side = |l: &[St], v: &Val| {
                    let mut store = l.last().cloned();
                    if let Some(St::Store { value, .. }) = &mut store {
                        *value = self.hold(v);
                    }
                    store.into_iter().collect()
                };
                let (then, els) = (side(then, &a), side(els, &z));
                self.held.insert(j);
                self.moved.push(St::If {
                    cond,
                    then,
                    els,
                    site: *site,
                });
            }
            _ => {}
        }
    }

    /// The join `l` fills and the value it stores there, where the value is a length or
    /// a test and `l` does nothing else.
    fn picks(&mut self, l: &[St], of: &[St], header: &dyn Fn(Name) -> bool) -> Option<(Name, Val)> {
        let (last, reads) = l.split_last()?;
        for s in reads {
            self.row(s, of, header);
            match s {
                St::Let(n, _) if self.knows(&Val::Name(*n)) => {}
                _ => return None,
            }
        }
        match last {
            St::Store {
                place: Place::Name(j),
                value: value @ Val::Name(_),
                releases: false,
                ..
            } if self.knows(value) => Some((*j, value.clone())),
            _ => None,
        }
    }

    fn header(&self, h: Name, header: &dyn Fn(Name) -> bool) -> Option<Name> {
        (self.headers.get(&h).copied()).or_else(|| header(h).then_some(h))
    }

    fn knows(&self, v: &Val) -> bool {
        match v {
            Val::Lit(_) => true,
            Val::Name(n) => self.held.contains(n) || self.lengths.contains_key(n),
        }
    }

    /// `v` as the rows before the loop name it, with the length it reads moved there.
    fn hold(&mut self, v: &Val) -> Val {
        let Val::Name(n) = v else { return v.clone() };
        if let Some(t) = self.same.get(n) {
            return Val::Name(*t);
        }
        if let Some(h) = self.lengths.remove(n) {
            let of = Place::Field(Box::new(Place::Name(h)), prelude::LENGTH.to_string());
            let rhs = Rhs::Read(of);
            let twin = self.moved.iter().find_map(|m| match (m, &rhs) {
                (St::Let(t, Rhs::Read(p)), Rhs::Read(q)) if p == q => Some(*t),
                _ => None,
            });
            self.held.insert(*n);
            if let Some(t) = twin {
                self.same.insert(*n, t);
                return Val::Name(t);
            }
            self.moved.push(St::Let(*n, rhs));
        }
        v.clone()
    }

    fn takes(&self, s: &St) -> bool {
        match s {
            St::Let(n, _) => self.held.contains(n),
            St::If { then, .. } => matches!(
                then.last(),
                Some(St::Store { place: Place::Name(j), .. }) if self.held.contains(j)
            ),
            _ => false,
        }
    }
}

/// Whether `op` compares its operands, which never traps.
fn compares(op: &Op) -> bool {
    use BinOp::{Eq, Gt, GtEq, Lt, LtEq, NotEq};
    matches!(op, Op::Bin(Eq | NotEq | Lt | LtEq | Gt | GtEq))
}

/// Takes the rows `f` answers out of `l` and the lists under it.
fn take_rows(l: &mut Vec<St>, f: &mut dyn FnMut(&St) -> bool) {
    l.retain(|s| !f(s));
    for s in l {
        s.lists_mut().for_each(|l| take_rows(l, f));
    }
}

/// Whether `p` is a name, module state, or a chain of fields of one: a place
/// no element index moves.
fn fixed(p: &Place) -> bool {
    match p {
        Place::Name(_) | Place::Global(_) => true,
        Place::Field(b, _) => fixed(b),
        Place::Elem(..) | Place::Key(..) => false,
    }
}

/// Whether `b` hoisted the header of a container of module state, read off the state or
/// off a borrow of it.
fn walks_state(b: &Body) -> bool {
    if !(b.names.iter()).any(|i| i.walked == Some(Walk::While)) {
        return false;
    }
    let mut lent: Vec<Name> = Vec::new();
    rows(&b.stmts).any(|(s, _)| {
        let St::Let(n, Rhs::Read(p)) = s else {
            return false;
        };
        let state = match root_name(p) {
            None => true,
            Some(Val::Name(r)) => lent.contains(&r),
            Some(Val::Lit(_)) => false,
        };
        if state {
            lent.push(*n);
        }
        state && b.names[n.index()].walked == Some(Walk::While)
    })
}

/// Whether a row of `l`, at any depth, binds `n`.
fn binds(l: &[St], n: Name) -> bool {
    (l.iter().flat_map(St::rows)).any(|(r, _)| match r {
        St::Let(m, _) => *m == n,
        St::Switch { arms, .. } => arms.iter().any(|a| a.binds.contains(&n)),
        _ => false,
    })
}

/// Every name `s` binds, at any depth: a `let` and a switch arm's binders.
pub fn names_bound(s: &St, out: &mut Vec<Name>) {
    for (r, _) in s.rows() {
        match r {
            St::Let(n, _) => out.push(*n),
            St::Switch { arms, .. } => arms.iter().for_each(|a| out.extend(&a.binds)),
            _ => {}
        }
    }
}

/// Every name a statement of `b` stores into whole (`x = v`), in nested
/// blocks and statement-position `match` arms too. A rebuild's write-back
/// (`xs.push(v)`, `xs = push(xs, v)`) is no such store: it hands the receiver
/// back, and the kernel refuses it on a borrow.
fn rebound(b: &Block, out: &mut vyrn_frontend::hash::QuickSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Assign {
                value: Expr::Call { name: f, args, .. },
                name,
                ..
            } if vyrn_frontend::prelude::rebuilds(f)
                && matches!(args.first(), Some(Expr::Var { name: r, .. }) if r == name) => {}
            Stmt::Assign { name, .. } => {
                out.insert(name.clone());
            }
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                rebound(then_block, out);
                if let Some(e) = else_block {
                    rebound(e, out);
                }
            }
            Stmt::While { body, .. } | Stmt::ForIn { body, .. } | Stmt::Region { body, .. } => {
                rebound(body, out)
            }
            Stmt::Expr(Expr::Match { arms, .. }, _) => {
                for a in arms {
                    if let ArmBody::Block(b) = &a.body {
                        rebound(b, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The kernel spells a hole `.f.g`; every table spells it `f.g`, relative to
/// the binding.
fn plan_holes(holes: &[String]) -> Vec<String> {
    holes
        .iter()
        .map(|h| h.trim_start_matches('.').to_string())
        .collect()
}

/// Adds `row` to the releases of a join where it has none of the same binding,
/// sub-place and edge, and says whether it did.
fn owe_edge(rows: &mut Vec<EdgeRow>, row: EdgeRow) -> bool {
    let same = |r: &EdgeRow| {
        (&r.name, &r.path, r.hides, r.edge) == (&row.name, &row.path, row.hides, row.edge)
    };
    if rows.iter().any(same) {
        return false;
    }
    rows.push(row);
    true
}

/// Folds one frame's statements into the side table. Called after the placer
/// has added every row, so this is the core the emitters run.
fn fold_facts(body: &Body, proto: &Owned, out: &mut Facts) {
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Store {
                releases,
                site: Site::Node(at),
                old,
                ..
            } => {
                out.stores.insert(*at, *releases);
                if matches!(old, Old::Transferred | Old::Nothing) {
                    out.stood_down.insert(*at);
                }
            }
            St::Drop(_, _, line, _) if *line > 0 => {}
            St::Drop(n, at, _, holes) => match at {
                Site::Node(at) => {
                    if body.names[n.index()].for_consume {
                        out.loop_gives_back.insert(*at);
                    } else {
                        out.discarded.insert(*at);
                    }
                }
                Site::Edge(join, edge) => {
                    let info = &body.names[n.index()];
                    let row = EdgeRow {
                        name: info.source.clone(),
                        path: Vec::new(),
                        hides: info.hides,
                        edge: *edge,
                        holes: plan_holes(body.drop_holes(*n, holes)),
                    };
                    let rows = out.edges.entry(*join).or_default();
                    // One row per name and edge: a generic instantiated twice
                    // folds the same join twice when the two share a node.
                    owe_edge(rows, row);
                }
                Site::None => {}
            },
            St::Switch {
                arms,
                consuming: took,
                owns,
                ..
            } => {
                if let Some(a) = arms.first() {
                    out.consuming.insert(a.site, *took);
                    if *owns {
                        out.owns_scrutinee.insert(a.site);
                    }
                }
                for a in arms {
                    if let Some(frees) = &a.frees {
                        let rows: Vec<(String, Vec<String>, Option<DropKind>)> = frees
                            .iter()
                            .map(|b| {
                                let info = &body.names[b.index()];
                                (
                                    info.source.clone(),
                                    plan_holes(&info.holes),
                                    proto.release_kind(&info.ty),
                                )
                            })
                            .collect();
                        // An entry even when empty: "owes none" differs from
                        // "not stated".
                        out.arms.entry((a.site, a.index)).or_default().extend(rows);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The declared type of the module-state name `g`, or the checker's type for
/// its initializer.
fn global_ty(program: &Program, own: &Ownership, g: &str) -> Option<Type> {
    let d = program.globals.iter().find(|d| d.name == g)?;
    d.ty.clone().or_else(|| node_ty(own, d.init.id()).cloned())
}

pub(crate) fn decides() -> bool {
    *crate::check::mode() != crate::check::Mode::Keep
}

/// `body` with its check rows, every one kept.
fn stated(program: &Program, own: &Ownership, body: &Body) -> Body {
    let global = |g: &str| global_ty(program, own, g);
    let mut out = body.clone();
    crate::check::state(
        &mut out,
        &crate::check::Types {
            decls: own.proto.types(),
            global: &global,
            fns: &program.functions,
            orders: &program.orders,
        },
    );
    out
}

/// The declared function each call of an atom of `implied` names
/// ([`Body::implied_fns`]).
fn implied_fns(
    program: &Program,
    implied: &[vyrn_frontend::core::check::Implied],
    needs: &[vyrn_frontend::core::check::Stated],
) -> Vec<(String, FnId, Vec<String>)> {
    use vyrn_frontend::core::check::Head;
    let mut out: Vec<(String, FnId, Vec<String>)> = Vec::new();
    let stated = implied.iter().flat_map(|i| i.when.iter().chain(&i.then));
    for s in stated.chain(needs) {
        let Head::Call(name, _) = &s.atom.head else {
            continue;
        };
        if out.iter().any(|(n, ..)| n == name) {
            continue;
        }
        if let Some(i) = program.functions.iter().position(|f| f.name == *name) {
            let params = program.functions[i]
                .type_params
                .iter()
                .map(|p| p.name.clone());
            out.push((name.clone(), FnId::nth(i), params.collect()));
        }
    }
    out
}

/// The laws `body` calls ([`vyrn_frontend::core::Law`]).
fn laws(
    program: &Program,
    decls: &QuickMap<String, TypeDecl>,
    body: &Body,
) -> Vec<vyrn_frontend::core::Law> {
    let mut out: Vec<vyrn_frontend::core::Law> = Vec::new();
    for (s, _) in rows(&body.stmts) {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            continue;
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            ..
        } = rhs
        else {
            continue;
        };
        if out.iter().any(|l| l.id == *g) {
            continue;
        }
        let Some(f) = program.functions.get(g.index()) else {
            continue;
        };
        let Some(step) = law_step(f) else { continue };
        let implied = vyrn_frontend::core::check::implications(f, decls, &program.orders);
        let implied = implied.unwrap_or_default();
        if implied.is_empty() {
            continue;
        }
        let params = f.type_params.iter().map(|p| p.name.clone()).collect();
        out.push(vyrn_frontend::core::Law {
            id: *g,
            step,
            implied,
            params,
        });
    }
    out
}

/// The step of `f`'s body where it has a `proof` and its body is one push
/// onto, or one pop of, a `modify` array parameter.
pub(crate) fn law_step(f: &vyrn_frontend::ast::Function) -> Option<vyrn_frontend::core::Step> {
    use vyrn_frontend::ast::{Expr, Stmt};
    use vyrn_frontend::core::Step;
    if f.proof.is_empty() || f.ret_clause.is_none() {
        return None;
    }
    let param = |e: &Expr| match e {
        Expr::Var { name, .. } => f.params.iter().position(|p| p.name == *name),
        _ => None,
    };
    let modify = |a: usize| f.params[a].capability == Capability::Modify;
    match &f.body.written()?.stmts[..] {
        // `xs.push(v)` is `xs = @push(xs, v)`.
        [Stmt::Assign {
            name: to,
            value: Expr::Call { name, args, .. },
            ..
        }] if name == "@push" => {
            let [x, v] = &args[..] else { return None };
            let a = param(x).filter(|a| modify(*a) && f.params[*a].name == *to)?;
            Some(Step::Push(a, param(v)?))
        }
        [Stmt::Expr(Expr::Call { name, args, .. }, _)] if name == "@pop" => {
            let [x] = &args[..] else { return None };
            Some(Step::Pop(param(x).filter(|a| modify(*a))?))
        }
        [] if f.params.iter().all(|p| p.capability == Capability::Read) => Some(Step::Hold),
        _ => None,
    }
}

/// The opaque atoms each declared function `body` calls requires of its
/// parameters, where it requires one ([`Body::requires`]).
fn requires(
    program: &Program,
    decls: &QuickMap<String, TypeDecl>,
    body: &Body,
) -> Vec<(FnId, Vec<vyrn_frontend::core::check::Stated>)> {
    let mut out: Vec<(FnId, Vec<_>)> = Vec::new();
    for (s, _) in rows(&body.stmts) {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            continue;
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            ..
        } = rhs
        else {
            continue;
        };
        if out.iter().any(|(h, _)| h == g) || body.laws.iter().any(|l| l.id == *g) {
            continue;
        }
        let Some(f) = program.functions.get(g.index()) else {
            continue;
        };
        let opaque = vyrn_frontend::core::check::opaques(f, decls, &program.orders);
        let facts = vyrn_frontend::core::check::requirements(f, decls, &program.orders);
        let facts = (facts.unwrap_or_default().into_iter()).map(|r| r.fact.stated(r.param));
        let need: Vec<_> = (opaque.unwrap_or_default().into_iter())
            .filter_map(|(k, s)| k.map(|_| s))
            .chain(facts)
            .collect();
        if !need.is_empty() {
            out.push((*g, need));
        }
    }
    out
}

/// The type parameters and the parameters' types of the generic function
/// linked as `name`.
fn signature(program: &Program, name: &str) -> Option<(Vec<String>, Vec<Type>)> {
    let f = program.functions.iter().find(|f| f.name == name)?;
    if f.type_params.is_empty() {
        return None;
    }
    let tys = f.params.iter().map(|p| p.ty.clone()).collect();
    Some((
        f.type_params.iter().map(|t| t.name.to_string()).collect(),
        tys,
    ))
}

/// Gives each call of a function to `Prop` in `atoms` that writes no type
/// arguments the ones its arrays give: `ty` answers the type of a name.
fn solve_atoms<'a>(
    program: &Program,
    atoms: impl Iterator<Item = &'a mut vyrn_frontend::core::check::Stated>,
    ty: &dyn Fn(Name) -> Option<Type>,
) {
    use vyrn_frontend::core::check::{Head, Term};
    for st in atoms {
        let Head::Call(name, ts) = &mut st.atom.head else {
            continue;
        };
        let f = program.functions.iter().find(|f| f.name == *name);
        let Some(f) = f.filter(|f| ts.is_empty() && f.ret == Type::PROP) else {
            continue;
        };
        let mut sub = QuickMap::default();
        for (p, a) in f.params.iter().zip(&st.atom.args) {
            let Term::Side(s) = a else { continue };
            let of = s
                .alone()
                .filter(|o| o.part.is_none())
                .and_then(|o| match o.of {
                    Val::Name(n) => ty(n),
                    Val::Lit(_) => None,
                });
            // An array reads as the list of its elements.
            let elem = of.as_ref().and_then(Type::array_of);
            if let (Some(t), Type::App(_, xs)) = (elem, &p.ty) {
                if let [vyrn_frontend::ast::Arg::Type(x)] = &xs[..] {
                    vyrn_frontend::types::solve_param(x, t, &mut sub);
                }
            }
        }
        let solved = f.type_params.iter().map(|p| sub.get(&*p.name).cloned());
        if let Some(solved) = solved.collect::<Option<Vec<_>>>() {
            *ts = solved;
        }
    }
}

/// The bounded quantifiers of `f`'s result clause, each call at its type
/// arguments.
fn quantified(
    program: &Program,
    decls: &QuickMap<String, TypeDecl>,
    f: &vyrn_frontend::ast::Function,
) -> Vec<vyrn_frontend::core::check::Bounded> {
    let mut post = vyrn_frontend::core::check::Ensures::bounded(f, decls, &program.orders);
    let ty = |n: Name| match n.index().checked_sub(1) {
        None => Some(f.ret.clone()),
        Some(k) => Some(f.params.get(k)?.ty.clone()),
    };
    let callee = |n: &str| signature(program, n);
    post.iter_mut().for_each(|q| q.solve(&callee, &ty));
    post
}

/// The bounded quantifiers of the result clause of each declared function
/// `body` calls, or an implication of its result clause names, that states
/// one ([`Body::called`]).
fn called_posts(
    program: &Program,
    decls: &QuickMap<String, TypeDecl>,
    body: &Body,
) -> Vec<(FnId, Vec<vyrn_frontend::core::check::Bounded>)> {
    let mut out: Vec<(FnId, Vec<_>)> = Vec::new();
    for (s, _) in rows(&body.stmts) {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            continue;
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            ..
        } = rhs
        else {
            continue;
        };
        if out.iter().any(|(h, _)| h == g) {
            continue;
        }
        let Some(f) = program.functions.get(g.index()) else {
            continue;
        };
        let required = body.requires.iter().any(|(h, _)| h == g);
        if f.ret_clause.is_none() && !required {
            continue;
        }
        let post = match f.ret_clause {
            Some(_) => quantified(program, decls, f),
            None => Vec::new(),
        };
        if !post.is_empty() || required {
            out.push((*g, post));
        }
    }
    for (_, g, _) in &body.implied_fns {
        let Some(f) = program.functions.get(g.index()) else {
            continue;
        };
        if out.iter().any(|(h, _)| h == g) {
            continue;
        }
        // A function to `Prop` runs nowhere and states no clause: its value
        // is what its theorems show.
        if f.ret == Type::PROP {
            out.push((*g, Vec::new()));
        }
        if f.ret_clause.is_none() {
            continue;
        }
        let post = quantified(program, decls, f);
        if !post.is_empty() {
            out.push((*g, post));
        }
    }
    out
}

/// The result clause of each declared function `body` calls, at each call's
/// type arguments ([`Body::ensured`]).
fn ensured(
    program: &Program,
    decls: &QuickMap<String, TypeDecl>,
    body: &Body,
) -> Vec<vyrn_frontend::core::Ensured> {
    let mut out: Vec<vyrn_frontend::core::Ensured> = Vec::new();
    for (s, _) in rows(&body.stmts) {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            continue;
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            solved,
            ..
        } = rhs
        else {
            continue;
        };
        if out.iter().any(|e| e.id == *g && e.solved == *solved) {
            continue;
        }
        let Some(f) = (program.functions.get(g.index())).filter(|f| f.ret_clause.is_some()) else {
            continue;
        };
        let arg = |tp: &str| solved.iter().find_map(|(n, b)| (n == tp).then_some(b));
        if vyrn_frontend::proved::unmet(program, f, &arg).is_some() {
            continue;
        }
        if let Ok(Some(clause)) = Ensures::of(f, decls, &program.orders, &f.name) {
            out.push(vyrn_frontend::core::Ensured {
                id: *g,
                solved: solved.clone(),
                clause,
            });
        }
    }
    out
}

/// The result clauses of the declared functions the frames of `body` call,
/// which a demanded walk reads ([`crate::elide::Summaries::declared`]).
fn declared(program: &Program, own: &Ownership, body: &Body) -> crate::elide::Summaries {
    let decls = own.proto.types();
    let each = body
        .frames()
        .into_iter()
        .flat_map(|f| ensured(program, decls, f));
    crate::elide::Summaries::declared(each.map(|mut e| {
        e.clause.instance(&e.solved.iter().cloned().collect());
        e
    }))
}

/// Every frame's answers of `tops`, added to the table in frame order, each
/// frame numbered first ([`Fns::number`]). A frame id folded once keeps its
/// stated body for the emitters; one folded twice, here or by an earlier
/// call, keeps none. The stated bodies are made on every thread.
fn fold_frames(
    program: &Program,
    tops: &mut [Body],
    own: &Ownership,
    out: &mut Facts,
    fns: &mut Fns,
    bodies: &mut QuickMap<FnId, Option<Stated>>,
) {
    let ids: Vec<Vec<FnId>> = tops.iter_mut().map(|top| fns.number(top)).collect();
    let frames: Vec<(&Body, FnId)> = (tops.iter().zip(ids))
        .flat_map(|(top, ids)| top.frames().into_iter().zip(ids))
        .collect();
    let mut folds: QuickMap<FnId, usize> = QuickMap::default();
    for (_, id) in &frames {
        *folds.entry(*id).or_default() += 1;
    }
    let once = |id: &FnId| folds.get(id) == Some(&1) && !bodies.contains_key(id);
    let made = vyrn_frontend::par::in_parallel(
        &frames,
        |(body, id)| once(id).then(|| rows(&body.stmts).count()).unwrap_or(0),
        || (),
        |(), (body, id)| once(id).then(|| stated(program, own, body)),
    );
    for ((body, id), made) in frames.into_iter().zip(made) {
        // Filled at the same site as the fold, so a body the fold does not
        // see is one no emitter may walk either.
        let kept = made.map(|body| {
            let written = body.id.and_then(|g| program.functions.get(g.index()));
            let cases = written
                .filter(|f| !f.proof.is_empty() || body.bounded)
                .map(|f| f.proof.clone());
            Stated {
                body,
                decided: Default::default(),
                emitted: Default::default(),
                traps: Default::default(),
                cases,
                covered: Default::default(),
            }
        });
        bodies.insert(id, kept);
        fold_frame(body, own, out);
    }
}

fn fold_frame(body: &Body, own: &Ownership, out: &mut Facts) {
    let proto = &own.proto;
    fold_facts(body, proto, out);
    out.loop_buffer_only
        .extend(body.loop_buffers.iter().copied());
    let released: vyrn_frontend::hash::QuickSet<Name> = (rows(&body.stmts))
        .filter_map(|(s, _)| match s {
            St::Drop(n, ..) => Some(*n),
            _ => None,
        })
        .collect();
    for (i, info) in body.names.iter().enumerate() {
        if !released.contains(&Name(i as u32)) {
            continue;
        }
        if let Some(node) = info.receiver {
            out.receivers.insert(node, plan_holes(&info.holes));
            if info.receiver_malloc {
                out.receiver_malloc.insert(node);
            }
        }
    }
    for info in body.names.iter() {
        // Whether or not this pass releases the temporary: a `lazy` field read
        // binds a borrow, and the caller still frees the value.
        if let Some(node) = info.arg_drop {
            out.arg_drops.insert(node);
        }
    }
}

/// Whether the kernel's hard refusals fail the command: true unless
/// `VYRN_NO_KERNEL=1`. The knob is for bisecting where a refusal came from;
/// nothing is built under it.
pub fn refuses() -> bool {
    !std::env::var("VYRN_NO_KERNEL").is_ok_and(|v| v == "1")
}

/// Whether `b` or a lambda in it states a proof row: a loop's clause, a
/// promise over another name than its binding ([`Raises::Depends`]), the
/// rule of a record type `proved` answers for ([`Raises::Fields`]), or a
/// result clause over the payload of the result ([`Raises::Payload`]). It
/// allocates nothing: it runs for every body the typed judgment judges.
fn proves(b: &Body, proved: &dyn Fn(&Type) -> bool) -> bool {
    let any = |ss: &[St]| {
        fn any(ss: &[St], b: &Body, proved: &dyn Fn(&Type) -> bool) -> bool {
            (ss.iter()).any(|s| {
                let ruled = match s {
                    St::Let(_, rhs) | St::Do { rhs, .. } => rhs.checks_rule(&b.names),
                    _ => None,
                };
                matches!(
                    s,
                    St::Loop {
                        invariant: Some(_),
                        ..
                    } | St::Loop { lanes: Some(_), .. }
                ) || ruled.is_some_and(|r| proved(&b.names[r.index()].ty))
                    || s.lists().any(|l| any(l, b, proved))
            })
        }
        any(ss, b, proved)
    };
    let other = |(n, p): &(Name, Promise)| p.reaches(*n);
    let payload = (b.ensures.as_ref()).is_some_and(|e| e.states_payload());
    any(&b.stmts)
        || payload
        || b.rechecked().any(other)
        || b.lambdas.iter().any(|l| proves(l, proved))
}

/// Judges one built body with the typed judgment and answers whether it
/// refused. The judgment memo serves only the kernel's refusals, so a refused
/// body is built and judged again next time. `as_written` is false for an
/// instance of a generic function, whose types are the instance's.
/// `top`'s name as its module writes it: a generic declaration's body is
/// named with its type parameters, which follow the written name.
fn spoken_fn(top: &Body) -> String {
    match top.name.find('<') {
        Some(i) => format!("{}{}", top.spelled(&top.name[..i]), &top.name[i..]),
        None => top.spelled(&top.name).to_string(),
    }
}

/// The keys of the modules outside the root's: each a module imports by a
/// `std/` path, and each type's home, which no import names.
pub(crate) fn std_modules(program: &Program) -> impl Iterator<Item = &str> {
    (program.spellings.paths.iter())
        .filter(|(_, p)| p.starts_with("std/"))
        .map(|((_, to), _)| to.as_str())
        .chain(program.homes.values().map(String::as_str))
}

/// [`std_modules`], for a reader that asks for many.
pub(crate) fn std_keys(program: &Program) -> QuickSet<&str> {
    std_modules(program).collect()
}

fn typed(
    program: &Program,
    own: &Ownership,
    r: &mut Refused<'_>,
    top: &Body,
    file: &Option<vyrn_frontend::ast::Name>,
    as_written: bool,
    decl: Option<&vyrn_frontend::ast::Function>,
) -> bool {
    let global_mutable = |g: &str| program.globals.iter().any(|d| d.name == g && d.mutable);
    let global_ty = |g: &str| global_ty(program, own, g);
    let projected = |t: &Type| program.impls.place(t, "atSet", own.proto.types()).is_some();
    let ruled_within = |t: &Type, path: &[&Place]| ruled_within(&own.proto, t, path);
    let grouped = |t: &Type, path: &[&Place]| grouped(&own.proto, t, path);
    let refined = |t: &Type| {
        let decls = own.proto.types();
        let Type::Named(n) = t else { return None };
        (decls.get(n.as_str())?.predicate.is_some()
            && vyrn_frontend::types::record_fields(t, decls).is_none())
        .then(|| n.to_string())
    };
    let rules = crate::typed::StoreRules {
        global_mutable: &global_mutable,
        global_ty: &global_ty,
        projected: &projected,
        ruled_within: &ruled_within,
        grouped: &grouped,
        refined: &refined,
    };
    let (out, seen) = (&mut r.typed, &mut r.seen);
    let mut found = crate::typed::stores(top, &rules, seen);
    found.extend(crate::typed::loops(top, seen));
    found.extend(crate::lanes::refused(top));
    found.extend(crate::attempts::refused(top));
    found.extend(crate::typed::copies(top, &own.proto));
    found.extend(crate::typed::logic_values(top, &|t| r.logic.of(t)));
    // One sentence per line: a declaration's predicate is also the body
    // of its constructor, and the instances of a generic function share
    // their groups.
    let (mut groups, ended) = crate::typed::groups(top, &rules, &[]);
    // The facts come from the check rows, which only an emitter's body
    // states, so a body with a group or a loop invariant, or of a module the
    // manifest proves, states its own copy and decides it by the demanded walk.
    let proved = program.proved.contains(file);
    let types = own.proto.types();
    let ruled =
        |t: &Type| matches!(t, Type::Named(n) if types.get(n.as_str()).is_some_and(|d| d.proved));
    // A std module's proofs run where the module is checked itself, as its
    // stored rows are written by its own load; an importer reads them as
    // proved, as it reads those rows.
    let std = file.as_deref().is_some_and(|k| r.std.contains(k));
    let mut unshown: Vec<(Diagnostic, Raises)> = Vec::new();
    // A quantifier is no run-time check, so a body that states one is
    // proved by `vcgen` as a body with a `proof` block is.
    let named = || program.functions.get(top.id?.index());
    let written = decl.or_else(named);
    let cased = written.filter(|f| !std && (!f.proof.is_empty() || top.bounded));
    // The proof of a generic body as written knows nothing of its type
    // arguments, so it is the proof of every instance.
    let instance = cased.is_some() && !as_written;
    let cased = cased.filter(|_| as_written);
    let clause = !std && !instance && proves(top, &ruled);
    // A call that breaks the result clause, refused with the call, which the
    // logic kernel confirms.
    let falsified = |r: crate::vcgen::Refuted| {
        let name = spoken_fn(top);
        let call = format!("{name}({})", r.args.join(", "));
        let clause = (program.functions.iter())
            .find(|f| f.name == top.name)
            .and_then(|f| f.ret_clause.as_ref())
            .map(vyrn_frontend::core::check::spelled_rules)
            .unwrap_or_default();
        let rule = rule!(ResultFalse, name, clause, call, value = r.value.to_string());
        Diagnostic::refusal(r.line, 0, "check", rule).in_file(file.clone())
    };
    if ended || proved || clause {
        let mut body = stated(program, own, top);
        let declared = declared(program, own, &body);
        let mut refuted = Vec::new();
        body.each_frame_mut(&mut |f| {
            refuted.push(crate::elide::demanded(f, own.proto.types(), &declared));
        });
        if ended {
            groups = crate::typed::groups(&body, &rules, &refuted).0;
        }
        let named = |g: FnId| Some(program.functions.get(g.index())?.name.as_str());
        for f in body.frames() {
            for (s, _) in rows(&f.stmts) {
                let St::Check(c) = s else { continue };
                let asked = if c.rule.proof() { !instance } else { proved };
                if c.verdict == Verdict::Proved || c.rule == Raises::Near || !asked {
                    continue;
                }
                let why = crate::insight::said(&c.why, f, &named);
                let inv = || match &c.guard {
                    Guard::Clause { says, .. } => says.to_string(),
                    _ => String::new(),
                };
                let rule = match c.rule {
                    Raises::Invariant { line, entry: true } => {
                        rule!(InvariantEntry, line, inv = inv(), why)
                    }
                    Raises::Invariant { line, entry: false } => {
                        rule!(InvariantTurn, line, inv = inv(), at = c.site.line, why)
                    }
                    Raises::Measure { line, start: true } => {
                        rule!(MeasureStart, line, m = inv(), why)
                    }
                    Raises::Measure { line, start: false } => {
                        rule!(MeasureFall, line, m = inv(), at = c.site.line, why)
                    }
                    Raises::Depends {
                        line,
                        binding,
                        write,
                    } => {
                        let (binding, write) =
                            (f.spoken(binding).into_owned(), f.spoken(write).into_owned());
                        rule!(ValueWriteBreaks, write, binding, line, why)
                    }
                    Raises::Fields { record } => {
                        let ty = &f.names[record.index()].ty;
                        rule!(ValueFieldUnproved, ty, why)
                    }
                    Raises::Lane => rule!(LaneApart, window = inv(), why),
                    Raises::Payload => {
                        let name = f.spelled(&f.name);
                        rule!(PayloadUnshown, name, clause = inv(), why)
                    }
                    _ => rule!(
                        ProvedKept,
                        what = crate::insight::guarded(&c.guard, c.rule),
                        why
                    ),
                };
                let d = Diagnostic::refusal(c.site.line, 0, "check", rule).in_file(file.clone());
                let same =
                    |x: &Diagnostic| (&x.file, x.line, &x.message) == (&d.file, d.line, &d.message);
                if !out.iter().any(same) && !unshown.iter().any(|x| same(&x.0)) {
                    unshown.push((d, c.rule));
                }
            }
        }
        // The model keeps a loop's measure where a turn starts, so a proof
        // shows it falls. A body with a `proof` block is proved by its
        // cases below, so the default tactics run on it only where they fail.
        if !unshown.is_empty() && cased.is_none() && crate::vcgen::closes(&body, types) {
            unshown.clear();
        }
        // A kept result check of a proved module that a sampled call
        // breaks is refused with the call.
        let kept = |u: &(Diagnostic, Raises)| u.1 == Raises::Result;
        if proved && unshown.iter().any(kept) {
            if let Some(r) = crate::vcgen::refute(&body, types) {
                unshown.retain(|u| !kept(u));
                unshown.push((falsified(r), Raises::Result));
            }
        }
    }
    if let Some(f) = cased {
        let body = stated(program, own, top);
        match crate::vcgen::cases(&body, types, &f.proof) {
            Ok(()) => unshown.clear(),
            // A proof that a sampled call breaks is refused with the call; a
            // result clause that multiplies values keeps no check, so only
            // this walk reaches it.
            Err(why) => {
                // The refusal is the proof's: a walk refusal the default
                // tactics prove does not join it.
                if !unshown.is_empty() && crate::vcgen::closes(&body, types) {
                    unshown.clear();
                }
                let d = match crate::vcgen::refute(&body, types) {
                    Some(r) => falsified(r),
                    None => {
                        let (line, col) = why.line.map_or((f.line, f.col), |l| (l, 0));
                        let rule = rule!(ProofUnproved, name = spoken_fn(top), why = why.why);
                        Diagnostic::refusal(line, col, "check", rule).in_file(file.clone())
                    }
                };
                let same =
                    |u: &(Diagnostic, Raises)| (u.0.line, &u.0.message) == (d.line, &d.message);
                // First, so that it leads the walk's refusals of its line.
                if !unshown.iter().any(same) {
                    unshown.insert(0, (d, Raises::Result));
                }
            }
        }
    }
    let unshown: Vec<Diagnostic> = unshown.into_iter().map(|u| u.0).collect();
    let speech = program.spellings.speech(file.as_deref());
    let text = |s: &Said| s.rule.render_in(&speech);
    for u in crate::typed::refused(top, as_written)
        .into_iter()
        .chain(groups)
    {
        let said = |d: &Diagnostic| {
            (d.file.as_deref(), d.line, &d.message) == (file.as_deref(), u.line, &text(&u))
        };
        let again = |f: &Said| (f.line, text(f)) == (u.line, text(&u));
        if !out.iter().any(said) && !found.iter().any(again) {
            found.push(u);
        }
    }
    if as_written {
        found.extend(crate::typed::drops(top, program, &own.proto));
    }
    found.sort_by_key(|s| s.line);
    let refused = !found.is_empty() || !unshown.is_empty();
    out.extend(found.into_iter().map(|s| {
        let mut d = Diagnostic::refusal(s.line, s.col(), "check", s.rule).in_file(file.clone());
        d.name_union(&program.type_decls);
        d.speak(&program.spellings);
        d
    }));
    out.extend(unshown);
    refused
}

/// The record type with a `where` rule that `path`, taken from a value of type
/// `ty`, passes through before its last place ([`crate::typed::StoreRules`]).
/// A store into an element of an array field passes through: it keeps the
/// field's length, and the rule reads the field through its length alone.
fn ruled_within(own: &Owned, ty: &Type, path: &[&Place]) -> Option<String> {
    ruled_steps(own, ty, path)
        .into_iter()
        .next()
        .map(|(_, n)| n)
}

/// The type a store into a field of a record name belongs to a group of
/// ([`crate::typed::groups`]): the name's own type, when it is the one record
/// with a `where` rule the path passes through.
fn grouped(own: &Owned, ty: &Type, path: &[&Place]) -> Option<String> {
    match ruled_steps(own, ty, path).as_slice() {
        [(0, n)] => Some(n.clone()),
        _ => None,
    }
}

/// The record name and type of a store into `place` that belongs to a group
/// ([`grouped`]).
fn group_of(own: &Owned, names: &[NameInfo], place: &Place) -> Option<(Name, String)> {
    let (Place::Name(c), path) = crate::typed::split(place) else {
        return None;
    };
    Some((*c, grouped(own, &names[c.index()].ty, &path)?))
}

/// Each step of `path` that leaves a record type with a `where` rule
/// ([`ruled_within`]), by its index, with the type.
fn ruled_steps(own: &Owned, ty: &Type, path: &[&Place]) -> Vec<(usize, String)> {
    let decls = own.types();
    let mut out = Vec::new();
    let mut at = Cow::Borrowed(ty);
    for (k, step) in path.iter().enumerate() {
        let ruled = vyrn_frontend::types::decl_name(&at)
            .and_then(|n| Some((n, decls.get(n)?.predicate.as_ref()?)))
            .and_then(|(n, p)| Some((n, p, vyrn_frontend::types::record_fields(&at, decls)?)));
        if let Some((n, pred, fields)) = ruled {
            let elem_of_length_only = match (step, path.get(k + 1)) {
                (Place::Field(_, f), Some(Place::Elem(..))) => {
                    fields.iter().any(|x| {
                        &x.name == f && vyrn_frontend::types::resolve(&x.ty, decls).is_seq()
                    }) && !vyrn_frontend::consteval::whole_reads(pred).contains(f)
                }
                _ => false,
            };
            if !elem_of_length_only {
                out.push((k, n.to_string()));
            }
        }
        let next = match (step, vyrn_frontend::types::resolve(&at, decls)) {
            (Place::Field(_, f), _) => vyrn_frontend::types::record_fields(&at, decls)
                .and_then(|fs| fs.iter().find(|x| &x.name == f).map(|x| x.ty.clone())),
            (Place::Elem(..) | Place::Key(..), mut t) => {
                prelude::keyed(Role::IndexStore, &t).map(|(_, item)| item.take(&mut t))
            }
            _ => None,
        };
        let Some(next) = next else { break };
        at = Cow::Owned(next);
    }
    out
}

/// The column `e` starts at when that is on its line, else 0.
fn start_col(e: &Expr) -> usize {
    match e.start() {
        (l, col) if l == e.line() => col,
        _ => 0,
    }
}

/// The row that checks record name `n` against its type `to`'s `where` rule:
/// the constructor reads it, and traps as at a boundary.
fn rule_check(to: String, n: Name, line: usize) -> St {
    St::Do {
        rhs: Rhs::Call {
            ret: Some(Type::Named(to.clone().into())),
            callee: to,
            args: vec![(Arg::Val(Val::Name(n)), Capability::Read)],
            write_back: false,
            kind: Callee::Named,
            solved: Vec::new(),
            targets: Vec::new(),
            awaits: None,
        },
        line,
        col: 0,
        end: (0, 0),
        site: NodeId::NONE,
    }
}

/// Reports a body the core did not build. A gap with a rule is the program's
/// refusal, in the checker's sentence. A gap without one is a defect in the
/// builder: the checker typed the body, so every judgment over the core
/// would otherwise pass over it in silence.
fn refuse_gap(g: Gap, file: &Option<vyrn_frontend::ast::Name>, body: &str, r: &mut Refused) {
    let Some(d) = g.rule else {
        let (what, detail) = (g.what, g.detail);
        let rule = match detail.is_empty() {
            true => rule!(CoreGap, what, body),
            false => rule!(CoreGapAt, what, detail, body),
        };
        // The typed judgment's list prints whichever pass refused.
        let d = Diagnostic::refusal(g.line, 0, "check", rule).in_file(file.clone());
        r.typed.push(d);
        return;
    };
    r.kernel.push(Refusal {
        diagnostic: d.in_file(file.clone()),
        body: body.to_string(),
    });
}

/// The kernel's refusals and the typed judgment's, as `augment` gathers them.
#[derive(Default)]
struct Refused<'p> {
    kernel: Vec<Refusal>,
    /// What [`World::passed`] holds.
    passed: QuickMap<FnId, Vec<String>>,
    typed: Vec<Diagnostic>,
    /// The statements the typed judgment refused.
    seen: NodeSet,
    /// The declared types only a proof holds a value of.
    logic: vyrn_frontend::ast::LogicTypes<'p>,
    /// [`std_keys`].
    std: QuickSet<&'p str>,
}

/// Places the releases the plan did not place. For every body the core can
/// build, the kernel walks it in placement mode: where an owned name is still
/// held at an exit (a block's end, a `return`, a `?`, a `break`, a
/// `continue`) and the plan placed no release, a row is added at that exit,
/// keyed as the plan keys its own, and the binding enters the plan's
/// droppable table. The core orders across a loop's back edge, which the
/// plan's fold cannot.
///
/// Run by [`crate::analyze`], so every consumer of the plan sees the same
/// rows. A body the core cannot build, or the kernel
/// refuses for another reason (a double free, a use after release), is left
/// as the plan had it.
pub fn augment(program: &Program, w: &mut World, judging: bool) {
    let given = crate::stdrows::Given::of(program);
    let own = &mut w.ownership;
    let mut r = Refused {
        logic: program.logic_types(),
        std: std_keys(program),
        ..Refused::default()
    };
    let _p = vyrn_frontend::prof::phase("placer");
    // The judgment memo, when the host armed one (`movecheck::Judgments`) and
    // this is the refusal analysis: a body whose key is unchanged is served
    // its refusals, neither built nor judged, unless the effect judgment
    // answers its frames otherwise. An armed host reads only refusals, not
    // the facts or rows, so its lowering may leave out the facts of a body it
    // has walked ([`crate::walked`]).
    let js = vyrn_frontend::prof::phase("placer: judgments");
    let memo = judging
        .then(|| vyrn_frontend::movecheck::Judgments::open(program))
        .flatten();
    drop(js);
    let lw = vyrn_frontend::prof::phase("placer: lower_with");
    let mut lowered = crate::lowered(program, own, memo.is_some());
    drop(lw);
    w.unresolved = (memo.is_none()).then(|| std::mem::take(&mut lowered.unresolved));
    w.fns = Fns::lowered(&lowered);
    // `VYRN_KERNEL_TRACE=1` prints every release the placer found owed, and
    // whether it could place it.
    let trace = std::env::var("VYRN_KERNEL_TRACE").is_ok();
    let mut added: Added = Added::new();
    // Every body built, for the `Facts` fold below, and the functions this
    // pass wrote a row for. A row's node belongs to one function, so only
    // those need a rebuild.
    let mut built: Vec<Option<Body>> = Vec::with_capacity(lowered.instances.len());
    let mut touched: vyrn_frontend::hash::QuickSet<FnId> = Default::default();
    let mut names = NameMemo::default();
    // Every body is built before any is placed: the kernel asks the effect
    // judgment, which joins every body, whether a callee writes module state.
    // A served body gives the judgment its frames as last judged. `test` and
    // `bench` bodies are judged like any other.
    let pending: Vec<Pending> = (lowered.instances.iter().map(Job::Inst))
        .chain(lowered.bodies.iter().map(Job::Outside))
        .map(|job| {
            let key = memo.as_ref().and_then(|m| job.key(m));
            let served = (serve(memo.as_ref(), key.as_ref()))
                .map(|(key, j)| (Some(key), Cow::Owned(j)))
                .or_else(|| match job {
                    Job::Inst(inst) => given.serve(program, inst, memo.is_some()),
                    Job::Outside(_) => None,
                });
            Pending { job, key, served }
        })
        .collect();
    let (shared, fns): (&Ownership, &Fns) = (own, &w.fns);
    // Typing expanded every projection site a first build reads.
    let sealed = program.expansions.seal();
    let firsts = vyrn_frontend::par::in_parallel(
        &pending,
        |p| p.served.as_ref().map_or(p.job.weight(), |_| 0),
        NameMemo::default,
        |names, p| (p.served.is_none()).then(|| p.job.build(program, shared, fns, names)),
    );
    drop(sealed);
    // In job order, so every row a lambda frame takes comes out as on one
    // thread.
    let mut states: Vec<JobState> = Vec::with_capacity(pending.len());
    for (Pending { job, key, served }, first) in pending.into_iter().zip(firsts) {
        let made = match served {
            Some((key, judgment)) => Made::Served(key, judgment),
            None => {
                // `first` is `Some` for every job `served` does not hold.
                let mut top = first.unwrap_or_else(|| job.build(program, own, &w.fns, &mut names));
                if let Ok(b) = &mut top {
                    w.fns.number(b);
                }
                Made::Built(key, top)
            }
        };
        states.push(JobState {
            job,
            made,
            kept: None,
        });
    }
    // The call relation, from the first build of every body, in job order;
    // the writes below add the bodies built for the judgment alone.
    let by_name = crate::by_name(program);
    let mut calls: QuickMap<FnId, Vec<FnId>> = QuickMap::default();
    for s in &states {
        if let Made::Built(_, Ok(top)) = &s.made {
            crate::world::add_callees(top, &by_name, calls.entry(s.job.id()).or_default());
        }
    }
    let ej = vyrn_frontend::prof::phase("placer: effects");
    let tops: Vec<(&str, &Body)> = states.iter().filter_map(JobState::built).collect();
    // A body that did not build gives the judgment nothing, served or not.
    let late: Vec<(&str, &[Walked])> = states.iter().filter_map(JobState::answered).collect();
    let places = build_places(program, &lowered, own, &mut w.fns);
    // Each module-state initializer, for the judgments alone: no call enters
    // one. An initializer the checker did not type has no core; the checker's
    // refusal is its sentence.
    let mut inits: Vec<(
        FnId,
        &Option<vyrn_frontend::ast::Name>,
        &str,
        Result<Body, Gap>,
    )> = Vec::new();
    let at_globals = places_of(&lowered.globals);
    for (i, g) in (0..).zip(&program.globals) {
        if node_ty(own, g.init.id()).is_none() {
            continue;
        }
        let source = Source::Expr {
            facts: &lowered.globals,
            at: &at_globals,
            file: g.module.clone(),
            binds: None,
            e: &g.init,
        };
        let top = build_from(program, own, &own.proto, &w.fns, &mut names, &source);
        let at = program.source_id(SourceBody::Global(i));
        inits.push((at, &g.module, &g.name, top));
    }
    let alone: Vec<&Body> = (inits.iter()).filter_map(|e| e.3.as_ref().ok()).collect();
    let mut waiting: Vec<Refusal> = Vec::new();
    let mut bounds: Vec<Refusal> = Vec::new();
    let mut waiting_values = Vec::new();
    // Whether the program gives a std function a function that may not wait and does.
    let mut inside = false;
    let named = crate::fact_flow::predicates(program, own.proto.types(), tops.iter().map(|t| t.1));
    use crate::effects::judge_built;
    let ((mut state, read, answers, reached, allocating, quiet, impure), uses, ran) = judge_built(
        program,
        &lowered,
        own,
        &mut w.fns,
        &places,
        &tops,
        &late,
        &alone,
        |judged, reach, refs, top, served_at| {
            let rows = |at: usize, n: usize| -> Vec<vyrn_frontend::own::StateRow> {
                (at..at + n).map(|i| judged.state_callees(i)).collect()
            };
            // What the memo keeps of each body built with a key.
            let read: Vec<Option<Kept>> = (top.iter().zip(&tops))
                .zip(states.iter().filter(|s| s.built().is_some()))
                .map(|((t, (_, b)), s)| {
                    let Made::Built(Some(_), _) = &s.made else {
                        return None;
                    };
                    let n = b.frames().count();
                    let frames = judged.frames[*t..*t + n].iter().map(|f| (*f).clone());
                    Some((frames.collect(), rows(*t, n)))
                })
                .collect();
            // A given body is never built again, so it needs no answer.
            let answered = states.iter().filter(|s| s.answered().is_some());
            let answers: Vec<_> = (served_at.iter().zip(&late).zip(answered))
                .map(|((at, (_, frames)), s)| match s.job.given() {
                    true => Vec::new(),
                    false => rows(*at, frames.len()),
                })
                .collect();
            let built = (states.iter().filter(|s| s.built().is_some())).zip(top);
            let served = (states.iter().filter(|s| s.answered().is_some())).zip(served_at);
            let reached = (built.chain(served))
                .filter_map(|(s, at)| match s.job {
                    Job::Inst(inst) if !inst.func.is_gen => {
                        crate::effects::carrying(s.job.id(), &inst.func.module, reach.effects[*at])
                    }
                    _ => None,
                })
                .collect();
            // Each function a clause calls whose row does more than allocate
            // and trap.
            let built = (states.iter().filter(|s| s.built().is_some())).zip(top);
            let served = (states.iter().filter(|s| s.answered().is_some())).zip(served_at);
            let mut impure: Vec<(String, vyrn_frontend::effects::Effects)> = Vec::new();
            for (s, at) in built.chain(served) {
                let (Job::Inst(inst), false) = (&s.job, named.is_empty()) else {
                    continue;
                };
                let e = judged.effects[*at];
                let name = &inst.func.name;
                if named.iter().any(|n| n == name) && !crate::fact_flow::pure(e) {
                    impure.push((name.to_string(), e));
                }
            }
            let does_nothing = |at: usize| crate::idle::allocates_only(judged.effects[at]);
            let served_quiet = (states.iter().filter(|s| s.answered().is_some()))
                .zip(served_at)
                .filter(|(_, at)| does_nothing(**at))
                .map(|(s, _)| s.job.id());
            let quiet: QuickSet<FnId> = (refs.iter().enumerate())
                .filter(|(at, _)| does_nothing(*at))
                .filter_map(|(_, b)| b.id)
                .chain(served_quiet)
                .collect();
            let allocs = |at: usize| judged.effects[at].has(vyrn_frontend::effects::Effect::Alloc);
            // A served body is judged too, at the frame `served_at` names.
            let served_files = (states.iter().filter(|s| s.answered().is_some()))
                .zip(served_at)
                .filter(|(_, at)| allocs(**at))
                .filter_map(|(s, _)| Some((s.job.id(), s.job.module().as_deref()?)));
            let mut files: QuickMap<&str, Arc<str>> = QuickMap::default();
            let allocating: QuickMap<FnId, Arc<str>> = (refs.iter().enumerate())
                .filter(|(at, _)| allocs(*at))
                .filter_map(|(_, b)| Some((b.id?, b.file.as_deref()?)))
                .chain(served_files)
                .map(|(id, file)| {
                    let shared = files.entry(file).or_insert_with(|| Arc::from(file));
                    (id, Arc::clone(shared))
                })
                .collect();
            // Per frame, whether its module is outside the root's: one a module
            // imports by a `std/` path, or a type's home no import names.
            let std = std_keys(program);
            let lazy = |m: &Option<vyrn_frontend::ast::Name>| {
                m.as_deref().is_some_and(|k| std.contains(k))
            };
            let served_jobs = (states.iter().filter(|s| s.answered().is_some())).map(|s| &s.job);
            let mut files: Vec<_> = refs.iter().map(|b| &b.file).collect();
            files.resize(judged.frames.len(), &None);
            for ((job, at), (_, frames)) in served_jobs.clone().zip(served_at).zip(&late) {
                files[*at..*at + frames.len()].fill(job.module());
            }
            let foreign: Vec<bool> = files.iter().map(|f| lazy(f)).collect();
            let sources = crate::effects::Sources {
                bodies: refs,
                files: &files,
                foreign: &foreign,
                decls: own.proto.types(),
            };
            // Per frame, whether no `await` of the root's can stand in it: the function around a
            // call of another language is the compiler's.
            let mut closed = foreign.clone();
            for (i, frame) in judged.frames.iter().enumerate() {
                let crosses = |c: &vyrn_frontend::effects::Call| {
                    vyrn_frontend::foreign::is_crossing(&c.callee)
                };
                if frame.calls.iter().any(crosses) {
                    closed[i] = true;
                    frame.lambdas.iter().for_each(|k| closed[i + k] = true);
                }
            }
            // The waiting rules and the bounds of `effects` clauses over every frame, built,
            // served or alone. The memo keeps none of their refusals, because they read the
            // judgment.
            let file =
                |f: &Option<vyrn_frontend::ast::Name>, body: &str| (f.clone(), body.to_string());
            let say =
                |out: &mut Vec<Refusal>, (file, body), (line, col): (usize, usize), rule: Rule| {
                    let mut d = Diagnostic::refusal(line, col, "check", rule).in_file(file);
                    // A callee of `std/task` is linked as `task$sleep`.
                    d.speak(&program.spellings);
                    // The instances of a generic function share their lines.
                    let same = |r: &Refusal| {
                        let o = &r.diagnostic;
                        (&o.file, o.line, &o.message) == (&d.file, d.line, &d.message)
                    };
                    if !out.iter().any(same) {
                        out.push(Refusal {
                            diagnostic: d,
                            body,
                        });
                    }
                };
            let mut rules =
                |i: usize, at: Waiting, f: &Option<vyrn_frontend::ast::Name>, body: &str| {
                    for (line, rule) in judged.wait_rules(i, at, &closed) {
                        inside |= !foreign[i] && matches!(rule, Rule::AwaitInside { .. });
                        say(&mut waiting, file(f, body), (line, 0), rule);
                    }
                    for (line, rule) in judged.lend_rules(i) {
                        say(&mut waiting, file(f, body), (line, 0), rule);
                    }
                    for (line, rule) in judged.kept_rules(i) {
                        say(&mut waiting, file(f, body), (line, 0), rule);
                    }
                    for (line, rule) in judged.bound_rules(i, &sources) {
                        say(&mut bounds, file(f, body), (line, 0), rule);
                    }
                    for (line, rule) in judged.row_rules(i, &sources) {
                        say(&mut bounds, file(f, body), (line, 0), rule);
                    }
                    if let Waiting::Initializer = at {
                        let outside = judged.outside_rule(i, body, &sources);
                        outside.into_iter().for_each(|(line, rule)| {
                            say(&mut bounds, file(f, body), (line, 0), rule)
                        });
                    }
                };
            for (i, b) in refs.iter().enumerate() {
                rules(i, Waiting::Body, &b.file, &b.name);
            }
            for ((job, at), (_, frames)) in served_jobs.zip(served_at).zip(&late) {
                for i in *at..*at + frames.len() {
                    rules(i, Waiting::Body, job.module(), job.owner());
                }
            }
            let first = judged.frames.len() - alone.len();
            for (k, e) in inits.iter().filter(|e| e.3.is_ok()).enumerate() {
                rules(first + k, Waiting::Initializer, e.1, e.2);
            }
            // Each function that states its own effects, at its declaration: a generic
            // one once, by its first instance that does more.
            let mut told: QuickSet<&str> = QuickSet::default();
            // The protocol's member whose clause `f` has.
            let member = |f: &Function| {
                program.impls.iter().find_map(|i| {
                    let decl = program.protocols.iter().rfind(|d| d.name == i.protocol)?;
                    let of = |m: &&vyrn_frontend::ast::MethodSig| {
                        m.effects == f.effects && i.member(&m.name).is_some_and(|n| n == f.name)
                    };
                    let sig = decl.methods.iter().find(of)?;
                    Some((decl.name.as_str(), sig.name.as_str()))
                })
            };
            let built = (states.iter().filter(|s| s.built().is_some())).zip(top);
            let served = (states.iter().filter(|s| s.answered().is_some())).zip(served_at);
            for (s, at) in built.chain(served) {
                let run = match &s.job {
                    Job::Inst(i) => i.func.name == "main" || i.func.is_export_extern,
                    Job::Outside(_) => true,
                };
                let entry = run.then(|| judged.outside_rule(*at, s.job.owner(), &sources));
                if let Some((line, rule)) = entry.flatten() {
                    let of = refs.get(*at).into_iter().flat_map(|b| &b.indexed);
                    let site = of.map(|i| i.0).find(|i| i.0 == line);
                    let site = site.unwrap_or((line, 0));
                    say(&mut bounds, file(s.job.module(), s.job.owner()), site, rule);
                }
                let Job::Inst(inst) = &s.job else { continue };
                let f = &inst.func;
                if f.effects.is_empty() || told.contains(f.name.as_str()) {
                    continue;
                }
                let most = vyrn_frontend::effects::clause(&f.effects);
                if let Some(rule) = judged.clause_rule(*at, &f.name, most, member(f), &sources) {
                    told.insert(&f.name);
                    say(&mut bounds, file(&f.module, &f.name), (f.line, 0), rule);
                }
            }
            waiting_values = judged.waiting_values(own.proto.types());
            (
                judged.state_table(refs),
                read,
                answers,
                reached,
                allocating,
                quiet,
                impure,
            )
        },
    );
    // A frame of std refuses what the program's own call into it already names.
    let std = std_keys(program);
    let own_call = |r: &Refusal| (r.diagnostic.file.as_deref()).is_none_or(|f| !std.contains(f));
    if bounds.iter().any(own_call) {
        bounds.retain(own_call);
    }
    // Such a function shares its type with std's own, whose calls would be refused too.
    if inside {
        waiting.retain(own_call);
    }
    r.kernel.extend(waiting);
    r.kernel.extend(bounds);
    drop((tops, late));
    w.reached = reached;
    w.allocating = allocating;
    w.quiet = quiet;
    w.waiting_values = waiting_values;
    w.state_uses = Arc::new(uses);
    for (s, r) in (states.iter_mut().filter(|s| s.built().is_some())).zip(read) {
        s.kept = r;
    }
    // A served verdict read the answer the judgment gave its frames then. A
    // body that gets another answer now is built and judged again, before
    // `own` holds the answer, as on its first build.
    for (s, rows) in (states.iter_mut().filter(|s| s.answered().is_some())).zip(answers) {
        let Made::Served(key, served) = &s.made else {
            continue;
        };
        // A given body has no block to build again: its row's verdict holds
        // whatever the program's answer to its frames is.
        if served.state == rows || s.job.given() {
            continue;
        }
        let (key, frames) = (key.clone(), served.frames.clone());
        let mut top = s.job.build(program, own, &w.fns, &mut names);
        if let Ok(b) = &mut top {
            w.fns.number(b);
            crate::world::add_callees(b, &by_name, calls.entry(s.job.id()).or_default());
            for (f, r) in b.frames().zip(&rows) {
                if let (Some(id), false) = (f.id, r.is_empty()) {
                    state.insert(id, r.clone());
                }
            }
        }
        s.kept = Some((frames, rows));
        s.made = Made::Built(key, top);
    }
    own.state_callees = state;
    drop(ej);
    // A hoist asked `kernel::writes` before the effect judgment was held. A
    // frame that hoisted a header of module state and calls a function that
    // stores some may get a different answer, so it is built again.
    for s in &mut states {
        let Made::Built(_, top) = &mut s.made else {
            continue;
        };
        let unjudged = top.as_ref().is_ok_and(|b| {
            b.frames()
                .any(|f| f.id.is_some_and(|f| own.state_callees.contains_key(&f)) && walks_state(f))
        });
        if unjudged {
            *top = s.job.build(program, own, &w.fns, &mut names);
        }
    }
    // The kernel's walk reads the body and the judgment alone, so it runs on
    // any thread; its rows land below, in job order.
    let shared: &Ownership = own;
    let placed = vyrn_frontend::par::in_parallel(
        &states,
        |s| match &s.made {
            Made::Built(_, Ok(b)) => b.frames().map(|f| rows(&f.stmts).count()).sum(),
            _ => 0,
        },
        || (),
        |(), s| match &s.made {
            Made::Built(_, Ok(b)) => placements(b, &shared.state_callees),
            _ => Vec::new(),
        },
    );
    let mut outside: Vec<Option<Body>> = Vec::with_capacity(lowered.bodies.len());
    let unsolved = BTreeMap::new();
    let judged: Vec<Built> = (states.iter())
        .filter_map(|s| match (&s.job, &s.made) {
            (job, Made::Built(_, Ok(body))) => Some(job.built(body, &unsolved)),
            _ => None,
        })
        .collect();
    let served = memo.as_ref().map(|_| {
        (states.iter())
            .filter_map(|s| match (&s.job, &s.made) {
                (Job::Inst(inst), Made::Served(_, j))
                    if !(j.summary.is_empty() && j.carries.is_empty()) =>
                {
                    let told = (j.summary.clone(), j.carries.clone());
                    Some((inst.func_id, inst.type_args.clone(), told))
                }
                _ => None,
            })
            .collect()
    });
    let decls = own.proto.types();
    let facts = crate::fact_flow::Facts::of(program, &w.fns, decls, ran, impure, &judged, served);
    drop(judged);
    for (
        JobState {
            job: j,
            made: m,
            kept,
        },
        placed,
    ) in states.into_iter().zip(placed)
    {
        let j = &j;
        let into = match j {
            Job::Inst(_) => &mut built,
            Job::Outside(_) => &mut outside,
        };
        let (key, made) = match m {
            Made::Served(key, judgment) => {
                r.kernel.extend(judgment.verdict.iter().cloned());
                if let (Some(memo), Some(key)) = (&memo, key) {
                    memo.tally(true);
                    memo.put(key, judgment.into_owned());
                }
                into.push(None);
                continue;
            }
            Made::Built(key, made) => (key, made),
        };
        if let (Some(memo), Some(_)) = (&memo, &key) {
            memo.tally(false);
        }
        let kept = kept.unwrap_or_default();
        let refused_before = r.kernel.len();
        let top = match made {
            Ok(b) => b,
            Err(g) => {
                refuse_gap(g, j.module(), j.owner(), &mut r);
                remember(
                    memo.as_ref(),
                    key,
                    (kept, j.calls()),
                    &r.kernel[refused_before..],
                    Default::default,
                );
                into.push(None);
                continue;
            }
        };
        // `VYRN_KERNEL_TRACE=<fn>` prints that body's core, lambdas included.
        if std::env::var("VYRN_KERNEL_TRACE").is_ok_and(|v| v != "1" && top.name.contains(&v)) {
            eprintln!("{}", top.render());
        }
        let refused = typed(
            program,
            own,
            &mut r,
            &top,
            j.module(),
            j.as_written(),
            j.func(),
        );
        // A refused program is not built, and its bodies may lack what a row is keyed by, such as
        // the type of a `let`. A lambda's rows are keyed by its own nodes under the enclosing
        // function's id, where the emitters read them.
        if !refused && own.record.trapped.is_empty() {
            place_frames(
                &top,
                placed,
                j.id(),
                own,
                &mut added,
                &mut touched,
                &mut r.kernel,
                trace,
            );
        }
        let b = j.built(&top, &unsolved);
        if let Some(facts) = &facts {
            facts.judge(&b, &mut r.kernel);
        }
        let summary = || facts.as_ref().map(|f| f.summary(&b)).unwrap_or_default();
        let carries = facts.as_ref().map(|f| f.carries(&b)).unwrap_or_default();
        if !carries.is_empty() {
            let name = |n: vyrn_frontend::core::Name| match n.index().checked_sub(1) {
                None => "result".to_string(),
                Some(k) => (top.params.get(k))
                    .map_or("a parameter".into(), |p| top.spoken(*p).into_owned()),
            };
            let of = r.passed.entry(j.id()).or_default();
            for said in carries.iter().map(|c| c.said(&name)) {
                if !of.contains(&said) {
                    of.push(said);
                }
            }
        }
        let key = key.filter(|_| !refused);
        remember(
            memo.as_ref(),
            key,
            (kept, j.calls()),
            &r.kernel[refused_before..],
            summary,
        );
        into.push(Some(top));
    }
    drop(facts);
    w.passed = std::mem::take(&mut r.passed);
    // Every generic function is built once more with its parameters as
    // written, the way the checker typed it, for the judgment alone. It
    // places no row and is never emitted. A body whose rows owe a declared
    // release is kept for `as_declared`, which reads the same build.
    let written = own.proto.as_written();
    let mut owing: Vec<(FnId, Body)> = Vec::new();
    for inst in crate::as_written(program, own, |_, _| true) {
        match build_in(program, &inst, own, &written, &w.fns, &mut names) {
            Ok(top) => {
                typed(
                    program,
                    own,
                    &mut r,
                    &top,
                    &inst.func.module,
                    true,
                    Some(&inst.func),
                );
                for body in top.frames() {
                    if let Err(rs) = crate::kernel::placement(body, &own.state_callees) {
                        r.kernel.extend(rs);
                    }
                }
                if owes_release(&added, inst.func_id) {
                    owing.push((inst.func_id, top));
                }
            }
            Err(g) => refuse_gap(g, &inst.func.module, &inst.func.name, &mut r),
        }
    }
    let mut copied: Vec<Type> = Vec::new();
    let mut ruled: Vec<Type> = Vec::new();
    let mut owned: Vec<Type> = Vec::new();
    // Each `impl` projection's body, built before the judgment.
    for (p, top) in &places {
        match top {
            Ok(top) => {
                copied.extend(copied_types(top));
                owned_types(top, own, &mut owned);
                ruled_types(top, own, &mut ruled);
                crate::world::add_callees(top, &by_name, calls.entry(p.id).or_default());
                typed(program, own, &mut r, top, &p.func.module, true, None);
            }
            Err(g) => refuse_gap(g.clone(), &p.func.module, &p.func.name, &mut r),
        }
    }
    // Each initializer built above, and each `where` predicate, for the judgment alone.
    for (at, file, name, top) in inits {
        match top {
            Ok(top) => {
                copied.extend(copied_types(&top));
                owned_types(&top, own, &mut owned);
                ruled_types(&top, own, &mut ruled);
                crate::world::add_callees(&top, &by_name, calls.entry(at).or_default());
                typed(program, own, &mut r, &top, file, true, None);
            }
            Err(e) => refuse_gap(e, file, name, &mut r),
        }
    }
    let at_rules = places_of(&lowered.predicates);
    for (i, d) in (0..).zip(&program.type_decls) {
        let Some(p) = &d.predicate else { continue };
        let binds: Vec<(String, Type)> = (vyrn_frontend::types::predicate_binds(d).into_iter())
            .map(|(n, ty, _)| (n, ty))
            .collect();
        let source = Source::Expr {
            facts: &lowered.predicates,
            at: &at_rules,
            file: d.module.clone(),
            binds: Some(&binds),
            e: p,
        };
        match build_from(program, own, &own.proto, &w.fns, &mut names, &source) {
            Ok(top) => {
                copied.extend(copied_types(&top));
                owned_types(&top, own, &mut owned);
                ruled_types(&top, own, &mut ruled);
                let at = program.source_id(SourceBody::TypeDecl(i));
                crate::world::add_callees(&top, &by_name, calls.entry(at).or_default());
                typed(program, own, &mut r, &top, &d.module, true, None);
            }
            Err(e) => {
                refuse_gap(e, &d.module, &d.name, &mut r);
            }
        }
    }
    // The lint re-checks the types, which fails two kinds of program by
    // design: a generator host (its generator helpers use `lex`, `render`
    // and `Token`, which an ordinary check types `<type error>`), and one the
    // checker or the typed judgment refused (a name a refused statement binds,
    // or an unknown name, typed `<type error>`, never emitted).
    debug_assert!(
        program.host.gen
            || !r.typed.is_empty()
            || !own.record.trapped.is_empty()
            || crate::lint(&lowered).is_empty(),
        "the lowered form failed its own lint:
  {}",
        crate::lint(&lowered).join(
            "
  "
        )
    );
    // A placed release of a generic declared release is a call the lowering's
    // worklist follows ([`crate::dispatched`]) only once the row is in the
    // plan, so a program whose rows name an instance it does not hold is
    // lowered again below. The instances it holds had their callees followed.
    let mut had: QuickSet<Cow<str>> = lowered.instances.iter().map(Instance::spelling).collect();
    as_declared(program, own, &w.fns, &mut names, &mut added, &owing);
    drop(owing);
    let placed: Vec<Release> = added.iter().flat_map(|(_, rows)| rows).cloned().collect();
    copied.extend((built.iter().chain(&outside).flatten()).flat_map(copied_types));
    for b in built.iter().chain(&outside).flatten() {
        ruled_types(b, own, &mut ruled);
        owned_types(b, own, &mut owned);
    }
    (own.copied, own.ruled, own.owned) = (copied, ruled, owned);
    let mut dispatches = crate::dispatches_new(&placed, own, &by_name, &had);
    w.late = dispatches;
    for (f, rows) in added {
        touched.insert(f);
        own.releases.entry(f).or_default().extend(rows);
    }
    // A second build for the emitters, after every row the placer added: the
    // core above read the plan before this pass filled it. A host that armed
    // the memo runs no emitter, and served bodies would leave the facts
    // partial, so it stops here.
    if memo.is_some() {
        // The editor reads what the document's own functions cost
        // ([`crate::insight::fn_costs`]). The memo never serves the root file's bodies, so
        // each is built, and these are the only bodies of this analysis that are kept.
        let mut unused = Facts::default();
        for (inst, top) in lowered.instances.iter().zip(&mut built) {
            if let (None, Some(top)) = (&inst.func.module, top) {
                let tops = std::slice::from_mut(top);
                fold_frames(program, tops, own, &mut unused, &mut w.fns, &mut w.bodies);
            }
        }
        w.calls.replace(calls);
        (w.refusals, w.typed) = (r.kernel, r.typed);
        return;
    }
    let _p2 = vyrn_frontend::prof::phase("placer: facts rebuild");
    let mut facts = Facts::default();
    // `vyrn check` emits nothing, so its refusal analysis folds no facts; the
    // worklist below still places its rows. A generator compiled during the
    // load still needs its facts.
    let folds = !judging || vyrn_frontend::movecheck::emitting();
    let mut init = None;
    if folds {
        let state = module_state_in(program, own, &w.fns, &lowered.globals);
        let filled = state.is_ok();
        let mut tops: Vec<Body> = state.into_iter().collect();
        // Rebuilt only where the pass above wrote a row for the function; the
        // rest fold the body that pass already built. The rebuilds read `own`
        // and `w.fns` and write nothing, so they run on every thread; the
        // merge is in job order, as the first builds'.
        let shared: &Ownership = own;
        let fns = &w.fns;
        let jobs: Vec<Job> = (lowered.instances.iter().map(Job::Inst))
            .chain(lowered.bodies.iter().map(Job::Outside))
            .collect();
        let _p = vyrn_frontend::prof::phase("placer: facts: rebuilt");
        let sealed = program.expansions.seal();
        let fresh = vyrn_frontend::par::in_parallel(
            &jobs,
            |j| {
                if touched.contains(&j.id()) {
                    j.weight()
                } else {
                    0
                }
            },
            NameMemo::default,
            |names, j| (touched.contains(&j.id())).then(|| j.build(program, shared, fns, names)),
        );
        drop((sealed, _p));
        // `test` and `bench` bodies follow the instances, whose nodes an emitter looks up too.
        let firsts = built.iter_mut().chain(outside.iter_mut());
        for ((j, fresh), first) in jobs.iter().zip(fresh).zip(firsts) {
            match (fresh, first.take()) {
                (Some(Ok(top)), _) | (None, Some(top)) => tops.push(top),
                // The body built before its rows were placed, so the gap is
                // a row the builder cannot state: without it the value leaks.
                (Some(Err(g)), Some(_)) => refuse_gap(g, j.module(), j.owner(), &mut r),
                (Some(Err(_)) | None, None) => {}
            }
        }
        fold_frames(
            program,
            &mut tops,
            own,
            &mut facts,
            &mut w.fns,
            &mut w.bodies,
        );
        init = tops.into_iter().next().filter(|_| filled);
    }
    // A worklist to a fixpoint. Each body is built, placed, and built again,
    // because the first build read the plan before the rows its own placement
    // adds; a row that reaches a generic declared release turns it again.
    // Measure: the instances not yet built, a finite set (the declared
    // releases times the types the program instantiates). A round turns only
    // after one that built at least one of them, since only a new body's
    // placement adds to `placed`.
    while dispatches {
        let mut again = crate::lowered(program, own, false);
        w.unresolved = Some(std::mem::take(&mut again.unresolved));
        let mut placed: Vec<Release> = Vec::new();
        for inst in &again.instances {
            // A given body adds no row, as a served one does not.
            if !had.insert(inst.spelling()) || inst.func.body.written().is_none() {
                continue;
            }
            w.fns.instance(inst);
            if let Ok(mut top) = build_in(program, inst, own, &own.proto, &w.fns, &mut names) {
                w.fns.number(&mut top);
                own.copied.extend(copied_types(&top));
                let mut ruled = std::mem::take(&mut own.ruled);
                ruled_types(&top, own, &mut ruled);
                own.ruled = ruled;
                let mut owned = std::mem::take(&mut own.owned);
                owned_types(&top, own, &mut owned);
                own.owned = owned;
                crate::world::add_callees(&top, &by_name, calls.entry(inst.func_id).or_default());
                let mut rows = Added::new();
                let frames = placements(&top, &own.state_callees);
                place_frames(
                    &top,
                    frames,
                    inst.func_id,
                    own,
                    &mut rows,
                    &mut touched,
                    &mut r.kernel,
                    trace,
                );
                as_declared(program, own, &w.fns, &mut names, &mut rows, &[]);
                for (f, rows) in rows {
                    placed.extend(rows.iter().cloned());
                    own.releases.entry(f).or_default().extend(rows);
                }
            }
            if !folds {
                continue;
            }
            let Ok(mut top) = build_in(program, inst, own, &own.proto, &w.fns, &mut names) else {
                continue;
            };
            let tops = std::slice::from_mut(&mut top);
            fold_frames(program, tops, own, &mut facts, &mut w.fns, &mut w.bodies);
        }
        dispatches = crate::dispatches_new(&placed, own, &by_name, &had);
    }
    w.calls.replace(calls);
    if folds {
        w.unreached = crate::world::unreached(program, w);
        w.constants = (init.as_ref())
            .map(|b| crate::decide::module_state(program, w, b))
            .unwrap_or_default();
    }
    w.facts = folds.then_some(facts);
    (w.refusals, w.typed) = (r.kernel, r.typed);
}

/// Whether the argument `a` is a lambda that the clause of its parameter `p` lets use no
/// module state, so the call lends it what it reads ([`Builder::lent_state`]).
fn lends_state(p: &vyrn_frontend::ast::Param, a: &Expr) -> bool {
    use vyrn_frontend::effects::Effect;
    let bars = |m: vyrn_frontend::effects::Effects| !m.has(Effect::ModuleState);
    matches!(a, Expr::Lambda { .. }) && p.most().is_some_and(bars)
}

/// The type of each value a row of `top` copies ([`copied`]), a lambda of it
/// captures or a turn of a `parallel` loop reads from outside, whose copy runs an
/// `impl Copy`. A copy of the lambda's function value copies what it captures, and a
/// worker gets a copy of what its turns read.
fn copied_types(top: &Body) -> Vec<Type> {
    fn frame(b: &Body, out: &mut Vec<Type>) {
        each_copied(b, &mut |i| {
            if !i.copies.is_empty() {
                out.push(i.ty.clone());
            }
        });
        let captured = |i: &&NameInfo| i.borrow_kind == Some(BorrowKind::Capture);
        let held = b.names.iter().filter(captured);
        out.extend((held.filter(|i| !i.copies.is_empty())).map(|i| i.ty.clone()));
        if b.names.iter().any(|i| !i.copies.is_empty()) {
            for (s, _) in rows(&b.stmts) {
                let St::Loop {
                    lanes: Some(at), ..
                } = s
                else {
                    continue;
                };
                let outline = crate::lanes::outline(b, *at);
                let read = outline.iter().flat_map(|o| &o.body.params);
                let read = read.map(|n| &b.names[n.index()]);
                out.extend((read.filter(|i| !i.copies.is_empty())).map(|i| i.ty.clone()));
            }
        }
        b.lambdas.iter().for_each(|l| frame(l, out));
    }
    let mut out = Vec::new();
    frame(top, &mut out);
    out
}

/// Adds to `out` the type of each name of `top` that is a generic record with a
/// `where` rule. A value enters such a type at a literal, a copy or a crossing, and
/// each gives a name the type, here or as a parameter of the body it is passed to.
fn ruled_types(top: &Body, own: &Ownership, out: &mut Vec<Type>) {
    let decls = own.proto.types();
    top.lambdas.iter().for_each(|l| ruled_types(l, own, out));
    for i in &top.names {
        let generic = matches!(i.ty, Type::App(..));
        if generic && vyrn_frontend::types::ruled(&i.ty, decls) && !out.contains(&i.ty) {
            out.push(i.ty.clone());
        }
    }
}

/// Adds to `out` the type of each name of `top` that owns a value whose release may run a generic
/// one: a temporary, a result nobody takes and what a store replaces have no row in
/// [`Ownership::releases`].
fn owned_types(top: &Body, own: &Ownership, out: &mut Vec<Type>) {
    top.lambdas.iter().for_each(|l| owned_types(l, own, out));
    for i in &top.names {
        let runs = i.releases && !i.runs.is_empty();
        if runs && own.proto.may_hold_generic_release(&i.ty) && !out.contains(&i.ty) {
            out.push(i.ty.clone());
        }
    }
}

/// One body `augment` builds: an instance, or a `test` or `bench` body.
#[derive(Clone, Copy)]
enum Job<'l, 'p> {
    Inst(&'l Instance<'p>),
    Outside(&'l crate::OutsideBody<'p>),
}

impl Job<'_, '_> {
    /// Whether the body is given ([`vyrn_frontend::ast::Body::Given`]).
    fn given(&self) -> bool {
        matches!(self, Job::Inst(i) if i.func.body.written().is_none())
    }

    /// The calls the worklist followed out of the body, each callee's solved
    /// parameters in name order, for [`Judgment::calls`].
    fn calls(&self) -> impl FnOnce() -> Calls + '_ {
        move || match self {
            Job::Inst(inst) => (inst.calls.iter())
                .map(|(c, s)| {
                    let mut s: Vec<(String, Bound)> = s.clone().into_iter().collect();
                    s.sort_by(|a, b| a.0.cmp(&b.0));
                    (c.as_str().into(), s)
                })
                .collect(),
            Job::Outside(_) => Vec::new(),
        }
    }

    /// The row the plan's tables and the call relation key the body by.
    fn id(&self) -> FnId {
        match self {
            Job::Inst(inst) => inst.func_id,
            Job::Outside(ob) => ob.id,
        }
    }

    /// The declared function the body is of.
    fn func(&self) -> Option<&vyrn_frontend::ast::Function> {
        match self {
            Job::Inst(inst) => Some(&inst.func),
            Job::Outside(_) => None,
        }
    }

    /// The name the effect judgment and a gap's refusal name the body by.
    fn owner(&self) -> &str {
        match self {
            Job::Inst(inst) => &inst.func.name,
            Job::Outside(ob) => &ob.name,
        }
    }

    fn module(&self) -> &Option<vyrn_frontend::ast::Name> {
        match self {
            Job::Inst(inst) => &inst.func.module,
            Job::Outside(_) => &None,
        }
    }

    /// Whether the typed judgment reads the body as written: every body but
    /// a generic instance.
    fn as_written(&self) -> bool {
        match self {
            Job::Inst(inst) => inst.subst.is_empty(),
            Job::Outside(_) => true,
        }
    }

    /// The body `body` of this job, as the fact judgment reads it; `none`
    /// is the empty substitution.
    fn built<'b>(&'b self, body: &'b Body, none: &'b BTreeMap<String, Bound>) -> Built<'b> {
        match self {
            Job::Inst(inst) => Built {
                decl: Some(inst.func_id),
                subst: &inst.subst,
                body,
            },
            Job::Outside(_) => Built {
                decl: None,
                subst: none,
                body,
            },
        }
    }

    /// The judgment memo's key. A `test` or `bench` body is keyed with its
    /// line too: a test added before it renumbers its `test@<i>` index.
    fn key(&self, memo: &vyrn_frontend::movecheck::Judgments<'_>) -> Option<JudgmentKey> {
        match self {
            Job::Inst(inst) => memo.key(inst.func.module.as_deref(), &inst.spelling()),
            Job::Outside(ob) => memo.key(None, &format!("{}@{}", ob.name, ob.line)),
        }
    }

    /// The expressions the body holds, the measure
    /// [`vyrn_frontend::par::in_parallel`] orders by.
    fn weight(&self) -> usize {
        match self {
            Job::Inst(inst) => inst.facts.exprs.len(),
            Job::Outside(ob) => ob.facts.exprs.len(),
        }
    }

    fn build(
        &self,
        program: &Program,
        own: &Ownership,
        fns: &Fns,
        names: &mut NameMemo,
    ) -> Result<Body, Gap> {
        match self {
            Job::Inst(inst) => {
                let _p = vyrn_frontend::prof::phase("placer: core::build");
                let inst = crate::walked(program, &own.record, inst);
                build_in(program, &inst, own, &own.proto, fns, names)
            }
            Job::Outside(ob) => {
                let _p = vyrn_frontend::prof::phase("placer: build_outside");
                outside_in(program, own, fns, names, ob)
            }
        }
    }
}

/// One body `augment` has not yet built or served: its memo key, and the
/// memo's answer for it.
struct Pending<'l, 'p> {
    job: Job<'l, 'p>,
    key: Option<JudgmentKey>,
    served: Option<(Option<JudgmentKey>, Cow<'l, Judgment>)>,
}

/// One body `augment` works on, in job order: the instances, then the `test`
/// and `bench` bodies.
struct JobState<'l, 'p> {
    job: Job<'l, 'p>,
    made: Made<'l>,
    /// What the memo keeps of the body ([`Kept`]), when it was judged.
    kept: Option<Kept>,
}

impl JobState<'_, '_> {
    /// The body's owner and core, when it built.
    fn built(&self) -> Option<(&str, &Body)> {
        match &self.made {
            Made::Built(_, Ok(b)) => Some((self.job.owner(), b)),
            _ => None,
        }
    }

    /// The body's owner and the frames the memo served, when it served any.
    fn answered(&self) -> Option<(&str, &[Walked])> {
        match &self.made {
            Made::Served(_, s) if !s.frames.is_empty() => Some((self.job.owner(), &s.frames[..])),
            _ => None,
        }
    }
}

/// One body `augment` built, or served out of the memo or a stored row.
enum Made<'l> {
    /// The memo's entry for it, taken out until `augment` puts it back, or
    /// its stored row ([`crate::stdrows::Given::serve`]), keyed only where
    /// a memo is armed.
    Served(Option<JudgmentKey>, Cow<'l, Judgment>),
    Built(Option<JudgmentKey>, Result<Body, Gap>),
}

/// What the memo keeps of a built body besides its refusals: its frames as
/// the effect judgment read them, and the judgment's answer for each.
type Kept = (Vec<Walked>, Vec<vyrn_frontend::own::StateRow>);

/// One body's entry out of the judgment memo, with its key. `Some` means the
/// body is neither built nor judged, unless the effect judgment answers its
/// frames otherwise than when it was recorded.
fn serve(
    memo: Option<&vyrn_frontend::movecheck::Judgments<'_>>,
    key: Option<&JudgmentKey>,
) -> Option<(JudgmentKey, Judgment)> {
    let key = key?;
    Some((key.clone(), memo?.take(key)?))
}

/// Records one body's refusals, `refused`, and its fact summary for every
/// body with a key. Serving skips placement too, which a host that armed the
/// memo does not read ([`movecheck::Judgments`]).
fn remember(
    memo: Option<&vyrn_frontend::movecheck::Judgments<'_>>,
    key: Option<JudgmentKey>,
    ((frames, state), calls): (Kept, impl FnOnce() -> Calls),
    refused: &[Refusal],
    summary: impl FnOnce() -> (
        Vec<vyrn_frontend::core::check::Fact>,
        Vec<vyrn_frontend::core::check::Carry>,
    ),
) {
    let (Some(memo), Some(key)) = (memo, key) else {
        return;
    };
    let verdict = refused.to_vec();
    let (summary, carries) = summary();
    memo.put(
        key,
        Judgment {
            verdict,
            frames,
            state,
            summary,
            carries,
            calls: calls(),
        },
    );
}

/// A [`Judgment::calls`] list.
type Calls = Vec<(vyrn_frontend::ast::Name, Vec<(String, Bound)>)>;

/// The memory report for one frame, read by the editor's memory hints: one row per source `let`, in line order. Every word
/// comes off the core: the type table says how the type is released, the
/// `let` whose the value is ([`NameInfo::not_owned`]), and the kernel what
/// took it and where the release stands.
fn report(
    body: &Body,
    owner: FnId,
    missing: &[crate::kernel::Missing],
    took: &[Option<crate::kernel::Took>],
    released: &[Option<Vec<String>>],
    own: &mut Ownership,
) {
    // The releases the kernel found owed, and the holes each walks around:
    // "reclaimed at block exit". A whole-value row counts whichever table
    // `place_frames` files it under (exit, edge, arm binder); a returned
    // `match` holds a value at one edge row per arm.
    let mut exits: QuickMap<Name, Vec<String>> = QuickMap::default();
    for m in missing {
        match m.kind {
            crate::kernel::MissingKind::Exit
            | crate::kernel::MissingKind::Edge { .. }
            | crate::kernel::MissingKind::ArmBinder { .. } => {
                exits.entry(m.name).or_insert_with(|| plan_holes(&m.holes));
            }
            // A sub-place row says nothing about the binding as a whole, and
            // a store row names a place that may be nobody's binding.
            crate::kernel::MissingKind::EdgePlace { .. }
            | crate::kernel::MissingKind::Store
            | crate::kernel::MissingKind::Drop => {}
        }
    }
    // Taken out and put back at the end, so `own` (whose type table holds
    // every declaration) is not copied per frame, which is per keystroke.
    let mut rows = std::mem::take(own.memory.entry(owner).or_default());
    let sp = body.speech();
    for (i, info) in body.names.iter().enumerate() {
        if !info.bound_by_let {
            continue;
        }
        // The first instance of a generic function answers for the source
        // `let`.
        if rows
            .iter()
            .any(|r| r.name == info.source && r.line == info.line)
        {
            continue;
        }
        let name = info.source.clone();
        let line = info.line;
        let took = took.get(i).and_then(|t| t.as_ref());
        let leaked = |text: String, reason: &'static str, heap: bool| MemoryRow {
            name: name.clone(),
            line,
            text,
            last_use: None,
            moved_into: None,
            bucket: Bucket::Leaked { reason, heap },
        };
        let row = match (&info.not_owned, took) {
            (Some(NotOwned::NoRelease { heap: false }), _) => leaked(
                format!(
                    "NOT reclaimed \u{2014} the type {} owns no heap",
                    sp.ty(&info.ty)
                ),
                "the type owns no heap",
                false,
            ),
            (Some(NotOwned::NoRelease { heap: true }), _) => leaked(
                format!(
                    "NOT reclaimed \u{2014} nothing releases the type {} yet",
                    sp.ty(&info.ty)
                ),
                "the type has no release rule",
                true,
            ),
            (Some(NotOwned::Borrow(what)), _) => leaked(
                format!("NOT reclaimed \u{2014} it is {what}"),
                "it names somebody else's value",
                true,
            ),
            (Some(NotOwned::Static), _) => MemoryRow {
                name,
                line,
                text: "static data \u{2014} nothing reclaims it, and nothing needs to".to_string(),
                last_use: None,
                moved_into: None,
                bucket: Bucket::Static,
            },
            // A must-use value handed to a builtin is disposed of, not moved.
            (Some(NotOwned::MustUse(l)), Some(t)) if t.builtin => MemoryRow {
                name,
                line,
                text: discharged(l, &sp),
                last_use: None,
                moved_into: None,
                bucket: Bucket::Discharged,
            },
            (_, Some(t)) if t.how == crate::kernel::TookHow::Drop => MemoryRow {
                name,
                line,
                text: format!("reclaimed by `drop` at line {}", t.line),
                last_use: Some(t.line),
                moved_into: None,
                bucket: Bucket::Dropped,
            },
            // A `return` is named "the return": it has no taker to look at.
            (_, Some(t)) => {
                let into = match t.how {
                    crate::kernel::TookHow::Return => "the return".to_string(),
                    _ => t.by.to_string(),
                };
                MemoryRow {
                    name,
                    line,
                    text: format!("moved at line {} into {into}", t.line),
                    last_use: Some(t.line),
                    moved_into: Some(into),
                    bucket: Bucket::Moved,
                }
            }
            // A program that reaches here discharges every must-use value,
            // and the discharging construct frees it.
            (Some(NotOwned::MustUse(l)), None) => MemoryRow {
                name,
                line,
                text: discharged(l, &sp),
                last_use: None,
                moved_into: None,
                bucket: Bucket::Discharged,
            },
            (None, None) => match (
                own.proto.release_kind(&info.ty),
                exits
                    .get(&Name(i as u32))
                    .cloned()
                    .or_else(|| released[i].as_deref().map(plan_holes)),
            ) {
                (Some(kind), Some(holes)) => MemoryRow {
                    name,
                    line,
                    text: reclaimed(&kind, &holes, &sp),
                    last_use: None,
                    moved_into: None,
                    bucket: Bucket::Reclaimed,
                },
                // Owned, and no release placed; the core states no reason.
                _ => leaked(
                    "NOT reclaimed \u{2014} nothing in this frame releases it".to_string(),
                    "nothing releases it here",
                    info.heap,
                ),
            },
        };
        rows.push(row);
    }
    rows.sort_by_key(|r| r.line);
    own.memory.insert(owner, rows);
}

/// The "reclaimed at block exit" sentence, with the places a `consume` took
/// out of the value, which the release walks around.
fn reclaimed(kind: &DropKind, holes: &[String], sp: &Speech) -> String {
    if holes.is_empty() {
        return format!("reclaimed at block exit \u{2014} {}", kind.words(sp));
    }
    let places = holes
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "reclaimed at block exit \u{2014} {}, except {places}, which a `consume` took",
        kind.words(sp)
    )
}

/// The must-use sentence: what the program wrote to discharge the value.
fn discharged(l: &Linear, sp: &Speech) -> String {
    format!(
        "discharged, not leaked \u{2014} `{}` declares `impl MustUse`, so it is handed on or \
         dropped on every path",
        sp.name(l.by.as_ref())
    )
}

/// The rows `augment` places, by owner, owners and each owner's rows in
/// placement order. A hash map's order differs between runs, and the worklist
/// reads the rows in this order (`crate::dispatches_new`).
type Added = Vec<(FnId, Vec<Release>)>;

/// The rows of `owner` in `added`, a new entry where it has none. The search
/// starts at the end: `augment` places a body's frames together, and only the
/// instances of one generic function share an owner.
fn rows_of(added: &mut Added, owner: FnId) -> &mut Vec<Release> {
    let at = match added.iter().rposition(|(f, _)| *f == owner) {
        Some(at) => at,
        None => {
            added.push((owner, Vec::new()));
            added.len() - 1
        }
    };
    &mut added[at].1
}

/// Whether one of `rows` calls a declared release.
fn owes(rows: &[Release]) -> bool {
    rows.iter().any(|r| matches!(r.kind, DropKind::Release(..)))
}

/// Whether a row `added` holds for `f` calls a declared release.
fn owes_release(added: &Added, f: FnId) -> bool {
    added.iter().any(|(g, rows)| *g == f && owes(rows))
}

/// Restates each declared-release row of a generic function at the type its
/// binding is written with. The placer reads an instance's body, and a row
/// is keyed by the function, so the first instance's type would stand for
/// every instance and the worklist would miss the others' releases. `built`
/// holds bodies already built as written; the rest are built here.
fn as_declared(
    program: &Program,
    own: &Ownership,
    fns: &Fns,
    names: &mut NameMemo,
    added: &mut Added,
    built: &[(FnId, Body)],
) {
    let generic =
        |f: &FnId| (program.functions.get(f.index())).is_some_and(|f| !f.type_params.is_empty());
    if !added.iter().any(|(f, rows)| generic(f) && owes(rows)) {
        return;
    }
    let written = own.proto.as_written();
    let fresh: Vec<(FnId, Body)> = crate::as_written(program, own, |id, _| {
        owes_release(added, id) && !built.iter().any(|(b, _)| *b == id)
    })
    .iter()
    .filter_map(|inst| {
        let top = build_in(program, inst, own, &written, fns, names).ok()?;
        Some((inst.func_id, top))
    })
    .collect();
    for (id, top) in built.iter().chain(&fresh) {
        let rows = added.iter_mut().find(|(f, _)| f == id);
        let Some((_, rows)) = rows.filter(|(_, rows)| owes(rows)) else {
            continue;
        };
        let mut tys: NodeMap<&Type> = NodeMap::default();
        for body in top.frames() {
            for n in &body.names {
                if let Some(b) = n.binding {
                    tys.insert(b, &n.ty);
                }
            }
        }
        for r in rows.iter_mut() {
            if let (DropKind::Release(_, ty), Some(t)) = (&mut r.kind, tys.get(&r.binding)) {
                *ty = (*t).clone();
            }
        }
    }
}

/// The kernel's placement of each frame of `top`, in frame order.
fn placements(
    top: &Body,
    state: &vyrn_frontend::own::StateCallees,
) -> Vec<Result<crate::kernel::Placement, Vec<Refusal>>> {
    let run = |body: &Body| {
        let _k = vyrn_frontend::prof::phase("placer: kernel::placement");
        crate::kernel::placement(body, state)
    };
    top.frames().into_iter().map(run).collect()
}

/// Places what one built body owes, frame by frame, from `placed`, its
/// [`placements`]. `owner` keys the plan's tables: the function, or the
/// `test` or `bench` body. A lambda frame is keyed by its enclosing body.
#[allow(clippy::too_many_arguments)]
fn place_frames(
    top: &Body,
    placed: Vec<Result<crate::kernel::Placement, Vec<Refusal>>>,
    owner: FnId,
    own: &mut Ownership,
    added: &mut Added,
    touched: &mut vyrn_frontend::hash::QuickSet<FnId>,
    refusals: &mut Vec<Refusal>,
    trace: bool,
) {
    // The rows the plan has for the owner and the rows added to it, by exit and
    // binding.
    let mut placed_at = None;
    for (body, placed) in top.frames().into_iter().zip(placed) {
        let crate::kernel::Placement {
            missing,
            took,
            released,
        } = match placed {
            Ok(m) => m,
            Err(rs) => {
                for r in rs {
                    if trace {
                        eprintln!("placer: refused: {}: {}", r.body, r.diagnostic.message);
                    }
                    // No placement repairs these. Every one the body earns is
                    // kept, so the driver can merge by binding and line.
                    refusals.push(r);
                }
                continue;
            }
        };
        let rp = vyrn_frontend::prof::phase("placer: report");
        report(body, owner, &missing, &took, &released, own);
        drop(rp);
        for m in missing {
            // A store's row is keyed by the store alone: its place may be no
            // binding of this frame, so it is handled before the name is read.
            if m.kind == MissingKind::Store {
                let fresh = (own.placed.stores)
                    .insert(m.site, m.holes.clone())
                    .is_none();
                if fresh {
                    if trace {
                        eprintln!("placer: {} store at {:?} releases", body.name, m.site);
                    }
                    touched.insert(owner);
                }
                continue;
            }
            if m.kind == MissingKind::Drop {
                if own.placed.drops.insert(m.site, m.holes.clone()).is_none() {
                    touched.insert(owner);
                }
                continue;
            }
            let info = &body.names[m.name.index()];
            let kind = own.proto.release_kind(&info.ty);
            if trace {
                eprintln!(
                    "placer: {} `{}` (line {}) {:?} at {:?} site {:?} kind {:?} holes {:?}",
                    body.name, info.source, info.line, m.kind, m.exit, m.site, kind, m.holes
                );
            }
            // A receiver a consumer borrowed out of ([`NameInfo::producer`]):
            // an argument temporary keyed by the producing node.
            if let Some(producer) = info.producer {
                let fresh = own.placed.producers.insert(producer);
                if fresh {
                    touched.insert(owner);
                }
                continue;
            }
            let Some(kind) = kind else {
                continue;
            };
            // Without a node to key the row by, the value would leak in silence.
            assert!(
                m.site != NodeId::NONE,
                "placer: `{}` (line {}) in `{}` ends where no row can release it",
                info.source,
                info.line,
                body.name
            );
            // An element hole (`.[]`) cannot be skipped: no row, and the
            // judgment refuses the name.
            if m.holes.iter().any(|h| h.contains("[]")) {
                continue;
            }
            let holes: Vec<String> = m
                .holes
                .iter()
                .map(|h| h.trim_start_matches('.').to_string())
                .collect();
            // A declared release takes the whole value, so a value with a
            // hole, which only its type's module takes apart, is walked.
            let kind = match kind {
                DropKind::Release(..) if !holes.is_empty() => DropKind::Deep(info.ty.clone()),
                kind => kind,
            };
            match m.kind {
                // Rule N: one edge of a join still holds what another took.
                // Keyed by name, so a loop variable qualifies.
                MissingKind::Edge { edge } => {
                    let rows = own.placed.edges.entry(m.site).or_default();
                    let row = EdgeRow {
                        name: info.source.clone(),
                        path: Vec::new(),
                        hides: info.hides,
                        edge,
                        holes,
                    };
                    if owe_edge(rows, row) {
                        touched.insert(owner);
                    }
                    continue;
                }
                // The sub-place one edge took, released on the other, spelled
                // `d.line`.
                MissingKind::EdgePlace { edge, path } => {
                    let rows = own.placed.edges.entry(m.site).or_default();
                    let row = EdgeRow {
                        name: info.source.clone(),
                        path: path.split('.').skip(1).map(str::to_string).collect(),
                        hides: info.hides,
                        edge,
                        holes: Vec::new(),
                    };
                    if owe_edge(rows, row) {
                        touched.insert(owner);
                    }
                    continue;
                }
                // The arm's unmoved payload binders, one entry each, with the
                // holes the arm left.
                MissingKind::ArmBinder { arm } => {
                    let rows = own.placed.arms.entry((m.site, arm)).or_default();
                    if !rows.iter().any(|(n, _)| *n == info.source) {
                        rows.push((info.source.clone(), holes));
                        touched.insert(owner);
                    }
                    continue;
                }
                MissingKind::Exit => {}
                MissingKind::Store | MissingKind::Drop => {
                    unreachable!("read above, keyed by the statement")
                }
            }
            // A field read's unnamed receiver is stated on the name
            // (`NameInfo::receiver`, `NameInfo::holes`), not as a row.
            if info.receiver.is_some() {
                continue;
            }
            // An owed release of a temporary has no row to key: the builder
            // states it (`Builder::discard`, `Builder::drop_receiver`,
            // `Builder::drop_since`, `Builder::leave_try`), so one found here
            // is a defect.
            let Some(binding) = info.binding else {
                panic!(
                    "placer: `{}` (line {}) in `{}` owes a release at {:?} and has no binding",
                    info.source, info.line, body.name, m.exit
                );
            };
            // A row the plan already placed here takes the kernel's hole set,
            // which is per path where the plan's is per binding.
            let key = (m.exit, m.site, binding);
            let planned = own.releases.get_mut(&owner);
            let (at, new) = placed_at.get_or_insert_with(|| {
                let index = |rows: &[Release]| {
                    let mut at = QuickMap::default();
                    for (i, r) in rows.iter().enumerate() {
                        at.entry((r.exit, r.site, r.binding)).or_insert(i);
                    }
                    at
                };
                let new = rows_of(added, owner);
                (index(planned.as_deref().map_or(&[], |r| r)), index(new))
            });
            if let Some(r) = planned.zip(at.get(&key)).map(|(rows, i)| &mut rows[*i]) {
                if trace {
                    eprintln!(
                        "placer: rewrite {} `{}` {:?} -> {:?}",
                        body.name, info.source, m.exit, holes
                    );
                }
                r.holes = Some(holes);
                touched.insert(owner);
                continue;
            }
            let added = rows_of(added, owner);
            if new.insert(key, added.len()).is_some() {
                continue;
            }
            added.push(Release {
                site: m.site,
                binding,
                name: info.source.clone(),
                kind: kind.clone(),
                exit: m.exit,
                line: info.line as u32,
                // The kernel's set at this exit, even when empty: `None`
                // would fall back to the binding's set, which is not per
                // path (`regexredux`'s early `Err` returns walk the whole
                // record).
                holes: Some(holes),
            });
        }
    }
}
