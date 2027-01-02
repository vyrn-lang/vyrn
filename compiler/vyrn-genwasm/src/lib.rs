//! Runs a `gen fn` as compiled wasm: the generation engine.
//!
//! The generator's module is compiled with a synthesized `main` that
//! dispatches on `args()[0]` and hands the result to the host's `result` import.
//! File reads go through `GenInputs.resolver` and are recorded in
//! `GenOutput.reads`; `lex`, `moduleInterface` and `contractOf` results cross
//! by a host encoder and a synthesized decoder that walk the same static type.
//! A generator this path cannot serve is declined, and `gen::generate` fails
//! the run with "the installed generation engine declined it". A separate
//! crate so `vyrn-lsp` can reach it; outside the default workspace because
//! `wasmtime` is an external dependency.

#[cfg(feature = "host")]
pub mod wasi;

#[cfg(feature = "host")]
use std::path::PathBuf;
#[cfg(feature = "host")]
use std::sync::mpsc;

use std::sync::Arc;
use vyrn_frontend::ast::{Block, Expr, Function, Id, Param, Program, Stmt, Type};
use vyrn_frontend::consteval::ConstVal;
#[cfg(feature = "host")]
use vyrn_frontend::gen::GenEngine;
use vyrn_frontend::gen::GenRead;
use vyrn_frontend::gen::{
    Author, Cell, GenError, GenInputs, GenOutput, Island, Kind, Pos, Rope, Rows, Span, Spliced,
    Written,
};
use vyrn_frontend::loader::GEN_HOST;

/// Returns the wasm generation engine, which a host passes to each load.
#[cfg(feature = "host")]
pub fn engine() -> Box<GenEngine> {
    vyrn_lower::gen_engine(claim)
}

pub use vyrn_codegen::fncode::{places, unsettled};

/// Claims a generation run, or declines it with `None`, which the frontend
/// reports as an error.
#[cfg(feature = "host")]
fn claim(
    program: &Program,
    fn_name: &str,
    args: &[ConstVal],
    inputs: &GenInputs<'_>,
) -> Option<Result<GenOutput, GenError>> {
    match run(program, fn_name, args, inputs) {
        // A decline judges the program (`vyrn_lower::gen_engine`), which only a
        // checked program may meet.
        Err(EngineError::Unsupported) if !inputs.checked => Some(Err(GenError::Unchecked)),
        Err(EngineError::Unsupported) => None,
        Err(EngineError::Failed(e)) => Some(Err(GenError::Failed(e))),
        Err(EngineError::Refused(ds)) => Some(Err(GenError::Refused(ds))),
        Ok(out) => Some(Ok(out)),
    }
}

/// `VYRN_GENWASM_TRACE=1` prints per-phase timings on stderr.
#[cfg(feature = "host")]
fn trace(phase: &str, d: std::time::Duration) {
    if std::env::var("VYRN_GENWASM_TRACE").is_ok() {
        eprintln!("genwasm {phase}: {:.2} ms", d.as_secs_f64() * 1000.0);
    }
}

/// Declines, saying why under `VYRN_GENWASM_TRACE`; otherwise a decline is
/// invisible.
#[cfg(feature = "host")]
fn decline(why: &str) -> EngineError {
    if std::env::var("VYRN_GENWASM_TRACE").is_ok() {
        eprintln!("genwasm declined: {why}");
    }
    EngineError::Unsupported
}

#[cfg(feature = "host")]
enum EngineError {
    /// This path cannot serve the generator.
    Unsupported,
    /// The generator itself failed.
    Failed(String),
    /// The typed judgment refused the generator's program.
    Refused(Vec<vyrn_frontend::diagnostics::Diagnostic>),
}

/// The first call anywhere in the program that `unserved` names.
fn reaches_unserved(program: &Program, unserved: &[&str]) -> Option<String> {
    program.functions.iter().find_map(|f| {
        let calls = vyrn_frontend::checker::fn_calls(f.block());
        (calls.iter())
            .filter(|c| unserved.contains(&c.as_str()))
            .min()
            .map(|c| c.to_string())
    })
}

#[cfg(feature = "host")]
fn run(
    program: &Program,
    fn_name: &str,
    args: &[ConstVal],
    inputs: &GenInputs<'_>,
) -> Result<GenOutput, EngineError> {
    // Checked here because the key does not name the target: a sibling's
    // artifact is a cache hit, and dispatching to a name the wrapper never
    // emitted traps rather than declines.
    let argv = argv_of(program, fn_name, args, inputs).map_err(|why| decline(&why))?;

    let t = std::time::Instant::now();
    let key = artifact_key(program, inputs.sources_fingerprint.as_deref());
    trace("key", t.elapsed());

    let t = std::time::Instant::now();
    let mut reads = Vec::new();
    // Only a fingerprinted key is trusted across processes; see `artifact_key`.
    let persist = inputs.sources_fingerprint.is_some();
    let written = run_module(&key, persist, &argv, program, inputs, &mut reads, || {
        let wrapper = wrapper_program(program)
            .ok_or_else(|| decline("the wrapper program cannot be synthesized"))?;
        compile_to_wasm(&key, &wrapper)
    })?;
    trace("run", t.elapsed());
    if written.source.len() > inputs.max_output {
        return Err(EngineError::Failed(format!(
            "generator output exceeds the {} byte cap",
            inputs.max_output
        )));
    }
    Ok(GenOutput { written, reads })
}

/// Serves one capability request from the guest as `Interp::gen_read_file` /
/// `gen_list_dir` do: scope the path, read through the resolver, record the
/// bytes, and answer a status, 0 or an errno.
///
/// `Err` is a scoping violation or an unreadable remote pin; it aborts
/// generation and the guest never sees it.
fn serve(
    inputs: &GenInputs<'_>,
    reads: &mut Vec<GenRead>,
    path: &str,
    mode: i32,
) -> Result<Served, String> {
    // `codeAt` copies only bytes this run read: the bytes the host served for
    // the path, answered with the key they were read under.
    if mode == MODE_CODE_AT {
        let key = vyrn_frontend::gen::gen_scoped_path(
            &inputs.importer_dir,
            &inputs.allowed,
            &inputs.aliased,
            inputs.opts.std_root.as_deref(),
            path,
        )?;
        let read = reads
            .iter()
            .find_map(|(k, b)| (*k == key).then_some(b.as_ref()));
        return match read.flatten() {
            Some(bytes) => Ok(Served::Copy(key, bytes.clone())),
            None => Err(format!(
                "`codeAt` copies only an input the generator read, and it did not read `{path}`"
            )),
        };
    }
    // The frontend's own implementation, so the recorded reads are every
    // module the link touched.
    if let Some(kind) = reflect_of(mode) {
        return vyrn_frontend::gen::gen_module_lit(
            kind,
            inputs.engine,
            inputs.resolver,
            inputs.opts,
            &inputs.importer_dir,
            &inputs.allowed,
            &inputs.aliased,
            reads,
            path,
        )
        .map(|lit| Served::Lit(Box::new(lit)));
    }
    let resolved = vyrn_frontend::gen::gen_scoped_path(
        &inputs.importer_dir,
        &inputs.allowed,
        &inputs.aliased,
        inputs.opts.std_root.as_deref(),
        path,
    )?;
    if mode == MODE_APP_PATH {
        let rel = vyrn_frontend::gen::app_path(
            &inputs.project,
            &inputs.aliased,
            inputs.opts.std_root.as_deref(),
            path,
            &resolved,
        )?;
        return Ok(Served::Bytes(0, rel.into_bytes()));
    }
    if mode == MODE_LIST {
        return match inputs.resolver.list_kinds(&resolved) {
            Ok(mut names) => {
                // Recorded under the directory key as the cache re-hashes it, so
                // a changed listing or kind misses.
                names.sort();
                let joined = names.join("\n").into_bytes();
                reads.push((format!("{resolved}/"), Some(joined)));
                // `splitNames` of `std/runtime` reads it: no name holds a NUL.
                Ok(Served::Bytes(0, names.join("\0").into_bytes()))
            }
            Err(_) => {
                // Recorded as absent, so the entry misses when it appears.
                reads.push((format!("{resolved}/"), None));
                Ok(Served::Bytes(
                    why_unread(inputs, &resolved, mode),
                    Vec::new(),
                ))
            }
        };
    }
    let grammar = matches!(mode, MODE_SYNTAX | MODE_REPORT).then(|| resolved.clone());
    let read = match mode {
        MODE_BYTES => inputs.resolver.read_bytes(&resolved),
        _ => inputs.resolver.read(&resolved).map(String::into_bytes),
    };
    match read {
        Ok(bytes) => {
            reads.push((resolved, Some(bytes.clone())));
            if let Some(key) = grammar {
                return syntax_parser(inputs, reads, (path, mode), key, Some(&bytes));
            }
            Ok(Served::Bytes(0, bytes))
        }
        Err(why) => {
            let remote = vyrn_frontend::loader::is_remote(&resolved);
            let status = if remote {
                0
            } else {
                why_unread(inputs, &resolved, mode)
            };
            reads.push((resolved, None));
            if remote {
                // A pinned dependency that cannot be produced aborts with the
                // resolver's refusal, as `Interp::gen_read_file` does; an
                // errno would lose the remedy.
                return Err(why);
            }
            if let Some(key) = grammar {
                return syntax_parser(inputs, reads, (path, mode), key, None);
            }
            Ok(Served::Bytes(status, Vec::new()))
        }
    }
}

/// The WASI errno for a read or a listing of `resolved` that failed, which
/// `std/files` makes a `FileError` of. A resolver answers with text alone, so the
/// errno comes from what it serves beside it.
fn why_unread(inputs: &GenInputs<'_>, resolved: &str, mode: i32) -> i32 {
    const ILSEQ: i32 = 25;
    const IO: i32 = 29;
    const ISDIR: i32 = 31;
    const NOENT: i32 = 44;
    const NOTDIR: i32 = 54;
    if mode != MODE_BYTES && inputs.resolver.read_bytes(resolved).is_ok() {
        return if mode == MODE_LIST { NOTDIR } else { ILSEQ };
    }
    let (dir, name) = resolved.rsplit_once('/').unwrap_or((".", resolved));
    let beside = inputs.resolver.list_kinds(dir).unwrap_or_default();
    if beside.iter().any(|n| n.strip_suffix('/') == Some(name)) {
        return if mode == MODE_LIST { IO } else { ISDIR };
    }
    if beside.iter().any(|n| n == name) {
        IO
    } else {
        NOENT
    }
}

/// Answers `syntaxParser` or `syntaxReporter` (`mode`) with the span of what the
/// grammar writes or of its report. The reports read the grammar's catalogue, a
/// recorded read, present or not.
fn syntax_parser(
    inputs: &GenInputs<'_>,
    reads: &mut Vec<GenRead>,
    (path, mode): (&str, i32),
    key: String,
    bytes: Option<&[u8]>,
) -> Result<Served, String> {
    use vyrn_frontend::gen::Writes;
    let catalogue = (mode == MODE_REPORT)
        .then(|| vyrn_frontend::gen::catalogue_of(&key))
        .flatten()
        .map(|k| {
            let bytes = inputs.resolver.read(&k).ok().map(String::into_bytes);
            reads.push((k, bytes.clone()));
            bytes
        });
    let writes = match (mode, &catalogue) {
        (MODE_REPORT, Some(bytes)) => Writes::Report(bytes.as_deref()),
        (MODE_REPORT, None) => Writes::Report(None),
        _ => Writes::Parser,
    };
    vyrn_frontend::gen::syntax_span(&inputs.module, path, bytes, writes)
        .map(|(span, islands)| Served::Parser(key, Box::new(span), islands))
}

