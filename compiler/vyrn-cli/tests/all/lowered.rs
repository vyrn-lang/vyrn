//! Gates the lowered form against the direct backend.
//!
//! The backend's instance list (recorded by `vyrn_codegen::observe`) must equal the
//! lowering's, up to the rules on [`InstRule`]. At every `Call` and `Prim` of the core the
//! emitter emits, the type it derives from the callee or the operator must equal the
//! checker's producer type on the row, up to a [`Rule`]; that count grows as the core takes
//! bodies. Every boundary crossing takes the rung the plan places. It runs in-process because
//! the compared answers never cross a process boundary.

use vyrn_frontend::loader::DiskResolver;
use vyrn_frontend::norm::Norm;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use vyrn_frontend::hash::QuickMap;

use vyrn_codegen::observe;
use vyrn_frontend::ast::{Arg, Bound, Head, Program, Type, TypeDecl};
use vyrn_frontend::layout::Rung;
use vyrn_frontend::types::{decl_map, mentions_param, resolve};

/// Not `canonicalize`: on Windows that returns a `\\?\` verbatim path, which the
/// loader silently treats as "no std root", so the corpus loads without `std/json`.
fn repo_root() -> PathBuf {
    let mut d = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    d.pop();
    d.pop();
    d
}

fn load(path: &std::path::Path) -> Result<Program, String> {
    let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let root = path.to_string_lossy().replace('\\', "/");
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(repo_root().join("std").to_string_lossy().replace('\\', "/")),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    vyrn_lower::load(
        &src,
        &root,
        &opts,
        &DiskResolver,
        Some(&*vyrn_genwasm::engine()),
    )
    .map_err(|d| {
        d.first()
            .map(|d| d.render())
            .unwrap_or_else(|| "load failed".into())
    })
}

/// The corpus, sorted, so a failure names the same example on every machine.
fn corpus() -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(repo_root().join("examples"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no examples found");
    names
}

/// Spells an instance as its callee and type arguments resolved through every alias
/// ([`deep`]), because the backend and the lowering reach one instance by different
/// routes (`Age` and `Int64`). Not `mangle_name`: two records mangle alike (#165).
fn inst_key(name: &str, args: &[Bound], decls: &QuickMap<String, TypeDecl>) -> String {
    if args.is_empty() {
        return name.to_string();
    }
    let args: Vec<String> = (args.iter())
        .map(|a| match a {
            Bound::Type(t) => deep(t, decls, 0).to_string(),
            b => b.to_string(),
        })
        .collect();
    format!("{name}<{}>", args.join(", "))
}

/// Why two answers about one type differ. A difference that fits no rule fails the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Rule {
    /// The two spell the same type. `MaybeAge` and `Option<Int64>`, `Age` and
    /// `Int64`, `User` and its record shape: each engine resolves a declared
    /// name at a different point, and `types::resolve` is the referee.
    SameAfterResolve,
    /// One side wrote its DEFAULT where nothing constrained the position: the
    /// element type of `[]`, the unused side of a `Result`. The value is coerced
    /// immediately afterwards, so no program notices. The positions are ones the
    /// form's has-derivation does not settle: a `match` arm's, a wasm local's.
    DefaultedPosition,
    /// A heap array against a fixed-size one, or a `BoundedArray`: the literal's
    /// own type against the type it is stored as.
    ArrayShape,
    /// One side is strictly less specific: it kept a type parameter, or dropped
    /// a generic's arguments (`Crate` for `Crate<Cargo>`).
    LessSpecific,
    /// One side is `Never`: a `match` whose every arm leaves the function has no
    /// value to have a type, so the backends type it as the bottom and the
    /// checker types it as the destination. Both are right about a value that is
    /// never produced.
    Diverges,
}

