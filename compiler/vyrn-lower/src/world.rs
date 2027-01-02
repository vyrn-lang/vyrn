//! The World: one program's analysis as a value. [`analyze`] makes it, and
//! the pipeline's judgments and every emitter read it by reference. It holds
//! no `Rc` and no cell, so it is `Send + Sync`.

use std::collections::BTreeSet;
use vyrn_frontend::hash::{QuickMap, QuickSet};

use crate::model::Contracts;
use std::hash::Hash;
use std::sync::{Arc, OnceLock};

use vyrn_frontend::ast::{FnId, Function, Key, Name, Program, Type};
use vyrn_frontend::checker;
use vyrn_frontend::core::{rows, Body, Callee, Facts, Rhs, St, Target};
use vyrn_frontend::diagnostics::{Diagnostic, Severity};
use vyrn_frontend::effects::{atom, Effects};
use vyrn_frontend::loader::{RUNTIME_PREFIX, TASK_PREFIX};
use vyrn_frontend::movecheck::Refusal;
use vyrn_frontend::own::{self, Ownership};

#[derive(Default)]
pub struct World {
    /// The plan with the placer's release and memory rows, and the checker's
    /// record it was lowered against.
    pub ownership: Ownership,
    /// The core's answers per node. `None` for an analysis that feeds no
    /// emitter ([`vyrn_frontend::movecheck::emitting`]).
    pub facts: Option<Facts>,
    /// The function table: every function, instance and frame the analysis
    /// met, numbered as [`Fns`] says.
    pub(crate) fns: Fns,
    /// The call relation between source bodies ([`Program::source_id`]),
    /// which [`Rel::replace`] writes. A caller is the body a frame belongs
    /// to: every instance of a generic and every lambda frame count under the
    /// function's own row, a module-state initializer and a `where` predicate
    /// under their own. A callee is a [`Callee::Fn`] row or a declared release
    /// a name runs. A call through a value, an undispatched method and a
    /// projection resolve to no function, so they are no edge. A body the
    /// judgment memo serves is not built, so it has no edges.
    pub(crate) calls: Rel<FnId>,
    /// The read relation between source bodies and the name lookups their
    /// text makes ([`vyrn_frontend::checker::Recorded::reads`]), which
    /// [`Rel::replace`] writes: a declaration found, or a name missed in a
    /// scope. A reader is a [`Program::source_id`] row.
    pub(crate) reads: Rel<Key>,
    /// The core's bodies, which [`World::body_of`] serves. `None` under a
    /// name two bodies share. Empty when `facts` is `None`.
    pub(crate) bodies: QuickMap<FnId, Option<Stated>>,
    /// The kernel's hard refusals in the order the placer met them: a double
    /// free, a use after release, a join whose edges disagree, and a rule the
    /// core states about a construct it does lower.
    pub(crate) refusals: Vec<Refusal>,
    /// What the typed judgment refused, as `vyrn check` words it.
    pub(crate) typed: Vec<Diagnostic>,
    /// The instances the placer judged that carry a capability of the floor's,
    /// a `gen fn` left out: what [`crate::effects::reaches`] reads.
    pub(crate) reached: Vec<crate::effects::Reach>,
    /// The functions declared outside the root file whose effect set holds `alloc`, as the
    /// placer judged them, a body the judgment memo served included, with their file: what
    /// [`World::allocating_file`] answers.
    pub(crate) allocating: QuickMap<FnId, Arc<str>>,
    /// The functions that do nothing but allocate and return, as the effect judgment
    /// found them: no trap, no output and no module state. What [`crate::idle`] may
    /// leave out where nothing reads the result.
    pub(crate) quiet: QuickSet<FnId>,
    /// The module state that holds one constant for the whole run ([`crate::decide`]).
    pub(crate) constants: QuickMap<String, crate::decide::Const>,
    /// What a call into each frame the placer built may do, as the effect
    /// judgment found it: what [`World::state_use`] answers.
    pub(crate) state_uses: Arc<QuickMap<FnId, crate::effects::StateUse>>,
    /// The effects each declaration without a body states, by its linked name: an
    /// intrinsic's clause, and `extern` for a host import.
    pub(crate) stated_effects: Arc<QuickMap<Name, Effects>>,
    /// The `fn` types a call waits through, as the effect judgment found them:
    /// what [`World::waits_through`] answers.
    pub(crate) waiting_values: Vec<Type>,
    /// By declared function, what its result has at each key where an argument has it, as
    /// the fact judgment inferred it.
    pub(crate) passed: QuickMap<FnId, Vec<String>>,
    /// What every entry and every return of each directly called body
    /// states, made once from `bodies` when an emitter first decides one
    /// ([`World::summaries`]).
    summaries: OnceLock<crate::elide::Summaries>,
    /// Lazy like `summaries`, and read by a build that solves none.
    instances: OnceLock<Arc<crate::elide::Instances>>,
    /// The contracts every body shows ([`World::contracts`]).
    contracts: OnceLock<Contracts>,
    /// The declared result clause of each body that has one, which a body of
    /// a `proved` module reads in place of `summaries` ([`World::body_at`]).
    declared: OnceLock<crate::elide::Summaries>,
    /// The modules the manifest's `proved` key names ([`Program::proved`]).
    proved: std::collections::BTreeSet<Option<Name>>,
    /// Which builtins' copies of a container's items the join pass may read in place.
    pub(crate) walks: vyrn_frontend::proved::Walks,
    /// Whether a body's checks are decided. A generator's program keeps every
    /// one: it runs once, and proving them costs more than running them.
    decides: bool,
    /// Set where each loop is emitted as written ([`World::keep_loops`]).
    loops_kept: OnceLock<()>,
    /// The theorems a build may replace code by ([`Program::swaps`]).
    pub(crate) swaps: Vec<vyrn_frontend::ast::Swap>,
    /// Which of `swaps` this build proved, by its place there.
    pub(crate) shown: OnceLock<QuickSet<usize>>,
    /// Which side of each stands in the place of which ([`crate::join::rules`]).
    rules: OnceLock<crate::join::Rules>,
    /// The declared functions only a call can enter: none is `export`,
    /// `extern`, `gen`, `main`, synthesized, an `impl` method or derived
    /// function (two `$` in its spelling), or `std/runtime`'s, which the
    /// emitter calls by name, or has a type parameter or a `fn`-typed
    /// parameter. [`World::summaries`] keeps those whose every caller that may
    /// run it walks.
    private: QuickSet<FnId>,
    /// The declared functions that run only where a call names them: `private`'s, a generic
    /// one, and an `export` of a module whose unreached functions the load drops
    /// ([`Program::lazy`]). One that takes a function is here too. Neither side of a theorem is one, since a build may call it.
    pub(crate) called_only: QuickSet<FnId>,
    /// The parameters every call gives one constant ([`World::constant_args`]).
    constant_args: OnceLock<crate::constant_args::Fixed>,
    /// The functions no entry of the emitted module reaches over `calls`
    /// ([`unreached`]): what [`World::runs`] answers. Empty but on a host
    /// that folds facts and loaded std lazily.
    pub(crate) unreached: QuickSet<FnId>,
    /// What [`World::summaries`] infers record facts from besides the bodies
    /// ([`crate::elide::Records`]).
    records: crate::elide::Records,
    /// Whether a placed release named an instance the first lowering lacked.
    /// `reached` holds no such instance, so [`crate::effects::reaches`] judges
    /// the program as placed instead.
    pub(crate) late: bool,
    /// Where the placer's last lowering stopped ([`crate::Lowered::unresolved`]).
    /// A row placed after that lowering dispatches only to an instance it
    /// holds, so a lowering of the program as placed stops at the same calls.
    /// `None` where an armed judgment memo ended the placer before its
    /// fixpoint.
    pub unresolved: Option<Vec<crate::Unresolved>>,
}

/// One row of the World's function table.
#[derive(Debug)]
pub struct FnRow {
    /// The name the function is emitted and looked up under ([`crate::spell`]).
    pub name: vyrn_frontend::ast::Name,
    /// An instance of a generic: the generic's row and the type arguments,
    /// by parameter name in its order, as a call row's `solved` names them.
    pub generic: Option<(FnId, Vec<(String, vyrn_frontend::ast::Bound)>)>,
}

/// The function rows in [`FnId`] order: [`crate::Lowered::source`], then
/// each instance, then each lambda frame and the module state in the order
/// the placer's serial merge meets it ([`Fns::number`]). Deterministic, so
/// one program numbers alike on every run; no output is read in id order.
/// A worker reads the table and adds no row.
#[derive(Default)]
pub struct Fns {
    rows: Vec<FnRow>,
    /// The first row under each name. A non-generic instance and its frame
    /// are the function's own row.
    ids: QuickMap<vyrn_frontend::ast::Name, FnId>,
    /// The projections' rows ([`crate::Lowered::places`]). Two impls may
    /// declare a projection of one name, so a projection's body carries its
    /// row and no reader asks for one by name.
    places: Vec<FnId>,
}

impl Fns {
    /// The table of `lowered`: a row per [`crate::Lowered::source`] name,
    /// even where a projection shares a function's name, then a row per
    /// instance ([`Fns::instance`]).
    pub(crate) fn lowered(lowered: &crate::Lowered) -> Fns {
        let mut fns = Fns::default();
        for name in &lowered.source {
            fns.push(name.clone(), None);
        }
        for inst in &lowered.instances {
            fns.instance(inst);
        }
        fns.places = lowered.places.iter().map(|p| p.id).collect();
        fns
    }

    /// The first row named `name`.
    pub(crate) fn id(&self, name: &str) -> Option<FnId> {
        let id = self.ids.get(name).copied();
        debug_assert!(
            id.is_none_or(|id| !self.places.contains(&id)),
            "`{name}` asked a projection's row by name, which another impl's projection may share"
        );
        id
    }

