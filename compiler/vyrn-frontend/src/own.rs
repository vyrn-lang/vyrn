//! Whole-program ownership facts the emitters read: the release vocabulary
//! ([`Release`], [`Exit`], [`DropKind`]) and the editor's memory rows.
//! [`Owned`] answers what owns; the core's placer decides what is released
//! where. Nodes are keyed by [`NodeId`], which a clone keeps.

use crate::ast::{NodeMap, NodeSet};
use crate::hash::QuickMap;

use crate::ast::*;
use crate::declared::Owned;

/// Which exit runs a release step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Exit {
    /// The fall-through end of a block.
    Block,
    /// The temporary a `match`, `if let` or `for in` owns, keyed by the
    /// construct. No row exists where an arm hands the payload out.
    Scrutinee,
    /// Every frame the innermost loop's body opened.
    Break,
    /// The same frames as [`Exit::Break`].
    Continue,
    /// Every frame the function has open.
    Return,
    /// A propagating `?`, which releases what a `return` does.
    Try,
    /// A cancelled `await`, which releases what a `return` does, a must-use
    /// value included ([`crate::core::Cancel`]).
    Cancel,
}

/// One placed release: a binding, how it is reclaimed, and the exit that runs
/// it, in run order. The kind is unsubstituted; a reader of a generic instance
/// substitutes it.
#[derive(Debug, Clone)]
pub struct Release {
    /// The node the exit is at: a `Block`, the owning `match` / `if let` /
    /// `for in`, a `Stmt::Break` / `Continue` / `Return`, the value of a returned arm,
    /// or an `Expr::Try`.
    pub site: NodeId,
    /// The owning node: a `Stmt::Let`, a parameter, a pattern binder, a `for`
    /// body for its variable, or the construct for its temporary.
    pub binding: NodeId,
    pub name: String,
    pub kind: DropKind,
    pub exit: Exit,
    pub line: u32,
    /// The holes this row walks around at this exit, which may differ from the
    /// binding's set on another path. `None` means the binding's own set.
    pub holes: Option<Vec<String>>,
}

/// How a binding is reclaimed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DropKind {
    /// Frees the one block of an array of scalars or a String, which is an
    /// `Array<UInt8>` block at run time.
    FreeArr,
    /// Frees both backing buffers (keys and values).
    FreeMap,
    /// One call to `@__vyrn_stream_close`, which branches on the runtime
    /// variant tag, so every drop site stays straight-line.
    CloseStream,
    /// An aggregate holding heap in its places (a field, a slot, a payload, a
    /// capture block). The walk is the type, as for `copy`, and only the live
    /// variant of a payload is released.
    Deep(Type),
    /// A call to the flattened `release` a type declared by `impl Owned for T`,
    /// with the receiver type [`Owned::release_kind`] was asked about,
    /// unsubstituted. A generic `release` needs the type to pick its instance.
    Release(String, Type),
}

impl DropKind {
    /// Returns how this kind reclaims, in the words the LSP hover
    /// prints, as `sp` spells a type.
    pub fn words(&self, sp: &crate::ast::Speech) -> String {
        match self {
            DropKind::FreeArr => "freeing the array buffer".into(),
            DropKind::FreeMap => "freeing both map buffers".into(),
            DropKind::CloseStream => "closing the stream".into(),
            DropKind::Deep(ty) => format!("releasing what the {} holds", sp.ty(ty)),
            DropKind::Release(f, _) => format!("calling `{f}`"),
        }
    }
}

/// The `impl MustUse` row that gives a type its must-use obligation: handed
/// on by name, or released with `drop t`, which runs the type's release.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Linear {
    /// The type key that declared the row, which differs from the type asked
    /// about for `Array<Txn>`.
    pub by: std::borrow::Cow<'static, str>,
    /// Whether `by` has a copy: a type with a release and no `impl Copy` has
    /// none, as `Stream` has none.
    pub copies: bool,
}

/// One `let` binding and what happens to its value, for the editor's memory
/// hints. The core's placer writes it.
#[derive(Clone, Debug)]
pub struct MemoryRow {
    pub name: String,
    /// 1-based line of the `let`.
    pub line: usize,
    /// What happens to the value, in one line.
    pub text: String,
    /// The line of the move or `drop` that ends the value; `None` when it lives
    /// to block exit.
    pub last_use: Option<usize>,
    /// What took the value; `Some` exactly when it moved.
    pub moved_into: Option<String>,
    pub bucket: Bucket,
}

/// How a binding's value ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bucket {
    Reclaimed,
    Moved,
    Dropped,
    Static,
    Discharged,
    /// `reason` is the row without lines and names, so a corpus groups; `heap`
    /// is false for a scalar, which gets no editor hint.
    Leaked {
        reason: &'static str,
        heap: bool,
    },
}