/// The argv a run of `fn_name` on `args` hands its module, or why no wrapper
/// can call it. The arguments travel as argv, so one compiled artifact serves
/// every call; argv[0] is the generator's name, which `main` dispatches on.
fn argv_of(
    program: &Program,
    fn_name: &str,
    args: &[ConstVal],
    inputs: &GenInputs<'_>,
) -> Result<Vec<String>, String> {
    let target = match program.functions.iter().find(|f| f.name == fn_name) {
        Some(f)
            if dispatchable(f, program) && f.params.len() == args.len() + reflected(f, program) =>
        {
            f
        }
        _ => return Err("the generator is not one this path serves".to_string()),
    };
    let n = reflected(target, program);
    let given = inputs.reflected.iter().map(lit_type);
    if !given.eq(target.params[..n].iter().map(|p| named(&p.ty, program))) {
        return Err("its reflected parameters are not the values the call reflects".to_string());
    }
    let mut argv: Vec<String> = vec![fn_name.to_string()];
    for (a, p) in args.iter().zip(&target.params[n..]) {
        argv.push(match (a, &p.ty) {
            (ConstVal::Str(s), t) if t.is_string() => s.clone(),
            // Decimal, which `parse` reads.
            (ConstVal::Int(n), Type::Int) => n.to_string(),
            _ => return Err("a constant argument this path cannot write".to_string()),
        });
    }
    Ok(argv)
}

/// What the page's host serves a run's `read`, `syntaxParser` and
/// `syntaxReporter` from, owned so the run's [`Arena`] carries it: the sandbox
/// [`GenInputs`] gives the run, the files the page holds, and the reads served.
pub struct PageHost {
    module: String,
    importer_dir: String,
    project: String,
    allowed: Vec<String>,
    aliased: Vec<(String, String)>,
    opts: vyrn_frontend::loader::LoadOptions,
    files: Arc<dyn vyrn_frontend::loader::ModuleResolver + Send + Sync>,
    reads: Vec<GenRead>,
}

/// The calls the page's host cannot serve: module reflection and `codeAt`.
const UNSERVED_PURE: &[&str] = &["moduleInterface", "moduleCode", "contractOf", "codeAt"];

/// Runs generator `fn_name` without wasmtime, for the playground, where the
/// browser runs the module. `exec` instantiates the module bytes, runs them
/// with the argv and the `TypeArg`'s atoms and the [`Arena`] it is handed,
/// which serves the module's code imports and, from `files`, its reads, and
/// answers the module's stdout and that arena. `files` is what
/// `inputs.resolver` reads; the reads are recorded, as on the native path.
///
/// A generator this host cannot serve fails the run with a sentence that names
/// what it reaches, unless the lowering refuses its program first.
pub fn run_pure(
    program: &Program,
    fn_name: &str,
    args: &[ConstVal],
    inputs: &GenInputs<'_>,
    files: Arc<dyn vyrn_frontend::loader::ModuleResolver + Send + Sync>,
    exec: impl FnOnce(&[u8], &[String], &[Atom], Arena) -> Result<(Vec<u8>, Arena), String>,
) -> Option<Result<GenOutput, GenError>> {
    // The page keeps no compiled module, and only a checked program compiles.
    if !inputs.checked {
        return Some(Err(GenError::Unchecked));
    }
    let declined = |why: String| {
        let sentence = format!("the playground cannot run `{fn_name}`: {why}");
        Some(Err(
            vyrn_lower::gen_refusal(program).unwrap_or(GenError::Failed(sentence))
        ))
    };
    let argv = match argv_of(program, fn_name, args, inputs) {
        Ok(argv) => argv,
        Err(why) => return declined(why),
    };
    if let Some(what) = reaches_unserved(program, UNSERVED_PURE) {
        return declined(format!(
            "its module calls `{what}`, which the page's host does not serve"
        ));
    }
    let types = type_map(program);
    let mut atoms = Vec::new();
    let page = PageHost {
        module: inputs.module.clone(),
        importer_dir: inputs.importer_dir.clone(),
        project: inputs.project.clone(),
        allowed: inputs.allowed.clone(),
        aliased: inputs.aliased.clone(),
        opts: inputs.opts.clone(),
        files,
        reads: Vec::new(),
    };
    let run = || -> Result<GenOutput, GenError> {
        for lit in &inputs.reflected {
            let ty = Type::Named(lit_type(lit).unwrap_or_default().into());
            encode(&ty, lit, &types, &mut atoms).map_err(GenError::Failed)?;
        }
        let wrapper = wrapper_program(program).ok_or(GenError::Failed(
            "the wrapper program cannot be synthesized".into(),
        ))?;
        let bytes = vyrn_codegen::direct::compile_gen_host(&wrapper)?;
        let mut arena = Arena::default();
        arena.page = Some(page);
        let (_, mut code) = exec(&bytes, &argv, &atoms, arena).map_err(GenError::Failed)?;
        let reads = code.page.take().map(|p| p.reads).unwrap_or_default();
        let written = code.written().map_err(GenError::Failed)?;
        Ok(GenOutput { written, reads })
    };
    Some(run())
}

/// Whether the engine can serve this function: an exported `gen fn`, or what
/// passes the defaults of one. It returns `Code`, a module, or `String`, an
/// editor companion's answer, and takes its reflected parameters
/// ([`reflected`]) and then `String` or `Int64` parameters (written to argv and
/// read back, `Int64` by `parse`). A translator answers a `Translation`. The
/// loader links only a `Code` result.
fn dispatchable(f: &Function, p: &Program) -> bool {
    f.generates()
        && (returns_code(f) || f.ret.is_string() || translates(f, p))
        && f.params[reflected(f, p)..]
            .iter()
            .all(|par| par.ty.is_string() || par.ty == Type::Int)
}

fn returns_code(f: &Function) -> bool {
    f.ret == Type::Named("Code".into())
}

/// Whether `f` is a translator of `std/generator/checked-code`.
fn translates(f: &Function, p: &Program) -> bool {
    named(&f.ret, p) == Some("Translation")
}

/// The name the source gives the named type `ty`, which the link may have renamed.
fn named<'a>(ty: &'a Type, p: &'a Program) -> Option<&'a str> {
    match ty {
        Type::Named(n) => Some(
            (p.type_decls.iter())
                .find(|d| d.name == *n)
                .map_or(n.as_str(), |d| d.written()),
        ),
        _ => None,
    }
}

/// The types a gen fn's leading parameters take from the call's reflected
/// values (`GenInputs::reflected`), as `moduleInterface` answers one: a
/// `toJson` generator's `TypeArg`, an annotation's `TypeCode` and
/// `ModuleInterface`, a translator's `CheckedCode`, and the
/// `ForeignLibrary` and `ExportedLibrary` of `std/foreign`.
const REFLECTED: [&str; 6] = [
    "TypeArg",
    "TypeCode",
    "ModuleInterface",
    "CheckedCode",
    "ForeignLibrary",
    "ExportedLibrary",
];

/// How many leading parameters of `f` take a reflected value.
fn reflected(f: &Function, program: &Program) -> usize {
    let is = |p: &&Param| named(&p.ty, program).is_some_and(|n| REFLECTED.contains(&n));
    f.params.iter().take_while(is).count()
}

/// The type a reflected literal is built as: the record it names.
fn lit_type(lit: &Expr) -> Option<&str> {
    match lit {
        Expr::StructLit { name, .. } => Some(name),
        _ => None,
    }
}

/// The entry that decodes reflected value `i` of the call as `ty`.
fn reflected_entry(i: usize, ty: &Type) -> String {
    format!("{}{i}_{ty}", vyrn_codegen::GEN_ENTRY_TYPE_ARG)
}

/// The generator's module with `is_gen` cleared, plus a `main` that dispatches
/// on `args()[0]` to the requested generator and hands its result to the
/// `result` import: a `Code` handle, or a `String` answer as the call site's
/// data.
///
/// Arguments and the name come from `args()`, so one artifact per module serves
/// every generator in it for every call; `std/vyx` exports three generators
/// over the same program.
fn wrapper_program(program: &Program) -> Option<Program> {
    // A module with its own `main` would collide with the synthesized one.
    if program.functions.iter().any(|f| f.name == "main") {
        return None;
    }
    let mut p = program.clone();
    // The locals are spelled with `@`, which no source can write: a bare call
    // resolves to a local first, so a generator named `g` would hit one.
    let argv = |i: usize| {
        Expr::call(
            GEN_HOST.at,
            vec![Expr::var("@argv", 0), Expr::int(i as i64)],
            0,
        )
    };
    let mut body = vec![
        Stmt::let_("@argv", Expr::call(GEN_HOST.args, vec![], 0), 0),
        Stmt::Let {
            id: Id::NEW,
            name: "@g".into(),
            mutable: false,
            ty: Some(Type::string()),
            clause: None,
            value: argv(0),
            line: 0,
            col: 0,
        },
    ];
    let (ty, name) = GEN_HOST.parse;
    let parse = p.home_member(ty, name).map(str::to_string);
    for f in p.functions.iter().filter(|f| dispatchable(f, program)) {
        let args = (f.params.iter().enumerate())
            .map(|(i, par)| match i < reflected(f, program) {
                true => Some(Expr::var(format!("@reflected{i}"), 0)),
                false => at_type(
                    argv(i + 1 - reflected(f, program)),
                    &par.ty,
                    parse.as_deref(),
                ),
            })
            .collect::<Option<Vec<_>>>();
        // The load links `Int64.parse` where the root's own generators need it, and a
        // call names one of those: an imported generator without it is not the target.
        let Some(args) = args else { continue };
        let call = Expr::call(&f.name, args, 0);
        let text = |e| Expr::call(vyrn_codegen::GEN_CODE, vec![e], 0);
        let code = match returns_code(f) {
            true => call,
            false if translates(f, program) => text(Expr::Field {
                id: Id::NEW,
                expr: Box::new(call),
                field: "text".into(),
                line: 0,
            }),
            false => text(call),
        };
        let hand_over = Stmt::expr(Expr::call(vyrn_codegen::GEN_RESULT, vec![code], 0));
        body.push(Stmt::If {
            id: Id::NEW,
            cond: Expr::Binary {
                id: Id::NEW,
                op: vyrn_frontend::ast::BinOp::Eq,
                lhs: Box::new(Expr::var("@g", 0)),
                rhs: Box::new(Expr::str(f.name.clone())),
                line: 0,
            },
            then_block: Block {
                id: Id::NEW,
                // Bound, not passed inline: the release of an argument
                // temporary is refused.
                stmts: (f.params.iter().take(reflected(f, program)).enumerate())
                    .map(|(i, par)| {
                        let entry = Expr::call(reflected_entry(i, &par.ty), vec![], 0);
                        Stmt::let_(format!("@reflected{i}"), entry, 0)
                    })
                    .chain([hand_over])
                    .chain([Stmt::ret(Expr::int(0), 0)])
                    .collect(),
            },
            else_block: None,
            line: 0,
        });
    }
    // Unreachable: `run` checks the target first. Falling off the chain would
    // emit an empty module, so read past the end of `args()` and trap instead.
    body.push(Stmt::expr(Expr::call(
        GEN_HOST.print.1,
        vec![argv(1_000_000_000)],
        0,
    )));
    body.push(Stmt::ret(Expr::int(0), 0));

    p.functions
        .push(Function::synth("main", Vec::new(), Type::Int, body));
    prepare(&mut p)?;
    Some(p)
}