#[derive(Default)]
struct Tally {
    examples: usize,
    unloadable: usize,
    instances: usize,
    /// Core right-hand sides the emitter typed from the callee or the operator,
    /// compared against the checker's producer type on the row.
    typed: usize,
    /// ...of which this many differed under a [`Rule`].
    typed_ruled: usize,
    /// Instantiations the backend emitted that the lowering's worklist lacks.
    missing: usize,
    /// ...and the other direction, which each needs an [`InstRule`].
    extra: usize,
    unresolved: usize,
    /// Boundary crossings that took the rung the plan places,
    /// and the ones that took another.
    rungs_planned: usize,
    rungs_unruled: usize,
    /// ...and of those, a pair the plan refuses that an engine walked past, or the
    /// reverse: a compile error on one target and a bit reinterpretation on another.
    rungs_terminal: usize,
}

/// What the gate saw: one root's, or the corpus's merged in source order, so a
/// map that keeps the first example names the first root in source order.
#[derive(Default)]
struct Seen {
    t: Tally,
    lint_failures: Vec<String>,
    /// A call the worklist stopped following for a reason other than the bound.
    stopped: Vec<String>,
    rules: BTreeMap<Rule, usize>,
    /// Release steps placed inside a lambda body: a fact about the placement no
    /// engine reports. At zero, a lifted lambda's shell has nothing to unwind.
    rel_lambda: usize,
    inst_rules: BTreeMap<InstRule, usize>,
    /// (planned rung, rung taken) -> count, and the ones no rule explains.
    ladder: BTreeMap<(Rung, Rung), usize>,
    unruled: BTreeMap<(Rung, Rung), BTreeSet<String>>,
    /// Spelled instance -> example.
    missing: BTreeMap<String, String>,
    /// An instance the lowering has that no rule explains away -> example.
    extra: BTreeMap<String, String>,
    /// (kind, callee or operator, checker's type, emitter's type) -> (count, example).
    typing_diffs: BTreeMap<(&'static str, String, String, String), (usize, String)>,
}

impl Seen {
    /// Adds `o`, a root later in source order than every root already merged.
    fn merge(&mut self, o: Seen) {
        let (t, u) = (&mut self.t, o.t);
        t.examples += u.examples;
        t.unloadable += u.unloadable;
        t.instances += u.instances;
        t.typed += u.typed;
        t.typed_ruled += u.typed_ruled;
        t.missing += u.missing;
        t.extra += u.extra;
        t.unresolved += u.unresolved;
        t.rungs_planned += u.rungs_planned;
        t.rungs_unruled += u.rungs_unruled;
        t.rungs_terminal += u.rungs_terminal;
        self.lint_failures.extend(o.lint_failures);
        self.stopped.extend(o.stopped);
        for (k, n) in o.rules {
            *self.rules.entry(k).or_insert(0) += n;
        }
        self.rel_lambda += o.rel_lambda;
        for (k, n) in o.inst_rules {
            *self.inst_rules.entry(k).or_insert(0) += n;
        }
        for (k, n) in o.ladder {
            *self.ladder.entry(k).or_insert(0) += n;
        }
        for (k, v) in o.unruled {
            self.unruled.entry(k).or_default().extend(v);
        }
        for (k, v) in o.missing {
            self.missing.entry(k).or_insert(v);
        }
        for (k, v) in o.extra {
            self.extra.entry(k).or_insert(v);
        }
        for (k, (n, first)) in o.typing_diffs {
            self.typing_diffs.entry(k).or_insert((0, first)).0 += n;
        }
    }
}

/// Why the lowering's instance list and a backend's differ. A difference that fits
/// no rule fails the run; each rule is a target fact, not a language decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum InstRule {
    /// A `gen fn` runs in the compiler's interpreter at generation
    /// time and is never called in a shipped binary, so the emitter emits no
    /// body for it. The lowering has one, because the program does.
    GenFn,
    /// No entry reaches the function over the World's calls
    /// (`vyrn_lower::World::runs`), so the emitter lowers no body for it, or
    /// each call of this instance is in such a body.
    Unreached,
    /// Each `x.length` or `for` states the member's arithmetic in place, so no
    /// call of it is left ([`read_in_place`]).
    ReadInPlace,
    /// Its body stands in a loop of the caller (`vyrn_lower::join`): the body as
    /// written calls this instance, and the emitted one does not.
    Joined,
}

