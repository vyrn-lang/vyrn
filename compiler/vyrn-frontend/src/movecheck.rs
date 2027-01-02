//! The ownership judgment's driver, and the facts the core reads at a call.
//! Every ownership rule is the kernel's (`vyrn_lower::kernel`) and every
//! obligation rule is the typed judgment's; this module states none. It sorts
//! their refusals into source order ([`in_source_order`]), memoizes the
//! kernel's per-body judgment for the editor ([`Judgments`]), and answers the argument-temporary screens the core asks
//! at a call ([`arg_verdict`]).

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diagnostics::Diagnostic;
use crate::session::locked;

/// A call-argument position whose argument expression built the value it hands
/// over, as [`arg_verdict`] reads it.
#[derive(Clone, Debug)]
pub struct ArgTemp {
    pub callee: String,
    /// The parameter index it fills.
    pub ix: usize,
    /// The call that built the value, or `None` where a String `+` did.
    pub producer: Option<String>,
    /// The callee hands out a place inside its argument
    /// ([`lends_result`]).
    pub views: bool,
    /// The callee is a view whose element type owns no heap, so the scalar it
    /// hands out cannot alias the temporary (`bytes(l)[0]`).
    pub view_copies: bool,
    /// The callee is a variant constructor.
    pub constructs: bool,
    /// The parameter's declared capability.
    pub cap: Option<Capability>,
}

/// What the callee at a call-argument position does with the temporary it is
/// given. Only [`ArgVerdict::Released`] frees.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArgVerdict {
    /// A `read` parameter: the caller releases the temporary after the call.
    /// Rules 2 and 3 refuse every way the callee could keep it.
    Released,
    /// A `consume` parameter: the callee owns it.
    Transferred,
    /// A variant constructor keeps it.
    Retained,
    /// The result points into the argument, or the producer handed back
    /// storage it does not own.
    Lent,
    /// No signature is visible, so nothing is freed.
    Unknown,
    /// The consumer rule frees this operand; recorded so both rules
    /// cannot fire on one value.
    AlreadyFreed,
}

/// Whether the builtin `name` hands an argument back ([`hands_back_arg`]).
pub fn hands_back(name: &str) -> bool {
    crate::prelude::signature(name)
        .is_some_and(|f| (0..f.params.len()).any(|i| hands_back_arg(name, i)))
}

/// Whether the builtin `name` may hand argument `i` back ([`returns_arg`]).
fn hands_back_arg(name: &str, i: usize) -> bool {
    crate::prelude::signature(name).is_some_and(|f| returns_arg(f, i))
}

/// Whether a call to `f` may hand argument `i` back: `f` returns the bare
/// type parameter of that parameter (`blackBox`). A `consume` argument is the
/// callee's to keep (`@replace` stores it).
fn returns_arg(f: &crate::ast::Function, i: usize) -> bool {
    matches!((&f.ret, f.params.get(i)), (Type::Param(r), Some(p))
        if matches!(&p.ty, Type::Param(q) if q == r) && p.capability != Capability::Consume)
}

/// Whether a call to `name` may return storage one of its arguments holds.
/// A row marked [`crate::prelude::Builtin::fresh`], a seeded row that neither
/// hands back, views nor lends, and an intrinsic of `intrinsics` that hands
/// no argument back build a fresh value. Anything else may, which errs toward
/// a leak. `places` are the program's user projection names.
pub fn call_may_forward(
    name: &str,
    places: &HashSet<String>,
    intrinsics: &[crate::ast::Function],
) -> bool {
    if let Some(f) = intrinsics.iter().find(|f| f.name == name) {
        return (0..f.params.len()).any(|i| returns_arg(f, i));
    }
    if crate::prelude::builtin(name).is_some_and(|b| b.fresh) {
        return false;
    }
    // `@push`'s row returns `Array<T>`, not a bare parameter, yet hands its
    // receiver's buffer back (a double free in map.vyrn).
    if name.starts_with('@') {
        return true;
    }
    if crate::prelude::signature(name).is_some() {
        return hands_back(name) || views(name, places) || crate::prelude::lends(name);
    }
    true
}

/// Whether `name` hands back a pointer into its argument.
pub fn lends_result(name: &str, places: &HashSet<String>) -> bool {
    views(name, places)
}