/// Makes a program compilable by [`vyrn_codegen::direct::compile_gen_host`]:
/// clears every `is_gen` and synthesizes the entry points and decoders the
/// structured builtins need. The driver calls it too, for a `test` block that
/// calls a generator.
pub fn prepare(p: &mut Program) -> Option<()> {
    // Every `gen fn`, not only the dispatched ones: a generator's helpers are
    // `gen fn` too, and codegen skips a `gen fn`.
    for f in p.functions.iter_mut() {
        f.is_gen = false;
    }
    p.host.gen = true;
    // Synthesized before the emitter sees the program, so every pass covers
    // them like any other function.
    reflect_entries(p)
}

// Structured host results. `lex`, `moduleInterface` and `contractOf` each
// return a value of a known named type, so one transfer serves them: the host
// (`encode`) walks the static type over the value, and a synthesized decoder
// walks the same type pulling atoms back. Only an array's length and an
// Option's presence are tagged, because the reader knows what comes next. The
// decoders are ordinary Vyrn, so a change to record lowering cannot make the
// two walks disagree.

/// One `args()[i]` read back at the parameter's declared type, an `Int64`
/// by `parse`, the linked name of the [`GEN_HOST`] home member; `None` where
/// one is needed and the load linked none. The `None` arm of `parse` is
/// unreachable, because [`dispatchable`] admits only what argv carries; its
/// `0` gives the `match` a type.
fn at_type(e: Expr, ty: &Type, parse: Option<&str>) -> Option<Expr> {
    use vyrn_frontend::ast::{ArmBody, Binder, MatchArm, Pattern};
    if ty.is_string() {
        return Some(e);
    }
    let option = vyrn_frontend::sums::option();
    Some(Expr::matching(
        Expr::call(parse?, vec![e], 0),
        vec![
            MatchArm::new(
                Pattern::variant(option.success(), vec![Binder::synthetic("v")]),
                ArmBody::Expr(Expr::var("v", 0)),
            ),
            MatchArm::new(
                Pattern::variant(option.failure(), Vec::new()),
                ArmBody::Expr(Expr::int(0)),
            ),
        ],
        0,
    ))
}

/// Appends an entry point per reachable structured builtin, plus its decoders.
/// `None` declines the whole run.
fn reflect_entries(p: &mut Program) -> Option<()> {
    let reaches = |what: &str| {
        p.functions
            .iter()
            .any(|f| vyrn_frontend::checker::fn_calls(f.block()).contains(what))
    };
    let named = |n: &str| Type::Named(n.into());
    let mut dec = Decoders::new(p);
    let mut entries: Vec<Function> = Vec::new();
    let str_param = |n: &str| Param::synth(n, Type::string());
    // `fn <entry>(arg) -> T { @reflect(kind, arg); return <decode T>() }`.
    let mut entry =
        |name: String, params: Vec<Param>, ret: Type, kind: i64, arg: Expr, d: &mut Decoders| {
            let body = d.decode(&ret)?;
            entries.push(Function::synth(
                &name,
                params,
                ret,
                vec![
                    Stmt::expr(Expr::call(
                        vyrn_codegen::GEN_REFLECT,
                        vec![Expr::int(kind), arg],
                        0,
                    )),
                    Stmt::ret(body, 0),
                ],
            ));
            Some(())
        };

    if reaches("moduleInterface") {
        entry(
            vyrn_codegen::GEN_ENTRY_MODULE_INTERFACE.to_string(),
            vec![str_param("path")],
            named("ModuleInterface"),
            vyrn_codegen::REFLECT_MODULE_INTERFACE,
            Expr::var("path", 0),
            &mut dec,
        )?;
    }
    if reaches("moduleCode") {
        entry(
            vyrn_codegen::GEN_ENTRY_MODULE_CODE.to_string(),
            vec![str_param("path")],
            named("ModuleCode"),
            vyrn_codegen::REFLECT_MODULE_CODE,
            Expr::var("path", 0),
            &mut dec,
        )?;
    }
    // One entry per reflected parameter's place and type. `prepare` has cleared
    // `is_gen`, so `dispatchable` no longer answers.
    let mut wanted: Vec<(usize, Type)> = Vec::new();
    for f in p.functions.iter().filter(|f| f.exported) {
        for (i, par) in f.params.iter().take(reflected(f, p)).enumerate() {
            if !wanted.contains(&(i, par.ty.clone())) {
                wanted.push((i, par.ty.clone()));
            }
        }
    }
    for (i, ty) in wanted {
        let name = reflected_entry(i, &ty);
        let at = Expr::str(i.to_string());
        entry(
            name,
            Vec::new(),
            ty,
            vyrn_codegen::REFLECT_TYPE_ARG,
            at,
            &mut dec,
        )?;
    }
    // Each is shadowable: a user function of that name wins, and emitting no
    // entry leaves that call site alone.
    let nodes = || Type::array(named("VyrnNode"));
    for (builtin, entry_name, answer, kind) in [
        (
            "lex",
            vyrn_codegen::GEN_ENTRY_LEX,
            Type::array(named("Token")),
            vyrn_codegen::REFLECT_LEX,
        ),
        (
            "vyrnModule",
            vyrn_codegen::GEN_ENTRY_VYRN_MODULE,
            nodes(),
            vyrn_codegen::REFLECT_VYRN_MODULE,
        ),
        (
            "vyrnType",
            vyrn_codegen::GEN_ENTRY_VYRN_TYPE,
            nodes(),
            vyrn_codegen::REFLECT_VYRN_TYPE,
        ),
        (
            "testImports",
            vyrn_codegen::GEN_ENTRY_TEST_IMPORTS,
            Type::array(Type::Int),
            vyrn_codegen::REFLECT_TEST_IMPORTS,
        ),
        (
            "codeRuns",
            vyrn_codegen::GEN_ENTRY_CODE_RUNS,
            Type::array(named("CodeRun")),
            vyrn_codegen::REFLECT_CODE_RUNS,
        ),
        (
            "valueChains",
            vyrn_codegen::GEN_ENTRY_VALUE_CHAINS,
            Type::array(named("ValueChain")),
            vyrn_codegen::REFLECT_VALUE_CHAINS,
        ),
    ] {
        if reaches(builtin) && !p.functions.iter().any(|f| f.name == builtin) {
            let params = vec![str_param("src")];
            let src = Expr::var("src", 0);
            entry(entry_name.to_string(), params, answer, kind, src, &mut dec)?;
        }
    }
    // One nullary entry per declared contract: a contract name is a
    // declaration, not a value, and there are few per module closure.
    if reaches("contractOf") {
        for name in p
            .contracts
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>()
        {
            entry(
                vyrn_frontend::checker::gen_entry_contract_of(&name),
                Vec::new(),
                named("ContractInfo"),
                vyrn_codegen::REFLECT_CONTRACT_OF,
                Expr::str(name),
                &mut dec,
            )?;
        }
    }
    p.functions.extend(entries);
    p.functions.extend(dec.fns);
    vyrn_frontend::number_again(p);
    Some(())
}

/// The synthesized decoders, one per composite type, memoized by name.
struct Decoders {
    types: vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    fns: Vec<Function>,
    made: vyrn_frontend::hash::QuickSet<String>,
}

impl Decoders {
    fn new(p: &Program) -> Self {
        Decoders {
            types: p
                .type_decls
                .iter()
                .map(|t| (t.name.clone(), t.clone()))
                .collect(),
            fns: Vec::new(),
            made: vyrn_frontend::hash::QuickSet::default(),
        }
    }

    /// The expression that decodes one value of `ty`: a stream primitive for a
    /// scalar, else a call to a decoder materialized on demand.
    fn decode(&mut self, ty: &Type) -> Option<Expr> {
        Some(match vyrn_frontend::types::resolve(ty, &self.types) {
            ref t if t.is_string() => Expr::call(vyrn_codegen::GEN_NEXT_STR, vec![], 0),
            Type::Named(n) if n == "Code" => Expr::call(
                vyrn_codegen::GEN_CODE,
                vec![Expr::call(vyrn_codegen::GEN_NEXT_STR, vec![], 0)],
                0,
            ),
            Type::Int | Type::IntN { .. } => Expr::call(vyrn_codegen::GEN_NEXT_INT, vec![], 0),
            Type::Bool => Expr::Binary {
                id: Id::NEW,
                op: vyrn_frontend::ast::BinOp::Eq,
                lhs: Box::new(Expr::call(vyrn_codegen::GEN_NEXT_INT, vec![], 0)),
                rhs: Box::new(Expr::int(1)),
                line: 0,
            },
            _ => {
                let name = self.materialize(ty)?;
                Expr::call(&name, vec![], 0)
            }
        })
    }