    /// The first function `program` declares under `name`, with its row. The
    /// table must be `program`'s: its first rows are `program.functions`.
    pub(crate) fn declared<'p>(
        &self,
        program: &'p Program,
        name: &str,
    ) -> Option<(FnId, &'p Function)> {
        let id = *self.ids.get(name)?;
        let f = program.functions.get(id.index())?;
        debug_assert_eq!(f.name, name, "the function table is another program's");
        Some((id, f))
    }

    /// The function of `program` that row `id` is the body of, and the
    /// instance's type arguments: none for the function's own row. `None` for
    /// a projection, a test, a lambda frame or the module state. The table
    /// must be `program`'s.
    pub(crate) fn declaration(
        &self,
        program: &Program,
        id: FnId,
    ) -> Option<(FnId, &[(String, vyrn_frontend::ast::Bound)])> {
        let declared = program.functions.len();
        if id.index() < declared {
            return Some((id, &[]));
        }
        match &self.rows.get(id.index())?.generic {
            Some((g, args)) if g.index() < declared => Some((*g, args)),
            _ => None,
        }
    }

    /// The row named `name`, added when there is none.
    pub(crate) fn add(&mut self, name: &str) -> FnId {
        match self.id(name) {
            Some(id) => id,
            None => self.push(name.into(), None),
        }
    }

    /// The row of `inst`, added when there is none.
    pub(crate) fn instance(&mut self, inst: &crate::Instance) -> FnId {
        match self.instance_id(inst) {
            Some(id) => id,
            None => {
                let args = inst.func.type_params.iter().map(|tp| tp.name.clone());
                let named = args.zip(inst.type_args.iter().cloned()).collect();
                self.push(inst.spelling().as_ref().into(), Some((inst.func_id, named)))
            }
        }
    }

    /// The row of `inst`: its function's own row when it has no type
    /// arguments.
    pub(crate) fn instance_id(&self, inst: &crate::Instance) -> Option<FnId> {
        if inst.type_args.is_empty() {
            return Some(inst.func_id);
        }
        self.id(&inst.spelling())
    }

    /// Gives every frame of `top` without a row the row named as the frame
    /// ([`Fns::add`]), and returns each frame's row in [`Body::frames`]
    /// order. The serial merge calls it on every body a worker built.
    pub(crate) fn number(&mut self, top: &mut Body) -> Vec<FnId> {
        let mut ids = Vec::new();
        top.each_frame_mut(&mut |b| {
            ids.push(*b.id.get_or_insert_with(|| self.add(&b.name)));
        });
        // A lambda frame is spelled by its outer body, line and column. Two
        // projections inlined into one body could each bring a lambda at one
        // line and column from two files; the frames would then share a row,
        // and with it a body and its releases. No program reaches this: the
        // core states no body for a caller that inlines a lambda.
        debug_assert!(
            (1..ids.len()).all(|i| !ids[..i].contains(&ids[i])),
            "two frames of `{}` share a row",
            top.name
        );
        ids
    }

    fn push(
        &mut self,
        name: vyrn_frontend::ast::Name,
        generic: Option<(FnId, Vec<(String, vyrn_frontend::ast::Bound)>)>,
    ) -> FnId {
        let id = FnId::nth(self.rows.len());
        self.ids.entry(name.clone()).or_insert(id);
        self.rows.push(FnRow { name, generic });
        id
    }
}

/// A relation from function rows to keys of type `B`, indexed both ways.
/// `fwd[f]` lists the keys of row `f` in the order its writer gave them, each
/// once; `bwd` lists the rows holding a key in id order, each once.
/// [`Rel::replace`] is the only writer, so the two directions agree by
/// construction.
pub(crate) struct Rel<B> {
    fwd: Vec<Vec<B>>,
    bwd: QuickMap<B, Vec<FnId>>,
}

impl<B> Default for Rel<B> {
    fn default() -> Self {
        Rel {
            fwd: Vec::new(),
            bwd: QuickMap::default(),
        }
    }
}

impl<B: Clone + Eq + Hash> Rel<B> {
    /// Replaces the keys of every row in `rows` and the reverse entries with
    /// them, in one batch. A row absent from `rows` keeps its keys. Each list
    /// in `rows` holds a key once.
    pub(crate) fn replace(&mut self, rows: QuickMap<FnId, Vec<B>>) {
        let n = (rows.keys().map(|f| f.index() + 1).max().unwrap_or(0)).max(self.fwd.len());
        self.fwd.resize_with(n, Vec::new);
        let mut replaced = vec![false; n];
        // Sized for a first batch, which allocates each table once.
        let pairs = rows.values().map(Vec::len).sum();
        let mut touched = QuickSet::with_capacity_and_hasher(pairs, Default::default());
        self.bwd.reserve(pairs);
        for f in rows.keys() {
            replaced[f.index()] = true;
            touched.extend(std::mem::take(&mut self.fwd[f.index()]));
        }
        for b in &touched {
            if let Some(rs) = self.bwd.get_mut(b) {
                rs.retain(|r| !replaced[r.index()]);
            }
        }
        for (f, bs) in rows {
            for b in &bs {
                self.bwd.entry(b.clone()).or_default().push(f);
            }
            touched.extend(bs.iter().cloned());
            self.fwd[f.index()] = bs;
        }
        for b in touched {
            let Some(rs) = self.bwd.get_mut(&b) else {
                continue;
            };
            if rs.is_empty() {
                self.bwd.remove(&b);
            } else {
                rs.sort_unstable_by_key(|r| r.index());
            }
        }
        debug_assert!(self.inverts(), "a relation's directions disagree");
    }

    /// The keys of row `f`.
    pub(crate) fn of(&self, f: FnId) -> &[B] {
        self.fwd.get(f.index()).map_or(&[], Vec::as_slice)
    }

    /// The rows holding `key`.
    pub(crate) fn rows_of(&self, key: &B) -> &[FnId] {
        self.bwd.get(key).map_or(&[], Vec::as_slice)
    }

    /// Whether the directions list the same pairs and `bwd` is in id order.
    fn inverts(&self) -> bool {
        let pairs = self.fwd.iter().map(Vec::len).sum::<usize>();
        pairs == self.bwd.values().map(Vec::len).sum::<usize>()
            && (self.fwd.iter().enumerate()).all(|(f, bs)| {
                (bs.iter()).all(|b| {
                    self.rows_of(b)
                        .binary_search_by_key(&f, |r| r.index())
                        .is_ok()
                })
            })
    }
}

/// Appends to `out` each function a frame of `top` calls, in source order,
/// and each declared release a name of it runs, skipping one `out` holds.
/// `fns` resolves a release's name ([`crate::by_name`]).
pub(crate) fn add_callees(
    top: &Body,
    fns: &QuickMap<&str, (FnId, &Function)>,
    out: &mut Vec<FnId>,
) {
    let mut add = |g: FnId| {
        if !out.contains(&g) {
            out.push(g);
        }
    };
    for b in top.frames() {
        for (s, _) in rows(&b.stmts) {
            if let St::Let(_, Rhs::Call { kind, .. })
            | St::Do {
                rhs: Rhs::Call { kind, .. },
                ..
            } = s
            {
                if let Callee::Fn(g) = kind.run() {
                    add(g);
                }
            }
        }
        let runs = (b.names.iter()).flat_map(|i| i.runs.iter().chain(&i.copies));
        runs.filter_map(|r| fns.get(r.as_str()))
            .for_each(|(g, _)| add(*g));
    }
}

/// The functions of `program` no entry of its emitted module reaches over
/// `w`'s calls ([`World::callees`]). An entry is a function of a module
/// [`Program::lazy`] does not name, an `extern` or `export extern` function,
/// a function the emitter, a desugar or dispatch enters by its reserved
/// spelling ([`vyrn_frontend::loader::called_by_name`] but an impl method of a
/// protocol the program declares, and every one of
/// `std/runtime`; the run queue's only where the program [`World::waits`]), a
/// function a `fn` value may be ([`checker::StoredFnEffects::every_source`]),
/// and every row that is no function: a projection, a test, a bench, a
/// module-state initializer, a type's check, an instance, a lambda frame. A gen fn is none: it runs only
/// in its own load. Nor is a short function ([`vyrn_frontend::ast::short_name`]), which no
/// source declares. Where `program.lazy` is `None` every other function is an entry.
pub(crate) fn unreached(program: &Program, w: &World) -> QuickSet<FnId> {
    unreached_from(program, w, |_| true)
}

/// [`unreached`], where a function of a module `lazy` does not name is an
/// entry only when `enters` holds for it.
fn unreached_from(
    program: &Program,
    w: &World,
    enters: impl Fn(&Function) -> bool,
) -> QuickSet<FnId> {
    if program.lazy.is_none() && !program.functions.iter().any(Function::is_short) {
        return QuickSet::default();
    }
    let lazy = |m: &Option<Name>| {
        let of = |k: &Name| (program.lazy.as_ref()).is_some_and(|l| l.contains(k.as_str()));
        m.as_ref().is_some_and(of)
    };
    let fns = program.functions.len();
    let queued = w.waits(program);
    // A member of a protocol the program declares runs from a call alone: only a
    // prelude protocol's is entered with no call that names it.
    let declared: Vec<&str> = (program.protocols.iter())
        .map(|p| p.name.as_str())
        .filter(|p| {
            vyrn_frontend::prelude::PROTOCOLS
                .iter()
                .all(|of| of.name != *p)
        })
        .collect();
    let called =
        |n: &str| (declared.iter()).any(|p| n.strip_prefix(p).is_some_and(|m| m.starts_with('$')));
    let reserved = |n: &str| {
        (n.starts_with(RUNTIME_PREFIX) || (vyrn_frontend::loader::called_by_name(n) && !called(n)))
            && (queued || !n.starts_with(TASK_PREFIX))
    };
    let gen = |f: &Function| f.is_gen && program.lazy.is_some();
    let entry = |f: &Function| {
        (!gen(f) && !f.is_short() && ((!lazy(&f.module) && enters(f)) || reserved(&f.name)))
            || f.is_extern
            || f.is_export_extern
    };
    // A build may put a call of either side of a theorem anywhere, so both run.
    let swapped = (program.swaps.iter())
        .flat_map(|s| s.sides)
        .filter(|s| enters(&program.functions[s.index()]));
    // Where a load emits, only what no run reaches is given
    // (`vyrn_frontend::loader::parse_reached`), so what calls or stores such a
    // function never runs: a union's member over a case's.
    let given = (0..fns)
        .filter(|&i| program.functions[i].body.written().is_none())
        .filter(|_| vyrn_frontend::movecheck::emitting());
    let given = w.callers_closure(given.map(FnId::nth));
    let mut work: Vec<FnId> = (0..fns)
        .filter(|&i| entry(&program.functions[i]) && !given[i])
        .map(FnId::nth)
        .collect();
    work.extend((fns..w.fns.rows.len()).map(FnId::nth));
    work.extend(swapped.filter(|s| !given[s.index()]));
    let stored = &w.ownership.record.stored;
    work.extend(
        stored
            .every_source()
            .filter_map(|s| w.fn_id(s.named.as_deref()?))
            .filter(|f| !given[f.index()]),
    );
    // Each row's callees are pushed once, so the walk ends.
    let mut seen = vec![false; w.fns.rows.len()];
    while let Some(f) = work.pop() {
        if !std::mem::replace(&mut seen[f.index()], true) {
            work.extend(w.callees(f));
        }
    }
    (0..fns).filter(|&i| !seen[i]).map(FnId::nth).collect()
}

/// One body with its check rows stated, and the same body decided
/// (`elide::decide`) when an emitter first reads it, so `vyrn check` decides
/// none of these; it walks its own copy of a body with a group of stores.
pub(crate) struct Stated {
    pub(crate) body: Body,
    pub(crate) decided: OnceLock<Body>,
    /// The decided body with its loops joined ([`crate::join`]), `None` where none is.
    pub(crate) emitted: OnceLock<Option<Body>>,
    /// Whether a call of the body may trap ([`crate::verdict::call_traps`]).
    pub(crate) traps: OnceLock<bool>,
    /// The cases of the body's `proof` block, empty for a body that states
    /// a quantifier and none; `None` for a body with neither.
    pub(crate) cases: Option<Vec<vyrn_frontend::ast::ProofCase>>,
    /// The run-time checks the body's proof covers ([`crate::vcgen::covered`]).
    pub(crate) covered: OnceLock<Vec<vyrn_frontend::core::check::Site>>,
}