/// What a callee does with a temporary at an argument position: the verdict
/// of the first row that holds, and [`ArgVerdict::Unknown`] where none does.
/// Rules 2 and 3 make `read` mean "keeps nothing": a borrow may be neither
/// stored nor returned.
const ARG_ROWS: [(ArgVerdict, fn(&ArgTemp) -> bool); 7] = [
    // The consumer sites free this operand already; this is where the two
    // rules partition.
    (ArgVerdict::AlreadyFreed, |s| {
        matches!(s.producer.as_deref(), None | Some("@str" | "@concat"))
            && matches!(s.callee.as_str(), "@str" | "@concat")
    }),
    // A constructor has no signature, so it is asked first.
    (ArgVerdict::Retained, |s| s.constructs),
    // A view lends, unless the element it hands out is a heap-free copy.
    (ArgVerdict::Lent, |s| s.views && !s.view_copies),
    // A row that returns this argument's bare type parameter may hand the
    // argument back (`blackBox`), so freeing it here is a use-after-free
    // (`examples/membench.vyrn`). `lends` cannot say this: the row yields the
    // parameter itself, not a place inside it.
    (ArgVerdict::Lent, |s| hands_back_arg(&s.callee, s.ix)),
    // `@copy`'s row is held back from the return table, so no capability
    // answers for its receiver below, and `("" + s).copy()` would leak.
    (ArgVerdict::Released, |s| s.callee == "@copy" && s.ix == 0),
    (ArgVerdict::Released, |s| s.cap == Some(Capability::Read)),
    // `modify` and `share` write through the argument, which no temporary
    // can be the destination of: no row, so `Unknown`.
    (ArgVerdict::Transferred, |s| {
        s.cap == Some(Capability::Consume)
    }),
];

/// Returns what the callee does with the temporary `s` ([`ARG_ROWS`]).
pub fn arg_verdict(s: &ArgTemp) -> ArgVerdict {
    ARG_ROWS
        .iter()
        .find(|(_, holds)| holds(s))
        .map_or(ArgVerdict::Unknown, |(v, _)| *v)
}

/// Whether `name` hands back a pointer into its argument: a seeded row whose
/// body yields a place inside a parameter (`@at`), or a user projection.
/// A binding to its result owns nothing, so nothing releases it.
fn views(name: &str, places: &HashSet<String>) -> bool {
    crate::prelude::lends(name) || places.contains(name)
}

/// Sorts refusals into source order, since no walk order is one a reader can
/// predict. Files keep the order they were first named in; two refusals on one
/// line keep the walk's order, so the sort is stable.
pub fn in_source_order(diags: &mut [Diagnostic]) {
    let mut files: Vec<Option<String>> = Vec::new();
    for d in diags.iter() {
        if !files.contains(&d.file) {
            files.push(d.file.clone());
        }
    }
    diags.sort_by_key(|d| (files.iter().position(|f| *f == d.file).unwrap_or(0), d.line));
}

/// The kernel's refusals of one body, with no address in them. A body that
/// earns none caches an empty list.
pub type Verdict = Vec<Refusal>;

/// One kernel refusal, worded as the checker words it so the CLI prints it
/// as it prints the checker's.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub diagnostic: Diagnostic,
    /// The body the refusal is in, for the per-body count and the corpus
    /// test's tally.
    pub body: String,
}

/// The body's module, that module's content hash, and the instance's spelling.
///
/// A body's verdict reads three things. The module's hash covers the body's
/// text and the module-state accumulators, which only the module's own bodies
/// decide because module state is private. [`declaration_fingerprint`] covers
/// the declarations the body's module can read and the fn-value signatures a
/// lambda in any body clears. The third is the effect judgment's answer for
/// each frame of the body: which callee may store into which module state.
/// That answer joins every body of the program, a callback's included, so no
/// key can hold it.
/// [`Judgment::state`] records it, and the placer serves the verdict only
/// where this analysis gives the same answer (`vyrn_lower::core::augment`).
pub type JudgmentKey = (String, String, String);