    /// Emits the decoder for a composite type once and returns its name.
    fn materialize(&mut self, ty: &Type) -> Option<String> {
        // The readable suffix alone is not injective (a type named `Opt_Str`
        // mangles as `Option<String>` does), so the structural hash joins it.
        let name = format!(
            "__vyrnGenDec_{}_h{}",
            mangle(ty)?,
            &vyrn_frontend::hash::sha256_hex(format!("{ty:?}").as_bytes())[..16]
        );
        if !self.made.insert(name.clone()) {
            return Some(name);
        }
        let resolved = vyrn_frontend::types::resolve(ty, &self.types);
        // A resolved `Option<T>` is a variant list, so
        // the payload comes from the reader.
        let opt = vyrn_frontend::types::option_payload(&resolved).cloned();
        let body = match resolved {
            // The length, then that many elements.
            ref arr_ty if let Some(inner) = arr_ty.array_of() => {
                let elem = self.decode(&inner)?;
                vec![
                    Stmt::Let {
                        id: Id::NEW,
                        name: "n".into(),
                        mutable: false,
                        ty: Some(Type::Int),
                        clause: None,
                        value: Expr::call(vyrn_codegen::GEN_NEXT_INT, vec![], 0),
                        line: 0,
                        col: 0,
                    },
                    Stmt::Let {
                        id: Id::NEW,
                        name: "xs".into(),
                        mutable: true,
                        ty: Some(ty.clone()),
                        clause: None,
                        value: Expr::ArrayLit {
                            id: Id::NEW,
                            elems: Vec::new(),
                            line: 0,
                        },
                        line: 0,
                        col: 0,
                    },
                    Stmt::Let {
                        id: Id::NEW,
                        name: "i".into(),
                        mutable: true,
                        ty: Some(Type::Int),
                        clause: None,
                        value: Expr::int(0),
                        line: 0,
                        col: 0,
                    },
                    Stmt::While {
                        id: Id::NEW,
                        invariant: None,
                        cond: Expr::Binary {
                            id: Id::NEW,
                            op: vyrn_frontend::ast::BinOp::Lt,
                            lhs: Box::new(Expr::var("i", 0)),
                            rhs: Box::new(Expr::var("n", 0)),
                            line: 0,
                        },
                        body: Block {
                            id: Id::NEW,
                            stmts: vec![
                                // `push` returns the reallocated array, so it
                                // is stored back.
                                Stmt::Assign {
                                    id: Id::NEW,
                                    name: "xs".into(),
                                    value: Expr::call(
                                        GEN_HOST.push,
                                        vec![Expr::var("xs", 0), elem],
                                        0,
                                    ),
                                    line: 0,
                                },
                                Stmt::Assign {
                                    id: Id::NEW,
                                    name: "i".into(),
                                    value: Expr::Binary {
                                        id: Id::NEW,
                                        op: vyrn_frontend::ast::BinOp::Add,
                                        lhs: Box::new(Expr::var("i", 0)),
                                        rhs: Box::new(Expr::int(1)),
                                        line: 0,
                                    },
                                    line: 0,
                                },
                            ],
                        },
                        line: 0,
                    },
                    Stmt::ret(Expr::var("xs", 0), 0),
                ]
            }
            // One tag atom, then the payload only when it is there.
            _ if opt.is_some() => {
                let some = self.decode(&opt.clone()?)?;
                vec![
                    Stmt::If {
                        id: Id::NEW,
                        cond: Expr::Binary {
                            id: Id::NEW,
                            op: vyrn_frontend::ast::BinOp::Eq,
                            lhs: Box::new(Expr::call(vyrn_codegen::GEN_NEXT_INT, vec![], 0)),
                            rhs: Box::new(Expr::int(1)),
                            line: 0,
                        },
                        then_block: Block {
                            id: Id::NEW,
                            stmts: vec![Stmt::ret(vyrn_frontend::sums::some(some), 0)],
                        },
                        else_block: None,
                        line: 0,
                    },
                    Stmt::ret(vyrn_frontend::sums::none(), 0),
                ]
            }
            // The variant's index, then its payloads. The last variant takes no
            // test, so every path returns.
            Type::Enum(variants) => {
                let mut body = vec![Stmt::Let {
                    id: Id::NEW,
                    name: "tag".into(),
                    mutable: false,
                    ty: Some(Type::Int),
                    clause: None,
                    value: Expr::call(vyrn_codegen::GEN_NEXT_INT, vec![], 0),
                    line: 0,
                    col: 0,
                }];
                let last = variants.len().checked_sub(1)?;
                for (i, v) in variants.iter().enumerate() {
                    let args = (v.payload.iter()).map(|p| self.decode(p));
                    let args = args.collect::<Option<Vec<_>>>()?;
                    // A case that is a record type stores each field that has more than
                    // one value.
                    let of = Type::Named(v.name.as_str().into());
                    let record = vyrn_frontend::types::record_fields(&of, &self.types);
                    let made = match (record, args.is_empty()) {
                        (Some(fields), _) => {
                            let mut args = args.into_iter();
                            let mut value = |f: &vyrn_frontend::ast::Field| {
                                let only = vyrn_frontend::types::only_value(&f.ty, &self.types);
                                Some((
                                    f.name.clone(),
                                    only.map(|l| l.expr()).or_else(|| args.next())?,
                                ))
                            };
                            Expr::StructLit {
                                alias: None,
                                id: Id::NEW,
                                name: v.name.to_string(),
                                fields: fields.iter().map(&mut value).collect::<Option<_>>()?,
                                line: 0,
                            }
                        }
                        (None, true) => Expr::var(&v.name, 0),
                        (None, false) => Expr::call(&v.name, args, 0),
                    };
                    let ret = Stmt::ret(made, 0);
                    body.push(match i == last {
                        true => ret,
                        false => Stmt::If {
                            id: Id::NEW,
                            cond: Expr::Binary {
                                id: Id::NEW,
                                op: vyrn_frontend::ast::BinOp::Eq,
                                lhs: Box::new(Expr::var("tag", 0)),
                                rhs: Box::new(Expr::int(i as i64)),
                                line: 0,
                            },
                            then_block: Block {
                                id: Id::NEW,
                                stmts: vec![ret],
                            },
                            else_block: None,
                            line: 0,
                        },
                    });
                }
                body
            }
            // Fields in declaration order, which the host pushed: both sides
            // read `record_fields`.
            Type::Record(_) => {
                let Type::Named(rec) = ty else { return None };
                let fields = vyrn_frontend::types::record_fields(ty, &self.types)?.into_owned();
                let mut lit = Vec::new();
                for f in &fields {
                    lit.push((f.name.clone(), self.decode(&f.ty)?));
                }
                vec![Stmt::ret(
                    Expr::StructLit {
                        alias: None,
                        id: Id::NEW,
                        name: rec.to_string(),
                        fields: lit,
                        line: 0,
                    },
                    0,
                )]
            }
            _ => return None,
        };
        self.fns
            .push(Function::synth(&name, Vec::new(), ty.clone(), body));
        Some(name)
    }
}

/// A decoder's name suffix, for the shapes reflected types are built from;
/// anything else declines.
fn mangle(ty: &Type) -> Option<String> {
    Some(match ty {
        ref t if t.is_string() => "Str".into(),
        Type::Named(n) => n.to_string(),
        ref arr_ty if let Some(t) = arr_ty.array_of() => format!("Arr_{}", mangle(t)?),
        // The built-in `Option`, however spelled; `encode` reads the same payload.
        _ if vyrn_frontend::types::option_payload(ty).is_some() => format!(
            "Opt_{}",
            mangle(vyrn_frontend::types::option_payload(ty).expect("an Option payload"))?
        ),
        Type::Int => "Int".into(),
        Type::Bool => "Bool".into(),
        _ => return None,
    })
}

/// Compiles the wrapper program with the direct backend, which needs no C
/// toolchain. `vyrn-cli/tests/all/genwasm.rs` runs every generator example under
/// both engines and fails on a byte of difference; a program the backend
/// cannot compile declines.
#[cfg(feature = "host")]
fn compile_to_wasm(_key: &str, program: &Program) -> Result<Vec<u8>, EngineError> {
    vyrn_codegen::direct::compile_gen_host(program).map_err(|e| match e {
        GenError::Refused(ds) => EngineError::Refused(ds),
        GenError::Failed(e) => decline(&e),
        GenError::Unchecked => decline("the backend asked to check a checked program"),
    })
}

// The `read` import's modes, shared with the emitter. Mode 0, `readFile`'s,
// reads the file as text and has no name: every mode no arm of `serve` names.
/// `readFileBytes`: the file's bytes, which need not be UTF-8.
const MODE_BYTES: i32 = 1;
const MODE_LIST: i32 = 2;
/// Not a read: `moduleInterface` needs the resolver and the loader, so it is
/// served on the host thread like one.
const MODE_MODULE_INTERFACE: i32 = 3;
/// `moduleCode`: served as `MODE_MODULE_INTERFACE` is.
const MODE_MODULE_CODE: i32 = 6;
/// The module reflection a mode asks for, if it asks for one.
fn reflect_of(mode: i32) -> Option<vyrn_frontend::schema_reflect::Reflect> {
    use vyrn_frontend::schema_reflect::Reflect;
    match mode {
        MODE_MODULE_INTERFACE => Some(Reflect::Interface),
        MODE_MODULE_CODE => Some(Reflect::Code),
        _ => None,
    }
}
/// Not a read: `codeAt` asks for the bytes a read already served.
const MODE_CODE_AT: i32 = 5;
/// `syntaxParser`: a read, whose bytes the host thread writes a parser from.
pub const MODE_SYNTAX: i32 = 7;
/// `syntaxReporter`: a read, whose bytes the host writes the reports of.
pub const MODE_REPORT: i32 = 9;
/// Not a read: `appPath` asks for an input's path from the project root.
const MODE_APP_PATH: i32 = 8;

/// One unit of a structured host result. Encoder and decoder walk the same
/// static type, so the variant is not a tag the decoder consults: a `nextInt`
/// that finds a string means the two walks disagreed.
pub enum Atom {
    Int(i64),
    Str(std::borrow::Cow<'static, str>),
}

/// The host side of the `vyrn_gen` imports: the code arena, the atom stream,
/// the stash, and the declarations `contractOf` and `lex` read.
#[derive(Default)]
#[cfg(feature = "host")]
pub struct GenState {
    /// The last served read or `render`, waiting for `fetch` to copy it into
    /// guest memory. The host never allocates on the guest's side.
    stash: std::borrow::Cow<'static, [u8]>,
    /// The code-quote arena. Per generation run, so a handle from one run is
    /// meaningless in the next.
    code: Arena,
    /// The structured result being handed over, and the decoder's position. A
    /// stream is fully consumed before the next `reflect`.
    atoms: Vec<Atom>,
    cursor: usize,
    /// The generator's declarations, so `contractOf` and `lex` are answered on
    /// this thread without the resolver.
    types: std::sync::Arc<vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>>,
    contracts: std::sync::Arc<Vec<vyrn_frontend::ast::ContractDecl>>,
    /// What the generator's reflected parameters receive, in order.
    reflected: Vec<Expr>,
    /// The line to the thread that holds the resolver; `None` for a `test`
    /// door, whose `readFile` and `moduleInterface` are refused.
    caps: Option<Caps>,
}

#[cfg(feature = "host")]
impl GenState {
    /// Takes the declarations `contractOf` and `lex` reflect over.
    pub fn new(p: &Program) -> Self {
        GenState {
            types: std::sync::Arc::new(type_map(p)),
            contracts: std::sync::Arc::new(p.contracts.clone()),
            ..GenState::default()
        }
    }
}

/// The `Code` values of one generation run, and the one home of what each
/// `vyrn_gen` code import does: the native linker and the playground's exports
/// decode the guest's arguments and call the method of the import's name. A
/// `Code` value is an index into `ropes`. An `Err` is a refusal that ends the
/// run.
#[derive(Default)]
pub struct Arena {
    ropes: Vec<Arc<Rope>>,
    /// A `Code` generator's result, set once by the wrapper's `result` call.
    result: Option<Arc<Rope>>,
    /// [`Written::grammars`].
    grammars: Vec<String>,
    /// [`Written::islands`].
    islands: Vec<Island>,
    /// What serves the run's reads in the page; `None` on the native host,
    /// whose own thread serves them.
    page: Option<PageHost>,
}

impl Arena {
    /// The rope a handle names. Compiled code only holds handles the imports
    /// made, but the index is guest-supplied, so it is checked.
    fn rope(&self, h: i64) -> Result<&Arc<Rope>, String> {
        (self.ropes.get(h as usize)).ok_or_else(|| format!("bad code handle {h}"))
    }

    fn intern(&mut self, rope: Arc<Rope>) -> i64 {
        self.ropes.push(rope);
        self.ropes.len() as i64 - 1
    }

    fn leaf(&mut self, span: Span) -> i64 {
        self.intern(Arc::new(Rope::Leaf(vec![span])))
    }

    /// A quote's part, written by module `key` at `line:col`; the loader
    /// stamped the key after the parse.
    pub fn text(&mut self, text: String, key: String, line: i64, col: i64) -> i64 {
        let at = Pos {
            line: line as usize,
            col: col as usize,
        };
        let author = Author::File {
            key: key.into(),
            at,
        };
        let kind = Kind::Code;
        self.leaf(Span {
            text,
            author,
            shown: None,
            kind,
        })
    }

    /// A String as the call site's data.
    pub fn data(&mut self, text: String) -> i64 {
        self.leaf(Span::data(text))
    }

    pub fn name(&mut self, s: &str) -> Result<i64, String> {
        Ok(self.leaf(vyrn_frontend::gen::name_span(s)?))
    }

    pub fn diag(&mut self, sev: &str, anchor: &str, msg: &str) -> Result<i64, String> {
        Ok(self.leaf(vyrn_frontend::gen::diag_span(sev, anchor, msg)?))
    }