const _: () = {
    const fn crosses_threads<T: Send + Sync>() {}
    crosses_threads::<World>()
};

impl World {
    /// The World of `program`'s `ownership`, with the read relation of its
    /// checker's record.
    pub(crate) fn new(program: &Program, ownership: Ownership) -> World {
        let mut rows: QuickMap<FnId, Vec<Key>> = QuickMap::default();
        for (body, k) in &ownership.record.reads {
            let ks = rows.entry(program.source_id(*body)).or_default();
            if !ks.contains(k) {
                ks.push(k.clone());
            }
        }
        let decls = ownership.proto.types();
        let fn_param = |p: &vyrn_frontend::ast::Param| {
            matches!(&*vyrn_frontend::types::resolved(&p.ty, decls), Type::Fn(..))
        };
        let called = |f: &Function| {
            !(f.is_extern
                || f.is_export_extern
                || f.is_gen
                || f.line == 0
                || f.name == "main"
                || f.name.starts_with(RUNTIME_PREFIX)
                || vyrn_frontend::types::impl_method_member(&f.name).is_some())
        };
        let dropped = |f: &Function| {
            (f.module.as_ref().zip(program.lazy.as_ref())).is_some_and(|(m, l)| l.contains(&**m))
        };
        let (mut private, mut called_only) = (QuickSet::default(), QuickSet::default());
        for (i, f) in program.functions.iter().enumerate() {
            let of_module = !f.exported && f.type_params.is_empty();
            let named =
                (!f.exported || dropped(f)) && !vyrn_frontend::loader::called_by_name(&f.name);
            if !(of_module || named) || !called(f) {
                continue;
            }
            if of_module && !f.params.iter().any(fn_param) {
                private.insert(FnId::nth(i));
            }
            if named {
                called_only.insert(FnId::nth(i));
            }
        }
        for side in program.swaps.iter().flat_map(|s| s.sides) {
            called_only.remove(&side);
        }
        fn sig(f: &Function) -> impl Iterator<Item = &Type> + '_ {
            (f.params.iter().map(|p| &p.ty)).chain(std::iter::once(&f.ret))
        }
        let prelude_types: Vec<Type> = (vyrn_frontend::prelude::type_decls().iter())
            .map(|d| Type::Named(d.name.clone().into()))
            .collect();
        let externs = (program.functions.iter()).filter(|f| f.is_extern || f.is_export_extern);
        let roots = (vyrn_frontend::prelude::all().flat_map(sig))
            .chain(externs.flat_map(sig))
            .chain(&prelude_types);
        let coercions = &ownership.record.coercions;
        let records = crate::elide::Records::new(program, roots, decls, coercions);
        let mut world = World {
            ownership,
            private,
            called_only,
            records,
            proved: program.proved.clone(),
            walks: vyrn_frontend::proved::Walks::of(program),
            stated_effects: Arc::new(
                (program.functions.iter().chain(program.intrinsics()))
                    .filter_map(|f| Some((f.name.clone(), crate::effects::declared(f)?)))
                    .collect(),
            ),
            decides: crate::core::decides() && !program.host.gen,
            loops_kept: OnceLock::new(),
            swaps: program.swaps.clone(),
            ..World::default()
        };
        world.reads.replace(rows);
        world
    }

    /// The id of the function emitted under `name`: [`crate::spell`] of the
    /// instance (`max<Int64>`, `main@lambda:26:13`, `test@1`, or the empty
    /// name for module state), or a function's own name. A reader outside
    /// the World looks a name up once, here.
    pub fn fn_id(&self, name: &str) -> Option<FnId> {
        self.fns.id(name)
    }

    /// The function table's rows, the row of `id` at [`FnId::index`].
    pub fn fn_rows(&self) -> &[FnRow] {
        &self.fns.rows
    }

    /// The core's body for the function emitted under `name` ([`World::fn_id`]).
    /// `None` for a gap and for a name two bodies share; a reader then walks
    /// the source.
    pub fn body_of(&self, name: &str) -> Option<&Body> {
        self.body_at(self.fn_id(name)?)
    }

    /// Emits each loop as written: a debugger shows an array that a joined loop
    /// has not.
    pub fn keep_loops(&self) {
        self.loops_kept.get_or_init(|| ());
    }

    /// The body an emitter writes for the function emitted under `name`: the decided
    /// one ([`World::body_of`]), less what the arguments of every call rule out
    /// ([`crate::constant_args`]), with its loops joined ([`crate::join`]). What is said of a
    /// function, such as whether it may trap, reads the decided one, so it does not change
    /// with the calls.
    pub fn emitted_of(&self, name: &str) -> Option<&Body> {
        self.emitted_at(self.fn_id(name)?)
    }

    /// [`World::emitted_of`] for the function table's row `id`.
    pub fn emitted_at(&self, id: FnId) -> Option<&Body> {
        let decided = self.body_at(id)?;
        if !self.decides || self.facts.is_none() || self.loops_kept.get().is_some() {
            return Some(decided);
        }
        let s = self.bodies.get(&id)?.as_ref()?;
        let new = (s.emitted).get_or_init(|| {
            let Some(of) = self.constant_args().get(&id) else {
                return crate::join::joined(decided, self);
            };
            let mut body = decided.clone();
            let given = crate::decide::Known::start(self, &body, of);
            crate::idle::leave_out_given(self, &mut body, given);
            Some(crate::join::joined(&body, self).unwrap_or(body))
        });
        Some(new.as_ref().unwrap_or(decided))
    }

    /// What the proved theorems let a build put in the place of what.
    pub(crate) fn rules(&self) -> &crate::join::Rules {
        self.rules.get_or_init(|| crate::join::rules(self))
    }

    /// Whether the core built `f`, or an instance of it.
    pub(crate) fn has_body(&self, f: FnId) -> bool {
        let of = |r: &FnRow| r.generic.as_ref().is_some_and(|(g, _)| *g == f);
        self.bodies.contains_key(&f) || self.fns.rows.iter().any(of)
    }

    /// Whether this build proved `swaps[i]`.
    pub(crate) fn proved_swap(&self, i: usize) -> bool {
        self.swaps[i].proved || self.shown.get().is_some_and(|s| s.contains(&i))
    }

    /// Decides the body of each of `fs` ([`World::body_of`]) on every thread.
    /// When an undecided body no manifest proves reads the summaries, they
    /// are solved first, on this thread, so their solve has every worker:
    /// the first body to read them would solve them while the others wait.
    pub fn decide(&self, fs: &[&vyrn_frontend::ast::Function]) {
        let undecided = |f: &&vyrn_frontend::ast::Function| {
            (self
                .fn_id(&f.name)
                .and_then(|id| self.bodies.get(&id)?.as_ref()))
            .is_some_and(|s| s.decided.get().is_none() && !self.proves(&s.body))
        };
        if self.decides && fs.iter().any(undecided) {
            self.summaries();
        }
        let weight = |f: &&vyrn_frontend::ast::Function| f.block().stmts.len();
        vyrn_frontend::par::in_parallel(fs, weight, || (), |(), f| _ = self.emitted_of(&f.name));
    }

    /// [`World::body_of`] for the function table's row `id`. A body of a
    /// module the manifest proves is decided by the demanded walk, which the
    /// typed judgment refuses its kept rows by ([`crate::elide::demanded`]).
    pub fn body_at(&self, id: FnId) -> Option<&Body> {
        let s = self.bodies.get(&id)?.as_ref()?;
        if !self.decides {
            return Some(&s.body);
        }
        Some(s.decided.get_or_init(|| {
            let mut body = if self.proves(&s.body) {
                let mut body = s.body.clone();
                let declared = self.declared();
                let decls = self.ownership.proto.types();
                body.each_frame_mut(&mut |f| _ = crate::elide::demanded(f, decls, declared));
                body
            } else {
                let sums = self.summaries();
                sums.decided(id).unwrap_or_else(|| {
                    let mut body = s.body.clone();
                    crate::elide::decide(&mut body, self.ownership.proto.types(), sums);
                    body
                })
            };
            // An analysis that feeds no emitter has no whole program to prove
            // the contracts of, so an editor shows what the walk removed.
            if self.facts.is_some() {
                self.keep_unproved(&mut body);
            }
            // What the body's own proof shows holds whatever that one finds.
            crate::vcgen::mark(&mut body, self.covered(s));
            if self.facts.is_some() {
                crate::idle::leave_out(self, &mut body);
            }
            body
        }))
    }

    /// The parameters every call gives one constant, and that constant.
    pub(crate) fn constant_args(&self) -> &crate::constant_args::Fixed {
        self.constant_args.get_or_init(|| {
            let _p = vyrn_frontend::prof::phase("constant arguments");
            crate::constant_args::fixed(self)
        })
    }

    /// What reads the program's constants.
    pub(crate) fn decider(&self) -> crate::decide::Decide<'_> {
        crate::decide::Decide {
            ask: None,
            world: self,
            state: &self.constants,
        }
    }

    /// Keeps each check the walk removed from `body` that the logic kernel
    /// does not prove a run never fails ([`crate::vcgen::removed`]).
    ///
    /// Where no one proof shows all of them, each part is proved with every
    /// other check run, down to a check alone. Sound by induction on a run's
    /// steps: the first check that would fail comes after ones that held, and
    /// those are all its part's proof assumes. Past [`CAPS`] proofs that ended
    /// at a cap, every check still open is kept.
    pub fn keep_unproved(&self, body: &mut Body) {
        let types = self.ownership.proto.types();
        let contracts = self.contracts();
        let mut lost = Vec::new();
        for frame in body.frames() {
            let mut caps = 0;
            // The rows of the first are every one the walk removed.
            let mut parts = vec![None];
            while let Some(part) = parts.pop() {
                if caps > CAPS {
                    lost.extend(part.into_iter().flatten());
                    continue;
                }
                let size = part.as_ref().map_or(usize::MAX, Vec::len);
                let alone = part.map(|part: Vec<_>| {
                    let mut alone = frame.clone();
                    alone.keep_checks(|c| !part.contains(&c.site));
                    alone
                });
                let asked = alone.as_ref().unwrap_or(frame);
                let left = crate::vcgen::removed(asked, types, contracts, alone.is_some());
                caps += usize::from(left.capped);
                lost.extend(left.failed.iter().copied());
                let mut open = left.open;
                // What failed may be a row outside the part: asking the same
                // part again would answer the same.
                let same = open.len() >= size;
                // With what failed run, the rest may show all of it.
                match open.len() {
                    0 => {}
                    1 if left.failed.is_empty() => lost.append(&mut open),
                    1 if same => lost.append(&mut open),
                    _ if !left.failed.is_empty() && !same => parts.push(Some(open)),
                    n => {
                        parts.push(Some(open.split_off(n / 2)));
                        parts.push(Some(open));
                    }
                }
            }
        }
        body.keep_checks(|c| lost.contains(&c.site));
    }

    /// How many check rows a build leaves out of row `id`'s body, where the
    /// logic kernel proves the whole body never traps with each of them left
    /// out and every kept one run ([`World::keep_unproved`]). `None` where it
    /// leaves out none, or a `proof` block covers the body.
    pub fn whole(&self, id: FnId) -> Option<usize> {
        let s = self.bodies.get(&id)?.as_ref()?;
        let removed = self.body_at(id)?.checks_removed();
        (removed > 0 && self.facts.is_some() && s.cases.is_none()).then_some(removed)
    }

    /// The [`crate::elide::Summaries::contracts`] every body shows: each
    /// record invariant where a record the body wrote leaves it, and each
    /// callee's entry facts at its calls, under what the body assumes (the
    /// invariants where a record arrives, its own entry facts where it
    /// starts) ([`crate::vcgen::obliged`]). A body that fails
    /// drops each contract it fails to show under all the others, and one
    /// the model cannot read, or whose proofs keep ending past a cap, drops
    /// every one still open. Sound by induction on a run's steps: a record a
    /// step reads was handed on by an earlier step that showed it, and a
    /// body's entry facts were shown by the call that entered it. Empty
    /// where a body that runs may be missing.
    pub fn contracts(&self) -> &Contracts {
        self.contracts.get_or_init(|| {
            let _p = vyrn_frontend::prof::phase("vcgen: contracts");
            let mut kept = self.summaries().contracts();
            // The lengths a type's own rule states equal hold of each value
            // the walk reads, so its proofs state them too.
            for (name, decl) in self.ownership.proto.types() {
                let rule = decl.predicate.as_deref();
                let pairs = rule.map(vyrn_frontend::types::predicate_equal_lengths);
                for (a, b) in pairs.into_iter().flatten() {
                    kept.of
                        .entry(name.clone())
                        .or_default()
                        .extend(equal_lengths(&a, &b));
                }
            }
            for facts in kept.of.values_mut() {
                *facts = crate::elide::strongest(std::mem::take(facts));
            }
            // A body's returns show the facts of the row it names, which for
            // a generic function is an instance's: a row whose body names
            // another shows nothing, so it states nothing.
            kept.post.retain(|f, _| {
                let body = self.bodies.get(f).and_then(Option::as_ref);
                body.is_some_and(|s| s.body.id == Some(*f))
            });
            kept.keeps.retain(|f, _| {
                let body = self.bodies.get(f).and_then(Option::as_ref);
                body.is_some_and(|s| s.body.id == Some(*f))
            });
            if self.bodies.values().any(Option::is_none) {
                return Contracts::default();
            }
            if kept.is_empty()
                && kept.pre.is_empty()
                && kept.post.is_empty()
                && kept.keeps.is_empty()
            {
                return Contracts {
                    states: kept.states,
                    instances: kept.instances,
                    ..Default::default()
                };
            }
            kept.steady = (kept.post.iter())
                .filter_map(|(f, (post, _))| Some((*f, post, self.bodies.get(f)?.as_ref()?)))
                .flat_map(|(f, post, s)| {
                    let of = crate::model::steady(&s.body, post);
                    of.into_iter().map(move |k| (f, k))
                })
                .collect();
            let types = self.ownership.proto.types();
            let mut ids: Vec<FnId> = (self.bodies.keys())
                .filter(|f| !self.unreached.contains(f))
                .copied()
                .collect();
            ids.sort_by_key(|f| f.index());
            kept.group = self.groups(&ids);
            // The declarations each body mentions and the bodies its calls run,
            // `true` for one of its own recursion group.
            let mut uses: QuickMap<FnId, Uses> = QuickMap::default();
            for &id in &ids {
                let Some(Some(s)) = self.bodies.get(&id) else {
                    continue;
                };
                // A lambda's rows count as its function's, which shows them
                // beside its own.
                let of = uses.entry(id).or_default();
                for n in s.body.frames().flat_map(|b| &b.names) {
                    mentions(&n.ty, types, &mut of.decls);
                }
                for (st, _) in s.body.frames().flat_map(|b| rows(&b.stmts)) {
                    let (St::Let(_, rhs) | St::Do { rhs, .. }) = st else {
                        continue;
                    };
                    let Some(g) = kept.runs(rhs) else { continue };
                    if of.calls.iter().all(|(f, _)| *f != g) {
                        let group = kept.group.get(&g);
                        let within = group.is_some() && kept.group.get(&id) == group;
                        of.calls.push((g, within));
                    }
                }
            }
            // What each body shows, by contract.
            let shown_by = |id: FnId, kept: &Contracts| -> Vec<Item> {
                let Some(of) = uses.get(&id) else {
                    return Vec::new();
                };
                let decls = (of.decls.iter())
                    .filter_map(|d| Some((kept.of.get(d)?, d)))
                    .flat_map(|(fs, d)| fs.iter().map(|f| Item::Invariant(d.clone(), f.clone())));
                let mut shows: Vec<Item> = decls.chain(Item::posts(kept, id)).collect();
                for (g, _) in &of.calls {
                    shows.extend(Item::entries(kept, *g));
                }
                shows
            };
            // Whether body `id` assumes contract `item` where it holds.
            let assumes = |id: FnId, item: &Item| {
                uses.get(&id).is_some_and(|of| match item {
                    Item::Invariant(d, _) => of.decls.contains(d),
                    Item::Entry(f, _) => *f == id,
                    Item::Post(f, ..) | Item::Keep(f, _) => of.calls.contains(&(*f, false)),
                })
            };
            // The first claim of each body rests on no other's answer, so
            // every thread proves them before the loop reads them.
            vyrn_frontend::par::in_parallel(
                &ids,
                |id| match self.bodies.get(id) {
                    Some(Some(s)) => s.body.stmts.len(),
                    _ => 0,
                },
                || (),
                |(), id| {
                    if let Some(Some(s)) = self.bodies.get(id) {
                        if !shown_by(*id, &kept).is_empty() {
                            let mode = crate::model::Mode::Wraps;
                            crate::vcgen::obliged(&s.body, types, &kept, &kept, mode, false);
                        }
                    }
                },
            );
            // Whether each body's last proof stands: it does until a
            // contract it assumed drops.
            let mut stands: QuickMap<FnId, bool> = QuickMap::default();
            loop {
                let mut changed = false;
                for &id in &ids {
                    if stands.get(&id) == Some(&true) {
                        continue;
                    }
                    stands.insert(id, true);
                    let shows = shown_by(id, &kept);
                    if shows.is_empty() {
                        continue;
                    }
                    let Some(Some(s)) = self.bodies.get(&id) else {
                        continue;
                    };
                    use crate::model::Mode;
                    use crate::vcgen::{Goal, Owed};
                    let owed = |under: &Contracts, shows: &Contracts, mode| {
                        let part = !std::ptr::eq(shows, &kept);
                        crate::vcgen::obliged(&s.body, types, under, shows, mode, part)
                    };
                    // Those of `items`, which `shows` holds, that state one of
                    // the goals `open` of the proof that `under` shows them.
                    // None where the goals of each alone are not together the
                    // proof's own: one it cannot place may be any item's.
                    let stating = |items: &[Item],
                                   open: &[Goal],
                                   under: &Contracts,
                                   shows: &Contracts,
                                   mode| {
                        let owes = |shows: &Contracts| {
                            crate::vcgen::owes(&s.body, types, under, shows, mode)
                        };
                        let each: Vec<Vec<Goal>> = (items.iter())
                            .map(|i| owes(&Item::only(std::slice::from_ref(i), &kept)))
                            .collect();
                        if !crate::vcgen::same_goals(&owes(shows), &each) {
                            return Vec::new();
                        }
                        let of = items.iter().zip(&each);
                        of.filter(|(_, goals)| goals.iter().any(|g| open.contains(g)))
                            .map(|(i, _)| i.clone())
                            .collect::<Vec<Item>>()
                    };
                    // Exact sums and masks of every width cost each proof
                    // more, so only a fact nothing else shows reads them.
                    let exactly = |items: Vec<Item>| -> Vec<Item> {
                        let mode = Mode::WrapsAll;
                        let exact = |shows: &Contracts| owed(&kept, shows, mode);
                        let these = Item::only(&items, &kept);
                        match exact(&these) {
                            Owed::Shown => return Vec::new(),
                            Owed::But(open) => {
                                let open = stating(&items, &open, &kept, &these, mode);
                                if !open.is_empty() {
                                    return open;
                                }
                            }
                            Owed::Open | Owed::Capped(_) => {}
                        }
                        match items.len() {
                            1 => items,
                            _ => (items.into_iter())
                                .filter(|i| {
                                    let one = Item::only(std::slice::from_ref(i), &kept);
                                    exact(&one) != Owed::Shown
                                })
                                .collect(),
                        }
                    };
                    let mut unread = 0;
                    let mut lost = Vec::new();
                    let mut groups = Vec::new();
                    // Takes those of `group` that state one of `open` out of it
                    // where all else a body owes fails to show them.
                    let without = |group: &mut Vec<Item>,
                                   open: &[Goal],
                                   under: &Contracts,
                                   shows: &Contracts| {
                        let open = match open.is_empty() {
                            true => Vec::new(),
                            false => stating(group, open, under, shows, Mode::Wraps),
                        };
                        group.retain(|i| !open.contains(i));
                        open
                    };
                    let mut group = shows;
                    match owed(&kept, &kept, Mode::Wraps) {
                        Owed::Shown => continue,
                        Owed::But(open) => {
                            let open = without(&mut group, &open, &kept, &kept);
                            if !open.is_empty() {
                                group.clear();
                                lost.extend(exactly(open));
                            }
                        }
                        Owed::Open => {}
                        Owed::Capped(open) => {
                            unread += 1;
                            lost.extend(without(&mut group, &open, &kept, &kept));
                        }
                    }
                    groups.push((group, false));
                    while let Some((mut group, mut failed)) = groups.pop() {
                        if group.is_empty() {
                            continue;
                        }
                        // A part reads less of the body, so it may end where
                        // the whole is past a cap; a body whose parts are past
                        // it too would cost the search the cap exists to end.
                        if unread > UNREAD {
                            lost.append(&mut group);
                            continue;
                        }
                        // Most hold under nothing but themselves, which is
                        // the quicker proof, and only the rest need more. One
                        // that failed so among others fails so without them.
                        if !failed {
                            let these = Item::only(&group, &kept);
                            match owed(&these, &these, Mode::Wraps) {
                                Owed::Shown => continue,
                                Owed::But(open) => {
                                    let open = without(&mut group, &open, &these, &these);
                                    failed = !open.is_empty();
                                    if failed {
                                        group = open;
                                    }
                                }
                                Owed::Open => {}
                                Owed::Capped(_) => {
                                    unread += 1;
                                    // One alone reads far less than half of
                                    // them.
                                    if group.len() > 1 {
                                        groups.extend(group.into_iter().map(|i| (vec![i], false)));
                                        continue;
                                    }
                                }
                            }
                        }
                        let these = Item::only(&group, &kept);
                        let mut past = false;
                        match owed(&kept, &these, Mode::Wraps) {
                            Owed::Shown => continue,
                            Owed::But(open) => {
                                let open = without(&mut group, &open, &kept, &these);
                                if !open.is_empty() {
                                    lost.extend(exactly(open));
                                    continue;
                                }
                            }
                            Owed::Open => {}
                            Owed::Capped(open) => {
                                unread += 1;
                                past = true;
                                lost.extend(without(&mut group, &open, &kept, &these));
                            }
                        }
                        match group.len() {
                            0 => {}
                            // An exact reading is a longer proof of the same.
                            1 if past => lost.append(&mut group),
                            1 => lost.extend(exactly(group)),
                            // Past a cap, half of those that fail alone seldom
                            // read less than all, and one reads the least.
                            _ if failed && past => {
                                groups.extend(group.into_iter().map(|i| (vec![i], failed)));
                            }
                            n => {
                                let rest = group.split_off(n / 2);
                                groups.extend([(group, failed), (rest, failed)]);
                            }
                        }
                    }
                    if lost.is_empty() {
                        continue;
                    }
                    // A drop takes effect at once: every later proof
                    // assumes less, and each proof that assumed it is read
                    // again.
                    for item in &lost {
                        item.drop(&mut kept, id);
                    }
                    for &other in &ids {
                        if lost.iter().any(|item| assumes(other, item)) {
                            stands.insert(other, false);
                        }
                    }
                    changed = true;
                }
                if !changed {
                    break;
                }
            }
            kept
        })
    }

    /// What `vyrn why` and the editor state of the [`World::contracts`] of
    /// function `id`: each inferred entry and result fact, with the bodies
    /// that show it, or the body that does not. Empty where whole-body
    /// proofs read no contract.
    pub fn contract_notes(&self, id: FnId) -> Vec<Note> {
        use crate::facts::{Lin, Term};
        let kept = self.contracts();
        let passed = (self.passed.get(&id).into_iter().flatten())
            .map(|said| Note::ensures(said.to_string(), true));
        let Some(Some(s)) = self.bodies.get(&id) else {
            return passed.collect();
        };
        if *kept == Contracts::default() {
            return passed.collect();
        }
        let first = self.summaries().contracts();
        let body = &s.body;
        // What the signature states already, over the names of the facts: 0 for the result,
        // `k + 1` for parameter `k`. A clause with cases states none on its own.
        let of_param = |n: vyrn_frontend::core::Name| {
            let k = body.params.iter().position(|p| *p == n)?;
            Some(vyrn_frontend::core::Name(k as u32 + 1))
        };
        let entry: Vec<Lin> = (body.promises.iter())
            .filter(|(n, _)| body.params.contains(n))
            .flat_map(|(_, p)| &p.atoms)
            .flat_map(|a| stated(a, &of_param))
            .collect();
        let ends = body.ensures.as_ref().filter(|e| e.cases() == 1);
        let ends: Vec<Lin> = (ends.map(|e| e.case(0)).into_iter().flatten())
            .flat_map(|a| stated(a, &|n| (n.index() <= body.params.len()).then_some(n)))
            .collect();
        // The result's type is the type of a name a return hands back.
        let mut result_ty = None;
        crate::elide::each_row(&body.stmts, &mut |st| {
            if let St::Return {
                value: Some(vyrn_frontend::core::Val::Name(r)),
                ..
            } = st
            {
                result_ty = result_ty.or(Some(&body.names[r.index()].ty));
            }
        });
        let named = |t: Term| -> Option<(String, Option<&Type>)> {
            let n = t.name()?;
            Some(match n.index().checked_sub(1) {
                None => ("result".to_string(), result_ty),
                Some(k) => {
                    let p = body.params.get(k)?;
                    (
                        body.spoken(*p).into_owned(),
                        Some(&body.names[p.index()].ty),
                    )
                }
            })
        };
        // The value of an array name is each of its elements, `xs[k]`.
        let element = |t: Term| match (t, named(t)) {
            (Term::Val(_), Some((name, Some(ty)))) if ty.array_of().is_some() => Some(name),
            _ => None,
        };
        let atom = |t: Term| -> String {
            let Some((name, ty)) = named(t) else {
                return "a bound".into();
            };
            let field = |i: u32| {
                let fs = vyrn_frontend::types::record_fields(ty?, self.ownership.proto.types())?;
                let f = fs.get(i as usize)?;
                Some((format!("{name}.{}", f.name), length_word(Some(&f.ty))))
            };
            // What a variant of an enum result holds, by the variant's name.
            let held = |i: u32| {
                let (t, _) = crate::elide::payload(i)?;
                let vs = crate::elide::enum_variants(ty?, self.ownership.proto.types())?;
                let v = vs.get(usize::try_from(t).ok()?)?;
                Some(format!("{name}'s `{}` value", v.name))
            };
            match t {
                Term::Len(_) => format!("{name}.{}", length_word(ty)),
                Term::Field(r, i) if r.index() == 0 => held(i).unwrap_or("a field".into()),
                Term::Field(_, i) => field(i).map_or("a field".into(), |(f, _)| f),
                Term::Col(_, i) => {
                    field(i).map_or("a field's length".into(), |(f, l)| format!("{f}.{l}"))
                }
                _ if element(t).is_some() => format!("{name}[k]"),
                _ => name,
            }
        };
        // A fact over an array's elements holds of each: consecutive ones
        // over the same array share one `all(k in 0..xs.length, ..)`.
        let text = |fs: &[Lin]| {
            let mut parts: Vec<(Option<String>, Vec<String>)> = Vec::new();
            for l in strongest(fs) {
                let over = l.terms.iter().find_map(|(t, _)| element(*t));
                let said = crate::elide::compare_text(l, atom);
                match parts.last_mut() {
                    Some((o, ss)) if *o == over && over.is_some() => ss.push(said),
                    _ => parts.push((over, vec![said])),
                }
            }
            (parts.into_iter())
                .map(|(over, ss)| match over {
                    Some(xs) => format!("all(k in 0..{xs}.length, {})", ss.join(" && ")),
                    None => ss.join(" and "),
                })
                .collect::<Vec<_>>()
                .join(" and ")
        };
        // The facts of `fs` that `said` does not imply, for a lens.
        let news = |fs: &[Lin], said: &[Lin]| {
            let fs: Vec<Lin> = (fs.iter())
                .filter(|l| !said.iter().any(|m| m.terms == l.terms && m.c <= l.c))
                .cloned()
                .collect();
            (!fs.is_empty()).then(|| text(&fs))
        };
        let name = |f| self.spoken(f);
        let mut out = Vec::new();
        if let Some(pre) = first.pre.get(&id) {
            let mut callers: Vec<FnId> = (self.bodies.iter())
                .filter_map(|(f, b)| Some((*f, b.as_ref()?)))
                .filter(|(f, b)| !self.unreached.contains(f) && callees(&b.body).contains(&id))
                .map(|(f, _)| f)
                .collect();
            callers.sort_by_key(|f| f.index());
            let callers: Vec<String> = callers.into_iter().map(name).collect();
            let (shown, unshown) = split(pre, kept.pre.get(&id));
            if !shown.is_empty() {
                out.push(Note {
                    clause: "requires",
                    fact: text(&shown),
                    news: news(&shown, &entry),
                    proved: true,
                    by: format!("; every caller shows it: {}", callers.join(", ")),
                });
            }
            if !unshown.is_empty() {
                out.push(Note {
                    clause: "requires",
                    fact: text(&unshown),
                    news: news(&unshown, &entry),
                    proved: false,
                    by: match kept.broken_pre.get(&id) {
                        Some(c) => format!(", unproved: caller {} does not show it", name(*c)),
                        None => ", unproved".into(),
                    },
                });
            }
        }
        if let Some((post, when)) = first.post.get(&id) {
            let held = kept.post.get(&id);
            let where0 = " where the result is at least 0";
            for (fs, held, at) in [
                (post, held.map(|h| &h.0), ""),
                (when, held.map(|h| &h.1), where0),
            ] {
                let (shown, unshown) = split(fs, held);
                if !shown.is_empty() {
                    out.push(Note {
                        news: news(&shown, &ends).map(|f| format!("{f}{at}")),
                        ..Note::ensures(format!("{}{at}", text(&shown)), true)
                    });
                }
                if !unshown.is_empty() {
                    out.push(Note {
                        news: news(&unshown, &ends).map(|f| format!("{f}{at}")),
                        ..Note::ensures(format!("{}{at}", text(&unshown)), false)
                    });
                }
            }
        }
        if let Some(keeps) = first.keeps.get(&id) {
            use crate::model::Keep;
            let held = kept.keeps.get(&id).map(Vec::as_slice).unwrap_or_default();
            let mut keeps = keeps.clone();
            keeps.sort_by_key(|k| k.param());
            for k in keeps {
                let Some(p) = body.params.get(k.param()) else {
                    continue;
                };
                let ty = &body.names[p.index()].ty;
                let p = body.spoken(*p);
                let what = match k {
                    Keep::Fields(_, of) | Keep::Longer(_, of) => {
                        let longer = matches!(k, Keep::Longer(..));
                        let fs =
                            vyrn_frontend::types::record_fields(ty, self.ownership.proto.types());
                        let left = (fs.iter().flat_map(|fs| fs.iter()).zip(0..u64::BITS))
                            .filter(|(_, i)| of >> i & 1 == 1)
                            .map(|(f, _)| format!("{p}.{}", f.name));
                        match &left.collect::<Vec<_>>()[..] {
                            [one] if longer => format!("{one} never gets shorter"),
                            all if longer => format!("none of {} gets shorter", all.join(", ")),
                            [one] => format!("the length of {one} stays"),
                            all => format!("the lengths of {} stay", all.join(", ")),
                        }
                    }
                    Keep::Elems(_) => format!("{p} keeps each element between two it held"),
                    Keep::Grows(_) => format!("{p} never gets shorter"),
                    Keep::Shrinks(_) => format!("{p} never gets longer"),
                    Keep::Result(_) => format!("each element of result lies between two of {p}"),
                };
                out.push(Note::ensures(what, held.contains(&k)));
            }
        }
        out.extend(passed);
        out
    }

    /// What `vyrn why` and the editor state of the record invariants of
    /// declaration `decl`: each inferred invariant, with the body that
    /// does not show it where one does not.
    pub fn invariant_notes(&self, decl: &str) -> Vec<Note> {
        use crate::model::Part;
        let kept = self.contracts();
        if *kept == Contracts::default() {
            return Vec::new();
        }
        let first = self.summaries().contracts();
        let types = self.ownership.proto.types();
        let Some(invs) = first.of.get(decl) else {
            return Vec::new();
        };
        let text = |inv: &crate::model::Invariant| {
            // Each part a term of its own name, spelled by its field.
            let parts: Vec<&Part> = inv
                .iter()
                .map(|(p, _)| p)
                .filter(|p| **p != Part::One)
                .collect();
            let l = crate::facts::Lin {
                terms: (inv.iter())
                    .filter(|(p, _)| *p != Part::One)
                    .enumerate()
                    .map(|(i, (_, k))| {
                        (
                            crate::facts::Term::Val(vyrn_frontend::core::Name(i as u32)),
                            *k,
                        )
                    })
                    .collect(),
                c: (inv.iter())
                    .filter(|(p, _)| *p == Part::One)
                    .map(|(_, k)| *k)
                    .sum(),
            };
            crate::elide::compare_text(&l, |t| match t.name().and_then(|n| parts.get(n.index())) {
                Some(Part::Val(f)) => f.clone(),
                Some(Part::Len(f)) => {
                    format!("{f}.{}", length_word(field_type(decl, f, types).as_ref()))
                }
                Some(Part::Elem(f)) => format!("{f}[k]"),
                _ => "a bound".into(),
            })
        };
        let held = kept.of.get(decl).map(Vec::as_slice).unwrap_or_default();
        let (shown, unshown): (Vec<_>, Vec<_>) = invs.iter().partition(|i| held.contains(i));
        let join = |is: &[&crate::model::Invariant]| {
            is.iter().map(|i| text(i)).collect::<Vec<_>>().join(" and ")
        };
        let mut out = Vec::new();
        if !shown.is_empty() {
            out.push(Note {
                clause: "invariant",
                fact: join(&shown),
                news: None,
                proved: true,
                by: "; every body that writes one shows it".into(),
            });
        }
        if !unshown.is_empty() {
            out.push(Note {
                clause: "invariant",
                fact: join(&unshown),
                news: None,
                proved: false,
                by: match kept.broken.get(decl) {
                    Some(f) => format!(", unproved: {} does not show it", self.spoken(*f)),
                    None => ", unproved".into(),
                },
            });
        }
        out
    }

    /// The name function `id` was written under, without its module's, as code.
    fn spoken(&self, id: FnId) -> String {
        let said = match self.bodies.get(&id) {
            Some(Some(s)) => s
                .body
                .name
                .rsplit('$')
                .next()
                .unwrap_or(&s.body.name)
                .to_string(),
            _ => return "a body".into(),
        };
        match vyrn_frontend::ast::full_name(&said) {
            Some(full) => format!("`{full}` with its default"),
            None => format!("`{said}`"),
        }
    }

    /// The rows `body`'s calls may run: for a call to a generic function the
    /// instance its solved type arguments spell, and the function's own row
    /// and every instance where they spell none.
    fn ran(&self, body: &Body) -> Vec<FnId> {
        let mut out = Vec::new();
        for (st, _) in body.frames().into_iter().flat_map(|b| rows(&b.stmts)) {
            let (St::Let(_, rhs) | St::Do { rhs, .. }) = st else {
                continue;
            };
            match (self.called(rhs), rhs) {
                (Some(f), _) => out.push(f),
                (
                    None,
                    Rhs::Call {
                        kind: Callee::Fn(g),
                        ..
                    },
                ) => out.extend(self.instances_of(*g).chain([*g])),
                _ => {}
            }
        }
        out.sort_by_key(|f| f.index());
        out.dedup();
        out
    }

    /// Per row, the rows whose bodies may run it ([`World::ran`]). A call to a generic function
    /// runs an instance, which [`World::callers`] does not tell apart.
    pub(crate) fn runners(&self) -> Vec<Vec<FnId>> {
        let mut by = vec![Vec::new(); self.fns.rows.len()];
        for id in (0..by.len()).map(FnId::nth) {
            for f in self.body_at(id).map_or(Vec::new(), |b| self.ran(b)) {
                by[f.index()].push(id);
            }
        }
        by
    }

    /// The recursion group of each of `ids`: two bodies share one where
    /// each reaches the other by calls, and a body that calls itself
    /// shares its own with itself.
    fn groups(&self, ids: &[FnId]) -> QuickMap<FnId, usize> {
        let at: QuickMap<FnId, usize> = ids.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        let calls: Vec<Vec<usize>> = (ids.iter())
            .map(|f| match self.bodies.get(f) {
                Some(Some(s)) => (self.ran(&s.body).iter())
                    .filter_map(|g| at.get(g).copied())
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        // A lambda's calls are its function's, so they lie in its recursion.
        let frames = |f: FnId| {
            let s = self.bodies.get(&f).and_then(Option::as_ref);
            let ids = s.into_iter().flat_map(|s| s.body.frames());
            ids.filter_map(|b| b.id).filter(move |g| *g != f)
        };
        (crate::fixpoint::components(&calls).iter().enumerate())
            .flat_map(|(group, of)| of.iter().map(move |&i| (ids[i], group)))
            .flat_map(|(f, group)| [f].into_iter().chain(frames(f)).map(move |g| (g, group)))
            .collect()
    }

    /// The run-time checks of `s` its proof covers: its `proof` block's
    /// cases, or the default tactics in a module the manifest proves.
    fn covered<'s>(&self, s: &'s Stated) -> &'s [vyrn_frontend::core::check::Site] {
        s.covered.get_or_init(|| {
            let cases = match (&s.cases, self.proves(&s.body)) {
                (Some(cases), _) => cases.as_slice(),
                (None, true) => &[],
                (None, false) => return Vec::new(),
            };
            crate::vcgen::covered(&s.body, self.ownership.proto.types(), cases)
        })
    }

    /// The declared result clauses of every body, which a demanded walk reads
    /// ([`crate::elide::Summaries::declared`]).
    fn declared(&self) -> &crate::elide::Summaries {
        self.declared.get_or_init(|| {
            let mut clauses: Vec<_> = (self.bodies.iter())
                .filter_map(|(id, s)| {
                    Some(vyrn_frontend::core::Ensured {
                        id: *id,
                        solved: Vec::new(),
                        clause: s.as_ref()?.body.ensures.clone()?,
                    })
                })
                .collect();
            clauses.sort_by_key(|e| e.id.index());
            let mut sums = crate::elide::Summaries::declared(clauses);
            sums.stated_effects = Arc::clone(&self.stated_effects);
            sums
        })
    }

    /// The proofs of the checks [`World::body_at`] removes from row `id`'s
    /// body, by a traced copy of the walk that decided it
    /// ([`crate::elide::proofs`]). Empty where nothing decides checks.
    pub fn proofs(&self, id: FnId) -> Vec<crate::elide::Proof> {
        let (Some(Some(s)), Some(decided)) = (self.bodies.get(&id), self.body_at(id)) else {
            return Vec::new();
        };
        if !self.decides {
            return Vec::new();
        }
        let sums = match self.proves(&s.body) {
            true => self.declared(),
            false => self.summaries(),
        };
        let decls = self.ownership.proto.types();
        crate::elide::proofs(&s.body, decided, decls, sums, self.covered(s))
    }

    /// The callee summaries every decided body reads, over every body
    /// [`World::body_at`] serves that the emitted module may run
    /// ([`World::runs`]) but a generic function's. A call to a generic
    /// function reads the summary of the instance row its solved type
    /// arguments spell, the body the emitter runs.
    ///
    /// A body may assume facts at its entry only when it is `private` and
    /// every caller [`World::callers`] names that may run is such a body. A
    /// caller that never runs makes no call, so leaving it out keeps every
    /// fact the solve proves of the rest. A module-state
    /// initializer, a `where` predicate, a projection and a generic
    /// function's instances count under a row with no body here. No body may
    /// when two frames share a row, whose caller cannot be told, nor, where
    /// the judgment memo served bodies, whose rows are unknown, one outside
    /// the root file, whose bodies alone are built.
    pub fn summaries(&self) -> &crate::elide::Summaries {
        self.summaries.get_or_init(|| {
            let _p = vyrn_frontend::prof::phase("elide: summaries");
            let generic: QuickSet<FnId> = (self.fns.rows.iter())
                .filter_map(|r| Some(r.generic.as_ref()?.0))
                .collect();
            let source = |f: &FnId| match &self.fns.rows[f.index()].generic {
                Some((g, _)) => *g,
                None => *f,
            };
            let runs = |f: &FnId| !self.unreached.contains(&source(f));
            let walked = |f: &FnId| {
                !generic.contains(f) && runs(f) && matches!(self.bodies.get(f), Some(Some(_)))
            };
            let shared = (self.bodies.iter())
                .any(|(f, s)| s.is_none() && self.fns.rows[f.index()].generic.is_none());
            let known = self.facts.is_some() && !shared;
            // An analysis that armed the judgment memo builds the root file's
            // bodies alone, and only they may call a private function of it.
            let rooted = |f: &FnId| {
                self.facts.is_none()
                    && !shared
                    && matches!(self.bodies.get(f), Some(Some(s)) if s.body.file.is_none())
            };
            let closed: QuickSet<FnId> = (self.private.iter())
                .filter(|f| {
                    (known || rooted(f))
                        && walked(f)
                        && self.callers(**f).iter().filter(|c| runs(c)).all(walked)
                })
                .copied()
                .collect();
            let bodies = (self.bodies.iter())
                .filter(|(f, _)| !generic.contains(f) && runs(f))
                .filter_map(|(f, s)| Some((*f, &s.as_ref()?.body)));
            let records = known.then_some(&self.records);
            let types = self.ownership.proto.types();
            let state = Arc::clone(&self.state_uses);
            let (instances, stated) = (
                Arc::clone(self.by_generic()),
                Arc::clone(&self.stated_effects),
            );
            crate::elide::summaries(bodies, types, &closed, records, instances, state, stated)
        })
    }

    /// Each generic function's instances, by the function's row.
    fn by_generic(&self) -> &Arc<crate::elide::Instances> {
        self.instances.get_or_init(|| {
            let mut out = crate::elide::Instances::default();
            for (i, r) in self.fns.rows.iter().enumerate() {
                if let Some((g, args)) = &r.generic {
                    let of = out.entry(*g).or_default();
                    of.push((args.clone(), FnId::nth(i)));
                }
            }
            Arc::new(out)
        })
    }

    /// The row whose body the call row `rhs` runs ([`crate::elide::runs`]).
    pub(crate) fn called(&self, rhs: &Rhs) -> Option<FnId> {
        crate::elide::runs(self.by_generic(), rhs)
    }

    /// The instances of the generic function `g`, each by its type arguments.
    pub(crate) fn instances(&self, g: FnId) -> &[crate::elide::Instance] {
        self.by_generic().get(&g).map_or(&[], Vec::as_slice)
    }

    /// The rows of the instances of the generic function `g`.
    pub(crate) fn instances_of(&self, g: FnId) -> impl Iterator<Item = FnId> + '_ {
        self.instances(g).iter().map(|(_, f)| *f)
    }

    /// Each frame the World serves, as stated before its checks are decided,
    /// in no order: a reader of the rows alone, not their verdicts.
    pub(crate) fn stated(&self) -> impl Iterator<Item = &Body> {
        (self.bodies.values()).filter_map(|s| Some(&s.as_ref()?.body))
    }

    /// Whether `body` is of a module the manifest's `proved` key names.
    pub fn proves(&self, body: &Body) -> bool {
        self.proved.contains(&body.file)
    }

    /// Whether the frame of the function `name` waits: its body holds an `await`,
    /// and the judgment found that a call of it may wait. An instance whose types
    /// never wait keeps its `await`s and is a plain frame.
    pub fn frame_waits(&self, name: &str) -> bool {
        let Some(id) = self.fn_id(name) else {
            return false;
        };
        let may =
            |u: &crate::effects::StateUse| u.effects.has(vyrn_frontend::effects::Effect::Waits);
        self.state_use(id).is_none_or(may) && self.body_at(id).is_some_and(Body::waits)
    }

    /// Whether a call through a value of the `fn` type `ty` waits: the waits bit
    /// of the type ([`crate::effects::Judged::waiting_values`]).
    pub fn waits_through(&self, ty: &Type) -> bool {
        (self.waiting_values.iter()).any(|t| checker::fn_sigs_match(t, ty))
    }

    /// What a call into the frame `f` may do. `None` for a frame
    /// the placer did not build, which no judgment answers for.
    pub fn state_use(&self, f: FnId) -> Option<&crate::effects::StateUse> {
        self.state_uses.get(&f)
    }

    /// The module state a kernel may read while the program waits for it. An array of the state
    /// reaches a kernel down a chain of calls, and the first names the state. No chain goes
    /// through a body nobody knows: such a call borrows no state while it waits.
    pub fn device_state(&self) -> std::collections::BTreeSet<vyrn_frontend::ast::Name> {
        (self.state_uses.values())
            .filter(|u| u.effects.has(vyrn_frontend::effects::Effect::Device))
            .flat_map(|u| u.names.iter().cloned())
            .collect()
    }

    /// What the call `rhs` may do. `None` where the world cannot name the body
    /// it runs, or a caller supplies one: then it may do anything.
    pub(crate) fn call_effects(&self, rhs: &Rhs) -> Option<Effects> {
        let holds = |ts: &[Target]| {
            (ts.iter()).any(|t| matches!(t, Target::Lambda(.., fns) if !fns.is_empty()))
        };
        let Rhs::Call {
            callee,
            kind,
            targets,
            awaits: None,
            ..
        } = rhs
        else {
            return None;
        };
        // `print` has a prelude row that states no effect; its declaration does.
        if let Some(e) = self.stated_effects.get(callee.as_str()) {
            return Some(*e);
        }
        if let Some(e) = atom(callee) {
            return Some(e.set());
        }
        let of = |f| {
            (self.state_use(f))
                .filter(|u| !u.opens && u.writes.is_empty())
                .map(|u| u.effects)
        };
        match kind {
            Callee::Fn(_) => self.called(rhs).and_then(of),
            // A lambda that holds a known function calls it as a value.
            Callee::Bound if !holds(targets) => self.fn_id(callee).and_then(of),
            Callee::Builtin | Callee::Ctor => Some(Effects::PURE),
            Callee::Reserved if callee.starts_with('@') => Some(Effects::PURE),
            _ => None,
        }
    }

    /// Every function of `program` whose effect set holds `waits`, in source
    /// order, with the line of its first `await`, or its own line where it
    /// marks none and waits through a lambda it builds.
    pub fn waiting<'a>(
        &'a self,
        program: &'a Program,
    ) -> impl Iterator<Item = (&'a Function, usize)> {
        (program.functions.iter()).filter_map(|f| {
            let u = self.state_use(self.fn_id(&f.name)?)?;
            let waits = u.effects.has(vyrn_frontend::effects::Effect::Waits);
            waits.then(|| (f, u.awaits_at.unwrap_or(f.line)))
        })
    }

    /// Whether a function of `program` waits. Only then does its module
    /// import the host's waits and run `std/task`'s run queue.
    pub fn waits(&self, program: &Program) -> bool {
        self.waiting(program).next().is_some()
    }

    /// The frames from `f` to one whose own statements store into module
    /// state, on a shortest call path by the effect judgment, with the first
    /// global that frame stores into. `None` when a call into `f` stores into no
    /// module state but what each instance keeps for itself.
    pub fn state_path(&self, f: FnId) -> Option<(Vec<FnId>, Option<String>)> {
        let mut path = vec![f];
        self.state_use(f)
            .filter(|u| u.effects.has(vyrn_frontend::effects::Effect::ModuleState))?;
        // Each `via` goes one call nearer the state, so the walk ends. Frames
        // that share a row share one `via`; the check stops a cycle that makes.
        while let Some(next) = self.state_use(path[path.len() - 1]).and_then(|u| u.via) {
            if path.contains(&next) {
                break;
            }
            path.push(next);
        }
        let own = &self.ownership.proto;
        let global = match self.body_at(path[path.len() - 1]) {
            Some(b) => Some(crate::effects::first_stored(b, own)?),
            None => None,
        };
        Some((path, global))
    }

    /// The file `f` is declared in, when that is not the root file and a call to `f` may
    /// allocate: its effect set holds `alloc`.
    pub fn allocating_file(&self, f: FnId) -> Option<&str> {
        self.allocating.get(&f).map(|f| &**f)
    }

    /// The functions no run of a module emitted from this World enters: those
    /// [`unreached`] names, and those of every other module that no `main`,
    /// export or other [`unreached`] entry reaches. Each is still lowered, so
    /// a build refuses what it cannot lower.
    pub fn unentered(&self, program: &Program) -> QuickSet<FnId> {
        unreached_from(program, self, |f| f.name == "main" || f.exported)
    }

    /// Whether the module emitted from this World may run the function
    /// emitted under `name`: false only for a function [`unreached`] names.
    /// The emitter lowers no such function, so a call into one fails the
    /// build.
    pub fn runs(&self, name: &str) -> bool {
        self.fn_id(name)
            .is_none_or(|f| !self.unreached.contains(&f))
    }

    /// The functions `f`'s bodies call, in source order.
    pub fn callees(&self, f: FnId) -> &[FnId] {
        self.calls.of(f)
    }

    /// The functions whose bodies call `f`.
    pub fn callers(&self, f: FnId) -> &[FnId] {
        self.calls.rows_of(&f)
    }

    /// Returns, per row, whether it is one of `seeds` or calls one,
    /// transitively.
    pub fn callers_closure(&self, seeds: impl IntoIterator<Item = FnId>) -> Vec<bool> {
        crate::fixpoint::closure(self.fns.rows.len(), seeds, |f| self.callers(f))
    }

    /// The functions whose text read `key`.
    pub fn readers(&self, key: &Key) -> &[FnId] {
        self.reads.rows_of(key)
    }

    /// The typed judgment's refusals.
    pub fn typed_diagnostics(&self) -> &[Diagnostic] {
        &self.typed
    }

    /// The kernel's refusals as `movecheck`-stage diagnostics, deduplicated,
    /// for the one list a file's refusals come out in ([`crate::refusals`]);
    /// the caller orders the list. Empty under `VYRN_NO_KERNEL=1`.
    ///
    /// Several instances of one generic body reach the same rule, and a reader
    /// is owed one sentence per mistake, so file, line and message are the
    /// identity, with the count of that sentence within one body's run:
    /// `out.push(s) out.push(s)` on one line is two mistakes. `file` is `None`
    /// for the root module, which tells `vyrn fix` the edit is its to make.
    /// A must-use row ([`crate::rules::owed`]) is one per binding: file, line
    /// and the binding it is about, the first instance's words.
    pub fn refusal_diagnostics(&self) -> Vec<Diagnostic> {
        if !crate::core::refuses() {
            return Vec::new();
        }
        let mut seen = QuickSet::default();
        let mut owed = QuickSet::default();
        let mut body = "";
        let mut nth: QuickMap<(Option<String>, usize, String), usize> = QuickMap::default();
        (self.refusals.iter())
            .filter(|r| {
                if r.body != body {
                    body = &r.body;
                    nth.clear();
                }
                let d = &r.diagnostic;
                if let Some(binding) = crate::rules::owed(d) {
                    return owed.insert((d.file.clone(), d.line, binding.to_string()));
                }
                let key = (d.file.clone(), d.line, d.message.clone());
                let n = nth.entry(key.clone()).or_default();
                *n += 1;
                seen.insert((key, *n))
            })
            .map(|r| r.diagnostic.clone())
            .collect()
    }

    /// The must-use rows of [`World::refusal_diagnostics`] in source order,
    /// the only kernel refusals a generator's program prints.
    pub fn owed_diagnostics(&self) -> Vec<Diagnostic> {
        let mut owed = self.refusal_diagnostics();
        owed.retain(|d| crate::rules::owed(d).is_some());
        vyrn_frontend::movecheck::in_source_order(&mut owed);
        owed
    }

    /// Asserts the invariants the World holds when [`analyze`] returns it.
    ///
    /// # Panics
    ///
    /// If a name's id is not its row's, if a body is served under a name
    /// other than its own, if bodies exist without facts, or if a refusal is
    /// not an error.
    pub fn check(&self) {
        let rows = self.fns.rows.len();
        assert!(self.reads.fwd.len() <= rows, "a read names no row");
        assert!(
            self.calls.fwd.len() <= rows
                && self.calls.fwd.iter().flatten().all(|g| g.index() < rows),
            "a call edge names no row"
        );
        for (name, id) in &self.fns.ids {
            assert_eq!(
                &self.fn_rows()[id.index()].name,
                name,
                "a name's id is another row"
            );
        }
        for (id, s) in &self.bodies {
            if let Some(s) = s {
                assert_eq!(
                    s.body.id,
                    Some(*id),
                    "a core body is served under another row"
                );
                assert_eq!(
                    s.body.name,
                    self.fn_rows()[id.index()].name,
                    "a core body is served under another name"
                );
            }
        }
        // An analysis that armed the judgment memo folds no facts, but builds the root file's own
        // bodies for the editor ([`crate::insight::fn_costs`]).
        assert!(
            self.facts.is_some() || (self.bodies.values().flatten()).all(|s| s.body.file.is_none()),
            "the core's bodies outlived its facts"
        );
        let refusals = self.refusals.iter().map(|r| &r.diagnostic);
        assert!(
            refusals
                .chain(&self.typed)
                .all(|d| d.severity == Severity::Error),
            "a refusal is not an error"
        );
    }
}