/// What the memo keeps of one body.
#[derive(Debug, Clone)]
pub struct Judgment {
    pub verdict: Verdict,
    /// Its frames as the effect judgment read them. A served body gives the
    /// judgment these in place of a build.
    pub frames: Vec<crate::effects::Walked>,
    /// Per frame, each callee with the module state a call to it may store
    /// into: the effect judgment's answer that `verdict` read.
    pub state: Vec<crate::own::StateRow>,
    /// What a private function's result holds by the fact judgment's
    /// summary: a caller in the same module the placer builds reads it.
    pub summary: Vec<crate::core::check::Fact>,
    /// What the body shows its result has at each key where an argument has
    /// it, for the same callers.
    pub carries: Vec<crate::core::check::Carry>,
    /// Each call its walk found, release dispatches included, with the
    /// callee's solved type parameters: what the lowering's worklist follows
    /// out of a given body in place of walking it.
    pub calls: Vec<(crate::ast::Name, Vec<(String, crate::ast::Bound)>)>,
}

thread_local! {
    /// Set by [`declare`].
    static HOST: std::cell::Cell<Host> = const { std::cell::Cell::new(Host::Report) };
    /// `(judged, reused)` since [`reset_judgment_tally`].
    static TALLY: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// The judgment memo a session keeps: the declaration fingerprint and the
/// entries valid under it, each body's and each root theorem's by its
/// [`proof_keys`] key. A new fingerprint drops both maps. A body's entry
/// needs no eviction; the theorems' map holds the last analysis's theorems
/// alone ([`Judgments::put_proofs`]).
pub(crate) type Judged = (u64, HashMap<JudgmentKey, Judgment>, HashMap<u64, Proved>);

/// What the memo keeps of one theorem: its refusal, and the goals at its
/// tactics and arms. Every line in both is counted from the theorem's own.
#[derive(Debug, Clone)]
pub struct Proved {
    pub refusal: Option<crate::diagnostics::Diagnostic>,
    pub goals: Vec<crate::symbols::TacticGoals>,
}

impl Proved {
    /// `self` with every line moved by `by`, from the theorem's line to the
    /// file's, or back with its negation.
    pub fn moved(mut self, by: isize) -> Proved {
        let at = |p: &mut crate::gen::Pos| p.line = p.line.wrapping_add_signed(by);
        for g in &mut self.goals {
            at(&mut g.from);
            at(&mut g.to);
        }
        if let Some(d) = &mut self.refusal {
            d.line = d.line.wrapping_add_signed(by);
        }
        self
    }
}

/// The key of each theorem of `program`'s root, in order. It holds the
/// theorem's statement and tactics with each line counted from its own, the
/// root functions it reads through them and through their bodies, the key of
/// each earlier theorem it cites ([`cited`]), and every module hash, which
/// covers what it reads of an import. An edit to one theorem moves its own
/// key and those of the theorems that cite it, and no other.
pub fn proof_keys(program: &Program) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    let mut keys: Vec<u64> = Vec::with_capacity(program.theorems.len());
    for (i, t) in program.theorems.iter().enumerate() {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::ast::unplaced_under(t, t.line).hash(&mut h);
        program.module_hashes.hash(&mut h);
        cited(program, i).iter().for_each(|j| keys[*j].hash(&mut h));
        let mut names = theorem_names(t);
        // Which theorem an imported name is: `ns.name` is spelled as `ns`.
        let bound = |local: &str| {
            let head = local.split('.').next();
            names.iter().any(|n| Some(n.as_str()) == head)
        };
        (program.theorem_imports.iter())
            .filter(|i| i.into.is_none() && bound(&i.local))
            .for_each(|i| i.hash(&mut h));
        let mut seen = HashSet::new();
        while let Some(name) = names.pop() {
            let read =
                (program.functions.iter()).find(|f| f.module.is_none() && f.name.as_str() == name);
            let Some(f) = read.filter(|_| seen.insert(name.clone())) else {
                continue;
            };
            crate::ast::unplaced(f).hash(&mut h);
            if let Some(b) = f.body.written() {
                crate::ast::each_expr(b, &mut |x| {
                    named(x, &mut names);
                    true
                });
            }
        }
        keys.push(h.finish());
    }
    keys
}

/// The earlier theorems the `i`th theorem's tactics cite by name, by index.
pub fn cited(program: &Program, i: usize) -> Vec<usize> {
    let (before, t) = program.theorems.split_at(i);
    let cites = cites(&t[0], &program.spellings);
    (0..i).filter(|j| cites(&before[*j])).collect()
}