/// Whether `f` is a `size` or `length` member whose body returns one expression.
fn read_in_place(f: &vyrn_frontend::ast::Function) -> bool {
    let member = [("Iterate$", "$size"), ("Length$", "$length")]
        .iter()
        .any(|(of, m)| f.name.starts_with(of) && f.name.ends_with(m));
    let one = |b: &vyrn_frontend::ast::Block| {
        matches!(
            &b.stmts[..],
            [vyrn_frontend::ast::Stmt::Return { value: Some(_), .. }]
        )
    };
    member && f.body.written().is_some_and(one)
}

/// Which rule, if any, explains `a` against `b`. `None` means the gate fails.
/// Resolve first, so an alias never looks like a default.
fn rule(a: &Type, b: &Type, decls: &QuickMap<String, TypeDecl>) -> Option<Rule> {
    if a == b {
        return None;
    }
    if matches!(a, Type::Never) || matches!(b, Type::Never) {
        return Some(Rule::Diverges);
    }
    let (ra, rb) = (deep(a, decls, 0), deep(b, decls, 0));
    if ra == rb {
        return Some(Rule::SameAfterResolve);
    }
    if mentions_param(&ra) != mentions_param(&rb) || dropped_args(a, b) {
        return Some(Rule::LessSpecific);
    }
    if array_shape(&ra, &rb) {
        return Some(Rule::ArrayShape);
    }
    // Both spellings: `Validation<Unit>` against `Validation<Person>` is one
    // defaulted argument before the alias is expanded and two differing enum
    // payloads after it, and either reading is the same fact.
    if defaulted(a, b) || defaulted(&ra, &rb) {
        return Some(Rule::DefaultedPosition);
    }
    None
}

/// [`resolve`] at every level, not only the outermost: `Option<Response>` is not
/// a name, so `resolve` leaves the record inside it. Bounded because a type may
/// name itself.
fn deep(t: &Type, decls: &QuickMap<String, TypeDecl>, depth: usize) -> Type {
    if depth > 6 {
        return t.clone();
    }
    let t = resolve(t, decls);
    let d = |x: &Type| Box::new(deep(x, decls, depth + 1));
    match &t {
        // `resolve` answers `Enum` for `Option` and `Result`, so a payload that is
        // a name stays unresolved unless the walk descends here.
        Type::Enum(vs) => Type::Enum(
            vs.iter()
                .map(|v| vyrn_frontend::ast::EnumVariant {
                    name: v.name.clone(),
                    payload: v
                        .payload
                        .iter()
                        .map(|p| deep(p, decls, depth + 1))
                        .collect(),
                })
                .collect(),
        ),
        Type::Fn(ps, r) => Type::Fn(ps.iter().map(|p| deep(p, decls, depth + 1)).collect(), d(r)),
        Type::App(n, args) => Type::App(
            n.clone(),
            (args.iter())
                .map(|a| match a {
                    Arg::Type(a) => Arg::Type(deep(a, decls, depth + 1)),
                    a => a.clone(),
                })
                .collect(),
        ),
        Type::Record(fields) => Type::Record(
            fields
                .iter()
                .map(|f| vyrn_frontend::ast::Field {
                    name: f.name.clone(),
                    ty: deep(&f.ty, decls, depth + 1),
                    placed: f.placed,
                })
                .collect(),
        ),
        _ => t,
    }
}

/// `Crate` where the other said `Crate<Cargo>`: the generic's arguments are gone.
fn dropped_args(a: &Type, b: &Type) -> bool {
    matches!((a, b), (Type::App(Head::Decl(x), _), Type::Named(y)) | (Type::Named(y), Type::App(Head::Decl(x), _)) if x == y)
}

/// `Array<E>` against `Array<E, N>` or `BoundedArray<E, N>`, at the top or under
/// one container.
fn array_shape(a: &Type, b: &Type) -> bool {
    let elem = |t: &Type| t.elem().cloned();
    match (elem(a), elem(b)) {
        (Some(x), Some(y)) => {
            x == y || array_shape(&x, &y) || defaulted(&x, &y) || defaulted(&y, &x)
        }
        _ => false,
    }
}