/// Analyses ownership across `program`, places the releases the plan did not
/// place ([`crate::core::augment`]), and returns the World every consumer
/// reads. It checks `program` again for the record; a host holding the
/// check's World passes it on instead.
pub fn analyze(program: &Program) -> Arc<World> {
    let record = crate::stdrows::Given::of(program).record(checker::record(program));
    analyzed(program, Arc::new(record), false)
}

/// [`analyze`] against `record`, the checker's record of `program`. `judging`
/// marks the analysis whose refusals [`crate::refusals`] reports, the only one
/// that may reuse a judgment or skip the emitter's facts.
pub(crate) fn analyzed(
    program: &Program,
    record: Arc<checker::Recorded>,
    judging: bool,
) -> Arc<World> {
    let mut world = World::new(program, own::analyze(program, record));
    crate::core::augment(program, &mut world, judging);
    #[cfg(debug_assertions)]
    world.check();
    Arc::new(world)
}

#[cfg(test)]
mod tests {
    use super::{FnId, Rel};
    use vyrn_frontend::hash::QuickMap;

    fn id(i: usize) -> FnId {
        FnId::nth(i)
    }

    #[test]
    fn a_replaced_row_leaves_no_reverse_entry() {
        let mut rel: Rel<FnId> = Rel::default();
        rel.replace(QuickMap::from_iter([
            (id(2), vec![id(0), id(1)]),
            (id(0), vec![id(1)]),
        ]));
        assert_eq!(rel.of(id(2)), [id(0), id(1)]);
        assert_eq!(rel.rows_of(&id(1)), [id(0), id(2)]);
        rel.replace(QuickMap::from_iter([(id(0), vec![id(3)]), (id(2), vec![])]));
        assert_eq!(rel.of(id(0)), [id(3)]);
        assert!(rel.of(id(2)).is_empty());
        assert!(rel.rows_of(&id(1)).is_empty());
        assert_eq!(rel.rows_of(&id(3)), [id(0)]);
        assert!(rel.rows_of(&id(9)).is_empty());
    }
}