    /// `codeAt`: `bytes` are what the run read from `path`, which resolved to
    /// module `key`.
    #[cfg(feature = "host")]
    fn code_at(
        &mut self,
        key: &str,
        path: &str,
        bytes: &[u8],
        at: (i64, i64),
        text: &str,
    ) -> Result<i64, String> {
        let at = (at.0.max(0) as usize, at.1.max(0) as usize);
        Ok(self.leaf(vyrn_frontend::gen::copied_span(key, path, bytes, at, text)?))
    }

    pub fn at(&mut self, h: i64, path: &str, line: i64, col: i64) -> Result<i64, String> {
        let at = (line.max(0) as usize, col.max(0) as usize);
        let rope = vyrn_frontend::gen::shown_at(self.rope(h)?, path, at);
        Ok(self.intern(Arc::new(rope)))
    }

    /// Splices the value codegen sent as a tag, one word and, for a `String`,
    /// its text, re-indented to `indent`. Floats cross as bits because the
    /// shortest-roundtrip formatting belongs on this side.
    pub fn splice(
        &mut self,
        tag: i32,
        bits: i64,
        text: Option<String>,
        indent: &str,
    ) -> Result<i64, String> {
        let val = match (tag, text) {
            (vyrn_codegen::TAG_STR, Some(s)) => Spliced::Str(s),
            (vyrn_codegen::TAG_CODE, None) => Spliced::Code(self.rope(bits)?.clone()),
            (vyrn_codegen::TAG_BOOL, None) => Spliced::Bool(bits != 0),
            // Codegen sign-extends a signed integer of any width.
            (vyrn_codegen::TAG_INT, None) => Spliced::Int {
                v: bits,
                signed: true,
            },
            (vyrn_codegen::TAG_UINT, None) => Spliced::Int {
                v: bits,
                signed: false,
            },
            (vyrn_codegen::TAG_F64, None) => Spliced::F64(f64::from_bits(bits as u64)),
            (vyrn_codegen::TAG_F32, None) => Spliced::F32(f32::from_bits(bits as u32)),
            (other, _) => return Err(format!("bad splice tag {other}")),
        };
        Ok(self.intern(vyrn_frontend::gen::gen_code_splice(&val, indent)?))
    }

    pub fn concat(&mut self, a: i64, b: i64) -> Result<i64, String> {
        let cat = Rope::Cat(self.rope(a)?.clone(), self.rope(b)?.clone());
        Ok(self.intern(Arc::new(cat)))
    }

    pub fn result(&mut self, h: i64) -> Result<(), String> {
        let rope = self.rope(h)?.clone();
        match self.result.replace(rope) {
            Some(_) => Err("the generator handed over two results".into()),
            None => Ok(()),
        }
    }

    pub fn render(&self, h: i64) -> Result<String, String> {
        Ok(vyrn_frontend::gen::render_code(self.rope(h)?))
    }

    /// Hands the guest what a `read` or `syntaxParser` import was served: a
    /// read's status in the high word and its length in the low, with the
    /// bytes `fetch` copies; or a parser's `Code` handle, whose grammar
    /// [`Written::grammars`] records.
    pub fn answer(&mut self, served: Served) -> Result<(i64, Vec<u8>), String> {
        match served {
            Served::Bytes(status, bytes) => Ok(((status as i64) << 32 | bytes.len() as i64, bytes)),
            Served::Parser(key, span, islands) => {
                let island = |i| Island {
                    grammar: key.clone(),
                    ..i
                };
                self.islands.extend(islands.into_iter().map(island));
                self.grammars.push(key);
                Ok((self.leaf(*span), Vec::new()))
            }
            Served::Copy(..) | Served::Lit(_) => {
                Err("a read was answered with a copy or a literal".to_string())
            }
        }
    }

    /// Serves a `read` (`mode` its mode), `syntaxParser` or `syntaxReporter`
    /// import of the guest's `path` from the page's files, as the native host's
    /// thread does, and hands the guest the answer ([`Arena::answer`]).
    pub fn page_read(&mut self, path: &str, mode: i32) -> Result<(i64, Vec<u8>), String> {
        let host = self
            .page
            .as_mut()
            .ok_or("no generator is running in the page")?;
        let inputs = GenInputs {
            engine: None,
            resolver: &*host.files,
            opts: &host.opts,
            module: host.module.clone(),
            importer_dir: host.importer_dir.clone(),
            project: host.project.clone(),
            allowed: host.allowed.clone(),
            aliased: host.aliased.clone(),
            fuel: 0,
            max_output: 0,
            sources_fingerprint: None,
            reflected: Vec::new(),
            checked: true,
        };
        let served = serve(&inputs, &mut host.reads, path, mode)?;
        self.answer(served)
    }

    /// What the generator wrote: the value its wrapper handed to `result`.
    pub fn written(&mut self) -> Result<Written, String> {
        let code = self.result.take();
        let grammars = std::mem::take(&mut self.grammars);
        let islands = std::mem::take(&mut self.islands);
        code.map(|code| Written {
            grammars,
            islands,
            ..Written::code(&code)
        })
        .ok_or_else(|| "the generator handed over no result".into())
    }
}

/// A loop's accumulator is a chain of `Cat` nodes as deep as the loop ran, and
/// dropping its root first would recurse down the chain. Dropped newest first,
/// each node's children are still held by the arena, so no drop recurses.
impl Drop for Arena {
    fn drop(&mut self) {
        self.result = None;
        while self.ropes.pop().is_some() {}
    }
}

#[cfg(feature = "host")]
impl GenState {
    /// Starts handing over `lit` as a value of type `ty`. An unread atom from
    /// the previous stream means the decoder walked a shorter type than the
    /// encoder, and fails the run.
    fn stream(&mut self, ty: &Type, lit: &Expr) -> wasmtime::Result<()> {
        self.drained()?;
        self.atoms.clear();
        self.cursor = 0;
        encode(ty, lit, &self.types, &mut self.atoms).map_err(wasmtime::Error::msg)
    }

    /// [`GenState::stream`] of an `Array` the host made as rows.
    fn stream_rows(&mut self, rows: Rows) -> wasmtime::Result<()> {
        self.drained()?;
        self.atoms.clear();
        self.cursor = 0;
        encode_rows(rows, &self.types, &mut self.atoms).map_err(wasmtime::Error::msg)
    }

    fn drained(&self) -> wasmtime::Result<()> {
        if self.cursor != self.atoms.len() {
            return Err(wasmtime::Error::msg(format!(
                "generator decoder left {} atoms unread \u{2014} the host and guest walks of the \
                 reflected type disagree",
                self.atoms.len() - self.cursor
            )));
        }
        Ok(())
    }

    /// The next atom, moved out: the decoder reads each once.
    fn next_atom(&mut self) -> wasmtime::Result<Atom> {
        let a = self.atoms.get_mut(self.cursor).ok_or_else(|| {
            wasmtime::Error::msg(
                "generator decoder read past the end of a reflected value \u{2014} the host and guest \
                 walks of the reflected type disagree",
            )
        })?;
        self.cursor += 1;
        Ok(std::mem::replace(a, Atom::Int(0)))
    }
}

/// Pushes `lit`, a literal from the compiler's reflection, onto the atom stream
/// by walking the static type, as the decoder does. Fields are taken from the
/// literal by name, so their order in the literal does not matter.
pub fn encode(
    ty: &Type,
    lit: &Expr,
    types: &vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    out: &mut Vec<Atom>,
) -> Result<(), String> {
    let mut shapes = Shapes::new(types);
    let at = shapes.of(ty);
    shapes.encode(at, lit, out)
}

/// Pushes `rows` as an `Array` of the record they name. A field takes its column
/// by name, as [`encode`] takes one from a literal.
fn encode_rows(
    rows: Rows,
    types: &vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    out: &mut Vec<Atom>,
) -> Result<(), String> {
    let ty = Type::Named(rows.of.into());
    let fields = vyrn_frontend::types::record_fields(&ty, types)
        .ok_or_else(|| format!("`{}` is not a record", rows.of))?;
    let columns = (fields.iter())
        .map(|f| rows.fields.iter().position(|c| *c == f.name))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| format!("a field of `{}` has no column", rows.of))?;
    let width = rows.fields.len();
    let mut cells = rows.cells;
    out.reserve(1 + cells.len());
    out.push(Atom::Int((cells.len() / width) as i64));
    for row in cells.chunks_exact_mut(width) {
        for &c in &columns {
            match std::mem::replace(&mut row[c], Cell::Int(0)) {
                Cell::Int(n) => out.push(Atom::Int(n)),
                Cell::Str(s) => out.push(Atom::Str(s)),
                Cell::Ints(ns) => {
                    out.push(Atom::Int(ns.len() as i64));
                    out.extend(ns.into_iter().map(|n| Atom::Int(n as i64)));
                }
            }
        }
    }
    Ok(())
}

/// What [`encode`] walks for one type.
#[derive(Clone)]
enum Shape {
    Str,
    Int,
    Bool,
    /// A reflected type: its spelling, which the decoder turns into `Code`.
    Code,
    /// One presence atom, then the payload if there is one.
    Option(usize),
    /// The variant's index, then its payloads.
    Enum(std::rc::Rc<[Case]>),
    Array(usize),
    Record(std::rc::Rc<[(String, usize)]>),
    /// A type no reflection answers with.
    Other,
}

struct Case {
    name: String,
    payload: Vec<usize>,
    /// The stored fields' names, where the case is a record type.
    fields: Vec<String>,
}

/// The shapes of the types one [`encode`] meets, each resolved once however many
/// values it has.
struct Shapes<'a> {
    types: &'a vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    at: vyrn_frontend::hash::QuickMap<Type, usize>,
    all: Vec<(Type, Shape)>,
}