/// Every position the two differ at has a DEFAULT on one side: `Int64` for an
/// integer, `Float64` for a float, and `Int64` again for the element of an empty
/// container or the unused arm of a sum, which is the same default reused.
fn defaulted(a: &Type, b: &Type) -> bool {
    fn walk(a: &Type, b: &Type) -> bool {
        if a == b {
            return true;
        }
        if matches!(a, Type::Int | Type::Float | Type::Unit)
            || matches!(b, Type::Int | Type::Float | Type::Unit)
        {
            return true;
        }
        match (a, b) {
            // `Option` and `Result` resolve to variant lists, so the defaulted half
            // is a payload rather than a type argument.
            (Type::Enum(v1), Type::Enum(v2)) if v1.len() == v2.len() => {
                v1.iter().zip(v2).all(|(x, y)| {
                    x.name == y.name
                        && x.payload.len() == y.payload.len()
                        && x.payload.iter().zip(&y.payload).all(|(p, q)| walk(p, q))
                })
            }
            // `Array<T, N>` and `BoundedArray<T, N>` compare their elements only.
            (Type::App(n1, a1), Type::App(n2, a2)) if n1 == n2 && a1.len() == a2.len() => {
                a1.iter().zip(a2).all(|(x, y)| match (x, y) {
                    (Arg::Type(x), Arg::Type(y)) => walk(x, y),
                    _ => matches!(n1, Head::Intrinsic(_)) || x == y,
                })
            }
            (Type::Fn(p1, r1), Type::Fn(p2, r2)) if p1.len() == p2.len() => {
                p1.iter().zip(p2).all(|(x, y)| walk(x, y)) && walk(r1, r2)
            }
            _ => false,
        }
    }
    walk(a, b)
}

#[test]
fn the_backend_agrees_with_the_lowering_and_the_checker() {
    // Every walk here recurses over the AST, and a test thread gets 2 MiB. With
    // VYRN_THREADS=1, in_parallel walks every root on this thread.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let roots = corpus();
            let weight = |p: &PathBuf| std::fs::metadata(p).map_or(0, |m| m.len() as usize);
            let mut all = Seen::default();
            // The emitter's own in_parallel nests inside each root's walk.
            for s in vyrn_frontend::par::in_parallel(&roots, weight, || (), |_, p| walk(p)) {
                all.merge(s);
            }
            gate(all)
        })
        .unwrap()
        .join()
        .unwrap();
}