/// Whether the statement or the tactics of `t` spell a theorem's name. `Self` is the type
/// of the impl that proves `t`.
pub(crate) fn cites<'a>(
    t: &crate::ast::Theorem,
    spellings: &'a crate::ast::Spellings,
) -> impl Fn(&crate::ast::Theorem) -> bool + 'a {
    let mut names = theorem_names(t);
    let ty = t.of.as_ref().and(crate::ast::owner_of(t.name.as_str()));
    if let Some((ty, _)) = ty {
        let own = |n: &String| Some(format!("{ty}.{}", n.strip_prefix("Self.")?));
        names.extend(names.iter().filter_map(own).collect::<Vec<_>>());
    }
    move |of| {
        let linked = of.name.as_str();
        let written = spellings.written(linked);
        names.iter().any(|n| n == written || n == linked)
    }
}

/// Every name `t`'s statement and tactics spell.
pub(crate) fn theorem_names(t: &crate::ast::Theorem) -> Vec<String> {
    proof_names(Some(&t.claim), &t.tactics)
}

/// Every expression `steps` spell.
fn tactic_exprs<'t>(steps: &'t [crate::ast::TacticAt], out: &mut Vec<&'t Expr>) {
    use crate::ast::Tactic;
    for s in steps {
        match &s.tactic {
            Tactic::Exact(e) | Tactic::Apply(e) => out.push(e),
            Tactic::Rw(es) | Tactic::Simp(es) => out.extend(es),
            Tactic::Cases(e, arms) => {
                out.push(e);
                arms.iter().for_each(|a| tactic_exprs(&a.tactics, out))
            }
            Tactic::Induction(_, arms) => arms.iter().for_each(|a| tactic_exprs(&a.tactics, out)),
            Tactic::Intro(_)
            | Tactic::Ring
            | Tactic::Bounds
            | Tactic::Rfl
            | Tactic::Omega
            | Tactic::Decide
            | Tactic::Turns => {}
        }
    }
}

/// Every claim and tactic expression of `p`, an impl's proofs and a protocol's
/// statements included.
pub(crate) fn proof_exprs(p: &Program) -> Vec<&Expr> {
    let mut out = Vec::new();
    let laws = p.protocols.iter().flat_map(|p| &p.theorems);
    for t in p.theorems.iter().chain(&p.lemmas).chain(laws) {
        out.push(&t.claim);
        tactic_exprs(&t.tactics, &mut out);
    }
    for q in p.impls.iter().flat_map(|i| &i.proofs) {
        tactic_exprs(&q.tactics, &mut out);
    }
    out
}

/// Every name `claim` and `steps` spell.
pub(crate) fn proof_names(claim: Option<&Expr>, steps: &[crate::ast::TacticAt]) -> Vec<String> {
    let mut exprs: Vec<&Expr> = claim.into_iter().collect();
    tactic_exprs(steps, &mut exprs);
    let mut out = Vec::new();
    for e in exprs {
        crate::ast::each_expr_in(e, &mut |x| {
            named(x, &mut out);
            true
        });
    }
    out
}

/// Adds the names a variable, a call or a member spells: `ns.name` cites `name` of a
/// namespace, or `name` of a type's impl.
fn named(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Var { name, .. } | Expr::Call { name, .. } => out.push(name.clone()),
        Expr::Field { expr, field, .. } => {
            if let Expr::Var { name, .. } = &**expr {
                out.push(format!("{name}.{field}"));
            }
            out.push(field.clone());
        }
        _ => {}
    }
}

/// What a host does with the program it checks, which decides what a load
/// reads of std and what the placer builds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    /// Emits nothing (`vyrn check`): every non-generic std body is given, and
    /// the placer skips the facts only an emitter reads.
    Check,
    /// Emits, and reports on every body it judges, so it reads each body
    /// whole: `vyrn why`, the editor and the test suites. A host that
    /// declares nothing is one.
    Report,
    /// Emits a module and reports on nothing a run does not reach, so a std
    /// body only gen fns reach is given (`loader::parse_reached`).
    Emit,
}

/// Declares what this thread's host does with the programs it checks.
pub fn declare(host: Host) {
    HOST.with(|h| h.set(host));
}

/// What this thread's host does ([`declare`]).
pub fn host() -> Host {
    HOST.with(std::cell::Cell::get)
}

/// Whether the host emits from the program it checks.
pub fn emitting() -> bool {
    host() != Host::Check
}

