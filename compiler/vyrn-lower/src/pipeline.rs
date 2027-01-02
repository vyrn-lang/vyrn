//! The pipeline every host runs: the frontend's load and check, then this
//! crate's judgments over the checked program, in one list of diagnostics.

use std::sync::Arc;
use vyrn_frontend::hash::QuickSet;

use vyrn_frontend::consteval::ConstVal;
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::gen::{GenEngine, GenError, GenInputs, GenOutput};
use vyrn_frontend::{ast, checker, floor, loader, movecheck, prof, symbols, types};

/// Loads a multi-module program: parses `root_source`, resolves every
/// `import` transitively through `resolver`, links one [`ast::Program`], and
/// checks it. `engine` runs every generator import, annotation and `toJson` site; with
/// `None`, each one fails.
pub fn load(
    root_source: &str,
    root_path: &str,
    opts: &loader::LoadOptions,
    resolver: &dyn loader::ModuleResolver,
    engine: Option<&GenEngine>,
) -> Result<ast::Program, Vec<Diagnostic>> {
    let (loaded, _) = load_warned(root_source, root_path, opts, resolver, engine);
    loaded.map(|(program, _)| program)
}

/// Like [`load`], and also returns the World the check judged and the load's
/// warnings. The World answers for the program as returned; a host that
/// changes the program analyses it again ([`crate::analyze`]). A warning never
/// changes an exit code or the program's output; a failed load returns none.
pub fn load_warned(
    root_source: &str,
    root_path: &str,
    opts: &loader::LoadOptions,
    resolver: &dyn loader::ModuleResolver,
    engine: Option<&GenEngine>,
) -> (
    Result<(ast::Program, Arc<crate::World>), Vec<Diagnostic>>,
    loader::Warnings,
) {
    load_admitting(root_source, root_path, opts, resolver, engine, &|_| false)
}

/// Lets this process read documents ([`vyrn_frontend::document`]), the project file among them.
pub fn read_documents() {
    let _ = vyrn_frontend::document::CHECKED.set(|source, path, opts, files| {
        let (checked, _) = load_admitting(source, path, opts, files, None, &|_| false);
        checked.map(|(program, _)| program)
    });
}

/// [`load_warned`], which also returns the World of a program whose every
/// diagnostic `admitted` answers for. A report admits the refusals it marks
/// itself: `vyrn why --cost` admits the checks a `proved` module keeps.
pub fn load_admitting(
    root_source: &str,
    root_path: &str,
    opts: &loader::LoadOptions,
    resolver: &dyn loader::ModuleResolver,
    engine: Option<&GenEngine>,
    admitted: &dyn Fn(&Diagnostic) -> bool,
) -> (
    Result<(ast::Program, Arc<crate::World>), Vec<Diagnostic>>,
    loader::Warnings,
) {
    let load_span = prof::phase("load (total)");
    let (loaded, origins, mut warnings, _graph, pending) =
        loader::load_with_origins(root_source, root_path, opts, resolver, engine);
    drop(load_span);
    // The loader has already remapped its own diagnostics.
    let mut program = match loaded {
        Ok(p) => p,
        Err(diags) => return (Err(diags), warnings),
    };
    let rooted = loader::WithRoot::new(root_path, root_source, resolver);
    let linker = (root_path, opts, &rooted as &dyn loader::ModuleResolver);
    let (judged, world) = check(&mut program, engine, pending, Some(linker), false);
    let mut diags = judged.diagnostics;
    if let (true, Some(world)) = (diags.iter().all(admitted), world) {
        for mut d in crate::clash::warnings(&program, world.ownership.proto.types()) {
            origins.remap(&mut d);
            warnings.push(d);
        }
        (Ok((program, world)), warnings)
    } else {
        // A diagnostic at an origin-governed line of a generated module moves to
        // its input file. `origin` states the rule; the LSP applies it too.
        if !origins.is_empty() {
            for d in &mut diags {
                origins.remap(d);
            }
        }
        // A program that failed to compile gets errors, not advice: dropping the
        // warnings here keeps the failure output about the failure.
        (Err(diags), Vec::new())
    }
}

/// Takes the `main` of the root out of `program`, whose blocks a host runs and not its `main`
/// ([`vyrn_frontend::bodies::lift`]), and returns it with the World of what is left. `world` is
/// `program`'s, and stands where the root has no `main`.
pub fn without_main(
    program: &mut ast::Program,
    world: Arc<crate::World>,
) -> (Option<ast::Function>, Arc<crate::World>) {
    match vyrn_frontend::bodies::leave_main(program) {
        None => (None, world),
        own => {
            drop(world);
            (own, crate::analyze(program))
        }
    }
}