/// What the gate sees of one root. The observe hooks are thread-local, so a
/// root's recording starts and ends on the thread that walks it.
fn walk(path: &std::path::Path) -> Seen {
    let mut s = Seen::default();
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    s.t.examples += 1;
    // `memo` holds one expansion per access site, shared by the lowering and
    // the backend; without it each walk lands on its own addresses.
    let Ok(program) = load(path) else {
        // An expected check failure or a generator needing a cache.
        s.t.unloadable += 1;
        return s;
    };

    let decls = decl_map(&program);
    let lowered = vyrn_lower::lower(&program);
    for problem in vyrn_lower::lint(&lowered) {
        s.lint_failures.push(format!("{name}: {problem}"));
    }
    s.t.instances += lowered.instances.len();
    // The only legal reason the worklist stops following a call is the
    // monomorphization bound (`examples/polyrecursion.vyrn` needs it).
    for u in &lowered.unresolved {
        s.t.unresolved += 1;
        if u.why != vyrn_lower::Why::PastTheLimit {
            (s.stopped).push(format!(
                "{name}: the worklist stopped at `{}` -> `{}`: {}",
                u.caller, u.callee, u.why
            ));
        }
    }

    let mut lowering: BTreeSet<String> = Default::default();
    for inst in &lowered.instances {
        lowering.insert(inst_key(&inst.func.name, &inst.type_args, &decls));
    }

    for inst in &lowered.instances {
        for rel in &inst.releases {
            if lowered.lambda_bodies.contains(&rel.site) {
                s.rel_lambda += 1;
            }
        }
    }

    observe::start();
    let world = vyrn_lower::analyze(&program);
    let runs = |f: &str| world.runs(f);
    let wasm = vyrn_codegen::direct::compile(
        &program,
        world.clone(),
        &vyrn_codegen::direct::no_translator,
    );
    observe::stop();
    let insts = observe::take_insts();
    let crossings = observe::take_crossings();
    let typings = observe::take_typings();
    if wasm.is_err() {
        return s;
    }

    // Every boundary crossing against the plan, keyed by the type pair
    // because `coerce` is reached from call sites no node identifies.
    for c in &crossings {
        let planned = vyrn_frontend::layout::coerce_plan(&c.from, &c.to, &decls);
        *s.ladder.entry((planned, c.rung)).or_insert(0) += 1;
        if planned == c.rung {
            s.t.rungs_planned += 1;
            continue;
        }
        s.t.rungs_unruled += 1;
        if planned == Rung::Refuse || c.rung == Rung::Refuse {
            s.t.rungs_terminal += 1;
        }
        s.unruled
            .entry((planned, c.rung))
            .or_default()
            .insert(format!("`{}` -> `{}` ({name})", c.from, c.to));
    }

    // The emitter's own typing of each core right-hand side against the
    // checker's producer type on the row.
    for ty in &typings {
        s.t.typed += 1;
        if ty.got == ty.checker {
            continue;
        }
        if let Some(r) = rule(&ty.checker, &ty.got, &decls) {
            s.t.typed_ruled += 1;
            *s.rules.entry(r).or_insert(0) += 1;
            continue;
        }
        s.typing_diffs
            .entry((
                ty.kind,
                ty.what.clone(),
                ty.checker.to_string(),
                ty.got.to_string(),
            ))
            .or_insert_with(|| (0, name.clone()))
            .0 += 1;
    }

    // The lowering's worklist against the backend's. A body only the backend
    // has is a hole in the lowering; a body only the lowering has is a
    // target fact and must name its rule.
    let mut backend: BTreeSet<String> = Default::default();
    for i in &insts {
        let k = inst_key(&i.name, &i.args, &decls);
        if !lowering.contains(&k) {
            s.t.missing += 1;
            s.missing.entry(k.clone()).or_insert(name.clone());
        }
        backend.insert(k);
    }
    let by_name: QuickMap<&str, &vyrn_frontend::ast::Function> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    // Each instance's callers. An instance only unreached bodies call is
    // unreached, though another instance of its function runs. The body of a
    // `gen fn` is unreached too, since the compiler alone runs it.
    let mut callers: QuickMap<String, Vec<String>> = QuickMap::default();
    for inst in &lowered.instances {
        let from = inst_key(&inst.func.name, &inst.type_args, &decls);
        for (callee, solved) in &inst.calls {
            let Some(f) = by_name.get(callee.as_str()) else {
                continue;
            };
            let args = f.type_params.iter().map(|p| solved.get(&p.name).cloned());
            let Some(args) = args.collect::<Option<Vec<_>>>() else {
                continue;
            };
            let mut to = inst_key(callee, &args, &decls);
            if !lowering.contains(&to) {
                // The instances of a shared constant are one, which takes it as a hidden argument.
                let open: Vec<Bound> = (args.iter().zip(&f.type_params))
                    .map(|(a, p)| match a {
                        Bound::Const(_) => Bound::Const(Norm::param(p.name.clone())),
                        a => a.clone(),
                    })
                    .collect();
                to = inst_key(callee, &open, &decls);
            }
            callers.entry(to).or_default().push(from.clone());
        }
    }
    let mut idle: BTreeSet<&str> = (lowering.iter())
        .filter(|k| {
            let f = k.split('<').next().unwrap_or(k);
            // A side of a theorem is placed where it is used, and no call names it.
            !runs(f) || by_name.get(f).is_some_and(|f| f.is_gen || f.is_side())
        })
        .map(String::as_str)
        .collect();
    // Measure: the instances not idle yet.
    loop {
        let before = idle.len();
        for k in lowering.iter().filter(|k| !backend.contains(*k)) {
            let by = callers.get(k).map_or(&[][..], Vec::as_slice);
            if !by.is_empty() && by.iter().all(|c| c == k || idle.contains(c.as_str())) {
                idle.insert(k);
            }
        }
        if idle.len() == before {
            break;
        }
    }
    let calls = |b: &vyrn_frontend::core::Body| -> BTreeSet<String> {
        use vyrn_frontend::core::{rows, Rhs, St};
        rows(&b.stmts)
            .filter_map(|(s, _)| match s {
                St::Let(_, Rhs::Call { callee, solved, .. }) => {
                    let args: Vec<Bound> = solved.iter().map(|(_, b)| b.clone()).collect();
                    Some(inst_key(callee, &args, &decls))
                }
                _ => None,
            })
            .collect()
    };
    let joined: BTreeSet<String> = (program.functions.iter())
        .filter_map(|f| Some((world.body_of(&f.name)?, world.emitted_of(&f.name)?)))
        .flat_map(|(written, emitted)| &calls(written) - &calls(emitted))
        .collect();
    for k in &lowering {
        if backend.contains(k) {
            continue;
        }
        s.t.extra += 1;
        let f = k.split('<').next().unwrap_or(k);
        // No rule for the higher-order shell on purpose: a specialization
        // keys back to the same (callee, type arguments) the lowering built,
        // so a shell that shows up here is a real difference.
        match by_name.get(f) {
            Some(f) if f.is_gen => *s.inst_rules.entry(InstRule::GenFn).or_insert(0) += 1,
            Some(f) if read_in_place(f) => {
                *s.inst_rules.entry(InstRule::ReadInPlace).or_insert(0) += 1
            }
            Some(_) if idle.contains(k.as_str()) => {
                *s.inst_rules.entry(InstRule::Unreached).or_insert(0) += 1
            }
            Some(_) if joined.contains(k) => {
                *s.inst_rules.entry(InstRule::Joined).or_insert(0) += 1
            }
            _ => {
                s.extra.entry(k.clone()).or_insert(name.clone());
            }
        }
    }
    s
}