impl<'a> Shapes<'a> {
    fn new(
        types: &'a vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    ) -> Shapes<'a> {
        Shapes {
            types,
            at: Default::default(),
            all: Vec::new(),
        }
    }

    /// The index of `ty`'s shape. It is taken before the shape is made, because a
    /// type may hold itself.
    fn of(&mut self, ty: &Type) -> usize {
        if let Some(&at) = self.at.get(ty) {
            return at;
        }
        let at = self.all.len();
        self.at.insert(ty.clone(), at);
        self.all.push((ty.clone(), Shape::Other));
        self.all[at].1 = self.make(ty);
        at
    }

    fn make(&mut self, ty: &Type) -> Shape {
        let types = self.types;
        let resolved = vyrn_frontend::types::resolved(ty, types);
        // As in `Decoders::materialize`: the payload comes from the reader.
        let opt = vyrn_frontend::types::option_payload(&resolved).cloned();
        match &*resolved {
            t if t.is_string() => Shape::Str,
            Type::Int | Type::IntN { .. } => Shape::Int,
            Type::Bool => Shape::Bool,
            Type::Named(n) if n == "Code" => Shape::Code,
            _ if let Some(of) = opt => Shape::Option(self.of(&of)),
            // As in `Decoders::materialize`.
            Type::Enum(variants) => {
                // A case of a union is a type, which the link may have renamed.
                let written = |n: &str| types.get(n).map_or(n, |d| d.written()).to_string();
                let case = |v: &vyrn_frontend::ast::EnumVariant| Case {
                    name: written(v.name.as_str()),
                    payload: v.payload.iter().map(|p| self.of(p)).collect(),
                    fields: {
                        let of = Type::Named(v.name.as_str().into());
                        let stored = vyrn_frontend::types::case_fields(&of, types);
                        stored.iter().map(|f| f.name.clone()).collect()
                    },
                };
                Shape::Enum(variants.iter().map(case).collect())
            }
            arr_ty if let Some(inner) = arr_ty.array_of() => Shape::Array(self.of(&inner)),
            Type::Record(fields) => {
                let field = |f: &vyrn_frontend::ast::Field| (f.name.clone(), self.of(&f.ty));
                Shape::Record(fields.iter().map(field).collect())
            }
            _ => Shape::Other,
        }
    }

    fn encode(&self, at: usize, lit: &Expr, out: &mut Vec<Atom>) -> Result<(), String> {
        let (ty, shape) = &self.all[at];
        let wrong = || format!("cannot encode {lit:?} as {ty}");
        let option = vyrn_frontend::sums::option();
        let text = |s: &String| Atom::Str(s.clone().into());
        match (shape, lit) {
            (Shape::Str, Expr::Str(s, _)) => out.push(text(s)),
            (Shape::Int, Expr::Int(n, _)) => out.push(Atom::Int(*n)),
            (Shape::Bool, Expr::Bool(b, _)) => out.push(Atom::Int(*b as i64)),
            (Shape::Code, Expr::Call { name, args, .. }) if name == vyrn_codegen::GEN_CODE => {
                match args.as_slice() {
                    [Expr::Str(s, _)] => out.push(text(s)),
                    _ => return Err(wrong()),
                }
            }
            (Shape::Option(of), Expr::Call { name, args, .. })
                if name == option.success() && args.len() == 1 =>
            {
                out.push(Atom::Int(1));
                self.encode(*of, &args[0], out)?;
            }
            (Shape::Option(_), Expr::Var { name, .. }) if name == option.failure() => {
                out.push(Atom::Int(0))
            }
            (Shape::Enum(cases), _) => {
                let name = match lit {
                    Expr::Call { name, .. } | Expr::Var { name, .. } => name.as_str(),
                    Expr::StructLit { name, .. } => name,
                    _ => return Err(wrong()),
                };
                let i = (cases.iter().position(|c| c.name == name)).ok_or_else(wrong)?;
                let case = &cases[i];
                let args: Vec<&Expr> = match lit {
                    Expr::Call { args, .. } => args.iter().collect(),
                    Expr::StructLit { fields, .. } => {
                        let field = |f: &String| Some(&fields.iter().find(|(k, _)| k == f)?.1);
                        (case.fields.iter().map(field).collect::<Option<_>>()).ok_or_else(wrong)?
                    }
                    _ => Vec::new(),
                };
                if case.payload.len() != args.len() {
                    return Err(wrong());
                }
                out.push(Atom::Int(i as i64));
                for (&p, a) in case.payload.iter().zip(args) {
                    self.encode(p, a, out)?;
                }
            }
            (Shape::Array(of), Expr::ArrayLit { elems, .. }) => {
                out.push(Atom::Int(elems.len() as i64));
                for e in elems {
                    self.encode(*of, e, out)?;
                }
            }
            (Shape::Record(decl), Expr::StructLit { fields, .. }) => {
                for (name, of) in decl.iter() {
                    let v = (fields.iter().find(|(k, _)| k == name))
                        .map(|(_, v)| v)
                        .ok_or_else(|| format!("reflected literal has no field `{name}`"))?;
                    self.encode(*of, v, out)?;
                }
            }
            _ => return Err(wrong()),
        }
        Ok(())
    }
}

/// The guest's end of the capability channel.
///
/// The guest runs on its own thread because wasmtime needs `'static` store data
/// and the resolver is borrowed; channels avoid an `unsafe` lifetime extension.
#[cfg(feature = "host")]
struct Caps {
    req: mpsc::Sender<(String, i32)>,
    resp: mpsc::Receiver<Result<Served, String>>,
}

/// The host's answer to a capability import: bytes for a read or a listing,
/// the reflection literal for `moduleInterface`, or the key and bytes `codeAt`
/// copies from. [`Arena::answer`] hands a read or a parser to the guest.
pub enum Served {
    Bytes(i32, Vec<u8>),
    Copy(String, Vec<u8>),
    /// A grammar's parser or its report, the grammar's key, and the parser's
    /// islands.
    Parser(String, Box<Span>, Vec<Island>),
    /// Encoded on the guest thread, so one [`encode`] call serves all three
    /// structured builtins.
    Lit(Box<Expr>),
}

/// A host-side refusal carried out as a trap: a read outside the declared
/// inputs, or a value with no splice rule. Both abort generation; neither may
/// reach the generator as a value.
#[derive(Debug)]
#[cfg(feature = "host")]
struct Denied(String);

#[cfg(feature = "host")]
impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(feature = "host")]
impl std::error::Error for Denied {}

/// An [`Arena`] refusal as the trap that carries it out.
#[cfg(feature = "host")]
fn denied<V>(r: Result<V, String>) -> wasmtime::Result<V> {
    r.map_err(|m| wasmtime::Error::new(Denied(m)))
}

/// Serves the `vyrn_gen` imports [`vyrn_codegen::direct::compile_gen_host`]
/// emits. Splicing, escaping and float formatting are the frontend's own
/// functions (`vyrn_frontend::gen`). [`wasi::instantiate`] links them for every
/// module.
#[cfg(feature = "host")]
fn link<X: 'static, A: wasi::Address>(
    linker: &mut wasmtime::Linker<wasi::Guest<X>>,
) -> wasmtime::Result<()> {
    use wasmtime::{Caller, Error, Result};
    type T<X> = wasi::Guest<X>;
    // `read` resolves and stashes; `fetch` copies the stash into a buffer the
    // guest allocated, so the host never allocates in linear memory.
    linker.func_wrap(
        "vyrn_gen",
        "read",
        |mut caller: Caller<'_, T<X>>, path: A, mode: i32| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            let streams = &mut host.gen;
            let path = guest_string(data, path)?;
            let caps = streams.caps.as_ref().ok_or_else(|| Error::msg("no host"))?;
            caps.req
                .send((path, mode))
                .map_err(|_| Error::msg("generator host is gone"))?;
            let served = caps
                .resp
                .recv()
                .map_err(|_| Error::msg("generator host is gone"))?;
            // A scoping violation traps.
            let (value, bytes) = denied(served.and_then(|s| streams.code.answer(s)))?;
            streams.stash = bytes.into();
            Ok(value)
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "fetch",
        |mut caller: Caller<'_, T<X>>, dest: A| -> Result<()> {
            let (data, host) = guest_mem(&mut caller)?;
            let streams = &mut host.gen;
            let stash = std::mem::take(&mut streams.stash);
            let slot = data
                .get_mut(dest.at()..dest.at() + stash.len())
                .ok_or_else(|| Error::msg("bad fetch destination"))?;
            slot.copy_from_slice(&stash);
            Ok(())
        },
    )?;

    // The code-quote arena: `Code` is an i64 handle, and every operation on it
    // runs in [`Arena`]; a refusal traps.
    linker.func_wrap(
        "vyrn_gen",
        "text",
        |mut caller: Caller<'_, T<X>>, s: A, key: A, line: i64, col: i64| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            Ok((host.gen.code).text(guest_string(data, s)?, guest_string(data, key)?, line, col))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "data",
        |mut caller: Caller<'_, T<X>>, s: A| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            Ok(host.gen.code.data(guest_string(data, s)?))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "name",
        |mut caller: Caller<'_, T<X>>, s: A| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            denied(host.gen.code.name(&guest_string(data, s)?))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "diag",
        |mut caller: Caller<'_, T<X>>, sev: A, anchor: A, msg: A| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            let (sev, anchor, msg) = (
                guest_string(data, sev)?,
                guest_string(data, anchor)?,
                guest_string(data, msg)?,
            );
            denied(host.gen.code.diag(&sev, &anchor, &msg))
        },
    )?;
    // `codeAt` asks the host thread for the bytes the run read at `path`.
    linker.func_wrap(
        "vyrn_gen",
        "codeAt",
        |mut caller: Caller<'_, T<X>>, path: A, line: i64, col: i64, s: A| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            let streams = &mut host.gen;
            let (path, text) = (guest_string(data, path)?, guest_string(data, s)?);
            let caps = streams.caps.as_ref().ok_or_else(|| Error::msg("no host"))?;
            caps.req
                .send((path.clone(), MODE_CODE_AT))
                .map_err(|_| Error::msg("generator host is gone"))?;
            let (key, bytes) = match caps.resp.recv() {
                Ok(Ok(Served::Copy(key, bytes))) => (key, bytes),
                Ok(Ok(_)) => return Err(Error::msg("codeAt answered with no copy")),
                Ok(Err(msg)) => return Err(Error::new(Denied(msg))),
                Err(_) => return Err(Error::msg("generator host is gone")),
            };
            denied((streams.code).code_at(&key, &path, &bytes, (line, col), &text))
        },
    )?;
    // What a grammar writes: its parser, or the reports of its refusals.
    for (import, mode) in [
        ("syntaxParser", MODE_SYNTAX),
        ("syntaxReporter", MODE_REPORT),
    ] {
        linker.func_wrap(
            "vyrn_gen",
            import,
            move |mut caller: Caller<'_, T<X>>, path: A| -> Result<i64> {
                let (data, host) = guest_mem(&mut caller)?;
                let streams = &mut host.gen;
                let path = guest_string(data, path)?;
                let caps = streams.caps.as_ref().ok_or_else(|| Error::msg("no host"))?;
                caps.req
                    .send((path, mode))
                    .map_err(|_| Error::msg("generator host is gone"))?;
                let served = caps
                    .resp
                    .recv()
                    .map_err(|_| Error::msg("generator host is gone"))?;
                Ok(denied(served.and_then(|s| streams.code.answer(s)))?.0)
            },
        )?;
    }
    linker.func_wrap(
        "vyrn_gen",
        "at",
        |mut caller: Caller<'_, T<X>>, h: i64, path: A, line: i64, col: i64| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            denied(host.gen.code.at(h, &guest_string(data, path)?, line, col))
        },
    )?;
    // A `String` crosses as a pointer and anything else as `bits` and a null.
    linker.func_wrap(
        "vyrn_gen",
        "splice",
        |mut caller: Caller<'_, T<X>>, tag: i32, bits: i64, p: A, indent: A| -> Result<i64> {
            let (data, host) = guest_mem(&mut caller)?;
            let text = (p.at() != 0).then(|| guest_string(data, p)).transpose()?;
            let indent = guest_string(data, indent)?;
            denied(host.gen.code.splice(tag, bits, text, &indent))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "concat",
        |mut caller: Caller<'_, T<X>>, a: i64, b: i64| -> Result<i64> {
            denied(caller.data_mut().gen.code.concat(a, b))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "result",
        |mut caller: Caller<'_, T<X>>, h: i64| -> Result<()> {
            denied(caller.data_mut().gen.code.result(h))
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "render",
        |mut caller: Caller<'_, T<X>>, h: i64| -> Result<i64> {
            let s = &mut caller.data_mut().gen;
            s.stash = denied(s.code.render(h))?.into_bytes().into();
            Ok(s.stash.len() as i64)
        },
    )?;

    // `reflect` computes a value of a known named type in the host (the
    // lexer, linker and contract tables are compiler machinery) and leaves it
    // as an atom stream the decoder pulls back.
    linker.func_wrap(
        "vyrn_gen",
        "reflect",
        |mut caller: Caller<'_, T<X>>, kind: i64, arg: A| -> Result<()> {
            let (data, host) = guest_mem(&mut caller)?;
            let streams = &mut host.gen;
            let arg = guest_string(data, arg)?;
            match kind {
                // Needs the resolver, so it goes to the host thread.
                vyrn_codegen::REFLECT_MODULE_INTERFACE | vyrn_codegen::REFLECT_MODULE_CODE => {
                    let (mode, ty) = if kind == vyrn_codegen::REFLECT_MODULE_CODE {
                        (MODE_MODULE_CODE, "ModuleCode")
                    } else {
                        (MODE_MODULE_INTERFACE, "ModuleInterface")
                    };
                    let caps = streams.caps.as_ref().ok_or_else(|| Error::msg("no host"))?;
                    caps.req
                        .send((arg, mode))
                        .map_err(|_| Error::msg("generator host is gone"))?;
                    let lit = match caps.resp.recv() {
                        Ok(Ok(Served::Lit(lit))) => lit,
                        Ok(Ok(Served::Bytes(..) | Served::Copy(..) | Served::Parser(..))) => {
                            return Err(Error::msg("module reflection answered with bytes"))
                        }
                        // A scoping violation traps.
                        Ok(Err(msg)) => return Err(Error::new(Denied(msg))),
                        Err(_) => return Err(Error::msg("generator host is gone")),
                    };
                    streams.stream(&Type::Named(ty.into()), &lit)
                }
                // The generator's module closure carries its contracts.
                vyrn_codegen::REFLECT_CONTRACT_OF => {
                    let decl = streams
                        .contracts
                        .iter()
                        .find(|c| c.name == arg)
                        .ok_or_else(|| {
                            Error::new(Denied(format!(
                                "`contractOf` needs a declared contract name; `{arg}` is not \
                                     a contract"
                            )))
                        })?;
                    let lit = vyrn_frontend::schema_reflect::contract_info_lit(decl);
                    streams.stream(&Type::Named("ContractInfo".into()), &lit)
                }
                // The argument is the reflected value's place.
                vyrn_codegen::REFLECT_TYPE_ARG => {
                    let lit = (arg.parse::<usize>().ok())
                        .and_then(|i| streams.reflected.get(i).cloned())
                        .ok_or_else(|| Error::msg("no reflected value at that place"))?;
                    let ty = Type::Named(lit_type(&lit).unwrap_or_default().into());
                    streams.stream(&ty, &lit)
                }
                vyrn_codegen::REFLECT_LEX => {
                    streams.stream_rows(vyrn_frontend::gen::gen_lex_tokens(&arg))
                }
                vyrn_codegen::REFLECT_VYRN_MODULE | vyrn_codegen::REFLECT_VYRN_TYPE => {
                    let start = match kind {
                        vyrn_codegen::REFLECT_VYRN_MODULE => {
                            vyrn_frontend::recognizer::Start::Module
                        }
                        _ => vyrn_frontend::recognizer::Start::Type,
                    };
                    streams.stream_rows(vyrn_frontend::gen::gen_vyrn_nodes(&arg, start))
                }
                vyrn_codegen::REFLECT_CODE_RUNS => {
                    streams.stream_rows(vyrn_frontend::gen::gen_code_runs(&arg))
                }
                vyrn_codegen::REFLECT_VALUE_CHAINS => {
                    streams.stream_rows(vyrn_frontend::gen::gen_value_chains(&arg))
                }
                vyrn_codegen::REFLECT_TEST_IMPORTS => {
                    let lit = vyrn_frontend::gen::gen_test_imports_lit(&arg);
                    streams.stream(&Type::array(Type::Int), &lit)
                }
                other => Err(Error::msg(format!("bad reflect kind {other}"))),
            }
        },
    )?;
    linker.func_wrap(
        "vyrn_gen",
        "nextInt",
        |mut caller: Caller<'_, T<X>>| -> Result<i64> {
            match caller.data_mut().gen.next_atom()? {
                Atom::Int(n) => Ok(n),
                Atom::Str(_) => Err(Error::msg("reflected value: expected an Int atom")),
            }
        },
    )?;
    // Length, then `fetch`, so the host never allocates in guest memory.
    linker.func_wrap(
        "vyrn_gen",
        "nextStr",
        |mut caller: Caller<'_, T<X>>| -> Result<i64> {
            let s = &mut caller.data_mut().gen;
            s.stash = match s.next_atom()? {
                Atom::Str(std::borrow::Cow::Borrowed(t)) => t.as_bytes().into(),
                Atom::Str(std::borrow::Cow::Owned(t)) => t.into_bytes().into(),
                Atom::Int(_) => return Err(Error::msg("reflected value: expected a Str atom")),
            };
            Ok(s.stash.len() as i64)
        },
    )?;
    Ok(())
}