#[derive(Clone, Default)]
pub struct Ownership {
    /// Per function, every `let` in source order and its fate, written by the
    /// placer. Empty without a placer and for a body the core does not lower.
    pub memory: QuickMap<FnId, Vec<MemoryRow>>,
    /// The table this analysis decided with, so an explicit `drop x` asks the
    /// same question as the automatic path.
    pub proto: Owned,
    /// Per function, every release step in run order, grouped by
    /// [`Release::site`].
    pub releases: QuickMap<FnId, Vec<Release>>,
    /// The names a call reads as a user projection
    /// ([`crate::project::place_names`]), which the core reads as element reads.
    pub place_names: crate::hash::QuickSet<String>,
    /// See [`crate::declared::ArgCaps`].
    pub arg_caps: crate::declared::ArgCaps,
    /// What the kernel decided over the placer's first build of each body,
    /// which every later build of this program writes down. Empty without a
    /// placer.
    pub placed: Placed,
    /// The checker's record this program is lowered against, which the
    /// core's builds and the emitters read a node's type off.
    pub record: std::sync::Arc<crate::checker::Recorded>,
    /// What the placer's effect judgment found each body's callees store
    /// into. Empty before `vyrn_lower::core::augment` holds its judgment.
    /// Kept after it, so a later `core::build` against this plan hoists what
    /// the placer's build hoisted.
    pub state_callees: StateCallees,
    /// The module-state `String` accumulators of the program the placer
    /// places (`vyrn_lower::append::global_append_candidates`). Empty before
    /// `augment`, and kept after it for the same reason.
    pub accumulators: std::collections::BTreeSet<String>,
    /// The type of each value a built body copies by an `impl Copy`, whose
    /// generic instances the lowering follows. Empty before `augment`.
    pub copied: Vec<Type>,
    /// The type of each value a name of a built body owns whose release may run a generic one. The
    /// lowering follows its instances, as those of [`Ownership::copied`].
    pub owned: Vec<Type>,
    /// The generic record types with a `where` rule the program holds values of, at
    /// the arguments it holds them at: the check of each is a function to build.
    pub ruled: Vec<Type>,
}

/// Per frame ([`crate::core::Body::id`]), each callee name that may store
/// into module state, with the globals it may store into. The kernel ends a
/// borrow of one of them at the call.
pub type StateCallees = QuickMap<FnId, StateRow>;

/// One frame's callees that may store into module state.
pub type StateRow = Vec<StateCall>;

/// What a call of one callee may store into module state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateCall {
    pub callee: crate::ast::Name,
    /// The globals the call may store into, by the callee or by a task that runs while
    /// it waits.
    pub stores: Vec<crate::ast::Name>,
    /// The globals the callee may store into itself.
    pub own: Vec<crate::ast::Name>,
    /// Per parameter of a callee that waits: whether it takes a function
    /// ([`crate::effects::Slot`]), and whether the callee may still read it once it
    /// waited. `None` where nobody knows, so it may read every one.
    pub held: Option<Vec<(bool, bool)>>,
}

/// One edge release.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeRow {
    /// The name as the source spells it.
    pub name: String,
    /// The fields down to the sub-place the edge owes, outermost first. Empty
    /// for the whole value.
    pub path: Vec<String>,
    /// Which binding of that name ([`crate::core::NameInfo::hides`]): an arm's
    /// binder may hide the one the edge owes.
    pub hides: u32,
    pub edge: u32,
    /// The holes the release walks around, spelled relative to the name
    /// (`Elem.1`).
    pub holes: Vec<String>,
}

/// The kernel's placement over a first build. The first build states no
/// release the kernel has not judged owed, so the judgment reports every one.
#[derive(Default, Clone, Debug)]
pub struct Placed {
    /// `(switch site, arm) -> [(binder, holes)]`: the payload binders still
    /// held where their arm ends.
    pub arms: QuickMap<(NodeId, u32), Vec<(String, Vec<String>)>>,
    /// Per join node, the releases one edge owes because another edge took
    /// the name. A sub-place row is spelled `d.line`.
    pub edges: NodeMap<Vec<EdgeRow>>,
    /// The store nodes the kernel found a held place at: the stores that
    /// release what they displace, with the holes each release walks around.
    pub stores: NodeMap<Vec<String>>,
    /// The written `drop` nodes whose path holds other holes than the
    /// binding's set, with the holes the release walks around there.
    pub drops: NodeMap<Vec<String>>,
    /// The nodes that produced a borrowed receiver still held, whose free
    /// rides as an argument-temporary drop.
    pub producers: NodeSet,
}

/// Analyses ownership across a whole program: the plan before the core's
/// placer (`vyrn_lower::analyze`) adds the release rows and the memory rows.
/// `record` is the checker's record of `program` as it stands.
pub fn analyze(program: &Program, record: std::sync::Arc<crate::checker::Recorded>) -> Ownership {
    let _p = crate::prof::phase("own: analyze_now");
    let ps = crate::prof::phase("own: Owned::new");
    let proto = Owned::new(program);
    drop(ps);
    Ownership {
        memory: QuickMap::default(),
        proto,
        // Only the placer writes release rows.
        releases: QuickMap::default(),
        place_names: crate::project::place_names(program),
        arg_caps: crate::declared::ArgCaps::new(program),
        placed: Placed::default(),
        record,
        state_callees: QuickMap::default(),
        copied: Vec::new(),
        owned: Vec::new(),
        ruled: Vec::new(),
        accumulators: Default::default(),
    }
}

/// Groups release steps by `(exit, site)`, each binding with its row's
/// [`Release::holes`], in run order.
pub fn placed(steps: &[Release]) -> QuickMap<(Exit, NodeId), Vec<(NodeId, Option<Vec<String>>)>> {
    let mut out: QuickMap<(Exit, NodeId), Vec<(NodeId, Option<Vec<String>>)>> = QuickMap::default();
    for r in steps {
        out.entry((r.exit, r.site))
            .or_default()
            .push((r.binding, r.holes.clone()));
    }
    out
}