fn gate(s: Seen) {
    let Seen {
        t,
        mut lint_failures,
        stopped,
        rules,
        rel_lambda,
        inst_rules,
        ladder,
        unruled,
        missing,
        extra,
        typing_diffs,
    } = s;
    eprintln!(
        "corpus gate: {} examples ({} did not link), {} instances, {} calls the worklist stopped following",
        t.examples, t.unloadable, t.instances, t.unresolved
    );
    eprintln!(
        "  every difference, by rule: {rules:?}
  instantiations: {} the backend emitted and the lowering does not have, {} the other way, by rule: {inst_rules:?}",
        t.missing, t.extra
    );

    eprintln!("  {rel_lambda} release steps placed inside a lambda body");
    eprintln!(
        "  {} boundary crossings took the planned rung, {} took another          ({} of them terminal)",
        t.rungs_planned, t.rungs_unruled, t.rungs_terminal
    );
    for ((planned, took), n) in &ladder {
        eprintln!("    ladder: plan {planned:?}, took {took:?} x{n}");
    }
    for (k, ex) in &unruled {
        let mut it = ex.iter();
        eprintln!(
            "    UNRULED {k:?} {} distinct pairs: {:?}",
            ex.len(),
            it.by_ref().take(12).collect::<Vec<_>>()
        );
    }
    eprintln!(
        "  {} core right-hand sides typed by the emitter, {} differing from the checker under a rule",
        t.typed, t.typed_ruled
    );

    let mut report = String::new();
    if !typing_diffs.is_empty() {
        let lines: Vec<String> = typing_diffs
            .iter()
            .map(|((kind, what, rec, got), (n, first))| {
                format!("{n:5}x  {kind} {what}: checker `{rec}`, emitter `{got}`  (first: {first})")
            })
            .collect();
        report.push_str(&format!(
            "the emitter types {} core right-hand sides differently from the checker:
{}
",
            lines.len(),
            lines.join(
                "
"
            )
        ));
    }
    if !missing.is_empty() {
        let lines: Vec<String> = missing
            .into_iter()
            .map(|(k, ex)| format!("  emitted `{k}`  (first: {ex})"))
            .collect();
        report.push_str(&format!(
            "a backend instantiated {} bodies the lowering's worklist does not              have:
{}

note: the lowering is the worklist now. A body only a              backend knows about is a decision that is still in a backend.
",
            lines.len(),
            lines.join("
")
        ));
    }
    if !extra.is_empty() {
        let lines: Vec<String> = extra
            .into_iter()
            .map(|(k, ex)| format!("  `{k}`  (first: {ex})"))
            .collect();
        report.push_str(&format!(
            "the lowering built {} instances neither backend emitted, and no \
             rule explains them:\n{}\n",
            lines.len(),
            lines.join("\n")
        ));
    }
    if !stopped.is_empty() {
        report.push_str(&format!(
            "the worklist stopped short of the bound:\n  {}\n",
            stopped.join("\n  ")
        ));
    }
    if !lint_failures.is_empty() {
        lint_failures.sort();
        lint_failures.dedup();
        report.push_str(&format!(
            "the lowered form failed its own lint:\n  {}\n",
            lint_failures.join("\n  ")
        ));
    }
    assert!(report.is_empty(), "{report}");

    // The terminal rung first: it is a program compiling on one target only.
    // Emitters ask the plan, so this fails only if one grows a rung of its own.
    assert_eq!(
        t.rungs_terminal, 0,
        "{} boundary crossings are at the end of one ladder and not the other —          see the UNRULED lines above",
        t.rungs_terminal
    );
    assert_eq!(
        t.rungs_unruled, 0,
        "{} boundary crossings took a rung the plan does not place — see the          UNRULED lines above",
        t.rungs_unruled
    );
    // A shadow that observes nothing asserts nothing.
    assert!(
        t.rungs_planned > 10_000,
        "only {} boundary crossings took the planned rung — the ladder shadow stopped          seeing the corpus",
        t.rungs_planned
    );

    // The typing witness grows as the core takes bodies. Measured 388,336.
    assert!(
        t.typed > 300_000,
        "only {} core right-hand sides were typed by the emitter — the typing          witness stopped seeing the corpus",
        t.typed
    );

    // The same floor for the instance comparison.
    assert!(
        t.extra > 0 && t.instances > 1_000,
        "the instance comparison stopped seeing the corpus: {} instances, {} \
         explained differences",
        t.instances,
        t.extra
    );
}

/// The plan at the pairs the corpus does not reach: the ends of the ladder, and
/// the rung order, which a green corpus cannot see.
/// The lowering's worklist already stopped past the limit, so the emitter
/// refuses before it emits a body: each instance below the limit would emit
/// a copy as large as its type, 2^k parts at depth k.
#[test]
fn a_program_past_the_instantiation_limit_emits_no_body() {
    let program = load(&repo_root().join("examples/polyrecursion.vyrn")).expect("it loads");
    observe::start();
    let wasm = vyrn_codegen::direct::compile(
        &program,
        vyrn_lower::analyze(&program),
        &vyrn_codegen::direct::no_translator,
    );
    observe::stop();
    let e = wasm.expect_err("past the limit");
    assert!(e.contains(vyrn_codegen::MONO_LIMIT_NEEDLE), "{e}");
    assert_eq!(observe::take_insts().len(), 0);
}

#[test]
fn the_plan_places_the_rungs_the_two_ladders_were_read_at() {
    use vyrn_frontend::layout::Rung as R;
    let decls: QuickMap<String, TypeDecl> = QuickMap::default();
    let plan = |a: &Type, b: &Type| vyrn_frontend::layout::coerce_plan(a, b, &decls);
    let i8t = Type::IntN {
        bits: 8,
        signed: true,
    };
    let u8t = Type::IntN {
        bits: 8,
        signed: false,
    };
    // The one place the order is observable: a plan that put its shape shortcut
    // first would answer `Identity` for two integers of one width.
    assert_eq!(plan(&i8t, &u8t), R::Resize);
    assert_eq!(plan(&i8t, &i8t), R::Identity);
    assert_eq!(plan(&Type::Int, &Type::Float), R::FloatCross);
    assert_eq!(plan(&Type::Never, &Type::string()), R::Never);
    // The end: nothing in the ladder reconciles these.
    assert_eq!(plan(&Type::string(), &Type::Int), R::Refuse);
    assert_eq!(plan(&Type::string(), &Type::Param("T".into())), R::Refuse);
}

// The coercion census: one row per site that decides something about
// a coercion. The metric is code lines - non-blank and not a comment - over the
// site's whole span, doc comment included.

/// One site that decides something about a coercion.
struct CoercionSite {
    /// The file, under `compiler/`.
    file: &'static str,
    /// The signature line, matched on whitespace-collapsed text. It must name
    /// exactly one line of the file.
    at: &'static str,
    /// The engine that carries the decision, or `shared` for one statement all
    /// of them ask.
    engine: &'static str,
    /// Whether it is the rung ladder. The other rows are listed so a reader does
    /// not go looking for them.
    ladder: bool,
    /// Whether it states the rung rule, rather than emitting a rung another site
    /// placed.
    states_rung: bool,
    /// Its code lines.
    code: usize,
}

fn coercion_census() -> Vec<CoercionSite> {
    let site = |file, at, engine, ladder, states_rung, code| CoercionSite {
        file,
        at,
        engine,
        ladder,
        states_rung,
        code,
    };
    vec![
        site("vyrn-frontend/src/layout.rs", "pub fn coerce_plan(from: &Type, to: &Type, types: &QuickMap<String, TypeDecl>) -> Rung {", "shared", true, true, 70),
        site("vyrn-codegen/src/direct.rs", "fn coerce(", "wasm", true, false, 186),
        site("vyrn-frontend/src/checker.rs", "fn prove_coercion(&self, expr: &Expr, to: &Type, line: usize) -> Result<(), Diagnostic> {", "checker", false, false, 11),
    ]
}

/// The span a site holds - `(first, last)`, one-based and inclusive, doc comment
/// included - and its code lines.
fn coercion_span(s: &CoercionSite) -> (usize, usize, usize) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(s.file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", s.file));
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let norm = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
    let want = norm(s.at);
    let hits: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| norm(l) == want)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "the anchor `{}` names {} lines of {}; a census row's anchor must name one",
        s.at,
        hits.len(),
        s.file
    );
    let anchor = hits[0];
    let mut first = anchor;
    while first > 0 {
        let t = lines[first - 1].trim_start();
        if t.starts_with("//") || t.starts_with("#[") {
            first -= 1;
        } else {
            break;
        }
    }
    let (mut depth, mut open) = (0i32, false);
    let mut last = None;
    for (k, l) in lines.iter().enumerate().skip(anchor) {
        for ch in l.chars() {
            if ch == '{' {
                depth += 1;
                open = true;
            } else if ch == '}' {
                depth -= 1;
                if open && depth == 0 {
                    last = Some(k);
                    break;
                }
            }
        }
        if last.is_some() {
            break;
        }
    }
    let last = last.unwrap_or_else(|| panic!("no closing brace for `{}` in {}", s.at, s.file));
    let code = lines[first..=last]
        .iter()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("//")
        })
        .count();
    (first + 1, last + 1, code)
}

/// Pins each site's code lines, so a change to a ladder moves this table.
#[test]
fn every_coercion_site_keeps_its_pinned_code_lines() {
    let census = coercion_census();
    // The engines' own ladder lines, without the shared plan they ask.
    let mut ladder = 0usize;
    for s in &census {
        let (_, _, code) = coercion_span(s);
        assert_eq!(
            code, s.code,
            "`{}` in {} is {code} code lines and the census says {}",
            s.at, s.file, s.code
        );
        if s.ladder && s.engine != "shared" {
            ladder += code;
        }
    }
    assert_eq!(
        ladder, 186,
        "the rung ladder is {ladder} code lines, not 186"
    );
    // An engine that asks another site's statement of the rung rule is not one.
    let statements: std::collections::BTreeSet<&str> = census
        .iter()
        .filter(|s| s.states_rung)
        .map(|s| s.engine)
        .collect();
    assert_eq!(
        statements.len(),
        1,
        "the rung rule is stated {} times and the census says 1: {statements:?}",
        statements.len()
    );
}