/// The guest's memory and its store data, held at once.
#[cfg(feature = "host")]
fn guest_mem<'a, X>(
    caller: &'a mut wasmtime::Caller<'_, wasi::Guest<X>>,
) -> wasmtime::Result<(&'a mut [u8], &'a mut wasi::Guest<X>)> {
    let Some(mem) = caller.data().wasi.mem else {
        return Err(wasmtime::Error::msg("generator has no memory"));
    };
    Ok(mem.data_and_store_mut(caller))
}

/// A guest String: the block of an `Array<UInt8>`, its `len` then the bytes 16
/// bytes in. Vyrn strings are UTF-8, so this is a copy, not a parse.
#[cfg(feature = "host")]
fn guest_string(data: &[u8], at: impl wasi::Address) -> wasmtime::Result<String> {
    let at = at.at();
    let bytes = (data.get(at..at + 8))
        .and_then(|n| usize::try_from(u64::from_le_bytes(n.try_into().ok()?)).ok())
        .and_then(|n| data.get(at + 16..at + 16 + n))
        .ok_or_else(|| wasmtime::Error::msg("bad string pointer"))?;
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// The key of a compiled artifact: the generator's whole module closure, not
/// the function or the arguments (both arrive as argv), so one artifact serves
/// every generator in the module for every call.
///
/// With a fingerprint (content hashes of the closure's sources, which the
/// loader computes anyway) the key is cheap and may persist to disk, under the
/// build's own directory ([`artifact_dir`]), which names the compiler. Without
/// one (a generated module in the closure) the key hashes the program's
/// `Debug` and stays in memory: a cheap key that missed an edit would run a
/// stale artifact.
#[cfg(feature = "host")]
fn artifact_key(program: &Program, fingerprint: Option<&str>) -> String {
    use std::fmt::Write as _;

    // The `gen1` tag keeps artifacts of other key schemes out of this namespace.
    if let Some(fp) = fingerprint {
        return vyrn_frontend::hash::sha256_hex(format!("gen1\u{0}{fp}").as_bytes());
    }

    struct Sink(u64);
    impl std::fmt::Write for Sink {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for b in s.as_bytes() {
                self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
            }
            Ok(())
        }
    }

    let mut sink = Sink(0xcbf2_9ce4_8422_2325);
    let _ = write!(sink, "gen1\u{0}{program:?}");
    format!("{:016x}", sink.0)
}

/// Where compiled artifacts persist: inside this build's part of the
/// generation cache, so pruning or clearing it clears them.
#[cfg(feature = "host")]
fn artifact_dir() -> PathBuf {
    vyrn_frontend::manifest::gen_build_dir().join("wasm")
}

/// Reads a stored artifact back, skipping Cranelift on a cold start.
///
/// `Module::deserialize` maps in native code and trusts its input, so a file is
/// deserialized only when its tag verifies under the per-user secret of
/// `vyrn_frontend::loader::gen_cache_tag`: any process running as the user can
/// write to the cache directory. Every failure is a cache miss.
#[cfg(feature = "host")]
fn load_artifact(dir: &std::path::Path, key: &str) -> Option<wasmtime::Module> {
    let bytes = std::fs::read(dir.join(key)).ok()?;
    let (tag, module) = bytes.split_at_checked(ARTIFACT_TAG_LEN)?;
    if vyrn_frontend::loader::gen_cache_tag(key, module).as_bytes() != tag {
        return None;
    }
    // SAFETY: the tag proves this user's compiler serialized these bytes, and
    // wasmtime's header refuses a foreign build.
    unsafe { wasmtime::Module::deserialize(wasm_engine(), module) }.ok()
}

/// The authentication tag prefixed to every stored artifact: a sha256 in hex.
#[cfg(feature = "host")]
const ARTIFACT_TAG_LEN: usize = 64;

/// Stores an artifact for the next session. Best-effort: a failure costs a
/// recompile.
#[cfg(feature = "host")]
fn store_artifact(dir: &std::path::Path, key: &str, module: &wasmtime::Module) {
    let Ok(bytes) = module.serialize() else {
        return;
    };
    let mut tagged = vyrn_frontend::loader::gen_cache_tag(key, &bytes).into_bytes();
    debug_assert_eq!(tagged.len(), ARTIFACT_TAG_LEN);
    tagged.extend_from_slice(&bytes);
    let bytes = tagged;
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = vyrn_frontend::manifest::write_whole(&dir.join(key), &bytes);
}

/// The generator step budget converted into fuel.
///
/// A step is one statement, and wasmtime spends one fuel per wasm
/// instruction, so the mapping is biased loose: whatever runs within the step
/// budget runs within this one. Measured fuel per step over
/// every generator in the repo ranges from 74 (`std/i18n`) to 411 (`std/web/rpc`);
/// 1,000 per step plus a flat 1M leaves ~2.4x margin. One statement can copy
/// unbounded bytes, so this is a margin, not a proof. The default budget burns
/// out in about 0.7 s.
#[cfg(feature = "host")]
fn wasm_fuel(steps: u64) -> u64 {
    steps.saturating_mul(1_000).saturating_add(1_000_000)
}

/// The process's wasmtime engine, with fuel metering on.
#[cfg(feature = "host")]
fn wasm_engine() -> &'static wasmtime::Engine {
    static ENGINE: std::sync::OnceLock<wasmtime::Engine> = std::sync::OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut cfg = wasmtime::Config::new();
        // For a region with an `else` (`Fn_::core_attempt` in vyrn-codegen).
        cfg.wasm_exceptions(true);
        // Fuel, not epochs: an epoch is wall-clock, and the same generator must
        // pass or fail on every machine.
        cfg.consume_fuel(true);
        // A generator runs for milliseconds: the optimizer takes a quarter of the
        // compile and its runs measure the same.
        cfg.cranelift_opt_level(wasmtime::OptLevel::None);
        wasmtime::Engine::new(&cfg).unwrap_or_default()
    })
}