/// Each record declaration `ty` reaches: its own, and each its fields,
/// payloads and arguments reach.
fn mentions(
    ty: &Type,
    types: &QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    out: &mut BTreeSet<String>,
) {
    vyrn_frontend::types::walk_type(ty, &mut |t| {
        let d = match t {
            Type::Named(d) | Type::App(vyrn_frontend::ast::Head::Decl(d), _) => d,
            _ => return,
        };
        if out.insert(d.to_string()) {
            if let Some(decl) = types.get(d.as_str()) {
                mentions(&decl.base, types, out);
            }
        }
    });
}

/// The functions `body`'s rows call by name, its lambdas' included.
fn callees(body: &Body) -> Vec<FnId> {
    let mut out: Vec<FnId> = (body.frames().into_iter())
        .flat_map(|b| rows(&b.stmts))
        .filter_map(|(st, _)| match st {
            St::Let(
                _,
                Rhs::Call {
                    kind: Callee::Fn(g),
                    ..
                },
            )
            | St::Do {
                rhs:
                    Rhs::Call {
                        kind: Callee::Fn(g),
                        ..
                    },
                ..
            } => Some(*g),
            _ => None,
        })
        .collect();
    out.sort_by_key(|f| f.index());
    out.dedup();
    out
}

/// One inferred contract of a function or a record type.
pub struct Note {
    /// The clause that would state it: `requires`, `ensures` or `invariant`.
    clause: &'static str,
    fact: String,
    /// The part of `fact` the signature does not state, for a lens.
    news: Option<String>,
    proved: bool,
    /// What shows the fact or fails to, as [`Note::text`] ends.
    by: String,
}