/// Type-checks `program` and synthesizes what its builtins need into it
/// ([`vyrn_frontend::check_and_synthesize`]) with `engine`, then judges
/// ownership and the floor. Returns every diagnostic found.
pub fn check_and_synthesize(
    program: &mut ast::Program,
    engine: Option<&GenEngine>,
) -> Vec<Diagnostic> {
    check(program, engine, None, None, false).0.diagnostics
}

/// [`check_and_synthesize`] with the floor decision the load returned, if any,
/// and the load that linked `program`, and the World the kernel judged, for a
/// program that type-checks. Where `goals`, the theorems' goals are traced.
fn check(
    program: &mut ast::Program,
    engine: Option<&GenEngine>,
    pending: Option<floor::Pending>,
    linker: Option<symbols::Linker<'_>>,
    goals: bool,
) -> (symbols::Judged, Option<Arc<crate::World>>) {
    // A load that gave std bodies reads each given body's row before the
    // check: the generation fence reads it. A program checked again without
    // its load keeps the rows it carries. This check's record takes the
    // function values the given bodies store and pass; the program keeps a
    // copy only where a host that emits may analyze it again.
    let mut sources = Vec::new();
    let doors = linker.and_then(|(_, opts, _)| opts.doors.as_ref());
    if let Some((_, opts, resolver)) = linker {
        match crate::stdrows::Given::read(program, opts, resolver, engine) {
            Ok(mut given) => {
                sources = std::mem::take(&mut given.sources);
                program.entered = [&program.entered[..], &given.entered[..]].concat().into();
                if vyrn_frontend::movecheck::emitting() {
                    given.sources.clone_from(&sources);
                }
                program.given = ast::GivenRef(Some(Arc::new(given)));
            }
            Err(diagnostics) => {
                let judged = symbols::Judged {
                    diagnostics,
                    binders: Default::default(),
                    memory: Default::default(),
                    cost: Vec::new(),
                    contracts: Vec::new(),
                    proofs: Vec::new(),
                    goals: Vec::new(),
                    theorems: Vec::new(),
                    waits: Vec::new(),
                    islands: Vec::new(),
                };
                return (judged, None);
            }
        }
    } else {
        sources.clone_from(&crate::stdrows::Given::of(program).sources);
    }
    let (mut diags, refused, binders, mut record) =
        vyrn_frontend::check_and_synthesize(program, engine, linker);
    if let (true, true, Some(record)) = (diags.is_empty(), movecheck::emitting(), &mut record) {
        crate::swaps::state(program, record, &[]);
    }
    if let (true, Some(doors), Some(record)) = (diags.is_empty(), doors, &mut record) {
        if let Some(at) = vyrn_frontend::bodies::lift(program, record, doors) {
            record.extend(checker::check_appended(program, at, None).1);
        }
    }
    let islands = (record.iter().flat_map(|r| &r.islands))
        .filter(|s| s.module.is_none())
        .cloned()
        .collect();
    // One type record for the readers below: the check's own, or a new one
    // where the check made none, with the function values the given bodies
    // store and pass. The synthesis is over, so no node moves under its keys.
    let record = |p: &ast::Program| {
        let mut r = record.unwrap_or_else(|| checker::record(p));
        r.stored.sources.append(&mut sources);
        Arc::new(r)
    };
    // The checker's ownership refusals and the kernel's form one list, in
    // source order. The core builds bodies only for a program that type-checks.
    let mut memory = Default::default();
    let mut judged = None;
    if diags.is_empty() {
        let _p = prof::phase("movecheck");
        let mut record = record(program);
        let (mut found, mut world) = refusals(program, Arc::clone(&record));
        // A side of a theorem the kernel refuses is no error: the theorem is not used.
        if !found.is_empty() && !program.swaps.is_empty() {
            drop(world);
            let of = Arc::make_mut(&mut record);
            let mut not = Vec::new();
            while crate::swaps::restate(program, of, &found, &mut not) {
                found = refusals(program, Arc::new(of.clone())).0;
            }
            (found, world) = refusals(program, record);
        }
        diags.extend(found);
        memory = world.ownership.memory.clone();
        judged = Some(world);
    } else if let Some(refused) = refused {
        let _p = prof::phase("lower typed");
        // Each typed refusal stands before the first of the checker's in its
        // file at a later line, so the list keeps the checker's own order.
        let record = record(program);
        for d in typed_under_each(program, &refused, &record) {
            let at = diags
                .iter()
                .position(|c| c.file == d.file && c.line > d.line)
                .or_else(|| diags.iter().rposition(|c| c.file == d.file).map(|i| i + 1))
                .unwrap_or(diags.len());
            diags.insert(at, d);
        }
    }
    // The floor row a judgment answers: the load deferred the decision until
    // the check supplied the types. Last, so a type error is not answered twice.
    if let (true, Some(p), Some(world)) = (diags.is_empty(), pending, &judged) {
        let _p = prof::phase("floor");
        let reached = crate::effects::reaches(program, world);
        diags.extend(floor::decide(p, Some(&reached)));
    }
    // A theorem is proved over a program the rest accepts.
    let (mut seen, mut theorems) = (Vec::new(), Vec::new());
    if diags.is_empty() {
        let (found, traced) = crate::theorem::check(program, goals);
        if goals {
            theorems = crate::theorem::notes(program, &found);
        }
        diags.extend(found);
        seen = traced;
    }
    if let (true, Some(world)) = (diags.is_empty(), &judged) {
        crate::swaps::prove(program, world);
    }
    for d in &mut diags {
        d.speak(&program.spellings);
    }
    let out = symbols::Judged {
        diagnostics: diags,
        binders,
        memory,
        cost: Vec::new(),
        contracts: Vec::new(),
        proofs: Vec::new(),
        goals: seen,
        theorems,
        waits: Vec::new(),
        islands,
    };
    (out, judged)
}