/// Runs `f` as a [`Host::Check`], then restores the host: a std module's own
/// load writes the rows `vyrn check` would, under any host.
pub fn emitting_nothing<T>(f: impl FnOnce() -> T) -> T {
    hosted(Host::Check, f)
}

/// Runs `f` as a `host`, then restores the host.
pub fn hosted<T>(host: Host, f: impl FnOnce() -> T) -> T {
    let host = HOST.with(|h| h.replace(host));
    let out = f();
    HOST.with(|h| h.set(host));
    out
}

/// The judgment cache of the program's session, open for one analysis. It
/// copies the program's module hashes once rather than cloning the map per
/// body.
///
/// A served body is not built, so the placer adds no release rows for it and
/// folds none of its frames into the core's facts. Only a host that reads
/// refusals and lowers nothing (the editor) arms the memo
/// ([`crate::session::Session::new`]). Within one analysis the missing rows
/// cannot reach another body: `place_frames` keys every table by node, and a
/// body's other instances share its key's module and hash.
pub struct Judgments<'a> {
    hashes: std::collections::BTreeMap<String, String>,
    /// The root module's key where the session keys the root's bodies too.
    root: Option<String>,
    /// The declaration fingerprint this analysis reads and writes under.
    fp: u64,
    memo: &'a std::sync::Mutex<Judged>,
}