impl Note {
    fn ensures(fact: String, proved: bool) -> Note {
        Note {
            clause: "ensures",
            news: Some(fact.clone()),
            fact,
            proved,
            by: match proved {
                true => "; each return shows it".into(),
                false => ", unproved: a return does not show it".into(),
            },
        }
    }

    /// The note as `vyrn why --cost` prints it.
    pub fn text(&self) -> String {
        format!("{} {} (inferred){}", self.clause, self.fact, self.by)
    }

    /// The note above its function or type in an editor.
    /// `None` where the signature states all of it.
    pub fn lens(&self) -> Option<String> {
        let state = match self.proved {
            true => "always",
            false => "not proved",
        };
        self.news.as_ref().map(|f| format!("{state}: {f}"))
    }
}

/// The facts the comparison `a` states over values and lengths, each name as
/// `named` numbers it: none for another operand, for `!=` and for a `UInt64`.
fn stated(
    a: &vyrn_frontend::core::check::Atom,
    named: &dyn Fn(vyrn_frontend::core::Name) -> Option<vyrn_frontend::core::Name>,
) -> Vec<crate::facts::Lin> {
    use crate::facts::{Lin, Term};
    use vyrn_frontend::core::{check::Side, Lit, Val};
    use vyrn_frontend::prim::Cmp;
    let operand = |o: &vyrn_frontend::core::check::Operand| match (&o.of, o.part.as_deref()) {
        (Val::Lit(Lit::Int(k)), None) => i64::try_from(*k).ok().map(Lin::k),
        (Val::Name(n), None) => named(*n).map(|n| Lin::of(Term::Val(n))),
        (Val::Name(n), Some(p)) if vyrn_frontend::prelude::is_length(p) => {
            named(*n).map(|n| Lin::of(Term::Len(n)))
        }
        _ => None,
    };
    let side =
        |s: &Side| (s.terms()).try_fold(Lin::k(0), |sum, (k, o)| sum.add(&operand(o)?.scale(*k)?));
    let facts = || {
        let d = side(&a.l)?.sub(&side(&a.r)?)?;
        Some(match a.op.compare()? {
            Cmp::Order { strict, flipped } => {
                let d = if flipped { d.scale(-1)? } else { d };
                vec![if strict { d.plus(-1)? } else { d }]
            }
            Cmp::Equal { negated: false } => vec![d.scale(-1)?, d],
            Cmp::Equal { negated: true } => Vec::new(),
        })
    };
    match vyrn_frontend::validate::width(&a.ty) {
        None | Some((64, false)) => Vec::new(),
        Some(_) => facts().unwrap_or_default(),
    }
}