#[cfg(feature = "host")]
fn module_cache(
) -> &'static std::sync::Mutex<vyrn_frontend::hash::QuickMap<String, wasmtime::Module>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<vyrn_frontend::hash::QuickMap<String, wasmtime::Module>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Compiles once and runs, returning what the generator wrote.
/// Three tiers, cheapest first: this process's modules, artifacts on disk,
/// then emit plus Cranelift.
#[cfg(feature = "host")]
fn run_module(
    key: &str,
    persist: bool,
    argv: &[String],
    program: &Program,
    inputs: &GenInputs<'_>,
    reads: &mut Vec<GenRead>,
    build: impl FnOnce() -> Result<Vec<u8>, EngineError>,
) -> Result<Written, EngineError> {
    let cached = module_cache().lock().ok().and_then(|c| c.get(key).cloned());
    let module = match cached {
        Some(m) => m,
        None => {
            let t = std::time::Instant::now();
            let from_disk = persist
                .then(|| load_artifact(&artifact_dir(), key))
                .flatten();
            let m = match from_disk {
                Some(m) => {
                    trace("deserialize", t.elapsed());
                    m
                }
                // Only a checked program compiles.
                None if !inputs.checked => return Err(EngineError::Unsupported),
                None => {
                    // A compile the typed judgment refused fails here, so no
                    // cache holds a module for it (`direct::compile_gen_host`).
                    let bytes = build()?;
                    trace("emit", t.elapsed());
                    let t = std::time::Instant::now();
                    let m = wasmtime::Module::new(wasm_engine(), &bytes)
                        .map_err(|e| EngineError::Failed(format!("wasm: {e}")))?;
                    trace("cranelift", t.elapsed());
                    if persist {
                        store_artifact(&artifact_dir(), key, &m);
                    }
                    m
                }
            };
            if let Ok(mut c) = module_cache().lock() {
                c.insert(key.to_string(), m.clone());
            }
            m
        }
    };
    run_hosted(key, &module, argv, program, inputs, reads)
}

/// A program's type declarations by name, which reflection resolves against.
fn type_map(p: &Program) -> vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl> {
    (p.type_decls.iter())
        .map(|t| (t.name.clone(), t.clone()))
        .collect()
}

/// What every run of one artifact shares: the module linked for a generator,
/// and the declarations its reflection reads.
#[cfg(feature = "host")]
struct Prepared {
    pre: wasmtime::InstancePre<wasi::Guest<()>>,
    types: std::sync::Arc<vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>>,
    contracts: std::sync::Arc<Vec<vyrn_frontend::ast::ContractDecl>>,
}

/// Links the host of `std/parallel` for a generator, which has one worker: the module then runs every
/// job itself.
#[cfg(feature = "host")]
fn no_workers(linker: &mut wasmtime::Linker<wasi::Guest<()>>) -> wasmtime::Result<()> {
    let [workers, ..] = vyrn_codegen::direct::PAR_HOST;
    linker.func_wrap(vyrn_codegen::direct::PAR_IMPORTS, workers, || 1i32)?;
    Ok(())
}

/// The [`Prepared`] of the artifact `key`, made once per process. The key names
/// the program, so `program` only fills a miss.
#[cfg(feature = "host")]
fn prepared(
    key: &str,
    module: &wasmtime::Module,
    program: &Program,
) -> Result<std::sync::Arc<Prepared>, EngineError> {
    type Cache = std::sync::Mutex<vyrn_frontend::hash::QuickMap<String, std::sync::Arc<Prepared>>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().ok().and_then(|c| c.get(key).cloned()) {
        return Ok(p);
    }
    let policy = wasi::Policy::generator(0);
    let p = std::sync::Arc::new(Prepared {
        pre: wasi::linked(module, &policy, no_workers).map_err(EngineError::Failed)?,
        types: std::sync::Arc::new(type_map(program)),
        contracts: std::sync::Arc::new(program.contracts.clone()),
    });
    if let Ok(mut c) = cache.lock() {
        c.insert(key.to_string(), p.clone());
    }
    Ok(p)
}

/// A job for a guest thread.
#[cfg(feature = "host")]
type Job = Box<dyn FnOnce() + Send>;

#[cfg(feature = "host")]
thread_local! {
    /// This thread's idle guest thread, reused across runs: spawning one with
    /// its 16 MB stack costs as much as a small generator's run. A run takes it
    /// out, so a generator nested in another's capability request gets a thread
    /// of its own.
    static GUEST: std::cell::RefCell<Option<mpsc::Sender<Job>>> =
        const { std::cell::RefCell::new(None) };
}

/// A guest thread that runs each job it receives until its sender is dropped.
#[cfg(feature = "host")]
fn guest_thread() -> Result<mpsc::Sender<Job>, EngineError> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        // Compiled code runs on this stack; a deeply recursive generator would
        // overflow the default before wasmtime's own stack limit.
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                job();
            }
        })
        .map_err(|e| EngineError::Failed(e.to_string()))?;
    Ok(tx)
}

/// Runs the guest on its own thread and serves its capability requests from
/// this one, where the resolver lives. The loop ends when the guest's store,
/// and with it its `Sender`, is dropped.
#[cfg(feature = "host")]
fn run_hosted(
    key: &str,
    module: &wasmtime::Module,
    argv: &[String],
    program: &Program,
    inputs: &GenInputs<'_>,
    reads: &mut Vec<GenRead>,
) -> Result<Written, EngineError> {
    let fuel = wasm_fuel(inputs.fuel);
    let (req_tx, req_rx) = mpsc::channel::<(String, i32)>();
    let (resp_tx, resp_rx) = mpsc::channel::<Result<Served, String>>();
    let (done_tx, done_rx) = mpsc::channel::<Result<Written, EngineError>>();

    let prepared = prepared(key, module, program)?;
    let argv: Vec<String> = argv.to_vec();
    // Cloned because the store's data must be `'static`.
    let reflected = inputs.reflected.clone();
    let job: Job = Box::new(move || {
        let caps = Caps {
            req: req_tx,
            resp: resp_rx,
        };
        let _ = done_tx.send(run_wasm(&prepared, &argv, reflected, fuel, caps));
    });
    let mut worker = match GUEST.with(|g| g.borrow_mut().take()) {
        Some(w) => w,
        None => guest_thread()?,
    };
    // A thread a panic ended refuses the job, which comes back for a new one.
    if let Err(mpsc::SendError(job)) = worker.send(job) {
        worker = guest_thread()?;
        let _ = worker.send(job);
    }

    // The loop ends when the run drops its store, and with it the sender.
    while let Ok((path, mode)) = req_rx.recv() {
        if resp_tx.send(serve(inputs, reads, &path, mode)).is_err() {
            break;
        }
    }
    match done_rx.recv() {
        Ok(r) => {
            GUEST.with(|g| *g.borrow_mut() = Some(worker));
            r
        }
        Err(_) => Err(EngineError::Failed("generator panicked".into())),
    }
}

/// Instantiates the module under [`wasi::Policy::generator`] and returns what
/// the generator wrote, which its wrapper handed to the `result` import.
///
/// Embedded rather than spawned: the `wasmtime` CLI's launch measured ~106 ms.
#[cfg(feature = "host")]
fn run_wasm(
    prepared: &Prepared,
    argv: &[String],
    reflected: Vec<Expr>,
    fuel: u64,
    caps: Caps,
) -> Result<Written, EngineError> {
    let gen = GenState {
        caps: Some(caps),
        types: prepared.types.clone(),
        contracts: prepared.contracts.clone(),
        reflected,
        ..GenState::default()
    };
    // argv[0] is the program name, which `args()` skips.
    let argv: Vec<String> = std::iter::once("gen".to_string())
        .chain(argv.iter().cloned())
        .collect();
    let policy = wasi::Policy::generator(fuel);
    let (mut store, inst) =
        wasi::start(&prepared.pre, &policy, &argv, gen, (), |_| ()).map_err(EngineError::Failed)?;
    let result = match inst.get_typed_func::<(), ()>(&mut store, "_start") {
        Ok(start) => start.call(&mut store, ()),
        Err(e) => return Err(EngineError::Failed(format!("_start: {e}"))),
    };
    if std::env::var("VYRN_GENWASM_TRACE").is_ok() {
        // The fuel a real generator spends, which sizes `wasm_fuel`.
        let spent = fuel - store.get_fuel().unwrap_or(0);
        eprintln!("genwasm fuel: {spent}");
    }
    let mut guest = store.into_data();
    match wasi::exit_code(result) {
        Ok(0) => {}
        // The guest failed on its own terms. The prefix comes off because
        // generation takes the bare message and the loader adds context.
        Ok(code) => {
            let err = String::from_utf8_lossy(guest.wasi.stderr.as_deref().unwrap_or_default());
            return Err(EngineError::Failed(
                match vyrn_frontend::trap::split(&err).1 {
                    Some(msg) => msg.to_string(),
                    None => format!("generator exited with {code}"),
                },
            ));
        }
        // Out of fuel is reworded as the step-budget message.
        Err(e) if e.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel) => {
            return Err(EngineError::Failed(
                "generator exceeded its step budget".into(),
            ))
        }
        // The message comes from the payload, not `e`: wasmtime wraps a host
        // error in a guest backtrace.
        Err(e) => {
            return Err(EngineError::Failed(match e.downcast_ref::<Denied>() {
                Some(Denied(msg)) => msg.clone(),
                None => format!("generator trapped: {e}"),
            }))
        }
    }
    // The last reflected value has no following `reflect` to check it.
    guest
        .gen
        .drained()
        .map_err(|e| EngineError::Failed(e.to_string()))?;
    // Compile-time prints go to the compiler's stdout, never into the source:
    // the result came through the `result` import.
    let prints = guest.wasi.stdout.unwrap_or_default();
    let written = guest.gen.code.written().map_err(EngineError::Failed)?;
    if !prints.is_empty() {
        use std::io::Write;
        let mut out = std::io::stdout();
        let _ = out.write_all(&prints);
        let _ = out.flush();
    }
    Ok(written)
}

#[cfg(test)]
#[cfg(feature = "host")]
mod tests {
    use super::*;

    #[test]
    fn a_long_concatenation_chain_drops_without_recursing() {
        let mut arena = Arena::default();
        let leaf = arena.leaf(Span::data("x".into()));
        let mut acc = leaf;
        for _ in 0..1_000_000 {
            let cat = Rope::Cat(
                arena.rope(acc).unwrap().clone(),
                arena.rope(leaf).unwrap().clone(),
            );
            acc = arena.intern(Arc::new(cat));
        }
        arena.result = arena.rope(acc).ok().cloned();
        drop(arena);
    }

    /// `load_artifact` maps its bytes in as native code, so this is its
    /// `unsafe` block's soundness argument.
    #[test]
    fn an_artifact_this_compiler_did_not_write_is_never_deserialized() {
        let tmp = std::env::temp_dir().join(format!("vyrn-artifact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let module = wasmtime::Module::new(wasm_engine(), [0, b'a', b's', b'm', 1, 0, 0, 0])
            .expect("an empty module compiles");
        let key = "artifacttest";
        store_artifact(&tmp, key, &module);
        let path = tmp.join(key);
        assert!(path.is_file(), "the control: it was stored");
        assert!(
            load_artifact(&tmp, key).is_some(),
            "the control: it reads back"
        );
        let stored = std::fs::read(&path).unwrap();

        // The module altered under an otherwise honest tag.
        let mut swapped = stored.clone();
        let last = swapped.len() - 1;
        swapped[last] ^= 0xff;
        std::fs::write(&path, &swapped).unwrap();
        assert!(
            load_artifact(&tmp, key).is_none(),
            "the tag covers the module"
        );

        // The same artifact filed under another key.
        std::fs::write(tmp.join("otherkey"), &stored).unwrap();
        assert!(
            load_artifact(&tmp, "otherkey").is_none(),
            "the tag covers the key"
        );

        // An untagged file.
        std::fs::write(&path, &stored[ARTIFACT_TAG_LEN..]).unwrap();
        assert!(
            load_artifact(&tmp, key).is_none(),
            "untagged is not trusted"
        );

        std::fs::write(&path, b"short").unwrap();
        assert!(load_artifact(&tmp, key).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