/// Returns every ownership refusal a program earns, the kernel's, as one
/// list in source order, and the World the kernel judged. `record` is the
/// checker's record of `program`. The caller guarantees the program
/// type-checks.
pub fn refusals(
    program: &ast::Program,
    record: Arc<checker::Recorded>,
) -> (Vec<Diagnostic>, Arc<crate::World>) {
    // The placer judges a core body for every instance. Only this analysis
    // may reuse a judgment (`movecheck::Judgments`) or serve a stored row.
    let world = crate::world::analyzed(program, record, true);
    // A program the typed judgment refuses gets those refusals alone.
    let mut diags = match world.typed_diagnostics() {
        [] => world.refusal_diagnostics(),
        typed => typed.to_vec(),
    };
    movecheck::in_source_order(&mut diags);
    (diags, world)
}

/// Wraps `run`, an engine that compiles and runs a generator, into the engine
/// a host passes to [`load`], which judges the generator's own program. The
/// judgments run inside `run`'s compile
/// (`direct::compile_gen_host`), which refuses the program the typed judgment
/// refused, or else the program with a must-use row. A program `run` declines
/// is refused with its must-use rows here, so it is refused whatever serves
/// it. The kernel's other refusals of a generator's program are not printed.
pub fn gen_engine(
    run: impl Fn(&ast::Program, &str, &[ConstVal], &GenInputs<'_>) -> Option<Result<GenOutput, GenError>>
        + Send
        + Sync
        + 'static,
) -> Box<GenEngine> {
    Box::new(move |program, name, args, inputs| {
        run(program, name, args, inputs).or_else(|| gen_refusal(program).map(Err))
    })
}

/// The lowering's refusal of a generator's program, which an engine that cannot
/// run it reports in place of its decline; `None` where the program owes none.
pub fn gen_refusal(program: &ast::Program) -> Option<GenError> {
    let owed = crate::analyze(program).owed_diagnostics();
    (!owed.is_empty()).then_some(GenError::Refused(owed))
}

/// The pipeline the editor runs after its load: [`check_and_synthesize`] with
/// the load's floor decision.
pub const JUDGE: symbols::Judge = symbols::Judge {
    check: |program, engine, pending, linker| {
        for_editor(program, engine, pending, linker, Shows::default())
    },
};

/// [`JUDGE`] and the cost of each function of the root file ([`crate::insight::fn_costs`]),
/// which decides the root's bodies: about 9 ms of a keystroke on `site/export.vyrn`.
pub const JUDGE_COST: symbols::Judge = symbols::Judge {
    check: |program, engine, pending, linker| {
        let shows = Shows {
            cost: true,
            contracts: true,
            proofs: false,
        };
        for_editor(program, engine, pending, linker, shows)
    },
};

/// [`JUDGE_COST`] and the proof of each check the root file removes
/// ([`crate::insight::root_proofs`]): one more walk of each root body, for a hover.
pub const JUDGE_PROOFS: symbols::Judge = symbols::Judge {
    check: |program, engine, pending, linker| {
        let shows = Shows {
            cost: true,
            contracts: true,
            proofs: true,
        };
        for_editor(program, engine, pending, linker, shows)
    },
};

/// [`JUDGE_PROOFS`] without the contracts, whose proof covers every body the
/// program links: nearly all of the 3.8 s `vyrn why --cost` takes on a program of
/// three lines, and 13 s in a browser.
pub const JUDGE_ROWS: symbols::Judge = symbols::Judge {
    check: |program, engine, pending, linker| {
        let shows = Shows {
            cost: true,
            contracts: false,
            proofs: true,
        };
        for_editor(program, engine, pending, linker, shows)
    },
};

/// What the editor shows of the World beside the functions that wait.
#[derive(Clone, Copy, Default)]
struct Shows {
    /// The cost of each function of the root file.
    cost: bool,
    /// The contracts inferred for them ([`crate::insight::contract_notes`]).
    contracts: bool,
    /// The proof of each check the root file removes.
    proofs: bool,
}

/// [`check`] with what the editor `shows` of the World.
fn for_editor(
    program: &mut ast::Program,
    engine: Option<&GenEngine>,
    pending: Option<floor::Pending>,
    linker: Option<symbols::Linker<'_>>,
    shows: Shows,
) -> symbols::Judged {
    let (mut judged, world) = check(program, engine, pending, linker, true);
    if let Some(world) = world {
        if judged.diagnostics.is_empty() {
            judged.diagnostics = crate::clash::warnings(program, world.ownership.proto.types());
        }
        judged.waits = world
            .waiting(program)
            .map(|(f, _)| f.name.to_string())
            .collect();
        if shows.cost {
            judged.cost = crate::insight::fn_costs(program, &world);
        }
        if shows.contracts {
            judged.contracts = crate::insight::contract_notes(program, &world);
        }
        if shows.proofs {
            judged.proofs = crate::insight::root_proofs(program, &world);
        }
    }
    judged
}

/// [`lower_typed`] once per declaration of a function or type declared twice:
/// the `k`th run keeps each such name's `k`th declaration, or its last, so a
/// body whose meaning depends on which one wins is judged under each. A
/// refusal two runs give is returned once, in the first run's order.
fn typed_under_each(
    program: &mut ast::Program,
    refused: &QuickSet<String>,
    record: &checker::Recorded,
) -> Vec<Diagnostic> {
    let runs = declarations(&program.functions, |f| f.name.as_str())
        .into_values()
        .chain(declarations(&program.type_decls, |t| t.name.as_str()).into_values())
        .max()
        .unwrap_or(1);
    if runs == 1 {
        return lower_typed(program, refused.clone(), record);
    }
    let fns = std::mem::take(&mut program.functions);
    let types = std::mem::take(&mut program.type_decls);
    let mut out: Vec<Diagnostic> = Vec::new();
    for k in 0..runs {
        program.functions = kth_of_each(&fns, k, |f| f.name.as_str());
        program.type_decls = kth_of_each(&types, k, |t| t.name.as_str());
        for d in lower_typed(program, refused.clone(), record) {
            let same = |e: &Diagnostic| {
                (&e.file, e.line, e.col, &e.message) == (&d.file, d.line, d.col, &d.message)
            };
            if !out.iter().any(same) {
                out.push(d);
            }
        }
    }
    program.functions = fns;
    program.type_decls = types;
    out
}

/// How many declarations each name has.
fn declarations<T>(
    items: &[T],
    name: impl Fn(&T) -> &str,
) -> vyrn_frontend::hash::QuickMap<&str, usize> {
    let mut n: vyrn_frontend::hash::QuickMap<&str, usize> = Default::default();
    for x in items {
        *n.entry(name(x)).or_default() += 1;
    }
    n
}

/// Each name's `k`th declaration, or its last, in source order.
fn kth_of_each<T: Clone>(items: &[T], k: usize, name: impl Fn(&T) -> &str) -> Vec<T> {
    let total = declarations(items, &name);
    let mut seen: vyrn_frontend::hash::QuickMap<&str, usize> = Default::default();
    let mut kept = Vec::new();
    for x in items {
        let j = seen.entry(name(x)).or_default();
        if *j == k.min(total[name(x)] - 1) {
            kept.push(x.clone());
        }
        *j += 1;
    }
    kept
}

/// Builds the core of every body the checker typed in a refused program, and
/// returns the typed judgment's refusals of those bodies. A statement the
/// checker trapped is a trap in its core, so these bodies leave only as the
/// refusals.
///
/// A refused function, impl method or module-state binding leaves the build,
/// and so does every function and binding that names or dispatches to one. A
/// program whose tests, benches or kept impl methods reach one, or with an impl
/// whose type has no key, is not built. The kernel's refusals are dropped,
/// because typing comes before the judgments.
fn lower_typed(
    program: &mut ast::Program,
    mut out: QuickSet<String>,
    record: &checker::Recorded,
) -> Vec<Diagnostic> {
    // A method of a refused impl is reached by name, or by a call the checker
    // dispatched on its receiver's type key. A receiver typed by a type
    // parameter may dispatch to any key.
    let impls = &program.impls;
    let refused_method = |out: &QuickSet<String>, name: &str, key: Option<&str>| {
        let refused = |i: &ast::ImplBlock| {
            i.methods.iter().any(|m| m.name == name)
                && i.member(name).is_some_and(|f| out.contains(&f))
        };
        match key {
            Some(k) => impls.of_key(k).any(refused),
            None => impls.iter().any(refused),
        }
    };
    let dispatches = |b: &ast::Block, out: &QuickSet<String>| {
        let mut hit = false;
        for s in &b.stmts {
            ast::exprs_one(s, &mut |e, _| {
                let ast::Expr::Call { name, args, .. } = e else {
                    return;
                };
                let Some(recv) = args.first() else { return };
                hit |= match record.node_types.get(&recv.id()) {
                    Some(ast::Type::Param(_) | ast::Type::App(ast::Head::Param(_), _)) => {
                        refused_method(out, name, None)
                    }
                    Some(t) => {
                        types::type_key(t).is_some_and(|k| refused_method(out, name, Some(&k)))
                    }
                    None => false,
                };
            });
        }
        hit
    };
    // Each round moves at least one function or binding out, so the loop ends
    // within `program.functions.len() + program.globals.len()` rounds.
    loop {
        let fns = program
            .functions
            .iter()
            .filter(|f| {
                // A given body calls no user function by name.
                let Some(b) = f.body.written() else {
                    return false;
                };
                !out.contains(f.name.as_str())
                    && (ast::names_any(b, &f.params, &out) || dispatches(b, &out))
            })
            .map(|f| f.name.to_string());
        let globals = program
            .globals
            .iter()
            .filter(|g| !out.contains(&g.name) && ast::expr_names_any(&g.init, &out))
            .map(|g| g.name.clone());
        let more: Vec<String> = fns.chain(globals).collect();
        if more.is_empty() {
            break;
        }
        out.extend(more);
    }
    let blocks = program
        .tests
        .iter()
        .chain(&program.benches)
        .map(|t| &t.body);
    if blocks
        .into_iter()
        .any(|b| ast::names_any(b, &[], &out) || dispatches(b, &out))
        || impls.iter().any(|i| {
            types::type_key(&i.ty).is_none_or(|_| {
                let refused =
                    (i.methods.iter().filter_map(|m| i.member(&m.name))).any(|f| out.contains(&f));
                !refused
                    && i.methods.iter().any(|m| {
                        let b = m.body.written().expect("an impl method is written");
                        ast::names_any(b, &m.params, &out) || dispatches(b, &out)
                    })
            })
        })
    {
        return Vec::new();
    }
    // The functions move out and back by value, in the source's order.
    let mut gone = Vec::new();
    let mut at = Vec::new();
    for (i, f) in std::mem::take(&mut program.functions)
        .into_iter()
        .enumerate()
    {
        if out.contains(f.name.as_str()) {
            gone.push((i, f));
        } else {
            at.push(i);
            program.functions.push(f);
        }
    }
    // `record` typed the functions just moved out, so the analysis checks
    // again.
    let record = Arc::new(checker::record(program));
    let typed = crate::world::analyzed(program, record, false)
        .typed_diagnostics()
        .to_vec();
    let kept = std::mem::take(&mut program.functions);
    let mut back: Vec<(usize, ast::Function)> = at.into_iter().zip(kept).chain(gone).collect();
    back.sort_by_key(|(i, _)| *i);
    program.functions = back.into_iter().map(|(_, f)| f).collect();
    typed
}