/// Of the facts `fs`, each no other of the same terms implies: `x >= 1`
/// leaves `x >= 0` out.
fn strongest(fs: &[crate::facts::Lin]) -> Vec<&crate::facts::Lin> {
    (fs.iter())
        .filter(|l| !fs.iter().any(|m| m.terms == l.terms && m.c < l.c))
        .collect()
}

/// How many proofs of one body's contracts may end past a cap before every
/// one still open drops.
const UNREAD: usize = 3;

/// How many proofs past a cap [`World::keep_unproved`] asks of one body.
const CAPS: usize = 8;

/// That fields `a` and `b` of a record are equally long, as two bounds.
fn equal_lengths(a: &str, b: &str) -> [crate::model::Invariant; 2] {
    use crate::model::Part;
    let mut of = [a, b];
    of.sort();
    let [a, b] = of.map(|f| Part::Len(f.to_string()));
    [(1, -1), (-1, 1)].map(|(x, y)| vec![(a.clone(), x), (b.clone(), y)])
}

/// Of the facts `fs`, those `held` keeps and those it dropped.
fn split(
    fs: &[crate::facts::Lin],
    held: Option<&Vec<crate::facts::Lin>>,
) -> (Vec<crate::facts::Lin>, Vec<crate::facts::Lin>) {
    let held = held.map(Vec::as_slice).unwrap_or_default();
    fs.iter().cloned().partition(|l| held.contains(l))
}