impl<'a> Judgments<'a> {
    /// Opens the cache for `program`, or returns `None` where its session arms
    /// no memo. Drops every entry if the declaration fingerprint moved.
    pub fn open(program: &'a Program) -> Option<Judgments<'a>> {
        let (memo, keyed) = program.session.get()?.judge_memo()?;
        let fp = declaration_fingerprint(program);
        let mut j = locked(memo);
        if j.0 != fp {
            *j = (fp, HashMap::new(), HashMap::new());
        }
        // The root has no hash of its own ([`Program::module_hashes`]); its
        // bodies' keys hold an empty one.
        let mut hashes = program.module_hashes.clone();
        let root = (keyed == crate::session::Memo::Every).then(|| program.spellings.root.clone());
        if let Some(r) = &root {
            hashes.insert(r.clone(), String::new());
        }
        Some(Judgments {
            hashes,
            root,
            fp,
            memo,
        })
    }

    /// Returns `None` for the root module, which a keystroke edits, unless the
    /// session keys every module, and for a module the loader recorded no hash for.
    pub fn key(&self, module: Option<&str>, spelling: &str) -> Option<JudgmentKey> {
        let m = module.or(self.root.as_deref())?;
        let h = self.hashes.get(m)?;
        Some((m.to_string(), h.clone(), spelling.to_string()))
    }

    /// Takes the entry recorded for `key` out of the memo. The caller puts
    /// back each entry it serves. An analysis under another fingerprint since
    /// [`Judgments::open`] leaves nothing to take.
    pub fn take(&self, key: &JudgmentKey) -> Option<Judgment> {
        let mut j = locked(self.memo);
        (j.0 == self.fp).then(|| j.1.remove(key)).flatten()
    }

    /// Takes every theorem's entry out of the memo, by its key
    /// ([`proof_keys`]). The caller puts back the entries of the program's
    /// theorems ([`Judgments::put_proofs`]).
    pub fn take_proofs(&self) -> HashMap<u64, Proved> {
        let mut j = locked(self.memo);
        match j.0 == self.fp {
            true => std::mem::take(&mut j.2),
            false => HashMap::new(),
        }
    }

    /// Keeps `proofs` as the memo's theorems.
    pub fn put_proofs(&self, proofs: HashMap<u64, Proved>) {
        let mut j = locked(self.memo);
        if j.0 == self.fp {
            j.2 = proofs;
        }
    }

    /// Tallies one keyed body or theorem, served or judged.
    pub fn tally(&self, served: bool) {
        TALLY.with(|t| {
            let (judged, reused) = t.get();
            match served {
                true => t.set((judged, reused + 1)),
                false => t.set((judged + 1, reused)),
            }
        });
    }

    /// Records what a body earned. The caller writes an entry only for an
    /// inert body, which only it can tell.
    pub fn put(&self, key: JudgmentKey, judgment: Judgment) {
        let mut j = locked(self.memo);
        if j.0 == self.fp {
            j.1.insert(key, judgment);
        }
    }
}

/// Returns `(judged, reused)` since [`reset_judgment_tally`].
pub fn judgment_tally() -> (u64, u64) {
    TALLY.with(|t| t.get())
}

pub fn reset_judgment_tally() {
    TALLY.with(|t| t.set((0, 0)));
}

/// Hashes every declaration the kernel's judgment of an imported module's body
/// can read across a module boundary, and no function body, so an edit inside
/// one body re-judges no other. It includes each parameter's capability (`read
/// x` to `consume x` changes what every caller owes), each parameter's and
/// result's `where` clause (a caller's fact verdict reads them), each
/// projection's whole body (it is inlined into its callers), and each
/// validated type's predicate and module-state initializer, and the modules
/// the manifest's `proved` key names (a body there refuses every check it
/// keeps). The parts are sorted first because three
/// sources are hash maps. Every part but a projection is written without its
/// positions and docs ([`unplaced`]), so a line moved or a doc edited in the
/// root moves no part; a projection's expansion keeps its lines, which an
/// imported caller's refusal quotes.
///
/// It leaves out the root's functions and module state, which no imported body
/// reads: no module imports the root, and the link leaves every declared name
/// unique. Two kinds of root function stay in, because a module reaches them
/// without importing them: an `extern` (the link keeps the root's copy of a
/// shared one), and one under a name every module can spell without declaring
/// it (a builtin, a protocol member or a projection), which the core resolves
/// by name alone (`ArgCaps::named`). The root's impl methods stay in through
/// their `impl` blocks, and its types and protocols stay in: an imported
/// generic is instantiated at a root type and dispatches to the root's impls.
fn declaration_fingerprint(program: &Program) -> u64 {
    let spelled: HashSet<&str> = (program.protocols.iter())
        .flat_map(|p| p.methods.iter().map(|m| m.name.as_str()))
        .chain((program.impls.iter()).flat_map(|i| i.places.iter().map(|p| p.name.as_str())))
        .collect();
    let read = |f: &&Function| {
        f.module.is_some()
            || f.is_extern
            || spelled.contains(f.name.as_str())
            || crate::prelude::builtin(&f.name).is_some()
    };
    let sig = |f: &Function| {
        let mut s = String::from("f");
        crate::checker::recheck::head(&mut s, f);
        s
    };
    let mut parts: Vec<String> =
        Vec::with_capacity(program.functions.len() + program.type_decls.len());
    parts.extend(program.functions.iter().filter(read).map(&sig));
    for t in &program.type_decls {
        parts.push(format!(
            "t{:?}/{}<{:?}>={:?}|{}",
            t.module,
            t.name,
            t.type_params,
            t.base,
            unplaced(&t.predicate)
        ));
    }
    for g in program.globals.iter().filter(|g| g.module.is_some()) {
        parts.push(format!(
            "g{:?}/{}:{:?}|{}|{:?}",
            g.module, g.name, g.ty, g.mutable as u8, g.init
        ));
    }
    parts.extend(program.proved.iter().map(|m| format!("v{m:?}")));
    for p in &program.protocols {
        parts.push(format!(
            "p{:?}/{}<{:?}>={}",
            p.module,
            p.name,
            p.assoc,
            unplaced(&p.methods)
        ));
    }
    for i in &program.impls {
        let mut bounds: Vec<String> = i
            .type_bounds
            .iter()
            .map(|(k, v)| format!("{k}:{v:?}"))
            .collect();
        bounds.sort_unstable();
        parts.push(format!(
            "i{}/{:?}<{:?}{:?}>{:?}",
            i.protocol, i.ty, i.type_params, bounds, i.assoc
        ));
        parts.extend(i.methods.iter().map(&sig));
        parts.extend(i.places.iter().map(|p| format!("j{p:?}")));
    }
    parts.sort_unstable();
    let mut h: u64 = 0xcbf29ce484222325;
    for p in &parts {
        for b in p.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_read_the_seeded_rows() {
        let none = HashSet::new();
        assert!(views(crate::project::AT, &none));
        // Every engine copies `bytes`, so its result is owned.
        assert!(!views("bytes", &none), "a copy is not a view");
        assert!(
            !views("text$stringFromBytes", &none),
            "its inverse allocates"
        );
    }
}