/// The type of the field a flat name `path` (`a.b`) names in record
/// declaration `decl`.
fn field_type(decl: &str, path: &str, types: &crate::model::Types) -> Option<Type> {
    let mut ty = Type::Named(decl.into());
    for f in path.split('.') {
        let Type::Named(d) = &ty else { return None };
        let Type::Record(fs) = &types.get(d.as_str())?.base else {
            return None;
        };
        ty = fs.iter().find(|x| x.name == f)?.ty.clone();
    }
    Some(ty)
}

/// The member a value of type `ty` states its length by: `byteLength` for
/// bytes, `length` for any other.
fn length_word(ty: Option<&Type>) -> &'static str {
    match ty {
        Some(ty)
            if vyrn_frontend::prelude::built_in(vyrn_frontend::prelude::Role::Bytes.name(), ty) =>
        {
            vyrn_frontend::prelude::BYTE_LENGTH
        }
        _ => vyrn_frontend::prelude::LENGTH,
    }
}

/// What a body reads of the program's contracts.
#[derive(Default)]
struct Uses {
    /// The declarations its names' types mention.
    decls: BTreeSet<String>,
    /// The bodies its calls run, and whether each is of its recursion group.
    calls: Vec<(FnId, bool)>,
}

/// A contract of [`World::contracts`]: one fact of a record type's
/// invariants, of a body's entry facts, or of its result facts (those of
/// every return, or where `when`, of every return at least zero), or what
/// the body keeps of a parameter.
#[derive(Clone, PartialEq, Eq)]
enum Item {
    Invariant(String, crate::model::Invariant),
    Entry(FnId, crate::facts::Lin),
    Post(FnId, bool, crate::facts::Lin),
    Keep(FnId, crate::model::Keep),
}

impl Item {
    /// Each of `f`'s entry facts `kept` holds.
    fn entries(kept: &Contracts, f: FnId) -> impl Iterator<Item = Item> + '_ {
        (kept.pre.get(&f).into_iter().flatten()).map(move |l| Item::Entry(f, l.clone()))
    }

    /// Each of `f`'s result facts `kept` holds, and what it keeps.
    fn posts(kept: &Contracts, f: FnId) -> impl Iterator<Item = Item> + '_ {
        (kept.post.get(&f).into_iter())
            .flat_map(move |(post, when)| {
                (post.iter().map(move |l| Item::Post(f, false, l.clone())))
                    .chain(when.iter().map(move |l| Item::Post(f, true, l.clone())))
            })
            .chain((kept.keeps.get(&f).into_iter().flatten()).map(move |k| Item::Keep(f, *k)))
    }

    /// `kept` with the contracts `items` alone.
    fn only(items: &[Item], kept: &Contracts) -> Contracts {
        let none = Contracts {
            group: kept.group.clone(),
            instances: Arc::clone(&kept.instances),
            params: Arc::clone(&kept.params),
            states: Arc::clone(&kept.states),
            ..Contracts::default()
        };
        kept_with(&none, items)
    }

    /// Drops this contract from `kept`, which body `by` failed to show.
    fn drop(&self, kept: &mut Contracts, by: FnId) {
        match self {
            Item::Invariant(d, i) => {
                if let Some(fs) = kept.of.get_mut(d) {
                    fs.retain(|f| f != i);
                    if fs.is_empty() {
                        kept.of.remove(d);
                    }
                }
                kept.broken.entry(d.clone()).or_insert(by);
            }
            Item::Entry(f, l) => {
                if let Some(fs) = kept.pre.get_mut(f) {
                    fs.retain(|x| x != l);
                    if fs.is_empty() {
                        kept.pre.remove(f);
                    }
                }
                kept.broken_pre.entry(*f).or_insert(by);
            }
            Item::Post(f, when, l) => {
                if let Some((post, w)) = kept.post.get_mut(f) {
                    match when {
                        false => post.retain(|x| x != l),
                        true => w.retain(|x| x != l),
                    }
                    if post.is_empty() && w.is_empty() {
                        kept.post.remove(f);
                    }
                }
                kept.broken_post.insert(*f);
            }
            Item::Keep(f, k) => {
                if let Some(ks) = kept.keeps.get_mut(f) {
                    ks.retain(|x| x != k);
                    if ks.is_empty() {
                        kept.keeps.remove(f);
                    }
                }
                kept.broken_post.insert(*f);
            }
        }
    }
}

/// `kept` with the contracts `gone` added.
fn kept_with(kept: &Contracts, gone: &[Item]) -> Contracts {
    let mut out = kept.clone();
    for item in gone {
        match item {
            Item::Invariant(d, i) => out.of.entry(d.clone()).or_default().push(i.clone()),
            Item::Entry(f, l) => out.pre.entry(*f).or_default().push(l.clone()),
            Item::Post(f, false, l) => out.post.entry(*f).or_default().0.push(l.clone()),
            Item::Post(f, true, l) => out.post.entry(*f).or_default().1.push(l.clone()),
            Item::Keep(f, k) => out.keeps.entry(*f).or_default().push(*k),
        }
    }
    out
}
