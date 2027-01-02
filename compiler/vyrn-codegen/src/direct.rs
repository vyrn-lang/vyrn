//! Lowers Vyrn straight to wasm, with no LLVM in between.
//!
//! A construct with no lowering is [`unsupported`]: a named construct and a source line, never a
//! fallback to another backend, so the blocker list reports this backend alone.
//!
//! Four constraints shape the emitter:
//!
//! - Bodies are walked from the named core (`vyrn_lower::core`); a body the core did not state
//!   is refused. Structured control flow maps `if`/`while` onto
//!   `if`/`block`+`loop`, and `break`/`continue` onto `br <depth>`. Every construct that opens a
//!   wasm block pushes one onto [`Fn_::depth`], because a `return` is a `br` past all of them.
//! - A body never emits `return`: it would skip the shadow-stack epilogue `wasm::Module::add`
//!   emits and leak the frame. A body is wrapped in one `block`, and `return` is a `br` to it.
//! - Scalars live in wasm locals, aggregates in frame slots, and a [`Flat`] one the rows only
//!   build, match, read a field of, store and return in wasm locals ([`Fn_::core_flats`]). On
//!   the operand stack an aggregate is the `i32` address of a slot: a parameter is an address
//!   the callee copies out of, a return is a hidden leading address the callee writes through,
//!   a field access is an offset. A [`Flat`] result is the exception: it leaves as its parts
//!   ([`Ret::Words`]).
//! - An aggregate `if`-expression has no value to leave on the stack, so its slot is allocated
//!   before the branch and each arm copies into it.

mod turns;

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;
use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::Arg as TyArg;
use vyrn_frontend::ast::Bound;
use vyrn_frontend::ast::*;
use vyrn_frontend::core::check::{integer_rule, Check, Guard, Raises, Verdict};
/// The core's statements and values.
use vyrn_frontend::core::{
    Arg, Arm, Await, BorrowKind, Callee, Ctor, Lit, Memory, Name, NameInfo, NotOwned, Op, Rhs, St,
    Target, Test, Use, Val,
};
use vyrn_frontend::gen::GenError;
use vyrn_frontend::loader::{
    RtWord, RuntimeCalls, HEAP_FREE, HEAP_KEEPERS, HEAP_MALLOC, PLACES_ABANDON, PLACES_ALLOCATE,
    PLACES_ATTEMPT, PLACES_CLOSE, PLACES_PREFIX, PLACES_RELEASE, RUNTIME_CALLS, RUNTIME_CALLS_FOR,
    TASK_PREFIX,
};
use vyrn_frontend::own::DropKind;
/// Shared with `vyrn-lower` and the other engines, so exits compare without a translation.
use vyrn_frontend::types as ftypes;
use vyrn_frontend::types::INT32;
use vyrn_lower::core::{Extents, Spec};

use vyrn_frontend::prelude;
use vyrn_frontend::prelude::layouts::{array, bounded_array, map};
use vyrn_frontend::prelude::{host_op_import, Away, HOST_OPS};

use crate::debug;
use crate::session::{self, Left, Link};
use crate::vector::Vector;
use crate::wasm::{
    self, mem_arg, Address, BlockType, Catch, Compared, Frame, Imports, Instruction, MemArg,
    Module, ValType, MEMORY_COPY, SITE, SP, STATICS_LIMIT,
};
use vyrn_frontend::layout::{self, Layout, Shape, Width};

/// Refuses a construct this backend cannot lower, naming it and its line. One message shape for
/// every gap, because the ladder groups blockers by the text after the colon.
fn unsupported<T>(what: &str, line: usize) -> Result<T, String> {
    Err(gap(what, line))
}

/// The element and length of an `Array<T, N>` or `BoundedArray<T, N>`, as
/// [`Type::inline`] writes them.
fn inline(args: &[TyArg], line: usize) -> Result<(&Type, usize), String> {
    match args {
        [TyArg::Type(e), TyArg::Const(n)] => match n.size() {
            Some(n) => Ok((e, n)),
            None => internal("an intrinsic type whose length is no constant", line),
        },
        _ => internal("an intrinsic type without its element and length", line),
    }
}

fn gap(what: &str, line: usize) -> String {
    format!("direct backend: no lowering for {what} at line {line}")
}

/// Reports a state the checker and the core rule out, naming it and its line. Reaching one is a
/// defect in the compiler, not in the program, so the sentence asks the user to report it.
fn internal<T>(what: &str, line: usize) -> Result<T, String> {
    Err(defect(what, line))
}

fn defect(what: &str, line: usize) -> String {
    format!("internal error: the direct backend reached {what} at line {line}; please report it")
}

/// A size whose lowering does not fit the `u32` every offset, `malloc` argument and copy length
/// here uses.
fn too_big(what: &str, bytes: u64, line: usize) -> String {
    format!(
        "direct backend: {what} needs {bytes} bytes at line {line}, past the {} one value may \
         occupy; a fixed array this big belongs on the heap as `Array<T>`",
        vyrn_frontend::trap::LENGTH_LIMIT
    )
}

/// The function index of each [`crate::WASI_IMPORTS`] call, in the table's order.
///
/// All are declared before the first body, because imports share the function index space and
/// nothing knows which a program reaches until the bodies are walked. A pre-scan would be a
/// second traversal that must agree with lowering. [`wasm::Module::sweep`] drops the unused ones
/// afterwards, so a program pays only for what it calls.
#[derive(Clone, Copy, Default)]
struct Wasi([u32; crate::WASI_IMPORTS.len()]);

impl Wasi {
    fn declare(m: &mut Imports, w: Width) -> Wasi {
        let mut wasi = Wasi::default();
        for (at, (name, params, results)) in wasi.0.iter_mut().zip(crate::WASI_IMPORTS) {
            let (params, results) = (wasm_types(params, w), wasm_types(results, w));
            *at = m.import("wasi_snapshot_preview1", name, &params, &results);
        }
        wasi
    }

    /// Returns the index and signature of the call `name` spells, in the table's snake_case or
    /// in `std/runtime/memory`'s lowerCamelCase.
    fn find(&self, name: &str) -> Option<(u32, &'static [RtWord], &'static [RtWord])> {
        let snake = crate::wasi_snake(name);
        let at = crate::WASI_IMPORTS.iter().position(|(n, ..)| *n == snake)?;
        let (_, params, results) = crate::WASI_IMPORTS[at];
        Some((self.0[at], params, results))
    }

    /// The index of a call the emitter makes by name. A name that leaves the table panics on
    /// every compile.
    fn at(&self, name: &str) -> u32 {
        self.find(name).expect("a `WASI_IMPORTS` name").0
    }
}

/// The `vyrn_gen` imports a generator module makes.
///
/// A generator runs inside the compiler's own wasmtime, not a WASI host. What it reaches for
/// stays in the host: the loader's resolver (which serves unsaved editor buffers), the piece
/// arena, the lexer, the linker. The guest holds handles and pulls atoms.
///
/// Declared from [`crate::CODE_IMPORTS`], so no signature on this boundary is written twice.
/// `fetch` copies a stash into a buffer the guest allocated, because the host must not allocate
/// inside guest memory.
#[derive(Clone, Copy)]
struct Gen {
    read: u32,
    fetch: u32,
    text: u32,
    data: u32,
    splice: u32,
    name: u32,
    diag: u32,
    code_at: u32,
    syntax_parser: u32,
    syntax_reporter: u32,
    at: u32,
    concat: u32,
    render: u32,
    reflect: u32,
    next_int: u32,
    next_str: u32,
    result: u32,
}

fn gen_imports(m: &mut Imports, w: Width) -> Gen {
    let mut at: QuickMap<&str, u32> = QuickMap::default();
    for (name, params, results) in crate::CODE_IMPORTS {
        let (params, results) = (wasm_types(params, w), wasm_types(results, w));
        at.insert(name, m.import("vyrn_gen", name, &params, &results));
    }
    // Every field named, so a name that stops being in the list is a panic here
    // rather than an import nothing satisfies.
    let g = |n: &str| at[n];
    Gen {
        read: g("read"),
        fetch: g("fetch"),
        text: g("text"),
        data: g("data"),
        name: g("name"),
        diag: g("diag"),
        code_at: g("codeAt"),
        syntax_parser: g("syntaxParser"),
        syntax_reporter: g("syntaxReporter"),
        at: g("at"),
        splice: g("splice"),
        concat: g("concat"),
        render: g("render"),
        reflect: g("reflect"),
        next_int: g("nextInt"),
        next_str: g("nextStr"),
        result: g("result"),
    }
}

/// An `extern fn`: a host import from the `vyrn` namespace, or a std extern
/// that declares its effects, which the emitted runtime serves.
#[derive(Clone)]
struct Ext {
    /// The import's function index.
    index: u32,
    params: Vec<Type>,
    ret: Type,
}

/// The wasm signature one `extern fn` crosses as, read off [`crate::extern_abi`] so the ABI is
/// stated once.
///
/// A `String` or an `Array<UInt8>` crosses as a `(ptr, len)` pair. An export's such parameter is one pointer
/// instead, because the JS caller can allocate inside the module (`web/README.md`).
fn extern_abi_sig(f: &Function, types: &dyn ftypes::Decls) -> (Vec<ValType>, Vec<ValType>) {
    let mut params = Vec::new();
    for p in &f.params {
        if p.ty.is_bytes() || f.foreign.is_some() && p.ty.array_of().is_some() {
            params.push(Width::of(types).val());
            params.push(ValType::I64);
        } else if p.ty.as_inline().is_some() {
            // Its address: `foreign::expand` makes one of a value behind a pointer.
            params.push(Width::of(types).val());
        } else {
            params.extend(crate::extern_abi(&p.ty, types));
        }
    }
    (
        params,
        crate::extern_abi(&f.ret, types).into_iter().collect(),
    )
}

/// Compiles a whole program to a self-contained `wasm32-wasi` module.
///
/// The module defines its own memory, heap and runtime, and imports only the WASI calls it makes
/// and the `extern`s it declares, so `vyrn build --target wasm` needs no clang and no sysroot.
///
/// # Errors
///
/// Refuses a program whose expansions are unshared
/// ([`vyrn_frontend::project::Expansions::shared`]): in it a projection or a `schemaOf` has no row
/// in the core. `world` is `program`'s: the load's ([`vyrn_lower::load_warned`]) or a new one
/// ([`vyrn_lower::analyze`]). Refuses a program the lowering's worklist stopped past the
/// instantiation limit ([`crate::check_instantiations`]) before it emits a body, because each
/// instance up to the limit can emit a body as large as its type. Refuses what `translate` does.
///
/// # Panics
///
/// `world` was judged under an armed judgment memo, which only the editor arms.
pub fn compile(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    translate: Translate<'_>,
) -> Result<Vec<u8>, String> {
    if !program.expansions.is_shared() {
        return Err("a compile needs the load's shared projection expansions".to_string());
    }
    crate::check_instantiations(program, &world)?;
    let made = compile_inner(program, world, For::Build, translate);
    Ok(made.map_err(|e| program.spellings.unlinked(e))?.0)
}

/// [`compile`], for the engine in this process, which runs a chain of tests faster than a jump
/// through a table.
///
/// # Errors
///
/// As [`compile`].
///
/// # Panics
///
/// As [`compile`].
pub fn compile_to_run(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    translate: Translate<'_>,
) -> Result<Vec<u8>, String> {
    if !program.expansions.is_shared() {
        return Err("a compile needs the load's shared projection expansions".to_string());
    }
    crate::check_instantiations(program, &world)?;
    let made = compile_inner(program, world, For::Run, translate);
    Ok(made.map_err(|e| program.spellings.unlinked(e))?.0)
}

/// [`compile`], with what a debugger reads beside the module.
///
/// # Panics
///
/// As [`compile`].
pub fn compile_debug(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    translate: Translate<'_>,
) -> Result<(Vec<u8>, debug::Info), String> {
    if !program.expansions.is_shared() {
        return Err("a compile needs the load's shared projection expansions".to_string());
    }
    crate::check_instantiations(program, &world)?;
    world.keep_loops();
    compile_inner(program, world, For::Debug, translate).map_err(|e| program.spellings.unlinked(e))
}

/// Compiles `program` as an entry of a session: a module that runs in the session's memory
/// ([`crate::session`]).
///
/// # Panics
///
/// As [`compile`].
pub fn compile_entry(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    link: &Link,
    translate: Translate<'_>,
) -> Result<(Vec<u8>, Left), String> {
    crate::check_instantiations(program, &world)?;
    let made = compile_linked(program, world, For::Run, Some(link), translate);
    let (bytes, _, left) = made.map_err(|e| program.spellings.unlinked(e))?;
    Ok((bytes, left))
}

/// Returns the module [`compile`] emits, as WAT (`vyrn emit-wat`), so a test can pin its shape.
/// Printing stays off `compile`, because `vyrn build` writes bytes only.
pub fn wat(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    translate: Translate<'_>,
) -> Result<String, String> {
    let bytes = compile(program, world, translate)?;
    wasmprinter::print_bytes(&bytes).map_err(|e| e.to_string())
}

/// Returns the functions with no run-time lowering because they reach a generator.
///
/// A `gen fn` runs at generation time, so neither it nor any function that calls one,
/// transitively, has a run-time lowering. [`compile`] skips them, because failing the build over
/// a function nothing calls is the wrong answer. A call to a skipped name refuses at its site.
///
/// Public because the driver asks whether a `test` body must compile as generation, and the
/// answer must be this one, not a second walk. `world` is [`compile`]'s: its call relation holds
/// no edge for a call through a binding, so such a call reaches no generator.
pub fn gen_reach(
    program: &Program,
    world: &vyrn_lower::World,
) -> vyrn_frontend::hash::QuickSet<String> {
    let id = |f: &vyrn_frontend::ast::Function| world.fn_id(&f.name);
    let gens = program.functions.iter().filter(|f| f.is_gen);
    let reach = world.callers_closure(gens.filter_map(|f| id(f)));
    (program.functions.iter())
        .filter(|f| id(f).is_some_and(|i| reach[i.index()]))
        .map(|f| f.name.to_string())
        .collect()
}

/// Compiles `program`, a generator host (`vyrn_genwasm::prepare` sets [`Host::gen`]), with the
/// `vyrn_gen` imports and the lowerings that need them (`listDir`, and `Code` as an opaque `i64`
/// handle).
///
/// Takes a program of either table: a compile's generator program carries a shared one, the
/// LSP's is unshared on purpose, and the generation engine declines a refusal to the interpreter.
///
/// # Errors
///
/// [`GenError::Refused`] when a judgment refused the program, whether or not it would
/// run, so no engine caches a module for it; [`GenError::Failed`] when a body has no lowering.
pub fn compile_gen_host(program: &Program) -> Result<Vec<u8>, GenError> {
    let world = vyrn_lower::analyze(program);
    let refused = world.stopping();
    match refused.is_empty() {
        true => (compile_inner(program, world, For::Run, &no_translator))
            .map(|made| made.0)
            .map_err(GenError::Failed),
        false => Err(GenError::Refused(refused)),
    }
}

/// What a module is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// A file, for a browser, another engine, or a native program.
    Build,
    /// The engine in this process.
    Run,
    /// The same engine, with what a debugger reads beside the module.
    Debug,
}

/// The module, and what a debugger reads of it, empty unless it is for one.
fn compile_inner(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    made_for: For,
    translate: Translate<'_>,
) -> Result<(Vec<u8>, debug::Info), String> {
    let (bytes, info, _) = compile_linked(program, world, made_for, None, translate)?;
    Ok((bytes, info))
}

/// [`compile_inner`], as an entry of a session if there is a `link`.
fn compile_linked(
    program: &Program,
    world: Arc<vyrn_lower::World>,
    made_for: For,
    link: Option<&Link>,
    translate: Translate<'_>,
) -> Result<(Vec<u8>, debug::Info, Left), String> {
    let _cg = vyrn_frontend::prof::phase("codegen");
    let debug = made_for == For::Debug;
    // Imports share the function index space with definitions and take its bottom, so the
    // module is made of them once the last is declared.
    let mut imports = Imports::default();
    let types = world.ownership.proto.types();
    let width = Width::of(types);
    let relay = link.map(|l| Relay {
        entry: l.entry,
        call: {
            let params = [width.val(), ValType::I32, ValType::I64, width.val()];
            imports.import(session::IMPORTS, "call", &params, &[])
        },
    });
    let wasi = Wasi::declare(&mut imports, width);
    let gen = program.host.gen.then(|| gen_imports(&mut imports, width));
    let check_fail = (matches!(vyrn_lower::check::mode(), vyrn_lower::check::Mode::Count(_))
        && gen.is_none())
    .then(|| imports.import("vyrn_check", "fail", &[ValType::I32], &[]));
    // Every `extern fn` is one import from the `vyrn` namespace, which `web/wasi-min.js` fills
    // from the page's hooks. This is not a pre-scan: an `extern fn` is its import, one for one,
    // and `Module::sweep` drops the ones a program never calls.
    let mut externs: QuickMap<String, Ext> = QuickMap::default();
    let callbacks = crate::foreign::callbacks(program);
    for f in program.functions.iter().filter(|f| f.is_extern) {
        let (params, results) = extern_abi_sig(f, types);
        let from = match f.foreign {
            Some(_) => crate::foreign::IMPORTS,
            None => "vyrn",
        };
        let index = imports.import(from, &f.name, &params, &results);
        if let Some(c) = &f.foreign {
            imports.describe(
                index,
                crate::foreign::SECTION,
                crate::foreign::row(f, c, &callbacks),
            );
        }
        externs.insert(
            f.name.to_string(),
            Ext {
                index,
                params: f.params.iter().map(|p| p.ty.clone()).collect(),
                ret: f.ret.clone(),
            },
        );
    }

    // A program that waits imports the host's wait; every other module is as it was.
    let waits = world.waits(program).then(|| {
        let mut wait = |name: &str, params: &[ValType], results: &[ValType]| {
            imports.import(WAIT_IMPORTS, name, params, results)
        };
        let (op, id) = ([width.val(), ValType::I64], [ValType::I64]);
        let sleep = wait("sleep", &id, &id);
        let ops = HOST_OPS.map(|name| wait(&host_op_import(name), &op, &id));
        let cancel = wait("cancel", &id, &[]);
        let done = wait("done", &[ValType::I64, ValType::I32, ValType::I64], &[]);
        move |resume| Waits {
            sleep,
            ops,
            cancel,
            done,
            resume,
        }
    });

    // The host functions a linked module declares, one import each; `Module::sweep` drops the
    // ones the program never calls.
    let host = (program.intrinsics().iter())
        .filter_map(|f| {
            let (from, name) = (PAR_HOST.iter().map(|n| (PAR_IMPORTS, *n)))
                .find(|(_, n)| *n == f.name.as_str())?;
            let (params, results) = extern_abi_sig(f, types);
            Some((name, imports.import(from, name, &params, &results)))
        })
        .collect();

    // A program that starts one of the host's operations gets each reply as bytes the host
    // writes into it. One that serves runs on after a trap in a task, so its host restores
    // what the trapped call left behind.
    let reaches = |e: vyrn_frontend::effects::Effect| {
        (program.functions.iter())
            .filter_map(|f| world.state_use(world.fn_id(&f.name)?))
            .any(|u| u.effects.has(e))
    };
    let serves = reaches(vyrn_frontend::effects::Effect::Socket);
    let replied = serves
        || reaches(vyrn_frontend::effects::Effect::Net)
        || reaches(vyrn_frontend::effects::Effect::Process)
        || waits.is_some() && reaches(vyrn_frontend::effects::Effect::Device);

    let module = match link {
        Some(l) => Module::in_memory((session::IMPORTS, "memory"), l.base, imports, width),
        None => Module::new(imports, width),
    };
    let mut m = Made {
        module,
        translate,
        translated: QuickMap::default(),
    };
    // The root dispatcher of a program that waits; its body waits for every other.
    let waits = waits.map(|w| w(m.reserve_func(&[ValType::I32, width.val()], &[width.val()])));

    // The oracle's counter function is reserved with the other functions; its body waits for
    // the table's address.
    let oracle = check_fail.map(|fail| Oracle {
        fail,
        hit: m.reserve_func(&[ValType::I32], &[]),
    });

    // The runtime functions written in Vyrn are reserved before the hand-emitted runtime, which
    // calls them.
    let mut vyrn_rt = VyrnRt::reserve(&mut m);
    let rt = runtime(&mut m, &wasi, &vyrn_rt);

    // `base` takes `world`; its type declarations are borrowed through this second handle.
    let analysis = Arc::clone(&world);
    // Three kinds of function define nothing and are skipped: lowering an unspecializable shell
    // would fail the build over a function nothing calls. The fourth kind is [`gen_reach`]'s.
    let gen_reach = gen_reach(program, &world);
    let mut generics: QuickMap<vyrn_frontend::ast::Name, &Function> = QuickMap::default();
    let mut higher_order: QuickMap<vyrn_frontend::ast::Name, &Function> = QuickMap::default();
    let mut user: Vec<&Function> = Vec::new();
    let mut skipped = vyrn_frontend::hash::QuickSet::default();
    // An intrinsic with no row in [`vyrn_frontend::prelude::intrinsic_ops`] is its
    // instructions, never a call: [`mem_ins`] lowers each, by the name its declaration spells.
    let mem = (program.intrinsics().iter())
        .filter(|f| vyrn_frontend::prelude::intrinsic_op(&f.name).is_none())
        .map(|f| {
            let prim = f.name.strip_prefix(vyrn_frontend::loader::MEM_PREFIX);
            (f.name.as_str(), (prim.unwrap_or(&f.name), f))
        })
        .collect();
    for f in &program.functions {
        // An `extern` is an import (declared above); a `gen fn` runs
        // only in the compiler's own interpreter and may use builtins with no
        // lowering at all; no entry reaches a function the World says no run calls;
        // only the logic reads a logic function.
        if f.is_extern || f.is_gen || !world.runs(&f.name) || program.is_logic(f) {
            continue;
        }
        // An entry point (`main`, an export, a lifted test or serve door) is never dropped.
        // Lowering it refuses at the call into the closure, naming that call.
        let entry = f.name == "main" || f.exported || f.is_export_extern;
        if gen_reach.contains(f.name.as_str()) && !entry {
            skipped.insert(f.name.to_string());
            continue;
        }
        // A function with a `fn`-typed parameter exists only as specializations; the
        // shell has no first-order definition.
        if f.params.iter().any(|p| matches!(p.ty, Type::Fn(..))) {
            higher_order.insert(f.name.clone(), f);
            continue;
        }
        if !f.type_params.is_empty() {
            generics.insert(f.name.clone(), f);
            continue;
        }
        user.push(f);
    }

    // The leak instrument; a generator host never carries it.
    let audit = vyrn_frontend::loader::audit_build(program.host.gen);
    let profile = vyrn_frontend::loader::profile_build(program.host.gen);
    let mut base = Base {
        program,
        types: analysis.ownership.proto.types(),
        width,
        oracle,
        sigs: QuickMap::default(),
        turns_run: None,
        devices: Default::default(),
        device_state: Default::default(),
        device_code: !program.host.gen && !program.host.no_device,
        rt,
        gen,
        generics,
        higher_order,
        skipped,
        mem,
        host,
        fnval_copy: 0,
        fnval_move: 0,
        fnval_free: 0,
        globals: QuickMap::default(),
        aliasing: vyrn_frontend::hash::QuickSet::default(),
        externs,
        world,
        erased: Default::default(),
        audit,
        profile,
        named: debug || vyrn_frontend::loader::named_build() || program.host.cover,
        compares: program.host.compares,
        debug,
        entry: link.map_or(0, |l| l.entry),
        waits,
        seed: Caches::default(),
    };
    if profile {
        m.profile();
        m.count_paths();
    }
    if program.host.cover {
        m.count_lines();
    }
    if program.host.compares {
        m.keep_compared();
    }
    if program.host.test {
        m.tell_statics_end();
    }
    if made_for == For::Build {
        m.write_tables();
    }

    // The first `body_of` of a function decides its checks, about a fifth of this compile. The
    // answer is memoized and the same on any thread, so the signatures below find it ready.
    let ck = vyrn_frontend::prof::phase("codegen: checks");
    base.world.decide(&user);
    drop(ck);
    base.erased = vyrn_lower::verdict::erased(program, &base.world);
    let cx = Cx::new(&base, Reg::default());
    let sg = vyrn_frontend::prof::phase("codegen: signatures");
    // Every function is indexed before any body exists, so a call can name a callee not yet
    // emitted (recursion, forward references). The encoder hands out the index and the body is
    // filled whenever it exists, so emission order does not decide numbering.
    let mut sigs = QuickMap::default();
    for f in user.iter() {
        let s = cx.signature(f, &f.name)?;
        let (wp, wr) = cx.wasm_sig(&s, f.line)?;
        let index = match vyrn_rt.take(&f.name, &wp, &wr, width, f.line)? {
            Some(reserved) => reserved,
            None => m.reserve_func(wp, wr),
        };
        sigs.insert(f.name.to_string(), Sig { index, ..s });
    }
    vyrn_rt.check()?;
    drop(sg);

    // Module state: each top-level `let` gets one fixed zeroed address, and every
    // access resolves to it through `Fn_::lookup`'s fallback. Reserved before any body, which may
    // read one, and after the signatures, because an unannotated initializer may be a call.
    let mut globals = QuickMap::default();
    for g in &program.globals {
        let ty = match &g.ty {
            Some(t) => t.clone(),
            None => match cx.world.ownership.record.node_types.get(&g.init.id()) {
                Some(t) => cx.sub(t).into_owned(),
                None => {
                    return internal(
                        "a module-state initializer the checker did not type",
                        g.line,
                    )
                }
            },
        };
        let l = cx.layout(&ty, g.line)?;
        if cx.repr(&ty, g.line)? == Repr::Unit {
            return unsupported("module state of Unit", g.line);
        }
        let held = link.and_then(|l| l.held.get(&g.name).copied());
        let at = held.unwrap_or_else(|| m.reserve(l.size, l.align));
        globals.insert(g.name.clone(), (Place::Static(at), ty));
    }
    let aliasing = (globals.iter())
        .filter(|(_, (_, ty))| {
            !cx.resolve(ty).is_string()
                && (vyrn_frontend::declared::owns_heap(&cx.sub(ty), &cx.types)
                    || !matches!(cx.repr(ty, 0), Ok(Repr::Scalar(_))))
        })
        .map(|(g, _)| g.clone())
        .collect();

    base.seed = cx.caches.into_inner();
    (base.sigs, base.globals, base.aliasing) = (sigs, globals, aliasing);
    // Every allocation and release a lowering writes goes where `std/allocators` sends it
    // ([`Fn_::placed_sig`]).
    if let [Some(new), Some(free)] = [PLACES_ALLOCATE, PLACES_RELEASE].map(|f| base.sigs.get(f)) {
        (base.rt.fns.malloc, base.rt.fns.free) = (new.index, free.index);
    }

    // The initializer's index, reserved like every other so nothing depends on
    // where in the sequence it lands.
    let has_globals = !program.globals.is_empty();
    let init_index = m.reserve_func(&[], &[]);
    // The teardown drops every module-state binding after `main`, so the
    // instrument reports the program's residue. Reserved only in an audited build, so an ordinary
    // module's indices do not move.
    let teardown_index =
        (base.audit && has_globals && link.is_none()).then(|| m.reserve_func(&[], &[]));
    // The derived `fn`-value copy and release, reserved like a dispatcher: their switch covers
    // every construction in the module, so their bodies wait for the last body, while a copy site
    // mid-walk must be able to call them.
    base.fnval_copy = m.reserve_func(&[ValType::I64, width.val()], &[width.val()]);
    base.fnval_move = m.reserve_func(&[ValType::I64, width.val()], &[width.val()]);
    base.fnval_free = m.reserve_func(&[ValType::I64, width.val()], &[]);
    base.turns_run = (base
        .sigs
        .contains_key(vyrn_frontend::loader::TURNS_CALLS[0]))
    .then(|| m.reserve_func([width.val(); 2], [width.val()]));
    let base = &base;

    // Each body is emitted against the registries as they are here, on any thread, then applied
    // in source order, so the module is the one a walk in source order makes ([`merge`]).
    let bd = vyrn_frontend::prof::phase("codegen: bodies");
    let observing = crate::observe::on();
    // The merging `Cx` keeps what every worker computed, for the drain.
    let mut cx = Cx::new(base, Reg::default());
    let emitted = vyrn_frontend::par::in_parallel_keep(
        &user,
        |f| f.block().stmts.len(),
        || Cx::new(base, Reg::default()),
        |w, f| crate::observe::following(observing, || emit(w, |log| lower_fn(log, f, w))),
        |w| cx.caches.get_mut().absorb(w.caches.into_inner()),
    );
    // A body no entry reaches is applied after every other, so the data its
    // literals reserve ends the pool, where the sweep cuts it off.
    let unentered = cx.world.unentered(program);
    let enters = |f: &&Function| {
        cx.world
            .fn_id(&f.name)
            .is_none_or(|i| !unentered.contains(&i))
    };
    let (entered, rest): (Vec<_>, Vec<_>) = user.iter().zip(emitted).partition(|(f, _)| enters(f));
    for (f, e) in entered.into_iter().chain(rest) {
        crate::observe::note_inst(&f.name, &[]);
        let frame = match merge(&mut m, &cx, e) {
            Some(frame) => frame,
            None => emit_here(&mut m, &cx, |log| lower_fn(log, f, &cx)),
        }?;
        fill_named(&mut m, cx.sigs[f.name.as_str()].index, frame, &f.name)?;
    }
    drop(bd);
    let dr = vyrn_frontend::prof::phase("codegen: drain");

    // The initializers, in declaration order, which the loader has made dependencies-first. One
    // function, called once from `_start`. Filled even with no module state, because a
    // reservation nobody fills is not a valid module.
    let init = emit_here(&mut m, &cx, |log| lower_globals_init(log, program, &cx))?;
    fill_named(&mut m, init_index, init, "module state")?;
    // Before the drain: a global of a declared generic release reaches only the teardown, and its
    // instance must be on a worklist the drain still reads (`vyrn-lower`'s `<teardown>` root).
    //
    // In a program that waits, a release may fork, as one that closes a socket does, and what it
    // forks runs before the report. So the bindings whose release runs a body go first, and
    // plain memory, the run queue's among it, after those tasks.
    let forks = |ty: &Type| cx.waits.is_some() && runs_release(&cx, ty);
    if let Some(ti) = teardown_index {
        let t = emit_here(&mut m, &cx, |log| {
            lower_globals_teardown(log, program, &cx, |ty| !forks(ty))
        })?;
        fill_named(&mut m, ti, t, "module state teardown")?;
    }
    let first_teardown = match teardown_index {
        Some(_) if (program.globals.iter()).any(|g| forks(&cx.globals[&g.name].1)) => {
            let ti = m.reserve_func(&[], &[]);
            let t = emit_here(&mut m, &cx, |log| {
                lower_globals_teardown(log, program, &cx, forks)
            })?;
            fill_named(&mut m, ti, t, "module state teardown")?;
            Some(ti)
        }
        _ => None,
    };

    // Drain the instances the bodies discovered, then the shapes, then the dispatchers, until
    // none is left. One body may discover more of any kind, so each turn rereads the lists.
    let mut derived = false;
    // The function values lent to libraries whose callers are written.
    let mut lent = 0;
    loop {
        let p = {
            let reg = cx.reg.borrow();
            reg.mono.insts.get(reg.mono.done).cloned()
        };
        if let Some(p) = p {
            // The shared instantiation cap: polymorphic recursion leaves an instance every turn.
            let args = p.subst.values().filter_map(Bound::ty);
            crate::check_inst_depth(&p.f.name, args, p.f.line, &cx.types)?;
            // A `Key::Lambda` has no program name to record. The other kinds are one callee at one
            // list of type arguments, which `vyrn-lower`'s worklist keys on.
            match &p.key {
                Key::Generic(n, args) | Key::Ho(n, args, _) => crate::observe::note_inst(n, args),
                Key::Lambda(..) | Key::Turns(_) => {}
            }
            cx.subst = p.subst.clone();
            let body = emit_here(&mut m, &cx, |log| {
                let body = match &p.key {
                    Key::Turns(k) => Some(turns::loop_body(&cx, *k)),
                    _ => None,
                };
                let body = body.as_ref().map(|o| &o.body);
                lower_body(log, &p.f, (&p.core_key, body), &p.sig, &cx, p.binds.clone())
            });
            cx.subst = QuickMap::default();
            cx.reg.borrow_mut().mono.done += 1;
            fill_named(&mut m, p.sig.index, body?, &p.f.name)?;
            continue;
        }
        // One root per call `fork` starts. Drained before the shapes: a root releases the
        // arguments its callee only reads, which queues a shape body.
        let fr = {
            let reg = cx.reg.borrow();
            let k = reg.forks.done;
            reg.forks.roots.get(k).cloned().map(|r| (k, r))
        };
        if let Some((k, r)) = fr {
            cx.subst = QuickMap::default();
            let body = emit_here(&mut m, &cx, |log| lower_fork_root(log, &cx, &r, k))?;
            fill_named(&mut m, r.index, body, "fork")?;
            cx.reg.borrow_mut().forks.done += 1;
            continue;
        }
        // The two functions beside each loop whose turns may go to workers.
        let t = {
            let reg = cx.reg.borrow();
            let k = reg.turns.jobs.len();
            reg.turns.loops.get(k).cloned().map(|t| (k, t))
        };
        if let Some((k, t)) = t {
            cx.subst = QuickMap::default();
            let body = emit_here(&mut m, &cx, |log| turns::lower_turns(log, &cx, &t, k))?;
            fill_named(&mut m, t.index, body, "share turns")?;
            let job = m.reserve_func([cx.width.val(); 2], [cx.width.val()]);
            let body = emit_here(&mut m, &cx, |log| turns::lower_job(log, &cx, &t, k))?;
            fill_named(&mut m, job, body, "run turns")?;
            let here = m.reserve_func(turns::here(cx.width), []);
            let body = emit_here(&mut m, &cx, |log| turns::lower_here(log, &cx, &t, k))?;
            fill_named(&mut m, here, body, "run turns here")?;
            let mut reg = cx.reg.borrow_mut();
            reg.turns.jobs.push(job);
            reg.turns.here.push(here);
            continue;
        }
        // One release or copy body per type. Drained after the instances and before the
        // dispatchers: a shape body reaches a declared `release`, which may be generic and queue
        // an instance. The substitution is empty because each shape's type was substituted where
        // it was asked for.
        let sh = {
            let reg = cx.reg.borrow();
            reg.shapes.todo.get(reg.shapes.done).cloned()
        };
        if let Some((index, (walk, ty, holes), line)) = sh {
            cx.subst = QuickMap::default();
            let body = emit_here(&mut m, &cx, |log| {
                lower_shape(log, &cx, walk, &ty, &holes, line)
            })?;
            fill_named(&mut m, index, body, format_args!("{} {ty}", walk.word()))?;
            cx.reg.borrow_mut().shapes.done += 1;
            continue;
        }
        // A dispatcher switches over every construction of its signature in the module, so its
        // body is complete only after the last body is walked. See [`Fn_::dispatcher`].
        let d = {
            let reg = cx.reg.borrow();
            reg.dispatch.sigs.get(reg.dispatch.done).cloned()
        };
        if let Some((sig_ty, dsig)) = d {
            let body = emit_here(&mut m, &cx, |log| {
                lower_dispatcher(log, &cx, &sig_ty, &dsig)
            })?;
            let (params, results) = cx.wasm_sig(&dsig, 0)?;
            let from = TagAt::Value {
                param: u32::from(dsig.ret.out().is_some()),
                offset: cx.layout(&sig_ty, 0)?.fields[0],
                waits: dsig.waits,
            };
            let name = format!("call {sig_ty}");
            fill_relayed(
                &mut m,
                relay.as_ref(),
                dsig.index,
                (&params, &results),
                from,
                body,
                &name,
            )?;
            cx.reg.borrow_mut().dispatch.done += 1;
            continue;
        }
        // A library calls one from inside its own call, where nothing can wait, so its caller is
        // no dispatcher.
        if let Some(ty) = callbacks.get(lent) {
            let sig_ty = crate::normalize_fn_sig(ty, &cx.types);
            if cx.reg.borrow().fnvals.iter().any(|v| v.sig == sig_ty) {
                let sig = top_level(&cx).caller(&sig_ty, false, 0)?;
                let (params, results) = cx.wasm_sig(&sig, 0)?;
                let index = m.reserve_func(params, results);
                let body = emit_here(&mut m, &cx, |log| lower_dispatcher(log, &cx, &sig_ty, &sig))?;
                fill_named(&mut m, index, body, format_args!("call back {sig_ty}"))?;
                m.export(&crate::foreign::callback_export(lent), index);
            }
            lent += 1;
            continue;
        }
        // The registry closes once every body is walked, so the two derived walks over it are
        // written here. They stay inside the loop because each releases or copies a capture type,
        // which queues a shape body.
        // An entry's module calls every function value it makes, because another entry's may
        // ask it to.
        if relay.is_some() && !derived {
            let made: Vec<Type> = (cx.reg.borrow().fnvals.iter())
                .map(|v| v.sig.clone())
                .collect();
            let before = cx.reg.borrow().dispatch.sigs.len();
            for sig in &made {
                // Asked for from no body: the empty one is dropped.
                emit_here(&mut m, &cx, |log| {
                    top_level(&cx).dispatcher(log, sig, 0)?;
                    Ok(Frame::new(cx.width, &[], &[], &[], 0))
                })?;
            }
            if cx.reg.borrow().dispatch.sigs.len() > before {
                continue;
            }
        }
        if derived {
            break;
        }
        derived = true;
        for (index, dup, name) in [
            (cx.fnval_copy, Dup::Fresh, "copy fn value"),
            (cx.fnval_move, Dup::Moved, "move fn value"),
        ] {
            let body = emit_here(&mut m, &cx, |log| lower_fnval_copy(log, &cx, dup))?;
            let sig: Signature = (&[ValType::I64, width.val()], &[width.val()]);
            fill_relayed(&mut m, relay.as_ref(), index, sig, TagAt::Param, body, name)?;
        }
        let fnfree = emit_here(&mut m, &cx, |log| lower_fnval_free(log, &cx))?;
        let sig: Signature = (&[ValType::I64, width.val()], &[]);
        let (index, name) = (cx.fnval_free, "release fn value");
        fill_relayed(
            &mut m,
            relay.as_ref(),
            index,
            sig,
            TagAt::Param,
            fnfree,
            name,
        )?;
    }
    if let Some(index) = cx.turns_run {
        let body = turns::lower_jobs(cx.width, &cx.reg.borrow().turns.jobs);
        fill_named(&mut m, index, body, "turns")?;
        let here = cx.reg.borrow().turns.here.clone();
        if let Some(halt) = cx.turns_host(1).filter(|_| !here.is_empty()) {
            let at = m.reserve_func(turns::here(cx.width), []);
            fill_named(&mut m, at, turns::lower_all(cx.width, &here), "turns here")?;
            m.export(TURNS_EXPORT, at);
            // A thread's trap says so before it touches the runtime's own bytes.
            let mut halts = Vec::new();
            let traps: [(u32, &[ValType]); 2] = [
                (cx.rt.trap, &[width.val()]),
                (cx.rt.trap_at, &[ValType::I32, ValType::I64, width.val()]),
            ];
            for (trap, takes) in traps {
                let stand_in = m.reserve_func(takes, []);
                let mut b = Frame::new(cx.width, takes, &[], &[], 0);
                b.ins(&Instruction::Call(halt)).ins(&Instruction::Drop);
                for i in 0..takes.len() as u32 {
                    b.ins(&Instruction::LocalGet(i));
                }
                b.ins(&Instruction::Call(trap));
                fill_named(&mut m, stand_in, b, "halt")?;
                halts.push((trap, stand_in));
            }
            m.share(halts, vec![cx.rt.region_sp]);
        }
    }
    drop(dr);
    let _fin = vyrn_frontend::prof::phase("codegen: finish");

    // `_start`, WASI's entry point. The exit code is `main & 255`, matching `vyrn run` and the
    // native binary, which give the OS one byte.
    let main = cx
        .sigs
        .get("main")
        .ok_or_else(|| "direct backend: program has no `main`".to_string())?;
    if main.ret != Ret::Scalar(ValType::I64) {
        return internal("a `main` that does not return Int64", 0);
    }
    let (main, main_waits) = (main.index, main.waits);
    // The leak instrument, in an audited build: the four wordings are interned here
    // and passed to `auditInit`. Nothing else reaches the two functions, so an unaudited build
    // sweeps them.
    let audit = if cx.audit {
        let words = [
            cx.rt.intern(&mut m, "free audit: "),
            cx.rt.intern(&mut m, " block(s), "),
            cx.rt.intern(&mut m, " bytes, never freed\n"),
            cx.rt.intern(&mut m, "free audit: double or foreign free\n"),
        ];
        Some((cx.rt.audit_init, cx.rt.audit_exit, words))
    } else {
        None
    };
    // The counter table: 16 bytes of totals, then a 32-byte row per site, site 0 first. Reserved
    // after every body, which is the first moment the sites are all known.
    let counted = cx.profile || cx.oracle.is_some();
    let sites = std::mem::take(&mut cx.reg.borrow_mut().sites.rows);
    let table = match counted {
        true => m.reserve(16 + 32 * (sites.len() as u32 + 1), 8),
        false => 0,
    };
    if let Some(o) = &cx.oracle {
        let mut b = Frame::new(cx.width, &[ValType::I32], &[], &[], 0);
        let row = b.addr_local();
        // Row `id`'s first counter, one more.
        b.ins(&Instruction::LocalGet(0))
            .addr_of_u32()
            .addr(32)
            .addr_mul()
            .offset(table + 16)
            .ins(&Instruction::LocalSet(row))
            .ins(&Instruction::LocalGet(row))
            .ins(&Instruction::LocalGet(row))
            .ins(&Instruction::I64Load(mem_arg(0, 3)))
            .ins(&Instruction::I64Const(1))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::I64Store(mem_arg(0, 3)));
        m.fill(o.hit, b)?;
    }
    // The run queue, in a program that waits: each task's root, `main` 0 and each waiting
    // export from 1, and `$mainDone(code, status)`, the end of a `main` that waits. A cancelled
    // `main` exits 1.
    let run_queue = |n: &str| cx.task(n, 0);
    let queue = match cx.waits {
        Some(w) => Some((w, run_queue("taskBegin")?, run_queue("taskSettle")?)),
        None => None,
    };
    let finish = match queue {
        Some(_) => Some(run_queue("taskFinish")?),
        None => None,
    };
    // The end of `main`, with its exit code on the stack. While a task runs, the exit waits
    // for `__vyrn_wake` to find that none does.
    let main_end = match queue {
        Some(_) => Some(run_queue("mainEnd")?),
        None => None,
    };
    let tests = program.host.test;
    // Whether the first teardown ran.
    let torn = first_teardown.map(|_| m.reserve(4, 4));
    // What follows `main`, with its exit code on the stack: `_start` runs it after a `main`
    // that does not wait, and `$mainDone` after one that does, wherever it finishes. `ran` is
    // the result of the function it ends, where that has one.
    let tail = |b: &mut Frame, ran: Option<u32>| {
        // Both trap paths write to fd 2 first, so need no flush.
        flush(b, cx.rt.write_all);
        if let (Some(at), Some(end), Some(ti)) = (torn, main_end, first_teardown.filter(|_| !tests))
        {
            // A normal build has no teardown, so nothing here is the program's own work.
            let (code, from) = (b.local(ValType::I64), b.here());
            b.ins(&Instruction::LocalSet(code))
                .addr(at)
                .ins(&Instruction::I32Load(word()))
                .ins(&Instruction::I32Eqz)
                .ins(&Instruction::If(BlockType::Empty))
                .addr(at)
                .ins(&Instruction::I32Const(1))
                .ins(&Instruction::I32Store(word()))
                .ins(&Instruction::Call(ti))
                .ins(&Instruction::LocalGet(code))
                .ins(&Instruction::Call(end))
                .ins(&Instruction::If(BlockType::Empty));
            if let Some(ran) = ran {
                b.ins(&Instruction::LocalGet(ran));
            }
            b.ins(&Instruction::Return)
                .ins(&Instruction::End)
                .ins(&Instruction::End)
                .ins(&Instruction::LocalGet(code));
            b.instrument_since(from);
        }
        // After the flush, so a leaking program's output precedes the report, and before the
        // exit, because the report replaces the exit code with 135. The tests of a test host
        // run after this, so its host asks for both once they have ([`crate::wasm::LEFT_EXPORT`]).
        if let Some(ti) = teardown_index.filter(|_| !tests) {
            let from = b.here();
            // The run queue is freed here too, and a host that gives up a wake asks it what
            // is left. `taskTrapped` reads this word first. Only a wake is given up: a host
            // that runs tests or answers requests goes on after an exit in `_start`.
            if main_waits || ran.is_some() {
                b.addr(STATICS_LIMIT + exiting(width))
                    .ins(&Instruction::I32Const(1))
                    .ins(&Instruction::I32Store8(byte()));
            }
            b.ins(&Instruction::Call(ti));
            b.instrument_since(from);
        }
        if let Some((_, exit, _)) = audit.filter(|_| !tests) {
            b.ins(&Instruction::Call(exit));
            b.instrument_since(b.here() - 1);
        }
        b.ins(&Instruction::I64Const(255))
            .ins(&Instruction::I64And)
            .ins(&Instruction::I32WrapI64)
            .ins(&Instruction::Call(wasi.at("proc_exit")));
    };
    let ended = |b: &mut Frame| {
        if let Some(end) = main_end {
            let code = b.local(ValType::I64);
            b.ins(&Instruction::I64Const(255))
                .ins(&Instruction::I64And)
                .ins(&Instruction::LocalTee(code))
                .ins(&Instruction::Call(end))
                .ins(&Instruction::If(BlockType::Empty))
                .ins(&Instruction::Return)
                .ins(&Instruction::End)
                .ins(&Instruction::LocalGet(code));
        }
        tail(b, None);
    };
    let main_done = (finish.filter(|_| main_waits)).map(|finish| {
        m.func(&[ValType::I64, width.val()], &[], &[], 0, |b| {
            b.ins(&Instruction::Call(finish))
                .ins(&Instruction::I64Const(1))
                .ins(&Instruction::LocalGet(0))
                .ins(&Instruction::LocalGet(1))
                .addr(1)
                .addr_eq()
                .ins(&Instruction::Select);
            ended(b);
        })
    });
    // The secret every hash of a key reads, in a program that hashes one: a `parallel` turn
    // may hash, and calls no host.
    let keyed: Vec<u32> = (vyrn_frontend::loader::hashers())
        .filter_map(|n| cx.sigs.get(n).map(|s| s.index))
        .chain([cx.rt.map_find])
        .collect();
    let draws = Some(cx.rt.draw_secret).filter(|&f| m.is_filled(f));
    if let Some(draw) = draws {
        m.only_with(draw, keyed);
    }
    let start = m.func(&[], &[], &[], 0, |b| {
        // First, so the instrument marks every block: `auditInit` allocates its own state and
        // then arms.
        if let Some((init, _, words)) = audit {
            let at = b.here();
            for w in words {
                b.addr(w);
            }
            b.addr(table);
            b.ins(&Instruction::Call(init));
            b.instrument_since(at);
        }
        if let Some(draw) = draws {
            b.ins(&Instruction::Call(draw));
        }
        if has_globals {
            b.ins(&Instruction::Call(init_index));
        }
        // A `main` that waits is the first task: `_start` returns while it waits, and the host
        // wakes it through `__vyrn_wake`.
        match (queue, main_done) {
            (Some((_, begin, settle)), Some(done)) => {
                let (was, code, st) =
                    (b.local(ValType::I64), b.local(ValType::I64), b.addr_local());
                b.ins(&Instruction::I32Const(0))
                    .ins(&Instruction::I64Const(0))
                    .ins(&Instruction::Call(begin))
                    .ins(&Instruction::LocalSet(was))
                    .addr(0)
                    .ins(&Instruction::Call(main))
                    .ins(&Instruction::LocalSet(st))
                    .ins(&Instruction::LocalSet(code))
                    .ins(&Instruction::LocalGet(was))
                    .ins(&Instruction::LocalGet(st))
                    .ins(&Instruction::Call(settle))
                    .ins(&Instruction::LocalGet(st))
                    .addr(2)
                    .addr_lt()
                    .ins(&Instruction::If(BlockType::Empty))
                    .ins(&Instruction::LocalGet(code))
                    .ins(&Instruction::LocalGet(st))
                    .ins(&Instruction::Call(done))
                    .ins(&Instruction::End);
            }
            _ => {
                b.ins(&Instruction::Call(main));
                ended(b);
            }
        }
    });
    m.export("_start", start);
    // A stack overflow is the engine's trap and unwinds past `trapAt`, and a library's failure is
    // the host's, so the host calls this after one: a trap of the module's own writes out what
    // `print` holds, as any check's does.
    let stop = m.func(&[width.val()], &[], &[], 0, |b| {
        b.ins(&Instruction::LocalGet(0))
            .addr(0)
            .addr_ne()
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(0))
            .ins(&Instruction::Call(cx.rt.trap))
            .ins(&Instruction::End);
        b.ins(&Instruction::I32Const(
            vyrn_frontend::trap::Rule::StackExhausted.index() as i32,
        ))
        .ins(&Instruction::I64Const(0))
        .addr(cx.rt.trap_table)
        .ins(&Instruction::Call(cx.rt.trap_at))
        .ins(&Instruction::Unreachable);
    });
    m.export(crate::wasm::STOP_EXPORT, stop);
    if let Some((_, exit, _)) = audit.filter(|_| tests) {
        let left = m.func(&[], &[], &[], 0, |b| {
            for ti in first_teardown.into_iter().chain(teardown_index) {
                b.ins(&Instruction::Call(ti));
            }
            b.ins(&Instruction::Call(exit));
        });
        m.export(crate::wasm::LEFT_EXPORT, left);
    }
    // An `export extern fn`, under its own name. An export is also a sweep root. One that waits
    // is exported as a step that starts its task, the root after `main`'s: it takes the host's id
    // for the task before the declared parameters and returns nothing, and its root's end hands
    // the result to `taskResult`, which `hostDone` delivers ([`abi_section`]).
    let mut roots: Vec<(u32, Option<u32>)> = Vec::new();
    if let (Some(_), Some(done)) = (queue, main_done) {
        roots.push((main, Some(done)));
    }
    for f in &user {
        let sig = &cx.sigs[f.name.as_str()];
        match queue {
            Some((_, begin, settle)) if f.is_export_extern && sig.waits => {
                let (params, results) = cx.wasm_sig(sig, f.line)?;
                let takes: Vec<ValType> = std::iter::once(ValType::I64)
                    .chain(params[..params.len() - 1].iter().copied())
                    .collect();
                let done = match results[..results.len() - 1] {
                    [] => None,
                    [v] => Some((v, export_done(&mut m, v, run_queue("taskResult")?))),
                    _ => {
                        return unsupported(
                            "a waiting export with a result of several words",
                            f.line,
                        )
                    }
                };
                let root = roots.len() as i32 + i32::from(roots.is_empty());
                let step = m.func(&takes, &[], &[], 0, |b| {
                    let (was, st) = (b.local(ValType::I64), b.addr_local());
                    b.ins(&Instruction::I32Const(root))
                        .ins(&Instruction::LocalGet(0))
                        .ins(&Instruction::Call(begin))
                        .ins(&Instruction::LocalSet(was));
                    for i in 1..takes.len() as u32 {
                        b.ins(&Instruction::LocalGet(i));
                    }
                    b.addr(0)
                        .ins(&Instruction::Call(sig.index))
                        .ins(&Instruction::LocalSet(st));
                    if let Some((v, done)) = done {
                        let word = b.local(v);
                        b.ins(&Instruction::LocalSet(word))
                            .ins(&Instruction::LocalGet(word))
                            .ins(&Instruction::LocalGet(st))
                            .ins(&Instruction::Call(done));
                    }
                    b.ins(&Instruction::LocalGet(was))
                        .ins(&Instruction::LocalGet(st))
                        .ins(&Instruction::Call(settle));
                });
                if roots.is_empty() {
                    roots.push((main, None));
                }
                roots.push((sig.index, done.map(|d| d.1)));
                m.export(&f.name, step);
            }
            _ if f.is_export_extern => {
                m.export(&f.name, sig.index);
            }
            _ => {}
        }
    }
    // `$resumeRoot(root, frame)`: one more step of the task `root` started, with the root's end
    // when it finishes. A root takes zeros for its parameters on a resume.
    if let Some((w, ..)) = queue {
        let mut b = Frame::new(
            cx.width,
            &[ValType::I32, width.val()],
            &[width.val()],
            &[],
            0,
        );
        let st = b.addr_local();
        b.ins(&Instruction::Block(BlockType::Result(width.val())));
        for (r, (index, done)) in roots.iter().enumerate() {
            let f = (user.iter()).find(|f| {
                cx.sigs[f.name.as_str()].index == *index && cx.sigs[f.name.as_str()].waits
            });
            let Some(f) = f else { continue };
            let (params, results) = cx.wasm_sig(&cx.sigs[f.name.as_str()], f.line)?;
            b.ins(&Instruction::LocalGet(0))
                .ins(&Instruction::I32Const(r as i32))
                .ins(&Instruction::I32Eq)
                .ins(&Instruction::If(BlockType::Empty));
            for t in &params[..params.len() - 1] {
                b.ins(&zero(*t));
            }
            b.ins(&Instruction::LocalGet(1))
                .ins(&Instruction::Call(*index))
                .ins(&Instruction::LocalSet(st));
            let word = match (done, &results[..results.len() - 1]) {
                (Some(_), [v]) => {
                    let word = b.local(*v);
                    b.ins(&Instruction::LocalSet(word));
                    word
                }
                (_, rest) => {
                    for _ in rest {
                        b.ins(&Instruction::Drop);
                    }
                    0
                }
            };
            if let Some(done) = done {
                b.ins(&Instruction::LocalGet(st))
                    .addr(2)
                    .addr_lt()
                    .ins(&Instruction::If(BlockType::Empty))
                    .ins(&Instruction::LocalGet(word))
                    .ins(&Instruction::LocalGet(st))
                    .ins(&Instruction::Call(*done))
                    .ins(&Instruction::End);
            }
            b.ins(&Instruction::LocalGet(st))
                .ins(&Instruction::Br(1))
                .ins(&Instruction::End);
        }
        for (k, r) in cx.reg.borrow().forks.roots.iter().enumerate() {
            b.ins(&Instruction::LocalGet(0))
                .ins(&Instruction::I32Const(FORK_ROOTS + k as i32))
                .ins(&Instruction::I32Eq)
                .ins(&Instruction::If(BlockType::Empty))
                .ins(&Instruction::LocalGet(1))
                .ins(&Instruction::Call(r.index))
                .ins(&Instruction::Br(1))
                .ins(&Instruction::End);
        }
        b.ins(&Instruction::Unreachable).ins(&Instruction::End);
        fill_named(&mut m, w.resume, b, "resume task")?;
        // `std/task`'s `wake`, then the exit `main` left once no task runs.
        let (wake, due) = (run_queue("wake")?, run_queue("exitDue")?);
        let params = [ValType::I64, ValType::I32, ValType::I64];
        let export = m.func(&params, &[ValType::I32], &[], 0, |b| {
            let (n, code) = (b.local(ValType::I32), b.local(ValType::I64));
            b.ins(&Instruction::LocalGet(0))
                .ins(&Instruction::LocalGet(1))
                .ins(&Instruction::LocalGet(2))
                .ins(&Instruction::Call(wake))
                .ins(&Instruction::LocalSet(n));
            flush(b, cx.rt.write_all);
            b.ins(&Instruction::Call(due))
                .ins(&Instruction::LocalTee(code))
                .ins(&Instruction::I64Const(0))
                .ins(&Instruction::I64GeS)
                .ins(&Instruction::If(BlockType::Empty))
                .ins(&Instruction::LocalGet(code));
            tail(b, Some(n));
            b.ins(&Instruction::End).ins(&Instruction::LocalGet(n));
        });
        m.export("__vyrn_wake", export);
        m.export(TRAPPED_EXPORT, run_queue("taskTrapped")?);
    }
    if serves || user.iter().any(|f| f.is_export_extern) {
        m.export_entry_state(cx.rt.region_sp);
    }
    // A `String` argument to an export is a pointer into this module's memory, so the JS caller
    // must allocate in it first, and so must a host that answers a request with a reply. The
    // emitted `malloc` takes an `i64`, the BigInt `wasi-min.js` passes, so it is exported as
    // itself.
    //
    // The caller owns a `String` argument and a `String` result, and
    // across this boundary the caller is JS, so `__vyrn_free` goes out too. The two go out
    // together because the free list belongs to the allocator.
    // A host also gives [`crate::wasm::STOP_EXPORT`] its reason in a block.
    if replied
        || program
            .functions
            .iter()
            .any(|f| f.foreign.is_some() || f.is_extern)
        || user.iter().any(|f| {
            f.is_export_extern && (f.params.iter().any(|p| p.ty.is_bytes()) || f.ret.is_bytes())
        })
    {
        m.export("__vyrn_malloc", cx.rt.malloc);
        m.export("__vyrn_free", cx.rt.free);
    }
    if vyrn_frontend::loader::named_build() {
        for index in roots.iter().filter_map(|r| r.1) {
            m.name(index, "end task");
        }
        m.name_exports();
    }
    // Keep only what the exports reach. Everything above emits eagerly, because nothing knows
    // what a program reaches until its bodies are walked. `Module::sweep_pool` does the same for
    // interned data.
    m.sweep();
    abi_section(&mut m, &user, program, |f| cx.sigs[f.name.as_str()].waits);
    if counted {
        let mut rows = vec![table.to_string()];
        rows.extend((sites.iter()).map(|(f, line, label)| format!("{f}\t{line}\t{label}")));
        m.custom("vyrn:sites", rows.join("\n").into_bytes());
    }
    let state = match debug {
        true => debug_state(&cx),
        false => Vec::new(),
    };
    let left = Left {
        end: m.data_end(),
        state: (cx.globals.iter())
            .filter_map(|(name, (place, ty))| match place {
                Place::Static(at) if link.is_some() => Some((name.clone(), *at, ty.clone())),
                _ => None,
            })
            .collect(),
    };
    let (bytes, funcs) = m.module.finish_debug()?;
    Ok((bytes, debug::Info { funcs, state }, left))
}

/// The program's module state, by name.
fn debug_state(cx: &Cx) -> Vec<debug::State> {
    let mut out: Vec<debug::State> = (cx.program.globals.iter())
        .filter_map(|g| {
            let (place, ty) = cx.globals.get(g.name.as_str())?;
            Some(debug::State {
                name: cx.program.spellings.written(&g.name).to_string(),
                file: g.module.as_ref().map(|m| m.to_string()),
                ty: ty.clone(),
                at: place.debug(0),
            })
        })
        .collect();
    out.sort_by(|a, b| (&a.file, &a.name).cmp(&(&b.file, &b.name)));
    out
}

/// The end of a waiting export's root, `(word, status)`: a root that returned (status 0) hands
/// its result word to `std/task`'s `taskResult` as the one `i64` that `hostDone` delivers. An
/// `i32` word is zero-extended and a float crosses by its bits; the host reads the word by the
/// declared kind.
fn export_done(m: &mut wasm::Module, v: ValType, task_result: u32) -> u32 {
    let status = m.width().val();
    m.func(&[v, status], &[], &[], 0, |b| {
        b.ins(&Instruction::LocalGet(1))
            .addr_eqz()
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(0));
        match v {
            ValType::I32 => {
                b.ins(&Instruction::I64ExtendI32U);
            }
            ValType::F64 => {
                b.ins(&Instruction::I64ReinterpretF64);
            }
            ValType::F32 => {
                b.ins(&Instruction::I32ReinterpretF32)
                    .ins(&Instruction::I64ExtendI32U);
            }
            _ => {}
        }
        b.ins(&Instruction::Call(task_result))
            .ins(&Instruction::End);
    })
}

/// How a value crosses the JS boundary, as declared: `String`, `Bool`, `Int32` and `UInt32` all
/// lower to a wasm `i32`.
///
/// The checker's [`extern_abi_type_ok`] closes the domain, so `"opaque"` is unreachable. It stays
/// written so a type that widens the domain reaches the shim as a loud refusal.
///
/// [`extern_abi_type_ok`]: vyrn_frontend::checker
fn abi_kind(ty: &Type) -> &'static str {
    match ty {
        ref t if t.is_string() => "string",
        t if t.is_bytes() => "bytes",
        Type::Bool => "bool",
        Type::Unit => "unit",
        Type::Float => "f64",
        Type::Float32 => "f32",
        Type::Int => "i64",
        Type::IntN { bits, signed } => match (bits, signed) {
            (64, true) => "i64",
            (64, false) => "u64",
            (_, true) => "i32",
            (_, false) => "u32",
        },
        _ => "opaque",
    }
}

/// Writes the `vyrn:exports` custom section: the declared signature of every function
/// that crosses the JS boundary, in both directions.
///
/// The wasm ABI loses what a host needs: `String`, `Bool`, `Int32` and `UInt32` all arrive as
/// `i32`, and a `String` import's two slots look like an `(Int32, Int64)` pair.
///
/// Payload, version 4:
///
/// ```text
/// u8            version = 4
/// uleb          export count
///   per entry:  name:str  ret:kind  uleb param count  param:kind ...  waits:u8
/// uleb          import count  (the `vyrn.*` namespace)
///   per entry:  name:str  ret:kind  uleb param count  param:kind ...
/// ```
///
/// `str` is a uleb length then UTF-8 bytes; `kind` is a `str` from [`abi_kind`]'s closed set.
/// `waits` is 1 for an export that waits, else 0. A waiting export's call starts a task: its wasm
/// function takes the host's id for the task before the declared parameters and returns
/// nothing, and the module calls `vyrn_wait.done(task, status, result)` once, when the task ends:
/// status 0 with the result as one `i64` (an `i32` kind zero-extended, a float by its bits, a
/// `String`'s address, which the host then owns), or 1 cancelled. A module with nothing on the
/// boundary carries no section.
///
/// The section lists every declaration, including ones `Module::sweep` dropped: the shim learns
/// which functions exist from the platform, and reads this only for their types.
fn abi_section(
    m: &mut wasm::Module,
    user: &[&Function],
    program: &Program,
    waits: impl Fn(&Function) -> bool,
) {
    fn leb(out: &mut Vec<u8>, mut n: u32) {
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    fn name(out: &mut Vec<u8>, s: &str) {
        leb(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }
    fn sig(out: &mut Vec<u8>, f: &Function) {
        name(out, &f.name);
        name(out, abi_kind(&f.ret));
        leb(out, f.params.len() as u32);
        for p in &f.params {
            name(out, abi_kind(&p.ty));
        }
    }
    let exports: Vec<&&Function> = user.iter().filter(|f| f.is_export_extern).collect();
    let imports: Vec<&Function> = (program.functions.iter())
        .filter(|f| f.is_host_import())
        .collect();
    if exports.is_empty() && imports.is_empty() {
        return;
    }
    let mut payload = vec![4u8];
    leb(&mut payload, exports.len() as u32);
    for f in exports {
        sig(&mut payload, f);
        payload.push(u8::from(waits(f)));
    }
    leb(&mut payload, imports.len() as u32);
    for f in imports {
        sig(&mut payload, f);
    }
    m.custom("vyrn:exports", payload);
}

/// The bytes a map's index takes per position of its columns: two buckets, a hash
/// and a place in its order.
const MAP_INDEX_BYTES: i32 = 16;

/// Which key family a `Map` runs on: 64-bit integers, and any other key that is its
/// bytes, which the runtime hashes inline; pointers to byte blocks, whose `Hashable`
/// impl is the runtime's text lane; or any other key, hashed and compared
/// through its type's `Hashable` and `Eq` impls, holding its element stride.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MapKey {
    Bytes,
    I64,
    Pack(u32),
    Impls(u32),
}

impl MapKey {
    /// The `(kind, klen)` pair `std/runtime`'s `mapFind` takes: 0 for a byte-block column, 1
    /// for a column of 64-bit integers, 2 for a packed key of `klen` bytes. Kind 3 is `tallyBytes`'s
    /// alone, and a key its impls compare has none.
    fn kind(self) -> Option<(i32, i32)> {
        match self {
            MapKey::Bytes => Some((0, 0)),
            MapKey::I64 => Some((1, 8)),
            MapKey::Pack(n) => Some((2, n as i32)),
            MapKey::Impls(_) => None,
        }
    }

    /// The bytes one entry of the key column takes.
    fn stride(self, w: Width) -> i32 {
        match self {
            MapKey::Bytes => w.bytes() as i32,
            MapKey::I64 => 8,
            MapKey::Pack(n) | MapKey::Impls(n) => n as i32,
        }
    }

    /// Whether the map owns heap through its keys: it frees a surplus key and releases a
    /// removed one.
    fn owns(self) -> bool {
        matches!(self, MapKey::Bytes | MapKey::Impls(_))
    }
}

/// How a value of some Vyrn type travels: nothing, a wasm value, or the address
/// of a shadow-stack slot.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Repr {
    Unit,
    Scalar(ValType),
    Agg(Arc<Layout>),
}

impl Repr {
    /// The wasm type this crosses a call as; an aggregate crosses as its address.
    fn val(&self, w: Width) -> Option<ValType> {
        match self {
            Repr::Unit => None,
            Repr::Scalar(v) => Some(*v),
            Repr::Agg(_) => Some(w.val()),
        }
    }
}

/// A small aggregate that owns no heap: a record of one or two scalar fields, a sum of one or
/// two words, or a vector of more than one `v128` ([`Cx::flat`]). A name of it may live in wasm locals, one per part
/// ([`Place::Words`]); in memory it has its [`Layout`].
#[derive(Debug, PartialEq, Eq)]
struct Flat {
    layout: Arc<Layout>,
    /// Each part's offset in the layout and type: a record's fields, a sum's `Int64` words, or a
    /// vector's `v128`s.
    parts: Vec<(u32, Type, ValType)>,
}

impl Flat {
    /// Stores the parts held in the locals from `first` at the address in local `a`.
    fn store(&self, cx: &Cx<'_>, b: &mut Frame, a: u32, first: u32) {
        for (i, (off, ty, _)) in self.parts.iter().enumerate() {
            b.ins(&Instruction::LocalGet(a));
            b.ins(&Instruction::LocalGet(first + i as u32));
            b.ins(&cx.store(ty, *off));
        }
    }

    /// Pushes the parts of the value at the address in local `a`.
    fn load(&self, cx: &Cx<'_>, b: &mut Frame, a: u32) {
        for (off, ty, _) in &self.parts {
            b.ins(&Instruction::LocalGet(a));
            b.ins(&cx.load(ty, *off));
        }
    }

    /// Pops the parts on the stack into the locals from `first`.
    fn set(&self, b: &mut Frame, first: u32) {
        for i in (0..self.parts.len() as u32).rev() {
            b.ins(&Instruction::LocalSet(first + i));
        }
    }

    /// Takes one fresh local per part, in order, and returns the first.
    fn locals(&self, b: &mut Frame) -> u32 {
        let first = b.local(self.parts[0].2);
        for (_, _, v) in &self.parts[1..] {
            b.local(*v);
        }
        first
    }
}

/// How a function's result crosses its calls.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ret {
    Unit,
    Scalar(ValType),
    /// Through a hidden leading address of the caller's storage.
    Out(Arc<Layout>),
    /// As wasm results, one per part.
    Words(Arc<Flat>),
}

impl Ret {
    /// The layout of an aggregate result, however it crosses.
    fn layout(&self) -> Option<&Layout> {
        match self {
            Ret::Out(l) => Some(l),
            Ret::Words(f) => Some(&f.layout),
            Ret::Unit | Ret::Scalar(_) => None,
        }
    }

    /// The layout of a result that crosses through an out-pointer.
    fn out(&self) -> Option<&Layout> {
        match self {
            Ret::Out(l) => Some(l),
            _ => None,
        }
    }
}

/// What a call to a function needs to know about it.
#[derive(Clone, PartialEq)]
struct Sig {
    index: u32,
    params: Vec<Type>,
    /// Which parameters are `modify` and so cross as the address of the caller's binding. The
    /// type cannot say: `modify Counter` and `read Counter` are one type and two ABIs.
    modify: Vec<bool>,
    ret: Ret,
    ret_ty: Type,
    /// The `consume` parameter the result is left in
    /// ([`vyrn_lower::core::returned_param`]): the callee takes its storage from the caller and
    /// writes no separate result, so the call has no out-pointer and the caller moves the
    /// argument into the call's destination first.
    in_place: Option<usize>,
    /// The callee's core holds an awaited call ([`vyrn_frontend::core::Body::waits`]) in a
    /// program that waits: its frame is a heap block, it takes the frame's address last and
    /// returns its status last.
    waits: bool,
}

/// Identifies a body discovered during emission, so a second site reuses its function index.
///
/// Keyed on the type arguments and targets themselves, not a mangled name: `mangle_name` is not
/// injective (every record mangles as `Rec`).
#[derive(Clone, PartialEq)]
enum Key {
    /// A generic instantiation: the callee and its type arguments.
    Generic(String, Vec<Bound>),
    /// A specialization over `fn`-typed parameters: the callee, its type arguments, and each `fn` parameter's
    /// target. A different lambda makes a different function.
    Ho(String, Vec<Bound>, Vec<FnTarget>),
    /// A lifted lambda: the literal's core key ([`vyrn_lower::core::lambda_spelling`]), its
    /// concrete shape (captures, parameters, return), and its substitution. One literal in a
    /// generic body lifts once per instantiation, even when the shape does not differ. Last, the
    /// captured functions the frame is specialized over ([`Target::Lambda`]).
    Lambda(
        String,
        Vec<Type>,
        Vec<(String, Bound)>,
        Vec<(String, Target)>,
    ),
    /// The loop of that number in [`TurnLoops`], on its own.
    Turns(usize),
}

/// One body discovered while another was being emitted, with its promised function index.
#[derive(Clone)]
struct Pending {
    key: Key,
    /// The shell: the name, line and signature the body is lowered under, with no statements.
    /// An `Arc`, so a drain turn shares the shell instead of copying it.
    f: Arc<Function>,
    sig: Sig,
    /// The monomorphization the body is lowered under; empty for a lifted lambda
    /// outside any generic.
    subst: QuickMap<String, Bound>,
    /// The target each `fn`-typed parameter is bound to, by name.
    binds: QuickMap<String, FnBinding>,
    /// The name the core built this body under ([`vyrn_lower::World::body_of`]).
    core_key: String,
}

impl Pending {
    /// Whether this is the lambda `key` specialized over `fns`.
    fn lifts(&self, key: &str, fns: &[(String, Target)]) -> bool {
        self.core_key == key && matches!(&self.key, Key::Lambda(.., f) if f == fns)
    }
}

/// A list that only grows, each entry found by the hash of its key.
#[derive(Clone)]
struct Listed<T> {
    all: Vec<T>,
    at: QuickMap<u64, Vec<u32>>,
}

/// What [`Listed`] finds an entry by: entries with equal keys have equal hashes.
trait Keyed {
    fn hashed(&self) -> u64;
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Listed {
            all: Vec::new(),
            at: QuickMap::default(),
        }
    }
}

impl<T> std::ops::Deref for Listed<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.all
    }
}

impl<T: Keyed> Listed<T> {
    fn push(&mut self, t: T) {
        let at = self.all.len() as u32;
        self.at.entry(t.hashed()).or_default().push(at);
        self.all.push(t);
    }

    /// The first entry of the hash `hash` that `is` accepts.
    fn find(&self, hash: u64, is: impl Fn(&T) -> bool) -> Option<&T> {
        let at = self.at.get(&hash)?;
        (at.iter().map(|&i| &self.all[i as usize])).find(|t| is(t))
    }

    /// Takes the entries from `len` on.
    fn split_off(&mut self, len: usize) -> Vec<T> {
        let off = self.all.split_off(len);
        for t in &off {
            if let Some(at) = self.at.get_mut(&t.hashed()) {
                at.retain(|&i| (i as usize) < len);
            }
        }
        off
    }
}

fn hash_of(key: impl std::hash::Hash) -> u64 {
    std::hash::BuildHasher::hash_one(&vyrn_frontend::hash::Quickly::default(), key)
}

impl Key {
    /// Leaves out the targets, which [`merge`] renumbers.
    fn hashed(&self) -> u64 {
        match self {
            Key::Generic(f, args) => hash_of((0, f, args)),
            Key::Ho(f, args, _) => hash_of((1, f, args)),
            Key::Lambda(key, shape, subst, _) => hash_of((2, key, shape, subst)),
            Key::Turns(n) => hash_of((3, n)),
        }
    }
}

impl Keyed for Pending {
    fn hashed(&self) -> u64 {
        self.key.hashed()
    }
}

/// One shape body: its function index, key and line.
type ShapeBody = (u32, ShapeKey, usize);

impl Keyed for ShapeBody {
    fn hashed(&self) -> u64 {
        let (walk, ty, holes) = &self.1;
        hash_of((walk, ty, holes.as_slice()))
    }
}

/// The specialization worklist, fed from inside [`Fn_`] and drained by [`compile`].
///
/// A specialization is discovered at a call site, so only a body being lowered can feed it; a
/// pre-pass would be a second traversal that must agree with lowering. One queue holds all three
/// [`Key`] kinds, so "they feed each other" means appending to the list being read.
#[derive(Clone, Default)]
struct Mono {
    insts: Listed<Pending>,
    done: usize,
}

/// One source a stored `fn` value can come from: a lifted lambda, a named function,
/// or a `fn`-typed parameter inside a specialization.
///
/// A stored value is `{ i64 tag, i64 payload }`: the tag indexes this registry globally and the
/// payload is a heap block of captures, 0 when there are none. A call goes through the
/// signature's dispatcher, which switches on the tag and calls directly, so no function pointer
/// exists.
#[derive(Clone)]
struct FnVal {
    /// The normalized signature. Two spellings of one signature must land as one type, or a
    /// dispatcher misses a variant ([`crate::normalize_fn_sig`]).
    sig: Type,
    target: FnTarget,
}

/// The dispatchers, and how many are written.
///
/// Separate from [`Mono`]: a dispatcher is discovered from a signature called through, and its
/// body waits until every body is walked, since any construction adds a variant.
#[derive(Clone, Default)]
struct Dispatch {
    sigs: Vec<(Type, Sig)>,
    done: usize,
}

/// One release, one copy and one hold function per type, so a drop site emits a call.
/// Every step of the walk is a byte offset from [`layout`], so the walk lives here.
#[derive(Clone, Default)]
struct Shapes {
    /// Each body. The first `done` are written. A body may reach a type nothing has released yet, so
    /// the driver rereads this every turn, as it does [`Mono`]'s.
    todo: Listed<ShapeBody>,
    done: usize,
}

/// Identifies one shape body. The holes are places a `consume` took: a walk that skips
/// them is a different function.
type ShapeKey = (ShapeWalk, Type, Vec<String>);

/// What a shape body does to each part of a value.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ShapeWalk {
    /// Releases the heap it owns ([`Fn_::rel_body`]).
    Rel,
    /// Gives a copy its own heap ([`Fn_::copy_body`]).
    Copy,
    /// Names each block where it lies after its bytes moved: the same walk under
    /// [`Dup::Moved`].
    Move,
    /// Records the running task as the holder of each task handle in it ([`Fn_::hold_body`]).
    Hold,
}

impl ShapeWalk {
    /// The verb a profile names the body by, before its type.
    fn word(self) -> &'static str {
        match self {
            ShapeWalk::Rel => "releases",
            ShapeWalk::Copy => "copies",
            ShapeWalk::Move => "moves",
            ShapeWalk::Hold => "holds",
        }
    }
}

/// What the copy walk ([`Fn_::copy_body`]) puts in place of each block a value names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dup {
    /// A fresh block with the same bytes.
    Fresh,
    /// The same block at its address plus the word at [`moved_by`]: `blockMoved` of a value
    /// whose blocks another instance laid out.
    Moved,
}

/// What a `fn`-typed argument resolved to: the function a call through that parameter
/// goes to directly, and how many leading parameters are captures the outer call site supplies.
///
/// Captures come first, then the `fn` type's own parameters, so a call is
/// [`Fn_::emit_call_with`] with the captures prepended, and no second call path exists. A target
/// is a compile-time function index, so the backend needs no function table.
#[derive(Clone, PartialEq)]
struct FnTarget {
    sig: Sig,
    ncaps: usize,
}

/// A `fn`-typed parameter inside a specialization: its target, and the names of this instance's
/// leading capture parameters to forward. The captures are values fixed at the outer call site.
#[derive(Clone)]
struct FnBinding {
    target: FnTarget,
    cap_srcs: Vec<String>,
}

/// The oracle's side of a module: the function `hit(id)` counts a check row's run in site `id`,
/// and `vyrn_check.fail(id)` ends the run where a proved row would have trapped.
struct Oracle {
    hit: u32,
    fail: u32,
}

/// The counted sites of a profile ([`vyrn_frontend::loader::profile_on`]) or an oracle build:
/// function, line and a label, in the order the emitter met them. Site `k` is `rows[k - 1]`,
/// line `k` of the custom section `vyrn:sites` after its first, and the counter row at
/// `table + 16 + 32 * k`; site 0 is "before any site". An oracle row's label is its ordinal,
/// rule and verdict, tab-separated.
#[derive(Clone, Default)]
struct Sites {
    rows: Vec<SiteKey>,
    ids: QuickMap<SiteKey, u32>,
}

type SiteKey = (String, u32, String);

impl Sites {
    /// The site `key` names, made when `key` is new.
    fn id(&mut self, key: SiteKey) -> u32 {
        match self.ids.get(&key) {
            Some(&id) => id,
            None => self.fresh(key),
        }
    }

    /// A site of its own, though another has `key`; `key` names it from here on.
    fn fresh(&mut self, key: SiteKey) -> u32 {
        self.rows.push(key.clone());
        let id = self.rows.len() as u32;
        self.ids.insert(key, id);
        id
    }
}

/// The module's registries: what the bodies discover, which a later body or the drain reads.
/// Each list only grows, so the entries past a [`Lens`] are the ones an emission added.
#[derive(Clone, Default)]
struct Reg {
    mono: Mono,
    /// The stored-closure variant registry, module-global so a tag means the same thing in
    /// every body that builds one.
    fnvals: Vec<FnVal>,
    dispatch: Dispatch,
    /// One release and one copy per type, and the worklist of the bodies still
    /// to write; see [`Shapes`].
    shapes: Shapes,
    /// Written by [`merge`] alone: a body logs the site it asks for ([`Log::site`]).
    sites: Sites,
    forks: Forks,
    turns: TurnLoops,
}

/// The loops whose turns may go to workers, by the job number their images start with. The
/// functions of the first `jobs.len()` are written.
#[derive(Clone, Default)]
struct TurnLoops {
    loops: Vec<turns::Turns>,
    jobs: Vec<u32>,
    here: Vec<u32>,
}

/// The calls `fork` starts, one root body each ([`lower_fork_root`]). The `done` first are
/// written. Root `k` is the run queue's root [`FORK_ROOTS`] plus `k`.
#[derive(Clone, Default)]
struct Forks {
    roots: Vec<ForkRoot>,
    done: usize,
}

/// One root a forked task runs: its function, `(block) -> status`, the callee's signature,
/// and per argument whether the root releases it when the task ends, because the callee
/// only reads it.
#[derive(Clone, PartialEq)]
struct ForkRoot {
    index: u32,
    sig: Sig,
    frees: Vec<bool>,
}

/// The run queue's number of the first fork root, past every root the host starts.
const FORK_ROOTS: i32 = 1 << 16;

/// The largest frame word of a fork's block whose task ended while a handle owned it: its
/// status plus 1, so 1 returned and 2 cancelled ([`lower_fork_root`]). A frame is a heap
/// address, past every such word.
const FORK_ENDED: u32 = 2;

/// How long each list of a [`Reg`] was when an emission began.
#[derive(Clone, Copy)]
struct Lens {
    insts: usize,
    fnvals: usize,
    dispatch: usize,
    shapes: usize,
    forks: usize,
    turns: usize,
}

/// The entries one emission added to a [`Reg`], each list in the order they were added.
struct Added {
    insts: Vec<Pending>,
    fnvals: Vec<FnVal>,
    dispatch: Vec<(Type, Sig)>,
    shapes: Vec<ShapeBody>,
    forks: Vec<ForkRoot>,
    turns: Vec<turns::Turns>,
}

impl Reg {
    fn lens(&self) -> Lens {
        Lens {
            insts: self.mono.insts.len(),
            fnvals: self.fnvals.len(),
            dispatch: self.dispatch.sigs.len(),
            shapes: self.shapes.todo.len(),
            forks: self.forks.roots.len(),
            turns: self.turns.loops.len(),
        }
    }

    /// Takes the entries added past `at`.
    fn split_off(&mut self, at: Lens) -> Added {
        Added {
            insts: self.mono.insts.split_off(at.insts),
            fnvals: self.fnvals.split_off(at.fnvals),
            dispatch: self.dispatch.sigs.split_off(at.dispatch),
            shapes: self.shapes.todo.split_off(at.shapes),
            forks: self.forks.roots.split_off(at.forks),
            turns: self.turns.loops.split_off(at.turns),
        }
    }

    /// Whether an entry added past `at` answers `q`: a body that asked `q` of the registry as
    /// it was at `at` may then have read another answer than it would now.
    fn answers_since(&self, q: &Query, at: &Lens) -> bool {
        match q {
            Query::Lambda(key, fns) => {
                (self.mono.insts[at.insts..].iter()).any(|p| p.lifts(key, fns))
            }
            Query::Dispatch(ty) => (self.dispatch.sigs[at.dispatch..].iter()).any(|(t, _)| t == ty),
        }
    }
}

/// A registry lookup that is not a get-or-insert. Its absent and present answers differ by more
/// than a function index, so [`merge`] checks that no entry added since the body's view
/// answers it.
enum Query {
    /// [`Cx::lambda_sig`] of a core key and the captured functions.
    Lambda(String, Vec<(String, Target)>),
    /// [`Fn_::core_dispatch`] of a normalized signature.
    Dispatch(Type),
}

/// The first function index of an emission's own reservations ([`Log::func`]). A module never
/// holds this many functions, so a `call` at or above it names a reservation [`merge`] assigns.
const LOCAL: u32 = 1 << 31;

/// Which registry list a reservation is for, with its wasm parameters and results: it is that
/// list's next added entry.
enum Owner {
    Inst(Vec<ValType>, Vec<ValType>),
    Dispatch(Vec<ValType>, Vec<ValType>),
    /// A release or copy, whose signature is `(i32) -> ()`.
    Shape,
    /// A fork root, whose signature is `(i32) -> i32`.
    Fork,
    /// The function that shares out a loop's turns, which returns nothing.
    Turns(Vec<ValType>),
}

/// A constant in a body's code that the module decides. A [`Hole`] indexes [`Log::consts`].
enum Const {
    /// [`Module::data`] of the bytes at the alignment, plus an offset.
    Data(Vec<u8>, u32, u32),
    /// [`Module::reserve`] of the size at the alignment.
    Reserve(u32, u32),
    /// A counted site: [`Sites::fresh`] of the key when `true`, else [`Sites::id`].
    Site(SiteKey, bool),
    /// The tag of the stored-closure variant at this position of the view's [`Reg::fnvals`].
    Tag(u32),
    /// What the translator of this name makes of a checked function: the address of the bytes in
    /// the data segment.
    Translated(Arc<(String, crate::fncode::Code)>),
    /// How many bytes that is.
    TranslatedSize(Arc<(String, crate::fncode::Code)>),
}

/// The id of a [`Const`], which a body pushes as [`Frame::hole`].
#[derive(Clone, Copy)]
struct Hole(u32);

/// What one body asks of the module while it is emitted, in order. [`merge`] replays it, so a
/// body never touches the module and any thread may emit it.
#[derive(Default)]
struct Log {
    /// Each function reserved, `LOCAL + k` for the `k`th.
    funcs: Vec<Owner>,
    consts: Vec<Const>,
}

impl Log {
    /// A function whose body arrives later, for the next entry the body adds to `owner`'s list.
    fn func(&mut self, owner: Owner) -> u32 {
        self.funcs.push(owner);
        LOCAL + self.funcs.len() as u32 - 1
    }

    fn hole(&mut self, c: Const) -> Hole {
        self.consts.push(c);
        Hole(self.consts.len() as u32 - 1)
    }

    /// The address of `bytes` in the data segment.
    fn data(&mut self, bytes: Vec<u8>, align: u32) -> Hole {
        self.hole(Const::Data(bytes, align, 0))
    }

    /// The address of a string literal's block, as [`Rt::intern`] places it.
    fn intern(&mut self, s: &str) -> Hole {
        self.hole(Const::Data(literal(s), 8, LIT))
    }

    /// The address of a string literal's first byte, for a write that takes bytes and a length.
    fn intern_bytes(&mut self, s: &str) -> Hole {
        self.hole(Const::Data(literal(s), 8, LIT + arr_data_at()))
    }

    /// The address of `size` zero bytes of its own.
    fn reserve(&mut self, size: u32, align: u32) -> Hole {
        self.hole(Const::Reserve(size, align))
    }

    /// The id of the counted site `key`; `fresh` makes one though another has `key`.
    fn site(&mut self, key: SiteKey, fresh: bool) -> Hole {
        self.hole(Const::Site(key, fresh))
    }
}

/// One body emitted against a [`Cx`]'s view and not yet applied to the module.
struct Emitted {
    frame: Result<Frame, String>,
    log: Log,
    added: Added,
    /// The registry the body read: the list lengths of its view.
    seen: Lens,
    queries: Vec<Query>,
    rows: crate::observe::Rows,
}

/// Emits one body with `body` against `cx`, and leaves `cx`'s registries as they were.
fn emit(cx: &Cx<'_>, body: impl FnOnce(&mut Log) -> Result<Frame, String>) -> Emitted {
    let seen = cx.reg.borrow().lens();
    let at = crate::observe::mark();
    let mut log = Log::default();
    let frame = body(&mut log);
    Emitted {
        frame,
        log,
        added: cx.reg.borrow_mut().split_off(seen),
        seen,
        queries: cx.queries.take(),
        rows: crate::observe::since(at),
    }
}

/// Applies `e` to `m` and to `cx`'s registries in the order the body made each request, and
/// returns its frame. An entry the body added that `cx` holds under an equal key is the held
/// one, so `m` becomes the module a serial emission in this order makes, byte for byte.
///
/// Returns `None` when an entry added since `e`'s view answers one of its [`Query`]s. The body
/// may then differ, and the caller emits it again against `cx`, which is never stale.
fn merge(m: &mut Made<'_>, cx: &Cx<'_>, e: Emitted) -> Option<Result<Frame, String>> {
    let width = m.width();
    let mut reg = cx.reg.borrow_mut();
    if (e.queries.iter()).any(|q| reg.answers_since(q, &e.seen)) {
        return None;
    }
    // A key names only reservations made before its own, so `funcs` holds every one it reads.
    let mut funcs: Vec<u32> = Vec::with_capacity(e.log.funcs.len());
    let real = |funcs: &[u32], i: u32| match i.checked_sub(LOCAL) {
        Some(k) => funcs[k as usize],
        None => i,
    };
    let target = |funcs: &[u32], t: &mut FnTarget| t.sig.index = real(funcs, t.sig.index);
    let Added {
        insts,
        fnvals,
        dispatch,
        shapes,
        forks,
        turns,
    } = e.added;
    let mut turns = turns.into_iter();
    let (mut insts, mut dispatch, mut shapes, mut forks) = (
        insts.into_iter(),
        dispatch.into_iter(),
        shapes.into_iter(),
        forks.into_iter(),
    );
    for owner in e.log.funcs {
        let index = match owner {
            Owner::Inst(params, results) => {
                let mut p = insts.next().expect("an added instance per reservation");
                if let Key::Ho(_, _, ts) = &mut p.key {
                    ts.iter_mut().for_each(|t| target(&funcs, t));
                }
                for b in p.binds.values_mut() {
                    target(&funcs, &mut b.target);
                }
                match reg.mono.insts.find(p.hashed(), |q| q.key == p.key) {
                    Some(q) => q.sig.index,
                    None => {
                        p.sig.index = m.reserve_func(params, results);
                        let index = p.sig.index;
                        reg.mono.insts.push(p);
                        index
                    }
                }
            }
            Owner::Dispatch(params, results) => {
                let (ty, mut sig) = dispatch
                    .next()
                    .expect("an added dispatcher per reservation");
                match reg.dispatch.sigs.iter().find(|(t, _)| *t == ty) {
                    Some((_, s)) => s.index,
                    None => {
                        sig.index = m.reserve_func(params, results);
                        let index = sig.index;
                        reg.dispatch.sigs.push((ty, sig));
                        index
                    }
                }
            }
            Owner::Shape => {
                let (_, key, line) = shapes.next().expect("an added shape per reservation");
                let mut s = (0, key, line);
                match reg.shapes.todo.find(s.hashed(), |(_, k, _)| *k == s.1) {
                    Some((i, ..)) => *i,
                    None => {
                        let index = m.reserve_func([width.val()], []);
                        s.0 = index;
                        reg.shapes.todo.push(s);
                        index
                    }
                }
            }
            Owner::Turns(params) => {
                let mut t = turns.next().expect("an added loop per reservation");
                t.index = m.reserve_func(params, []);
                let index = t.index;
                reg.turns.loops.push(t);
                index
            }
            Owner::Fork => {
                let mut r = forks.next().expect("an added fork root per reservation");
                r.sig.index = real(&funcs, r.sig.index);
                match (reg.forks.roots.iter()).find(|q| q.sig == r.sig && q.frees == r.frees) {
                    Some(q) => q.index,
                    None => {
                        r.index = m.reserve_func([width.val()], [width.val()]);
                        let index = r.index;
                        reg.forks.roots.push(r);
                        index
                    }
                }
            }
        };
        funcs.push(index);
    }
    assert!(
        insts.next().is_none()
            && dispatch.next().is_none()
            && shapes.next().is_none()
            && forks.next().is_none()
            && turns.next().is_none(),
        "a registry entry added with no reservation"
    );
    let tags: Vec<u32> = (fnvals.into_iter())
        .map(|mut v| {
            target(&funcs, &mut v.target);
            let at = (reg.fnvals.iter()).position(|x| x.sig == v.sig && x.target == v.target);
            at.unwrap_or_else(|| {
                reg.fnvals.push(v);
                reg.fnvals.len() - 1
            }) as u32
        })
        .collect();
    let mut refused = None;
    let mut made = |m: &mut Made<'_>, of: &(String, crate::fncode::Code)| {
        m.translation(of).unwrap_or_else(|why| {
            refused.get_or_insert(why);
            Arc::default()
        })
    };
    let values = (e.log.consts.into_iter()).map(|c| match c {
        Const::Translated(of) => {
            let bytes = made(m, &of);
            width.konst(m.data(&bytes, 4))
        }
        Const::TranslatedSize(of) => width.konst(made(m, &of).len() as u32),
        Const::Data(bytes, align, plus) => width.konst(m.data(&bytes, align) + plus),
        Const::Reserve(size, align) => width.konst(m.reserve(size, align)),
        Const::Site(key, true) => Instruction::I32Const(reg.sites.fresh(key) as i32),
        Const::Site(key, false) => Instruction::I32Const(reg.sites.id(key) as i32),
        Const::Tag(at) => {
            let at = match at.checked_sub(e.seen.fnvals as u32) {
                Some(k) => tags[k as usize],
                None => at,
            };
            Instruction::I64Const(cx.tag(at as usize))
        }
    });
    crate::observe::absorb(e.rows);
    // Every constant takes its place in the module, whether the body's code holds it or not.
    Some(match e.frame {
        Ok(mut f) => {
            f.remap_calls(|c| real(&funcs, c));
            f.fill_holes(values);
            refused.map_or(Ok(f), Err)
        }
        Err(err) => {
            values.for_each(drop);
            Err(err)
        }
    })
}

/// Emits one body against `cx` and applies it to `m`.
fn emit_here<'p>(
    m: &mut Made<'_>,
    cx: &Cx<'p>,
    body: impl FnOnce(&mut Log) -> Result<Frame, String>,
) -> Result<Frame, String> {
    merge(m, cx, emit(cx, body)).expect("an emission against `cx` itself is never stale")
}

/// What every body's emitter reads and none writes: the program's tables and the indices and
/// addresses fixed before the first body.
struct Base<'a> {
    /// The width of an address, as `std/runtime/address` declares it.
    width: Width,
    program: &'a Program,
    types: &'a QuickMap<String, TypeDecl>,
    /// The check oracle's host imports and its row labels, under
    /// [`vyrn_lower::check::Mode::Count`]; `None` in every other build.
    oracle: Option<Oracle>,
    sigs: QuickMap<String, Sig>,
    /// The function `std/parallel`'s `runTurns` calls ([`turns::lower_jobs`]), in a program that links
    /// `std/parallel/turns`.
    turns_run: Option<u32>,
    /// Which loops a device's lanes may run.
    /// Found for the first `parallel` loop, because it reads the body of every function.
    devices: std::sync::OnceLock<vyrn_lower::lanes::Devices>,
    /// [`vyrn_lower::World::device_state`].
    device_state: std::sync::OnceLock<std::collections::BTreeSet<vyrn_frontend::ast::Name>>,
    /// Whether the module may call the C of its devices' hosts. Where it may not, no device runs a
    /// lane ([`vyrn_frontend::ast::Host`]).
    device_code: bool,
    rt: Rt,
    /// The `vyrn_gen` host imports on the generator path. `None` in an ordinary build, where those
    /// builtins are refused by name.
    gen: Option<Gen>,
    /// Generic functions by name. They have no index and no body of their own -
    /// only specializations do - so a call to one is a discovery.
    generics: QuickMap<vyrn_frontend::ast::Name, &'a Function>,
    /// Functions with a `fn`-typed parameter. Like a generic, a call to one is a
    /// discovery.
    higher_order: QuickMap<vyrn_frontend::ast::Name, &'a Function>,
    /// The module's one derived copy over [`Reg::fnvals`]: `(tag, block) -> block`. Filled after
    /// the drain loop, like a dispatcher, because capture layouts are complete only then.
    fnval_copy: u32,
    /// [`Cx::fnval_copy`] under [`Dup::Moved`].
    fnval_move: u32,
    /// The index of each host import a linked module declares ([`PAR_HOST`]), by the
    /// declaration's name.
    host: QuickMap<&'static str, u32>,
    /// The module's one derived RELEASE over that registry: `(tag, block) -> ()`.
    /// The twin of [`Cx::fnval_copy`], reserved and filled beside it.
    fnval_free: u32,
    /// Module state: name -> its fixed address and declared type. Every body sees all
    /// of them; the checker forbids an initializer reading a later global.
    globals: QuickMap<String, (Place, Type)>,
    /// The module state that may hold a `read` aggregate argument: each binding that is an
    /// aggregate or owns heap other than a `String`'s bytes. No other storage can: the checker
    /// refuses a `modify` argument that overlaps another, and nothing else names the caller's
    /// storage during the call. [`lower_body`] reads it.
    aliasing: vyrn_frontend::hash::QuickSet<String>,
    /// `extern fn` declarations by name: the import's index and the signature the ABI
    /// is read off. A call is the only thing that crosses.
    externs: QuickMap<String, Ext>,
    /// The functions [`gen_reach`] leaves out of the module. A call to one
    /// refuses at its own site, naming it.
    skipped: vyrn_frontend::hash::QuickSet<String>,
    /// The `std/runtime/memory` intrinsics by linked name: the primitive [`mem_ins`] lowers, and the
    /// declaration that states its types.
    mem: QuickMap<&'a str, (&'a str, &'a Function)>,
    /// The program's analysis: the release steps placed per function, the `Owned` table they
    /// were decided with, the checker's record (a module-state initializer's type),
    /// and the core's bodies and facts, the only source of the releases this emitter emits.
    world: Arc<vyrn_lower::World>,
    /// The call rows the World's judgment removes ([`vyrn_lower::verdict::erased`]).
    erased: vyrn_lower::verdict::Erased,
    /// The [`Caches`] the signatures filled, which every [`Cx`] reads before its own.
    seed: Caches,
    /// Whether this is a profile build: the `SITE` global, the audit's rows and the operation
    /// counters.
    profile: bool,
    /// Whether each row's line is kept ([`vyrn_frontend::loader::named_build`]).
    named: bool,
    /// Whether each comparison keeps its operands ([`Module::keep_compared`]).
    compares: bool,
    /// Whether each body notes where its variables are ([`compile_debug`]).
    debug: bool,
    /// The entry of a session this module is, or 0.
    entry: i64,
    /// An audited build emits `std/runtime`'s `audit` calls and `_start`
    /// arms the instrument. Otherwise the calls are dropped and [`wasm::Module::sweep`] takes the
    /// bodies.
    audit: bool,
    /// What a program that waits adds to its module; `None` in one that does not.
    waits: Option<Waits>,
}

/// The import module of the host's waits. A host starts the operation, returns its id, and
/// later calls `__vyrn_wake` with that id (`std/task`'s run queue).
pub const WAIT_IMPORTS: &str = "vyrn_wait";

/// The import module of the host's worker instances (`std/parallel`).
pub const PAR_IMPORTS: &str = "vyrn_par";

/// The exports of `std/parallel` a host calls for a job on a worker: `room(size) -> at` empties the
/// heap and returns where the job's image goes, `run(at, by) -> at` runs it, `by` being the
/// distance the image travelled, and returns where its result's image starts, and `end() -> at`
/// says where that ends.
pub const PAR_EXPORTS: [&str; 3] = ["parRoom", "parRun", "parEnd"];

/// Each host function `std/parallel` declares, which is its field in [`PAR_IMPORTS`]: how many
/// workers there are, start a job, join it and take its result. The last five start a thread that
/// stays, and send and receive on the line to it.
pub const PAR_HOST: [&str; 11] = [
    "hostWorkers",
    "hostStart",
    "hostJoin",
    "hostTake",
    "hostTurns",
    "hostHalt",
    "hostBeside",
    "hostLine",
    "hostSend",
    "hostReceive",
    "hostHangUp",
];

/// The export a host's threads run turns by: `(block, lo, hi)`, the turns `lo` up to `hi` of the
/// loop `block` holds, in the memory of the instance the block is in.
pub const TURNS_EXPORT: &str = "__vyrn_turns";

/// What a device's host is asked to do: the second word of the table a library's
/// `fn(Array<Int64>) -> Bool` gets (`std/gpu/kernels`, `Work`).
#[derive(Clone, Copy)]
enum Asked {
    Run,
    Send,
    Home,
    Drop,
    /// For a text that says why it did not run (`std/parallel/turns`, `textOf`).
    Why,
}

/// The words of the table before its spans: where its own first word is, what is asked, the
/// device, the lanes, how they run, where the kernel's code is and its size, and where the
/// word at [`memory_number`] is.
const WORK_HEAD: u32 = 8;

/// The words of a span: where its bytes are, how many there are, and what the kernel does
/// with them.
const WORK_SPAN: u32 = 3;

/// What a kernel does with a span: reads it, answers it, or changes it in place. One whose
/// elements are totals says by which operator, and how many bytes an element has.
fn span_role(total: Option<BinOp>, bytes: u32) -> i32 {
    let by = match total {
        None => return SPAN_CHANGED,
        Some(BinOp::BitAnd) => 2,
        Some(BinOp::BitOr) => 3,
        Some(BinOp::BitXor) => 4,
        Some(_) => 1,
    };
    SPAN_CHANGED | by << 4 | (bytes as i32) << 8
}
const SPAN_RESULTS: i32 = 1;
const SPAN_CHANGED: i32 = 2;
/// Added to either where an element has several parts, which a kernel stores one by one.
const SPAN_PARTS: i32 = 1 << 16;
/// The bit of the role of an array that other code may write while the kernel runs.
const SPAN_LOOSE: i64 = 17;
/// What the host adds to the role of an array a loop changes that a device held: the device alone
/// has it from here on, or the program's memory does.
const SPAN_STAYS: i64 = 1 << 18;
const SPAN_HERE: i64 = 1 << 19;
/// A kernel the program waits for, which may read its arrays where they are (`gpu.h`).
const HOW_LENT: i64 = 3;

/// Writes what `print` buffered: a zero-length write to a descriptor other than fd 1 flushes
/// the buffer and writes nothing.
fn flush(b: &mut Frame, write_all: u32) {
    b.ins(&Instruction::I32Const(2))
        .addr(0)
        .addr(0)
        .ins(&Instruction::Call(write_all))
        .ins(&Instruction::Drop);
}

/// The export a host calls after a trap in a module that waits: `std/task`'s `taskTrapped`,
/// which forgets the task that trapped and returns the host's id for it.
pub const TRAPPED_EXPORT: &str = "__vyrn_trapped";

/// What a program that waits adds to its module ([`Base::waits`]).
#[derive(Clone, Copy)]
struct Waits {
    /// `vyrn_wait.sleep(ms) -> id`: the host starts a timer and wakes its id when it fires.
    sleep: u32,
    /// `vyrn_wait.x(request, length) -> id` for each `hostX` of [`HOST_OPS`]: the host copies
    /// the packed request, starts the operation, and wakes its id with the address of the
    /// packed reply, a String it wrote into the module.
    ops: [u32; HOST_OPS.len()],
    /// `vyrn_wait.cancel(id)`: the host drops the operation, which no wait waits for.
    cancel: u32,
    /// `vyrn_wait.done(task, status, result)`: the task the host started as `task` ended.
    done: u32,
    /// `$resumeRoot(root, frame) -> status`, which `hostResume` calls: the step of the root
    /// the host started a task with. Filled after every body.
    resume: u32,
}

/// The point to resume a waiting body at, kept in locals ([`lower_body`]).
#[derive(Clone, Copy)]
struct Resume {
    /// The point, 1 and up in the core's row order; 0 while the body runs.
    at: u32,
    /// 1 once the body took a cancellation edge: the status its exit returns.
    cancelled: u32,
}

/// A `region` open in a body ([`Fn_::regions`]), by the local its scope keeps.
#[derive(Clone, Copy)]
enum Region {
    /// A region that holds no `await`: the arena's mark, which `regionExit` frees back to.
    Mark(u32),
    /// A region that holds an `await` and has an arena of its own: the arena outside it, which
    /// `std/task`'s `regionSwap` exchanges for the region's at each suspension and resume.
    Own(u32),
    /// A `region in a { .. }`: the region word while it is open, and `a`.
    Placed(u32, Name),
}

/// How many awaited call rows `s` holds, itself included: the points of its subtree.
fn points(s: &St) -> u32 {
    u32::from(s.awaits().is_some()) + s.lists().map(|l| list_points(l)).sum::<u32>()
}

/// [`points`] of a list.
fn list_points(ss: &[St]) -> u32 {
    ss.iter().map(points).sum()
}

/// Pushes whether `resumeAt` (local `at`) is one of the `n` points from `lo`.
fn resuming_into(b: &mut Frame, at: u32, lo: u32, n: u32) {
    if n == 0 {
        b.ins(&Instruction::I32Const(0));
        return;
    }
    b.ins(&Instruction::LocalGet(at))
        .ins(&Instruction::I32Const(lo as i32))
        .ins(&Instruction::I32Sub)
        .ins(&Instruction::I32Const(n as i32))
        .ins(&Instruction::I32LtU);
}

/// Pushes an element [`Fn_::take_elem`] took: a scalar's value, an aggregate's address.
fn give(b: &mut Frame, taken: Option<Place>) {
    match taken {
        Some(Place::Local(l)) => {
            b.ins(&Instruction::LocalGet(l));
        }
        Some(p) => {
            p.addr(b, 0);
        }
        None => {}
    }
}

/// The zero of `t`, for a result a suspension or a cancel exit carries.
fn zero(t: ValType) -> Instruction<'static> {
    match t {
        ValType::I32 => Instruction::I32Const(0),
        ValType::I64 => Instruction::I64Const(0),
        ValType::F32 => Instruction::F32Const(0.0f32.into()),
        ValType::F64 => Instruction::F64Const(0.0f64.into()),
        _ => Instruction::V128Const(0),
    }
}

/// The type questions a [`Cx`] answers once per substituted type. Each answer depends on the
/// type alone, so any `Cx` may reuse another's.
#[derive(Default)]
struct Caches {
    layouts: QuickMap<Type, Arc<Layout>>,
    /// [`Cx::repr`]'s answers.
    reprs: QuickMap<Type, Repr>,
    /// [`Cx::flat`]'s answers.
    flats: QuickMap<Type, Option<Arc<Flat>>>,
    /// [`Cx::fields`]'s answers.
    members: QuickMap<Type, Option<Arc<[Field]>>>,
}

impl Caches {
    /// Adds the answers of `other` this one lacks.
    fn absorb(&mut self, other: Caches) {
        fn join<V>(a: &mut QuickMap<Type, V>, mut b: QuickMap<Type, V>) {
            if a.len() < b.len() {
                std::mem::swap(a, &mut b);
            }
            a.extend(b);
        }
        join(&mut self.layouts, other.layouts);
        join(&mut self.reprs, other.reprs);
        join(&mut self.flats, other.flats);
        join(&mut self.members, other.members);
    }
}

/// One emitter's view of the module: the [`Base`], its own caches, and the registries as its
/// bodies see them ([`emit`]).
struct Cx<'a> {
    base: &'a Base<'a>,
    /// The answers this `Cx` computed that [`Base::seed`] lacks.
    caches: RefCell<Caches>,
    /// The monomorphization whose body is being lowered; empty for an ordinary
    /// function.
    subst: QuickMap<String, Bound>,
    reg: RefCell<Reg>,
    /// The lookups [`merge`] checks, made since the last [`emit`] began.
    queries: RefCell<Vec<Query>>,
}

impl<'a> std::ops::Deref for Cx<'a> {
    type Target = Base<'a>;

    fn deref(&self) -> &Base<'a> {
        self.base
    }
}

impl<'a> Cx<'a> {
    /// A view of `base` with empty caches and the registries `reg`.
    fn new(base: &'a Base<'a>, reg: Reg) -> Self {
        Cx {
            base,
            caches: RefCell::default(),
            subst: QuickMap::default(),
            reg: RefCell::new(reg),
            queries: RefCell::default(),
        }
    }
}

/// The module being made, with what [`merge`] fills a [`Const::Translated`] from.
struct Made<'t> {
    module: Module,
    translate: Translate<'t>,
    /// Its answers, by the translator's name and the code.
    translated: QuickMap<(String, String), Arc<Vec<u8>>>,
}

impl std::ops::Deref for Made<'_> {
    type Target = Module;

    fn deref(&self) -> &Module {
        &self.module
    }
}

impl std::ops::DerefMut for Made<'_> {
    fn deref_mut(&mut self) -> &mut Module {
        &mut self.module
    }
}

impl Made<'_> {
    /// What a translator makes of some code, asked for once.
    fn translation(
        &mut self,
        (with, code): &(String, crate::fncode::Code),
    ) -> Result<Arc<Vec<u8>>, String> {
        let lit = code.lit();
        let key = (with.clone(), format!("{lit:?}"));
        if let Some(made) = self.translated.get(&key) {
            return Ok(made.clone());
        }
        let made = (self.translate)(with, &lit).map_err(|e| code.refused(e))?;
        let made = Arc::new(made);
        self.translated.insert(key, made.clone());
        Ok(made)
    }
}

/// Runs the translator a program names over the fields of a [`crate::fncode::Code`], while the
/// program compiles, and returns the bytes it answers ([`vyrn_frontend::gen::translate`]).
pub type Translate<'a> =
    &'a dyn Fn(&str, &[(String, Expr)]) -> Result<Vec<u8>, vyrn_frontend::gen::Untranslated>;

/// The [`Translate`] of a compile that runs no generator.
///
/// # Errors
///
/// Always.
pub fn no_translator(
    with: &str,
    _: &[(String, Expr)],
) -> Result<Vec<u8>, vyrn_frontend::gen::Untranslated> {
    Err(vyrn_frontend::gen::Untranslated::Failed {
        with: with.to_string(),
        why: "nothing here runs it".to_string(),
    })
}

impl<'a> Cx<'a> {
    /// Which loops a device's lanes may run.
    fn devices(&self) -> &vyrn_lower::lanes::Devices {
        (self.devices).get_or_init(|| vyrn_lower::lanes::Devices::of(&self.world))
    }

    /// The number of the function value [`Reg::fnvals`] holds at `at`.
    fn tag(&self, at: usize) -> i64 {
        self.entry << session::OWNER | at as i64
    }

    /// Whether the container's release at this `for` walks the buffer alone, as the core states
    /// ([`Facts::loop_buffer_only`]).
    fn loop_buffer_only(&self, node: NodeId) -> bool {
        self.world
            .facts
            .as_ref()
            .is_some_and(|f| f.loop_buffer_only.contains(&node))
    }

    /// The answer the map `pick` holds for `ty`, in [`Base::seed`] or in this `Cx`'s own.
    fn cached<V: Clone>(
        &self,
        ty: &Type,
        pick: impl Fn(&Caches) -> &QuickMap<Type, V>,
    ) -> Option<V> {
        match pick(&self.seed).get(ty) {
            Some(v) => Some(v.clone()),
            None => pick(&self.caches.borrow()).get(ty).cloned(),
        }
    }

    /// Substitutes the monomorphization this lowering is inside.
    ///
    /// Every type query on this `Cx` goes through it, so a `Type::Param` never reaches `shape_of`,
    /// which lowers it to `Void` without an error. It substitutes into the type expression before
    /// any `App` expands, so `Box<T>` and `fn f<T>` both spelling `T` cannot be confused.
    fn sub<'t>(&self, ty: &'t Type) -> Cow<'t, Type> {
        if self.subst.is_empty() || !ftypes::mentions_param(ty) {
            Cow::Borrowed(ty)
        } else {
            Cow::Owned(ftypes::substitute(ty, &self.subst))
        }
    }

    /// The machine shape of `ty`.
    fn shape(&self, ty: &Type) -> Shape {
        layout::shape_of(&self.sub(ty), &self.types)
    }

    /// The layout of `ty`, or the refusal of a shape past 4 GB.
    fn layout(&self, ty: &Type, line: usize) -> Result<Arc<Layout>, String> {
        let ty = self.sub(ty);
        if let Some(l) = self.cached(&ty, |c| &c.layouts) {
            return Ok(l);
        }
        let l = layout::shape_of(&ty, &self.types)
            .layout()
            .map_err(|e| format!("direct backend: layout of `{ty}` at line {line}: {e}"))?;
        let l = Arc::new(l);
        (self.caches.borrow_mut().layouts).insert(ty.into_owned(), l.clone());
        Ok(l)
    }

    fn resolve(&self, ty: &Type) -> Type {
        self.resolved(ty).into_owned()
    }

    /// [`Cx::resolve`], borrowing where nothing is substituted or built.
    fn resolved<'t>(&'t self, ty: &'t Type) -> Cow<'t, Type> {
        match self.sub(ty) {
            Cow::Borrowed(t) => ftypes::resolved(t, &self.types),
            Cow::Owned(t) => Cow::Owned(ftypes::resolve(&t, &self.types)),
        }
    }

    /// [`ftypes::represented`] after the substitution: the type a walk over `ty`'s storage
    /// reads.
    fn represented(&self, ty: &Type) -> Type {
        ftypes::represented(&self.sub(ty), &self.types).into_owned()
    }

    /// The slots a payload of type `ty` rides in.
    fn words(&self, ty: &Type) -> usize {
        layout::payload_words(&self.sub(ty), &self.types)
    }

    /// The aggregate member index the `i`th payload of a variant starts at
    /// (member 0 is the tag).
    fn payload_slot(&self, payload: &[Type], i: usize) -> usize {
        1 + payload[..i].iter().map(|p| self.words(p)).sum::<usize>()
    }

    /// The variants of the sum `ty`, in tag order ([`crate::sum_variants_of`]), so a release and
    /// a copy are one walk per sum, not per spelling.
    fn sum_vs(&self, ty: &Type) -> Option<Vec<EnumVariant>> {
        crate::sum_variants_of(&self.sub(ty), &self.types)
    }

    /// The leaf of a scalar `ty`.
    ///
    /// # Panics
    ///
    /// If `ty` is no scalar. Every caller holds a [`Repr::Scalar`] for `ty`.
    fn leaf(&self, ty: &Type) -> layout::Leaf {
        match self.shape(ty) {
            Shape::Leaf(l) => l,
            s => panic!("a load or store of `{ty}`, whose shape {s:?} is no scalar"),
        }
    }

    /// The load of a scalar `ty` at `off` bytes. It sign-extends as `ty` does, because `Int8`
    /// and `UInt8` share the leaf `I8`.
    fn load(&self, ty: &Type, off: u32) -> Instruction<'static> {
        let signed = Num::of(&self.resolve(ty)).is_some_and(|n| n.signed);
        wasm::load(self.leaf(ty), off, signed)
    }

    fn store(&self, ty: &Type, off: u32) -> Instruction<'static> {
        wasm::store(self.leaf(ty), off)
    }

    /// Returns the signature of a body discovered during emission, reserving its function index
    /// if this is the first site to ask. `f` arrives substituted, with its type parameters
    /// cleared: the signature belongs to the specialization.
    fn enqueue(
        &self,
        m: &mut Log,
        key: Key,
        f: Arc<Function>,
        subst: QuickMap<String, Bound>,
        binds: QuickMap<String, FnBinding>,
        core_key: String,
    ) -> Result<Sig, String> {
        if let Some(p) = (self.reg.borrow().mono.insts).find(key.hashed(), |p| p.key == key) {
            return Ok(p.sig.clone());
        }
        let mut s = self.signature(&f, &core_key)?;
        // A turn never waits, and its loop may stand in a function that does.
        s.waits &= !matches!(key, Key::Turns(_));
        let (wp, wr) = self.wasm_sig(&s, f.line)?;
        let sig = Sig {
            index: m.func(Owner::Inst(wp, wr)),
            ..s
        };
        self.reg.borrow_mut().mono.insts.push(Pending {
            key,
            f,
            sig: sig.clone(),
            subst,
            binds,
            core_key,
        });
        Ok(sig)
    }

    /// A call the run queue makes of one of [`Waits`]. A program that does not wait has no
    /// task, so nothing there reaches the queue code it links.
    fn wait_call(&self, of: impl Fn(&Waits) -> u32) -> Instruction<'static> {
        match &self.waits {
            Some(w) => Instruction::Call(of(w)),
            None => Instruction::Unreachable,
        }
    }

    /// The index of `std/task`'s function `name`, which the emitter calls by its spelling.
    fn task(&self, name: &str, line: usize) -> Result<u32, String> {
        match self.sigs.get(&format!("{TASK_PREFIX}{name}")) {
            Some(sig) => Ok(sig.index),
            None => unsupported(
                &format!("waiting code with no `{name}` in `std/task`"),
                line,
            ),
        }
    }

    /// The index of `std/allocators`' function `name`.
    fn places(&self, name: &str) -> Result<u32, String> {
        match self.sigs.get(name) {
            Some(sig) => Ok(sig.index),
            None => internal(&format!("a region with an allocator and no `{name}`"), 0),
        }
    }

    /// Whether the function at `index` is a signature's dispatcher.
    fn is_dispatcher(&self, index: u32) -> bool {
        (self.reg.borrow().dispatch.sigs.iter()).any(|(_, s)| s.index == index)
    }

    /// The function this module defines that `t` calls with no captures, by
    /// the name [`Cx::sigs`] holds it under.
    fn named(&self, t: &FnTarget) -> Option<String> {
        (self.sigs.iter())
            .find(|(_, s)| t.ncaps == 0 && s.index == t.sig.index)
            .map(|(n, _)| n.clone())
    }

    /// The core key a lifted lambda was queued under and the captured functions it is
    /// specialized over, by its function index.
    fn lambda_key(&self, index: u32) -> Option<(String, Vec<(String, Target)>)> {
        let reg = self.reg.borrow();
        (reg.mono.insts.iter()).find_map(|p| match &p.key {
            Key::Lambda(.., fns) if p.sig.index == index => Some((p.core_key.clone(), fns.clone())),
            _ => None,
        })
    }

    /// The signature of the one lifted lambda queued under `key` and `fns`.
    fn lambda_sig(&self, key: &str, fns: &[(String, Target)]) -> Option<Sig> {
        self.queries
            .borrow_mut()
            .push(Query::Lambda(key.to_string(), fns.to_vec()));
        let reg = self.reg.borrow();
        let mut hits = (reg.mono.insts.iter()).filter(|p| p.lifts(key, fns));
        let p = hits.next()?;
        hits.next().is_none().then(|| p.sig.clone())
    }

    /// A specialization over `fn`-typed parameters: [`Cx::enqueue`] of `f` with each `fn`
    /// parameter bound to its target, under the shell [`ho_shell`] states.
    fn specialize(
        &self,
        m: &mut Log,
        f: &'a Function,
        type_args: Vec<Bound>,
        subst: QuickMap<String, Bound>,
        targets: Vec<FnTarget>,
    ) -> Result<Sig, String> {
        let (sf, binds) = ho_shell(self, f, &subst, &targets);
        let core_key = vyrn_lower::spell(&f.name, &type_args);
        self.enqueue(
            m,
            Key::Ho(f.name.to_string(), type_args, targets),
            Arc::new(sf),
            subst,
            binds,
            core_key,
        )
    }

    /// A generic instantiation: [`Cx::enqueue`] with no `fn` parameters.
    fn instantiate(
        &self,
        m: &mut Log,
        f: &'a Function,
        type_args: Vec<Bound>,
        subst: QuickMap<String, Bound>,
    ) -> Result<Sig, String> {
        let core_key = vyrn_lower::spell(&f.name, &type_args);
        self.enqueue(
            m,
            Key::Generic(f.name.to_string(), type_args),
            Arc::new(instance_shell(f, &subst)),
            subst,
            QuickMap::default(),
            core_key,
        )
    }

    /// Returns how `ty` lives in wasm. The answer depends on the substituted type alone, so an
    /// `Ok` is kept: the per-name screens ask the same few types thousands of times, and each ask
    /// walks the type twice ([`Cx::ty_gap`], [`Cx::shape`]).
    fn repr(&self, ty: &Type, line: usize) -> Result<Repr, String> {
        let key = self.sub(ty);
        if let Some(r) = self.cached(&key, |c| &c.reprs) {
            return Ok(r);
        }
        if let Some(why) = self.ty_gap(ty, 0) {
            return unsupported(&why, line);
        }
        let r = match self.shape(ty) {
            Shape::Void => Repr::Unit,
            Shape::Leaf(l) => Repr::Scalar(wasm::val_type(l)),
            Shape::Struct(_) | Shape::Array(..) => Repr::Agg(self.layout(ty, line)?),
        };
        (self.caches.borrow_mut().reprs).insert(key.into_owned(), r.clone());
        Ok(r)
    }

    /// How a result of type `ty` crosses a call: a [`Flat`] record or sum as its parts, any
    /// other aggregate through an out-pointer.
    fn ret(&self, ty: &Type, line: usize) -> Result<Ret, String> {
        Ok(match self.repr(ty, line)? {
            Repr::Unit => Ret::Unit,
            Repr::Scalar(v) => Ret::Scalar(v),
            // wasm2c writes the C struct of a multi-value result before the include that
            // declares `v128`, so a vector's parts cross in memory.
            Repr::Agg(l) => match self
                .flat(ty)
                .filter(|_| self.resolved(ty).lanes().is_none())
            {
                Some(f) => Ret::Words(f),
                None => Ret::Out(l),
            },
        })
    }

    /// The parts of `ty` when it is [`Flat`]: an aggregate of one or two parts, each a scalar
    /// other than a vector, with no heap, no declared release and no `where` rule, or a vector
    /// of several parts.
    fn flat(&self, ty: &Type) -> Option<Arc<Flat>> {
        let key = self.sub(ty);
        if let Some(f) = self.cached(&key, |c| &c.flats) {
            return f;
        }
        // Most aggregates are wider than two words: answer them from the layout, uncached.
        match self.repr(ty, 0) {
            Ok(Repr::Unit | Repr::Scalar(_)) => return None,
            Ok(Repr::Agg(l)) if l.fields.len() > 2 && !matches!(*key, Type::App(..)) => {
                return None
            }
            _ => {}
        }
        let f = self.flat_of(&key).map(Arc::new);
        (self.caches.borrow_mut().flats).insert(key.into_owned(), f.clone());
        f
    }

    fn flat_of(&self, ty: &Type) -> Option<Flat> {
        let Ok(Repr::Agg(layout)) = self.repr(ty, 0) else {
            return None;
        };
        let proto = &self.world.ownership.proto;
        let ruled = ftypes::ruled(ty, &self.types);
        if ruled || vyrn_frontend::declared::owns_heap(ty, &self.types) {
            return None;
        }
        let resolved = self.resolve(ty);
        if proto.release_kind(ty).is_some() || proto.release_kind(&resolved).is_some() {
            return None;
        }
        if resolved.lanes().is_some() {
            let part = Type::simd(Type::Float32, 4);
            let parts = (layout.fields.iter())
                .map(|off| (*off, part.clone(), ValType::V128))
                .collect();
            return Some(Flat { layout, parts });
        }
        let tys: Vec<Type> = match resolved {
            Type::Record(_) => self.fields(ty)?.iter().map(|f| f.ty.clone()).collect(),
            Type::Enum(_) => vec![Type::Int; layout.fields.len()],
            _ => return None,
        };
        if tys.is_empty() || tys.len() > 2 || tys.len() != layout.fields.len() {
            return None;
        }
        let mut parts = Vec::new();
        for (t, off) in tys.into_iter().zip(&layout.fields) {
            match self.repr(&t, 0) {
                Ok(Repr::Scalar(v)) if v != ValType::V128 => parts.push((*off, t, v)),
                _ => return None,
            }
        }
        Some(Flat { layout, parts })
    }

    /// Why `ty` cannot be lowered, if it cannot.
    ///
    /// Without this, an unresolvable name lowers to `void`, to nothing at all. A validated type
    /// passes: [`Fn_::coerce`] checks the refinement at the flow.
    ///
    /// Depth-bounded because a record may hold a `Ref` to its own type.
    fn ty_gap(&self, ty: &Type, depth: usize) -> Option<String> {
        if depth > 6 {
            return None;
        }
        let ty = self.sub(ty);
        match &*ty {
            // Unreachable for a well-typed program, because [`Cx::sub`] runs first. Kept as a
            // refusal because `shape_of` gives `Void` for a parameter, and `Void` is no diagnostic.
            Type::Param(p) | Type::App(Head::Param(p), _) => {
                return Some(format!("the unsolved type parameter `{p}`"));
            }
            Type::Named(n) | Type::App(Head::Decl(n), _) => match self.types.get(n.as_str()) {
                Some(_) => {}
                // `Code` and `Token` are builtins `resolve` knows without a decl.
                None if vyrn_frontend::prelude::ambient_type(n).is_some()
                    || vyrn_frontend::ast::is_gen_handle(n)
                    || vyrn_frontend::prelude::is_gen_record(n) => {}
                None => return Some(format!("the unknown type `{n}`")),
            },
            _ => {}
        }
        match self.resolve(&ty) {
            Type::Record(fs) => fs.iter().find_map(|f| self.ty_gap(&f.ty, depth + 1)),
            ref arr_ty if let Some(i) = arr_ty.array_of() => self.ty_gap(&i, depth + 1),
            t @ Type::App(Head::Intrinsic(Intrinsic::ArrayN), _) => {
                t.children().find_map(|i| self.ty_gap(i, depth + 1))
            }
            ref map_ty if let Some((a, b)) = map_ty.map_of() => self
                .ty_gap(&a, depth + 1)
                .or_else(|| self.ty_gap(&b, depth + 1)),
            // Every sum, one arm: the built-in sums resolve to their variant lists.
            Type::Enum(vs) => vs
                .iter()
                .flat_map(|v| v.payload.iter())
                .find_map(|p| self.ty_gap(p, depth + 1)),
            _ => None,
        }
    }

    /// The fields of the record `ty` in memory order ([`layout::in_layout_order`]), once per
    /// substituted type: field `i` sits at `layout.fields[i]`.
    fn fields(&self, ty: &Type) -> Option<Arc<[Field]>> {
        let ty = self.sub(ty);
        if let Some(fs) = self.cached(&ty, |c| &c.members) {
            return fs;
        }
        let fs = ftypes::record_fields(&ty, &self.types).map(|fields| {
            let order = layout::in_layout_order(&fields, &self.types);
            order.into_iter().map(|(f, _)| f.clone()).collect()
        });
        (self.caches.borrow_mut().members).insert(ty.into_owned(), fs.clone());
        fs
    }

    /// The signature a call site sees. `index` is filled in by the caller, which
    /// is the only thing that knows where in the module this lands. The core body under `key`
    /// decides [`Sig::in_place`].
    fn signature(&self, f: &Function, key: &str) -> Result<Sig, String> {
        if !f.type_params.is_empty() {
            return unsupported(&format!("generic function `{}`", f.name), f.line);
        }
        for p in &f.params {
            // Every parameter's representation must exist, or a gap in a callee surfaces at every
            // caller. A `modify` one crosses as an address, but the callee copies its value.
            self.repr(&p.ty, f.line)?;
        }
        // The host calls an `export extern fn`, and the driver a `gen fn`, with an out-pointer.
        let ret = match self.ret(&f.ret, f.line)? {
            Ret::Words(fl) if f.is_export_extern || f.is_gen => Ret::Out(fl.layout.clone()),
            r => r,
        };
        // In a program that does not wait, every awaited call finishes at its start, so no
        // frame waits.
        let waits = self.waits.is_some() && self.world.frame_waits(key);
        let in_place = (self.world.emitted_of(key))
            .filter(|_| ret.out().is_some() && !f.is_export_extern)
            .and_then(|body| {
                let n = vyrn_lower::core::returned_param(body)?;
                f.params.iter().position(|p| {
                    p.name == body.names[n.index()].source
                        && p.capability == Capability::Consume
                        && p.ty == f.ret
                })
            });
        Ok(Sig {
            index: 0,
            params: f.params.iter().map(|p| p.ty.clone()).collect(),
            modify: f
                .params
                .iter()
                .map(|p| p.capability == Capability::Modify)
                .collect(),
            ret,
            ret_ty: f.ret.clone(),
            in_place,
            waits,
        })
    }

    /// The wasm signature of a Vyrn function: a [`Ret::Out`] result becomes a hidden leading
    /// pointer the callee writes through, unless it is left in a parameter, a [`Ret::Words`] one
    /// its parts, and every aggregate parameter is its address.
    fn wasm_sig(&self, sig: &Sig, line: usize) -> Result<(Vec<ValType>, Vec<ValType>), String> {
        let mut params = Vec::new();
        if sig.ret.out().is_some() && sig.in_place.is_none() {
            params.push(self.width.val());
        }
        for (i, p) in sig.params.iter().enumerate() {
            // A `modify` parameter is a pointer whatever it points at, so even a
            // scalar one crosses as an address.
            if sig.modify.get(i) == Some(&true) {
                self.repr(p, line)?;
                params.push(self.width.val());
                continue;
            }
            match self.repr(p, line)?.val(self.width) {
                Some(v) => params.push(v),
                // One unread word keeps every later parameter at its declared index.
                None => params.push(ValType::I32),
            }
        }
        let mut results = match &sig.ret {
            Ret::Scalar(v) => vec![*v],
            Ret::Words(f) => f.parts.iter().map(|p| p.2).collect(),
            Ret::Unit | Ret::Out(_) => vec![],
        };
        if sig.waits {
            params.push(self.width.val());
            results.push(self.width.val());
        }
        Ok((params, results))
    }
}

/// Where a binding lives: a wasm local for a scalar, a frame slot for an aggregate, wasm locals
/// for a [`Flat`] one, or a fixed address for module state.
///
/// `Static` is its own variant because a frame offset is relative to a per-call base and a
/// global's address is not. It covers scalar globals too: a wasm global holds one value type and
/// cannot hold a record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Local(u32),
    Slot(u32),
    Static(u32),
    /// A [`Flat`] value, one part per local from this one ([`Fn_::core_flats`]). It has no
    /// address, so only the rows that screen admits reach it.
    Words(u32),
}

impl Place {
    /// The place as a debugger reads it, in a frame whose base the local `base` holds.
    fn debug(self, base: u32) -> debug::At {
        match self {
            Place::Local(l) => debug::At::Local(l),
            Place::Slot(offset) => debug::At::Slot { base, offset },
            Place::Static(at) => debug::At::Static(at),
            Place::Words(l) => debug::At::Words(l),
        }
    }
}

/// The chain a switch is being written as - see [`Fn_::chain_open`].
struct Chain {
    /// The arm the two-way collapse tests, and its tag; `None` for the chain.
    two: Option<(usize, usize)>,
    /// The depth a chain arm branches out to.
    out: u32,
    /// What the join carries.
    bt: BlockType,
    /// Where the `Else` went, so an arm that writes nothing can take it back.
    els: Option<usize>,
}

/// A stream's step signature, a function of the element type alone. The construction
/// site and the dispatching loop both derive it here, because a stored `fn` value is keyed by
/// signature and two spellings would be two dispatchers.
///
/// The third parameter is the closing flag: a stream frees its cursor slot by calling its own
/// step, because the slab is `std/stream`'s.
fn stream_step_sig(elem: &Type) -> Type {
    Type::Fn(
        vec![Type::Int, Type::Int, Type::Bool],
        Box::new(Type::option(elem.clone())),
    )
}

/// What a release frame entry reclaims.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Rel {
    /// A `Stream<T>`: its buffer, or its cursor slot if it is a producer. Releasing a producer
    /// calls its step, which is dispatched by element type.
    Stream(Type),
    /// An `Array` whose elements own nothing, or a `String`: the place holds the block it frees.
    Word,
    /// An aggregate owning heap buffers at these byte offsets: an `Array`'s data,
    /// a `Map`'s keys and values.
    Buffers(Vec<u32>),
    /// An aggregate copied by value that holds heap in its places: a record field, an enum
    /// payload, a closure's capture block. Only the live variant's payload is released. The
    /// second field is the holes a `consume` took out of this binding, relative to it; it is
    /// empty except at a drained `let`, and the walk skips them.
    Deep(Type, Vec<String>),
    /// A type that declared `impl Owned`: a call of its declared `release`, by flattened name,
    /// with the receiver's type, through the ordinary call path.
    Call(String, Type),
}

impl Place {
    /// Pushes the address `off` bytes into this place, or `None` for wasm locals, which have no
    /// address. So a scalar `modify` argument must be spilled.
    fn addr(self, b: &mut Frame, off: u32) -> Option<()> {
        match self {
            Place::Local(_) | Place::Words(_) => None,
            Place::Slot(base) => {
                b.slot(base + off);
                Some(())
            }
            Place::Static(at) => {
                b.addr(at + off);
                Some(())
            }
        }
    }
}

/// Storage an aggregate is built into: a frame slot, or an address a wasm
/// local holds plus an offset.
///
/// A literal or an aggregate-returning call writes straight into one of these when the consumer
/// owns the storage, so a nested literal needs no frame of its own.
///
/// A value is built in place only into storage nothing can name during the build: a fresh
/// `let`'s slot, a part of a literal under construction, a call's result. A store into named
/// storage keeps the copy, because a field written early would be visible to a later field's
/// initializer, and the interpreter builds the whole value first.
#[derive(Clone, Copy)]
enum Dest {
    Slot(u32),
    Addr(u32, u32),
}

/// Where a call's destination or a `consume` argument lives, as [`Fn_::dest_apart`] proves
/// two apart.
enum Held {
    /// Frame bytes at these offsets.
    Frame(std::ops::Range<u32>),
    /// The storage a parameter local's address names, older than the frame.
    Param(u32),
    /// The storage this function's out-pointer local names.
    Out(u32),
    /// A heap block this frame allocated for a part being built.
    Block,
}

/// The storage a call in part position writes into ([`Fn_::core_part_at`]).
#[derive(Clone, Copy, PartialEq)]
enum PartIn {
    /// The parent's own: its slot, or the caller's where it lands.
    Parent,
    /// A heap array's block, of this many bytes with its header.
    Buffer(u32),
    /// A variant's boxed payload, of this many bytes.
    Box(u32),
}

/// A part whose own row writes it into its parent's storage
/// ([`Fn_::core_part_at`]).
struct PartAt {
    /// The parent's row.
    row: usize,
    parent: Name,
    /// The part's offset in the storage `into` names.
    off: u32,
    into: PartIn,
    /// The type the parent's layout gives the part.
    ty: Type,
}

/// The wasm one `std/runtime/memory` primitive lowers to: the instructions under its arguments, then the
/// ones after them. `None` for a name with no row. `std/runtime/memory.vyrn` declares the types
/// ([`Cx::mem`]); `every_mem_declaration_has_a_row` holds the two lists together.
///
/// A host import is one `call` of its [`crate::WASI_IMPORTS`] row. The `vyrn_gen` pair exists
/// only under a generation ([`Cx::gen`]); elsewhere a call to either is `unreachable`, and its
/// callers (`readFileGen`, `listDirGen`) are unreachable and swept.
fn mem_ins(
    cx: &Cx<'_>,
    prim: &str,
) -> Option<(Vec<Instruction<'static>>, Vec<Instruction<'static>>)> {
    use Instruction as I;
    let at = |align| mem_arg(0, align);
    let (rt, w) = (&cx.rt, cx.width);
    let clock = |key: u32, f| Some((vec![w.konst(key)], vec![I::Call(f)]));
    let after = match prim {
        "genRead" => cx.gen.map_or(I::Unreachable, |g| I::Call(g.read)),
        "genFetch" => cx.gen.map_or(I::Unreachable, |g| I::Call(g.fetch)),
        "load8" => I::I32Load8U(at(0)),
        "load32" => I::I32Load(at(2)),
        "loadAddr" => w.load(0),
        "load64" => I::I64Load(at(3)),
        "store8" => I::I32Store8(at(0)),
        "store32" => I::I32Store(at(2)),
        "storeAddr" => w.store(0),
        "store64" => I::I64Store(at(3)),
        "copy" => MEMORY_COPY,
        "fill" => I::MemoryFill(0),
        "memorySize" => I::MemorySize(0),
        "grow" => I::MemoryGrow(0),
        "heapBase" => w.konst(STATICS_LIMIT as u32),
        "regionWord" => w.konst(rt.region_sp as u32),
        "fullRegion" => I::Throw(0),
        "site" if cx.profile => return Some(crate::paths::made(SITE, w)),
        "site" => return Some((vec![], vec![I::Drop, I::I32Const(0)])),
        "utf8Table" => w.konst(rt.utf8d as u32),
        "hashSecret" => return Some(heap_word(w, "Heap.secret")),
        "hashFactor" => return Some(heap_word(w, "Heap.factor")),
        // The runtime reads WASI's clock and random calls and honours `VYRN_FIXED_TIME` and
        // `VYRN_FIXED_SEED`; each reader takes the interned key of its fixing variable.
        "hostNowMillis" => return clock(rt.fixed_time, rt.now_millis),
        "hostNowTicks" => return clock(rt.fixed_time, rt.now_ticks),
        "hostMonotonicNanos" => return clock(rt.fixed_time, rt.mono_nanos),
        "hostRandomSeed" => return clock(rt.fixed_seed, rt.random_seed),
        // The descriptor under the message is stderr; `write_all` first, so stdout is flushed
        // before the message.
        "trap" => {
            return Some((
                vec![I::I32Const(2)],
                vec![
                    I::Call(rt.write_all),
                    I::Drop,
                    I::I32Const(1),
                    I::Call(rt.proc_exit),
                    I::Unreachable,
                ],
            ))
        }
        _ => I::Call(match cx.host.get(prim) {
            Some(&f) => f,
            None => rt.wasi.find(prim)?.0,
        }),
    };
    Some((Vec::new(), vec![after]))
}

/// The end of an aggregate store, with the destination's address and the
/// value's on the stack: two drops when the value was built `in_place`, and
/// the copy of a value of the layout `l` otherwise.
fn agg_landed(b: &mut Frame, l: &Layout, in_place: bool) {
    if in_place {
        b.ins(&Instruction::Drop);
        b.ins(&Instruction::Drop);
    } else {
        b.copy_of(l);
    }
}

impl Dest {
    /// Push the address `off` bytes into this destination.
    fn addr(self, b: &mut Frame, off: u32) {
        if let Dest::Slot(base) = self {
            b.slot(base + off);
            return;
        }
        let k = self.base(b, off);
        if k != 0 {
            b.addr(k);
            b.addr_add();
        }
    }

    /// Pushes the address this destination is relative to and returns the offset of the
    /// byte `off` into it, for a load or store to fold.
    fn base(self, b: &mut Frame, off: u32) -> u32 {
        let (l, base) = match self {
            Dest::Slot(base) => (b.base(), base),
            Dest::Addr(l, base) => (l, base),
        };
        b.ins(&Instruction::LocalGet(l));
        base + off
    }

    /// Whether the binding's place `p` is this destination.
    fn holds(self, p: Place) -> bool {
        match (self, p) {
            (Dest::Slot(a), Place::Slot(b)) => a == b,
            (Dest::Addr(l, 0), Place::Local(k)) => l == k,
            _ => false,
        }
    }

    /// The destination `off` bytes into this one.
    fn at(self, off: u32) -> Dest {
        match self {
            Dest::Slot(base) => Dest::Slot(base + off),
            Dest::Addr(l, base) => Dest::Addr(l, base + off),
        }
    }

    /// A binding's place as a destination. Module state is named storage and never one
    /// ([`Dest`]); a scalar local has no address.
    fn of(p: Place) -> Option<Dest> {
        match p {
            Place::Slot(off) => Some(Dest::Slot(off)),
            Place::Local(_) | Place::Static(_) | Place::Words(_) => None,
        }
    }
}

/// The spelling a lifted lambda's shell is named by, followed by the name of
/// the function that holds the literal: `@lambda main`. Reserved, so no Vyrn
/// identifier can be it.
const LAMBDA: &str = "@lambda";

/// An empty `Function` to fill in for a lifted lambda.
///
/// The captures become ordinary read parameters, so [`lower_fn`] emits it with no case of its
/// own. [`Fn_::lift_lambda`] names it `@lambda <owner>`, because the analysis records a lambda's
/// release rows under the enclosing function and [`lower_body`] reads `Cx::releases` under it.
fn f_shell(line: usize) -> Function {
    Function {
        name: LAMBDA.into(),
        exported: false,
        export_to: Default::default(),
        module: None,
        doc: None,
        type_params: Vec::new(),
        type_bounds: Default::default(),
        params: Vec::new(),
        ret: Type::Unit,
        ret_clause: None,
        clause_bounds: Default::default(),
        body: vyrn_frontend::ast::Body::Written(Block {
            id: Id::NEW,
            stmts: Vec::new(),
        }),
        line,
        col: 0,
        is_extern: false,
        foreign: None,
        is_export_extern: false,
        is_gen: false,
        is_mut: false,
        caller_line: false,
        is_intrinsic: false,
        claim: None,
        effects: Vec::new(),
        proof: Vec::new(),
        annotations: Vec::new(),
        rules: None,
    }
}

/// The declaration a specialization is lowered under, with no statements in it.
fn shell_of(f: &Function) -> Function {
    Function {
        name: f.name.clone(),
        line: f.line,
        ..f_shell(f.line)
    }
}

/// One function being lowered.
struct Fn_<'a, 'p> {
    cx: &'a Cx<'p>,
    /// Name -> where it lives and what it is. A scope stack rather than a map per
    /// block: shadowing pushes, and leaving a block truncates.
    scope: Vec<(String, Place, Type)>,
    /// wasm blocks open between here and the function's outermost one. A
    /// `return` is `br depth`.
    depth: u32,
    /// (break target, continue target, region depth) per enclosing loop. The first two are the
    /// depth each was opened at, so `br` distance is `depth - opened - 1`; the third is how many
    /// `region` blocks were open at the loop's start, which an exit edge must close.
    loops: Vec<(u32, u32, usize)>,
    /// The two locals a failed bounds check parks its message and index in before branching to
    /// the function's one trap site (`bounds_check`). `None` for a frame with no site (the
    /// globals initializer), which calls at the check.
    trap_site: Option<(u32, u32)>,
    ret: Ret,
    ret_ty: Type,
    /// The wasm local holding the hidden aggregate-return pointer, if any.
    dest: Option<u32>,
    /// The first of the locals a [`Ret::Words`] result leaves in, one per part.
    words: Option<u32>,
    /// How many wasm locals are parameters. An address one holds names storage older than
    /// this frame ([`Fn_::dest_apart`]).
    entry: u32,
    /// The locals holding a block [`Fn_::heap_buf`] allocated for a part being built. No name
    /// holds an address into one while its parts are built ([`Fn_::dest_apart`]).
    blocks: Vec<u32>,
    /// Reusable scratch, taken on first use. Every use is a set immediately
    /// followed by the reads that consume it, so one pair suffices however
    /// deeply expressions nest.
    scratch: QuickMap<(ValType, u8), u32>,
    /// Each `region` open in this body, outermost first, so an exit edge knows the arena
    /// scopes it leaves. The runtime counter is dynamic; this is the part this body's own `br`s
    /// unwind past.
    regions: Vec<Region>,
    /// The holes the walk in progress must skip, relative to the place it looks at. Taken at the
    /// top of [`Fn_::rel_at`], so a walk into anything but a record starts empty.
    rel_holes: Vec<String>,
    /// What the copy walk in progress puts in place of each block.
    dup: Dup,
    /// Inside a specialization, each `fn`-typed parameter's direct-call target. Empty in
    /// an ordinary function, so no function table exists.
    fn_binds: QuickMap<String, FnBinding>,
    dest_used: bool,
    /// Set right before a call whose [`Ret::Words`] result the caller takes off the operand
    /// stack; [`Fn_::out_ptr`] clears it.
    words_wanted: bool,
    /// The declared function this frame's plan rows are under: the function itself, or for a
    /// lifted lambda the function holding the literal.
    owner: String,
    /// The name the core built this body under, which a lambda it lifts is
    /// keyed under too ([`vyrn_lower::core::lambda_spelling`]).
    core_key: String,
    /// This frame's own core body, which [`Fn_::core_body`] walks. `None` for
    /// a frame the core states no body for, which [`lower_body`] refuses.
    core: Option<&'a vyrn_frontend::core::Body>,
    /// The release rows held back for the read an exit hands back - see
    /// [`Fn_::core_releases`].
    core_rows: Vec<(Name, Vec<String>)>,
    /// Where the core's names live, and what the operand stack is holding.
    /// A name a parameter or a `let` bound is found through [`Fn_::scope`], and
    /// one this walk bound is pushed onto it.
    core_w: Walked,
    /// Tables over [`Fn_::core`], built on first use. Empty again after [`Fn_::core_enter`].
    facts: std::cell::OnceCell<BodyFacts<'a>>,
    lists: std::cell::OnceCell<Vec<(Name, Name)>>,
    handed: std::cell::OnceCell<Vec<bool>>,
    /// A waiting body's point locals; `None` in a body that does not wait.
    resume: Option<Resume>,
    /// What a debugger was told of each source name in scope ([`Fn_::note`]).
    notes: Vec<Noted>,
    /// Where the code of the row last begun starts.
    row: usize,
    /// The awaited call the row being walked makes, with its point: [`Fn_::core_user_call`] or
    /// [`Fn_::host_wait`] takes it for the row's call.
    awaiting: Option<(u32, &'a Await)>,
}

/// A source name a debugger was told of.
struct Noted {
    name: Name,
    /// The names in scope before it; it leaves with them.
    scope: usize,
    /// Its note ([`Frame::var`]).
    var: usize,
    /// Whether the note ended because the value was moved out or released.
    gone: bool,
}

/// What the per-name screens ask of the whole body, collected once and kept
/// per name, so a screen reads its name's rows and scans no other's.
struct BodyFacts<'a> {
    /// Every `let` row of the body, by name.
    lets: ByName<&'a Rhs>,
    /// Every name a row writes, hands to `consume` or `modify`, with the capability
    /// ([`core_written`]).
    written: ByName<Option<Capability>>,
    /// Per name, whether a `switch` row switches on it or binds it ([`core_switched`]).
    binders: Vec<bool>,
    /// Per name, the rows that store a whole value into it.
    stores: Vec<u32>,
}

/// A body's rows of one kind, each under a name, grouped by name.
struct ByName<T> {
    rows: Vec<(Name, T)>,
    /// Per name, where its rows start in `rows`; the last entry is `rows.len()`.
    at: Vec<u32>,
}

impl<T> ByName<T> {
    /// Groups `rows` by name; a name's rows keep their order.
    fn new(mut rows: Vec<(Name, T)>, names: usize) -> ByName<T> {
        rows.sort_by_key(|r| r.0);
        let mut at = vec![0; names + 1];
        for (n, _) in &rows {
            at[n.index() + 1] += 1;
        }
        for i in 0..names {
            at[i + 1] += at[i];
        }
        ByName { rows, at }
    }

    /// The rows under `n`.
    fn of(&self, n: Name) -> &[(Name, T)] {
        &self.rows[self.at[n.index()] as usize..self.at[n.index() + 1] as usize]
    }
}

/// A lowering context with nothing in scope and nothing to return to, for code outside any
/// function. Module state stays visible because it lives in [`Cx`].
fn top_level<'a, 'p>(cx: &'a Cx<'p>) -> Fn_<'a, 'p> {
    Fn_ {
        cx,
        scope: Vec::new(),
        depth: 0,
        loops: Vec::new(),
        trap_site: None,
        ret: Ret::Unit,
        ret_ty: Type::Unit,
        dest: None,
        words: None,
        entry: 0,
        blocks: Vec::new(),
        scratch: QuickMap::default(),
        regions: Vec::new(),
        rel_holes: Vec::new(),
        dup: Dup::Fresh,
        fn_binds: QuickMap::default(),
        dest_used: false,
        words_wanted: false,
        owner: String::new(),
        core_key: String::new(),
        core: None,
        core_rows: Vec::new(),
        core_w: Walked::default(),
        facts: Default::default(),
        lists: Default::default(),
        handed: Default::default(),
        resume: None,
        notes: Vec::new(),
        row: 0,
        awaiting: None,
    }
}

/// The module-state initializer, which `_start` calls before `main`. It walks the core's
/// module-state body; a program whose initializers the core lacks is refused at its first global.
fn lower_globals_init(m: &mut Log, program: &Program, cx: &Cx<'_>) -> Result<Frame, String> {
    let mut b = Frame::new(cx.width, &[], &[], &[], 0);
    let mut f = top_level(cx);
    let from_core = cx.world.emitted_of("").filter(|core| {
        f.core = Some(core);
        f.core_enter(core);
        f.core_walkable()
    });
    match &from_core {
        Some(_) => f.core_body(m, &mut b)?,
        None => {
            if let Some(g) = program.globals.first() {
                return internal("a module-state initializer the core did not state", g.line);
            }
        }
    }
    for g in &program.globals {
        // One frame holds every initializer's temporaries; checking per global names the one
        // that crossed the bound.
        frame_fits(&b, &g.name, g.line)?;
    }
    Ok(b)
}

/// Whether the release of a `ty` runs a declared body, so a value of it has no second copy.
fn runs_release(cx: &Cx<'_>, ty: &Type) -> bool {
    let ty = cx.sub(ty);
    !cx.world.ownership.proto.declared_releases(&ty).is_empty()
}

/// The module-state teardown, emitted only in an audited build: every global whose type `of`
/// accepts released in reverse declaration order. Module state outlives `main`, so without it
/// every global that owns heap would count as residue.
fn lower_globals_teardown(
    m: &mut Log,
    program: &Program,
    cx: &Cx<'_>,
    of: impl Fn(&Type) -> bool,
) -> Result<Frame, String> {
    let mut b = Frame::new(cx.width, &[], &[], &[], 0);
    let mut f = top_level(cx);
    for g in program.globals.iter().rev() {
        let (place, ty) = cx.globals[&g.name].clone();
        if !of(&ty) {
            continue;
        }
        if let Some(rel) = f.rel_for(&ty, g.line)? {
            f.emit_rel(m, &mut b, place, &rel, g.line)?;
        }
        frame_fits(&b, &g.name, g.line)?;
    }
    Ok(b)
}

/// Lowers the declared function `f`, which [`Cx::sigs`] holds.
fn lower_fn(m: &mut Log, f: &Function, cx: &Cx<'_>) -> Result<Frame, String> {
    let sig = &cx.sigs[f.name.as_str()];
    lower_body(m, f, (&f.name, None), sig, cx, QuickMap::default())
}

/// Fills function `index` with `body` and, in a named build
/// ([`vyrn_frontend::loader::named_build`]) or one that counts lines, names it for the `name`
/// section.
fn fill_named(
    m: &mut Module,
    index: u32,
    body: Frame,
    name: impl std::fmt::Display,
) -> Result<(), String> {
    m.fill(index, body)?;
    if vyrn_frontend::loader::named_build() || m.counts_lines() {
        m.name(index, &name.to_string());
    }
    Ok(())
}

/// How an entry of a session reaches the code of another ([`crate::session`]).
struct Relay {
    entry: i64,
    /// The import `call`.
    call: u32,
}

/// Where a function that switches over the function values finds the number it switches on.
#[derive(Clone, Copy)]
enum TagAt {
    /// In the first parameter.
    Param,
    /// `offset` bytes into the value at parameter `param`. Where the function `waits`, a
    /// resume finds it at the start of the frame, the last parameter.
    Value {
        param: u32,
        offset: u32,
        waits: bool,
    },
}

type Signature<'t> = (&'t [ValType], &'t [ValType]);

/// [`fill_named`] for a function that switches over the function values. With a `relay`,
/// `body` goes out under `name` and answers for this entry's own values, and `index` sends
/// a value of another entry to that entry's.
fn fill_relayed(
    m: &mut Module,
    relay: Option<&Relay>,
    index: u32,
    (params, results): Signature,
    from: TagAt,
    body: Frame,
    name: &str,
) -> Result<(), String> {
    let Some(relay) = relay else {
        return fill_named(m, index, body, name);
    };
    let own = m.reserve_func(params, results);
    fill_named(m, own, body, name)?;
    m.export(name, own);
    let called = m.data(name.as_bytes(), 1);
    let mut b = Frame::new(m.width(), params, results, &[], 0);
    let tag = b.local(ValType::I64);
    match from {
        TagAt::Param => _ = b.ins(&Instruction::LocalGet(0)),
        TagAt::Value {
            param,
            offset,
            waits,
        } => {
            let frame = params.len() as u32 - 1;
            if waits {
                b.ins(&Instruction::LocalGet(frame))
                    .addr_is_set()
                    .ins(&Instruction::If(BlockType::Result(ValType::I64)))
                    .ins(&Instruction::LocalGet(frame))
                    .ins(&word_ops(ValType::I64).1)
                    .ins(&Instruction::Else);
            }
            b.ins(&Instruction::LocalGet(param))
                .ins(&Instruction::I64Load(at(offset)));
            if waits {
                b.ins(&Instruction::End);
            }
        }
    }
    // A value that was moved out is zeros: it names no entry, and has no captures.
    b.ins(&Instruction::LocalSet(tag))
        .ins(&Instruction::LocalGet(tag))
        .ins(&Instruction::I64Const(session::OWNER))
        .ins(&Instruction::I64ShrU)
        .ins(&Instruction::I64Const(relay.entry))
        .ins(&Instruction::I64Eq)
        .ins(&Instruction::LocalGet(tag))
        .ins(&Instruction::I64Eqz)
        .ins(&Instruction::I32Or)
        .ins(&Instruction::If(BlockType::Empty));
    for i in 0..params.len() as u32 {
        b.ins(&Instruction::LocalGet(i));
    }
    b.ins(&Instruction::Call(own));
    let out: Vec<u32> = results.iter().map(|t| b.local(*t)).collect();
    for l in out.iter().rev() {
        b.ins(&Instruction::LocalSet(*l));
    }
    b.ins(&Instruction::Else);
    let words = params.len().max(results.len()) as u32;
    let args = b.alloc(words * session::WORD, session::WORD);
    for (i, t) in params.iter().enumerate() {
        b.slot(args + i as u32 * session::WORD);
        b.ins(&Instruction::LocalGet(i as u32));
        b.ins(&word_ops(*t).0);
    }
    b.addr(called)
        .ins(&Instruction::I32Const(name.len() as i32))
        .ins(&Instruction::LocalGet(tag));
    b.slot(args);
    b.ins(&Instruction::Call(relay.call));
    for (i, (t, l)) in results.iter().zip(&out).enumerate() {
        b.slot(args + i as u32 * session::WORD);
        b.ins(&word_ops(*t).1).ins(&Instruction::LocalSet(*l));
    }
    b.ins(&Instruction::End);
    for l in &out {
        b.ins(&Instruction::LocalGet(*l));
    }
    m.fill(index, b)
}

/// The store and the load of one word of `t`.
fn word_ops(t: ValType) -> (Instruction<'static>, Instruction<'static>) {
    let at = |align| mem_arg(0, align);
    match t {
        ValType::I32 => (Instruction::I32Store(at(2)), Instruction::I32Load(at(2))),
        ValType::I64 => (Instruction::I64Store(at(3)), Instruction::I64Load(at(3))),
        ValType::F32 => (Instruction::F32Store(at(2)), Instruction::F32Load(at(2))),
        ValType::F64 => (Instruction::F64Store(at(3)), Instruction::F64Load(at(3))),
        _ => (Instruction::V128Store(at(4)), Instruction::V128Load(at(4))),
    }
}

/// `f` is the declaration, `key` the name the core built the body under, whose rows the walk
/// reads. `sig` is passed because a specialization has no entry in `Cx::sigs`: several instances
/// share one `Function`. `binds` is non-empty only for a specialization; its keys are the
/// callee's `fn`-typed parameter names, which the synthesized signature replaces with captures.
/// `body` stands in for the body under `key` ([`turns`]).
fn lower_body(
    m: &mut Log,
    f: &Function,
    (key, body): (&str, Option<&vyrn_frontend::core::Body>),
    sig: &Sig,
    cx: &Cx<'_>,
    binds: QuickMap<String, FnBinding>,
) -> Result<Frame, String> {
    let sig = sig.clone();
    let (params, results) = cx.wasm_sig(&sig, f.line)?;
    // An aggregate result goes out through the hidden leading pointer, or stays in the
    // parameter [`Sig::in_place`] names, or leaves as its parts.
    let shift = u32::from(sig.ret.out().is_some() && sig.in_place.is_none());
    let dest = sig.ret.out().map(|_| sig.in_place.map_or(0, |k| k as u32));
    // A lifted lambda's rows are the enclosing function's (see `f_shell`).
    let owner = f
        .name
        .strip_prefix(LAMBDA)
        .map(|rest| rest.trim_start().to_string())
        .filter(|o| !o.is_empty())
        .unwrap_or_else(|| f.name.to_string());

    let mut b = Frame::new(cx.width, &params, &results, &[], 0);
    if vyrn_frontend::loader::audit_hook(&f.name) {
        b.instrument_all();
    }
    let words = match &sig.ret {
        Ret::Words(fl) => Some(fl.locals(&mut b)),
        _ => None,
    };
    let core = match body {
        Some(b) => Some(Cow::Borrowed(b)),
        None => core_body(key, f, &binds, cx),
    };
    // A waiting frame is a heap block with its points in two locals; its last parameter is the
    // frame's address, 0 on the first call.
    let resume = sig.waits.then(|| Resume {
        at: b.local(ValType::I32),
        cancelled: b.local(ValType::I32),
    });
    if let Some(core) = core.as_deref().filter(|_| cx.debug) {
        let file = core.file.as_ref().map(|m| m.to_string());
        let speech = cx.program.spellings.speech(None);
        let name = match f.name.starts_with(LAMBDA) {
            true => format!("lambda in {}", speech.name(&owner)),
            false => speech.name(&f.name),
        };
        b.debug(name, file, resume.map(|r| r.at));
    }
    let mut cx_fn = Fn_ {
        ret: sig.ret.clone(),
        // As declared, not resolved: a function returning `Age` validates at its `return`,
        // and `Age` resolved to `Int64` would not.
        ret_ty: sig.ret_ty.clone(),
        dest,
        words,
        entry: params.len() as u32,
        fn_binds: binds,
        owner,
        core_key: key.to_string(),
        core: core.as_deref(),
        resume,
        ..top_level(cx)
    };
    if let Some(core) = cx_fn.core {
        cx_fn.core_enter(core);
    }

    // An aggregate parameter arrives as the caller's address. The one [`Sig::in_place`] names is
    // used there. A `read` one is used there unless the callee may store into [`Cx::aliasing`]
    // state, which could hold the argument and change under it. A host import may call an export
    // back, so it counts as such a store. A `modify` one is used there: the judgment refuses a
    // callee that may use the module state it is given (`StateLent`, `StateRead`). A `consume`
    // one is used there: during the call only the callee reads or writes that storage
    // (no module state holds it, no other argument overlaps it, and every call this module
    // emits passes an out-pointer apart from it, [`Fn_::dest_apart`]), and the caller never
    // reads it after. The callee may write it: `let mut a = p` can take `p`'s storage over. The
    // host and a generator's driver pass their own out-pointer, so an `export` or `gen` function
    // with an aggregate result copies it. Otherwise
    // the prologue copies the parameter into a slot of its own. A `modify` parameter that is one
    // word is loaded into a local here. One that owns heap is stored back at each write
    // ([`Frame::mirror`]), any other at the epilogue.
    let stores = match core.as_ref().and_then(|c| cx.world.state_use(c.id?)) {
        _ if cx.aliasing.is_empty() => false,
        // A frame the effect judgment did not answer for may do anything.
        None => true,
        Some(u) => {
            u.effects.has(vyrn_lower::effects::Effect::Extern)
                || u.writes.iter().any(|g| cx.aliasing.contains(g.as_str()))
        }
    };
    let mut copy_out: Vec<(u32, u32, Type)> = Vec::new();
    // A waiting frame takes its parameters in on its first call only; a later one restores them.
    if resume.is_some() {
        let frame = params.len() as u32 - 1;
        b.ins(&Instruction::LocalGet(frame));
        b.addr_eqz();
        b.ins(&Instruction::If(BlockType::Empty));
    }
    for (i, p) in f.params.iter().enumerate() {
        let local = shift + i as u32;
        // The declared type, for the same reason as `ret_ty`. A declared release holds its
        // receiver under the type that one stands for, so the exit frees what it left.
        let ty = (cx_fn.core.as_ref())
            .filter(|c| c.released.is_some() && c.params.get(i) == c.released.as_ref())
            .and_then(|c| Some(c.names[c.released?.index()].ty.clone()))
            .unwrap_or_else(|| p.ty.clone());
        let r = cx.repr(&p.ty, f.line)?;
        let in_place = matches!(r, Repr::Agg(_))
            && match p.capability {
                Capability::Read => !stores,
                Capability::Modify => true,
                Capability::Consume => sig.ret.out().is_none() || !f.is_export_extern && !f.is_gen,
            };
        let place = if sig.in_place == Some(i) || in_place {
            Place::Local(local)
        } else if p.capability == Capability::Modify {
            let Repr::Scalar(v) = &r else {
                return unsupported("a `modify` parameter of Unit", f.line);
            };
            let own = b.local(*v);
            b.ins(&Instruction::LocalGet(local));
            b.ins(&cx.load(&p.ty, 0));
            b.ins(&Instruction::LocalSet(own));
            // A program that serves runs on after a trap. An array or map whose block moved must
            // not leave its old block in the caller's place then.
            match cx_fn.owns_heap(&p.ty) {
                true => b.mirror(own, local, cx.store(&p.ty, 0)),
                false => copy_out.push((local, own, p.ty.clone())),
            }
            Place::Local(own)
        } else {
            match &r {
                Repr::Agg(l) => {
                    let off = b.alloc(l.size, l.align);
                    b.slot(off);
                    b.ins(&Instruction::LocalGet(local));
                    b.copy_of(&l);
                    Place::Slot(off)
                }
                _ => Place::Local(local),
            }
        };
        cx_fn.scope.push((p.name.to_string(), place, ty));
    }
    if resume.is_some() {
        b.ins(&Instruction::End);
    }
    // The core's parameters are the declaration's, in order.
    if let Some(core) = cx_fn.core.clone() {
        for (i, n) in core.params.iter().enumerate() {
            if let Some((_, place, ty)) = cx_fn.scope.get(i).cloned() {
                cx_fn.note(&mut b, *n, place, &ty);
                cx_fn.core_w.at[n.index()] = Some((place, ty));
            }
        }
    }

    // The trap site: a failed check stores its trap-table row and value in these two locals
    // and branches out of the trap block to the one `trapAt` call. One call site per function,
    // not per check, halved nbody's time under Cranelift. A debugger stops in that call, so
    // its module makes one where each check is, on the check's line.
    cx_fn.trap_site = (!cx.debug).then(|| (b.local(ValType::I32), b.local(ValType::I64)));
    // A waiting frame's two outer blocks: a suspension branches out of the inner one, past the
    // done exit, to the save of its locals.
    if resume.is_some() {
        b.ins(&Instruction::Block(BlockType::Empty));
        b.ins(&Instruction::Block(BlockType::Empty));
    }
    // The block every `return` targets. It carries a scalar result; an aggregate travels
    // through `dest` or the `words` locals.
    b.ins(&Instruction::Block(match &sig.ret {
        Ret::Scalar(v) => BlockType::Result(*v),
        _ => BlockType::Empty,
    }));
    // The trap block: a failed check branches out of it to the trap call, while a `return`
    // branches out of the function block, past the call, to the epilogue. A body never emits
    // `return` (see `Frame::ins`), or the frame's stack pop is skipped.
    b.ins(&Instruction::Block(BlockType::Empty));
    cx_fn.depth += 1;
    // A body the screen reads whole is walked from the core; any other body is refused.
    if let Some(core) = cx_fn.core {
        cx_fn.core_lift_targets(m, &core.stmts);
    }
    if cx_fn.core.is_none() || !cx_fn.core_walkable() {
        let what = format!("the body of `{}` the core did not state", cx_fn.owner);
        return unsupported(&what, f.line);
    }
    cx_fn.core_body(m, &mut b)?;
    // The checker proves a value-returning body never falls off its end; the validator needs
    // `unreachable`. Any other body leaves the trap block as a `return` does.
    if matches!(sig.ret, Ret::Scalar(_) | Ret::Words(_)) {
        b.ins(&Instruction::Unreachable);
    } else {
        b.ins(&Instruction::Br(cx_fn.depth));
    }
    b.ins(&Instruction::End);
    cx_fn.depth -= 1;
    if let Some((trule, tval)) = cx_fn.trap_site {
        b.ins(&Instruction::LocalGet(trule));
        b.ins(&Instruction::LocalGet(tval));
        b.addr(cx.rt.trap_table);
        b.ins(&Instruction::Call(cx.rt.trap_at));
    }
    // `trapAt` exits the process.
    b.ins(&Instruction::Unreachable);
    b.ins(&Instruction::End);
    // A waiting frame's result waits in a local while the frame is freed.
    let held = match (resume, &sig.ret) {
        (Some(_), Ret::Scalar(v)) => {
            let l = b.local(*v);
            b.ins(&Instruction::LocalSet(l));
            Some(l)
        }
        _ => None,
    };

    // The `modify` copy-out, once, at the one exit. Stack-neutral, so a scalar result on the
    // stack survives it.
    for (arg, own, ty) in &copy_out {
        b.ins(&Instruction::LocalGet(*arg));
        b.ins(&Instruction::LocalGet(*own));
        b.ins(&cx.store(ty, 0));
    }
    // A waiting frame's done exit frees it and returns its status; a suspension keeps the
    // locals in it and returns its address.
    let status = resume.map(|r| {
        let status = b.addr_local();
        b.ins(&Instruction::LocalGet(b.base()))
            .ins(&Instruction::Call(cx.rt.free))
            .ins(&Instruction::LocalGet(r.cancelled))
            .addr_of_u32()
            .ins(&Instruction::LocalSet(status))
            .ins(&Instruction::Br(1))
            .ins(&Instruction::End);
        let parts = match (words, &sig.ret) {
            (Some(first), Ret::Words(fl)) => first..first + fl.parts.len() as u32,
            _ => 0..0,
        };
        b.save_locals(&held.into_iter().chain(parts).collect::<Vec<_>>());
        b.ins(&Instruction::LocalGet(b.base()))
            .ins(&Instruction::LocalSet(status))
            .ins(&Instruction::End);
        status
    });
    if let Some(l) = held {
        b.ins(&Instruction::LocalGet(l));
    }
    if let (Some(first), Ret::Words(fl)) = (words, &sig.ret) {
        for i in 0..fl.parts.len() as u32 {
            b.ins(&Instruction::LocalGet(first + i));
        }
    }
    if let Some(status) = status {
        b.ins(&Instruction::LocalGet(status));
        b.heap_prologue(cx.rt.malloc);
    }

    frame_fits(&b, &f.name, f.line)?;
    Ok(b)
}

/// What a `fn` parameter bound to `b` calls, as the core names it. `None` for a lambda key
/// [`vyrn_lower::World::body_of`] names no body for.
fn core_target_of(cx: &Cx<'_>, b: &FnBinding) -> Option<Target> {
    if let Some(f) = cx.named(&b.target) {
        return Some(Target::Fn(f));
    }
    if cx.is_dispatcher(b.target.sig.index) {
        return match b.cap_srcs.as_slice() {
            [value] => Some(Target::Value(value.clone())),
            _ => None,
        };
    }
    let (key, fns) = cx.lambda_key(b.target.sig.index)?;
    cx.world.emitted_of(&key)?;
    let (tys, params) = b.target.sig.params.split_at_checked(b.target.ncaps)?;
    let slot = Type::Fn(params.to_vec(), Box::new(b.target.sig.ret_ty.clone()));
    let caps: Vec<_> = (b.cap_srcs.iter().cloned())
        .zip(tys.iter().cloned())
        .collect();
    (b.cap_srcs.len() == tys.len()).then(|| Target::Lambda(key, caps, slot, fns))
}

/// The core body a queued function reads, specialized for its targets where the core names
/// them. `None` unless the body's parameters are `f`'s, by name and in order.
fn core_body<'c>(
    key: &str,
    f: &Function,
    binds: &QuickMap<String, FnBinding>,
    cx: &'c Cx<'_>,
) -> Option<Cow<'c, vyrn_frontend::core::Body>> {
    let body = cx.world.emitted_of(key)?;
    let bound: Option<Vec<(Name, Target)>> = (body.params.iter())
        .filter_map(|&n| Some((n, binds.get(&body.names[n.index()].source)?)))
        .map(|(n, b)| Some((n, core_target_of(cx, b)?)))
        .collect();
    let body = match bound {
        Some(bound) if !binds.is_empty() && bound.len() == binds.len() => {
            vyrn_lower::core::specialize(body, &bound).map_or(Cow::Borrowed(body), Cow::Owned)
        }
        _ => Cow::Borrowed(body),
    };
    let sources = body.params.iter().map(|&n| &body.names[n.index()].source);
    (body.params.len() == f.params.len() && sources.eq(f.params.iter().map(|p| &p.name)))
        .then_some(body)
}

/// Refuses a frame larger than [`vyrn_frontend::trap::FRAME_LIMIT`]. The wording follows
/// [`crate::check_inst_depth`].
fn frame_fits(b: &Frame, name: &str, line: usize) -> Result<(), String> {
    let limit = vyrn_frontend::trap::FRAME_LIMIT;
    if b.bytes() <= limit {
        return Ok(());
    }
    Err(format!(
        "`{name}` needs {} bytes of stack for one call, {} of {limit}\n  \
         note: `{name}` is declared on line {line}\n  \
         note: the size is the sum of this function's aggregate locals; a big one belongs on \
         the heap \u{2014} an `Array<T>` rather than a fixed `Array<T, N>` or a record of records",
        b.bytes(),
        crate::FRAME_LIMIT_NEEDLE,
    ))
}

/// The derived deep copy of a stored `fn` value's capture block: `(tag, block) -> block`.
/// Only the tag says the block's size and captures, so the copy reads them off the registry.
/// It mirrors [`lower_fnval_free`].
fn lower_fnval_copy(m: &mut Log, cx: &Cx<'_>, dup: Dup) -> Result<Frame, String> {
    let mut b = Frame::new(
        cx.width,
        &[ValType::I64, cx.width.val()],
        &[cx.width.val()],
        &[],
        0,
    );
    let mut f = top_level(cx);
    f.dup = dup;
    let (tag, pay) = (0u32, 1u32);
    let vals = cx.reg.borrow().fnvals.clone();
    for (i, v) in vals.iter().enumerate() {
        let cap_tys = v.target.sig.params[..v.target.ncaps].to_vec();
        // No captures means payload 0, which copies to itself.
        if cap_tys.is_empty() {
            continue;
        }
        let bl = f.cap_block(&cap_tys)?;
        b.ins(&Instruction::LocalGet(tag));
        b.ins(&Instruction::I64Const(cx.tag(i)));
        b.ins(&Instruction::I64Eq);
        b.ins(&Instruction::If(BlockType::Empty));
        let dst = b.addr_local();
        match dup {
            Dup::Fresh => {
                b.ins(&Instruction::I64Const(bl.size as i64));
                b.ins(&Instruction::Call(cx.rt.malloc));
                b.ins(&Instruction::LocalTee(dst));
                b.ins(&Instruction::LocalGet(pay));
                b.copy_of(&bl);
            }
            Dup::Moved => f.moved(&mut b, pay, dst),
        }
        fnval_captures(m, &mut f, &mut b, dst, &bl, &cap_tys, false)?;
        b.ins(&Instruction::LocalGet(dst));
        b.ins(&Instruction::Return);
        b.ins(&Instruction::End);
    }
    // Every other tag has payload 0, and the copy is the value.
    b.ins(&Instruction::LocalGet(pay));
    Ok(b)
}

/// The derived release of a stored `fn` value's capture block: `(tag, block) -> ()`. The block
/// owns its captures' heap, and only the tag says which captures it holds.
fn lower_fnval_free(m: &mut Log, cx: &Cx<'_>) -> Result<Frame, String> {
    let mut b = Frame::new(cx.width, &[ValType::I64, cx.width.val()], &[], &[], 0);
    let mut f = top_level(cx);
    let (tag, pay) = (0u32, 1u32);
    let vals = cx.reg.borrow().fnvals.clone();
    for (i, v) in vals.iter().enumerate() {
        let cap_tys = v.target.sig.params[..v.target.ncaps].to_vec();
        // The tail below frees the block itself.
        if !cap_tys.iter().any(|t| f.owns_heap(t)) {
            continue;
        }
        let bl = f.cap_block(&cap_tys)?;
        b.ins(&Instruction::LocalGet(tag));
        b.ins(&Instruction::I64Const(cx.tag(i)));
        b.ins(&Instruction::I64Eq);
        b.ins(&Instruction::If(BlockType::Empty));
        fnval_captures(m, &mut f, &mut b, pay, &bl, &cap_tys, true)?;
        b.ins(&Instruction::End);
    }
    // A payload of 0 means no captures, and `free` refuses it.
    b.ins(&Instruction::LocalGet(pay));
    b.ins(&Instruction::Call(cx.rt.free));
    Ok(b)
}

/// Walk the captures of the block at local `at`: release (`rel`) or deep-copy each one that
/// owns heap.
fn fnval_captures(
    m: &mut Log,
    f: &mut Fn_<'_, '_>,
    b: &mut Frame,
    at: u32,
    bl: &Layout,
    cap_tys: &[Type],
    rel: bool,
) -> Result<(), String> {
    for (ci, ct) in cap_tys.iter().enumerate() {
        if !(f.owns_heap(ct) || !rel && f.dups(ct)) {
            continue;
        }
        let a = b.addr_local();
        Dest::Addr(at, bl.fields[ci]).addr(b, 0);
        b.ins(&Instruction::LocalSet(a));
        if rel {
            f.rel_at(m, b, a, ct, 0)?;
        } else {
            f.copy_at(m, b, a, ct, 0)?;
        }
    }
    Ok(())
}

/// One shape body: `(addr) -> ()`, the walk of the value at `addr`.
fn lower_shape(
    m: &mut Log,
    cx: &Cx<'_>,
    walk: ShapeWalk,
    ty: &Type,
    holes: &[String],
    line: usize,
) -> Result<Frame, String> {
    let mut b = Frame::new(cx.width, &[cx.width.val()], &[], &[], 0);
    let mut f = top_level(cx);
    match walk {
        ShapeWalk::Rel => f.rel_body(m, &mut b, 0, ty, holes, line)?,
        ShapeWalk::Copy => f.copy_body(m, &mut b, 0, ty, line)?,
        ShapeWalk::Move => {
            f.dup = Dup::Moved;
            f.copy_body(m, &mut b, 0, ty, line)?
        }
        ShapeWalk::Hold => f.hold_body(m, &mut b, 0, ty, line)?,
    }
    Ok(b)
}

/// The layout of a task's block for a call to `sig`: the task's id, the callee's frame, the
/// result and each argument, in that order. So the id is at 0, the frame at 8, and the result at
/// an offset its type alone decides ([`task_result_at`]).
fn task_block(cx: &Cx<'_>, sig: &Sig) -> Result<Layout, String> {
    let head = [Type::Int, cx.width.integer(), sig.ret_ty.clone()];
    let parts = head
        .iter()
        .chain(&sig.params)
        .map(|t| cx.shape(t))
        .collect();
    Shape::Struct(parts)
        .layout()
        .map_err(|e| format!("direct backend: layout of a task block: {e}"))
}

/// The offset of a `Task<T>`'s result `T` in its block ([`task_block`]).
fn task_result_at(cx: &Cx<'_>, t: &Type) -> Result<u32, String> {
    let parts = [Type::Int, cx.width.integer(), t.clone()]
        .iter()
        .map(|t| cx.shape(t))
        .collect();
    Shape::Struct(parts)
        .layout()
        .map(|l| l.fields[2])
        .map_err(|e| format!("direct backend: layout of a task block: {e}"))
}

/// The root of a task `fork` started, `(block) -> status`: run-queue root [`FORK_ROOTS`] plus
/// `k`, which `hostResume` reaches through `$resumeRoot`. The block's frame word says what a
/// step does. While it is 0, the root starts the task: `taskFork` makes it the running task,
/// `taskHold` records it as the holder of each handle its arguments hold, and the call takes
/// its arguments from the block, an aggregate at its address there. While it holds a frame,
/// the root resumes the callee's frame with zeros for the parameters, as every root does. Once
/// the call ends, the root stores a scalar result in the block (the callee wrote an aggregate
/// one through the block's address) and releases each argument the callee only read.
/// `taskForked` ends a start. A task with no owner frees its block, and its result if it
/// returned; an owned one leaves its status plus 1 in the frame word ([`FORK_ENDED`]), so a
/// later step, `std/task`'s `releaseHeld` after its holder trapped, frees them. A callee that
/// does not wait, a specialization over a value that does not, ends at its start.
fn lower_fork_root(m: &mut Log, cx: &Cx<'_>, r: &ForkRoot, k: usize) -> Result<Frame, String> {
    let sig = &r.sig;
    let l = task_block(cx, sig)?;
    let (params, results) = cx.wasm_sig(sig, 0)?;
    let mut b = Frame::new(cx.width, &[cx.width.val()], &[cx.width.val()], &[], 0);
    let mut f = top_level(cx);
    let (blk, start, st, was, w, ended) = (
        0,
        b.local(ValType::I32),
        b.addr_local(),
        b.local(ValType::I64),
        b.addr_local(),
        b.local(ValType::I32),
    );
    let held: Vec<u32> = (results[..results.len() - usize::from(sig.waits)].iter())
        .map(|t| b.local(*t))
        .collect();
    let settle = |b: &mut Frame| {
        b.ins(&Instruction::Call(sig.index));
        match sig.waits {
            true => b.ins(&Instruction::LocalSet(st)),
            false => b.addr(0).ins(&Instruction::LocalSet(st)),
        };
        for h in held.iter().rev() {
            b.ins(&Instruction::LocalSet(*h));
        }
    };
    b.ins(&Instruction::LocalGet(blk))
        .load_addr(8)
        .ins(&Instruction::LocalTee(w))
        .addr_eqz()
        .ins(&Instruction::LocalTee(start))
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::I32Const(FORK_ROOTS + k as i32))
        .ins(&Instruction::LocalGet(blk))
        .ins(&Instruction::Call(cx.task("taskFork", 0)?))
        .ins(&Instruction::LocalSet(was));
    for (p, off) in sig.params.iter().zip(&l.fields[3..]) {
        if f.holds_task(p) {
            let a = b.addr_local();
            b.ins(&Instruction::LocalGet(blk))
                .offset(*off)
                .ins(&Instruction::LocalSet(a));
            f.hold_at(m, &mut b, a, p, 0)?;
        }
    }
    if sig.ret.out().is_some() && sig.in_place.is_none() {
        b.ins(&Instruction::LocalGet(blk))
            .addr(l.fields[2])
            .addr_add();
    }
    for (p, off) in sig.params.iter().zip(&l.fields[3..]) {
        match cx.repr(p, 0)? {
            Repr::Unit => b.ins(&Instruction::I32Const(0)),
            Repr::Scalar(_) => b.ins(&Instruction::LocalGet(blk)).ins(&cx.load(p, *off)),
            Repr::Agg(_) => b.ins(&Instruction::LocalGet(blk)).addr(*off).addr_add(),
        };
    }
    if sig.waits {
        b.addr(0);
    }
    settle(&mut b);
    b.ins(&Instruction::Else)
        .ins(&Instruction::LocalGet(w))
        .addr(FORK_ENDED)
        .addr_le()
        .ins(&Instruction::LocalTee(ended))
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(w))
        .addr(1)
        .addr_sub()
        .ins(&Instruction::LocalSet(st))
        .ins(&Instruction::Else);
    match sig.waits {
        true => {
            for t in &params[..params.len() - 1] {
                b.ins(&zero(*t));
            }
            b.ins(&Instruction::LocalGet(w));
            settle(&mut b);
        }
        false => {
            b.ins(&Instruction::Unreachable);
        }
    }
    b.ins(&Instruction::End)
        .ins(&Instruction::End)
        .ins(&Instruction::LocalGet(st))
        .addr_waits()
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(blk))
        .ins(&Instruction::LocalGet(st))
        .store_addr(8)
        .ins(&Instruction::Else)
        .ins(&Instruction::LocalGet(ended))
        .ins(&Instruction::I32Eqz)
        .ins(&Instruction::If(BlockType::Empty));
    // A scalar result and each word of a [`Ret::Words`] one land in the block; a result the
    // callee left in a parameter's slot moves to the result's.
    match (&sig.ret, &held[..], sig.in_place) {
        (Ret::Words(fl), _, _) => {
            for ((off, ty, _), h) in fl.parts.iter().zip(&held) {
                b.ins(&Instruction::LocalGet(blk))
                    .ins(&Instruction::LocalGet(*h))
                    .ins(&cx.store(ty, l.fields[2] + off));
            }
        }
        (_, [h], _) => {
            b.ins(&Instruction::LocalGet(blk))
                .ins(&Instruction::LocalGet(*h))
                .ins(&cx.store(&sig.ret_ty, l.fields[2]));
        }
        (Ret::Out(al), _, Some(i)) => {
            b.ins(&Instruction::LocalGet(blk))
                .offset(l.fields[2])
                .ins(&Instruction::LocalGet(blk))
                .offset(l.fields[3 + i]);
            b.copy_of(&al);
        }
        _ => {}
    }
    for ((p, off), _) in (sig.params.iter().zip(&l.fields[3..]))
        .zip(&r.frees)
        .filter(|(_, f)| **f)
    {
        let a = b.addr_local();
        b.ins(&Instruction::LocalGet(blk))
            .addr(*off)
            .addr_add()
            .ins(&Instruction::LocalSet(a));
        f.rel_at(m, &mut b, a, p, 0)?;
    }
    // A task whose handle was released frees its block, and its result if it returned.
    b.ins(&Instruction::End).ins(&Instruction::LocalGet(ended));
    if sig.waits {
        b.ins(&Instruction::Call(cx.task("taskUnowned", 0)?))
            .ins(&Instruction::I32Or);
    }
    let a = b.addr_local();
    b.ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(st))
        .addr_eqz()
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(blk))
        .addr(l.fields[2])
        .addr_add()
        .ins(&Instruction::LocalSet(a));
    f.rel_at(m, &mut b, a, &sig.ret_ty, 0)?;
    b.ins(&Instruction::End)
        .ins(&Instruction::LocalGet(blk))
        .ins(&Instruction::Call(cx.rt.free))
        .ins(&Instruction::Else)
        .ins(&Instruction::LocalGet(blk))
        .ins(&Instruction::LocalGet(st))
        .addr(1)
        .addr_add()
        .store_addr(8)
        .ins(&Instruction::End);
    b.ins(&Instruction::End)
        .ins(&Instruction::LocalGet(start))
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(blk))
        .ins(&Instruction::LocalGet(was))
        .ins(&Instruction::LocalGet(st))
        .ins(&Instruction::Call(cx.task("taskForked", 0)?))
        .ins(&Instruction::I64Store(mem_arg(0, 3)))
        .ins(&Instruction::End)
        .ins(&Instruction::LocalGet(st));
    Ok(b)
}

/// One signature's dispatcher: switch on the tag, unpack the capture block, and call the
/// target directly. Nested `if`/`else` end in an `unreachable` arm, which types the chain.
///
/// A waiting type's dispatcher ([`vyrn_lower::World::waits_through`]) takes and returns a frame
/// as every waiting body does. While its target waits it holds a 16-byte heap block of its own,
/// the tag at 0 and the target's frame at 8, so a resume needs no argument and finds the target
/// again. A target that does not wait finishes at its start, with status 0.
fn lower_dispatcher(m: &mut Log, cx: &Cx<'_>, sig_ty: &Type, dsig: &Sig) -> Result<Frame, String> {
    let Type::Fn(ptys, ret) = sig_ty else {
        return internal("a dispatcher for a non-function type", 0);
    };
    let (params, results) = cx.wasm_sig(dsig, 0)?;
    let mut b = Frame::new(cx.width, &params, &results, &[], 0);
    let mut f = top_level(cx);
    let mut args: Vec<(Place, Type)> = Vec::new();

    // Parameters: the aggregate-return destination if any, the fn value's address, then the
    // signature's own. A [`Ret::Words`] result leaves through `words`, which each arm sets.
    let dest = dsig.ret.out().map(|_| 0u32);
    let words = match &dsig.ret {
        Ret::Words(fl) => Some(fl.locals(&mut b)),
        _ => None,
    };
    let shift = u32::from(dest.is_some());
    let fv = shift;
    let wait = dsig.waits.then(|| DispatchWait {
        frame: params.len() as u32 - 1,
        own: b.addr_local(),
        inner: b.addr_local(),
        st: b.addr_local(),
        res: match &dsig.ret {
            Ret::Scalar(v) => Some(b.local(*v)),
            _ => None,
        },
    });
    for (i, pty) in ptys.iter().enumerate() {
        let local = shift + 1 + i as u32;
        // `Place` cannot name an address in a local, so an aggregate is copied into a slot,
        // as in `lower_body`'s prologue.
        let place = match cx.repr(pty, 0)? {
            Repr::Agg(l) => {
                let off = b.alloc(l.size, l.align);
                b.slot(off);
                b.ins(&Instruction::LocalGet(local));
                b.copy_of(&l);
                Place::Slot(off)
            }
            Repr::Scalar(_) => Place::Local(local),
            Repr::Unit => Place::Local(local),
        };
        args.push((place, pty.clone()));
    }

    let fl = cx.layout(sig_ty, 0)?;
    let tag = b.local(ValType::I64);
    let pl = b.addr_local();
    if let Some(w) = wait {
        b.ins(&Instruction::LocalGet(w.frame))
            .addr_eqz()
            .ins(&Instruction::If(BlockType::Empty));
    }
    b.ins(&Instruction::LocalGet(fv));
    b.ins(&Instruction::I64Load(at(fl.fields[0])));
    b.ins(&Instruction::LocalSet(tag));
    load_wrapped(&mut b, fv, fl.fields[1]);
    b.ins(&Instruction::LocalSet(pl));
    if let Some(w) = wait {
        b.ins(&Instruction::Else)
            .ins(&Instruction::LocalGet(w.frame))
            .ins(&Instruction::I64Load(at(0)))
            .ins(&Instruction::LocalSet(tag))
            .ins(&Instruction::LocalGet(w.frame))
            .load_addr(8)
            .ins(&Instruction::LocalSet(w.inner))
            .ins(&Instruction::End);
    }

    let variants: Vec<(usize, FnVal)> = (cx.reg.borrow().fnvals.iter())
        .enumerate()
        .filter(|(_, v)| v.sig == *sig_ty && (dsig.waits || !v.target.sig.waits))
        .map(|(i, v)| (i, v.clone()))
        .collect();
    let arm_ty = match (&dsig.ret, wait) {
        (Ret::Scalar(v), None) => BlockType::Result(*v),
        _ => BlockType::Empty,
    };
    for (i, v) in &variants {
        b.ins(&Instruction::LocalGet(tag));
        b.ins(&Instruction::I64Const(cx.tag(*i)));
        b.ins(&Instruction::I64Eq);
        b.ins(&Instruction::If(arm_ty));
        f.depth += 1;
        let tsig = &v.target.sig;
        // A waiting target starts on the first call and resumes on the others; one that does
        // not wait never leaves a frame, so only a first call reaches it.
        let resumes = wait.filter(|_| tsig.waits);
        if let Some(w) = resumes {
            b.ins(&Instruction::LocalGet(w.frame))
                .addr_eqz()
                .ins(&Instruction::If(BlockType::Empty));
            f.depth += 1;
        }
        // The capture block, copied into a frame slot so each capture has a `Place`.
        let cap_tys = v.target.sig.params[..v.target.ncaps].to_vec();
        let mut all: Vec<(Place, Type)> = Vec::new();
        if !cap_tys.is_empty() {
            let bl = f.cap_block(&cap_tys)?;
            let blk = b.alloc(bl.size, bl.align);
            b.slot(blk);
            b.ins(&Instruction::LocalGet(pl));
            b.copy_of(&bl);
            for (ci, ct) in cap_tys.iter().enumerate() {
                let at_off = blk + bl.fields[ci];
                let place = match cx.repr(ct, 0)? {
                    Repr::Scalar(vt) => {
                        let loc = b.local(vt);
                        b.ins(&Instruction::LocalGet(b.base()));
                        b.ins(&cx.load(ct, at_off));
                        b.ins(&Instruction::LocalSet(loc));
                        Place::Local(loc)
                    }
                    Repr::Agg(_) => Place::Slot(at_off),
                    Repr::Unit => return unsupported("a captured Unit value", 0),
                };
                all.push((place, ct.clone()));
            }
        }
        all.extend(args.iter().cloned());
        if let Some(w) = resumes {
            dispatch_resumable(m, cx, &mut f, &mut b, (sig_ty, dsig, tsig), &all, w, words)?;
            f.depth -= 1;
            b.ins(&Instruction::End);
            b.ins(&Instruction::Else);
            continue;
        }
        // An aggregate result is written through this function's destination.
        if let Some(d) = dest {
            b.ins(&Instruction::LocalGet(d));
        }
        // A target whose result is the signature's, part for part, leaves its parts on the
        // operand stack.
        let handed = matches!((&dsig.ret, &tsig.ret), (Ret::Words(a), Ret::Words(t)) if a == t)
            && matches!(
                layout::coerce_plan(&cx.sub(&tsig.ret_ty), &cx.sub(ret), &cx.types),
                layout::Rung::Identity | layout::Rung::FnRetag
            );
        f.words_wanted = handed;
        // Each value crosses at the target's parameter type, as an argument
        // does ([`Fn_::expr_as`]).
        let got = f.emit_call_with(m, &mut b, tsig, &all, None)?;
        match (&dsig.ret, cx.repr(&got, 0)?, words) {
            // The target's declared result may differ from the signature's, so it coerces.
            (Ret::Scalar(_), _, _) => f.coerce(m, &mut b, &got, ret, 0)?,
            (Ret::Words(fl), _, Some(first)) if handed => fl.set(&mut b, first),
            (Ret::Words(fl), Repr::Agg(_), Some(first)) => {
                f.coerce(m, &mut b, &got, ret, 0)?;
                let a = f.scratch(&mut b, cx.width.val(), 1);
                b.ins(&Instruction::LocalSet(a));
                fl.load(cx, &mut b, a);
                fl.set(&mut b, first);
            }
            (Ret::Out(l), Repr::Agg(_), _) => {
                f.coerce(m, &mut b, &got, ret, 0)?;
                b.copy_of(&l);
            }
            // A Unit-signature slot may hold a value-returning function; the result is dropped.
            (Ret::Unit, Repr::Scalar(_) | Repr::Agg(_), _) => {
                b.ins(&Instruction::Drop);
            }
            (Ret::Unit, Repr::Unit, _) => {}
            _ => return internal("a stored `fn` whose result shape is not its signature's", 0),
        }
        if let Some(w) = wait {
            if let Some(res) = w.res {
                b.ins(&Instruction::LocalSet(res));
            }
            b.addr(0).ins(&Instruction::LocalSet(w.st));
        }
        b.ins(&Instruction::Else);
    }
    // Unreachable: every tag comes from a registered construction.
    let msg = m.intern(&vyrn_frontend::trap::line(
        vyrn_frontend::trap::BAD_FN_VALUE,
    ));
    b.hole(msg.0);
    b.ins(&Instruction::Call(cx.rt.trap));
    b.ins(&Instruction::Unreachable);
    for _ in &variants {
        f.depth -= 1;
        b.ins(&Instruction::End);
    }
    if let Some(w) = wait {
        dispatch_settle(cx, &mut b, w, tag);
    }
    if let Some(res) = wait.and_then(|w| w.res) {
        b.ins(&Instruction::LocalGet(res));
    }
    if let (Some(first), Ret::Words(fl)) = (words, &dsig.ret) {
        for i in 0..fl.parts.len() as u32 {
            b.ins(&Instruction::LocalGet(first + i));
        }
    }
    if let Some(w) = wait {
        b.ins(&Instruction::LocalGet(w.st));
    }
    Ok(b)
}

/// The locals of a waiting type's dispatcher ([`lower_dispatcher`]).
#[derive(Clone, Copy)]
struct DispatchWait {
    /// The frame parameter: 0 on a first call, else the dispatcher's own block.
    frame: u32,
    /// The dispatcher's own block while its target waits.
    own: u32,
    /// The target's frame, read from the block on a resume.
    inner: u32,
    /// The target's status, then the dispatcher's.
    st: u32,
    /// A scalar result, held while the status settles.
    res: Option<u32>,
}

/// One arm of a waiting type's dispatcher for a target that waits: on a first call the
/// captures and arguments in `all` with frame 0, on a resume zeros and the target's frame.
/// The target's result is the signature's word for word, so it passes through; an aggregate
/// one is written through the caller's destination, which outlives the wait.
#[allow(clippy::too_many_arguments)]
fn dispatch_resumable(
    m: &mut Log,
    cx: &Cx<'_>,
    f: &mut Fn_<'_, '_>,
    b: &mut Frame,
    (sig_ty, dsig, tsig): (&Type, &Sig, &Sig),
    all: &[(Place, Type)],
    w: DispatchWait,
    words: Option<u32>,
) -> Result<(), String> {
    let Type::Fn(_, ret) = sig_ty else {
        return internal("a dispatcher for a non-function type", 0);
    };
    let (tp, mut tr) = cx.wasm_sig(tsig, 0)?;
    let (_, mut dr) = cx.wasm_sig(dsig, 0)?;
    (tr.pop(), dr.pop());
    let same = matches!(
        layout::coerce_plan(&cx.sub(&tsig.ret_ty), &cx.sub(ret), &cx.types),
        layout::Rung::Identity | layout::Rung::FnRetag
    ) && tr == dr
        && tsig.ret.out().map(|l| l.size) == dsig.ret.out().map(|l| l.size);
    let dropped = dr.is_empty() && dsig.ret.out().is_none() && tsig.ret.out().is_none();
    if !same && !dropped {
        return internal(
            "a waiting stored `fn` whose result differs from its type's",
            0,
        );
    }
    let land = |b: &mut Frame| {
        b.ins(&Instruction::LocalSet(w.st));
        match (w.res, &dsig.ret, words) {
            (Some(res), ..) => {
                b.ins(&Instruction::LocalSet(res));
            }
            (None, Ret::Words(fl), Some(first)) => fl.set(b, first),
            _ => {
                for _ in &tr {
                    b.ins(&Instruction::Drop);
                }
            }
        }
    };
    if tsig.ret.out().is_some() {
        b.ins(&Instruction::LocalGet(0));
    }
    for ((place, ty), p) in all.iter().zip(&tsig.params) {
        f.push_place(b, *place, ty, 0)?;
        f.coerce(m, b, ty, p, 0)?;
    }
    b.addr(0).ins(&Instruction::Call(tsig.index));
    land(b);
    b.ins(&Instruction::Else);
    for t in &tp[..tp.len() - 1] {
        b.ins(&zero(*t));
    }
    b.ins(&Instruction::LocalGet(w.inner))
        .ins(&Instruction::Call(tsig.index));
    land(b);
    Ok(())
}

/// Writes word `k` of the work table whose words start at the frame's `words`.
fn table_word(b: &mut Frame, words: u32, k: u32, value: impl FnOnce(&mut Frame)) {
    b.slot(words);
    value(b);
    b.ins(&Instruction::I64Store(at(8 * k)));
}

/// Settles a waiting type's dispatcher after its arm: while the target waits, the dispatcher's
/// block, made on a first call, holds the tag and the target's frame and is the status;
/// otherwise the status is the target's, and a resumed dispatcher frees its block.
fn dispatch_settle(cx: &Cx<'_>, b: &mut Frame, w: DispatchWait, tag: u32) {
    b.ins(&Instruction::LocalGet(w.st))
        .addr_waits()
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(w.frame))
        .addr_eqz()
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::I64Const(16))
        .ins(&Instruction::Call(cx.rt.malloc))
        .ins(&Instruction::LocalSet(w.own))
        .ins(&Instruction::LocalGet(w.own))
        .ins(&Instruction::LocalGet(tag))
        .ins(&Instruction::I64Store(at(0)))
        .ins(&Instruction::Else)
        .ins(&Instruction::LocalGet(w.frame))
        .ins(&Instruction::LocalSet(w.own))
        .ins(&Instruction::End)
        .ins(&Instruction::LocalGet(w.own))
        .ins(&Instruction::LocalGet(w.st))
        .store_addr(8)
        .ins(&Instruction::LocalGet(w.own))
        .ins(&Instruction::LocalSet(w.st))
        .ins(&Instruction::Else)
        .ins(&Instruction::LocalGet(w.frame))
        .addr_is_set()
        .ins(&Instruction::If(BlockType::Empty))
        .ins(&Instruction::LocalGet(w.frame))
        .ins(&Instruction::Call(cx.rt.free))
        .ins(&Instruction::End)
        .ins(&Instruction::End);
}

impl<'p> Fn_<'_, 'p> {
    /// Scratch local `n` of type `t`, taken on first use. Every use is a set followed by its
    /// reads, and a nested expression completes before the outer one touches scratch.
    fn scratch(&mut self, b: &mut Frame, t: ValType, n: u8) -> u32 {
        *self.scratch.entry((t, n)).or_insert_with(|| b.local(t))
    }

    fn emit_rel(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        p: Place,
        k: &Rel,
        line: usize,
    ) -> Result<(), String> {
        match k {
            Rel::Stream(elem) => {
                let elem = elem.clone();
                self.stream_release(m, b, p, &elem, line)
            }
            // `free` refuses a literal by its block header's class 0 ([`literal`]).
            Rel::Word => {
                match p {
                    Place::Local(l) => b.ins(&Instruction::LocalGet(l)),
                    _ => {
                        p.addr(b, 0)
                            .ok_or_else(|| defect("an Array with no place", line))?;
                        b.load_addr(0)
                    }
                };
                b.ins(&Instruction::Call(self.cx.rt.free));
                Ok(())
            }
            Rel::Buffers(offs) => {
                for &off in offs {
                    match p {
                        Place::Local(a) => b.ins(&Instruction::LocalGet(a)).load_addr(off),
                        _ => {
                            p.addr(b, off)
                                .ok_or_else(|| defect("an aggregate with no place", line))?;
                            b.load_addr(0)
                        }
                    };
                    b.ins(&Instruction::Call(self.cx.rt.free));
                }
                Ok(())
            }
            // The walk needs an address; an aggregate in a local is its address, and a
            // scalar in one is spilled to 8 static bytes of this site's own. The walk reads
            // the word before it calls anything, so a recursion through the site is safe. A
            // frame slot taken here overlapped a live `blackBox` map in langbench's lookup miss.
            Rel::Deep(ty, holes) => {
                let a = match (p, self.cx.repr(ty, line)?) {
                    (Place::Local(l), Repr::Scalar(_)) => {
                        let spill = m.reserve(8, 8);
                        b.hole(spill.0)
                            .ins(&Instruction::LocalGet(l))
                            .ins(&self.cx.store(ty, 0));
                        let a = b.addr_local();
                        b.hole(spill.0).ins(&Instruction::LocalSet(a));
                        a
                    }
                    _ => self.addr_local(b, p, 0),
                };
                let t = ty.clone();
                // The places a `consume` took; empty for most bindings.
                self.rel_holes = holes.clone();
                let r = self.rel_at(m, b, a, &t, line);
                self.rel_holes.clear();
                r
            }
            Rel::Call(f, ty) => self.release_call(m, b, f, ty, p, line),
        }
    }

    /// The signature of the one-parameter function `f` that `ty` declares,
    /// instantiated at `ty` where the impl is generic.
    fn declared_sig(
        &mut self,
        m: &mut Log,
        f: &str,
        ty: &Type,
        line: usize,
    ) -> Result<Sig, String> {
        // Inside a monomorphized instance `ty` names the instance's parameters.
        let sig = match self.cx.generics.get(f).copied() {
            Some(g) => self.generic_sig(m, g, &[self.cx.sub(ty).into_owned()], line)?,
            None => match self.cx.sigs.get(f) {
                Some(sig) => sig.clone(),
                None => return unsupported(&format!("the declared `{f}`"), line),
            },
        };
        match (sig.params.as_slice(), sig.modify.as_slice()) {
            ([_], [false]) => Ok(sig),
            _ => unsupported(&format!("the declared `{f}` at this signature"), line),
        }
    }

    /// Call the `release` a type declares (`impl Owned`) on the value at `p`, instantiated at
    /// `ty` where the impl is generic.
    fn release_call(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        f: &str,
        ty: &Type,
        p: Place,
        line: usize,
    ) -> Result<(), String> {
        let sig = self.declared_sig(m, f, ty, line)?;
        let param = sig.params[0].clone();
        self.push_place(b, p, ty, line)?;
        self.coerce(m, b, ty, &param, line)?;
        b.ins(&Instruction::Call(sig.index));
        Ok(())
    }

    /// Stores the scalar of type `t` on the stack into `place`.
    fn put_place(&self, b: &mut Frame, place: Place, t: &Type, line: usize) -> Result<(), String> {
        if let Place::Local(l) = place {
            b.ins(&Instruction::LocalSet(l));
            return Ok(());
        }
        let Repr::Scalar(v) = self.cx.repr(t, line)? else {
            return internal("a scalar store of an aggregate", line);
        };
        let x = b.local(v);
        b.ins(&Instruction::LocalSet(x));
        place
            .addr(b, 0)
            .ok_or_else(|| defect("a store into a place with no address", line))?;
        b.ins(&Instruction::LocalGet(x));
        b.ins(&self.cx.store(t, 0));
        Ok(())
    }

    /// Push the value of type `t` at `place`; an aggregate is pushed as its address.
    fn push_place(&self, b: &mut Frame, place: Place, t: &Type, line: usize) -> Result<(), String> {
        match place {
            Place::Local(l) => {
                b.ins(&Instruction::LocalGet(l));
            }
            Place::Slot(off) => {
                b.slot(off);
            }
            // A global scalar is loaded from memory.
            Place::Static(at) => {
                b.ins(&Instruction::I32Const(at as i32));
                if let Repr::Scalar(_) = self.cx.repr(t, line)? {
                    b.ins(&self.cx.load(t, 0));
                }
            }
            Place::Words(_) => return internal("the address of a value in locals", line),
        }
        Ok(())
    }

    /// Whether `own` gives `ty` an element-walking release rather than a buffer-only one.
    fn deep_row(&self, ty: &Type) -> bool {
        matches!(
            self.cx.world.ownership.proto.release_kind(ty),
            Some(DropKind::Deep(_))
        )
    }

    /// The release a value of `ty` bound at node `key` owes: [`Fn_::rel_for`]'s, or the buffer
    /// alone where `key` is a `for` whose elements all left through the loop variable
    /// ([`Cx::loop_buffer_only`]).
    fn rel_owed(&mut self, key: NodeId, ty: &Type, line: usize) -> Result<Option<Rel>, String> {
        if !self.cx.loop_buffer_only(key) {
            return self.rel_for(ty, line);
        }
        let t = self.cx.resolve(ty);
        Ok(match t.as_intrinsic() {
            Some((Intrinsic::ArrayN | Intrinsic::BoundedArray, ..)) => None,
            _ => Some(Rel::Word),
        })
    }

    /// How a value of `ty` is reclaimed, or `None` for one that owns no heap: the
    /// [`vyrn_frontend::declared::Owned::release_kind`] row plus `layout`'s byte offsets.
    /// A declared row is keyed by name, so it is asked of `ty`; every other row is asked of the
    /// resolved type, because a generic body's `Param` element always answers `Deep`.
    fn rel_for(&mut self, ty: &Type, line: usize) -> Result<Option<Rel>, String> {
        if let Some(DropKind::Release(f, _)) = self.cx.world.ownership.proto.release_kind(ty) {
            return Ok(Some(Rel::Call(f, ty.clone())));
        }
        let proto = &self.cx.world.ownership.proto;
        if (proto.released_whole(&self.cx.sub(ty), &|_| true)).is_some() {
            return Ok(Some(Rel::Deep(ty.clone(), Vec::new())));
        }
        let t = self.cx.resolve(ty);
        let bufs = |which: &[usize]| -> Result<Rel, String> {
            let l = self.cx.layout(&t, line)?;
            Ok(Rel::Buffers(which.iter().map(|i| l.fields[*i]).collect()))
        };
        Ok(match self.cx.world.ownership.proto.release_kind(&t) {
            Some(DropKind::Release(f, _)) => Some(Rel::Call(f, t.clone())),
            Some(DropKind::FreeArr) => Some(Rel::Word),
            Some(DropKind::FreeMap) => Some(bufs(&[map::KEYS, map::VALS, map::IDX])?),
            Some(DropKind::Deep(d)) => Some(Rel::Deep(d, Vec::new())),
            // A `Stream<T>` is released by the stream lowering; a row here would release it twice.
            Some(DropKind::CloseStream) | None => t.stream_of().cloned().map(Rel::Stream),
        })
    }

    /// The index of the release (or copy) of `ty`, reserved and queued on first request.
    /// The type is substituted here because the body is written later, under another instance.
    fn shape_fn(&self, m: &mut Log, walk: ShapeWalk, ty: &Type, line: usize) -> u32 {
        let ty = self.cx.sub(ty);
        let holes: &[String] = if walk == ShapeWalk::Rel {
            &self.rel_holes
        } else {
            &[]
        };
        let mut reg = self.cx.reg.borrow_mut();
        let s = &mut reg.shapes;
        let hash = hash_of((walk, &*ty, holes));
        if let Some((i, ..)) =
            (s.todo).find(hash, |(_, k, _)| k.0 == walk && k.1 == *ty && k.2 == holes)
        {
            return *i;
        }
        let index = m.func(Owner::Shape);
        s.todo
            .push((index, (walk, ty.into_owned(), holes.to_vec()), line));
        index
    }

    /// Release the heap the value at `a` holds, as a call to the type's [`Fn_::rel_body`]
    /// function. A declared release is called directly.
    fn rel_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        // A declared release runs instead of a field walk, which would skip its order and
        // side effects. A value with a hole was taken apart by the module that declares its
        // type, so the walk releases the parts left.
        let declared = self.cx.world.ownership.proto.release_kind(ty);
        if let (Some(DropKind::Release(f, _)), true) = (declared, self.rel_holes.is_empty()) {
            // `a` addresses the value; a scalar receiver (a `Task<T>`) crosses as the value.
            let at = match self.cx.repr(ty, line)? {
                Repr::Scalar(v) => {
                    let l = b.local(v);
                    b.ins(&Instruction::LocalGet(a)).ins(&self.cx.load(ty, 0));
                    b.ins(&Instruction::LocalSet(l));
                    l
                }
                _ => a,
            };
            return self.emit_rel(m, b, Place::Local(at), &Rel::Call(f, ty.clone()), line);
        }
        // A stream part closes as a stream binding does: its buffer and the
        // elements its cursor has not reached.
        if let Some(DropKind::CloseStream) = self.cx.world.ownership.proto.release_kind(ty) {
            let elem = (self.cx.resolve(ty).stream_of().cloned())
                .ok_or_else(|| defect("a stream release of no stream", line))?;
            self.rel_holes.clear();
            return self.stream_release_at(m, b, a, &elem, line);
        }
        if !self.owns_heap(ty) {
            self.rel_holes.clear();
            return Ok(());
        }
        let f = self.shape_fn(m, ShapeWalk::Rel, ty, line);
        // The holes are part of the shape key, so every later reader starts empty.
        self.rel_holes.clear();
        b.ins(&Instruction::LocalGet(a)).ins(&Instruction::Call(f));
        Ok(())
    }

    /// The fields of the record `ty` that own heap, with their offsets: what
    /// [`Fn_::copy_body`] copies and [`Fn_::rel_body`] frees. They stand by name. A release can
    /// run the program's own code, and memory order depends on how wide an address is.
    fn owning_fields(
        &self,
        rel: bool,
        ty: &Type,
        line: usize,
    ) -> Result<Vec<(u32, Field)>, String> {
        let l = self.cx.layout(ty, line)?;
        let fields =
            (self.cx.fields(ty)).ok_or_else(|| gap(&format!("the fields of `{ty}`"), line))?;
        let mut owning: Vec<_> = (fields.iter().enumerate())
            .filter(|(_, f)| self.owns_heap(&f.ty) || !rel && self.dups(&f.ty))
            .map(|(i, f)| (l.fields[i], f.clone()))
            .collect();
        owning.sort_by(|(_, f), (_, g)| f.name.cmp(&g.name));
        Ok(owning)
    }

    /// Per variant of the sum `ty` that has any, its tag, its name, and the payloads that own
    /// heap or ride in a box, as `(index, offset, type, word)`. A boxed payload is listed even
    /// when it owns nothing (`Option<Handle<Node>>`), so this and `own::owns_heap` must agree.
    /// [`Fn_::copy_body`] copies exactly these and, with `rel`, [`Fn_::rel_body`] frees them.
    /// A copy also visits a payload whose `impl Copy` it runs.
    #[allow(clippy::type_complexity)]
    fn owning_payloads(
        &self,
        rel: bool,
        ty: &Type,
        line: usize,
    ) -> Result<Vec<(i64, String, Vec<(usize, u32, Type, Word)>)>, String> {
        let l = self.cx.layout(ty, line)?;
        let mut out = Vec::new();
        for (tag, var) in self
            .cx
            .sum_vs(ty)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let mut slots = Vec::new();
            for (j, pty) in var.payload.iter().enumerate() {
                let w = self.word2(pty)?;
                if self.owns_heap(pty) || w == Word::Boxed || !rel && self.dups(pty) {
                    let off = l.fields[self.cx.payload_slot(&var.payload, j)];
                    slots.push((j, off, pty.clone(), w));
                }
            }
            if !slots.is_empty() {
                out.push((tag as i64, var.name, slots));
            }
        }
        Ok(out)
    }

    /// The release walk of `ty`, the mirror of [`Fn_::copy_body`] with `free` for `malloc`.
    /// It frees exactly the storage the copy allocates, so the two must agree on every shape.
    fn rel_body(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        holes: &[String],
        line: usize,
    ) -> Result<(), String> {
        // No region test here: `free` refuses an arena block by its class word, so the walk
        // frees every block and the arena keeps its own.
        let named = ty;
        let ty = &self.cx.represented(ty);
        match self.cx.resolve(ty) {
            // The elements first, then their buffer, which the walk still reads.
            ref arr_ty if arr_ty.array_of().is_some() && self.deep_row(&self.cx.resolve(ty)) => {
                let inner = arr_ty.array_of().expect("an array");
                let stride = self.stride(&inner, line)?;
                let (n, data) = (b.addr_local(), b.addr_local());
                let h = arr_word(b, a);
                arr_length(b, h);
                b.addr_of_i64();
                b.ins(&Instruction::LocalSet(n));
                arr_data(b, h);
                b.ins(&Instruction::LocalSet(data));
                self.each(m, b, ShapeWalk::Rel, data, n, stride, &inner, line)?;
                b.ins(&Instruction::LocalGet(h));
                b.ins(&Instruction::Call(self.cx.rt.free));
                Ok(())
            }
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => {
                self.bounded_each(m, b, ShapeWalk::Rel, a, ty, line)
            }
            // Two parallel buffers, elements first. String keys are released per entry; Int64
            // and packed keys go with their buffer.
            map_ty if map_ty.map_of().is_some() && self.deep_row(ty) => {
                let (kt, vt) = map_ty.map_of().expect("a map");
                let mk = self.map_key(&kt, line)?;
                let l = self.cx.layout(ty, line)?;
                let vstride = self.stride(&vt, line)?;
                let n = b.addr_local();
                self.map_settle(b, a, &l, mk.stride(self.cx.width), vstride as i32);
                load_wrapped(b, a, l.fields[map::LEN]);
                b.ins(&Instruction::LocalSet(n));
                for (col, stride, elem) in [
                    (map::KEYS, mk.stride(self.cx.width) as u32, (*kt).clone()),
                    (map::VALS, vstride, (*vt).clone()),
                ] {
                    let buf = b.addr_local();
                    b.ins(&Instruction::LocalGet(a));
                    b.load_addr(l.fields[col]);
                    b.ins(&Instruction::LocalSet(buf));
                    self.each(m, b, ShapeWalk::Rel, buf, n, stride, &elem, line)?;
                    b.ins(&Instruction::LocalGet(buf))
                        .ins(&Instruction::Call(self.cx.rt.free));
                }
                // The index holds positions, so it is freed and not walked.
                b.ins(&Instruction::LocalGet(a))
                    .load_addr(l.fields[map::IDX])
                    .ins(&Instruction::Call(self.cx.rt.free));
                Ok(())
            }
            Type::App(Head::Intrinsic(Intrinsic::Array | Intrinsic::Map), _) => {
                let offs = match self.rel_for(ty, line)? {
                    Some(Rel::Buffers(o)) => o,
                    Some(Rel::Word) => vec![0],
                    _ => return Ok(()),
                };
                for off in offs {
                    b.ins(&Instruction::LocalGet(a)).load_addr(off);
                    b.ins(&Instruction::Call(self.cx.rt.free));
                }
                Ok(())
            }
            Type::Record(_) => {
                for (off, f) in self.owning_fields(true, ty, line)? {
                    // A `consume` took this field, so another owner frees it.
                    if holes.iter().any(|h| *h == f.name) {
                        continue;
                    }
                    let p = b.addr_local();
                    b.ins(&Instruction::LocalGet(a));
                    b.addr(off);
                    b.addr_add();
                    b.ins(&Instruction::LocalSet(p));
                    self.rel_holes = vyrn_frontend::declared::holes_under(holes, &f.name);
                    self.rel_at(m, b, p, &f.ty, line)?;
                }
                Ok(())
            }
            // A fixed `[N x T]` is inline, so only its slots are released.
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), args) => {
                let (inner, n) = inline(&args, line)?;
                let stride = self.stride(inner, line)?;
                let count = b.addr_local();
                b.addr(n as u32);
                b.ins(&Instruction::LocalSet(count));
                self.each(m, b, ShapeWalk::Rel, a, count, stride, inner, line)
            }
            Type::Enum(_) => {
                // A case with its own release ends by it, unless its module took a part of it.
                let proto = &self.cx.world.ownership.proto;
                let cases = self.cases_that(named, |c| {
                    let k = ftypes::decl_name(c).unwrap_or_default();
                    proto.declares_release(c).is_some()
                        && !holes
                            .iter()
                            .any(|h| h.strip_prefix(k).is_some_and(|r| r.starts_with('.')))
                });
                for (tag, case) in &cases {
                    tag_eq(b, a, *tag as i64);
                    b.ins(&Instruction::If(BlockType::Empty));
                    self.depth += 1;
                    let (rec, _, boxes) = self.case_record(m, b, a, ty, *tag, case, line)?;
                    for at in boxes {
                        load_wrapped(b, a, at);
                        b.ins(&Instruction::Call(self.cx.rt.free));
                    }
                    self.rel_at(m, b, rec, case, line)?;
                    self.depth -= 1;
                    b.ins(&Instruction::End);
                }
                for (tag, name, slots) in self.owning_payloads(true, ty, line)? {
                    if cases.iter().any(|(t, _)| *t as i64 == tag) {
                        continue;
                    }
                    tag_eq(b, a, tag);
                    b.ins(&Instruction::If(BlockType::Empty));
                    self.depth += 1;
                    for (j, off, pty, w) in slots {
                        // A `consume` took the payload (`Elem.1`); its box is still the sum's.
                        let key = format!("{name}.{j}");
                        if holes.contains(&key) {
                            if w == Word::Boxed {
                                load_wrapped(b, a, off);
                                b.ins(&Instruction::Call(self.cx.rt.free));
                            }
                            continue;
                        }
                        self.rel_holes = vyrn_frontend::declared::holes_under(holes, &key);
                        self.rel_word(m, b, a, off, &pty, w, line)?;
                    }
                    self.depth -= 1;
                    b.ins(&Instruction::End);
                }
                Ok(())
            }
            // A stored `fn` value is `{ i64 tag, i64 captures }`; only the tag says what the
            // capture block holds, so [`lower_fnval_free`] releases it.
            Type::Fn(..) => {
                let l = self.cx.layout(ty, line)?;
                b.ins(&Instruction::LocalGet(a))
                    .ins(&Instruction::I64Load(at(l.fields[0])))
                    .ins(&Instruction::LocalGet(a))
                    .load_addr(l.fields[1])
                    .ins(&Instruction::Call(self.cx.fnval_free));
                Ok(())
            }
            // A handle names something another owner reclaims.
            _ => Ok(()),
        }
    }

    /// Release the map key or value at `a` before its slot is overwritten or shifted away,
    /// under the rule [`Fn_::replaced_releases`] states.
    fn rel_entry(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if self.replaced_releases(ty) {
            self.rel_at(m, b, a, ty, line)?;
        }
        Ok(())
    }

    /// Whether a displaced value of `ty` is released: every value that owns heap except a
    /// stream, whose consumer ends it. A declared `release` runs too (record `m7-box`).
    fn replaced_releases(&self, ty: &Type) -> bool {
        !matches!(
            self.cx.world.ownership.proto.release_kind(ty),
            None | Some(DropKind::CloseStream)
        )
    }

    /// Release the sum payload word at `a + off`, the mirror of [`Fn_::copy_word`]. A `String`
    /// rides in the word, and a payload of two words in both; any other is a pointer to a box.
    fn rel_word(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        off: u32,
        pty: &Type,
        w: Word,
        line: usize,
    ) -> Result<(), String> {
        match w {
            Word::Boxed => {
                let p = b.addr_local();
                load_wrapped(b, a, off);
                b.ins(&Instruction::LocalSet(p));
                self.rel_at(m, b, p, pty, line)?;
                b.ins(&Instruction::LocalGet(p))
                    .ins(&Instruction::Call(self.cx.rt.free));
                Ok(())
            }
            // An `Array` is in the word, and a `fn` value is two words: each is released where
            // it lies.
            Word::Direct | Word::Ext(_) | Word::Inline2 => {
                let p = self.addr_local(b, Place::Local(a), off);
                self.rel_at(m, b, p, pty, line)
            }
            _ => Ok(()),
        }
    }

    /// The address of `p` plus `off`, in a fresh local. A `Place::Local` must hold an
    /// aggregate's address, which [`Place::addr`] cannot answer.
    fn addr_local(&mut self, b: &mut Frame, p: Place, off: u32) -> u32 {
        match p {
            Place::Local(l) => Dest::Addr(l, off).addr(b, 0),
            _ => {
                p.addr(b, off);
            }
        }
        let a = b.addr_local();
        b.ins(&Instruction::LocalSet(a));
        a
    }

    /// Keep the value `k` bytes past the address in `a` before a store overwrites it, with its
    /// release, or `None` when displacing it releases nothing. [`Fn_::free_snap`] releases it
    /// after the store.
    /// The snapshot comes first because an aggregate is built destination-first; callers
    /// reach here only where the new value does not name the place
    /// ([`vyrn_frontend::ast::mentions_place`]).
    fn snap_at(
        &mut self,
        b: &mut Frame,
        a: u32,
        k: u32,
        ty: &Type,
        line: usize,
    ) -> Result<Option<(Place, Rel)>, String> {
        let Some(rel) = self.replaced_rel(ty, line)? else {
            return Ok(None);
        };
        let place = match self.cx.repr(ty, line)? {
            Repr::Agg(l) => {
                let at = b.alloc(l.size, l.align);
                b.slot(at);
                Dest::Addr(a, k).addr(b, 0);
                b.copy_of(&l);
                Place::Slot(at)
            }
            Repr::Scalar(v) => {
                let t = b.local(v);
                b.ins(&Instruction::LocalGet(a))
                    .ins(&self.cx.load(ty, k))
                    .ins(&Instruction::LocalSet(t));
                Place::Local(t)
            }
            Repr::Unit => return Ok(None),
        };
        Ok(Some((place, rel)))
    }

    /// [`Fn_::snap_at`] for a scalar local, which has no address.
    fn snap_word(
        &mut self,
        b: &mut Frame,
        l: u32,
        v: ValType,
        ty: &Type,
        line: usize,
    ) -> Result<Option<(Place, Rel)>, String> {
        let Some(rel) = self.replaced_rel(ty, line)? else {
            return Ok(None);
        };
        let t = b.local(v);
        b.ins(&Instruction::LocalGet(l))
            .ins(&Instruction::LocalSet(t));
        Ok(Some((Place::Local(t), rel)))
    }

    fn replaced_rel(&mut self, ty: &Type, line: usize) -> Result<Option<Rel>, String> {
        if !self.replaced_releases(ty) {
            return Ok(None);
        }
        self.rel_for(ty, line)
    }

    fn free_snap(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        snap: Option<(Place, Rel)>,
        line: usize,
    ) -> Result<(), String> {
        match snap {
            Some((p, rel)) => self.emit_rel(m, b, p, &rel, line),
            None => Ok(()),
        }
    }

    /// Push a region scope: trap past `REGION_MAX`, the bound every engine shares, else bump
    /// the counter and keep the arena's mark, or for a region that holds an `await` in a frame
    /// that waits, the arena outside it. The local is fresh because every region open at an
    /// exit edge needs its own ([`Fn_::exit_regions_above`]).
    ///
    /// A resume enters a region that holds its point through here too: the counter goes back
    /// up, and the region's own arena, which the suspension left in the local, comes back.
    fn region_enter(&mut self, b: &mut Frame, waits: bool) -> Result<(), String> {
        let sp = self.cx.rt.region_sp;
        b.addr(sp).ins(&Instruction::I32Load(word()));
        // The bytes above the count name the open allocator's buffer.
        if self.cx.sigs.contains_key(PLACES_ALLOCATE) {
            b.ins(&Instruction::I32Const(255)).ins(&Instruction::I32And);
        }
        b.ins(&Instruction::I32Const(REGION_MAX as i32))
            .ins(&Instruction::I32GeU)
            .ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.trap_row(b, vyrn_frontend::trap::Rule::RegionDepth, None);
        self.depth -= 1;
        b.ins(&Instruction::End);
        self.region_bump(b, 1);
        let region = match (waits, self.resume) {
            (false, _) | (true, None) => {
                let mark = b.addr_local();
                b.ins(&Instruction::Call(self.cx.rt.region_enter))
                    .ins(&Instruction::LocalSet(mark));
                Region::Mark(mark)
            }
            (true, Some(r)) => {
                let outer = b.local(ValType::I64);
                b.ins(&Instruction::LocalGet(outer))
                    .ins(&Instruction::I64Const(0))
                    .ins(&Instruction::LocalGet(r.at))
                    .ins(&Instruction::Select)
                    .ins(&Instruction::Call(self.cx.task("regionSwap", 0)?))
                    .ins(&Instruction::LocalSet(outer));
                Region::Own(outer)
            }
        };
        self.regions.push(region);
        Ok(())
    }

    /// Notes the region the row before a [`Memory::Placed`] block opened.
    fn region_placed(&mut self, b: &mut Frame, before: &[St]) -> Result<(), String> {
        let Some(St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        }) = before.last()
        else {
            return internal("a region with an allocator and no `open` before it", 0);
        };
        let Some((Arg::Val(Val::Name(a)), _)) = args.first() else {
            return internal("a region's allocator that is no name", 0);
        };
        let word = b.addr_local();
        b.addr(self.cx.rt.region_sp)
            .load_addr(0)
            .ins(&Instruction::LocalSet(word));
        self.regions.push(Region::Placed(word, *a));
        Ok(())
    }

    /// Pop a region scope: free its arena back to the mark [`Fn_::region_enter`] took, or free
    /// its own arena and make the one outside it current. Stack-neutral, so a return value may
    /// sit on the operand stack.
    ///
    /// Routing is lexical ([`Fn_::arena_route`]), not by open region depth: depth would put a
    /// callee's `String` or a global's `Array` buffer in the arena, freed under a live binding.
    fn region_exit(&self, b: &mut Frame, region: Region) -> Result<(), String> {
        match region {
            Region::Mark(mark) => b
                .ins(&Instruction::LocalGet(mark))
                .ins(&Instruction::Call(self.cx.rt.region_exit)),
            Region::Own(outer) => b
                .ins(&Instruction::LocalGet(outer))
                .ins(&Instruction::Call(self.cx.task("regionClose", 0)?)),
            Region::Placed(word, _) => {
                b.ins(&Instruction::LocalGet(word))
                    .ins(&Instruction::Call(self.cx.places(PLACES_CLOSE)?));
                return Ok(());
            }
        };
        self.region_bump(b, -1);
        Ok(())
    }

    /// Makes the arena outside each region open here current, innermost first, and takes each
    /// off the counter: the frame suspends. Every region open at a point holds it, so each has
    /// its own arena, and the resume swaps it back ([`Fn_::region_enter`]).
    fn regions_suspend(&self, b: &mut Frame, line: usize) -> Result<(), String> {
        for region in self.regions.iter().rev() {
            let Region::Own(outer) = *region else {
                return unsupported("a suspension inside a region that holds no `await`", line);
            };
            b.ins(&Instruction::LocalGet(outer))
                .ins(&Instruction::Call(self.cx.task("regionSwap", line)?))
                .ins(&Instruction::LocalSet(outer));
            self.region_bump(b, -1);
        }
        Ok(())
    }

    /// `stringFromBytes(b)`: the bytes checked by `std/text`'s `stringFault`, then copied into
    /// a fresh `String`, as a `Result<String, String>` written through a slot allocated here.
    fn string_from_bytes(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let ty = Type::result(Type::string(), Type::string());
        let Repr::Agg(l) = self.cx.repr(&ty, line)? else {
            return internal("`stringFromBytes` returning a non-aggregate", line);
        };
        // Typed by position, so a literal like `['h', 'i']` or `[]` is bytes.
        let bytes = Type::array(Type::IntN {
            bits: 8,
            signed: false,
        });
        self.core_arg(m, b, "stringFromBytes", args, 0, Some(&bytes), line)?;
        let src = self.scratch(b, self.cx.width.val(), 0);
        b.ins(&Instruction::LocalSet(src));
        let off = b.alloc(l.size, l.align);
        self.str_from_bytes(b, off, src, line)?;
        b.slot(off);
        Ok(ty)
    }

    /// `std/arrays/fixed`'s `concat(x, y)`: a slot of its own holding the elements of `x`, then those
    /// of `y`. Both operands are consumed, so their bytes move and neither is released.
    fn concat(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        x: &Val,
        y: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let (xt, yt) = (self.core_ty(x, &Type::Int), self.core_ty(y, &Type::Int));
        let (xr, yr) = (self.cx.resolve(&xt), self.cx.resolve(&yt));
        let (Some((Intrinsic::ArrayN, inner, n)), Some((Intrinsic::ArrayN, _, k))) =
            (xr.as_inline(), yr.as_inline())
        else {
            return unsupported(&format!("`concat` of `{xt}` and `{yt}`"), line);
        };
        let ty = Type::inline(Intrinsic::ArrayN, inner.clone(), n + k);
        let l = self.cx.layout(&ty, line)?;
        let off = b.alloc(l.size, l.align);
        let mut at = off;
        // An empty operand has no bytes to move, and a name holds no effect to run.
        for (v, t, len) in [(x, &xt, n), (y, &yt, k)].into_iter().filter(|p| p.2 > 0) {
            let bytes = self.extent(inner, len, line)?;
            b.slot(at);
            self.core_val(m, b, v, t, line)?;
            b.copy(bytes);
            at += bytes;
        }
        b.slot(off);
        Ok(ty)
    }

    /// `filled(x)`: an inline array with a copy of `x` as each element, in a slot of the call's own.
    /// Each copy of bytes doubles what is there.
    fn filled(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        x: &Val,
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let Some(ty) = ret.map(|t| self.cx.resolve(t)) else {
            return internal("a filled array the checker did not type", line);
        };
        let Some((Intrinsic::ArrayN, inner, n)) = ty.as_inline() else {
            return internal("a `filled` that is no fixed array", line);
        };
        let l = self.cx.layout(&ty, line)?;
        let off = b.alloc(l.size, l.align);
        let (all, mut done) = (self.extent(inner, n, line)?, self.stride(inner, line)?);
        if n > 0 {
            self.fixed_elems(m, b, Dest::Slot(off), inner, std::slice::from_ref(x), line)?;
        }
        while done < all {
            let more = done.min(all - done);
            b.slot(off + done);
            b.slot(off);
            b.copy(more);
            done += more;
        }
        if self.dups(&ty) {
            let at = b.addr_local();
            b.slot(off);
            b.ins(&Instruction::LocalSet(at));
            self.copy_at(m, b, at, &ty, line)?;
        }
        b.slot(off);
        Ok(ty)
    }

    /// `bytes(s)` and `bytes(s, start, end)`: a call to `std/runtime`'s `bytesOf`, which copies.
    /// The one-argument form is the range `0..s.byteLength`. `row` is the three-argument form's
    /// check, which runs here before the copy; `None` when a pass proved it.
    fn bytes_of(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        row: Option<Check>,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let ty = Type::array(Type::IntN {
            bits: 8,
            signed: false,
        });
        self.str_range(m, b, "bytes", row, args, line)?;
        b.ins(&Instruction::Call(self.cx.rt.bytes_of));
        Ok(ty)
    }

    /// `stringOf(s, start, end)`: `std/runtime`'s `strOf` after the range check `row`, which
    /// is `bytes`'s, writing the `Option<String>` into a slot allocated here.
    fn string_of(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        row: Option<Check>,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let ty = Type::option(Type::string());
        let Repr::Agg(l) = self.cx.repr(&ty, line)? else {
            return internal("`stringOf` returning a non-aggregate", line);
        };
        let off = b.alloc(l.size, l.align);
        self.str_range(m, b, "stringOf", row, args, line)?;
        b.ins(&Instruction::Call(self.cx.rt.str_of));
        let Ok(ret @ Ret::Words(_)) = self.cx.ret(&Type::option(Type::Int), line) else {
            return internal("a `strOf` result that is not two words", line);
        };
        self.landed(b, &ret, Dest::Slot(off));
        b.slot(off);
        Ok(ty)
    }

    /// Leaves a String's address and a byte range on the stack: `0..s.byteLength` for one
    /// argument, else `start` and `end` after `row`, the range check; `None` when a pass
    /// proved it.
    fn str_range(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        row: Option<Check>,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<(), String> {
        self.core_arg(m, b, callee, args, 0, Some(&Type::string()), line)?;
        let s = b.addr_local();
        b.ins(&Instruction::LocalTee(s));
        let len = |b: &mut Frame| {
            b.ins(&Instruction::LocalGet(s));
            str_len(b);
        };
        if args.len() == 1 {
            b.ins(&Instruction::I64Const(0));
            len(b);
        } else {
            let (from, to) = (b.local(ValType::I64), b.local(ValType::I64));
            self.core_arg(m, b, callee, args, 1, Some(&Type::Int), line)?;
            b.ins(&Instruction::LocalSet(from));
            self.core_arg(m, b, callee, args, 2, Some(&Type::Int), line)?;
            b.ins(&Instruction::LocalSet(to));
            if let Some(row) = row {
                // A range below zero or out of order traps at `from`, one past the string's end at `to`.
                b.ins(&Instruction::LocalGet(from));
                b.ins(&Instruction::I64Const(0));
                b.ins(&Instruction::I64LtS);
                b.ins(&Instruction::LocalGet(to));
                b.ins(&Instruction::LocalGet(from));
                b.ins(&Instruction::I64LtS);
                b.ins(&Instruction::I32Or);
                b.ins(&Instruction::If(BlockType::Empty));
                self.depth += 1;
                self.check_trap(m, b, &row, Some(from));
                self.depth -= 1;
                b.ins(&Instruction::End);
                b.ins(&Instruction::LocalGet(to));
                len(b);
                b.ins(&Instruction::I64GtS);
                b.ins(&Instruction::If(BlockType::Empty));
                self.depth += 1;
                self.check_trap(m, b, &row, Some(to));
                self.depth -= 1;
                b.ins(&Instruction::End);
            }
            b.ins(&Instruction::LocalGet(from));
            b.ins(&Instruction::LocalGet(to));
        }
        Ok(())
    }

    /// Call `std/runtime`'s `strFromBytes` for the `Array<UInt8>` whose word is at the address in local `src`, writing
    /// the `Result<String, String>` into the frame slot at `dest`. The whole argument list,
    /// including `stringFault`'s answer, is built here, so no caller can miss one.
    fn str_from_bytes(
        &mut self,
        b: &mut Frame,
        dest: u32,
        src: u32,
        line: usize,
    ) -> Result<(), String> {
        let check = vyrn_frontend::loader::STRING_FAULT;
        let Some(check_idx) = self.cx.sigs.get(check).map(|s| s.index) else {
            // The loader injects `std/text` for these builtins; this means no std root.
            return unsupported(
                "`stringFromBytes` with no `std/text` in the link (its check is Vyrn)",
                line,
            );
        };
        let fault = self.scratch(b, self.cx.width.val(), 1);
        b.ins(&Instruction::LocalGet(src));
        b.ins(&Instruction::Call(check_idx));
        b.addr_of_i64();
        b.ins(&Instruction::LocalSet(fault));
        arr_data(b, src);
        arr_length(b, src);
        b.addr_of_i64();
        b.ins(&Instruction::LocalGet(fault));
        b.addr(self.cx.rt.butf8)
            .ins(&Instruction::Call(self.cx.rt.str_from_bytes));
        let Ok(ret @ Ret::Words(_)) = self.cx.ret(&Type::result(Type::Int, Type::Int), line) else {
            return internal("a `strFromBytes` result that is not two words", line);
        };
        self.landed(b, &ret, Dest::Slot(dest));
        Ok(())
    }

    /// Inside a `region`, raise (`on`) or lower (`!on`) `std/runtime`'s arena flag around a call
    /// that allocates a `String`. `strNew` reads the flag; `malloc` never does.
    ///
    /// Stack-neutral. The window covers the whole call, so a `String` the callee makes on the
    /// way is the arena's too; none of these callees runs user code, so it cannot escape.
    /// The call sites are `rt.concat`, [`Fn_::str_join`], [`Fn_::str_dup`] and `rt.int_str`. They must stay equal
    /// to `Gen::str_alloc`'s, or the two backends own a block differently.
    fn arena_route(&mut self, b: &mut Frame, on: bool) {
        if matches!(self.regions.last(), Some(Region::Mark(_) | Region::Own(_))) {
            b.addr(STATICS_LIMIT)
                .ins(&Instruction::I32Const(i32::from(on)))
                .ins(&Instruction::I32Store(word_at(arena_on(self.cx.width))));
        }
    }

    /// Leaves a region without freeing its blocks, for a `return` or `?` that carries one out.
    /// A region without an `await` moves only the nesting counter, so the frame's other blocks
    /// leak; one with an arena of its own hands its chunks to the arena outside it.
    fn region_pop(&self, b: &mut Frame, region: Region) -> Result<(), String> {
        // A block of an allocator's region outlives it, so every edge closes it alike.
        if let Region::Placed(..) = region {
            return self.region_exit(b, region);
        }
        if let Region::Own(outer) = region {
            b.ins(&Instruction::LocalGet(outer))
                .ins(&Instruction::Call(self.cx.task("regionCarry", 0)?));
        }
        self.region_bump(b, -1);
        Ok(())
    }

    fn region_bump(&self, b: &mut Frame, by: i32) {
        let sp = self.cx.rt.region_sp;
        b.addr(sp)
            .addr(sp)
            .ins(&Instruction::I32Load(word()))
            .ins(&Instruction::I32Const(by))
            .ins(&Instruction::I32Add)
            .ins(&Instruction::I32Store(word()));
    }

    /// Closes every region scope open past `depth`. `frees` is false on the edge that hands a
    /// block out ([`Fn_::region_pop`]).
    fn exit_regions_above(&self, b: &mut Frame, depth: usize, frees: bool) -> Result<(), String> {
        for &region in self.regions[depth..].iter().rev() {
            match frees {
                true => self.region_exit(b, region)?,
                false => self.region_pop(b, region)?,
            }
        }
        Ok(())
    }

    /// `br` distance to a block that was opened when `depth` had the given value.
    fn br_to(&self, opened: u32) -> u32 {
        self.depth - opened - 1
    }

    fn lookup(&self, name: &str, line: usize) -> Result<(Place, Type), String> {
        self.scope
            .iter()
            .rev()
            .find(|(n, _, _)| n == name)
            .map(|(_, p, t)| (*p, t.clone()))
            // Globals come after every scope frame, so a local shadows a global.
            .or_else(|| self.cx.globals.get(name).cloned())
            .ok_or_else(|| defect(&format!("the name `{name}` (not a local)"), line))
    }

    /// The module state the core names `name` ([`vyrn_frontend::core::Place::Global`]),
    /// which no local shadows.
    fn global(&self, name: &str, line: usize) -> Result<(Place, Type), String> {
        (self.cx.globals.get(name).cloned())
            .ok_or_else(|| gap(&format!("the module state `{name}`"), line))
    }

    fn place_for(&mut self, b: &mut Frame, r: &Repr, line: usize) -> Result<Place, String> {
        Ok(match r {
            Repr::Scalar(v) => Place::Local(b.local(*v)),
            Repr::Agg(l) => Place::Slot(b.alloc(l.size, l.align)),
            Repr::Unit => return unsupported("a binding of a Unit value", line),
        })
    }

    fn field_of(&self, ty: &Type, field: &str, line: usize) -> Result<(u32, Type), String> {
        // The case of a union and its words, and an element of a fixed array, as a caller that
        // copies a value cell by cell names them
        // (`vyrn_lower::verdict::cells`).
        if let Some(cell) = vyrn_lower::verdict::cell_of(field) {
            return Ok((8 * cell as u32, Type::Int));
        }
        if let Some(k) = vyrn_lower::verdict::item_of(field) {
            let (elem, _) = vyrn_lower::verdict::fixed(ty, self.cx.types)
                .ok_or_else(|| defect(&format!("an element of `{ty}`"), line))?;
            return Ok((k as u32 * self.stride(&elem, line)?, elem));
        }
        let fs = self
            .cx
            .fields(ty)
            .ok_or_else(|| defect(&format!("a field of the non-record type `{ty}`"), line))?;
        let i = fs
            .iter()
            .position(|f| f.name == field)
            .ok_or_else(|| gap(&format!("the field `{field}`"), line))?;
        let l = self.cx.layout(ty, line)?;
        Ok((l.fields[i], fs[i].ty.clone()))
    }

    /// Converts the value on the stack from `from` to `to` by the rung [`layout::coerce_plan`]
    /// picks. Every flow site reaches here: a typed `let`, an assignment, a field or element
    /// store, a call argument, a return, a join arm, an enum payload. The plan owns the rung
    /// order; this is one arm per rung.
    fn coerce(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        from: &Type,
        to: &Type,
        line: usize,
    ) -> Result<(), String> {
        // Substituted, not resolved: a declared name must survive to the plan, but a `Param`
        // must not, or `T = Age` would silently skip `Age`'s validation.
        let (from, to) = (&self.cx.sub(from), &self.cx.sub(to));
        let rung = layout::coerce_plan(from, to, &self.cx.types);
        crate::observe::note_rung(from, to, rung);
        match rung {
            // A `Never` comes from a `panic` that ended in `unreachable`; the polymorphic stack
            // satisfies `to`.
            layout::Rung::Never => Ok(()),
            layout::Rung::Validate => {
                let Some(decl) = crate::validation_required(from, to, &self.cx.types).cloned()
                else {
                    return Err(crate::plan_disagrees(from, to, rung));
                };
                // The predicate reads the base's representation. The recursion ends because a
                // base is one step nearer a builtin than the name it backs.
                self.coerce(m, b, from, &self.cx.resolve(to), line)?;
                self.emit_validation(m, b, &decl, to, line)
            }
            // Widening reads the source's signedness; narrowing renormalizes into the target's.
            layout::Rung::Resize => {
                let (Some(f), Some(t)) = (
                    Num::of(&self.cx.resolve(from)),
                    Num::of(&self.cx.resolve(to)),
                ) else {
                    return Err(crate::plan_disagrees(from, to, rung));
                };
                match (f == t, f.wide(), t.wide()) {
                    (true, ..) => {}
                    (_, false, true) => widen(b, f),
                    (_, true, false) => {
                        b.ins(&Instruction::I32WrapI64);
                        renorm(b, t);
                    }
                    // Both `i64`: only the signedness changes.
                    (_, true, true) => {}
                    // Both `i32`: only the target's normalization is owed.
                    (_, false, false) => renorm(b, t),
                }
                Ok(())
            }
            // Int to float, float to int, and between float widths. `trunc_sat`, not `trunc`,
            // because plain `trunc` traps out of range and the interpreter saturates (Rust `as`).
            // Float to a sized int saturates to 64 bits and then narrows, as the interpreter
            // does: `Int8(1e10)` is 0 that way and -1 through an `i32`.
            layout::Rung::FloatCross => {
                let (fr, tr) = (self.cx.resolve(from), self.cx.resolve(to));
                let flt = |t: &Type| match t {
                    Type::Float => Some(true),
                    Type::Float32 => Some(false),
                    _ => None,
                };
                match (Num::of(&fr), flt(&fr), Num::of(&tr), flt(&tr)) {
                    (Some(f), _, _, Some(wide)) => {
                        widen(b, f);
                        b.ins(match (wide, f.signed) {
                            (true, true) => &Instruction::F64ConvertI64S,
                            (true, false) => &Instruction::F64ConvertI64U,
                            (false, true) => &Instruction::F32ConvertI64S,
                            (false, false) => &Instruction::F32ConvertI64U,
                        });
                        Ok(())
                    }
                    (_, Some(wide), Some(t), _) => {
                        b.ins(match (wide, t.signed) {
                            (true, true) => &Instruction::I64TruncSatF64S,
                            (true, false) => &Instruction::I64TruncSatF64U,
                            (false, true) => &Instruction::I64TruncSatF32S,
                            (false, false) => &Instruction::I64TruncSatF32U,
                        });
                        if !t.wide() {
                            b.ins(&Instruction::I32WrapI64);
                            renorm(b, t);
                        }
                        Ok(())
                    }
                    (_, Some(f), _, Some(t)) if f != t => {
                        b.ins(if f {
                            &Instruction::F32DemoteF64
                        } else {
                            &Instruction::F64PromoteF32
                        });
                        Ok(())
                    }
                    _ => Err(crate::plan_disagrees(from, to, rung)),
                }
            }
            // Every `fn` spelling shares the `{ i64, i64 }` shape.
            layout::Rung::FnRetag => Ok(()),
            // Only a pair whose elements share a shape lowers here.
            layout::Rung::Elementwise => {
                if self.cx.shape(from) == self.cx.shape(to) {
                    return Ok(());
                }
                unsupported(
                    &format!("an element-wise conversion from `{from}` to `{to}`"),
                    line,
                )
            }
            // A fixed `[N x T]` literal into an `Array<T>`, the growable triple.
            layout::Rung::Heapify => {
                let from_ty = self.cx.resolve(from);
                let Some((Intrinsic::ArrayN, inner, n)) = from_ty.as_inline() else {
                    return Err(crate::plan_disagrees(from, to, rung));
                };
                self.heapify(b, inner, n, line)
            }
            // A literal into a `BoundedArray<T, N>`. The checker proved `len <= N`.
            layout::Rung::Inline => {
                let (from_ty, to_ty) = (self.cx.resolve(from), self.cx.resolve(to));
                let (Some((Intrinsic::ArrayN, inner, len)), Some((Intrinsic::BoundedArray, ..))) =
                    (from_ty.as_inline(), to_ty.as_inline())
                else {
                    return Err(crate::plan_disagrees(from, to, rung));
                };
                self.bounded_from_fixed(b, inner, len, to, line)
            }
            layout::Rung::Identity => Ok(()),
            // Record width subtyping. A rebuild rather than a prefix copy, because the two
            // field orders need not agree.
            layout::Rung::Rebuild => {
                let (got, want) = (from, to);
                let (Some(ff), Some(tf)) = (self.cx.fields(got), self.cx.fields(want)) else {
                    return Err(crate::plan_disagrees(from, to, rung));
                };
                let src = self.scratch(b, self.cx.width.val(), 0);
                b.ins(&Instruction::LocalSet(src));
                let l = self.cx.repr(want, line)?;
                let Repr::Agg(dl) = &l else {
                    return internal("a record that is not an aggregate", line);
                };
                let off = b.alloc(dl.size, dl.align);
                let sl = self.cx.layout(got, line)?;
                for (i, f) in tf.iter().enumerate() {
                    let j = ff
                        .iter()
                        .position(|g| g.name == f.name)
                        .ok_or_else(|| gap(&format!("the field `{}`", f.name), line))?;
                    if self.cx.shape(&ff[j].ty) != self.cx.shape(&f.ty) {
                        return unsupported(
                            "a record conversion that changes a field's shape",
                            line,
                        );
                    }
                    match self.cx.repr(&f.ty, line)? {
                        Repr::Scalar(_) => {
                            b.ins(&Instruction::LocalGet(b.base()));
                            b.ins(&Instruction::LocalGet(src));
                            b.ins(&self.cx.load(&f.ty, sl.fields[j]));
                            b.ins(&self.cx.store(&f.ty, off + dl.fields[i]));
                        }
                        Repr::Agg(fl) => {
                            b.slot(off + dl.fields[i]);
                            b.ins(&Instruction::LocalGet(src));
                            b.offset(sl.fields[j]);
                            b.copy_of(&fl);
                        }
                        Repr::Unit => return unsupported("a Unit field", line),
                    }
                }
                b.slot(off);
                Ok(())
            }
            layout::Rung::Case => self.view_case(b, from, to, line),
            // The tag is at offset 0 and the slots follow, so the shared bytes are a
            // prefix: zero the destination, copy the prefix, then renumber the tag.
            layout::Rung::Reshape | layout::Rung::Retag => {
                let src = self.scratch(b, self.cx.width.val(), 0);
                b.ins(&Instruction::LocalSet(src));
                let (_, off, dl) = self.zeroed_sum(b, from, to, rung, line)?;
                let sl = self.cx.layout(from, line)?;
                b.slot(off);
                b.ins(&Instruction::LocalGet(src));
                b.copy(dl.size.min(sl.size));
                if rung == layout::Rung::Retag {
                    let (had, has) = (self.cx.sum_vs(from), self.cx.sum_vs(to));
                    let (had, has) = (had.unwrap_or_default(), has.unwrap_or_default());
                    b.ins(&Instruction::LocalGet(b.base()));
                    b.ins(&Instruction::I64Const(0));
                    for (i, v) in had.iter().enumerate() {
                        let tag = has.iter().position(|w| w.name == v.name);
                        let tag = tag.ok_or_else(|| crate::plan_disagrees(from, to, rung))?;
                        b.ins(&Instruction::I64Const(tag as i64));
                        b.ins(&Instruction::LocalGet(src));
                        b.ins(&Instruction::I64Load(at(sl.fields[0])));
                        b.ins(&Instruction::I64Const(i as i64));
                        b.ins(&Instruction::I64Ne);
                        b.ins(&Instruction::Select);
                    }
                    b.ins(&Instruction::I64Store(at(off + dl.fields[0])));
                }
                b.slot(off);
                Ok(())
            }
            layout::Rung::Refuse => {
                unsupported(&format!("a conversion from `{from}` to `{to}`"), line)
            }
        }
    }

    /// The borrowed record on the stack as a case of the union `to`: the tag, then
    /// each stored field's payload words. A field wider than its words is read where
    /// the record holds it: the view frees no box.
    fn view_case(
        &mut self,
        b: &mut Frame,
        from: &Type,
        to: &Type,
        line: usize,
    ) -> Result<(), String> {
        let src = self.scratch(b, self.cx.width.val(), 0);
        let any = vyrn_frontend::any::case(from, to, &self.cx.types).is_some();
        match self.cx.repr(from, line)? {
            // Only an `any P` holds a value that is no record: it is read in a slot.
            Repr::Scalar(v) => {
                let value = self.scratch(b, v, 0);
                b.ins(&Instruction::LocalSet(value));
                let l = self.cx.layout(from, line)?;
                let at = b.alloc(l.size, l.align);
                b.ins(&Instruction::LocalGet(b.base()));
                b.ins(&Instruction::LocalGet(value));
                b.ins(&self.cx.store(from, at));
                b.slot(at);
            }
            Repr::Agg(_) | Repr::Unit => {}
        }
        b.ins(&Instruction::LocalSet(src));
        let (tag, off, dl) = self.zeroed_sum(b, from, to, layout::Rung::Case, line)?;
        // The case of an `any P` holds the value whole, at its start.
        let value = Field {
            name: vyrn_frontend::any::VALUE.into(),
            ty: from.clone(),
            placed: false,
        };
        let (offsets, all) = match any {
            true => (vec![0], Arc::from([value.clone()])),
            false => {
                let offsets = self.cx.layout(from, line)?.fields.to_vec();
                (offsets, self.cx.fields(from).unwrap_or_default())
            }
        };
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Const(tag as i64));
        b.ins(&Instruction::I64Store(at(off + dl.fields[0])));
        let stored = match any {
            true => vec![value],
            false => ftypes::case_fields(from, &self.cx.types),
        };
        let payload: Vec<Type> = stored.iter().map(|f| f.ty.clone()).collect();
        for (i, f) in stored.iter().enumerate() {
            let j = all.iter().position(|g| g.name == f.name);
            let held =
                offsets[j.ok_or_else(|| crate::plan_disagrees(from, to, layout::Rung::Case))?];
            let word = off + dl.fields[self.cx.payload_slot(&payload, i)];
            let addr = |b: &mut Frame| {
                b.ins(&Instruction::LocalGet(src));
                b.addr(held);
                b.addr_add();
            };
            match self.word2(&f.ty)? {
                // The slot is zeros already.
                Word::Void => continue,
                Word::Inline2 => {
                    b.slot(word);
                    addr(b);
                    b.copy_of(&*self.cx.layout(&f.ty, line)?);
                    continue;
                }
                Word::Boxed => {
                    b.ins(&Instruction::LocalGet(b.base()));
                    addr(b);
                    b.i64_of_addr();
                }
                _ => {
                    b.ins(&Instruction::LocalGet(b.base()));
                    b.ins(&Instruction::LocalGet(src));
                    b.ins(&self.cx.load(&f.ty, held));
                    self.encode_word2(b, &f.ty, line)?;
                }
            }
            b.ins(&Instruction::I64Store(at(word)));
        }
        b.slot(off);
        Ok(())
    }

    /// A frame slot of zeros for the sum `to`, its offset and layout, with the
    /// tag of the case `from` names, 0 where `from` is no record.
    fn zeroed_sum(
        &mut self,
        b: &mut Frame,
        from: &Type,
        to: &Type,
        rung: layout::Rung,
        line: usize,
    ) -> Result<(usize, u32, std::sync::Arc<Layout>), String> {
        let any = vyrn_frontend::any::case(from, to, &self.cx.types);
        let tag = match (rung, any.as_deref().or(ftypes::decl_name(from))) {
            (layout::Rung::Case, Some(n)) => (self.cx.sum_vs(to))
                .and_then(|vs| vs.iter().position(|v| v.name == n))
                .ok_or_else(|| crate::plan_disagrees(from, to, rung))?,
            _ => 0,
        };
        let dl = self.cx.layout(to, line)?;
        let off = b.alloc(dl.size, dl.align);
        b.slot(off);
        b.ins(&Instruction::I32Const(0));
        b.addr(dl.size);
        b.ins(&Instruction::MemoryFill(0));
        Ok((tag, off, dl))
    }

    /// Checks the value on the stack against `decl`'s `where` predicate by calling the type's
    /// generated constructor ([`vyrn_frontend::ctor`]), which traps if it fails. The value stays
    /// on the stack.
    fn emit_validation(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        decl: &TypeDecl,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        let name = vyrn_frontend::ctor::ctor_name(&decl.name);
        if let Some(held) = self.call_generated(m, b, decl, ty, &name, "constructor", line)? {
            b.ins(&Instruction::LocalGet(held));
        }
        Ok(())
    }

    /// Replaces the value on the stack with `decl`'s `where` predicate's Bool, for a fallible
    /// construction, and returns the local holding the value. `None`, stack untouched, for a
    /// type with no refinement. Scalar bases only: the one caller needs a single-word payload.
    fn predicate_holds(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        decl: &TypeDecl,
        line: usize,
    ) -> Result<Option<u32>, String> {
        let name = vyrn_frontend::ctor::pred_name(&decl.name);
        let ty = Type::Named(decl.name.as_str().into());
        self.call_generated(m, b, decl, &ty, &name, "predicate", line)
    }

    /// Parks the value on the stack and passes it to the generated function `name`, returning
    /// the parking local, or `None`, stack untouched, for a type with no refinement. `what`
    /// names the function in the refusal.
    fn call_generated(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        decl: &TypeDecl,
        ty: &Type,
        name: &str,
        what: &str,
        line: usize,
    ) -> Result<Option<u32>, String> {
        if decl.predicate.is_none() {
            return Ok(None);
        }
        let held = self.park_for_predicate(b, decl, ty, line)?;
        let Some(sig) = self.rule_sig(m, decl, ty, name) else {
            return internal(
                &format!(
                    "a `where` clause on `{}` with no {what} in the link",
                    decl.name
                ),
                line,
            );
        };
        let index = sig.index;
        b.ins(&Instruction::LocalGet(held));
        b.ins(&Instruction::Call(index));
        Ok(Some(held))
    }

    /// The signature of `decl`'s generated function `name` at the instance `ty` is.
    fn rule_sig(&self, m: &mut Log, decl: &TypeDecl, ty: &Type, name: &str) -> Option<Sig> {
        let mut solved = QuickMap::default();
        if !decl.type_params.is_empty() {
            let args = decl.type_params.iter().filter_map(|p| p.bound().arg());
            let own = Type::App(Head::Decl(decl.name.as_str().into()), args.collect());
            ftypes::solve_param(&own, &self.cx.sub(ty), &mut solved);
        }
        let solved: Vec<(String, Bound)> = solved.into_iter().collect();
        match self.cx.generics.get(name).copied() {
            Some(f) => {
                let (targs, subst) = solved_instance(f, &solved)?;
                self.cx.instantiate(m, f, targs, subst).ok()
            }
            None => self.cx.sigs.get(name).cloned(),
        }
    }

    /// Moves the value on the stack into a local. An aggregate base is its address, which is
    /// how a `read` parameter is passed, so one `i32` local holds it.
    fn park_for_predicate(
        &mut self,
        b: &mut Frame,
        decl: &TypeDecl,
        ty: &Type,
        line: usize,
    ) -> Result<u32, String> {
        let Some(v) = self.cx.repr(ty, line)?.val(self.cx.width) else {
            return unsupported(
                &format!("a `where` clause over the Unit base `{}`", decl.base),
                line,
            );
        };
        let held = b.local(v);
        b.ins(&Instruction::LocalSet(held));
        Ok(held)
    }

    /// A `=~` pattern's DFA in the data segment: `(table, accept, start)`. Interned at the use
    /// site; [`Module::data`] shares identical bytes, so no pre-pass is needed.
    ///
    /// ponytail: a full 256-wide `u32` table is 1 KB per state (`twdemo`'s `UtilityClasses`: 781 states,
    /// 799,744 bytes). Byte equivalence classes would cut it if size matters.
    fn regex_dfa(
        &mut self,
        m: &mut Log,
        pat: &str,
        line: usize,
    ) -> Result<(Hole, Hole, u32), String> {
        // The checker compiled every pattern, so a failure here is a gap, not a panic.
        let dfa = vyrn_frontend::regex::compile(pat)
            .map_err(|e| gap(&format!("the pattern `{pat}` ({e})"), line))?;
        let mut table = Vec::with_capacity(dfa.table.len() * 4);
        for n in &dfa.table {
            table.extend_from_slice(&n.to_le_bytes());
        }
        let accept: Vec<u8> = dfa.accepting.iter().map(|a| u8::from(*a)).collect();
        Ok((m.data(table, 4), m.data(accept, 1), dfa.start))
    }

    /// A String operator on two stacked operands: `+` concatenates into the `region`'s arena,
    /// `==` and `!=` ask whether the bytes are the same, and an order tests the sign of a byte
    /// compare.
    fn str_bin(&mut self, b: &mut Frame, op: BinOp, line: usize) -> Result<Type, String> {
        if op == BinOp::Add {
            self.arena_route(b, true);
            b.ins(&Instruction::Call(self.cx.rt.concat));
            self.arena_route(b, false);
            return Ok(Type::string());
        }
        let w = self.cx.width.val();
        self.keep_compared(b, op, Compared::Text, w);
        if let BinOp::Eq | BinOp::NotEq = op {
            b.ins(&Instruction::Call(self.cx.rt.str_same));
            if op == BinOp::NotEq {
                b.ins(&Instruction::I32Eqz);
            }
            return Ok(Type::Bool);
        }
        b.ins(&Instruction::Call(self.cx.rt.strcmp));
        b.ins(&Instruction::I32Const(0));
        b.ins(&cmp_i32(op).ok_or_else(|| gap(&format!("`{op:?}` on strings"), line))?);
        Ok(Type::Bool)
    }

    /// `s + a + b` put back into `s` ([`Fn_::core_appends`]): one runtime call per part, each
    /// on the buffer the last one left. A later part that may be `s` itself would read the
    /// buffer after it grew, so the parts are then joined first.
    fn str_append(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let [(to, _), parts @ ..] = args else {
            return internal("an append to nothing", line);
        };
        let apart = parts.iter().skip(1).all(|(v, _)| self.text_apart(v, to));
        self.core_val(m, b, to, &Type::string(), line)?;
        if apart {
            for (v, _) in parts {
                self.core_val(m, b, v, &Type::string(), line)?;
                b.ins(&Instruction::Call(self.cx.rt.str_append));
            }
            return Ok(Type::string());
        }
        self.str_join(m, b, parts, line)?;
        let joined = self.scratch(b, self.cx.width.val(), 3);
        b.ins(&Instruction::LocalTee(joined))
            .ins(&Instruction::Call(self.cx.rt.str_append))
            .ins(&Instruction::LocalGet(joined))
            .ins(&Instruction::Call(self.cx.rt.free));
        Ok(Type::string())
    }

    /// Whether the text `v` is certainly another one than the text `to`: a literal, a text this
    /// body made, or one read out of another name of this body.
    fn text_apart(&self, v: &Val, to: &Val) -> bool {
        let (Val::Name(v), Val::Name(to)) = (v, to) else {
            return true;
        };
        let info = &self.body().names[v.index()];
        let made = matches!(self.one_let(*v), Some(Rhs::Call { .. } | Rhs::Prim(..)));
        if made && !matches!(info.not_owned, Some(NotOwned::Borrow(_))) {
            return true;
        }
        matches!((self.text_root(*v), self.text_root(*to)), (Some(a), Some(b)) if a != b)
    }

    /// The name of this body a text is read out of, a parameter or a value made here. `None`
    /// for module state, which a parameter may be too, and for what no row tells.
    fn text_root(&self, mut n: Name) -> Option<Name> {
        loop {
            n = match self.one_let(n) {
                Some(Rhs::Read(p)) => p.root()?,
                Some(Rhs::Val(Val::Name(v))) => *v,
                Some(_) => return Some(n),
                None => return self.body().params.contains(&n).then_some(n),
            };
        }
    }

    /// An interpolation's pieces, each a `String`, joined into one fresh `String` in the
    /// `region`'s arena. Two go to `strConcat` ([`Fn_::str_bin`]). More are copied inline after
    /// one `strNew` of their summed lengths, so an interpolation allocates once; each piece's
    /// address waits in a frame slot, one word each.
    ///
    /// Each piece is read before the frame base is pushed, because the stack may already carry
    /// the first ([`first_read`]).
    fn str_join(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        pieces: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        if let [(l, _), (r, _)] = pieces {
            self.core_val(m, b, l, &Type::string(), line)?;
            self.core_val(m, b, r, &Type::string(), line)?;
            return self.str_bin(b, BinOp::Add, line);
        }
        let word = self.cx.width.bytes();
        let at = b.alloc(word * pieces.len() as u32, word);
        let words = (0u32..pieces.len() as u32).map(|k| at + word * k);
        let [p, n, d, to] = [3, 4, 5, 6].map(|i| self.scratch(b, self.cx.width.val(), i));
        let base = b.base();
        for ((v, _), w) in pieces.iter().zip(words.clone()) {
            self.core_val(m, b, v, &Type::string(), line)?;
            b.ins(&Instruction::LocalSet(p))
                .ins(&Instruction::LocalGet(base))
                .ins(&Instruction::LocalGet(p))
                .store_addr(w);
        }
        b.addr(0);
        for w in words.clone() {
            b.ins(&Instruction::LocalGet(base)).load_addr(w);
            str_len32(b);
            b.addr_add();
        }
        b.ins(&Instruction::LocalTee(n))
            .ins(&Instruction::LocalGet(n));
        self.arena_route(b, true);
        b.ins(&Instruction::Call(self.cx.rt.str_new));
        self.arena_route(b, false);
        b.ins(&Instruction::LocalTee(d));
        str_bytes(b);
        b.ins(&Instruction::LocalSet(to));
        for w in words {
            b.ins(&Instruction::LocalGet(to))
                .ins(&Instruction::LocalGet(base))
                .load_addr(w)
                .ins(&Instruction::LocalTee(p));
            str_bytes(b);
            b.ins(&Instruction::LocalGet(p));
            str_len32(b);
            b.ins(&Instruction::LocalTee(n))
                .ins(&MEMORY_COPY)
                .ins(&Instruction::LocalGet(to))
                .ins(&Instruction::LocalGet(n))
                .addr_add()
                .ins(&Instruction::LocalSet(to));
        }
        b.ins(&Instruction::LocalGet(d));
        Ok(Type::string())
    }

    /// `s =~ pat` with `s` on the stack; leaves a `Bool`.
    fn str_match(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        r: &Val,
        pat: &str,
        line: usize,
    ) -> Result<(), String> {
        // A pattern no DFA matches is `std/regex`'s backtracking search, which the
        // loader links for it, over the pattern's text.
        if vyrn_frontend::regex::backtracks(pat) {
            let f = vyrn_frontend::regex::BACKTRACK_MATCH;
            let Some(index) = (self.cx.sigs.get(f))
                .filter(|s| s.params == [Type::string(), Type::string()] && s.ret_ty == Type::Bool)
                .map(|s| s.index)
            else {
                return unsupported("a backtracking `=~` with no `std/regex` in the link", line);
            };
            self.core_val(m, b, r, &Type::string(), line)?;
            b.ins(&Instruction::Call(index));
            return Ok(());
        }
        let (table, accept, start) = self.regex_dfa(m, pat, line)?;
        b.hole(table.0);
        b.addr(start);
        b.hole(accept.0);
        b.ins(&Instruction::Call(self.cx.rt.regex_run));
        Ok(())
    }

    /// Emits a unary operator over the operand on the stack.
    fn un_ins(&mut self, b: &mut Frame, op: UnOp, t: &Type, line: usize) -> Result<Type, String> {
        let rt = self.cx.resolve(t);
        match (op, Num::of(&rt)) {
            // `-x` is `x * -1`, so the minimum wraps to itself; `~x` is `x ^ -1`. Both
            // renormalize because a narrow carrier holds more bits than the width.
            (UnOp::Neg | UnOp::BitNot, Some(n)) => {
                if n.wide() {
                    b.ins(&Instruction::I64Const(-1));
                    b.ins(if op == UnOp::Neg {
                        &Instruction::I64Mul
                    } else {
                        &Instruction::I64Xor
                    });
                } else {
                    b.ins(&Instruction::I32Const(-1));
                    b.ins(if op == UnOp::Neg {
                        &Instruction::I32Mul
                    } else {
                        &Instruction::I32Xor
                    });
                }
                renorm(b, n);
            }
            (UnOp::Neg, None) if matches!(rt, Type::Float | Type::Float32) => {
                b.ins(if rt == Type::Float32 {
                    &Instruction::F32Neg
                } else {
                    &Instruction::F64Neg
                });
            }
            (UnOp::Neg, None) if let Some(v) = Vector::of(&rt) => {
                b.ins(&v.neg());
            }
            // `v128.not` has no lane width, and a mask lane is all-ones or all-zeros.
            (UnOp::BitNot, None) if rt.lanes().is_some() => {
                b.ins(&Instruction::V128Not);
            }
            (UnOp::Not, _) if rt == Type::Bool => {
                b.ins(&Instruction::I32Eqz);
            }
            _ => return unsupported("a unary operator on this type", line),
        }
        Ok(t.clone())
    }

    /// The width an integer operator runs at: a plain-`Int` operand adopts a sized sibling's
    /// width. The left alone would run `0 - eight` (an `Int32`) in 64 bits, which differs for
    /// `/`, `>>` and comparisons.
    ///
    /// `rt` is `None` where the right operand is a literal, which adapts to its position:
    /// `'A' - 'a'` is `Int64` -32, not an 8-bit 224.
    fn op_width(&self, lt: &Type, rt: Option<&Type>) -> Type {
        let Some(rt) = rt else { return lt.clone() };
        let rt = self.cx.resolve(rt);
        match Num::of(&rt) {
            Some(rn) if rn != Num::PLAIN => rt,
            _ => lt.clone(),
        }
    }

    /// Traps where the row's divisor `d` is zero or its shift amount is outside `0..bits`.
    fn divisor_check(&mut self, m: &mut Log, b: &mut Frame, n: Num, d: u32, row: &Check) {
        b.ins(&Instruction::LocalGet(d));
        if let Guard::Below(_, bits) = row.guard {
            // A shift by `>= bits` or a negative amount traps. One unsigned `>=` covers
            // both, because a negative amount reads as a huge unsigned.
            if n.wide() {
                b.ins(&Instruction::I64Const(i64::from(bits)));
                b.ins(&Instruction::I64GeU);
            } else {
                b.ins(&Instruction::I32Const(i32::from(bits)));
                b.ins(&Instruction::I32GeU);
            }
        } else if n.wide() {
            b.ins(&Instruction::I64Eqz);
        } else {
            b.ins(&Instruction::I32Eqz);
        }
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.check_trap(m, b, row, None);
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Keeps the two operands on the stack, of the wasm type `t`, where `op` compares them and
    /// the module keeps those ([`Frame::compared`]). They stay on the stack.
    fn keep_compared(&mut self, b: &mut Frame, op: BinOp, kind: Compared, t: ValType) {
        if !self.cx.compares || op.compare().is_none() {
            return;
        }
        let sides = [self.scratch(b, t, 14), self.scratch(b, t, 15)];
        b.ins(&Instruction::LocalSet(sides[1]));
        b.ins(&Instruction::LocalSet(sides[0]));
        b.compared(kind, t, sides);
        b.ins(&Instruction::LocalGet(sides[0]));
        b.ins(&Instruction::LocalGet(sides[1]));
    }

    /// Keeps the first two texts that a call reads as two that it compares
    /// ([`Fn_::keep_compared`]): most functions of two texts look for one in the other. Of a
    /// call that reads a map and one text, that is a key it looks for.
    fn keep_texts(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Arg, vyrn_frontend::ast::Capability)],
        line: usize,
    ) -> Result<(), String> {
        if !self.cx.compares {
            return Ok(());
        }
        let text = Type::string();
        let read = args.iter().filter_map(|(a, c)| match a {
            Arg::Val(v) if *c == vyrn_frontend::ast::Capability::Read => Some(v),
            _ => None,
        });
        let of = |v: &&Val| self.cx.resolve(&self.core_ty(v, &Type::Int));
        let texts: Vec<&Val> = (read.clone().filter(|v| of(v).is_string()).take(2)).collect();
        let (first, second, kind) = match texts[..] {
            [first, second] => (first, second, Compared::Text),
            [key] if read.clone().any(|v| of(&v).map_of().is_some()) => (key, key, Compared::Key),
            _ => return Ok(()),
        };
        let w = self.cx.width.val();
        let sides = [self.scratch(b, w, 14), self.scratch(b, w, 15)];
        for (v, l) in [first, second].into_iter().zip(sides) {
            self.core_val(m, b, v, &text, line)?;
            b.ins(&Instruction::LocalSet(l));
        }
        b.compared(kind, w, sides);
        Ok(())
    }

    /// Emits a binary operator over two operands on the stack at `opty`. `&&`, `||`, `=~` and
    /// `String` or `Code` operators are absent: they interleave work between the operands.
    ///
    /// `spell` is the left operand's type as written, for a gap's wording. `rows` are the kept
    /// check rows of an integer `/`, `%`, `<<` or `>>`: the divisor's or the amount's, then the
    /// quotient's ([`Guard::NoOverflow`]).
    fn bin_ins(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        op: BinOp,
        opty: &Type,
        spell: &Type,
        rows: [Option<Check>; 2],
        line: usize,
    ) -> Result<Type, String> {
        let lt = opty.clone();
        let l = spell;
        if lt == Type::Bool {
            b.ins(&cmp_i32(op).ok_or_else(|| gap(&format!("`{op:?}` on booleans"), line))?);
            return Ok(Type::Bool);
        }
        if let Some(v) = Vector::of(&lt) {
            if !v.binary(b, op) {
                return unsupported(&format!("`{op:?}` on `{l}`"), line);
            }
            return Ok(match op.compare() {
                Some(_) => Type::simd(Type::Bool, v.n as usize),
                None => lt,
            });
        }
        if matches!(lt, Type::Float | Type::Float32) {
            let wide = lt == Type::Float;
            let ins = match (op, wide) {
                (BinOp::Add, true) => Instruction::F64Add,
                (BinOp::Add, false) => Instruction::F32Add,
                (BinOp::Sub, true) => Instruction::F64Sub,
                (BinOp::Sub, false) => Instruction::F32Sub,
                (BinOp::Mul, true) => Instruction::F64Mul,
                (BinOp::Mul, false) => Instruction::F32Mul,
                // IEEE: `/0.0` is an infinity or a NaN, never a trap.
                (BinOp::Div, true) => Instruction::F64Div,
                (BinOp::Div, false) => Instruction::F32Div,
                (BinOp::Eq, true) => Instruction::F64Eq,
                (BinOp::Eq, false) => Instruction::F32Eq,
                (BinOp::NotEq, true) => Instruction::F64Ne,
                (BinOp::NotEq, false) => Instruction::F32Ne,
                (BinOp::Lt, true) => Instruction::F64Lt,
                (BinOp::Lt, false) => Instruction::F32Lt,
                (BinOp::LtEq, true) => Instruction::F64Le,
                (BinOp::LtEq, false) => Instruction::F32Le,
                (BinOp::Gt, true) => Instruction::F64Gt,
                (BinOp::Gt, false) => Instruction::F32Gt,
                (BinOp::GtEq, true) => Instruction::F64Ge,
                (BinOp::GtEq, false) => Instruction::F32Ge,
                _ => return unsupported(&format!("`{op:?}` on `{l}`"), line),
            };
            let t = if wide { ValType::F64 } else { ValType::F32 };
            self.keep_compared(b, op, Compared::Float, t);
            b.ins(&ins);
            return Ok(if op.compare().is_some() {
                Type::Bool
            } else {
                lt
            });
        }
        let Some(n) = Num::of(opty) else {
            return unsupported(&format!("`{op:?}` on `{l}`"), line);
        };
        // Every trap case is checked here rather than left to wasm, so stderr carries our
        // wording, not wasmtime's. The operands go to scratch so the checks can read them.
        if rows.iter().any(Option::is_some) {
            let [first, over] = rows;
            let c = if n.wide() { ValType::I64 } else { ValType::I32 };
            let (d, num) = (self.scratch(b, c, 0), self.scratch(b, c, 1));
            b.ins(&Instruction::LocalSet(d));
            b.ins(&Instruction::LocalSet(num));
            if let Some(first) = first {
                self.divisor_check(m, b, n, d, &first);
            }
            // The minimum over -1 has no representable answer. `%` is exempt: wasm's `rem_s`
            // gives 0 there, as the interpreter does.
            if let Some(
                over @ Check {
                    guard: Guard::NoOverflow(_, _, bits),
                    ..
                },
            ) = over
            {
                let min = i64::MIN >> (64 - bits);
                b.ins(&Instruction::LocalGet(d));
                if n.wide() {
                    b.ins(&Instruction::I64Const(-1)).ins(&Instruction::I64Eq);
                    b.ins(&Instruction::LocalGet(num));
                    b.ins(&Instruction::I64Const(min)).ins(&Instruction::I64Eq);
                } else {
                    b.ins(&Instruction::I32Const(-1)).ins(&Instruction::I32Eq);
                    b.ins(&Instruction::LocalGet(num));
                    b.ins(&Instruction::I32Const(min as i32))
                        .ins(&Instruction::I32Eq);
                }
                b.ins(&Instruction::I32And);
                b.ins(&Instruction::If(BlockType::Empty));
                self.depth += 1;
                self.check_trap(m, b, &over, None);
                self.depth -= 1;
                b.ins(&Instruction::End);
            }
            b.ins(&Instruction::LocalGet(num));
            b.ins(&Instruction::LocalGet(d));
        }
        let t = if n.wide() { ValType::I64 } else { ValType::I32 };
        self.keep_compared(b, op, Compared::Int { signed: n.signed }, t);
        b.ins(&int_op(op, n).ok_or_else(|| gap(&format!("`{op:?}` on `{opty}`"), line))?);
        if op.compare().is_some() {
            return Ok(Type::Bool);
        }
        // `&`, `|`, `^` and `>>` keep the carrier normalized, but `<<` shifts foreign bits in, so
        // every operator that yields an integer renormalizes as one rule.
        renorm(b, n);
        Ok(lt)
    }

    /// Calls a generator host import ([`Spec::Host`]). `args` are the call's operands.
    fn host(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let Some(g) = self.cx.gen else {
            return unsupported(&format!("`{name}` outside a generator"), line);
        };
        let code = Type::Named("Code".into());
        match (name, args.len()) {
            // A quote: each non-empty part a `text` with the key the loader stamped and
            // the part's position, each hole a `splice`, folded left to right by `concat`.
            // A quote of one empty part is one empty `text`.
            (vyrn_frontend::ast::QUOTE, _) => {
                let q = match args.first() {
                    Some((Val::Lit(Lit::Int(n)), _)) => {
                        vyrn_frontend::ast::Quote::of_count(*n, args.len())
                    }
                    _ => None,
                };
                let Some((q, key)) = q.and_then(|q| Some((q, q.key()?))) else {
                    return internal("a code quote the loader did not stamp", line);
                };
                let mut pieces = 0;
                for i in 0..q.parts() {
                    let p = q.part(i);
                    let empty = matches!(&args[p].0, Val::Lit(Lit::Str(t)) if t.is_empty());
                    if !empty || q.parts() == 1 {
                        self.core_arg(m, b, name, args, p, Some(&Type::string()), line)?;
                        self.core_arg(m, b, name, args, key, Some(&Type::string()), line)?;
                        self.core_arg(m, b, name, args, p + 1, Some(&Type::Int), line)?;
                        self.core_arg(m, b, name, args, p + 2, Some(&Type::Int), line)?;
                        b.ins(&Instruction::Call(g.text));
                        pieces += 1;
                        if pieces > 1 {
                            b.ins(&Instruction::Call(g.concat));
                        }
                    }
                    if i + 1 < q.parts() {
                        self.splice(m, b, g, name, args, q.hole(i), line)?;
                        pieces += 1;
                        if pieces > 1 {
                            b.ins(&Instruction::Call(g.concat));
                        }
                    }
                }
                Ok(code)
            }
            ("name", 1) => {
                self.core_arg(m, b, name, args, 0, Some(&Type::string()), line)?;
                b.ins(&Instruction::Call(g.name));
                Ok(Type::Named("Name".into()))
            }
            ("diag", 3) => {
                for i in 0..3 {
                    self.core_arg(m, b, name, args, i, Some(&Type::string()), line)?;
                }
                b.ins(&Instruction::Call(g.diag));
                Ok(code)
            }
            ("codeAt", 4) => {
                self.core_arg(m, b, name, args, 0, Some(&Type::string()), line)?;
                self.core_arg(m, b, name, args, 1, Some(&Type::Int), line)?;
                self.core_arg(m, b, name, args, 2, Some(&Type::Int), line)?;
                self.core_arg(m, b, name, args, 3, Some(&Type::string()), line)?;
                b.ins(&Instruction::Call(g.code_at));
                Ok(code)
            }
            ("syntaxParser" | "syntaxReporter", 1) => {
                self.core_arg(m, b, name, args, 0, Some(&Type::string()), line)?;
                let import = match name {
                    "syntaxParser" => g.syntax_parser,
                    _ => g.syntax_reporter,
                };
                b.ins(&Instruction::Call(import));
                Ok(code)
            }
            ("at", 4) => {
                self.core_arg(m, b, name, args, 0, Some(&code), line)?;
                self.core_arg(m, b, name, args, 1, Some(&Type::string()), line)?;
                self.core_arg(m, b, name, args, 2, Some(&Type::Int), line)?;
                self.core_arg(m, b, name, args, 3, Some(&Type::Int), line)?;
                b.ins(&Instruction::Call(g.at));
                Ok(code)
            }
            // The host renders and stashes; the guest allocates and fetches ([`Fn_::fetch_str`]).
            ("render", 1) => {
                self.core_arg(m, b, name, args, 0, Some(&code), line)?;
                b.ins(&Instruction::Call(g.render));
                self.fetch_str(b, g);
                Ok(Type::string())
            }
            // `reflect` leaves the value host-side as atoms; the `next` calls pull them back.
            // The synthesized decoder and the host both walk the type.
            (crate::GEN_REFLECT, 2) => {
                self.core_arg(m, b, name, args, 0, Some(&Type::Int), line)?;
                self.core_arg(m, b, name, args, 1, Some(&Type::string()), line)?;
                b.ins(&Instruction::Call(g.reflect));
                Ok(Type::Unit)
            }
            (crate::GEN_NEXT_INT, 0) => {
                b.ins(&Instruction::Call(g.next_int));
                Ok(Type::Int)
            }
            (crate::GEN_NEXT_STR, 0) => {
                b.ins(&Instruction::Call(g.next_str));
                self.fetch_str(b, g);
                Ok(Type::string())
            }
            // A reflected type's spelling as `Code`, the call site's data.
            (crate::GEN_CODE, 1) => {
                self.core_arg(m, b, name, args, 0, Some(&Type::string()), line)?;
                b.ins(&Instruction::Call(g.data));
                Ok(code)
            }
            (crate::GEN_RESULT, 1) => {
                self.core_arg(m, b, name, args, 0, Some(&code), line)?;
                b.ins(&Instruction::Call(g.result));
                Ok(Type::Unit)
            }
            _ => unsupported(&format!("`{name}` at {} operands", args.len()), line),
        }
    }

    /// One hole of a quote, at `args[h]`, its indent at `h + 2`.
    // The value crosses as a compile-time tag naming the `Val` the host rebuilds, a
    // 64-bit word and a String pointer. The tag goes first, so the type is asked first.
    // Whether the hole is glued to a word, and its columns, are the checker's.
    #[allow(clippy::too_many_arguments)]
    fn splice(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        g: Gen,
        name: &str,
        args: &[(Val, Capability)],
        h: usize,
        line: usize,
    ) -> Result<(), String> {
        let (v, _) = &args[h];
        let vty = self.cx.resolve(&self.core_ty(v, &Type::Int));
        let tag = match &vty {
            ref t if t.is_string() => crate::TAG_STR,
            // A `Name` is a handle to its identifier's span, spliced as `Code` is.
            Type::Named(n) if vyrn_frontend::ast::is_gen_handle(n) => crate::TAG_CODE,
            Type::Bool => crate::TAG_BOOL,
            Type::Float => crate::TAG_F64,
            Type::Float32 => crate::TAG_F32,
            _ => match Num::of(&vty) {
                Some(n) if n.signed => crate::TAG_INT,
                Some(_) => crate::TAG_UINT,
                None => return unsupported(&format!("splicing `{vty}` into a code quote"), line),
            },
        };
        b.ins(&Instruction::I32Const(tag));
        // `bits` then `ptr`: a String is a zero word and the pointer, anything else
        // the word and a null pointer.
        if vty.is_string() {
            b.ins(&Instruction::I64Const(0));
            self.core_arg(m, b, name, args, h, Some(&Type::string()), line)?;
        } else {
            self.core_arg(m, b, name, args, h, Some(&vty), line)?;
            match &vty {
                // Lossless; the host formats.
                Type::Float => {
                    b.ins(&Instruction::I64ReinterpretF64);
                }
                Type::Float32 => {
                    b.ins(&Instruction::I32ReinterpretF32)
                        .ins(&Instruction::I64ExtendI32U);
                }
                Type::Bool => {
                    b.ins(&Instruction::I64ExtendI32U);
                }
                // A sized integer's carrier is extended for its signedness, so widening
                // agrees with the tag. A `Code` handle is already the word.
                _ => {
                    if let Some(n) = Num::of(&vty) {
                        widen(b, n);
                    }
                }
            }
            b.addr(0);
        }
        self.core_arg(m, b, name, args, h + 2, Some(&Type::string()), line)?;
        b.ins(&Instruction::Call(g.splice));
        Ok(())
    }

    /// The guest half of the stash protocol: with the host's length on the stack, allocates a
    /// `String` and fetches the stashed bytes into it. The host writes only into memory the
    /// guest hands it.
    fn fetch_str(&mut self, b: &mut Frame, g: Gen) {
        // The host's length is 64-bit and unbounded by memory; `str_new` judges it.
        let len = b.addr_local();
        let buf = b.addr_local();
        b.addr_of_i64()
            .ins(&Instruction::LocalTee(len))
            .ins(&Instruction::LocalGet(len))
            .ins(&Instruction::Call(self.cx.rt.str_new))
            .ins(&Instruction::LocalTee(buf));
        str_bytes(b);
        b.ins(&Instruction::Call(g.fetch))
            .ins(&Instruction::LocalGet(buf));
    }

    /// Formats the float on the stack with `std/numbers`'s formatter for its width, leaving a
    /// String. `print` and `@str` both use it.
    fn f64_str(&mut self, b: &mut Frame, ty: &Type, line: usize) -> Result<(), String> {
        let f = match ty {
            Type::Float32 => vyrn_frontend::loader::F32_STR,
            _ => vyrn_frontend::loader::F64_STR,
        };
        let Some(sig) = self.cx.sigs.get(f) else {
            // `std/numbers` is injected wherever `print` or `@str` appears; this is a build with no
            // std root.
            return unsupported(
                "formatting a `Float64` with no `std/numbers` in the link",
                line,
            );
        };
        b.ins(&Instruction::Call(sig.index));
        Ok(())
    }

    /// Whether `name` is an `extern fn` or a host-boundary name.
    /// Whether `name` is a declared `extern fn`, a host-boundary one included.
    fn is_extern(&self, name: &str) -> bool {
        self.cx.externs.contains_key(name)
    }

    /// Calls an `extern fn` or a host-boundary name; each operand crosses at its parameter's
    /// type.
    fn extern_call(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let Some(ext) = self.cx.externs.get(name).cloned() else {
            return unsupported(&format!("the call `{name}`"), line);
        };
        let index = ext.index;
        // A call through the `vyrn` import declared from the `extern fn`. A `Bool` and every
        // narrow int already ride an extended `i32`, which is the ABI; only a byte block converts.
        if ext.params.len() != args.len() {
            return internal(&format!("the call `{name}` at this arity"), line);
        }
        for (i, p) in ext.params.iter().enumerate() {
            self.core_arg(m, b, name, args, i, Some(p), line)?;
            // The checker lets no other array cross to the `vyrn` namespace.
            let t = self.cx.resolved(p);
            if t.is_bytes() || t.array_of().is_some() {
                // (ptr, len): the host copies or decodes the bytes and needs the length. One scratch per
                // argument, or a later string's length would overwrite an earlier one's.
                let s = self.scratch(b, self.cx.width.val(), 20 + i as u8);
                b.ins(&Instruction::LocalTee(s));
                str_bytes(b);
                b.ins(&Instruction::LocalGet(s));
                str_len(b);
            }
        }
        b.ins(&Instruction::Call(index));
        // The host returns an `i32` for every narrow width, and an out-of-range JS number
        // would break the carrier invariant.
        if let Some(n) = Num::of(&self.cx.resolve(&ext.ret)) {
            renorm(b, n);
        }
        Ok(ext.ret)
    }

    /// Prints the value on the stack by its type `t`.
    fn print_value(&mut self, b: &mut Frame, t: &Type, line: usize) -> Result<(), String> {
        match self.cx.resolve(t) {
            // One `i64` printer for every width, told whether the value is signed.
            ref it if Num::of(it).is_some() => {
                let n = Num::of(it).unwrap();
                widen(b, n);
                b.ins(&Instruction::I32Const(n.signed as i32));
                b.ins(&Instruction::Call(self.cx.rt.print_i64));
            }
            // `f64Str` always returns a fresh allocation (its doc pins that), so it is freed
            // after the write.
            ref f if matches!(f, Type::Float | Type::Float32) => {
                self.f64_str(b, f, line)?;
                let s = b.addr_local();
                b.ins(&Instruction::LocalTee(s));
                b.ins(&Instruction::Call(self.cx.rt.print_str));
                b.ins(&Instruction::LocalGet(s));
                b.ins(&Instruction::Call(self.cx.rt.free));
            }
            ref t if t.is_string() => {
                b.ins(&Instruction::Call(self.cx.rt.print_str));
            }
            Type::Bool => {
                b.addr(self.cx.rt.str_true)
                    .addr(self.cx.rt.str_false)
                    .ins(&Instruction::Call(self.cx.rt.bool_str));
                b.ins(&Instruction::Call(self.cx.rt.print_str));
            }
            _ => return unsupported(&format!("`print` of `{t}`"), line),
        }
        Ok(())
    }

    /// Renders the value on the stack by its type `t` into a String the caller owns.
    fn str_value(&mut self, b: &mut Frame, t: &Type, line: usize) -> Result<(), String> {
        match self.cx.resolve(t) {
            // Copy, so the result owns its storage: `let t = "\{s}"` is `@str(s)` alone, and
            // passing the pointer through would free one buffer twice.
            ref t if t.is_string() => self.str_dup(b),
            ref it if Num::of(it).is_some() => {
                let n = Num::of(it).unwrap();
                widen(b, n);
                b.ins(&Instruction::I32Const(n.signed as i32));
                self.arena_route(b, true);
                b.ins(&Instruction::Call(self.cx.rt.int_str));
                self.arena_route(b, false);
            }
            ref f if matches!(f, Type::Float | Type::Float32) => {
                self.f64_str(b, f, line)?;
            }
            // Copy: `bool_str` returns the interned literal, and an owner of it would append
            // into the data segment. The copy is not in `bool_str`, because `print` would leak it.
            Type::Bool => {
                b.addr(self.cx.rt.str_true)
                    .addr(self.cx.rt.str_false)
                    .ins(&Instruction::Call(self.cx.rt.bool_str));
                self.str_dup(b);
            }
            _ => return unsupported(&format!("`toString` of `{t}`"), line),
        }
        Ok(())
    }

    /// Emits a `std/runtime/memory` primitive from a core row, by [`mem_ins`]'s table.
    #[allow(clippy::too_many_arguments)]
    fn core_mem(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        prim: &str,
        decl: &Function,
        args: &[(Val, vyrn_frontend::ast::Capability)],
        at: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        // `addr` and `adopt` change the type and nothing else: the operand's
        // wasm value is already the answer.
        if let ("addr" | "adopt", [(v, _)]) = (prim, args) {
            let t = self.core_ty(v, &Type::Int);
            self.core_val(m, b, v, &t, line)?;
            return match (prim, at) {
                ("addr", _) => Ok(self.cx.width.integer()),
                (_, Some(t)) => Ok(t.clone()),
                _ => internal("an `adopt` the checker did not type", line),
            };
        }
        let Some((under, after)) = mem_ins(self.cx, prim) else {
            return unsupported(
                &format!("the `std/runtime/memory` primitive `{prim}`"),
                line,
            );
        };
        if args.len() != decl.params.len() {
            return internal(&format!("`std/runtime/memory.{prim}` at this arity"), line);
        }
        for i in &under {
            b.ins(i);
        }
        for ((v, _), p) in args.iter().zip(&decl.params) {
            self.core_val(m, b, v, &p.ty, line)?;
        }
        for i in &after {
            b.ins(i);
        }
        Ok(decl.ret.clone())
    }

    /// Pushes the out-pointer for an aggregate result before the arguments; `None` for a
    /// non-aggregate. It is the consumer's storage when that holds this type, else a new slot.
    /// A result left in a parameter ([`Sig::in_place`]) pushes nothing here: [`Fn_::moved_in`]
    /// passes the destination as that argument. A [`Ret::Words`] result pushes nothing: its
    /// parts land in the destination after the call, or stay on the operand stack where
    /// [`Fn_::words_wanted`] asks. Pair with [`Fn_::out_ptr_back`] after the call.
    fn out_ptr(
        &mut self,
        b: &mut Frame,
        sig: &Sig,
        hint: Option<(Dest, Type)>,
    ) -> Option<(Dest, bool)> {
        if matches!(sig.ret, Ret::Words(_)) && std::mem::take(&mut self.words_wanted) {
            return None;
        }
        let l = sig.ret.layout()?;
        let (d, used) = match hint {
            Some((d, t)) if self.cx.shape(&t) == self.cx.shape(&sig.ret_ty) => (d, true),
            _ => (Dest::Slot(b.alloc(l.size, l.align)), false),
        };
        if sig.ret.out().is_some() && sig.in_place.is_none() {
            d.addr(b, 0);
        }
        Some((d, used))
    }

    /// Passes argument `i` of a call to `sig` through `push`. The argument a result is left in
    /// ([`Sig::in_place`]) is moved into the destination `dest` first and passed as it, unless
    /// `home` says it is already there.
    fn moved_in(
        &mut self,
        b: &mut Frame,
        sig: &Sig,
        dest: Option<(Dest, bool)>,
        i: usize,
        home: bool,
        push: impl FnOnce(&mut Self, &mut Frame) -> Result<(), String>,
    ) -> Result<(), String> {
        let (Some((d, _)), Some(l)) = (dest.filter(|_| sig.in_place == Some(i)), sig.ret.out())
        else {
            return push(self, b);
        };
        if !home {
            d.addr(b, 0);
            push(self, b)?;
            b.copy_of(&l);
        }
        d.addr(b, 0);
        Ok(())
    }

    /// Lands a [`Ret::Words`] result's parts in the destination, then pushes the destination
    /// as the result and sets `dest_used` if it was the consumer's storage. Pairs with
    /// [`Fn_::out_ptr`].
    fn out_ptr_back(&mut self, b: &mut Frame, sig: &Sig, dest: Option<(Dest, bool)>) {
        let Some((d, used)) = dest else {
            return;
        };
        self.landed(b, &sig.ret, d);
        d.addr(b, 0);
        self.dest_used = used;
    }

    /// Stores a [`Ret::Words`] result's parts, on the operand stack after the call, at `d`.
    /// Any other result is there already.
    fn landed(&mut self, b: &mut Frame, ret: &Ret, d: Dest) {
        if let Ret::Words(fl) = ret {
            let first = fl.locals(b);
            fl.set(b, first);
            d.addr(b, 0);
            let a = self.scratch(b, self.cx.width.val(), 1);
            b.ins(&Instruction::LocalSet(a));
            fl.store(self.cx, b, a, first);
        }
    }

    /// The instance of generic `f` that `arg_tys` solves.
    fn generic_sig(
        &mut self,
        m: &mut Log,
        f: &'p Function,
        arg_tys: &[Type],
        line: usize,
    ) -> Result<Sig, String> {
        let (subst, solved) = crate::solve_type_args(
            &f.type_params,
            &f.params.iter().map(|p| p.ty.clone()).collect::<Vec<_>>(),
            arg_tys,
        );
        let mut type_args = Vec::new();
        for (tp, got) in f.type_params.iter().zip(solved) {
            match got {
                Some(t) => type_args.push(t),
                // Defaulting to `Unit` would drop a wasm parameter and change the function.
                None => {
                    return unsupported(
                        &format!(
                            "a generic type parameter `{tp}` the call `{}` does not fix",
                            f.name
                        ),
                        line,
                    )
                }
            }
        }
        self.cx.instantiate(m, f, type_args, subst)
    }

    /// Emits a call to `sig`. Each of `args` is pushed from its place and crosses at the
    /// parameter's type.
    fn emit_call_with(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        sig: &Sig,
        args: &[(Place, Type)],
        hint: Option<(Dest, Type)>,
    ) -> Result<Type, String> {
        // A `fn` type reads every argument, so no target takes a `consume` parameter
        // (`Checker::reads_every_param`) and no result is left in one.
        debug_assert!(sig.in_place.is_none(), "a stored `fn` value consumes");
        let dest = self.out_ptr(b, sig, hint);
        for ((place, ty), p) in args.iter().zip(&sig.params) {
            self.push_place(b, *place, ty, 0)?;
            self.coerce(m, b, ty, p, 0)?;
        }
        b.ins(&Instruction::Call(sig.index));
        self.out_ptr_back(b, sig, dest);
        // The declared type, not resolved: a caller solves generics against it, and
        // `Pair<Int64, Int64>` as a bare record would not match `Pair<A, B>`.
        Ok(sig.ret_ty.clone())
    }

    /// Spills the scalar in local `l` to a slot and pushes its address for a `modify`
    /// parameter. [`reload`] writes it back into `l` after the call. A `modify` parameter of this
    /// body whose place holds the same value passes that place on.
    fn spill(&self, b: &mut Frame, l: u32, ty: &Type, line: usize) -> Result<Spill, String> {
        let Repr::Scalar(_) = self.cx.repr(ty, line)? else {
            return unsupported("a `modify` argument in a local", line);
        };
        if let Some(at) = b.mirrored(l) {
            b.ins(&Instruction::LocalGet(at));
            return Ok((l, at, self.cx.load(ty, 0)));
        }
        let l2 = self.cx.layout(ty, line)?;
        let off = b.alloc(l2.size, l2.align);
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::LocalGet(l));
        b.ins(&self.cx.store(ty, off));
        b.slot(off);
        Ok((l, b.base(), self.cx.load(ty, off)))
    }

    /// The line of this body's lambda literal under a closure row's key
    /// ([`vyrn_lower::core::lambda_spelling`]). `None` for a key another body spells.
    fn literal(&self, key: &str) -> Option<usize> {
        let (line, col) = vyrn_lower::core::lambda_at(key)?;
        (vyrn_lower::core::lambda_spelling(&self.core_key, line, col) == key).then_some(line)
    }

    /// The spellings of the lambda frame `key` names: its captures, which it borrows, and then
    /// its own parameters, each in the frame's order.
    fn lambda_frame(&self, key: &str) -> Option<(Vec<(String, Type)>, Vec<String>)> {
        let body = self.cx.world.emitted_of(key)?;
        let (caps, params): (Vec<&NameInfo>, Vec<&NameInfo>) = (body.params.iter())
            .map(|n| &body.names[n.index()])
            .partition(|i| i.borrow_kind == Some(BorrowKind::Capture));
        Some((
            (caps.iter().map(|i| (i.source.clone(), i.ty.clone()))).collect(),
            params.iter().map(|i| i.source.clone()).collect(),
        ))
    }

    /// Lifts the lambda literal at `line` that `key` names to a top-level function
    /// `(captures.., params..) -> ret`, indexed here and lowered when the queue reaches it.
    /// Captures are ordinary read parameters, so they are by-value snapshots.
    fn lift_lambda(
        &mut self,
        m: &mut Log,
        key: &str,
        line: usize,
        ptys: &[Type],
        expected_ret: &Type,
        caps: Option<&[(String, Type)]>,
        fns: &[(String, Target)],
    ) -> Result<FnTarget, String> {
        let Some((own_caps, params)) = self.lambda_frame(key) else {
            return internal("a lambda the core did not state", line);
        };
        if params.len() != ptys.len() {
            return internal("a lambda with the wrong number of parameters", line);
        }
        // The capture list is part of the lifted signature. A call row names its captures with
        // their types, because the frame lifts the literal before its first statement, where no
        // capture is in scope.
        let mut cap_tys = Vec::new();
        for (cn, t) in caps.unwrap_or(&own_caps) {
            // A captured `fn`-typed parameter lives in `fn_binds`, not a slot. It is captured
            // as a `fn` value, which the site builds with `fnval_binding` and the lifted
            // function calls through the dispatcher.
            if let (None, Some(bnd)) = (caps, self.fn_binds.get(cn)) {
                let t = &bnd.target;
                cap_tys.push(crate::normalize_fn_sig(
                    &Type::Fn(
                        t.sig.params[t.ncaps..].to_vec(),
                        Box::new(t.sig.ret_ty.clone()),
                    ),
                    &self.cx.types,
                ));
                continue;
            }
            cap_tys.push(self.cx.sub(t).into_owned());
        }
        let cap_names = caps.unwrap_or(&own_caps).iter().map(|(n, _)| n);
        let ncaps = cap_tys.len();
        let ret = expected_ret.clone();
        let mut sf = f_shell(line);
        sf.name = format!("{LAMBDA} {}", self.owner).into();
        sf.params = (cap_names.zip(&cap_tys))
            .chain(params.iter().zip(ptys))
            .map(|(n, t)| Param::synth(n, t.clone()))
            .collect();
        sf.ret = ret.clone();
        // Keyed by literal, shape and substitution: a literal in a generic body lifts once per
        // instantiation, even when the type parameter appears only in a statement.
        let mut shape: Vec<Type> = cap_tys.clone();
        shape.extend(ptys.iter().cloned());
        shape.push(ret);
        let mut under: Vec<(String, Bound)> = self
            .cx
            .subst
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        under.sort_by(|a, b| a.0.cmp(&b.0));
        let mut binds = QuickMap::default();
        for (source, t) in fns {
            let Some(target) = self.core_target(t) else {
                return internal("a captured function with no target", line);
            };
            let cap_srcs = match t {
                Target::Lambda(_, caps, ..) => caps.iter().map(|(n, _)| n.clone()).collect(),
                _ => Vec::new(),
            };
            binds.insert(source.clone(), FnBinding { target, cap_srcs });
        }
        let sig = self.cx.enqueue(
            m,
            Key::Lambda(key.to_string(), shape, under, fns.to_vec()),
            Arc::new(sf),
            self.cx.subst.clone(),
            binds,
            key.to_string(),
        )?;
        Ok(FnTarget { sig, ncaps })
    }

    /// Returns the tag of a stored function value, registering it once per signature and target.
    /// The tag indexes the module-global list, so it means the same in every body; the
    /// dispatcher filters by signature and does not renumber.
    fn register_fnval(&self, m: &mut Log, sig: &Type, target: &FnTarget) -> Hole {
        let mut reg = self.cx.reg.borrow_mut();
        let v = &mut reg.fnvals;
        let at =
            (v.iter().position(|x| x.sig == *sig && x.target == *target)).unwrap_or_else(|| {
                v.push(FnVal {
                    sig: sig.clone(),
                    target: target.clone(),
                });
                v.len() - 1
            });
        m.hole(Const::Tag(at as u32))
    }

    /// Lays out a capture block: the captures packed by value, in order.
    fn cap_block(&self, cap_tys: &[Type]) -> Result<Arc<Layout>, String> {
        Shape::Struct(cap_tys.iter().map(|t| self.cx.shape(t)).collect())
            .layout()
            .map(Arc::new)
            .map_err(|e| format!("direct backend: layout of a capture block: {e}"))
    }

    /// Writes a stored function value's tag and payload into `dest`.
    /// `caps` are the captures in the target's order.
    #[allow(clippy::too_many_arguments)]
    fn fnval_into(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        sig_ty: &Type,
        target: FnTarget,
        caps: &[Val],
        line: usize,
    ) -> Result<(), String> {
        let cap_tys = target.sig.params[..target.ncaps].to_vec();
        if cap_tys.len() != caps.len() {
            return unsupported(
                "a function value whose captures do not match its target",
                line,
            );
        }
        // `vyrn_lower::effects` refuses each, except under a target too deep to specialize.
        let proto = &self.cx.world.ownership.proto;
        if let Some(t) = cap_tys.iter().find_map(|t| proto.uncopied(&self.cx.sub(t))) {
            return unsupported(
                &format!("a function value that copies the `{t}` it captures"),
                line,
            );
        }
        let tag = self.register_fnval(m, sig_ty, &target);
        let Repr::Agg(l) = self.cx.repr(sig_ty, line)? else {
            return internal("a function value that is not an aggregate", line);
        };
        // The payload first, because building the block needs scratch the tag
        // store would otherwise be sitting on top of.
        let payload = if cap_tys.is_empty() {
            None
        } else {
            let bl = self.cap_block(&cap_tys)?;
            let p = b.addr_local();
            b.ins(&Instruction::I64Const(bl.size as i64));
            b.ins(&Instruction::Call(self.cx.rt.malloc));
            b.ins(&Instruction::LocalSet(p));
            for (i, ty) in cap_tys.iter().enumerate() {
                // The block owns its heap: a heap capture read out of a place is
                // duplicated, so the release twin can walk it and the captured
                // binding still releases its own value at block exit. A capture the
                // source mints is already the block's, and duplicating it orphans it:
                // a `fn`-typed parameter in a specialization ([`Fn_::fnval_binding`]).
                let dup = self.dups(ty);
                let at = Dest::Addr(p, bl.fields[i]);
                match self.cx.repr(ty, line)? {
                    Repr::Scalar(_) => {
                        let k = at.base(b, 0);
                        self.part(m, b, caps, i, ty, line)?;
                        if dup {
                            self.copy_stack(m, b, ty, line)?;
                        }
                        b.ins(&self.cx.store(ty, k));
                    }
                    Repr::Agg(fl) => self.own_part(m, b, at, caps, i, ty, &fl, line)?,
                    Repr::Unit => return unsupported("a captured Unit value", line),
                }
            }
            Some(p)
        };
        let to = dest.base(b, l.fields[0]);
        b.hole(tag.0);
        b.ins(&Instruction::I64Store(at(to)));
        dest.addr(b, l.fields[1]);
        match payload {
            Some(p) => {
                b.ins(&Instruction::LocalGet(p));
                b.i64_of_addr();
            }
            None => {
                b.ins(&Instruction::I64Const(0));
            }
        }
        b.ins(&Instruction::I64Store(at(0)));
        Ok(())
    }

    /// Writes the aggregate part `i`, laid out as `l`, into `to`, which then owns it.
    #[allow(clippy::too_many_arguments)]
    fn own_part(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        to: Dest,
        parts: &[Val],
        i: usize,
        ty: &Type,
        l: &Layout,
        line: usize,
    ) -> Result<(), String> {
        to.addr(b, 0);
        self.part(m, b, parts, i, ty, line)?;
        b.copy_of(l);
        if self.dups(ty) {
            let a = b.addr_local();
            to.addr(b, 0);
            b.ins(&Instruction::LocalSet(a));
            self.copy_at(m, b, a, ty, line)?;
        }
        Ok(())
    }

    /// Whether the lambda `key` only calls the function of type `sig_ty` it captures
    /// ([`vyrn_frontend::core::Body::forwards`]), so the captured value stands for it.
    fn forwards(&self, key: &str, sig_ty: &Type) -> bool {
        let Some(body) = self.cx.world.emitted_of(key) else {
            return false;
        };
        body.forwards().is_some_and(|f| {
            let ty = self.cx.sub(&body.names[f.index()].ty);
            crate::normalize_fn_sig(&ty, &self.cx.types) == *sig_ty
        })
    }

    /// Returns the target a stored lambda calls.
    fn lift_stored(
        &mut self,
        m: &mut Log,
        key: &str,
        line: usize,
        sig_ty: &Type,
    ) -> Result<FnTarget, String> {
        let Type::Fn(ptys, ret) = sig_ty else {
            return internal("a lambda in a non-function position", line);
        };
        self.lift_lambda(m, key, line, ptys, ret, None, &[])
    }

    /// Returns the dispatcher for one signature, reserving its index on first use.
    /// Its shape is `fn(fv: <sig>, a0: P0, ..) -> R`: a [`FnTarget`] with `ncaps == 1`,
    /// whose one capture is the fn value itself.
    fn dispatcher(&mut self, m: &mut Log, sig_ty: &Type, line: usize) -> Result<Sig, String> {
        if let Some((_, s)) = (self.cx.reg.borrow().dispatch.sigs.iter()).find(|(t, _)| t == sig_ty)
        {
            return Ok(s.clone());
        }
        let s = self.caller(sig_ty, self.cx.world.waits_through(sig_ty), line)?;
        let (wp, wr) = self.cx.wasm_sig(&s, line)?;
        let sig = Sig {
            index: m.func(Owner::Dispatch(wp, wr)),
            ..s
        };
        (self.cx.reg.borrow_mut().dispatch.sigs).push((sig_ty.clone(), sig.clone()));
        Ok(sig)
    }

    /// The signature of what calls a function value of `sig_ty`: the value, then its arguments.
    fn caller(&self, sig_ty: &Type, waits: bool, line: usize) -> Result<Sig, String> {
        let Type::Fn(ptys, ret) = sig_ty else {
            return internal("a dispatcher for a non-function type", line);
        };
        let params: Vec<Type> = [sig_ty].into_iter().chain(ptys).cloned().collect();
        Ok(Sig {
            index: 0,
            modify: vec![false; params.len()],
            params,
            ret: self.cx.ret(ret, line)?,
            ret_ty: (**ret).clone(),
            in_place: None,
            waits,
        })
    }

    /// Emits `.length` or `.byteLength`, consuming the receiver already on the stack.
    /// A fixed array's length is a constant, so its address is dropped.
    fn length_of(
        &mut self,
        b: &mut Frame,
        base: &Type,
        field: &str,
        line: usize,
    ) -> Result<Option<Type>, String> {
        if length_ty(field, &self.cx.resolve(base)).is_none() {
            return Ok(None);
        }
        match (field, self.cx.resolve(base)) {
            (prelude::BYTE_LENGTH, ref t) if t.is_string() => {
                str_len(b);
            }
            ("length", Type::App(Head::Intrinsic(Intrinsic::Array), _)) => {
                b.ins(&Instruction::I64Load(at(arr_len())));
            }
            ("length", Type::App(Head::Intrinsic(Intrinsic::ArrayN), args)) => {
                let (_, n) = inline(&args, line)?;
                b.ins(&Instruction::Drop);
                b.ins(&Instruction::I64Const(n as i64));
            }
            ("length", Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _)) => {
                let l = self.cx.layout(base, line)?;
                b.ins(&Instruction::I64Load(at(l.fields[bounded_array::LEN])));
            }
            ("length", Type::App(Head::Intrinsic(Intrinsic::Map), _)) => {
                let l = self.cx.layout(base, line)?;
                b.ins(&Instruction::I64Load(at(l.fields[map::LEN])));
            }
            _ => return Ok(None),
        }
        Ok(Some(Type::Int))
    }
}

/// An indexable value's parts in locals: where its elements start, how many there are, and
/// what one is. The parts are a snapshot, so a `for` that grows its own array keeps walking
/// the buffer it started on; this must agree with the interpreter, which iterates a copy.
#[derive(Clone)]
struct Walk {
    /// `i32` local: the address element 0 is `skip` bytes past.
    data: u32,
    /// Bytes from `data` to element 0: an `Array`'s header, which a load folds.
    skip: u32,
    /// `i64` local: the element count.
    len: u32,
    elem: Type,
    stride: u32,
    /// A `String`'s elements are bytes widened to `Int`, not stored values.
    byte: bool,
    /// A map's header and whether its columns have holes, in `i32` locals: element `idx`
    /// then stands where `mapNth` finds it.
    holes: Option<(u32, u32)>,
}

/// An `if` that reads or writes the element at one index of either of two arrays
/// ([`Fn_::core_one_index`]).
struct PickedAt<'a> {
    at: &'a Val,
    /// The arrays: the one the condition picks, then the other. Reading the header of
    /// either runs no check, so both are read.
    sides: [&'a vyrn_frontend::core::Place; 2],
    /// A check that runs, where either side keeps one.
    check: Option<&'a Check>,
    does: Picked<'a>,
    /// Whether an element read stays on the operand stack ([`Fn_::core_stacked`]).
    stacked: bool,
    line: usize,
}

#[derive(PartialEq)]
enum Picked<'a> {
    /// The element goes into the join.
    Into(Name),
    /// The scalar is stored in the element.
    Store(&'a Val),
}

impl<'p> Fn_<'_, 'p> {
    /// A layout's size is rounded up to its alignment, so it is a stride.
    fn stride(&self, elem: &Type, line: usize) -> Result<u32, String> {
        Ok(self.cx.layout(elem, line)?.size)
    }

    /// Returns the size in bytes of `n` elements of `elem`, for every count-times-stride
    /// allocation and `memory.copy` length. The bound is [`vyrn_frontend::trap::LENGTH_LIMIT`],
    /// not `u32::MAX`: every consumer is an `i32`, and a product in `[2^31, 2^32)` goes
    /// negative, so `malloc` returns a small block that `memory.copy` then overruns.
    fn extent(&self, elem: &Type, n: usize, line: usize) -> Result<u32, String> {
        let bytes = self.stride(elem, line)? as u64 * n as u64;
        if bytes > u64::from(vyrn_frontend::trap::LENGTH_LIMIT) {
            return Err(too_big(&format!("{n} \u{d7} `{elem}`"), bytes, line));
        }
        Ok(bytes as u32)
    }

    /// Every `Stream<T>` shares one six-word header layout, whatever `T` is.
    fn stream_layout(&self, line: usize) -> Result<Arc<Layout>, String> {
        self.cx.layout(&Type::stream(Type::Int), line)
    }

    /// Emits `fromArray(xs)`: the array's words into a buffer-tagged header.
    fn stream_from_array(
        &mut self,
        b: &mut Frame,
        inner: &Type,
        line: usize,
    ) -> Result<Type, String> {
        let arr = b.addr_local();
        b.ins(&Instruction::LocalSet(arr));
        let sl = self.stream_layout(line)?;
        let off = b.alloc(sl.size, sl.align);
        b.ins(&Instruction::LocalGet(b.base()));
        arr_data(b, arr);
        b.store_addr(off + sl.fields[0]);
        b.ins(&Instruction::LocalGet(b.base()));
        arr_length(b, arr);
        b.ins(&Instruction::I64Store(at(off + sl.fields[1])));
        // Tag -1 marks a buffer for the stream's whole life; a buffer leaves words 3-5 zero.
        for (i, v) in [(2usize, -1i64), (3, 0), (4, 0), (5, 0)] {
            b.ins(&Instruction::LocalGet(b.base()));
            b.ins(&Instruction::I64Const(v));
            b.ins(&Instruction::I64Store(at(off + sl.fields[i])));
        }
        b.slot(off);
        Ok(Type::stream(inner.clone()))
    }

    /// Emits `fromStep(slot, gen, step)` into a header without allocating: `std/stream`
    /// mints the cursor.
    fn stream_from_step(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        // Arguments evaluate left to right, as in the interpreter, so effects and
        // traps keep their order; the cursor words wait in locals.
        self.core_arg(m, b, "fromStep", args, 0, Some(&Type::Int), line)?;
        let c0 = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(c0));
        self.core_arg(m, b, "fromStep", args, 1, Some(&Type::Int), line)?;
        let c1 = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(c1));
        let fty = self.core_arg(m, b, "fromStep", args, 2, None, line)?;
        let fv = b.addr_local();
        b.ins(&Instruction::LocalSet(fv));
        let sig = self.cx.resolve(&fty);
        let elem = match &sig {
            Type::Fn(_, r) => {
                let rr = self.cx.resolve(r);
                match ftypes::option_payload(&rr) {
                    Some(i) => i.clone(),
                    None => return unsupported(&format!("a step returning `{rr}`"), line),
                }
            }
            other => return unsupported(&format!("`fromStep` of `{other}`"), line),
        };
        // The loop rebuilds this signature from the element type alone; a step under
        // any other spelling would dispatch through a table it is not in.
        if crate::normalize_fn_sig(&sig, &self.cx.types)
            != crate::normalize_fn_sig(&stream_step_sig(&elem), &self.cx.types)
        {
            return unsupported(&format!("a step of type `{sig}`"), line);
        }
        let Repr::Agg(fl) = self.cx.repr(&sig, line)? else {
            return internal("a step value that is not an aggregate", line);
        };
        let sl = self.stream_layout(line)?;
        let off = b.alloc(sl.size, sl.align);
        b.ins(&Instruction::LocalGet(b.base()));
        b.addr(0);
        b.store_addr(off + sl.fields[0]);
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64Store(at(off + sl.fields[1])));
        b.slot(off + sl.fields[2]);
        b.ins(&Instruction::LocalGet(fv));
        b.copy_of(&fl);
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::LocalGet(c0));
        b.ins(&Instruction::I64Store(at(off + sl.fields[4])));
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::LocalGet(c1));
        b.ins(&Instruction::I64Store(at(off + sl.fields[5])));
        b.slot(off);
        Ok(Type::stream(elem))
    }

    /// The first word of every boxed stream. `std/stream` can hand any `Int64` as an
    /// address, so `unboxStream` and `pullAt` check it, and `unboxStream` clears it
    /// before freeing: a second `unboxStream` of one address traps.
    const BOX_MAGIC: i64 = 3735928559;

    /// Checks the box whose `Int64` address is `addr`, or traps; returns the local holding it.
    fn stream_box_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        addr: &Val,
        line: usize,
    ) -> Result<u32, String> {
        let w = b.local(ValType::I64);
        let a = b.addr_local();
        self.core_val(m, b, addr, &Type::Int, line)?;
        // The address is checked as an `Int64` before it is wrapped: a nonzero
        // 32-bit address is `1..=u32::MAX`, so `w - 1 <u u32::MAX`.
        b.ins(&Instruction::LocalTee(w));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Sub);
        b.ins(&Instruction::I64Const(u32::MAX as i64));
        b.ins(&Instruction::I64GeU);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        let msg = m.intern(&vyrn_frontend::trap::line(vyrn_frontend::trap::NO_STREAM));
        b.hole(msg.0);
        b.ins(&Instruction::Call(self.cx.rt.trap));
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(w));
        b.addr_of_i64();
        b.ins(&Instruction::LocalTee(a));
        b.ins(&Instruction::I64Load(at(0)));
        b.ins(&Instruction::I64Const(Self::BOX_MAGIC));
        b.ins(&Instruction::I64Ne);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        let msg = m.intern(&vyrn_frontend::trap::line(vyrn_frontend::trap::NO_STREAM));
        b.hole(msg.0);
        b.ins(&Instruction::Call(self.cx.rt.trap));
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(a)
    }

    /// Emits `boxStream(s)`: moves the stream into a heap box and returns its address.
    /// A `Stream<T>` cannot be a field, so a lazy combinator's source lives here and
    /// `std/stream` keeps the address in its cursor slot.
    fn stream_box(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let sl = self.stream_layout(line)?;
        let p = b.addr_local();
        b.ins(&Instruction::I64Const((8 + sl.size) as i64));
        b.ins(&Instruction::Call(self.cx.rt.malloc));
        b.ins(&Instruction::LocalTee(p));
        b.ins(&Instruction::I64Const(Self::BOX_MAGIC));
        b.ins(&Instruction::I64Store(at(0)));
        b.ins(&Instruction::LocalGet(p));
        b.addr(8);
        b.addr_add();
        let got = self.core_arg(m, b, "boxStream", args, 0, None, line)?;
        if self.cx.resolved(&got).stream_of().is_none() {
            return unsupported(&format!("`boxStream` of `{got}`"), line);
        }
        b.copy_of(&sl);
        b.ins(&Instruction::LocalGet(p));
        b.i64_of_addr();
        Ok(Type::Int)
    }

    /// Emits `unboxStream(a)`: takes the stream out and frees the box.
    fn stream_unbox(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        elem: &Type,
        addr: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let sl = self.stream_layout(line)?;
        let a = self.stream_box_at(m, b, addr, line)?;
        let off = b.alloc(sl.size, sl.align);
        b.slot(off);
        b.ins(&Instruction::LocalGet(a));
        b.addr(8);
        b.addr_add();
        b.copy_of(&sl);
        b.ins(&Instruction::LocalGet(a));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64Store(at(0)));
        b.ins(&Instruction::LocalGet(a));
        b.ins(&Instruction::Call(self.cx.rt.free));
        b.slot(off);
        Ok(Type::stream(elem.clone()))
    }

    /// Emits `pullAt(a)`: one element from the stream in that box, as an `Option`.
    /// The element type comes from the annotation, because an address is only an `Int64`.
    fn stream_pull_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        elem: &Type,
        addr: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let opt = Type::option(elem.clone());
        let Repr::Agg(ol) = self.cx.repr(&opt, line)? else {
            return internal("an Option that is not an aggregate", line);
        };
        let a = self.stream_box_at(m, b, addr, line)?;
        let src = b.addr_local();
        b.ins(&Instruction::LocalGet(a));
        b.addr(8);
        b.addr_add();
        b.ins(&Instruction::LocalSet(src));

        let r = self.cx.repr(&elem, line)?;
        let place = self.place_for(b, &r, line)?;
        let has = self.stream_next(m, b, src, place, &elem, line)?;
        let ooff = b.alloc(ol.size, ol.align);
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::LocalGet(has));
        b.ins(&Instruction::I64ExtendI32U);
        b.ins(&Instruction::I64Store(at(ooff)));
        for f in &ol.fields[1..] {
            b.ins(&Instruction::LocalGet(b.base()));
            b.ins(&Instruction::I64Const(0));
            b.ins(&Instruction::I64Store(at(ooff + f)));
        }
        b.ins(&Instruction::LocalGet(has));
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.store_payload(b, place, &elem, ooff + ol.fields[1], line)?;
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.slot(ooff);
        Ok(opt)
    }

    /// Writes a value of type `t`, held in `place`, into a sum's payload words at `w0`.
    fn store_payload(
        &mut self,
        b: &mut Frame,
        place: Place,
        t: &Type,
        w0: u32,
        line: usize,
    ) -> Result<(), String> {
        if self.word2(t)? == Word::Inline2 {
            b.slot(w0);
            place
                .addr(b, 0)
                .ok_or_else(|| defect("a two-word payload with no address", line))?;
            b.copy(16);
            return Ok(());
        }
        let push = |b: &mut Frame| -> Result<(), String> {
            match place {
                Place::Local(l) => b.ins(&Instruction::LocalGet(l)),
                _ => {
                    place
                        .addr(b, 0)
                        .ok_or_else(|| defect("a payload with no address", line))?;
                    b.ins(&self.cx.load(t, 0))
                }
            };
            Ok(())
        };
        b.slot(w0);
        match self.word2(t)? {
            Word::Direct => {
                push(b)?;
            }
            Word::Ext(_) => {
                push(b)?;
                b.ins(&Instruction::I64ExtendI32U);
            }
            Word::Float(v) => {
                push(b)?;
                float_into_word(b, v);
            }
            Word::Void => {
                b.ins(&Instruction::I64Const(0));
            }
            _ => {
                place
                    .addr(b, 0)
                    .ok_or_else(|| defect("a boxed payload with no address", line))?;
                self.box_value(b, t, line)?;
            }
        }
        b.ins(&Instruction::I64Store(at(0)));
        Ok(())
    }

    /// Releases a stream. A buffer frees the array data it was given. A producer calls
    /// its step once with `closing` true; the step frees its `std/stream` slot and, if it
    /// wraps a source, unboxes and `close`s it, so a chain unwinds as recursion in Vyrn.
    fn stream_release(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        place: Place,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        // A `Place::Local` holding a stream holds its address, so `place.addr` is wrong here.
        if let Place::Local(a) = place {
            return self.stream_release_at(m, b, a, elem, line);
        }
        let a = b.addr_local();
        place
            .addr(b, 0)
            .ok_or_else(|| defect("a stream with no address", line))?;
        b.ins(&Instruction::LocalSet(a));
        self.stream_release_at(m, b, a, elem, line)
    }

    fn stream_release_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        let sl = self.stream_layout(line)?;
        b.ins(&Instruction::LocalGet(a));
        b.ins(&Instruction::I64Load(at(sl.fields[2])));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64LtS);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // A buffer owns the array data it was handed, and the elements its
        // cursor has not reached: a pull hands each element to its puller.
        if self.cx.world.ownership.proto.release_kind(elem).is_some() {
            let stride = self.stride(elem, line)?;
            let (n, data) = (b.addr_local(), b.addr_local());
            b.ins(&Instruction::LocalGet(a));
            b.ins(&Instruction::I64Load(at(sl.fields[1])));
            b.ins(&Instruction::LocalGet(a));
            b.ins(&Instruction::I64Load(at(sl.fields[4])));
            b.ins(&Instruction::I64Sub);
            b.addr_of_i64();
            b.ins(&Instruction::LocalSet(n));
            b.ins(&Instruction::LocalGet(a));
            b.load_addr(sl.fields[0]);
            load_wrapped(b, a, sl.fields[4]);
            b.addr(stride);
            b.addr_mul();
            b.addr_add();
            b.ins(&Instruction::LocalSet(data));
            self.each(m, b, ShapeWalk::Rel, data, n, stride, elem, line)?;
        }
        // A buffer's `data` is its array's element 0, past the block's header.
        b.ins(&Instruction::LocalGet(a));
        b.load_addr(sl.fields[0]);
        b.addr(arr_data_at());
        b.addr_sub();
        b.ins(&Instruction::Call(self.cx.rt.free));
        self.depth -= 1;
        b.ins(&Instruction::Else);
        self.depth += 1;
        let opt = Type::option(elem.clone());
        let Repr::Agg(ol) = self.cx.repr(&opt, line)? else {
            return internal("an Option that is not an aggregate", line);
        };
        // A step's tag is registered under `normalize_fn_sig`, so the key must be
        // normalized too; a raw key misses the table.
        let step = crate::normalize_fn_sig(&stream_step_sig(elem), &self.cx.types);
        let dsig = self.dispatcher(m, &step, line)?;
        if dsig.ret.out().is_some() {
            let ooff = b.alloc(ol.size, ol.align);
            b.slot(ooff);
        }
        b.ins(&Instruction::LocalGet(a));
        b.addr(sl.fields[2]);
        b.addr_add();
        b.ins(&Instruction::LocalGet(a));
        b.ins(&Instruction::I64Load(at(sl.fields[4])));
        b.ins(&Instruction::LocalGet(a));
        b.ins(&Instruction::I64Load(at(sl.fields[5])));
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::Call(dsig.index));
        // The closing call's answer is never read.
        if let Ret::Words(fl) = &dsig.ret {
            for _ in &fl.parts {
                b.ins(&Instruction::Drop);
            }
        }
        // The stream owns its step, so what the step captured goes with it: a wrapper's
        // step holds the function it was given.
        let f = b.addr_local();
        b.ins(&Instruction::LocalGet(a));
        b.addr(sl.fields[2]);
        b.addr_add();
        b.ins(&Instruction::LocalSet(f));
        self.rel_at(m, b, f, &step, line)?;
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Reads one element from the stream at `s` into `place`; returns an `i32` local, 1 if
    /// there was one. Both `for ... in` and `pull` read through here. It writes a place, not
    /// an `Option<T>`, because a wide payload is boxed and a `for` must not allocate.
    /// Neither arm branches out of itself, so `self.depth` stays right for a caller's `break`.
    fn stream_next(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        s: u32,
        place: Place,
        elem: &Type,
        line: usize,
    ) -> Result<u32, String> {
        let sl = self.stream_layout(line)?;
        let r = self.cx.repr(elem, line)?;
        let stride = self.stride(elem, line)?;
        let has = b.local(ValType::I32);
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::LocalSet(has));
        // A negative tag is a buffer.
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[2])));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64LtS);
        b.ins(&Instruction::If(BlockType::Empty));

        // Buffer: cursor < len yields data[cursor] and steps the cursor.
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[4])));
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[1])));
        b.ins(&Instruction::I64LtU);
        b.ins(&Instruction::If(BlockType::Empty));
        let addr = b.addr_local();
        b.ins(&Instruction::LocalGet(s));
        b.load_addr(sl.fields[0]);
        load_wrapped(b, s, sl.fields[4]);
        b.addr(stride);
        b.addr_mul();
        b.addr_add();
        b.ins(&Instruction::LocalSet(addr));
        match (place, &r) {
            (Place::Local(l), _) => {
                b.ins(&Instruction::LocalGet(addr));
                b.ins(&self.cx.load(elem, 0));
                b.ins(&Instruction::LocalSet(l));
            }
            (Place::Slot(off), Repr::Agg(el)) => {
                b.slot(off);
                b.ins(&Instruction::LocalGet(addr));
                b.copy_of(&el);
            }
            _ => return unsupported("a stream of Unit", line),
        }
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[4])));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::I64Store(at(sl.fields[4])));
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::LocalSet(has));
        b.ins(&Instruction::End);

        b.ins(&Instruction::Else);

        // Producer: a stream that ended stays ended, so `len` latches at 1 and
        // the step is never called again.
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[1])));
        b.ins(&Instruction::I64Eqz);
        b.ins(&Instruction::If(BlockType::Empty));
        let opt = Type::option(elem.clone());
        let Repr::Agg(ol) = self.cx.repr(&opt, line)? else {
            return internal("an Option that is not an aggregate", line);
        };
        // A step's tag is registered under `normalize_fn_sig`, so the key must be
        // normalized too; a raw key misses the table.
        let step = crate::normalize_fn_sig(&stream_step_sig(elem), &self.cx.types);
        let dsig = self.dispatcher(m, &step, line)?;
        let ooff = b.alloc(ol.size, ol.align);
        if dsig.ret.out().is_some() {
            b.slot(ooff);
        }
        b.ins(&Instruction::LocalGet(s));
        b.addr(sl.fields[2]);
        b.addr_add();
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[4])));
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Load(at(sl.fields[5])));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::Call(dsig.index));
        let sum = crate::sum_variants_of(&opt, &self.cx.types).unwrap_or_default();
        let some = vyrn_frontend::sums::option().success();
        let tag = (sum.iter().position(|v| v.name == some))
            .ok_or_else(|| gap("the variant `Some`", line))?;
        // A step that hands its parts over is read off them: the tag word, then the payload's.
        let got = if let Ret::Words(fl) = &dsig.ret {
            let w = fl.locals(b);
            fl.set(b, w);
            b.ins(&Instruction::LocalGet(w));
            b.ins(&Instruction::I64Const(tag as i64));
            b.ins(&Instruction::I64Eq);
            b.ins(&Instruction::If(BlockType::Empty));
            let v = b.local(r.val(self.cx.width).unwrap_or(ValType::I64));
            b.ins(&Instruction::LocalGet(w + 1));
            word_into(b, &self.word2(elem)?);
            b.ins(&Instruction::LocalSet(v));
            Place::Local(v)
        } else {
            let oaddr = b.addr_local();
            b.slot(ooff);
            b.ins(&Instruction::LocalSet(oaddr));
            Self::tag_is(b, oaddr, Some(tag as u64));
            b.ins(&Instruction::If(BlockType::Empty));
            let o = std::slice::from_ref(elem);
            self.bind_payload(b, oaddr, &ol, o, 0, elem, line, false)?
        };
        match (place, got, &r) {
            (Place::Local(d), Place::Local(v), _) => {
                b.ins(&Instruction::LocalGet(v));
                b.ins(&Instruction::LocalSet(d));
            }
            (Place::Slot(d), src, Repr::Agg(el)) => {
                b.slot(d);
                src.addr(b, 0)
                    .ok_or_else(|| gap("a stream payload in a local", line))?;
                b.copy_of(&el);
            }
            _ => return unsupported("a stream element of this shape", line),
        }
        // A boxed payload was copied out above, so free the box but not its
        // contents, which `place` owns (`rel_word`'s boxed arm without the walk).
        if self.word2(elem)? == Word::Boxed {
            let p = b.addr_local();
            b.ins(&Instruction::LocalGet(b.base()));
            b.ins(&Instruction::I64Load(at(ooff + ol.fields[1])));
            b.addr_of_i64();
            b.ins(&Instruction::LocalSet(p));
            b.ins(&Instruction::LocalGet(p))
                .ins(&Instruction::Call(self.cx.rt.free));
        }
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::LocalSet(has));
        b.ins(&Instruction::Else);
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Store(at(sl.fields[1])));
        b.ins(&Instruction::End);
        b.ins(&Instruction::End);

        b.ins(&Instruction::End);
        Ok(has)
    }

    /// Takes the indexable value on the stack apart into fresh locals, not scratch:
    /// a `for` holds its [`Walk`] across its body, and nested walks must not share.
    fn walk(&mut self, b: &mut Frame, ty: &Type, line: usize) -> Result<Walk, String> {
        let addr = b.addr_local();
        b.ins(&Instruction::LocalSet(addr));
        let len = b.local(ValType::I64);
        Ok(match self.cx.resolve(ty) {
            t if t.array_of().is_some() => {
                let inner = t.into_array().expect("an array");
                arr_length(b, addr);
                b.ins(&Instruction::LocalSet(len));
                let stride = self.stride(&inner, line)?;
                Walk {
                    data: addr,
                    skip: arr_data_at(),
                    len,
                    stride,
                    elem: inner,
                    byte: false,
                    holes: None,
                }
            }
            // A fixed array's slot address is element 0.
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), args) => {
                let (inner, n) = inline(&args, line)?;
                b.ins(&Instruction::I64Const(n as i64));
                b.ins(&Instruction::LocalSet(len));
                let stride = self.stride(inner, line)?;
                Walk {
                    data: addr,
                    skip: 0,
                    len,
                    stride,
                    elem: inner.clone(),
                    byte: false,
                    holes: None,
                }
            }
            ref t if t.is_string() => {
                b.ins(&Instruction::LocalGet(addr));
                str_len(b);
                b.ins(&Instruction::LocalSet(len));
                Walk {
                    data: addr,
                    skip: arr_data_at(),
                    len,
                    stride: 1,
                    elem: Type::Int,
                    byte: true,
                    holes: None,
                }
            }
            // The slots start past the length, in the value itself.
            ref t @ Type::App(Head::Intrinsic(Intrinsic::BoundedArray), ref args) => {
                let (inner, _) = inline(args, line)?;
                let l = self.cx.layout(t, line)?;
                b.ins(&Instruction::LocalGet(addr));
                b.ins(&Instruction::I64Load(at(l.fields[bounded_array::LEN])));
                b.ins(&Instruction::LocalSet(len));
                Walk {
                    data: addr,
                    skip: l.fields[bounded_array::INLINE],
                    len,
                    stride: self.stride(inner, line)?,
                    elem: inner.clone(),
                    byte: false,
                    holes: None,
                }
            }
            // A map's keys stand in one column, in insertion order.
            ref t if let Some((key, _)) = t.map_of() => {
                let l = self.cx.layout(t, line)?;
                let mk = self.map_key(key, line)?;
                let (data, holed) = (b.addr_local(), b.local(ValType::I32));
                b.ins(&Instruction::LocalGet(addr))
                    .load_addr(l.fields[map::KEYS]);
                b.ins(&Instruction::LocalSet(data));
                b.ins(&Instruction::LocalGet(addr));
                b.ins(&Instruction::I64Load(at(l.fields[map::LEN])));
                b.ins(&Instruction::LocalSet(len));
                map_holed(b, addr, &l);
                b.ins(&Instruction::LocalSet(holed));
                Walk {
                    data,
                    skip: 0,
                    len,
                    stride: mk.stride(self.cx.width) as u32,
                    elem: key.clone(),
                    byte: false,
                    holes: Some((addr, holed)),
                }
            }
            other => return unsupported(&format!("indexing `{other}`"), line),
        })
    }

    /// Push the address of element `idx` (an `i64` local).
    fn elem_addr(&mut self, b: &mut Frame, w: &Walk, idx: u32) {
        self.elem_base(b, w, idx);
        if w.skip != 0 {
            b.addr(w.skip);
            b.addr_add();
        }
    }

    /// Push the address element `idx` is `w.skip` bytes past, for a load to fold.
    fn elem_base(&mut self, b: &mut Frame, w: &Walk, idx: u32) {
        b.ins(&Instruction::LocalGet(w.data));
        b.ins(&Instruction::LocalGet(idx));
        b.addr_of_i64();
        if let Some((hdr, holed)) = w.holes {
            let at = b.addr_local();
            b.ins(&Instruction::LocalSet(at));
            b.ins(&Instruction::LocalGet(holed));
            b.ins(&Instruction::If(BlockType::Result(self.cx.width.val())));
            b.ins(&Instruction::LocalGet(hdr));
            b.ins(&Instruction::LocalGet(at));
            b.u32_of_addr();
            b.ins(&Instruction::Call(self.cx.rt.map_nth)).addr_of_u32();
            b.ins(&Instruction::Else);
            b.ins(&Instruction::LocalGet(at));
            b.ins(&Instruction::End);
        }
        if w.stride != 1 {
            b.addr(w.stride);
            b.addr_mul();
        }
        b.addr_add();
    }

    /// Writes a `panic` line (`error: `, the message `msg` pushes, the site if `at` names
    /// one) and traps. [`Fn_::core_call`] calls it; the `unreachable` after it is the
    /// core's [`St::Trap`]. The message is evaluated before any byte is written, as in the
    /// other engines, and waits in a local because `write_all` takes three operands.
    fn panic_line(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        at: Option<&str>,
        msg: impl FnOnce(&mut Self, &mut Log, &mut Frame) -> Result<(), String>,
    ) -> Result<(), String> {
        let write_all = self.cx.rt.write_all;
        let tail = at.map_or_else(|| "\n".to_string(), |at| format!(" ({at})\n"));
        let (pre, nl) = (m.intern_bytes("error: "), m.intern(&tail));
        let slot = self.scratch(b, self.cx.width.val(), 7);
        msg(self, m, b)?;
        b.ins(&Instruction::LocalSet(slot));
        b.ins(&Instruction::I32Const(2))
            .hole(pre.0)
            .addr(7)
            .ins(&Instruction::Call(write_all))
            .ins(&Instruction::Drop);
        b.ins(&Instruction::I32Const(2))
            .ins(&Instruction::LocalGet(slot));
        str_bytes(b);
        b.ins(&Instruction::LocalGet(slot));
        str_len32(b);
        b.ins(&Instruction::Call(write_all)).ins(&Instruction::Drop);
        b.hole(nl.0).ins(&Instruction::Call(self.cx.rt.trap));
        Ok(())
    }

    /// Traps at a trap-table row: pushes the row's number and its
    /// value, and `std/runtime`'s `trapAt` supplies the wording. A function with a trap
    /// site parks the pair and branches to it, so a check costs a branch, not a call.
    /// The caller has counted its own `if` in `depth`, so the trap block is `depth - 1`.
    /// `val` is an `i64` local; a row without one passes zero, which `trapAt` never reads.
    fn trap_row(&mut self, b: &mut Frame, rule: vyrn_frontend::trap::Rule, val: Option<u32>) {
        let push_val = |b: &mut Frame| {
            match val {
                Some(v) => b.ins(&Instruction::LocalGet(v)),
                None => b.ins(&Instruction::I64Const(0)),
            };
        };
        match self.trap_site {
            Some((trule, tval)) => {
                b.ins(&Instruction::I32Const(rule.index() as i32));
                b.ins(&Instruction::LocalSet(trule));
                push_val(b);
                b.ins(&Instruction::LocalSet(tval));
                b.ins(&Instruction::Br(self.depth - 1));
            }
            None => {
                b.ins(&Instruction::I32Const(rule.index() as i32));
                push_val(b);
                b.addr(self.cx.rt.trap_table);
                b.ins(&Instruction::Call(self.cx.rt.trap_at));
            }
        }
    }

    /// The check a construct runs for `c`: the row when it is kept, `None` when a pass proved
    /// it. The oracle ([`vyrn_lower::check::Mode::Count`]) counts every row here and runs a
    /// proved one too, which [`Fn_::check_trap`] turns into a failed run.
    fn row(&mut self, m: &mut Log, b: &mut Frame, c: Check) -> Option<Check> {
        let Some(o) = &self.cx.oracle else {
            return (c.verdict == Verdict::Kept).then_some(c);
        };
        b.hole(m.site(self.check_site(&c), true).0);
        b.ins(&Instruction::Call(o.hit));
        Some(c)
    }

    /// The oracle's key for `c`'s row: its body, line, and ordinal, rule and verdict.
    fn check_site(&self, c: &Check) -> (String, u32, String) {
        let verdict = match c.verdict {
            Verdict::Kept => "kept",
            Verdict::Proved => "proved",
        };
        let label = format!("{}\t{}\t{verdict}", c.site.ordinal, c.rule.census());
        (self.core_key.clone(), c.site.line as u32, label)
    }

    /// The `where` check of record name `n` of type `decl`: its constructor
    /// when the check is kept; nothing when a pass proved it, and under the
    /// oracle the predicate over the record's fields, whose failure fails the
    /// run.
    #[allow(clippy::too_many_arguments)]
    fn core_rule_check(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        decl: &TypeDecl,
        n: Name,
        line: usize,
    ) -> Result<(), String> {
        let row = core_check(
            &mut self.core_w,
            line,
            |g| matches!(g, Guard::Rule(m) if *m == n),
        )?;
        let Some(row) = self.row(m, b, row) else {
            return Ok(());
        };
        if row.verdict == Verdict::Kept {
            let ty = self.body().names[n.index()].ty.clone();
            self.core_val(m, b, &Val::Name(n), &ty, line)?;
            self.emit_validation(m, b, decl, &ty, line)?;
            b.ins(&Instruction::Drop);
            return Ok(());
        }
        let pred = vyrn_frontend::ctor::pred_name(&decl.name);
        let ty = self.body().names[n.index()].ty.clone();
        let Some(index) = self.rule_sig(m, decl, &ty, &pred).map(|s| s.index) else {
            return internal(&format!("the predicate `{pred}` outside the link"), line);
        };
        // Each field as a `read` argument: a layout crosses as its address.
        for (f, ty, _) in vyrn_frontend::types::predicate_binds(decl) {
            let at =
                vyrn_frontend::core::Place::Field(Box::new(vyrn_frontend::core::Place::Name(n)), f);
            if let Repr::Agg(_) = self.cx.repr(&ty, line)? {
                let (_, off) = self.core_addr(m, b, &at, line)?;
                self.core_step(b, off);
            } else {
                self.core_read(m, b, &at, line)?;
            }
        }
        b.ins(&Instruction::Call(index));
        self.unless_true(m, b, &row);
        Ok(())
    }

    /// Fails `row` unless the Bool on the stack, a rule's predicate, is true.
    fn unless_true(&mut self, m: &mut Log, b: &mut Frame, row: &Check) {
        b.ins(&Instruction::I32Eqz);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.check_trap(m, b, row, None);
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// The `where` check of the validated integer type `decl` on the value on the stack, built
    /// from the name `n`: its constructor when the check is kept; nothing when a pass proved
    /// it, and under the oracle the predicate, whose failure fails the run. The value stays
    /// on the stack.
    fn core_scalar_check(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        decl: &TypeDecl,
        n: Name,
        line: usize,
    ) -> Result<(), String> {
        let row = core_check(
            &mut self.core_w,
            line,
            |g| matches!(g, Guard::Scalar(k, _) if *k == n),
        )?;
        let Some(row) = self.row(m, b, row) else {
            return Ok(());
        };
        if row.verdict == Verdict::Kept {
            let ty = Type::Named(decl.name.as_str().into());
            return self.emit_validation(m, b, decl, &ty, line);
        }
        let held = (self.predicate_holds(m, b, decl, line)?)
            .ok_or_else(|| defect("a rule check of a type with no rule", line))?;
        self.unless_true(m, b, &row);
        b.ins(&Instruction::LocalGet(held));
        Ok(())
    }

    /// The clause check `c` of the call row after it, where it stands: each comparison of
    /// `atoms`, and `says` where one fails. Its operands are names and literals; no name rides
    /// the operand stack across it ([`Fn_::core_stmts`]).
    fn clause_check(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        c: &Check,
        atoms: &[vyrn_frontend::core::check::Atom],
        or: &[Vec<vyrn_frontend::core::check::Atom>],
        says: &str,
    ) -> Result<(), String> {
        let line = c.site.line;
        // A proof row runs nowhere: a program keeps one only where the logic
        // kernel proved its body (`vyrn_lower::vcgen`), and is refused otherwise.
        if !c.rule.runs() {
            return Ok(());
        }
        let Some(row) = self.row(m, b, c.clone()) else {
            return Ok(());
        };
        let fails = |s: &mut Self, m: &mut Log, b: &mut Frame| -> Result<(), String> {
            b.ins(&Instruction::I32Eqz);
            b.ins(&Instruction::If(BlockType::Empty));
            s.depth += 1;
            if row.verdict == Verdict::Kept {
                let says = Val::Lit(Lit::Str(says.to_string()));
                s.panic_line(m, b, None, |s, m, b| {
                    s.core_val(m, b, &says, &Type::string(), line)
                })?;
                b.ins(&Instruction::Unreachable);
            } else {
                s.check_trap(m, b, &row, None);
            }
            s.depth -= 1;
            b.ins(&Instruction::End);
            Ok(())
        };
        for a in atoms {
            self.clause_atom(m, b, a, line)?;
            fails(self, m, b)?;
        }
        // One case of `or` holds: each case is the `and` of its atoms.
        for (k, case) in or.iter().enumerate() {
            for (j, a) in case.iter().enumerate() {
                self.clause_atom(m, b, a, line)?;
                if j > 0 {
                    b.ins(&Instruction::I32And);
                }
            }
            if case.is_empty() {
                b.ins(&Instruction::I32Const(1));
            }
            if k > 0 {
                b.ins(&Instruction::I32Or);
            }
        }
        if !or.is_empty() {
            fails(self, m, b)?;
        }
        Ok(())
    }

    /// Pushes whether the comparison `a` of a clause holds, as an `i32`.
    fn clause_atom(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: &vyrn_frontend::core::check::Atom,
        line: usize,
    ) -> Result<(), String> {
        let n = Num::of(&self.cx.resolve(&a.ty))
            .ok_or_else(|| defect("a clause over no integer", line))?;
        let exact = a.l.alone().is_some() && a.r.alone().is_some();
        // An exact atom takes no local, so its module is the one sums left alone.
        let wrapped = (!exact).then(|| self.scratch(b, ValType::I32, 9));
        if let Some(w) = wrapped {
            b.ins(&Instruction::I32Const(0));
            b.ins(&Instruction::LocalSet(w));
        }
        for side in [&a.l, &a.r] {
            match side.alone() {
                Some(o) => self.clause_operand(m, b, o, &a.ty, line)?,
                None => {
                    let w = wrapped.ok_or_else(|| gap("a sum in an exact clause", line))?;
                    self.clause_sum(m, b, side, w, line)?
                }
            }
        }
        b.ins(&int_op(a.op, n).ok_or_else(|| defect("a clause with no comparison", line))?);
        if let Some(w) = wrapped {
            b.ins(&Instruction::LocalGet(w));
            b.ins(&Instruction::I32Eqz);
            b.ins(&Instruction::I32And);
        }
        Ok(())
    }

    /// Pushes the operand `o` of a clause of type `ty`.
    fn clause_operand(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        o: &vyrn_frontend::core::check::Operand,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        match (&o.of, o.part.as_deref()) {
            (v, None) => self.core_val(m, b, v, ty, line),
            (Val::Lit(Lit::Str(s)), Some(prelude::BYTE_LENGTH)) => {
                b.ins(&Instruction::I64Const(s.len() as i64));
                Ok(())
            }
            (Val::Name(x), Some(path)) => {
                let at = (path.split('.')).fold(vyrn_frontend::core::Place::Name(*x), |p, f| {
                    vyrn_frontend::core::Place::Field(Box::new(p), f.to_string())
                });
                self.core_read(m, b, &at, line).map(drop)
            }
            _ => unsupported("a clause operand of a literal", line),
        }
    }

    /// Pushes the `Int64` sum `side` of a clause, and sets `wrapped` where a product or a
    /// partial sum leaves `Int64`: the clause states a fact of mathematical integers, so a
    /// sum that wraps fails it.
    fn clause_sum(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        side: &vyrn_frontend::core::check::Side,
        wrapped: u32,
        line: usize,
    ) -> Result<(), String> {
        let (sum, t, next) = (
            self.scratch(b, ValType::I64, 0),
            self.scratch(b, ValType::I64, 1),
            self.scratch(b, ValType::I64, 2),
        );
        let flag = |b: &mut Frame| {
            b.ins(&Instruction::LocalGet(wrapped));
            b.ins(&Instruction::I32Or);
            b.ins(&Instruction::LocalSet(wrapped));
        };
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::LocalSet(sum));
        for (k, o) in side.terms() {
            self.clause_operand(m, b, o, &Type::Int, line)?;
            b.ins(&Instruction::LocalSet(t));
            if *k != 1 {
                // `t * k` stays in `Int64` exactly where `lo <= t <= hi`.
                let (lo, hi) = factor_range(*k);
                for (bound, out) in [(lo, Instruction::I64LtS), (hi, Instruction::I64GtS)] {
                    b.ins(&Instruction::LocalGet(t));
                    b.ins(&Instruction::I64Const(bound));
                    b.ins(&out);
                    flag(b);
                }
                b.ins(&Instruction::LocalGet(t));
                b.ins(&Instruction::I64Const(*k));
                b.ins(&Instruction::I64Mul);
                b.ins(&Instruction::LocalSet(t));
            }
            // `sum + t` wraps exactly where both differ in sign from the result.
            b.ins(&Instruction::LocalGet(sum));
            b.ins(&Instruction::LocalGet(t));
            b.ins(&Instruction::I64Add);
            b.ins(&Instruction::LocalSet(next));
            for x in [sum, t] {
                b.ins(&Instruction::LocalGet(x));
                b.ins(&Instruction::LocalGet(next));
                b.ins(&Instruction::I64Xor);
            }
            b.ins(&Instruction::I64And);
            b.ins(&Instruction::I64Const(0));
            b.ins(&Instruction::I64LtS);
            flag(b);
            b.ins(&Instruction::LocalGet(next));
            b.ins(&Instruction::LocalSet(sum));
        }
        b.ins(&Instruction::LocalGet(sum));
        Ok(())
    }

    /// The failing branch of `row`'s check: its trap, or under the oracle the failure of a
    /// proved row.
    fn check_trap(&mut self, m: &mut Log, b: &mut Frame, row: &Check, val: Option<u32>) {
        match &self.cx.oracle {
            Some(o) if row.verdict == Verdict::Proved => {
                b.hole(m.site(self.check_site(row), false).0);
                b.ins(&Instruction::Call(o.fail));
            }
            _ => match row.rule {
                Raises::Row(rule) => self.trap_row(b, rule, val),
                // A kept `where` check traps inside its type's constructor
                // ([`Fn_::core_rule_check`]), and a kept clause check prints
                // its sentence ([`Fn_::clause_check`]).
                Raises::Where
                | Raises::Clause
                | Raises::Result
                | Raises::Let
                | Raises::Invariant { .. }
                | Raises::Measure { .. }
                | Raises::Depends { .. }
                | Raises::Fields { .. }
                | Raises::Payload
                | Raises::Lane
                | Raises::Near => {
                    b.ins(&Instruction::Unreachable);
                }
            },
        }
    }

    /// Traps unless `idx` is in `0..len`; the compare is unsigned, so it catches a negative.
    fn bounds_check(&mut self, m: &mut Log, b: &mut Frame, w: &Walk, idx: u32, row: &Check) {
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::LocalGet(w.len));
        b.ins(&Instruction::I64GeU);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.check_trap(m, b, row, Some(idx));
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Traps unless all of `idx..idx+span-1` are in `0..len`, with one branch per vector.
    /// `span` is the lane count of the vector. It needs two compares:
    /// `idx + span` wraps for a huge `idx`, but `len - span` cannot, because `len >= 0`.
    fn bounds_check_span(&mut self, m: &mut Log, b: &mut Frame, w: &Walk, idx: u32, row: &Check) {
        let Guard::Span(_, _, span) = row.guard else {
            unreachable!("`core_check` matched a span row")
        };
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64LtS);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::LocalGet(w.len));
        b.ins(&Instruction::I64Const(span));
        b.ins(&Instruction::I64Sub);
        b.ins(&Instruction::I64GtS);
        b.ins(&Instruction::I32Or);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // Report the first lane out of range: `idx` if negative, else `idx + span - 1`.
        let at = b.local(ValType::I64);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I64Const(span - 1));
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64LtS);
        b.ins(&Instruction::Select);
        b.ins(&Instruction::LocalSet(at));
        self.check_trap(m, b, row, Some(at));
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Turns the element address on the stack into the element: a value for a scalar,
    /// the address unchanged for an aggregate.
    fn load_elem(&mut self, b: &mut Frame, w: &Walk, line: usize) -> Result<(), String> {
        if w.byte {
            b.ins(&Instruction::I32Load8U(byte()));
            b.ins(&Instruction::I64ExtendI32U);
            return Ok(());
        }
        match self.cx.repr(&w.elem, line)? {
            Repr::Scalar(_) => {
                b.ins(&self.cx.load(&w.elem, 0));
            }
            Repr::Agg(_) => {}
            Repr::Unit => {
                b.ins(&Instruction::Drop);
            }
        }
        Ok(())
    }

    /// Writes a literal's elements one after another from `dest`. An aggregate element
    /// is built in place, so a nested literal costs no frame.
    fn fixed_elems(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        elem: &Type,
        elems: &[Val],
        line: usize,
    ) -> Result<(), String> {
        let stride = self.stride(elem, line)?;
        let r = self.cx.repr(elem, line)?;
        for i in 0..elems.len() {
            let at = stride * i as u32;
            match &r {
                Repr::Scalar(_) => {
                    let k = dest.base(b, at);
                    self.part(m, b, elems, i, elem, line)?;
                    b.ins(&self.cx.store(elem, k));
                }
                Repr::Agg(l) => self.agg_part(m, b, elems, i, dest.at(at), &l, elem, line)?,
                Repr::Unit => {}
            }
        }
        Ok(())
    }

    /// Writes a record literal's fields at their layout offsets. `order[i]` is the part
    /// that fills the `i`th declared field; the caller joins by name on
    /// [`vyrn_frontend::core::Ctor::Record`].
    #[allow(clippy::too_many_arguments)]
    fn record_into(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        decl: &[Field],
        l: &Layout,
        order: &[usize],
        parts: &[Val],
        line: usize,
    ) -> Result<(), String> {
        for (i, f) in decl.iter().enumerate() {
            match self.cx.repr(&f.ty, line)? {
                Repr::Scalar(_) => {
                    let k = dest.base(b, l.fields[i]);
                    self.part(m, b, parts, order[i], &f.ty, line)?;
                    b.ins(&self.cx.store(&f.ty, k));
                }
                Repr::Agg(fl) => {
                    let at = dest.at(l.fields[i]);
                    self.agg_part(m, b, parts, order[i], at, &fl, &f.ty, line)?;
                }
                // No bytes: the part's row already ran its effects.
                Repr::Unit => {}
            }
        }
        dest.addr(b, 0);
        Ok(())
    }

    /// Pushes part `i` of a literal at type `want`.
    fn part(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        parts: &[Val],
        i: usize,
        want: &Type,
        line: usize,
    ) -> Result<(), String> {
        self.core_val(m, b, &parts[i], want, line)
    }

    /// Leaves aggregate part `i` at `dest`, the parent's storage at the part's offset.
    /// A part its own row already wrote there ([`Fn_::core_part_at`]) is skipped.
    #[allow(clippy::too_many_arguments)]
    fn agg_part(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        parts: &[Val],
        i: usize,
        dest: Dest,
        l: &Layout,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if self.part_built(&parts[i]).is_some() {
            return Ok(());
        }
        dest.addr(b, 0);
        self.core_val(m, b, &parts[i], ty, line)?;
        agg_landed(b, l, false);
        Ok(())
    }

    /// Builds the `Array<inner>` literal `elems` and stores its block at `dest`, leaving
    /// `dest`'s address, as [`Fn_::core_make`] expects. `taken` is the block a part built
    /// in place already took ([`PartIn::Buffer`]).
    #[allow(clippy::too_many_arguments)]
    fn array_lit_heap(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        inner: &Type,
        elems: &[Val],
        taken: Option<u32>,
        line: usize,
        used: bool,
    ) -> Result<Type, String> {
        let to = dest.base(b, 0);
        self.array_word(m, b, inner, elems, taken, line)?;
        b.store_addr(to);
        dest.addr(b, 0);
        self.dest_used = used;
        Ok(Type::array(inner.clone()))
    }

    /// Pushes the block of the `Array<inner>` literal `elems`, with `len == cap == n`.
    /// The empty array is block 0, which nothing allocates or writes.
    fn array_word(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        inner: &Type,
        elems: &[Val],
        taken: Option<u32>,
        line: usize,
    ) -> Result<(), String> {
        let n = elems.len();
        if n == 0 {
            b.addr(0);
            return Ok(());
        }
        let buf = match taken {
            Some(buf) => buf,
            None => self.heap_buf(b, arr_data_at() + self.extent(inner, n, line)?),
        };
        self.fixed_elems(m, b, Dest::Addr(buf, arr_data_at()), inner, elems, line)?;
        self.arr_header(b, buf, n);
        b.ins(&Instruction::LocalGet(buf));
        Ok(())
    }

    /// Writes `len` and `cap`, both `n`, into the fresh `Array` block in local `buf`: a
    /// literal's block is exactly full, so the first `push` grows it.
    fn arr_header(&self, b: &mut Frame, buf: u32, n: usize) {
        for f in [arr_len(), arr_cap()] {
            b.ins(&Instruction::LocalGet(buf));
            b.ins(&Instruction::I64Const(n as i64));
            b.ins(&Instruction::I64Store(at(f)));
        }
    }

    fn heap_buf(&mut self, b: &mut Frame, bytes: u32) -> u32 {
        let buf = b.addr_local();
        b.ins(&Instruction::I64Const(bytes.max(1) as i64));
        b.ins(&Instruction::Call(self.cx.rt.malloc));
        b.ins(&Instruction::LocalSet(buf));
        self.blocks.push(buf);
        buf
    }

    /// Converts `[N x T]` to an `Array` over a heap copy of the elements. It copies
    /// because the array outlives the frame and `push` moves its block.
    fn heapify(&mut self, b: &mut Frame, from: &Type, n: usize, line: usize) -> Result<(), String> {
        let src = b.addr_local();
        b.ins(&Instruction::LocalSet(src));
        if n == 0 {
            b.addr(0);
        } else {
            let bytes = self.extent(from, n, line)?;
            let buf = b.addr_local();
            b.ins(&Instruction::I64Const(i64::from(arr_data_at() + bytes)));
            b.ins(&Instruction::Call(self.cx.rt.malloc));
            b.ins(&Instruction::LocalTee(buf));
            b.offset(arr_data_at());
            b.ins(&Instruction::LocalGet(src));
            b.copy(bytes);
            self.arr_header(b, buf, n);
            b.ins(&Instruction::LocalGet(buf));
        }
        Ok(())
    }

    /// Parks the receiver of a `std/runtime` array operation: returns the element type,
    /// the stride and the local holding the receiver.
    fn arr_recv(
        &mut self,
        b: &mut Frame,
        aty: &Type,
        verb: &str,
        line: usize,
    ) -> Result<(Type, i32, u32), String> {
        let Some(elem) = self.cx.resolve(aty).into_array() else {
            return unsupported(&format!("`{verb}` on `{aty}`"), line);
        };
        let stride = self.stride(&elem, line)? as i32;
        let src = b.addr_local();
        b.ins(&Instruction::LocalSet(src));
        Ok((elem, stride, src))
    }

    /// Emits a `std/runtime` array operation on the receiver on the stack, and leaves the
    /// array it rebuilt, which the core's store puts back in the receiver's place.
    /// `rest` holds the second argument; `clear` has none. An operand goes to a local first, so
    /// no call operand is on the stack while user code runs.
    ///
    /// `push` stores the element here, because the runtime knows the stride but not the type.
    fn arr_rebuild(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        aty: &Type,
        rest: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        // `@copyFromParts` is `@copyFrom` of elements whose copy the walk below runs.
        let verb = name.trim_start_matches('@').trim_end_matches("Parts");
        let operand = || match rest {
            [(v, _)] => Ok(v),
            _ => internal(&format!("`{name}` with no operand"), line),
        };
        let of = self.cx.resolve(aty);
        if let (Some((Intrinsic::BoundedArray, inner, n)), "push") = (of.as_inline(), verb) {
            let at = self.cx.layout(aty, line)?.fields[bounded_array::INLINE];
            let stride = self.stride(inner, line)?;
            let (hdr, last) = (b.addr_local(), b.local(ValType::I64));
            b.ins(&Instruction::LocalTee(hdr));
            b.ins(&Instruction::I64Const(n as i64));
            b.ins(&Instruction::Call(self.cx.rt.bounded_push));
            b.ins(&Instruction::LocalSet(last));
            self.store_elem(m, b, hdr, at, last, stride, inner, operand()?, line)?;
            b.ins(&Instruction::LocalGet(hdr));
            return Ok(aty.clone());
        }
        let (elem, stride, src) = self.arr_recv(b, aty, verb, line)?;
        let rt = &self.cx.rt;
        let (call, arg) = match verb {
            "clear" => (rt.arr_clear, None),
            "reserve" => (rt.arr_reserve, Some((ValType::I64, Type::Int))),
            "append" => (rt.arr_append, Some((self.cx.width.val(), aty.clone()))),
            "copyFrom" => (rt.arr_copy_from, Some((self.cx.width.val(), aty.clone()))),
            "push" => return self.arr_push(m, b, &elem, stride, src, operand()?, line),
            _ => return unsupported(&format!("`{name}` rebuilds no array"), line),
        };
        let arg = match arg {
            Some((vt, t)) => {
                let x = b.local(vt);
                self.core_val(m, b, operand()?, &t, line)?;
                b.ins(&Instruction::LocalSet(x));
                Some(x)
            }
            None => None,
        };
        // `clear` and `copyFrom` release the elements they drop, `copyFrom` gives each copied
        // element its own heap, and `append` frees the buffer it moved the elements out of.
        // `a.copyFrom(a)` moves nothing, so it walks nothing.
        let other = match (verb, arg) {
            ("copyFrom", Some(x)) if self.walks(false, &elem) => {
                let other = b.local(ValType::I32);
                b.ins(&Instruction::LocalGet(src));
                b.ins(&Instruction::LocalGet(x));
                b.addr_ne();
                b.ins(&Instruction::LocalSet(other));
                Some(other)
            }
            _ => None,
        };
        if verb == "clear" {
            self.arr_elems(m, b, true, src, stride, &elem, line)?;
        }
        if let Some(other) = other {
            self.arr_elems_if(m, b, other, true, src, stride, &elem, line)?;
        }
        b.ins(&Instruction::LocalGet(src));
        if verb != "clear" {
            b.addr(stride as u32);
        }
        if let Some(x) = arg {
            b.ins(&Instruction::LocalGet(x));
        }
        b.ins(&Instruction::Call(call));
        // The block that holds the array afterwards; `clear` keeps the receiver's.
        let to = match verb {
            "clear" => src,
            _ => {
                let to = b.addr_local();
                b.ins(&Instruction::LocalSet(to));
                to
            }
        };
        match (verb, arg) {
            ("copyFrom", _) => {
                if let Some(other) = other {
                    self.arr_elems_if(m, b, other, false, to, stride, &elem, line)?;
                }
            }
            ("append", Some(x)) => {
                b.ins(&Instruction::LocalGet(x));
                b.ins(&Instruction::Call(self.cx.rt.free));
            }
            _ => {}
        }
        b.ins(&Instruction::LocalGet(to));
        Ok(Type::array(elem))
    }

    /// `push` of `v` on the array whose block is in local `src`: the test for room and the new
    /// length here, and a call only for the growth. Leaves the block that holds the array.
    /// A layout may lie in the block the growth leaves, so that is freed after the store.
    /// A growth also writes the field the array was taken from.
    #[allow(clippy::too_many_arguments)]
    fn arr_push(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        elem: &Type,
        stride: i32,
        src: u32,
        v: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let inside = matches!(self.cx.repr(elem, line)?, Repr::Agg(_));
        let last = b.local(ValType::I64);
        let to = match inside {
            true => {
                let to = b.addr_local();
                b.ins(&Instruction::LocalGet(src));
                b.ins(&Instruction::LocalSet(to));
                to
            }
            false => src,
        };
        arr_length(b, src);
        b.ins(&Instruction::LocalTee(last));
        arr_capacity(b, src);
        b.ins(&Instruction::I64GeU);
        b.ins(&Instruction::If(BlockType::Empty));
        b.ins(&Instruction::LocalGet(src));
        if !inside {
            b.ins(&Instruction::LocalGet(src));
        }
        b.addr(stride as u32);
        b.ins(&Instruction::Call(self.cx.rt.arr_grow));
        b.ins(&Instruction::LocalSet(to));
        if !inside {
            b.ins(&Instruction::Call(self.cx.rt.free));
        }
        if let Some(field) = self.core_w.back.take() {
            self.depth += 1;
            let (_, off) = self.core_addr(m, b, &field, line)?;
            b.ins(&Instruction::LocalGet(to));
            b.store_addr(off.unwrap_or(0));
            self.depth -= 1;
            self.core_w.pushed = true;
        }
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(to));
        b.ins(&Instruction::LocalGet(last));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::I64Store(at(arr_len())));
        self.store_elem(m, b, to, arr_data_at(), last, stride as u32, elem, v, line)?;
        if inside {
            self.moved_if(b, src, to, |c, b| {
                b.ins(&Instruction::LocalGet(src));
                b.ins(&Instruction::Call(c.cx.rt.free));
                Ok(())
            })?;
        }
        b.ins(&Instruction::LocalGet(to));
        Ok(Type::array(elem.clone()))
    }

    /// Releases (`rel`) or copies each element of the `Array<elem>` in local `a`, as [`Fn_::each`] walks a buffer.
    #[allow(clippy::too_many_arguments)]
    fn arr_elems(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        rel: bool,
        a: u32,
        stride: i32,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        if !self.walks(rel, elem) {
            return Ok(());
        }
        let (n, data) = (b.addr_local(), b.addr_local());
        arr_length(b, a);
        b.addr_of_i64();
        b.ins(&Instruction::LocalSet(n));
        arr_data(b, a);
        b.ins(&Instruction::LocalSet(data));
        let walk = if rel { ShapeWalk::Rel } else { ShapeWalk::Copy };
        self.each(m, b, walk, data, n, stride as u32, elem, line)
    }

    /// [`Fn_::arr_elems`] under `if cond`, where `cond` is an `i32` local.
    #[allow(clippy::too_many_arguments)]
    fn arr_elems_if(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        cond: u32,
        rel: bool,
        a: u32,
        stride: i32,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        b.ins(&Instruction::LocalGet(cond));
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.arr_elems(m, b, rel, a, stride, elem, line)?;
        b.ins(&Instruction::End);
        self.depth -= 1;
        Ok(())
    }

    /// Emits `then` for the array whose block `to` is not the block `from` it had.
    fn moved_if(
        &mut self,
        b: &mut Frame,
        from: u32,
        to: u32,
        then: impl FnOnce(&mut Self, &mut Frame) -> Result<(), String>,
    ) -> Result<(), String> {
        b.ins(&Instruction::LocalGet(from));
        b.ins(&Instruction::LocalGet(to));
        b.addr_ne();
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        then(self, b)?;
        b.ins(&Instruction::End);
        self.depth -= 1;
        Ok(())
    }

    /// Stores `v` as element `idx` of the slots `skip` bytes past the address in `data`.
    #[allow(clippy::too_many_arguments)]
    fn store_elem(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        data: u32,
        skip: u32,
        idx: u32,
        stride: u32,
        elem: &Type,
        v: &Val,
        line: usize,
    ) -> Result<(), String> {
        let w = Walk {
            data,
            skip,
            len: idx,
            stride,
            elem: elem.clone(),
            byte: false,
            holes: None,
        };
        self.elem_addr(b, &w, idx);
        let r = self.cx.repr(elem, line)?;
        self.core_val(m, b, v, elem, line)?;
        match &r {
            Repr::Scalar(_) => {
                b.ins(&self.cx.store(elem, 0));
            }
            Repr::Agg(_) => {
                b.copy(stride);
            }
            Repr::Unit => {
                b.ins(&Instruction::Drop);
            }
        }
        Ok(())
    }

    /// Pushes the address the `len` of the `Array` or `BoundedArray` whose slot address is in
    /// local `slot` is relative to, and returns its offset there: an `Array`'s block, a
    /// `BoundedArray`'s header. Only a non-empty `Array` reaches it, so the block is its own.
    fn len_base(&self, b: &mut Frame, slot: u32, aty: &Type, line: usize) -> Result<u32, String> {
        match self.cx.resolve(aty) {
            t if t.array_of().is_some() => {
                b.ins(&Instruction::LocalGet(slot));
                Ok(arr_len())
            }
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => {
                b.ins(&Instruction::LocalGet(slot));
                Ok(self.cx.layout(aty, line)?.fields[bounded_array::LEN])
            }
            _ => unsupported(&format!("removing from `{aty}`"), line),
        }
    }

    fn pop_at(
        &mut self,
        b: &mut Frame,
        slot: u32,
        aty: &Type,
        line: usize,
    ) -> Result<Type, String> {
        let elem = match self.cx.resolve(aty) {
            t if t.array_of().is_some() => t.into_array().expect("an array"),
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), args) => {
                inline(&args, line)?.0.clone()
            }
            _ => return unsupported(&format!("`pop` on `{aty}`"), line),
        };
        let opt = Type::option(elem.clone());
        let ol = self.cx.layout(&opt, line)?;
        let out = b.alloc(ol.size, ol.align);
        // Write `None` first; the `Some` arm overwrites the tag and payload in place.
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64Store(at(out + ol.fields[0])));
        for f in &ol.fields[1..] {
            b.ins(&Instruction::LocalGet(b.base()));
            b.ins(&Instruction::I64Const(0));
            b.ins(&Instruction::I64Store(at(out + f)));
        }
        b.ins(&Instruction::LocalGet(slot));
        let w = self.walk(b, aty, line)?;
        b.ins(&Instruction::LocalGet(w.len));
        b.ins(&Instruction::I64Eqz);
        b.ins(&Instruction::I32Eqz);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        let last = b.local(ValType::I64);
        let len_at = self.len_base(b, slot, aty, line)?;
        b.ins(&Instruction::LocalGet(w.len));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Sub);
        b.ins(&Instruction::LocalTee(last));
        b.ins(&Instruction::I64Store(at(len_at)));
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Store(at(out + ol.fields[0])));
        b.slot(out + ol.fields[1]);
        self.elem_addr(b, &w, last);
        self.load_elem(b, &w, line)?;
        // A two-word element is already two payload words: one copy, no encoding.
        if self.word2(&elem)? == Word::Inline2 {
            b.copy(16);
        } else {
            self.encode_word2(b, &elem, line)?;
            b.ins(&Instruction::I64Store(at(0)));
        }
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.slot(out);
        Ok(opt)
    }

    /// Emits `swapRemove` on the array whose address is in local `slot`, at the index `index` names.
    fn swap_remove_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        slot: u32,
        aty: &Type,
        row: Option<Check>,
        index: &Val,
        line: usize,
    ) -> Result<Type, String> {
        b.ins(&Instruction::LocalGet(slot));
        let w = self.walk(b, aty, line)?;
        self.core_val(m, b, index, &Type::Int, line)?;
        let idx = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(idx));
        if let Some(row) = row {
            self.bounds_check(m, b, &w, idx, &row);
        }
        // Take the removed element before the last one overwrites it; they can be one address.
        let taken = self.take_elem(b, &w, idx, line)?;
        let last = b.local(ValType::I64);
        let len_at = self.len_base(b, slot, aty, line)?;
        b.ins(&Instruction::LocalGet(w.len));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Sub);
        b.ins(&Instruction::LocalTee(last));
        b.ins(&Instruction::I64Store(at(len_at)));
        self.elem_addr(b, &w, idx);
        self.elem_addr(b, &w, last);
        b.copy(w.stride);
        give(b, taken);
        Ok(w.elem)
    }

    /// Emits `replace` on the array whose address is in local `slot`: stores `v` at the
    /// index `index` names and hands back the element it displaced.
    #[allow(clippy::too_many_arguments)]
    fn replace_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        slot: u32,
        aty: &Type,
        row: Option<Check>,
        index: &Val,
        v: &Val,
        line: usize,
    ) -> Result<Type, String> {
        b.ins(&Instruction::LocalGet(slot));
        let w = self.walk(b, aty, line)?;
        self.core_val(m, b, index, &Type::Int, line)?;
        let idx = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(idx));
        if let Some(row) = row {
            self.bounds_check(m, b, &w, idx, &row);
        }
        let taken = self.take_elem(b, &w, idx, line)?;
        match self.cx.repr(&w.elem, line)? {
            Repr::Unit => {}
            Repr::Scalar(_) => {
                self.elem_addr(b, &w, idx);
                self.core_val(m, b, v, &w.elem, line)?;
                b.ins(&self.cx.store(&w.elem, 0));
            }
            Repr::Agg(el) => {
                self.elem_addr(b, &w, idx);
                self.core_val(m, b, v, &w.elem, line)?;
                b.copy_of(&el);
            }
        }
        give(b, taken);
        Ok(w.elem)
    }

    /// Copies element `idx` of `w` out before a store overwrites it: into a local for a
    /// scalar, a slot for an aggregate. A `Unit` element has no bytes to take, and the call
    /// row hands back nothing.
    fn take_elem(
        &mut self,
        b: &mut Frame,
        w: &Walk,
        idx: u32,
        line: usize,
    ) -> Result<Option<Place>, String> {
        Ok(match self.cx.repr(&w.elem, line)? {
            Repr::Unit => None,
            Repr::Scalar(v) => {
                let l = b.local(v);
                self.elem_addr(b, w, idx);
                self.load_elem(b, w, line)?;
                b.ins(&Instruction::LocalSet(l));
                Some(Place::Local(l))
            }
            Repr::Agg(el) => {
                let off = b.alloc(el.size, el.align);
                b.slot(off);
                self.elem_addr(b, w, idx);
                b.copy_of(&el);
                Some(Place::Slot(off))
            }
        })
    }

    /// Encodes the value on the stack into an `Option`'s first payload word.
    fn encode_word2(&mut self, b: &mut Frame, t: &Type, line: usize) -> Result<(), String> {
        match self.word2(t)? {
            Word::Direct => {}
            Word::Void => {
                b.ins(&Instruction::I64Const(0));
            }
            Word::Ext(_) => {
                b.ins(&Instruction::I64ExtendI32U);
            }
            Word::Float(v) => float_into_word(b, v),
            Word::Boxed => self.box_value(b, t, line)?,
            // `build_sum2` copies a two-word payload whole.
            Word::Inline2 => return unsupported("an Option of a two-word payload", line),
        }
        Ok(())
    }
}

/// The variants of a sum type. `Option` and `Result` are `{ i1 tag, i64 w0, i64 w1 }`,
/// so a `Ref` fits inline; a user enum is `{ i64 tag, i64 p0, .. }`, one word per payload
/// slot of its widest variant.
type Sum = Vec<EnumVariant>;

/// How one payload travels inside a sum's `i64` word.
#[derive(PartialEq)]
enum Word {
    /// It is the word.
    Direct,
    /// A `Unit` payload: no bytes, so the word is 0 and nothing reads it.
    Void,
    /// A narrower integer scalar, zero-extended into the word.
    Ext(ValType),
    /// A float's bits, reinterpreted (and zero-extended for `f32`). `Ext` would emit
    /// `i64.extend_i32_u` on an `f64`, which fails validation.
    Float(ValType),
    /// Two words side by side, no heap (a `Ref` or a stored `fn`).
    Inline2,
    /// The word is a pointer to it.
    Boxed,
}

/// Turns the `i64` word on the stack back into the payload `k` encoded: the inverse of
/// [`Fn_::encode_word2`] for a payload that is the word.
fn word_into(b: &mut Frame, k: &Word) {
    match k {
        Word::Ext(_) | Word::Float(ValType::F32) => {
            b.ins(&Instruction::I32WrapI64);
        }
        _ => {}
    }
    match k {
        Word::Float(ValType::F32) => {
            b.ins(&Instruction::F32ReinterpretI32);
        }
        Word::Float(_) => {
            b.ins(&Instruction::F64ReinterpretI64);
        }
        _ => {}
    }
}

/// Turns the float on the stack into a sum payload's `i64` word by its bits, not its value.
fn float_into_word(b: &mut Frame, v: ValType) {
    if v == ValType::F32 {
        b.ins(&Instruction::I32ReinterpretF32);
        b.ins(&Instruction::I64ExtendI32U);
    } else {
        b.ins(&Instruction::I64ReinterpretF64);
    }
}

impl<'p> Fn_<'_, 'p> {
    /// Whether a value of `ty` transitively owns heap, by the frontend's predicate.
    fn owns_heap(&self, ty: &Type) -> bool {
        vyrn_frontend::declared::owns_heap(&self.cx.sub(ty), &self.cx.types)
    }

    /// Whether a copy of a `ty` value does more than copy its bytes: it owns heap, or holds
    /// a type with an `impl Copy`. A moved value runs no `impl Copy`.
    fn dups(&self, ty: &Type) -> bool {
        self.owns_heap(ty)
            || self.dup == Dup::Fresh && self.cx.world.ownership.proto.runs_copy(&self.cx.sub(ty))
    }

    /// Emits `x.copy()`: replaces the value on the stack with one that shares no heap.
    /// A `String` is duplicated in place; an `Array` and an aggregate are copied as bytes
    /// and then by [`Fn_::copy_at`].
    fn copy_stack(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if !self.dups(ty) {
            return Ok(());
        }
        let own = self.own_copy(ty).is_some();
        match self.cx.repr(ty, line)? {
            Repr::Agg(l) => {
                let src = b.addr_local();
                b.ins(&Instruction::LocalSet(src));
                let off = b.alloc(l.size, l.align);
                b.slot(off);
                b.ins(&Instruction::LocalGet(src));
                b.copy_of(&l);
                let a = b.addr_local();
                b.slot(off);
                b.ins(&Instruction::LocalSet(a));
                self.copy_at(m, b, a, ty, line)?;
                b.ins(&Instruction::LocalGet(a));
                Ok(())
            }
            // An `Array`'s block, copied from the word on the stack.
            Repr::Scalar(_) if !own && let Some(inner) = self.cx.represented(ty).array_of() => {
                let stride = self.stride(&inner, line)?;
                let (nb, n) = self.arr_dup(b, stride);
                self.arr_walk(m, b, nb, n, stride, &inner, line)?;
                b.ins(&Instruction::LocalGet(nb));
                Ok(())
            }
            // Any other word: the copy walk writes the copy over the word it reads.
            Repr::Scalar(t) => {
                let v = b.local(t);
                b.ins(&Instruction::LocalSet(v));
                let l = self.cx.layout(ty, line)?;
                let off = b.alloc(l.size, l.align);
                b.slot(off);
                b.ins(&Instruction::LocalGet(v));
                b.ins(&self.cx.store(ty, 0));
                let a = b.addr_local();
                b.slot(off);
                b.ins(&Instruction::LocalSet(a));
                self.copy_at(m, b, a, ty, line)?;
                b.ins(&Instruction::LocalGet(a));
                b.ins(&self.cx.load(ty, 0));
                Ok(())
            }
            _ => unsupported(&format!("`copy` of `{ty}`"), line),
        }
    }

    /// Replaces the `String` pointer on the stack with a fresh buffer of the same bytes.
    /// Every `String` a `copy` reaches comes through here, as do `@str` of a `String`
    /// and of a `Bool`.
    fn str_dup(&mut self, b: &mut Frame) {
        let (s, n, d) = (b.addr_local(), b.addr_local(), b.addr_local());
        b.ins(&Instruction::LocalSet(s));
        b.ins(&Instruction::LocalGet(s));
        str_len32(b);
        b.ins(&Instruction::LocalSet(n));
        b.ins(&Instruction::LocalGet(n));
        b.ins(&Instruction::LocalGet(n));
        self.arena_route(b, true);
        b.ins(&Instruction::Call(self.cx.rt.str_new));
        self.arena_route(b, false);
        b.ins(&Instruction::LocalTee(d));
        str_bytes(b);
        b.ins(&Instruction::LocalGet(s));
        str_bytes(b);
        b.ins(&Instruction::LocalGet(n));
        b.ins(&MEMORY_COPY);
        b.ins(&Instruction::LocalGet(d));
    }

    /// Allocates `bytes + 1` bytes, copies `live` bytes from `src` into them, and returns
    /// the local holding the block. The extra byte keeps an empty copy from asking for zero.
    ///
    /// Under [`Dup::Moved`] the block at `src` moved, and the local holds where it lies.
    fn dup_buf(&mut self, b: &mut Frame, src: u32, live: u32, bytes: u32) -> u32 {
        let nb = b.addr_local();
        if self.dup == Dup::Moved {
            self.moved(b, src, nb);
            return nb;
        }
        b.ins(&Instruction::LocalGet(bytes));
        b.addr(1);
        b.addr_add();
        b.i64_of_addr();
        b.ins(&Instruction::Call(self.cx.rt.malloc));
        b.ins(&Instruction::LocalSet(nb));
        b.ins(&Instruction::LocalGet(nb));
        b.ins(&Instruction::LocalGet(src));
        b.ins(&Instruction::LocalGet(live));
        b.ins(&MEMORY_COPY);
        nb
    }

    /// Sets `nb` to where the block another instance laid out at `src` lies in this memory. An
    /// audited build counts the block as made here.
    fn moved(&self, b: &mut Frame, src: u32, nb: u32) {
        b.ins(&Instruction::LocalGet(src))
            .addr(STATICS_LIMIT + moved_by(self.cx.width))
            .load_addr(0)
            .addr_add()
            .ins(&Instruction::LocalSet(nb));
        self.arrived(b, nb);
    }

    /// Counts the block at `p`, which another instance made, in an audited build.
    fn arrived(&self, b: &mut Frame, p: u32) {
        if self.cx.audit {
            b.ins(&Instruction::LocalGet(p))
                .ins(&Instruction::Call(self.cx.rt.audit_arrive));
        }
    }

    /// Whether [`Fn_::each`] has work for an `elem`. A release walks only an element with a
    /// release row, the proof that the container owns it. A copy walks any element that
    /// reaches heap, released or not.
    fn walks(&self, rel: bool, elem: &Type) -> bool {
        match rel {
            true => self.cx.world.ownership.proto.release_kind(elem).is_some(),
            false => self.dups(elem),
        }
    }

    /// Walks each of the first `count` elements of `buf`.
    fn each(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        walk: ShapeWalk,
        buf: u32,
        count: u32,
        stride: u32,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        let visits = match walk {
            ShapeWalk::Rel => self.walks(true, elem),
            ShapeWalk::Copy | ShapeWalk::Move => self.walks(false, elem),
            ShapeWalk::Hold => self.holds_task(elem),
        };
        if !visits {
            return Ok(());
        }
        let i = b.addr_local();
        let p = b.addr_local();
        b.addr(0);
        b.ins(&Instruction::LocalSet(i));
        let out = self.depth;
        b.ins(&Instruction::Block(BlockType::Empty));
        self.depth += 1;
        let again = self.depth;
        b.ins(&Instruction::Loop(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(i));
        b.ins(&Instruction::LocalGet(count));
        b.addr_ge();
        let leave = self.br_to(out);
        b.ins(&Instruction::BrIf(leave));
        b.ins(&Instruction::LocalGet(buf));
        b.ins(&Instruction::LocalGet(i));
        if stride != 1 {
            b.addr(stride);
            b.addr_mul();
        }
        b.addr_add();
        b.ins(&Instruction::LocalSet(p));
        match walk {
            ShapeWalk::Rel => self.rel_at(m, b, p, elem, line)?,
            ShapeWalk::Copy | ShapeWalk::Move => self.copy_at(m, b, p, elem, line)?,
            ShapeWalk::Hold => self.hold_at(m, b, p, elem, line)?,
        }
        b.ins(&Instruction::LocalGet(i));
        b.addr(1);
        b.addr_add();
        b.ins(&Instruction::LocalSet(i));
        let back = self.br_to(again);
        b.ins(&Instruction::Br(back));
        b.ins(&Instruction::End);
        self.depth -= 1;
        b.ins(&Instruction::End);
        self.depth -= 1;
        Ok(())
    }

    /// Gives the copy of a `ty` value at `a` its own heap. The walk is a call, as a release is
    /// ([`Fn_::rel_at`]); [`Fn_::copy_body`] states it once per type.
    fn copy_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if !self.dups(ty) {
            return Ok(());
        }
        let walk = match self.dup {
            Dup::Fresh => ShapeWalk::Copy,
            Dup::Moved => ShapeWalk::Move,
        };
        let f = self.shape_fn(m, walk, ty, line);
        b.ins(&Instruction::LocalGet(a)).ins(&Instruction::Call(f));
        Ok(())
    }

    /// Whether a `ty` value holds a task handle.
    fn holds_task(&self, ty: &Type) -> bool {
        vyrn_frontend::types::contains_task(&self.cx.sub(ty), &self.cx.types)
    }

    /// Records the running task as the holder of each task handle the `ty` value at `a`
    /// holds (`std/task`'s `taskHold`). The walk is a call, as a release is.
    fn hold_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if !self.holds_task(ty) {
            return Ok(());
        }
        if self.cx.resolve(ty).task_of().is_some() {
            b.ins(&Instruction::LocalGet(a)).ins(&self.cx.load(ty, 0));
            return self.hold_handle(b, line);
        }
        let f = self.shape_fn(m, ShapeWalk::Hold, ty, line);
        b.ins(&Instruction::LocalGet(a)).ins(&Instruction::Call(f));
        Ok(())
    }

    /// `taskHold` of the task whose handle, its block's address, is on the stack.
    fn hold_handle(&mut self, b: &mut Frame, line: usize) -> Result<(), String> {
        b.ins(&Instruction::I64Load(mem_arg(0, 3)))
            .ins(&Instruction::Call(self.cx.task("taskHold", line)?));
        Ok(())
    }

    /// Emits the walk [`Fn_::hold_at`] calls, over the parts of `ty` that hold a handle.
    fn hold_body(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        let t = self.cx.resolve(ty);
        match &t {
            ref arr_ty if let Some(inner) = arr_ty.array_of() => {
                let stride = self.stride(inner, line)?;
                let (n, data) = (b.addr_local(), b.addr_local());
                let h = arr_word(b, a);
                arr_length(b, h);
                b.addr_of_i64();
                b.ins(&Instruction::LocalSet(n));
                arr_data(b, h);
                b.ins(&Instruction::LocalSet(data));
                self.each(m, b, ShapeWalk::Hold, data, n, stride, inner, line)
            }
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => {
                self.bounded_each(m, b, ShapeWalk::Hold, a, &t, line)
            }
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), args) => {
                let (inner, n) = inline(args, line)?;
                let stride = self.stride(inner, line)?;
                let count = b.addr_local();
                b.addr(n as u32);
                b.ins(&Instruction::LocalSet(count));
                self.each(m, b, ShapeWalk::Hold, a, count, stride, inner, line)
            }
            // A key is a `String` or a number, so only the values hold handles.
            ref map_ty if let Some((kt, vt)) = map_ty.map_of() => {
                let l = self.cx.layout(&t, line)?;
                let stride = self.stride(vt, line)?;
                let ks = self.map_key(kt, line)?.stride(self.cx.width);
                self.map_settle(b, a, &l, ks, stride as i32);
                let (n, buf) = (b.addr_local(), b.addr_local());
                load_wrapped(b, a, l.fields[map::LEN]);
                b.ins(&Instruction::LocalSet(n));
                b.ins(&Instruction::LocalGet(a));
                b.load_addr(l.fields[map::VALS]);
                b.ins(&Instruction::LocalSet(buf));
                self.each(m, b, ShapeWalk::Hold, buf, n, stride, vt, line)
            }
            Type::Record(_) => {
                let l = self.cx.layout(&t, line)?;
                let fields = (self.cx.fields(&t))
                    .ok_or_else(|| gap(&format!("the fields of `{t}`"), line))?;
                for (i, f) in fields.iter().enumerate() {
                    if self.holds_task(&f.ty) {
                        let p = b.addr_local();
                        b.ins(&Instruction::LocalGet(a))
                            .offset(l.fields[i])
                            .ins(&Instruction::LocalSet(p));
                        self.hold_at(m, b, p, &f.ty, line)?;
                    }
                }
                Ok(())
            }
            Type::Enum(_) => {
                let l = self.cx.layout(&t, line)?;
                let vs = self.cx.sum_vs(&t).unwrap_or_default();
                for (tag, var) in vs.iter().enumerate() {
                    if !var.payload.iter().any(|p| self.holds_task(p)) {
                        continue;
                    }
                    tag_eq(b, a, tag as i64);
                    b.ins(&Instruction::If(BlockType::Empty));
                    self.depth += 1;
                    for (j, pty) in var.payload.iter().enumerate() {
                        if !self.holds_task(pty) {
                            continue;
                        }
                        let off = l.fields[self.cx.payload_slot(&var.payload, j)];
                        match self.word2(pty)? {
                            Word::Boxed => {
                                let p = b.addr_local();
                                load_wrapped(b, a, off);
                                b.ins(&Instruction::LocalSet(p));
                                self.hold_at(m, b, p, pty, line)?;
                            }
                            Word::Ext(_) | Word::Direct
                                if self.cx.resolved(pty).array_of().is_some() =>
                            {
                                let p = self.addr_local(b, Place::Local(a), off);
                                self.hold_at(m, b, p, pty, line)?;
                            }
                            Word::Ext(_) | Word::Direct => {
                                load_wrapped(b, a, off);
                                self.hold_handle(b, line)?;
                            }
                            _ => return unsupported(&format!("a handle in `{pty}`"), line),
                        }
                    }
                    self.depth -= 1;
                    b.ins(&Instruction::End);
                }
                Ok(())
            }
            _ => unsupported(&format!("a handle in `{t}`"), line),
        }
    }

    /// Copies the `Array` block whose header address is on the stack: the header and the
    /// elements in one copy, the empty array's header being the zero page's. Leaves nothing
    /// on the stack and returns the locals of the fresh block and of its length.
    fn arr_dup(&mut self, b: &mut Frame, stride: u32) -> (u32, u32) {
        let (n, bytes, src) = (b.addr_local(), b.addr_local(), b.addr_local());
        if self.dup == Dup::Moved {
            b.ins(&Instruction::LocalSet(src));
            self.moved(b, src, src);
            arr_length(b, src);
            b.addr_of_i64().ins(&Instruction::LocalSet(n));
            return (src, n);
        }
        b.ins(&Instruction::LocalTee(src));
        b.ins(&Instruction::I64Load(at(arr_len())));
        b.addr_of_i64();
        b.ins(&Instruction::LocalTee(n));
        if stride != 1 {
            b.addr(stride);
            b.addr_mul();
        }
        b.addr(arr_data_at());
        b.addr_add();
        b.ins(&Instruction::LocalSet(bytes));
        let nb = self.dup_buf(b, src, bytes, bytes);
        // The copy's capacity is its length: a copy is a fresh block, and the room the
        // original had spare is not part of its value.
        b.ins(&Instruction::LocalGet(nb));
        b.ins(&Instruction::LocalGet(n));
        b.i64_of_addr();
        b.ins(&Instruction::I64Store(at(arr_cap())));
        (nb, n)
    }

    /// Copies each of the `n` elements of the fresh `Array` block `nb` that reach heap.
    #[allow(clippy::too_many_arguments)]
    fn arr_walk(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        nb: u32,
        n: u32,
        stride: u32,
        inner: &Type,
        line: usize,
    ) -> Result<(), String> {
        if !self.walks(false, inner) {
            return Ok(());
        }
        let data = b.addr_local();
        arr_data(b, nb);
        b.ins(&Instruction::LocalSet(data));
        self.each(m, b, ShapeWalk::Copy, data, n, stride, inner, line)
    }

    /// Emits the copy walk of the `ty` value at `a`, whose bytes are the original's: a type
    /// with an `impl Copy` is copied by it, and any other part by part.
    fn copy_body(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if let Some((f, at)) = self.own_copy(ty) {
            return self.copy_call(m, b, a, (&f, &at), line);
        }
        self.copy_parts(m, b, a, ty, line)?;
        // The part an `impl Copy` answered may break the rule of the type around it.
        let decl = ftypes::decl_name(ty).and_then(|n| self.cx.types.get(n));
        if let Some(d) = decl.filter(|d| {
            let proto = &self.cx.world.ownership.proto;
            d.predicate.is_some() && self.dup == Dup::Fresh && proto.runs_copy(ty)
        }) {
            let d = d.clone();
            self.push_at(b, a, ty, line)?;
            self.emit_validation(m, b, &d, ty, line)?;
            b.ins(&Instruction::Drop);
        }
        Ok(())
    }

    /// The `copy` that `ty`'s own `impl Copy` declares, with the type that declares it, where
    /// this walk makes a copy.
    fn own_copy(&self, ty: &Type) -> Option<(String, Type)> {
        let ty = self.cx.sub(ty);
        let proto = &self.cx.world.ownership.proto;
        (proto.row(vyrn_frontend::declared::Walk::Copy, &ty))
            .filter(|_| self.dup == Dup::Fresh)
            .map(|(f, at)| (f.to_string(), at.clone()))
    }

    /// Pushes the `ty` value at the address in `a`: a scalar loaded, an aggregate as `a`.
    fn push_at(&self, b: &mut Frame, a: u32, ty: &Type, line: usize) -> Result<(), String> {
        b.ins(&Instruction::LocalGet(a));
        if let Repr::Scalar(_) = self.cx.repr(ty, line)? {
            b.ins(&self.cx.load(ty, 0));
        }
        Ok(())
    }

    /// Writes over the value at `a` what the declared `copy` answers for it. The bytes at `a`
    /// name the original's heap, so nothing there is released.
    fn copy_call(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        (f, ty): (&str, &Type),
        line: usize,
    ) -> Result<(), String> {
        let sig = self.declared_sig(m, f, ty, line)?;
        let dest = self.out_ptr(b, &sig, None);
        self.push_at(b, a, ty, line)?;
        self.coerce(m, b, ty, &sig.params[0], line)?;
        b.ins(&Instruction::Call(sig.index));
        self.out_ptr_back(b, &sig, dest);
        match self.cx.repr(ty, line)? {
            Repr::Scalar(v) => {
                let got = b.local(v);
                b.ins(&Instruction::LocalSet(got))
                    .ins(&Instruction::LocalGet(a))
                    .ins(&Instruction::LocalGet(got))
                    .ins(&self.cx.store(ty, 0));
            }
            Repr::Agg(l) => {
                let got = b.addr_local();
                b.ins(&Instruction::LocalSet(got))
                    .ins(&Instruction::LocalGet(a))
                    .ins(&Instruction::LocalGet(got));
                b.copy_of(&l);
            }
            Repr::Unit => {}
        }
        Ok(())
    }

    /// Duplicates the storage of each part of the `ty` value at `a`.
    fn copy_parts(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        let named = ty;
        let ty = &self.cx.represented(ty);
        match self.cx.resolve(ty) {
            ref arr_ty if let Some(inner) = arr_ty.array_of() => {
                let stride = self.stride(&inner, line)?;
                b.ins(&Instruction::LocalGet(a));
                b.ins(&Instruction::LocalGet(a));
                b.load_addr(0);
                let (nb, n) = self.arr_dup(b, stride);
                b.ins(&Instruction::LocalGet(nb));
                b.store_addr(0);
                self.arr_walk(m, b, nb, n, stride, &inner, line)
            }
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => {
                self.bounded_each(m, b, ShapeWalk::Copy, a, ty, line)
            }
            ref map_ty if let Some((kt, vt)) = map_ty.map_of() => {
                // Each block is copied with its holes, which the copy then closes: it alone
                // may, because nothing else reads it yet. String keys are dup'd per entry;
                // Int64 and packed keys copy with the buffer. The index is copied, not
                // rebuilt: it holds positions, and the copy keeps capacity and order.
                let mk = self.map_key(&kt, line)?;
                let l = self.cx.layout(ty, line)?;
                let vstride = self.stride(&vt, line)?;
                let (n, cap) = (b.addr_local(), b.addr_local());
                for (local, field) in [(n, map::USED), (cap, map::CAP)] {
                    load_i32(b, a, l.fields[field]);
                    b.addr_of_u32().ins(&Instruction::LocalSet(local));
                }
                let bytes = |b: &mut Frame, count: u32, stride: i32| {
                    let size = b.addr_local();
                    b.ins(&Instruction::LocalGet(count))
                        .addr(stride as u32)
                        .addr_mul()
                        .ins(&Instruction::LocalSet(size));
                    size
                };
                for (col, count, stride) in [
                    (map::KEYS, n, mk.stride(self.cx.width)),
                    (map::VALS, n, vstride as i32),
                    (map::IDX, cap, MAP_INDEX_BYTES),
                ] {
                    let src = b.addr_local();
                    b.ins(&Instruction::LocalGet(a))
                        .load_addr(l.fields[col])
                        .ins(&Instruction::LocalSet(src));
                    let (live, room) = (bytes(b, count, stride), bytes(b, cap, stride));
                    let nb = self.dup_buf(b, src, live, room);
                    b.ins(&Instruction::LocalGet(a))
                        .ins(&Instruction::LocalGet(nb))
                        .store_addr(l.fields[col]);
                }
                self.map_settle(b, a, &l, mk.stride(self.cx.width), vstride as i32);
                load_wrapped(b, a, l.fields[map::LEN]);
                b.ins(&Instruction::LocalSet(n));
                for (col, stride, elem) in [
                    (map::KEYS, mk.stride(self.cx.width) as u32, &*kt),
                    (map::VALS, vstride, &*vt),
                ] {
                    let buf = b.addr_local();
                    b.ins(&Instruction::LocalGet(a))
                        .load_addr(l.fields[col])
                        .ins(&Instruction::LocalSet(buf));
                    self.each(m, b, ShapeWalk::Copy, buf, n, stride, elem, line)?;
                }
                Ok(())
            }
            Type::Record(_) => {
                for (off, f) in self.owning_fields(false, ty, line)? {
                    let p = b.addr_local();
                    b.ins(&Instruction::LocalGet(a));
                    b.addr(off);
                    b.addr_add();
                    b.ins(&Instruction::LocalSet(p));
                    self.copy_at(m, b, p, &f.ty, line)?;
                }
                Ok(())
            }
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), args) => {
                let (inner, n) = inline(&args, line)?;
                let stride = self.stride(inner, line)?;
                let count = b.addr_local();
                b.addr(n as u32);
                b.ins(&Instruction::LocalSet(count));
                self.each(m, b, ShapeWalk::Copy, a, count, stride, inner, line)
            }
            // A copy that skipped a boxed payload would share the box, and both copies would
            // release it.
            Type::Enum(_) => {
                let cases = self.cases_that(named, |c| self.own_copy(c).is_some());
                for (tag, case) in &cases {
                    tag_eq(b, a, *tag as i64);
                    b.ins(&Instruction::If(BlockType::Empty));
                    self.depth += 1;
                    self.copy_case(m, b, a, ty, *tag, case, line)?;
                    self.depth -= 1;
                    b.ins(&Instruction::End);
                }
                for (tag, _, slots) in self.owning_payloads(false, ty, line)? {
                    if cases.iter().any(|(t, _)| *t as i64 == tag) {
                        continue;
                    }
                    tag_eq(b, a, tag);
                    b.ins(&Instruction::If(BlockType::Empty));
                    self.depth += 1;
                    for (_, off, pty, w) in slots {
                        self.copy_word(m, b, a, off, &pty, w, line)?;
                    }
                    self.depth -= 1;
                    b.ins(&Instruction::End);
                }
                Ok(())
            }
            // A stored `fn` value is `{ tag, captures }`. The capture block's size
            // is per tag, so the module's derived copy (`fnval_copy`) walks it.
            Type::Fn(..) => {
                let l = self.cx.layout(ty, line)?;
                b.ins(&Instruction::LocalGet(a));
                b.ins(&Instruction::LocalGet(a));
                b.ins(&Instruction::I64Load(at(l.fields[0])));
                load_wrapped(b, a, l.fields[1]);
                b.ins(&Instruction::Call(match self.dup {
                    Dup::Fresh => self.cx.fnval_copy,
                    Dup::Moved => self.cx.fnval_move,
                }));
                b.i64_of_addr();
                b.ins(&Instruction::I64Store(at(l.fields[1])));
                Ok(())
            }
            // A handle names something; copying it names the same thing.
            Type::Lazy(_) => Ok(()),
            other => unsupported(&format!("`copy` of `{other}`"), line),
        }
    }

    /// The cases of the union `ty` that `own` holds of, each with its tag.
    fn cases_that(&self, ty: &Type, own: impl Fn(&Type) -> bool) -> Vec<(usize, Type)> {
        let ty = self.cx.sub(ty);
        let (Some(cases), Some(vs)) = (ftypes::cases(&ty, &self.cx.types), self.cx.sum_vs(&ty))
        else {
            return Vec::new();
        };
        (cases.iter())
            .filter(|c| own(c))
            .filter_map(|c| {
                let n = ftypes::decl_name(c)?;
                Some((vs.iter().position(|v| v.name == n)?, c.clone()))
            })
            .collect()
    }

    /// Copies the union at `a`, which holds the case `case` at `tag`, by the `impl Copy` of
    /// `case`: a record of the fields the union stores goes in, and the fields of the answer
    /// are stored back.
    #[allow(clippy::too_many_arguments)]
    fn copy_case(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        tag: usize,
        case: &Type,
        line: usize,
    ) -> Result<(), String> {
        let Some((f, home)) = self.own_copy(case) else {
            return internal("a case copied by no `impl Copy`", line);
        };
        let (rec, kept, _) = self.case_record(m, b, a, ty, tag, case, line)?;
        self.copy_call(m, b, rec, (&f, &home), line)?;
        for (word, from, t) in kept {
            b.ins(&Instruction::LocalGet(a));
            let p = self.offset_local(b, rec, from as i32);
            if self.word2(&t)? == Word::Inline2 {
                b.offset(word).ins(&Instruction::LocalGet(p));
                b.copy_of(&*self.cx.layout(&t, line)?);
                continue;
            }
            self.push_at(b, p, &t, line)?;
            self.encode_word2(b, &t, line)?;
            b.ins(&Instruction::I64Store(at(word)));
        }
        Ok(())
    }

    /// The union at `a`, which holds the case `case` at `tag`, as a record of `case` in this
    /// frame: its address, each stored field's word in the union, offset in the record and
    /// type, and the words that hold a box, which the record no longer needs.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn case_record(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        ty: &Type,
        tag: usize,
        case: &Type,
        line: usize,
    ) -> Result<(u32, Vec<(u32, u32, Type)>, Vec<u32>), String> {
        let sum = self.cx.layout(ty, line)?;
        let payload = (self.cx.sum_vs(ty).unwrap_or_default())
            .swap_remove(tag)
            .payload;
        let l = self.cx.layout(case, line)?;
        let off = b.alloc(l.size, l.align);
        let rec = b.addr_local();
        b.slot(off);
        b.ins(&Instruction::LocalSet(rec));
        let stored = ftypes::case_fields(case, &self.cx.types);
        let fields = self.cx.fields(case).unwrap_or_default();
        let (mut kept, mut boxes) = (Vec::new(), Vec::new());
        for (k, field) in fields.iter().enumerate() {
            let to = l.fields[k];
            let Some(i) = stored.iter().position(|s| s.name == field.name) else {
                // The union stores no field that has one value.
                let only = ftypes::only_value(&field.ty, &self.cx.types)
                    .ok_or_else(|| gap(&format!("the field `{}` of a case", field.name), line))?;
                b.ins(&Instruction::LocalGet(rec));
                match &only {
                    Literal::Int(n) => b.ins(&Instruction::I64Const(*n as i64)),
                    Literal::Bool(v) => b.ins(&Instruction::I32Const(i32::from(*v))),
                    Literal::Str(s) => {
                        let at = m.intern(s);
                        b.hole(at.0)
                    }
                };
                self.coerce(m, b, &only.ty(), &field.ty, line)?;
                b.ins(&self.cx.store(&field.ty, to));
                continue;
            };
            let word = sum.fields[self.cx.payload_slot(&payload, i)];
            match self.word2(&field.ty)? {
                Word::Void => continue,
                Word::Boxed => boxes.push(word),
                _ => {}
            }
            let held = self.bind_payload(b, a, &sum, &payload, i, &field.ty, line, false)?;
            b.ins(&Instruction::LocalGet(rec));
            match self.cx.repr(&field.ty, line)? {
                Repr::Agg(fl) => {
                    b.offset(to);
                    self.push_place(b, held, &field.ty, line)?;
                    b.copy_of(&fl);
                }
                _ => {
                    self.push_place(b, held, &field.ty, line)?;
                    b.ins(&self.cx.store(&field.ty, to));
                }
            }
            kept.push((word, to, field.ty.clone()));
        }
        Ok((rec, kept, boxes))
    }

    /// Gives the sum payload word at `a + off` its own heap: a `String` in the word, or a
    /// boxed block, copied then walked.
    fn copy_word(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        a: u32,
        off: u32,
        pty: &Type,
        w: Word,
        line: usize,
    ) -> Result<(), String> {
        match w {
            Word::Boxed => {
                let size = self.cx.layout(pty, line)?.size;
                let (src, bytes) = (b.addr_local(), b.addr_local());
                load_wrapped(b, a, off);
                b.ins(&Instruction::LocalSet(src));
                b.addr(size);
                b.ins(&Instruction::LocalSet(bytes));
                let nb = self.dup_buf(b, src, bytes, bytes);
                self.copy_at(m, b, nb, pty, line)?;
                b.ins(&Instruction::LocalGet(a));
                b.ins(&Instruction::LocalGet(nb));
                b.i64_of_addr();
                b.ins(&Instruction::I64Store(at(off)));
                Ok(())
            }
            // Any other payload lies in its words: an `Array` is the low half of one, and a
            // `fn` value is two.
            _ => {
                let p = self.addr_local(b, Place::Local(a), off);
                self.copy_at(m, b, p, pty, line)
            }
        }
    }

    fn sum_of(&self, ty: &Type) -> Option<Sum> {
        self.cx.sum_vs(ty)
    }

    /// How an `Option`/`Result` payload of type `t` fills its two words.
    fn word2(&self, t: &Type) -> Result<Word, String> {
        Ok(match self.cx.repr(t, 0)? {
            Repr::Scalar(ValType::I64) => Word::Direct,
            Repr::Scalar(v @ (ValType::F64 | ValType::F32)) => Word::Float(v),
            // A 128-bit vector is a wasm value, not an address, so `Inline2`'s
            // `memory.copy` cannot copy it, and `i64.extend_i32_u` on a `v128`
            // fails validation. It boxes.
            Repr::Scalar(ValType::V128) => Word::Boxed,
            Repr::Scalar(v) => Word::Ext(v),
            // Test `words(t) == 2`, not the shape: a one-slot sum is also two `I64`s,
            // and a nested sum rides in one boxed slot.
            Repr::Agg(_) if self.cx.words(t) == 2 => Word::Inline2,
            Repr::Agg(_) => Word::Boxed,
            Repr::Unit => Word::Void,
        })
    }

    /// Copy the value on the stack (a scalar, or an aggregate's address) onto
    /// the heap, leaving its address as an `i64` word.
    fn box_value(&mut self, b: &mut Frame, t: &Type, line: usize) -> Result<(), String> {
        let malloc = self.cx.rt.malloc;
        match self.cx.repr(t, line)? {
            Repr::Scalar(v) => {
                let size = self.cx.layout(t, line)?.size;
                // Two distinct scratch slots: `scratch` is keyed on (type, n), so for an
                // i32 scalar one `n` would give one local, and the `LocalTee` below
                // would overwrite the value with the box's address.
                let val = self.scratch(b, v, 2);
                let p = self.scratch(b, self.cx.width.val(), 3);
                b.ins(&Instruction::LocalSet(val));
                b.ins(&Instruction::I64Const(size as i64));
                b.ins(&Instruction::Call(malloc));
                b.ins(&Instruction::LocalTee(p));
                b.ins(&Instruction::LocalGet(val));
                b.ins(&self.cx.store(t, 0));
                b.ins(&Instruction::LocalGet(p));
            }
            Repr::Agg(l) => {
                let src = self.scratch(b, self.cx.width.val(), 1);
                let p = self.scratch(b, self.cx.width.val(), 2);
                b.ins(&Instruction::LocalSet(src));
                b.ins(&Instruction::I64Const(l.size as i64));
                b.ins(&Instruction::Call(malloc));
                b.ins(&Instruction::LocalTee(p));
                b.ins(&Instruction::LocalGet(src));
                b.copy_of(&l);
                b.ins(&Instruction::LocalGet(p));
            }
            Repr::Unit => return unsupported("a Unit payload", line),
        }
        b.i64_of_addr();
        Ok(())
    }

    /// Builds a sum value: the tag, then the live variant's payloads in their slots.
    /// Built-in sums and declared enums share one tag width and encoding.
    #[allow(clippy::too_many_arguments)]
    fn build_variant(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        ty: &Type,
        tag: u64,
        args: &[Val],
        payload: &[Type],
        line: usize,
        hint: Option<(Dest, Type)>,
    ) -> Result<Type, String> {
        if args.len() != payload.len() {
            return internal("an enum variant at this arity", line);
        }
        let Repr::Agg(l) = self.cx.repr(ty, line)? else {
            return internal("a sum that is not an aggregate", line);
        };
        // Build into the consumer's storage when it holds this same type.
        let (dest, used) = match hint {
            Some((d, t)) if self.cx.shape(&t) == self.cx.shape(ty) => (d, true),
            _ => (Dest::Slot(b.alloc(l.size, l.align)), false),
        };
        dest.addr(b, 0);
        b.ins(&Instruction::I64Const(tag as i64));
        b.ins(&Instruction::I64Store(at(0)));
        // Every slot this variant does not fill is zeroed: a `None` and a
        // narrower variant must not leave the widest one's words behind.
        let mut filled = 1;
        for (i, t) in payload.iter().enumerate() {
            let slot = self.cx.payload_slot(payload, i);
            filled = slot + self.cx.words(t);
            if self.core_unit(t) {
                let to = dest.base(b, l.fields[slot]);
                b.ins(&Instruction::I64Const(0));
                b.ins(&Instruction::I64Store(at(to)));
                continue;
            }
            if self.word2(t)? == Word::Inline2 {
                // Two words already side by side: one copy, no encoding.
                dest.addr(b, l.fields[slot]);
                self.part(m, b, args, i, t, line)?;
                b.copy(16);
            } else {
                dest.addr(b, l.fields[slot]);
                match self.part_built(&args[i]) {
                    Some(boxed) => {
                        boxed.addr(b, 0);
                        b.i64_of_addr();
                    }
                    None => {
                        self.part(m, b, args, i, t, line)?;
                        self.encode_word2(b, t, line)?;
                    }
                }
                b.ins(&Instruction::I64Store(at(0)));
            }
        }
        for slot in filled..l.fields.len() {
            let to = dest.base(b, l.fields[slot]);
            b.ins(&Instruction::I64Const(0));
            b.ins(&Instruction::I64Store(at(to)));
        }
        dest.addr(b, 0);
        self.dest_used = used;
        Ok(ty.clone())
    }

    /// `Age?(n)`: a validated construction that yields `Option<Age>`, a tag instead of a
    /// trap. `operand` pushes the value at the base type; `dest` names the storage
    /// the `Option` is written into, whose address is left on the stack.
    ///
    /// This bypasses the coercion seam on purpose: `expr_as(n, Age)` would emit the aborting
    /// validation. The argument is evaluated at the base type, and the answer of
    /// `predicate_holds` becomes the tag. The interpreter runs the same declaration, and the
    /// two must agree on every value.
    fn try_construct(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        line: usize,
        operand: impl FnOnce(&mut Self, &mut Log, &mut Frame, &Type) -> Result<(), String>,
        dest: impl FnOnce(&mut Frame, &Layout) -> Dest,
    ) -> Result<Type, String> {
        let decl = self
            .cx
            .types
            .get(name)
            .cloned()
            .ok_or_else(|| gap(&format!("a fallible construction of `{name}`"), line))?;
        let ty = Type::option(Type::Named(name.into()));
        let Repr::Agg(l) = self.cx.repr(&ty, line)? else {
            return internal("a fallible construction of a non-aggregate Option", line);
        };
        let base = decl.base.clone();
        operand(self, m, b, &base)?;
        // `predicate_holds` parks the value where the `where` clause binds it, so
        // both halves of the answer are in locals before either store.
        let (held, base_v) = match self.cx.repr(&base, line)? {
            Repr::Scalar(v) => (self.predicate_holds(m, b, &decl, line)?, v),
            // Only the record arm of `emit_validation` binds an aggregate base, by field,
            // so no single local can become the payload word. Refuse rather than guess.
            _ => {
                return unsupported(
                    &format!("a fallible construction over the aggregate base `{base}`"),
                    line,
                )
            }
        };
        let held = match held {
            Some(h) => h,
            // No `where` clause at all: every value satisfies it, so the tag is a
            // constant and the value still has to be parked to be stored.
            None => {
                let h = b.local(base_v);
                b.ins(&Instruction::LocalSet(h));
                b.ins(&Instruction::I32Const(1));
                h
            }
        };
        // A local of its own: the release below may take the scratch.
        let tag = b.local(ValType::I32);
        b.ins(&Instruction::LocalSet(tag));
        // The row consumed the operand, and `None` holds nothing, so a refused value ends here.
        if let Some(rel) = self.rel_for(&base, line)? {
            b.ins(&Instruction::LocalGet(tag))
                .ins(&Instruction::I32Eqz)
                .ins(&Instruction::If(BlockType::Empty));
            self.emit_rel(m, b, Place::Local(held), &rel, line)?;
            b.ins(&Instruction::End);
        }
        let d = dest(b, &l);
        let to = d.base(b, l.fields[0]);
        b.ins(&Instruction::LocalGet(tag));
        b.ins(&Instruction::I64ExtendI32U);
        b.ins(&Instruction::I64Store(at(to)));
        let to = d.base(b, l.fields[1]);
        b.ins(&Instruction::LocalGet(held));
        self.encode_word2(b, &base, line)?;
        b.ins(&Instruction::I64Store(at(to)));
        for f in &l.fields[2..] {
            let to = d.base(b, *f);
            b.ins(&Instruction::I64Const(0));
            b.ins(&Instruction::I64Store(at(to)));
        }
        d.addr(b, 0);
        Ok(ty)
    }

    /// Opens a switch chain: one `block` whose arms each branch out of it. A switch of one tag
    /// and a default becomes an `if`/`else` instead ([`crate::two_way`]). `bt` is the join's
    /// type. [`Fn_::core_switch`] drives it over the row's arms.
    fn chain_open(&mut self, b: &mut Frame, tags: &[Option<usize>], bt: BlockType) -> Chain {
        let two = crate::two_way(tags);
        let out = self.depth;
        if two.is_none() {
            b.ins(&Instruction::Block(bt));
            self.depth += 1;
        }
        Chain {
            two,
            out,
            bt,
            els: None,
        }
    }

    /// Returns the arms in emit order. In a two-way branch the tagged arm goes first, because
    /// the `if` tests a tag and the `else` takes the rest.
    fn chain_order(c: &Chain, arms: usize) -> Vec<usize> {
        match c.two {
            Some((at, _)) => vec![at, 1 - at],
            None => (0..arms).collect(),
        }
    }

    /// Enters arm `slot`: its test and its block. `probe` pushes the test's `i32`; the second
    /// side of a two-way branch does not call it.
    fn chain_enter(
        &mut self,
        b: &mut Frame,
        c: &mut Chain,
        slot: usize,
        probe: impl FnOnce(&mut Frame),
    ) {
        if c.two.is_some() && slot == 1 {
            c.els = Some(b.here());
            b.ins(&Instruction::Else);
            return;
        }
        probe(b);
        // A chain arm carries its value out on the branch, so only the
        // two-way branch's own `if` is the join.
        let bt = if c.two.is_some() {
            c.bt
        } else {
            BlockType::Empty
        };
        b.ins(&Instruction::If(bt));
        self.depth += 1;
    }

    /// Leaves arm `slot`: a branch out of the chain, or the `end` of a two-way branch after
    /// its second side.
    fn chain_leave(&mut self, b: &mut Frame, c: &Chain, slot: usize) {
        match c.two {
            Some(_) if slot == 0 => return,
            Some(_) => {
                // Drop an empty `else`. Only an empty-result `if` can have one,
                // because a branch that carries a value always writes it.
                if let Some(at) = c
                    .els
                    .filter(|at| b.here() == at + 1 && matches!(c.bt, BlockType::Empty))
                {
                    b.rewind(at);
                }
            }
            None => {
                let d = self.br_to(c.out);
                b.ins(&Instruction::Br(d));
            }
        }
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Closes the chain. The checker proves the arms exhaustive; the `unreachable` tells
    /// the validator.
    fn chain_close(&mut self, b: &mut Frame, c: &Chain) {
        if c.two.is_some() {
            return;
        }
        b.ins(&Instruction::Unreachable);
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Pushes whether the sum at `addr` carries `tag`, or constant truth for an arm no tag
    /// chooses. The core walk ([`Test`]) and a stream's step share it, so the tag is read in
    /// one place.
    fn tag_is(b: &mut Frame, addr: u32, tag: Option<u64>) {
        b.ins(&Instruction::LocalGet(addr));
        // `None` is the refutable-`let` default arm: drop the address and
        // push constant truth.
        let Some(tag) = tag else {
            b.ins(&Instruction::Drop);
            b.ins(&Instruction::I32Const(1));
            return;
        };
        // Every sum's tag is an `i64` in its first word.
        b.ins(&Instruction::I64Load(at(0)));
        b.ins(&Instruction::I64Const(tag as i64));
        b.ins(&Instruction::I64Eq);
    }

    /// Binds payload `i` of the matched variant out of the sum at `addr`. `ptys` is the whole
    /// payload list, because a payload's slot depends on the widths before it.
    #[allow(clippy::too_many_arguments)]
    fn bind_payload(
        &mut self,
        b: &mut Frame,
        addr: u32,
        sl: &Layout,
        ptys: &[Type],
        i: usize,
        t: &Type,
        line: usize,
        free_box: bool,
    ) -> Result<Place, String> {
        let off = sl.fields[self.cx.payload_slot(ptys, i)];
        let kind = self.word2(t)?;
        Ok(match kind {
            Word::Void => return unsupported("a binding of a Unit value", line),
            Word::Direct => {
                let l = b.local(ValType::I64);
                b.ins(&Instruction::LocalGet(addr));
                b.ins(&Instruction::I64Load(at(off)));
                b.ins(&Instruction::LocalSet(l));
                Place::Local(l)
            }
            Word::Ext(v) => {
                let l = b.local(v);
                b.ins(&Instruction::LocalGet(addr))
                    .ins(&Instruction::I64Load(at(off)))
                    .ins(&Instruction::I32WrapI64)
                    .ins(&Instruction::LocalSet(l));
                Place::Local(l)
            }
            Word::Float(v) => {
                let l = b.local(v);
                b.ins(&Instruction::LocalGet(addr));
                b.ins(&Instruction::I64Load(at(off)));
                if v == ValType::F32 {
                    b.ins(&Instruction::I32WrapI64);
                    b.ins(&Instruction::F32ReinterpretI32);
                } else {
                    b.ins(&Instruction::F64ReinterpretI64);
                }
                b.ins(&Instruction::LocalSet(l));
                Place::Local(l)
            }
            // Both words at once, and they are contiguous.
            Word::Inline2 => {
                let slot = b.alloc(16, 8);
                b.slot(slot);
                payload_at(b, addr, off, true);
                b.copy(16);
                Place::Slot(slot)
            }
            // The word is a heap pointer; the binding gets its own copy, so an
            // arm's value is as independent as every other binding's.
            Word::Boxed => {
                let p = self.scratch(b, self.cx.width.val(), 1);
                payload_at(b, addr, off, false);
                b.ins(&Instruction::LocalSet(p));
                let place = match self.cx.repr(t, line)? {
                    Repr::Scalar(v) => {
                        let l = b.local(v);
                        b.ins(&Instruction::LocalGet(p));
                        b.ins(&self.cx.load(t, 0));
                        b.ins(&Instruction::LocalSet(l));
                        Place::Local(l)
                    }
                    Repr::Agg(l) => {
                        let slot = b.alloc(l.size, l.align);
                        b.slot(slot);
                        b.ins(&Instruction::LocalGet(p));
                        b.copy_of(&l);
                        Place::Slot(slot)
                    }
                    Repr::Unit => return unsupported("a Unit payload", line),
                };
                // A consumed scrutinee's box is this construct's to free once
                // the value is out.
                if free_box {
                    b.ins(&Instruction::LocalGet(p));
                    b.ins(&Instruction::Call(self.cx.rt.free));
                }
                place
            }
        })
    }
}

/// A Map is two parallel growable buffers in first-insertion order, plus a hash index
/// (`std/runtime` states the layout, holes included). Code here reads the header through its address,
/// never a snapshot, because an insert may reallocate the buffers.
impl<'p> Fn_<'_, 'p> {
    /// Builds a map literal of type `mty` at `dest`: a zeroed header, then each key-value pair
    /// of `parts` inserted in written order. A duplicate key updates in place and keeps its
    /// slot, and the insert releases the shadowed value; `free` leaves an arena block to its
    /// `region`.
    /// [`Fn_::core_make`] calls this.
    fn map_into(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        mty: &Type,
        parts: &[Val],
        line: usize,
    ) -> Result<(), String> {
        let Some((key_t, val)) = self.cx.resolve(mty).into_map() else {
            return unsupported(&format!("a map literal of `{mty}`"), line);
        };
        let l = self.cx.layout(mty, line)?;
        dest.addr(b, 0);
        b.ins(&Instruction::I32Const(0));
        b.addr(l.size);
        b.ins(&Instruction::MemoryFill(0));
        let hdr = b.addr_local();
        dest.addr(b, 0);
        b.ins(&Instruction::LocalSet(hdr));
        for i in (0..parts.len()).step_by(2) {
            self.map_set(m, b, hdr, &l, parts, i, &key_t, &val, true, line)?;
        }
        Ok(())
    }

    /// `m.tallyBytes(w, n)`: kind 3 of `mapFind` compares the byte window in place,
    /// so a hit builds, validates and allocates nothing. A miss builds the key with
    /// `str_from_bytes`, whose `Err` traps, and stores it without a copy.
    ///
    /// `hdr` holds the header address; `window` is the bytes and `count` is `n`.
    fn map_tally_bytes(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        window: &Val,
        count: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let Type::App(Head::Intrinsic(Intrinsic::Map), _) = self.cx.resolve(mty) else {
            return unsupported(&format!("`tallyBytes` on `{mty}`"), line);
        };
        let l = self.cx.layout(mty, line)?;
        let bytes = Type::array(Type::IntN {
            bits: 8,
            signed: false,
        });
        let wsrc = b.addr_local();
        self.core_val(m, b, window, &bytes, line)?;
        b.ins(&Instruction::LocalSet(wsrc));
        let (wdata, wlen) = (b.addr_local(), b.addr_local());
        arr_data(b, wsrc);
        b.ins(&Instruction::LocalSet(wdata));
        arr_length(b, wsrc);
        b.addr_of_i64();
        b.ins(&Instruction::LocalSet(wlen));
        let n = b.local(ValType::I64);
        self.core_val(m, b, count, &Type::Int, line)?;
        b.ins(&Instruction::LocalSet(n));
        // One probe, before any key exists: kind 3, the window's length as
        // `klen`, the window's address as the key.
        let idx = b.local(ValType::I32);
        b.ins(&Instruction::I32Const(3));
        b.ins(&Instruction::LocalGet(wlen));
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::KEYS]);
        b.ins(&Instruction::LocalGet(wdata));
        b.i64_of_addr();
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::IDX]);
        load_i32(b, hdr, l.fields[map::CAP]);
        b.ins(&Instruction::Call(self.cx.rt.map_find));
        b.ins(&Instruction::LocalSet(idx));
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32LtS);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // Miss: build the key; an `Err` from `str_from_bytes` traps.
        let rty = Type::result(Type::string(), Type::string());
        let rl = self.cx.layout(&rty, line)?;
        let dest = b.alloc(rl.size, rl.align);
        self.str_from_bytes(b, dest, wsrc, line)?;
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Load(at(dest + rl.fields[0])));
        b.ins(&Instruction::I64Eqz);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        let msg = m.intern(&vyrn_frontend::trap::line(vyrn_frontend::trap::io(
            "tbytes",
        )));
        b.hole(msg.0);
        b.ins(&Instruction::Call(self.cx.rt.trap));
        b.ins(&Instruction::Unreachable);
        self.depth -= 1;
        b.ins(&Instruction::End);
        let k = b.addr_local();
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Load(at(dest + rl.fields[1])));
        b.addr_of_i64();
        b.ins(&Instruction::LocalSet(k));
        // The probe found no entry and the key is ours, so it is stored, not copied.
        self.map_append(b, hdr, &l, idx, MapKey::Bytes, 8);
        b.ins(&Instruction::LocalGet(k));
        b.store_addr(0);
        self.map_val_addr(b, hdr, &l, idx, 8);
        b.ins(&Instruction::LocalGet(n));
        b.ins(&Instruction::I64Store(at(0)));
        b.ins(&Instruction::Else);
        // hit: add in place. Nothing was built, so nothing frees.
        self.map_val_addr(b, hdr, &l, idx, 8);
        let vp = b.addr_local();
        b.ins(&Instruction::LocalTee(vp));
        b.ins(&Instruction::LocalGet(vp));
        b.ins(&Instruction::I64Load(at(0)));
        b.ins(&Instruction::LocalGet(n));
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::I64Store(at(0)));
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(hdr));
        Ok(mty.clone())
    }

    /// `m.tally(k, n)`: insert-or-add with one probe. A hit adds in place; a miss
    /// stores a copy of the key, so the caller owns the key on both paths.
    ///
    /// `hdr` holds the header address; `count` is `n`.
    fn map_tally(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        key: &Val,
        count: &Val,
        line: usize,
    ) -> Result<Type, String> {
        if !matches!(
            *self.cx.resolved(mty),
            Type::App(Head::Intrinsic(Intrinsic::Map), _)
        ) {
            return unsupported(&format!("`tally` on `{mty}`"), line);
        }
        let (k, l, mk) = self.map_key_local(m, b, mty, key, line)?;
        let n = b.local(ValType::I64);
        self.core_val(m, b, count, &Type::Int, line)?;
        b.ins(&Instruction::LocalSet(n));
        let idx = b.local(ValType::I32);
        let key_t = self.map_key_type(mty);
        self.map_scan(m, b, hdr, &l, k, idx, mk, &key_t, line)?;
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32LtS);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // Miss: append a copy of the read key, start the count at `n`.
        self.map_append(b, hdr, &l, idx, mk, 8);
        self.map_store_key(m, b, k, mk, &key_t, true, line)?;
        self.map_val_addr(b, hdr, &l, idx, 8);
        b.ins(&Instruction::LocalGet(n));
        b.ins(&Instruction::I64Store(at(0)));
        b.ins(&Instruction::Else);
        // Hit: add in place.
        self.map_val_addr(b, hdr, &l, idx, 8);
        let vp = b.addr_local();
        b.ins(&Instruction::LocalTee(vp));
        b.ins(&Instruction::LocalGet(vp));
        b.ins(&Instruction::I64Load(at(0)));
        b.ins(&Instruction::LocalGet(n));
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::I64Store(at(0)));
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(hdr));
        Ok(mty.clone())
    }

    /// `insert(m, miss, k, v)` of `std/map`: an entry for the key `k`, which the map at `hdr`
    /// does not hold, with a copy of the key and the value `v`. `miss` is what `find` answered.
    /// Pushes the position.
    #[allow(clippy::too_many_arguments)]
    fn map_insert(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        miss: &Val,
        key: &Val,
        value: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let Some((key_t, val)) = self.cx.resolve(mty).into_map() else {
            return unsupported(&format!("`insert` on `{mty}`"), line);
        };
        let (k, l, mk) = self.map_key_local(m, b, mty, key, line)?;
        let r = self.cx.repr(&val, line)?;
        let Some(v) = r.val(self.cx.width) else {
            return unsupported("a Map of Unit", line);
        };
        let v = b.local(v);
        self.core_val(m, b, value, &val, line)?;
        b.ins(&Instruction::LocalSet(v));
        let idx = b.local(ValType::I32);
        self.core_val(m, b, miss, &Type::Int, line)?;
        b.ins(&Instruction::I32WrapI64);
        b.ins(&Instruction::LocalSet(idx));
        let esz = self.stride(&val, line)? as i32;
        self.map_append(b, hdr, &l, idx, mk, esz);
        self.map_store_key(m, b, k, mk, &key_t, true, line)?;
        self.map_val_addr(b, hdr, &l, idx, esz);
        b.ins(&Instruction::LocalGet(v));
        match &r {
            Repr::Scalar(_) => {
                b.ins(&self.cx.store(&val, 0));
            }
            Repr::Agg(vl) => {
                b.copy(vl.size);
            }
            Repr::Unit => return unsupported("a Map of Unit", line),
        }
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I64ExtendI32S);
        Ok(Type::Int)
    }

    /// `m[k] = v`: update in place on a hit, append on a miss. `hdr` holds the header address.
    /// The caller decides `drop_old`, whether the store may release the old value, because a
    /// value that names the map could name the bytes this frees.
    fn map_set(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        l: &Layout,
        parts: &[Val],
        key: usize,
        key_t: &Type,
        val: &Type,
        drop_old: bool,
        line: usize,
    ) -> Result<(), String> {
        // Int64 keys are stored by value; packed user keys are canonical bytes in a
        // fixed-stride column. Neither is dup'd or freed.
        let mk = self.map_key(key_t, line)?;
        let esz = self.stride(val, line)? as i32;
        let r = self.cx.repr(val, line)?;
        // Evaluate key then value before the scan, so a side-effecting value runs
        // before the map is probed.
        let k = match mk {
            MapKey::I64 => {
                let k = b.local(ValType::I64);
                self.part(m, b, parts, key, key_t, line)?;
                b.ins(&Instruction::LocalSet(k));
                k
            }
            MapKey::Pack(_) => {
                self.part(m, b, parts, key, key_t, line)?;
                self.pack_key(b, key_t, line)?
            }
            MapKey::Bytes | MapKey::Impls(_) => {
                let k = b.addr_local();
                self.part(m, b, parts, key, key_t, line)?;
                b.ins(&Instruction::LocalSet(k));
                k
            }
        };
        let Some(v) = r.val(self.cx.width) else {
            return unsupported("a Map of Unit", line);
        };
        let v = b.local(v);
        self.part(m, b, parts, key + 1, val, line)?;
        b.ins(&Instruction::LocalSet(v));

        let idx = b.local(ValType::I32);
        self.map_scan(m, b, hdr, l, k, idx, mk, key_t, line)?;
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32LtS);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.map_append(b, hdr, l, idx, mk, esz);
        self.map_store_key(m, b, k, mk, key_t, false, line)?;
        // Hit: the map keeps its key, so it frees the surplus one. If `drop_old`, the old
        // value is released too; no append ran here, so `vals` still holds it.
        b.ins(&Instruction::Else);
        if drop_old {
            self.map_val_addr(b, hdr, l, idx, esz);
            let old = b.addr_local();
            b.ins(&Instruction::LocalSet(old));
            self.rel_entry(m, b, old, val, line)?;
        }
        // Freed inside a `region` too: an arena block's class word is 0, so `free` leaves it
        // to the region (`std/runtime`'s ownership test). Int64 and packed keys own nothing.
        match mk {
            MapKey::Bytes => {
                b.ins(&Instruction::LocalGet(k));
                b.ins(&Instruction::Call(self.cx.rt.free));
            }
            MapKey::Impls(_) => self.rel_entry(m, b, k, key_t, line)?,
            MapKey::I64 | MapKey::Pack(_) => {}
        }
        self.depth -= 1;
        b.ins(&Instruction::End);

        // `vals` is read AFTER the branch, because an append may replace it.
        self.map_val_addr(b, hdr, l, idx, esz);
        b.ins(&Instruction::LocalGet(v));
        match &r {
            Repr::Scalar(_) => {
                b.ins(&self.cx.store(val, 0));
            }
            Repr::Agg(vl) => {
                b.copy_of(&vl);
            }
            Repr::Unit => return unsupported("a Map of Unit", line),
        }
        Ok(())
    }

    /// The entry of the key `k` holds into `idx`, or on a miss its stored hash, which is
    /// negative and which [`Fn_::map_append`] takes: `mapFind(kind, klen, keys, key, idx,
    /// cap)`, or the impls' probe ([`Fn_::map_probe`]). `k` holds the key: an `i64` for an
    /// Int64 key, else an `i32` address, widened to `i64` for the runtime.
    #[allow(clippy::too_many_arguments)]
    fn map_scan(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        l: &Layout,
        k: u32,
        idx: u32,
        mk: MapKey,
        key_t: &Type,
        line: usize,
    ) -> Result<(), String> {
        let Some((kind, klen)) = mk.kind() else {
            return self.map_probe(m, b, hdr, l, k, idx, mk, key_t, line);
        };
        b.ins(&Instruction::I32Const(kind));
        b.addr(klen as u32);
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::KEYS]);
        b.ins(&Instruction::LocalGet(k));
        if mk != MapKey::I64 {
            b.i64_of_addr();
        }
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::IDX]);
        load_i32(b, hdr, l.fields[map::CAP]);
        b.ins(&Instruction::Call(self.cx.rt.map_find));
        b.ins(&Instruction::LocalSet(idx));
        Ok(())
    }

    /// [`Fn_::map_scan`] for a key its impls compare: hashes the key at the address `k`
    /// holds through its type's `Hashable` impl, then walks `mapProbe`'s candidates,
    /// comparing each through the type's `Eq` impl.
    #[allow(clippy::too_many_arguments)]
    fn map_probe(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        l: &Layout,
        k: u32,
        idx: u32,
        mk: MapKey,
        key_t: &Type,
        line: usize,
    ) -> Result<(), String> {
        let ks = mk.stride(self.cx.width);
        let (s, ent, cand) = (b.local(ValType::I32), b.local(ValType::I32), b.addr_local());
        self.call_key_impl(m, b, prelude::Role::Hashable, key_t, &[k], line)?;
        b.ins(&Instruction::Call(self.cx.rt.map_own_hash));
        b.ins(&Instruction::LocalTee(idx));
        b.ins(&Instruction::LocalSet(s));
        // A map that never grew has no index to probe.
        load_i32(b, hdr, l.fields[map::CAP]);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        let out = self.depth;
        b.ins(&Instruction::Block(BlockType::Empty));
        self.depth += 1;
        let again = self.depth;
        b.ins(&Instruction::Loop(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::IDX]);
        load_i32(b, hdr, l.fields[map::CAP]);
        b.ins(&Instruction::I32Const(2));
        b.ins(&Instruction::I32Mul);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::Call(self.cx.rt.map_probe));
        b.ins(&Instruction::LocalTee(s)).addr_of_u32();
        b.addr(4).addr_mul();
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::IDX]);
        b.addr_add();
        b.ins(&Instruction::I32Load(word()));
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::I32Sub);
        b.ins(&Instruction::LocalTee(ent));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32LtS);
        let miss = self.br_to(out);
        b.ins(&Instruction::BrIf(miss));
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::KEYS]);
        b.ins(&Instruction::LocalGet(ent)).addr_of_u32();
        b.addr(ks as u32);
        b.addr_mul();
        b.addr_add();
        b.ins(&Instruction::LocalSet(cand));
        self.call_key_impl(m, b, prelude::Role::Eq, key_t, &[cand, k], line)?;
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(ent));
        b.ins(&Instruction::LocalSet(idx));
        let hit = self.br_to(out);
        b.ins(&Instruction::Br(hit));
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(s));
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::I32Add);
        b.ins(&Instruction::LocalSet(s));
        let back = self.br_to(again);
        b.ins(&Instruction::Br(back));
        b.ins(&Instruction::End);
        self.depth -= 1;
        b.ins(&Instruction::End);
        self.depth -= 1;
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Calls the `role` impl member of `key_t` on the key values at the addresses `args`
    /// hold, leaving its result on the stack. The checker reached the member where it
    /// admitted `key_t` as a key.
    fn call_key_impl(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        role: prelude::Role,
        key_t: &Type,
        args: &[u32],
        line: usize,
    ) -> Result<(), String> {
        let f = ftypes::type_key(key_t)
            .map(|key| ftypes::impl_method_name(role.name(), &key, role.member(0)));
        let of = f.as_deref().unwrap_or_default();
        let sig = match (self.cx.sigs.get(of), self.cx.generics.get(of)) {
            (Some(sig), _) => sig.clone(),
            (None, Some(f)) => self.generic_sig(m, f, &vec![key_t.clone(); args.len()], line)?,
            (None, None) => {
                return unsupported(
                    &format!("the `{}` impl of the key `{key_t}`", role.name()),
                    line,
                )
            }
        };
        for (a, param) in args.iter().zip(&sig.params) {
            self.push_place(b, Place::Local(*a), key_t, line)?;
            self.coerce(m, b, key_t, param, line)?;
        }
        b.ins(&Instruction::Call(sig.index));
        Ok(())
    }

    /// Stores the key `k` holds into the key column entry whose address is on the stack. `dup` gives a read key's copy its own heap; a key the
    /// map takes moves in.
    #[allow(clippy::too_many_arguments)]
    fn map_store_key(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        k: u32,
        mk: MapKey,
        key_t: &Type,
        dup: bool,
        line: usize,
    ) -> Result<(), String> {
        match mk {
            MapKey::I64 => {
                b.ins(&Instruction::LocalGet(k));
                b.ins(&Instruction::I64Store(at(0)));
            }
            MapKey::Pack(stride) => {
                b.ins(&Instruction::LocalGet(k));
                b.copy(stride);
            }
            MapKey::Bytes => {
                b.ins(&Instruction::LocalGet(k));
                if dup {
                    self.str_dup(b);
                }
                b.store_addr(0);
            }
            MapKey::Impls(_) => {
                let e = b.addr_local();
                b.ins(&Instruction::LocalTee(e));
                b.ins(&Instruction::LocalGet(k));
                b.copy_of(&*self.cx.layout(key_t, line)?);
                if dup {
                    self.copy_at(m, b, e, key_t, line)?;
                }
            }
        }
        Ok(())
    }

    /// A local holding `base + at`, or `base` itself for 0.
    fn offset_local(&self, b: &mut Frame, base: u32, at: i32) -> u32 {
        if at == 0 {
            return base;
        }
        let l = b.addr_local();
        b.ins(&Instruction::LocalGet(base));
        b.addr(at as u32);
        b.addr_add();
        b.ins(&Instruction::LocalSet(l));
        l
    }

    /// `mapAppend(hdr, h, ks, esz)` for a key the map at `hdr` does not hold, whose stored hash
    /// `idx` holds: sets `idx` to the new entry's position, whose value is `esz` bytes, and
    /// leaves the address of its key on the stack.
    fn map_append(&mut self, b: &mut Frame, hdr: u32, l: &Layout, idx: u32, mk: MapKey, esz: i32) {
        b.ins(&Instruction::LocalGet(hdr));
        b.ins(&Instruction::LocalGet(idx));
        b.addr(mk.stride(self.cx.width) as u32);
        b.addr(esz as u32);
        b.ins(&Instruction::Call(self.cx.rt.map_append));
        b.ins(&Instruction::LocalSet(idx));
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::KEYS]);
        b.ins(&Instruction::LocalGet(idx)).addr_of_u32();
        b.addr(mk.stride(self.cx.width) as u32).addr_mul();
        b.addr_add();
    }

    /// `mapSettle(hdr, ks, esz)` on the map at `hdr`, which this code owns, so a walk of its
    /// columns meets no hole. The test for one stays inline: most maps have none.
    fn map_settle(&mut self, b: &mut Frame, hdr: u32, l: &Layout, ks: i32, esz: i32) {
        map_holed(b, hdr, l);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(hdr));
        b.addr(ks as u32);
        b.addr(esz as u32);
        b.ins(&Instruction::Call(self.cx.rt.map_settle));
        self.depth -= 1;
        b.ins(&Instruction::End);
    }

    /// Which key family a map runs on ([`MapKey`]).
    fn map_key(&mut self, key_t: &Type, line: usize) -> Result<MapKey, String> {
        Ok(match self.cx.resolve(key_t) {
            t if t.is_integral() || t == Type::Bool => match self.cx.layout(key_t, line)?.size {
                8 => MapKey::I64,
                n => MapKey::Pack(n),
            },
            t @ (Type::Record(_) | Type::Enum(_)) => match ftypes::key_hashed(&t, self.cx.types) {
                false => MapKey::Pack(self.cx.layout(key_t, line)?.size),
                true if matches!(self.cx.repr(key_t, line)?, Repr::Agg(_)) => {
                    MapKey::Impls(self.stride(key_t, line)?)
                }
                true => return unsupported(&format!("a `Map` key of `{key_t}`"), line),
            },
            _ => MapKey::Bytes,
        })
    }

    /// The key type of the map type `mty`.
    fn map_key_type(&self, mty: &Type) -> Type {
        self.cx
            .resolve(mty)
            .into_map()
            .map_or(Type::string(), |(k, _)| k)
    }

    /// Packs the key on the stack into a zeroed frame slot, so a byte compare is field-wise
    /// equality. Returns a local holding the slot's address.
    fn pack_key(&mut self, b: &mut Frame, key_t: &Type, line: usize) -> Result<u32, String> {
        let l = self.cx.layout(key_t, line)?;
        if let Repr::Scalar(v) = self.cx.repr(key_t, line)? {
            let (key, dst) = (b.local(v), b.addr_local());
            b.ins(&Instruction::LocalSet(key));
            let off = b.alloc(l.size, l.align);
            b.slot(off);
            b.ins(&Instruction::LocalTee(dst));
            b.ins(&Instruction::LocalGet(key));
            b.ins(&self.cx.store(key_t, 0));
            return Ok(dst);
        }
        let src = b.addr_local();
        b.ins(&Instruction::LocalSet(src));
        let off = b.alloc(l.size, l.align);
        let dst = b.addr_local();
        b.slot(off);
        b.ins(&Instruction::LocalSet(dst));
        b.ins(&Instruction::LocalGet(dst));
        b.ins(&Instruction::I32Const(0));
        b.addr(l.size);
        b.ins(&Instruction::MemoryFill(0));
        self.pack_fields(b, src, dst, 0, key_t, line)?;
        Ok(dst)
    }

    /// Copies one level of a pack: a record field by field, recursively, so padding stays
    /// zero; a scalar or fieldless enum whole.
    fn pack_fields(
        &mut self,
        b: &mut Frame,
        src: u32,
        dst: u32,
        off: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if let Some(fs) = self.cx.fields(ty) {
            let l = self.cx.layout(ty, line)?;
            for (i, f) in fs.iter().enumerate() {
                self.pack_fields(b, src, dst, off + l.fields[i], &f.ty, line)?;
            }
            return Ok(());
        }
        let sz = self.cx.layout(ty, line)?;
        Dest::Addr(dst, off).addr(b, 0);
        Dest::Addr(src, off).addr(b, 0);
        b.copy_of(&sz);
        Ok(())
    }

    fn map_val_addr(&mut self, b: &mut Frame, hdr: u32, l: &Layout, idx: u32, esz: i32) {
        b.ins(&Instruction::LocalGet(hdr));
        b.load_addr(l.fields[map::VALS]);
        b.ins(&Instruction::LocalGet(idx)).addr_of_u32();
        b.addr(esz as u32).addr_mul();
        b.addr_add();
    }

    /// Returns the index of the key `key` names in the map at `hdr`, negative on a miss,
    /// with the map's layout and key family.
    fn map_find(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        key: &Val,
        line: usize,
    ) -> Result<(u32, Arc<Layout>, MapKey), String> {
        let (k, l, mk) = self.map_key_local(m, b, mty, key, line)?;
        let idx = b.local(ValType::I32);
        let key_t = self.map_key_type(mty);
        self.map_scan(m, b, hdr, &l, k, idx, mk, &key_t, line)?;
        Ok((idx, l, mk))
    }

    /// The key `key` names, in a local at the form [`Fn_::map_scan`] probes
    /// with, with the map's layout and key family.
    fn map_key_local(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        mty: &Type,
        key: &Val,
        line: usize,
    ) -> Result<(u32, Arc<Layout>, MapKey), String> {
        let key_t = self.map_key_type(mty);
        let mk = self.map_key(&key_t, line)?;
        let l = self.cx.layout(mty, line)?;
        let k = match mk {
            MapKey::I64 => {
                let k = b.local(ValType::I64);
                self.core_val(m, b, key, &key_t, line)?;
                b.ins(&Instruction::LocalSet(k));
                k
            }
            MapKey::Pack(_) => {
                self.core_val(m, b, key, &key_t, line)?;
                self.pack_key(b, &key_t, line)?
            }
            MapKey::Bytes | MapKey::Impls(_) => {
                let k = b.addr_local();
                self.core_val(m, b, key, &key_t, line)?;
                b.ins(&Instruction::LocalSet(k));
                k
            }
        };
        Ok((k, l, mk))
    }

    /// `m[k]`: an `Option<V>`, never a trap. The map's address is on the stack.
    fn map_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        mty: &Type,
        val: &Type,
        key: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let esz = self.stride(val, line)? as i32;
        let hdr = b.addr_local();
        b.ins(&Instruction::LocalSet(hdr));
        let (idx, l, _) = self.map_find(m, b, hdr, mty, key, line)?;

        let oty = Type::option(val.clone());
        let Repr::Agg(ol) = self.cx.repr(&oty, line)? else {
            return internal("an `Option` that is not an aggregate", line);
        };
        let off = b.alloc(ol.size, ol.align);
        // `None` first, then overwritten on a hit - one destination, no join, and
        // the miss case is exactly the zero header.
        b.slot(off);
        b.ins(&Instruction::I32Const(0));
        b.addr(ol.size);
        b.ins(&Instruction::MemoryFill(0));
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32GeS);
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(b.base()));
        b.ins(&Instruction::I64Const(1));
        b.ins(&Instruction::I64Store(at(off + ol.fields[0])));
        match self.word2(val)? {
            // Two words side by side in the value buffer: one copy, no encoding.
            Word::Inline2 => {
                b.slot(off + ol.fields[1]);
                self.map_val_addr(b, hdr, &l, idx, esz);
                b.copy(16);
            }
            // A value wider than a word (an aggregate, a vector): the payload word points
            // at the entry in the map's buffer, whose bytes are the box's. The `Option`
            // is a borrow of the entry, and every write to the map ends it before the
            // buffer can move, so nothing allocates and nothing frees a box (#463).
            Word::Boxed => {
                b.ins(&Instruction::LocalGet(b.base()));
                self.map_val_addr(b, hdr, &l, idx, esz);
                b.i64_of_addr();
                b.ins(&Instruction::I64Store(at(off + ol.fields[1])));
            }
            _ => {
                b.ins(&Instruction::LocalGet(b.base()));
                self.map_val_addr(b, hdr, &l, idx, esz);
                b.ins(&self.cx.load(val, 0));
                self.encode_word2(b, val, line)?;
                b.ins(&Instruction::I64Store(at(off + ol.fields[1])));
            }
        }
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.slot(off);
        Ok(oty)
    }

    /// `close(s)` and `boxStream(s)`, the builtins
    /// [`Spec::Effect`] names.
    fn effect(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        match name {
            "boxStream" => return self.stream_box(m, b, args, line),
            "task$hostCancel" => {
                self.core_arg(m, b, name, args, 0, Some(&Type::Int), line)?;
                b.ins(&self.cx.wait_call(|w| w.cancel));
            }
            "task$hostDone" => {
                self.core_arg(m, b, name, args, 0, Some(&Type::Int), line)?;
                self.core_arg(m, b, name, args, 1, Some(&INT32), line)?;
                self.core_arg(m, b, name, args, 2, Some(&Type::Int), line)?;
                b.ins(&self.cx.wait_call(|w| w.done));
            }
            // A stepped stream owns a cell from a fixed slab of 65536, which a leak would
            // exhaust; the tag tells a stepped stream from a buffer one.
            _ => {
                let got = self.core_arg(m, b, name, args, 0, None, line)?;
                let got = self.cx.resolve(&got);
                let Some(elem) = got.stream_of().cloned() else {
                    return unsupported(&format!("`{name}` of `{got}`"), line);
                };
                let s = b.addr_local();
                b.ins(&Instruction::LocalSet(s));
                self.stream_release(m, b, Place::Local(s), &elem, line)?;
            }
        }
        Ok(Type::Unit)
    }

    /// A SIMD builtin: a lane constructor, a lane read or write, a mask reduction, or a load or store of consecutive
    /// array elements. The vector operand's own type chooses the opcode.
    fn lanes(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        span: Result<Option<Check>, String>,
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let gives = ret.and_then(|t| Vector::of(&self.cx.resolve(t)));
        if matches!(name, "@total" | "@select")
            || gives.is_some_and(|v| v.parts > 1)
            || args.iter().any(|(v, _)| self.wide(v).is_some())
        {
            return self.wide_lanes(m, b, name, args, span, ret, line);
        }
        match name {
            // A constant index in range is an immediate with no check. Any other goes
            // through memory, where a lane has an address.
            "@lane" | "@replaceLane" if args.len() == 2 + usize::from(name != "@lane") => {
                let v = self.vector_arg(m, b, name, args, 0, line)?;
                let Some(k) = core_lane(args, 1, v.n.into()) else {
                    let vec = b.local(ValType::V128);
                    b.ins(&Instruction::LocalSet(vec));
                    return self.lane_at(m, b, name, v, &[vec], args, line);
                };
                if name == "@lane" {
                    v.extract(b, k);
                    return Ok(v.lane);
                }
                self.core_arg(m, b, name, args, 2, Some(&v.lane), line)?;
                b.ins(&v.replace(k));
                return Ok(v.ty);
            }
            // `v128.any_true` tests any bit, which equals per-lane any-true because a
            // mask lane is all-ones or all-zeros. Both push an `i32` that is 0 or 1.
            "@anyTrue" | "@allTrue" if args.len() == 1 => {
                let v = self.vector_arg(m, b, name, args, 0, line)?;
                b.ins(&match name {
                    "@anyTrue" => Instruction::V128AnyTrue,
                    _ => v.all_true(),
                });
                return Ok(Type::Bool);
            }
            // Consecutive elements as one 16-byte access behind one bounds check.
            // `elem_addr` scales by the array's element size, so it needs no lane
            // knowledge.
            "@simd_store" if args.len() == 3 => {
                let vec = self.core_ty(&args[2].0, &Type::Unit);
                self.vector_at(m, b, name, args, span?, line)?;
                self.core_arg(m, b, name, args, 2, Some(&vec), line)?;
                b.ins(&Instruction::V128Store(mem_arg(0, 0)));
                return Ok(Type::Unit);
            }
            _ => {}
        }
        let vec = ret.map(|t| self.cx.resolve(t));
        let Some(v) = vec.as_ref().and_then(Vector::of) else {
            return internal(&format!("`{name}` of no vector"), line);
        };
        match name {
            // The first lane, which the stack may hold already, fills the vector, and each
            // later one replaces its own.
            "@simd_of" => {
                for i in 0..args.len() {
                    self.core_arg(m, b, name, args, i, Some(&v.lane), line)?;
                    b.ins(&match i {
                        0 => v.splat(),
                        _ => v.replace(i as u8),
                    });
                }
            }
            "@simd_splat" => {
                self.core_arg(m, b, name, args, 0, Some(&v.lane), line)?;
                b.ins(&v.splat());
            }
            "@simd_load" => {
                self.vector_at(m, b, name, args, span?, line)?;
                // `align: 0` is a log2 exponent: one byte. Nothing guarantees 16-byte
                // alignment, and an overstated hint lets the engine assume it.
                b.ins(&Instruction::V128Load(mem_arg(0, 0)));
            }
            _ => {
                let op = vyrn_frontend::vector::op(name).unwrap_or_default();
                for i in 0..args.len() {
                    self.core_arg(m, b, name, args, i, Some(&v.ty), line)?;
                }
                if !v.lane_wise(b, &op) {
                    return internal(&format!("`{name}` on `{}`", v.ty), line);
                }
            }
        }
        Ok(v.ty)
    }

    /// Lane `args[1]` of the vector `v` in the locals `vec`, or that vector with the lane
    /// set to `args[2]`, at an index the program computes.
    fn lane_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        v: Vector,
        vec: &[u32],
        args: &[(Val, Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let row = core_check(
            &mut self.core_w,
            line,
            |g| matches!(g, Guard::Below(k, _) if *k == args[1].0),
        )?;
        let row = self.row(m, b, row);
        self.core_arg(m, b, name, args, 1, Some(&Type::Int), line)?;
        let idx = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(idx));
        if let Some(row) = row {
            b.ins(&Instruction::LocalGet(idx));
            b.ins(&Instruction::I64Const(v.n.into()));
            b.ins(&Instruction::I64GeU);
            b.ins(&Instruction::If(BlockType::Empty));
            self.depth += 1;
            self.check_trap(m, b, &row, Some(idx));
            self.depth -= 1;
            b.ins(&Instruction::End);
        }
        let slot = b.alloc(16 * v.parts, 16);
        for (p, l) in vec.iter().enumerate() {
            b.slot(slot);
            b.ins(&Instruction::LocalGet(*l));
            b.ins(&Instruction::V128Store(mem_arg(16 * p as u32, 0)));
        }
        b.slot(slot);
        b.ins(&Instruction::LocalGet(idx));
        b.addr_of_i64();
        b.addr(v.width());
        b.addr_mul();
        b.addr_add();
        if name == "@replaceLane" {
            self.core_arg(m, b, name, args, 2, Some(&v.lane), line)?;
            b.ins(&self.cx.store(&v.lane, 0));
            for p in 0..v.parts {
                b.slot(slot);
                b.ins(&Instruction::V128Load(mem_arg(16 * p, 0)));
            }
            return Ok(v.ty);
        }
        // Every byte of a mask's lane is all ones or all zeros.
        match v.lane {
            Type::Bool => {
                b.ins(&Instruction::I32Load8U(byte()));
                b.ins(&Instruction::I32Const(1));
                b.ins(&Instruction::I32And);
            }
            _ => _ = b.ins(&self.cx.load(&v.lane, 0)),
        }
        Ok(v.lane)
    }

    /// The vector `v` holds, where it has more than one part.
    fn wide(&self, v: &Val) -> Option<Vector> {
        match v {
            Val::Name(_) => self.wide_ty(&self.core_ty(v, &Type::Int)),
            _ => None,
        }
    }

    /// The vector `ty` is, where it has more than one part.
    fn wide_ty(&self, ty: &Type) -> Option<Vector> {
        Vector::of(&self.cx.resolved(ty)).filter(|v| v.parts > 1)
    }

    /// The locals that hold the parts of the vector `v` names.
    fn vector_parts(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        v: &Val,
        line: usize,
    ) -> Result<(Vector, Vec<u32>), String> {
        let ty = self.core_ty(v, &Type::Int);
        let Some(of) = Vector::of(&self.cx.resolve(&ty)) else {
            return internal("the parts of no vector", line);
        };
        if let Val::Name(n) = v {
            if let Some((Place::Words(first), _)) = self.core_place(*n) {
                let parts = (first..first + of.parts).collect();
                return Ok((of, parts));
            }
        }
        self.core_val(m, b, v, &ty, line)?;
        if of.parts == 1 {
            let l = b.local(ValType::V128);
            b.ins(&Instruction::LocalSet(l));
            return Ok((of, vec![l]));
        }
        let a = self.scratch(b, self.cx.width.val(), 1);
        b.ins(&Instruction::LocalSet(a));
        let parts = (0..of.parts)
            .map(|p| {
                b.ins(&Instruction::LocalGet(a));
                b.ins(&Instruction::V128Load(mem_arg(16 * p, 4)));
                let l = b.local(ValType::V128);
                b.ins(&Instruction::LocalSet(l));
                l
            })
            .collect();
        Ok((of, parts))
    }

    /// Leaves a vector whose parts are on the stack as its type crosses rows: one part
    /// as a value, more where [`Fn_::words_wanted`] asks for them, and otherwise the
    /// address of a slot that holds them.
    fn vector_out(&mut self, b: &mut Frame, ty: Type) -> Type {
        let parts = Vector::of(&self.cx.resolved(&ty)).map_or(1, |v| v.parts);
        if parts == 1 || std::mem::take(&mut self.words_wanted) {
            return ty;
        }
        let first = b.local(ValType::V128);
        for _ in 1..parts {
            b.local(ValType::V128);
        }
        for p in (0..parts).rev() {
            b.ins(&Instruction::LocalSet(first + p));
        }
        let slot = b.alloc(16 * parts, 16);
        for p in 0..parts {
            b.slot(slot);
            b.ins(&Instruction::LocalGet(first + p));
            b.ins(&Instruction::V128Store(mem_arg(16 * p, 4)));
        }
        b.slot(slot);
        ty
    }

    /// The operator `op` on a vector `of` of more than one part: once per part.
    fn wide_prim(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        op: &Op,
        vs: &[Val],
        of: Vector,
        line: usize,
    ) -> Result<Type, String> {
        let mut operands = Vec::new();
        for v in vs {
            operands.push(self.vector_parts(m, b, v, line)?.1);
        }
        let mut masks = Vec::new();
        for p in 0..of.parts as usize {
            for parts in &operands {
                b.ins(&Instruction::LocalGet(parts[p]));
            }
            match op {
                Op::Un(UnOp::Neg) => _ = b.ins(&of.neg()),
                Op::Un(UnOp::BitNot) => _ = b.ins(&Instruction::V128Not),
                Op::Bin(o) if of.binary(b, *o) => {
                    if o.compare().is_some() {
                        let l = b.local(ValType::V128);
                        b.ins(&Instruction::LocalSet(l));
                        masks.push(l);
                    }
                }
                _ => return unsupported(&format!("`{op:?}` on `{}`", of.ty), line),
            }
        }
        if masks.is_empty() {
            return Ok(self.vector_out(b, of.ty));
        }
        of.narrow(b, masks);
        Ok(self.vector_out(b, Type::simd(Type::Bool, of.n as usize)))
    }

    /// [`Fn_::lanes`] where a vector has more than one part, and `total` and `select` on any.
    fn wide_lanes(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        span: Result<Option<Check>, String>,
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let Some((first, _)) = args.first() else {
            return internal(&format!("`{name}` with no operand"), line);
        };
        match name {
            "@lane" | "@replaceLane" => {
                let (v, parts) = self.vector_parts(m, b, first, line)?;
                let Some(k) = core_lane(args, 1, v.n.into()) else {
                    let t = self.lane_at(m, b, name, v, &parts, args, line)?;
                    return Ok(match name {
                        "@lane" => t,
                        _ => self.vector_out(b, t),
                    });
                };
                let (at, k) = (u32::from(k) / v.per, (u32::from(k) % v.per) as u8);
                if name == "@lane" {
                    b.ins(&Instruction::LocalGet(parts[at as usize]));
                    v.extract(b, k);
                    return Ok(v.lane);
                }
                for (p, l) in parts.iter().enumerate() {
                    b.ins(&Instruction::LocalGet(*l));
                    if p as u32 == at {
                        self.core_arg(m, b, name, args, 2, Some(&v.lane), line)?;
                        b.ins(&v.replace(k));
                    }
                }
                Ok(self.vector_out(b, v.ty))
            }
            "@anyTrue" | "@allTrue" => {
                let (v, parts) = self.vector_parts(m, b, first, line)?;
                b.ins(&Instruction::LocalGet(parts[0]));
                for l in &parts[1..] {
                    b.ins(&Instruction::LocalGet(*l));
                    b.ins(&match name {
                        "@anyTrue" => Instruction::V128Or,
                        _ => Instruction::V128And,
                    });
                }
                b.ins(&match name {
                    "@anyTrue" => Instruction::V128AnyTrue,
                    _ => v.all_true(),
                });
                Ok(Type::Bool)
            }
            "@total" => {
                let (v, parts) = self.vector_parts(m, b, first, line)?;
                for k in 0..v.n {
                    b.ins(&Instruction::LocalGet(parts[(k / v.per) as usize]));
                    v.extract(b, (k % v.per) as u8);
                    if k > 0 {
                        let rows = [None, None];
                        self.bin_ins(m, b, BinOp::Add, &v.lane, &v.lane, rows, line)?;
                    }
                }
                Ok(v.lane)
            }
            "@select" if args.len() == 3 => {
                let (_, mask) = self.vector_parts(m, b, first, line)?;
                let (v, yes) = self.vector_parts(m, b, &args[1].0, line)?;
                let (_, no) = self.vector_parts(m, b, &args[2].0, line)?;
                let mask = v.widen(b, mask);
                for p in 0..v.parts as usize {
                    b.ins(&Instruction::LocalGet(yes[p]));
                    b.ins(&Instruction::LocalGet(no[p]));
                    b.ins(&Instruction::LocalGet(mask[p]));
                    b.ins(&Instruction::V128Bitselect);
                }
                Ok(self.vector_out(b, v.ty))
            }
            "@simd_store" if args.len() == 3 => {
                let (_, parts) = self.vector_parts(m, b, &args[2].0, line)?;
                self.vector_at(m, b, name, args, span?, line)?;
                let a = b.addr_local();
                b.ins(&Instruction::LocalSet(a));
                for (p, l) in parts.iter().enumerate() {
                    b.ins(&Instruction::LocalGet(a));
                    b.ins(&Instruction::LocalGet(*l));
                    b.ins(&Instruction::V128Store(mem_arg(16 * p as u32, 0)));
                }
                Ok(Type::Unit)
            }
            _ => {
                let Some(v) = ret.and_then(|t| Vector::of(&self.cx.resolve(t))) else {
                    return internal(&format!("`{name}` of no vector"), line);
                };
                match name {
                    "@simd_of" => {
                        for i in 0..args.len() {
                            self.core_arg(m, b, name, args, i, Some(&v.lane), line)?;
                            b.ins(&match i as u32 % v.per {
                                0 => v.splat(),
                                at => v.replace(at as u8),
                            });
                        }
                    }
                    "@simd_splat" => {
                        self.core_arg(m, b, name, args, 0, Some(&v.lane), line)?;
                        b.ins(&v.splat());
                        let l = b.local(ValType::V128);
                        b.ins(&Instruction::LocalSet(l));
                        for _ in 0..v.parts {
                            b.ins(&Instruction::LocalGet(l));
                        }
                    }
                    "@simd_load" => {
                        self.vector_at(m, b, name, args, span?, line)?;
                        let a = b.addr_local();
                        b.ins(&Instruction::LocalSet(a));
                        for p in 0..v.parts {
                            b.ins(&Instruction::LocalGet(a));
                            b.ins(&Instruction::V128Load(mem_arg(16 * p, 0)));
                        }
                    }
                    _ => {
                        let op = vyrn_frontend::vector::op(name).unwrap_or_default();
                        let mut operands = Vec::new();
                        for (a, _) in args {
                            operands.push(self.vector_parts(m, b, a, line)?.1);
                        }
                        for p in 0..v.parts as usize {
                            for parts in &operands {
                                b.ins(&Instruction::LocalGet(parts[p]));
                            }
                            if !v.lane_wise(b, &op) {
                                return internal(&format!("`{name}` on `{}`", v.ty), line);
                            }
                        }
                    }
                }
                Ok(self.vector_out(b, v.ty))
            }
        }
    }

    /// Argument `i`, a vector, on the stack.
    fn vector_arg(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        i: usize,
        line: usize,
    ) -> Result<Vector, String> {
        let t = self.core_arg(m, b, name, args, i, None, line)?;
        match Vector::of(&self.cx.resolve(&t)) {
            Some(v) => Ok(v),
            None => internal(&format!("`{name}` of no vector"), line),
        }
    }

    /// The address of the vector that starts at element `args[1]` of the array
    /// `args[0]`, past the bounds check `span` keeps.
    fn vector_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        span: Option<Check>,
        line: usize,
    ) -> Result<(), String> {
        let aty = self.core_arg(m, b, name, args, 0, None, line)?;
        let w = self.walk(b, &aty, line)?;
        self.core_arg(m, b, name, args, 1, Some(&Type::Int), line)?;
        let idx = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(idx));
        if let Some(row) = span {
            self.bounds_check_span(m, b, &w, idx, &row);
        }
        self.elem_addr(b, &w, idx);
        Ok(())
    }

    /// `m.keys()` with the map's address in `hdr`: a snapshot `Array<K>` in its own buffer.
    /// String keys are dup'd per element, because the array owns its elements; Int64 and
    /// packed keys copy with the buffer.
    fn map_keys(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        line: usize,
    ) -> Result<Type, String> {
        let Some((key_t, _)) = self.cx.resolve(mty).into_map() else {
            return unsupported(&format!("`keys` on `{mty}`"), line);
        };
        let mk = self.map_key(&key_t, line)?;
        let l = self.cx.layout(mty, line)?;
        let aty = Type::array(key_t.clone());
        let (len, blk) = (b.addr_local(), b.addr_local());
        load_wrapped(b, hdr, l.fields[map::LEN]);
        b.ins(&Instruction::LocalSet(len));
        b.ins(&Instruction::LocalGet(hdr));
        b.addr(mk.stride(self.cx.width) as u32);
        b.ins(&Instruction::Call(self.cx.rt.map_keys_copy));
        b.ins(&Instruction::LocalSet(blk));
        if mk.owns() {
            let data = b.addr_local();
            b.ins(&Instruction::LocalGet(blk));
            b.addr(arr_data_at());
            b.addr_add();
            b.ins(&Instruction::LocalSet(data));
            let stride = self.stride(&key_t, line)?;
            self.each(m, b, ShapeWalk::Copy, data, len, stride, &key_t, line)?;
        }
        b.ins(&Instruction::LocalGet(blk));
        Ok(aty)
    }

    /// `m.remove(k)` on the map at `hdr`: releases and drops the entry of the key `key` names,
    /// and leaves whether it existed on the stack.
    fn map_remove(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        hdr: u32,
        mty: &Type,
        key: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let Some((key_t, val)) = self.cx.resolve(mty).into_map() else {
            return unsupported(&format!("`remove` on `{mty}`"), line);
        };
        let (idx, l, mk) = self.map_find(m, b, hdr, mty, key, line)?;
        let found = b.local(ValType::I32);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::I32GeS);
        b.ins(&Instruction::LocalSet(found));
        // The survivors keep their positions, so insertion order holds and a re-inserted key
        // moves to the end.
        let esz = self.stride(&val, line)? as i32;
        b.ins(&Instruction::LocalGet(found));
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // The map owns the key and value, so release both before `mapRemoveAt`
        // moves survivors over them; the runtime has no types. Int64 and packed keys
        // own nothing. Nothing aliases the entry, because `keys()` copies. No `region`
        // check: the arena refuses `String` keys, and a map built in one holds buffers
        // the arena never had.
        let mut cols = vec![(l.fields[map::VALS], esz, val.clone())];
        if mk.owns() {
            cols.insert(0, (l.fields[map::KEYS], mk.stride(self.cx.width), key_t));
        }
        for (field, stride, ety) in cols {
            let a = b.addr_local();
            b.ins(&Instruction::LocalGet(hdr));
            b.load_addr(field);
            b.ins(&Instruction::LocalGet(idx)).addr_of_u32();
            b.addr(stride as u32).addr_mul();
            b.addr_add();
            b.ins(&Instruction::LocalSet(a));
            self.rel_entry(m, b, a, &ety, line)?;
        }
        b.ins(&Instruction::LocalGet(hdr));
        b.addr(mk.stride(self.cx.width) as u32);
        b.addr(esz as u32);
        b.ins(&Instruction::LocalGet(idx));
        b.ins(&Instruction::Call(self.cx.rt.map_remove_at));
        self.depth -= 1;
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(found));
        Ok(Type::Bool)
    }
}

/// A `BoundedArray<T, N>` is `{ i64 len, [N x T] inline }`: the slots up to `len` hold values,
/// and nothing reads the others.
impl<'p> Fn_<'_, 'p> {
    /// Walks the live slots of the `BoundedArray` `ty` at address `a`.
    fn bounded_each(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        walk: ShapeWalk,
        a: u32,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        let resolved = self.cx.resolve(ty);
        let Some((_, inner, _)) = resolved.as_inline() else {
            return Err(gap("the slots of a BoundedArray", line));
        };
        let l = self.cx.layout(ty, line)?;
        let stride = self.stride(inner, line)?;
        let n = b.addr_local();
        load_wrapped(b, a, l.fields[bounded_array::LEN]);
        b.ins(&Instruction::LocalSet(n));
        let slots = self.offset_local(b, a, l.fields[bounded_array::INLINE] as i32);
        self.each(m, b, walk, slots, n, stride, inner, line)
    }

    /// The `[len x inner]` whose address is on the stack as the `BoundedArray` `want`. An
    /// empty one is written in place and puts nothing on the stack.
    fn bounded_from_fixed(
        &mut self,
        b: &mut Frame,
        inner: &Type,
        len: usize,
        want: &Type,
        line: usize,
    ) -> Result<(), String> {
        let src = b.addr_local();
        if len > 0 {
            b.ins(&Instruction::LocalSet(src));
        }
        let l = self.cx.layout(want, line)?;
        let off = b.alloc(l.size, l.align);
        bounded_len(b, Dest::Slot(off), &l, len);
        if len > 0 {
            b.slot(off + l.fields[bounded_array::INLINE]);
            b.ins(&Instruction::LocalGet(src));
            b.copy(self.extent(inner, len, line)?);
        }
        b.slot(off);
        Ok(())
    }

    /// `bounded(v)`: the elements of the inline array `v`, moved into the slots of the
    /// `BoundedArray` `ret`, in `hint`'s storage where there is one.
    fn bounded(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        v: &Val,
        ret: Option<&Type>,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        let from = self.core_ty(v, &Type::Int);
        let Some(ty) = ret.map(|t| self.cx.resolve(t)) else {
            return internal("a bounded array the checker did not type", line);
        };
        let of = self.cx.resolve(&from);
        let (Some((_, inner, len)), Some((_, _, room))) = (of.as_inline(), ty.as_inline()) else {
            return unsupported(&format!("`bounded` of `{from}`"), line);
        };
        let l = self.cx.layout(&ty, line)?;
        let used = hint.is_some();
        let dest = match hint {
            Some((d, _)) => d,
            None => Dest::Slot(b.alloc(l.size, l.align)),
        };
        bounded_len(b, dest, &l, len.min(room));
        if len > room {
            // The first element past the room is the push that traps.
            dest.addr(b, l.fields[bounded_array::LEN]);
            b.ins(&Instruction::I64Const(room as i64));
            b.ins(&Instruction::Call(self.cx.rt.bounded_push));
            b.ins(&Instruction::Drop);
        } else if len > 0 {
            let bytes = self.extent(inner, len, line)?;
            let to = l.fields[bounded_array::INLINE];
            if bytes <= WORDS && bytes % 8 == 0 {
                // A literal was just stored a word at a time, and a wider read of it waits for
                // those stores.
                let src = b.addr_local();
                self.core_val(m, b, v, &from, line)?;
                b.ins(&Instruction::LocalSet(src));
                for k in (0..bytes).step_by(8) {
                    let to = dest.base(b, to + k);
                    b.ins(&Instruction::LocalGet(src));
                    b.ins(&Instruction::I64Load(at(k)));
                    b.ins(&Instruction::I64Store(at(to)));
                }
            } else {
                dest.addr(b, to);
                self.core_val(m, b, v, &from, line)?;
                b.copy(bytes);
            }
        }
        dest.addr(b, 0);
        self.dest_used = used;
        Ok(ty)
    }

    /// `heaped(v, more)`: the elements of the `BoundedArray` `v`, moved into a block with room
    /// for `more` after them. No element and no room leave the empty array.
    fn heaped(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        v: &Val,
        more: &Val,
        line: usize,
    ) -> Result<Type, String> {
        let from = self.core_ty(v, &Type::Int);
        let of = self.cx.resolve(&from);
        let Some((Intrinsic::BoundedArray, inner, _)) = of.as_inline() else {
            return unsupported(&format!("`heaped` of `{from}`"), line);
        };
        let l = self.cx.layout(&of, line)?;
        let stride = self.stride(inner, line)?;
        let (src, len, to) = (b.addr_local(), b.local(ValType::I64), b.addr_local());
        self.core_val(m, b, v, &from, line)?;
        b.ins(&Instruction::LocalSet(src));
        b.addr(0);
        b.addr(stride);
        b.ins(&Instruction::LocalGet(src));
        b.ins(&Instruction::I64Load(at(l.fields[bounded_array::LEN])));
        b.ins(&Instruction::LocalTee(len));
        let count = Type::IntN {
            bits: 32,
            signed: false,
        };
        self.core_val(m, b, more, &count, line)?;
        b.ins(&Instruction::I64ExtendI32U);
        b.ins(&Instruction::I64Add);
        b.ins(&Instruction::Call(self.cx.rt.arr_reserve));
        b.ins(&Instruction::LocalSet(to));
        // The empty array's header is nobody's to write.
        b.ins(&Instruction::LocalGet(len));
        b.ins(&Instruction::I64Const(0));
        b.ins(&Instruction::I64Ne);
        b.ins(&Instruction::If(BlockType::Empty));
        b.ins(&Instruction::LocalGet(to));
        b.ins(&Instruction::LocalGet(len));
        b.ins(&Instruction::I64Store(at(arr_len())));
        arr_data(b, to);
        b.ins(&Instruction::LocalGet(src));
        b.addr(l.fields[bounded_array::INLINE]);
        b.addr_add();
        b.ins(&Instruction::LocalGet(len));
        b.addr_of_i64();
        b.addr(stride);
        b.addr_mul();
        b.ins(&Instruction::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        b.ins(&Instruction::End);
        b.ins(&Instruction::LocalGet(to));
        Ok(Type::array(inner.clone()))
    }

    /// A `BoundedArray` literal from a core row, at `dest`.
    #[allow(clippy::too_many_arguments)]
    fn bounded_into(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        ty: &Type,
        inner: &Type,
        parts: &[Val],
        line: usize,
    ) -> Result<(), String> {
        let l = self.cx.layout(ty, line)?;
        bounded_len(b, dest, &l, parts.len());
        let slots = dest.at(l.fields[bounded_array::INLINE]);
        self.fixed_elems(m, b, slots, inner, parts, line)
    }
}

/// The most bytes a literal moves a word at a time ([`Fn_::bounded`]).
const WORDS: u32 = 64;

/// Writes the length of a `BoundedArray` at `dest`.
fn bounded_len(b: &mut Frame, dest: Dest, l: &Layout, len: usize) {
    let to = dest.base(b, l.fields[bounded_array::LEN]);
    b.ins(&Instruction::I64Const(len as i64));
    b.ins(&Instruction::I64Store(at(to)));
}

/// An 8-byte access at a static offset.
fn at(off: u32) -> MemArg {
    mem_arg(off, 3)
}

/// A 4-byte access at a static offset.
fn word_at(off: u32) -> MemArg {
    mem_arg(off, 2)
}

/// Where `len` sits in an `Array`'s block ([`layout::array_block`]).
fn arr_len() -> u32 {
    layout::array_block().fields[array::LEN]
}

/// Where `cap` sits in an `Array`'s block.
fn arr_cap() -> u32 {
    layout::array_block().fields[array::CAP]
}

/// Where element 0 sits in an `Array`'s block: past the header.
fn arr_data_at() -> u32 {
    layout::array_block().size
}

/// Loads the `Array` whose word is at the address in local `a` into a fresh local.
fn arr_word(b: &mut Frame, a: u32) -> u32 {
    let h = b.addr_local();
    b.ins(&Instruction::LocalGet(a))
        .load_addr(0)
        .ins(&Instruction::LocalSet(h));
    h
}

/// Pushes the address of element 0 of the `Array` in local `h`.
fn arr_data(b: &mut Frame, h: u32) {
    b.ins(&Instruction::LocalGet(h))
        .addr(arr_data_at())
        .addr_add();
}

/// Pushes the `i64` length of the `Array` in local `h`.
fn arr_length(b: &mut Frame, h: u32) {
    b.ins(&Instruction::LocalGet(h))
        .ins(&Instruction::I64Load(at(arr_len())));
}

/// Pushes the `i64` capacity of the `Array` in local `h`, below zero where a device alone holds
/// its elements ([`Fn_::away_op`]).
fn arr_capacity(b: &mut Frame, h: u32) {
    b.ins(&Instruction::LocalGet(h))
        .ins(&Instruction::I64Load(at(arr_cap())));
}

/// Pushes the `i64` count of the elements of the `Array` in local `h`, wherever they are.
fn arr_count(b: &mut Frame, h: u32) {
    b.ins(&Instruction::I64Const(0));
    arr_capacity(b, h);
    b.ins(&Instruction::I64Sub);
    arr_length(b, h);
    arr_capacity(b, h);
    b.ins(&Instruction::I64Const(0))
        .ins(&Instruction::I64LtS)
        .ins(&Instruction::Select);
}

/// A Vyrn integer type: a width, a signedness, and the wasm carrier both imply.
///
/// wasm has only `i32` and `i64` arithmetic, so an `Int8` rides an `i32`. The invariant: a value
/// is correctly represented in its carrier, sign-extended when signed and zero-extended when
/// not. So [`renorm`] is the only place a width is enforced, and signedness picks an opcode
/// rather than a fixup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Num {
    pub bits: u8,
    pub signed: bool,
}

impl Num {
    /// `Int` and `Int64` are one type, and it is the default.
    pub const PLAIN: Num = Num {
        bits: 64,
        signed: true,
    };

    /// The integer type `ty` is, or `None`. Takes a resolved type, so a validated name has
    /// already become its base. `vyrn_frontend::validate::width` owns the answer.
    pub fn of(ty: &Type) -> Option<Num> {
        vyrn_frontend::validate::width(ty).map(|(bits, signed)| Num { bits, signed })
    }

    /// Whether the carrier is an `i64`. Everything 32 bits and under rides an `i32`, per
    /// `wasm::abi`.
    pub fn wide(self) -> bool {
        self.bits == 64
    }
}

/// Put a value back in range after an operator that could have left it.
///
/// A no-op where the carrier is the width (32 and 64 bits). Called after every wrapping
/// operator, not only where overflow looks possible, because every other site reads the
/// invariant.
fn renorm(b: &mut Frame, n: Num) {
    match (n.bits, n.signed) {
        (8, true) => b.ins(&Instruction::I32Extend8S),
        (16, true) => b.ins(&Instruction::I32Extend16S),
        (8, false) => b
            .ins(&Instruction::I32Const(0xFF))
            .ins(&Instruction::I32And),
        (16, false) => b
            .ins(&Instruction::I32Const(0xFFFF))
            .ins(&Instruction::I32And),
        _ => b,
    };
}

/// Widen an integer to the `i64` the `print`/`toString` runtime takes.
fn widen(b: &mut Frame, n: Num) {
    if !n.wide() {
        b.ins(if n.signed {
            &Instruction::I64ExtendI32S
        } else {
            &Instruction::I64ExtendI32U
        });
    }
}

/// The least and the greatest `t` whose product `t * k` is an `Int64`; `k` is not zero.
fn factor_range(k: i64) -> (i64, i64) {
    let floor = |a: i128, d: i128| a.div_euclid(d) - i128::from(d < 0 && a.rem_euclid(d) != 0);
    let ceil = |a: i128, d: i128| -floor(-a, d);
    let (min, max, k) = (i128::from(i64::MIN), i128::from(i64::MAX), i128::from(k));
    let (lo, hi) = match k > 0 {
        true => (ceil(min, k), floor(max, k)),
        false => (ceil(max, k), floor(min, k)),
    };
    let clamp = |v: i128| v.clamp(min, max) as i64;
    (clamp(lo), clamp(hi))
}

/// The wasm opcode for `op` at width `n`, or `None` for a non-arithmetic operator.
///
/// The carrier picks `i32` or `i64`. Signedness picks only where wasm has two opcodes (divide,
/// remainder, the orderings, the right shift); two's complement makes the rest signedness-blind.
fn int_op(op: BinOp, n: Num) -> Option<Instruction<'static>> {
    let (w, s) = (n.wide(), n.signed);
    Some(match op {
        BinOp::Add if w => Instruction::I64Add,
        BinOp::Add => Instruction::I32Add,
        BinOp::Sub if w => Instruction::I64Sub,
        BinOp::Sub => Instruction::I32Sub,
        BinOp::Mul if w => Instruction::I64Mul,
        BinOp::Mul => Instruction::I32Mul,
        BinOp::Div => match (w, s) {
            (true, true) => Instruction::I64DivS,
            (true, false) => Instruction::I64DivU,
            (false, true) => Instruction::I32DivS,
            (false, false) => Instruction::I32DivU,
        },
        BinOp::Rem => match (w, s) {
            (true, true) => Instruction::I64RemS,
            (true, false) => Instruction::I64RemU,
            (false, true) => Instruction::I32RemS,
            (false, false) => Instruction::I32RemU,
        },
        BinOp::Eq if w => Instruction::I64Eq,
        BinOp::Eq => Instruction::I32Eq,
        BinOp::NotEq if w => Instruction::I64Ne,
        BinOp::NotEq => Instruction::I32Ne,
        BinOp::Lt => match (w, s) {
            (true, true) => Instruction::I64LtS,
            (true, false) => Instruction::I64LtU,
            (false, true) => Instruction::I32LtS,
            (false, false) => Instruction::I32LtU,
        },
        BinOp::LtEq => match (w, s) {
            (true, true) => Instruction::I64LeS,
            (true, false) => Instruction::I64LeU,
            (false, true) => Instruction::I32LeS,
            (false, false) => Instruction::I32LeU,
        },
        BinOp::Gt => match (w, s) {
            (true, true) => Instruction::I64GtS,
            (true, false) => Instruction::I64GtU,
            (false, true) => Instruction::I32GtS,
            (false, false) => Instruction::I32GtU,
        },
        BinOp::GtEq => match (w, s) {
            (true, true) => Instruction::I64GeS,
            (true, false) => Instruction::I64GeU,
            (false, true) => Instruction::I32GeS,
            (false, false) => Instruction::I32GeU,
        },
        BinOp::BitAnd if w => Instruction::I64And,
        BinOp::BitAnd => Instruction::I32And,
        BinOp::BitOr if w => Instruction::I64Or,
        BinOp::BitOr => Instruction::I32Or,
        BinOp::BitXor if w => Instruction::I64Xor,
        BinOp::BitXor => Instruction::I32Xor,
        BinOp::Shl if w => Instruction::I64Shl,
        BinOp::Shl => Instruction::I32Shl,
        // Signed `>>` is arithmetic and unsigned is logical; both keep the representation
        // invariant, since sign bits and masked zeroes survive a right shift.
        BinOp::Shr => match (w, s) {
            (true, true) => Instruction::I64ShrS,
            (true, false) => Instruction::I64ShrU,
            (false, true) => Instruction::I32ShrS,
            (false, false) => Instruction::I32ShrU,
        },
        // `&&`, `||`, `=~` and `..` are not arithmetic; the caller lowers them before this.
        BinOp::And | BinOp::Or | BinOp::Implies | BinOp::Range | BinOp::Match => return None,
    })
}

/// The comparison instruction for an `i32`-shaped operand pair.
fn cmp_i32(op: BinOp) -> Option<Instruction<'static>> {
    op.compare()?;
    int_op(
        op,
        Num {
            bits: 32,
            signed: true,
        },
    )
}

/// A scalar spilled for a `modify` call: its local, the local of an address and the load of its
/// slot from there ([`Fn_::spill`]).
type Spill = (u32, u32, Instruction<'static>);

/// Write each spilled scalar back into its local after the call.
fn reload(b: &mut Frame, spilled: &[Spill]) {
    for (l, at, load) in spilled {
        b.ins(&Instruction::LocalGet(*at));
        b.ins(load);
        b.ins(&Instruction::LocalSet(*l));
    }
}

type Fns = RuntimeCalls<u32>;

/// The wasm types of a row of [`RUNTIME_CALLS`].
fn wasm_types(ws: &[RtWord], w: Width) -> Vec<ValType> {
    (ws.iter())
        .map(|word| match word {
            RtWord::I32 => ValType::I32,
            RtWord::I64 => ValType::I64,
            RtWord::Addr => w.val(),
        })
        .collect()
}

struct VyrnRt {
    index: QuickMap<&'static str, u32>,
    filled: vyrn_frontend::hash::QuickSet<&'static str>,
}

impl VyrnRt {
    fn reserve(m: &mut Module) -> Self {
        let w = m.width();
        let index = (RUNTIME_CALLS.iter())
            .map(|(name, ps, rs)| (*name, m.reserve_func(wasm_types(ps, w), wasm_types(rs, w))))
            .collect();
        VyrnRt {
            index,
            filled: Default::default(),
        }
    }

    fn get(&self, name: &str) -> u32 {
        self.index[name]
    }

    /// The reserved index for `name` when it is one of the table's, after checking
    /// the signature the module declares against the one the emitter calls.
    fn take(
        &mut self,
        name: &str,
        params: &[ValType],
        results: &[ValType],
        w: Width,
        line: usize,
    ) -> Result<Option<u32>, String> {
        let Some(short) = name.strip_prefix(vyrn_frontend::loader::RUNTIME_PREFIX) else {
            return Ok(None);
        };
        let Some((key, ps, rs)) = RUNTIME_CALLS.iter().find(|(k, ..)| *k == short) else {
            return Ok(None);
        };
        let (want_p, want_r) = (wasm_types(ps, w), wasm_types(rs, w));
        if params != want_p || results != want_r {
            return Err(format!(
                "std/runtime.{short} (line {line}) is declared as {params:?} -> {results:?}; \
                 the emitter calls it as {want_p:?} -> {want_r:?}"
            ));
        }
        self.filled.insert(key);
        Ok(Some(self.index[key]))
    }

    fn check(&self) -> Result<(), String> {
        let missing: Vec<&str> = RUNTIME_CALLS
            .iter()
            .map(|(k, ..)| *k)
            .filter(|k| !self.filled.contains(k))
            // The sweep refuses a call of a row the loader left out.
            .filter(|k| !RUNTIME_CALLS_FOR.iter().any(|(row, _)| row == k))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(format!(
            "direct backend: `std/runtime` is not linked (no body for {}); the loader \
             injects it from the std root, so the std tree this program was loaded \
             against is missing it",
            missing.join(", ")
        ))
    }
}

#[derive(Clone, Copy, Default)]
struct Rt {
    /// The runtime functions, which call sites read through `Deref`.
    fns: Fns,
    /// `wasi_snapshot_preview1.proc_exit`, so a lowering outside `runtime` can end the
    /// process: `std/runtime/memory`'s `trap` primitive is a write to descriptor 2 and this call.
    proc_exit: u32,
    /// The host-import table, so [`mem_ins`] can lower a `std/runtime/memory` import to its `call`.
    wasi: Wasi,
    /// The address of the UTF-8 DFA table `utf8Valid` walks, interned by
    /// `runtime`; every caller passes it as the third argument.
    utf8d: u32,
    /// `boolStr`'s last two arguments, so the module holds no wording of its own.
    str_true: u32,
    str_false: u32,
    /// `trapAt`'s table: a row of two interned addresses per `trap::Rule`, laid out by
    /// `runtime`.
    trap_table: u32,
    /// `strFromBytes`'s failure message.
    butf8: u32,
    /// The injected clock and seed keys, `VYRN_FIXED_TIME=` and `VYRN_FIXED_SEED=`. The name
    /// carries its own `=`, so a lookup is one prefix test.
    fixed_time: u32,
    fixed_seed: u32,
    /// The region nesting counter: four reserved bytes, because the depth is dynamic (a callee's
    /// `region` nests inside its caller's). Entering one past [`REGION_MAX`] traps.
    region_sp: u32,
}

impl std::ops::Deref for Rt {
    type Target = Fns;
    fn deref(&self) -> &Fns {
        &self.fns
    }
}

impl Rt {
    /// Interns a string literal in the data segment and returns the address of its block, so a
    /// literal is an ordinary `String`.
    fn intern(&self, m: &mut Module, s: &str) -> u32 {
        m.data(&literal(s), 8) + LIT
    }
}

/// A string literal as the data segment holds it: an allocator class word of 0, which `free`
/// refuses as it refuses an arena block, then an `Array<UInt8>` block with `cap == len`, so an
/// append copies it before it writes a byte.
fn literal(s: &str) -> Vec<u8> {
    let mut bytes = vec![0; (LIT + arr_data_at()) as usize];
    for field in [arr_len(), arr_cap()] {
        let at = (LIT + field) as usize;
        bytes[at..at + 8].copy_from_slice(&(s.len() as u64).to_le_bytes());
    }
    bytes.extend_from_slice(s.as_bytes());
    bytes
}

/// Offset of a literal's block from its data-segment entry: the class word `std/runtime`'s
/// `free` reads at `p - 4`, after four bytes that keep the block 8-aligned.
const LIT: u32 = 8;

/// How many `region` scopes may be open at once; the language owns the number.
use vyrn_frontend::trap::REGION_MAX;

/// The offset of a word of `std/runtime` or `std/allocators` that the emitter reads or writes
/// too, by the field the `intrinsic type` there states.
fn part(path: &str, w: Width) -> u32 {
    let (at, _) = vyrn_frontend::layout::header_part(path, w).expect("a field std states");
    at
}

/// Offset from `heapBase()` of the arena's routing flag, which routes the next `String`
/// allocation to the open region's arena. See [`Fn_::arena_route`].
fn arena_on(w: Width) -> u32 {
    part("Heap.routed", w)
}

/// Offset from `heapBase()` of the distance a moved value's blocks lie from the addresses it
/// names ([`Dup::Moved`]).
fn moved_by(w: Width) -> u32 {
    part("Heap.moved", w)
}

/// Where a module of this backend keeps the word that says its hashes have a secret, and a value
/// for it: `std/runtime`'s `drawSecret` then draws none, so each run counts the same.
pub fn known_secret(w: Width) -> (usize, [u8; 8]) {
    let word = 0x1319_8a2e_0370_7345_u64;
    (
        (STATICS_LIMIT + part("Heap.factor", w)) as usize,
        word.to_le_bytes(),
    )
}

/// What [`mem_ins`] gives for the read of an `Int64` word of the heap's.
fn heap_word(w: Width, path: &str) -> (Vec<Instruction<'static>>, Vec<Instruction<'static>>) {
    let at = w.konst(STATICS_LIMIT + part(path, w));
    (vec![at], vec![Instruction::I64Load(mem_arg(0, 3))])
}

/// Offset from `heapBase()` of whether the program ends (`std/runtime`'s `exited`).
fn exiting(w: Width) -> u32 {
    part("Heap.exiting", w)
}

/// Offset from `heapBase()` of the number a device's host knows this memory by, 0 until it gives
/// one.
fn memory_number(w: Width) -> u32 {
    part("Heap.memory", w)
}

/// Replace a `String` on the stack with its byte length, an `i64`.
fn str_len(b: &mut Frame) {
    b.ins(&Instruction::I64Load(at(arr_len())));
}

/// Replace a `String` on the stack with its byte length, an `i32` offset into a wasm32 memory.
fn str_len32(b: &mut Frame) {
    str_len(b);
    b.addr_of_i64();
}

/// Replace a `String` on the stack with the address of its first byte.
fn str_bytes(b: &mut Frame) {
    b.addr(arr_data_at());
    b.addr_add();
}

fn byte() -> MemArg {
    mem_arg(0, 0)
}

/// Push `1` when the sum at address local `a` carries variant `tag`, else `0`. Every sum's tag
/// is an `i64`, built-in and declared alike.
fn tag_eq(b: &mut Frame, a: u32, tag: i64) {
    b.ins(&Instruction::LocalGet(a));
    b.ins(&Instruction::I64Load(at(0)));
    b.ins(&Instruction::I64Const(tag));
    b.ins(&Instruction::I64Eq);
}

fn word() -> MemArg {
    word_at(0)
}

fn runtime(m: &mut Module, wasi: &Wasi, v: &VyrnRt) -> Rt {
    let proc_exit = wasi.at("proc_exit");
    // Every field is an index `VyrnRt` reserved or an interned address. No wasm function is
    // emitted here, so nothing needs numbering.
    let mut rt = Rt {
        fns: Fns::by_name(|n| v.get(n)),
        ..Rt::default()
    };
    rt.proc_exit = proc_exit;
    rt.wasi = *wasi;
    rt.fixed_time = rt.intern(m, "VYRN_FIXED_TIME=");
    rt.fixed_seed = rt.intern(m, "VYRN_FIXED_SEED=");
    let w = m.width();
    rt.str_true = rt.intern(m, "true");
    rt.str_false = rt.intern(m, "false");
    // The trap table: for each `trap::Rule` row, the interned text before the value and after
    // it (zero where the row has no value). Trap sites push a row number; `trapAt` reads it.
    let mut table =
        Vec::with_capacity(vyrn_frontend::trap::Rule::ALL.len() * 2 * w.bytes() as usize);
    for r in vyrn_frontend::trap::Rule::ALL {
        let (pre, post) = r.parts();
        let pre = rt.intern(m, &pre);
        let post = post.map_or(0, |p| rt.intern(m, &p));
        table.extend(w.word(pre));
        table.extend(w.word(post));
    }
    rt.trap_table = m.data(&table, w.bytes());
    // The region nesting word, which a host restores after a trap
    // ([`Module::export_entry_state`]). The region limit and its wording match the other
    // engines; the region counter stays inline (see [`Fn_::region_enter`]).
    rt.region_sp = m.reserve(w.bytes(), w.bytes());

    // Hoehrmann's UTF-8 DFA, `crate::utf8d_table`. `std/runtime`'s `utf8Valid` takes its address as the third
    // argument.
    let utf8d = m.data(&crate::utf8d_table(), 1);
    rt.utf8d = utf8d;
    // `strFromBytes`'s failure wording, from `io_message`. Every call passes it, so the
    // module never spells it.
    rt.butf8 = rt.intern(m, crate::io_message("butf8"));

    rt
}

/// The type of `.length` or `.byteLength` on `base`, or `None`. `base` is already resolved.
///
/// Neither name is a field, so every site that reads one asks this list.
fn length_ty(field: &str, base: &Type) -> Option<Type> {
    (field == prelude::BYTE_LENGTH && base.is_string()
        || matches!(
            (field, base),
            (
                "length",
                Type::App(Head::Intrinsic(Intrinsic::Array), _)
                    | Type::App(
                        Head::Intrinsic(Intrinsic::ArrayN | Intrinsic::BoundedArray),
                        _
                    )
                    | Type::App(Head::Intrinsic(Intrinsic::Map), _)
            )
        ))
    .then_some(Type::Int)
}

/// The instruction of a [`Spec::Bits`] row, or `None` for a pair of types it has none for.
///
/// A float and the unsigned integer of its width are the same bits on this backend's value
/// stack, so a reinterpretation is free where a conversion rounds.
fn bits_ins(from: &Type, to: &Type) -> Option<Instruction<'static>> {
    let bits = |ty| vyrn_frontend::validate::width(ty).map(|(bits, _)| bits);
    match (from, to) {
        (Type::Float32, to) if bits(to) == Some(32) => Some(Instruction::I32ReinterpretF32),
        (from, Type::Float32) if bits(from) == Some(32) => Some(Instruction::F32ReinterpretI32),
        (Type::Float, to) if bits(to) == Some(64) => Some(Instruction::I64ReinterpretF64),
        (from, Type::Float) if bits(from) == Some(64) => Some(Instruction::F64ReinterpretI64),
        _ => None,
    }
}

/// A [`Spec::Unary`] row's instructions at the operand's type, or `None` at a type the row
/// does not admit. An integer of 8 or 16 bits is a 32-bit one here, whose bits above its
/// size are its sign's: `clz` and `popcount` clear them, and a bit set at the size ends `ctz`.
fn unary_ins(name: &str, ty: &Type) -> Option<Vec<Instruction<'static>>> {
    use Instruction::*;
    let bits = vyrn_frontend::validate::width(ty).map(|(bits, _)| i32::from(bits));
    Some(match (name, bits) {
        ("@clz", Some(64)) => vec![I64Clz],
        ("@ctz", Some(64)) => vec![I64Ctz],
        ("@popcount", Some(64)) => vec![I64Popcnt],
        ("@clz", Some(32)) => vec![I32Clz],
        ("@ctz", Some(32)) => vec![I32Ctz],
        ("@popcount", Some(32)) => vec![I32Popcnt],
        ("@clz", Some(n)) => vec![
            I32Const((1 << n) - 1),
            I32And,
            I32Clz,
            I32Const(32 - n),
            I32Sub,
        ],
        ("@ctz", Some(n)) => vec![I32Const(1 << n), I32Or, I32Ctz],
        ("@popcount", Some(n)) => vec![I32Const((1 << n) - 1), I32And, I32Popcnt],
        ("@sqrt", _) if *ty == Type::Float => vec![F64Sqrt],
        ("@sqrt", _) if *ty == Type::Float32 => vec![F32Sqrt],
        _ => return None,
    })
}

/// The arguments, where every one is a value.
fn arg_vals(
    args: &[(Arg, vyrn_frontend::ast::Capability)],
) -> Option<Vec<(Val, vyrn_frontend::ast::Capability)>> {
    args.iter()
        .map(|(a, c)| Some((a.val()?.clone(), *c)))
        .collect()
}

/// Argument `i` of a call row as a lane index below `lanes`; the checker proved it constant
/// and in range.
fn core_lane(args: &[(Val, vyrn_frontend::ast::Capability)], i: usize, lanes: i64) -> Option<u8> {
    match args.get(i) {
        Some((Val::Lit(Lit::Int(k)), _)) if (0..lanes).contains(k) => Some(*k as u8),
        _ => None,
    }
}

/// The specification row of the builtin a call row names, or `None` where the row names a
/// function this program declares or a callee with no row.
fn core_builtin(cx: &Cx, callee: &str, kind: Callee) -> Option<&'static Spec> {
    matches!(kind, Callee::Builtin | Callee::Reserved)
        .then(|| vyrn_lower::core::builtin_row(callee, cx.gen.is_some()))
        .flatten()
}

/// Where the core's names live while one body is walked, and what the wasm operand stack holds.
///
/// The core names every value, but wasm has an operand stack: `held` is the one name the stack
/// carries, bound by the statement just walked and read by this one. Any other name gets a
/// place of its own.
#[derive(Default)]
struct Walked {
    /// The wasm place of each of the core's names, by [`Name`].
    at: Vec<Option<(Place, Type)>>,
    /// How many times each name is READ over the whole body.
    reads: Vec<u32>,
    /// [`vyrn_frontend::core::Body::occurrences`], for the slot's extent.
    occurs: Vec<u32>,
    extents: Extents,
    /// The frame slot each name took, until [`Fn_::core_give_back`] hands it back.
    slot: slots::Slots,
    /// The name the operand stack is holding, if any.
    held: Option<Name>,
    /// The scalar joins whose stores leave the value on the operand stack
    /// ([`Fn_::core_stacked`]).
    stacked: Vec<Name>,
    /// The temporary built in the caller's storage, which the `return` after
    /// it hands back without a copy ([`Fn_::core_lands`]).
    landed: Option<Name>,
    /// The header of each borrow a loop walks, taken apart where the borrow
    /// is bound ([`NameInfo::walked`](NameInfo::walked)).
    walks: Vec<Option<Walk>>,
    /// The storage a name's value is built in when it was taken before the
    /// name's own row: a parent's, at the first of its parts whose own row
    /// writes it, and a part's, at its offset in the parent's
    /// ([`Fn_::core_part_at`]).
    built: Vec<Option<Dest>>,
    /// A heap array's element buffer, taken at the first of its parts whose
    /// own row writes it.
    bufs: Vec<Option<u32>>,
    /// The headers the loops open around the row walk, and the borrow each
    /// is walked through ([`vyrn_frontend::core::Walk::While`]): a store into
    /// an element of one reads the borrow's parts.
    over: Vec<(vyrn_frontend::core::Place, Name)>,
    /// The array each open loop picked before its first turn, by the test and the two
    /// arrays ([`Fn_::core_pick_once`]).
    picks: Vec<(Name, [vyrn_frontend::core::Place; 2], Walk)>,
    /// The place a stream's pull wrote its element to, by the pull's name,
    /// until the read at that name binds it ([`Spec::Pulls`]).
    pulled: Vec<Option<(Place, Type)>>,
    /// The check rows walked so far, in row order, and whether a construct ran each
    /// ([`core_check`]).
    checks: Vec<(Check, bool)>,
    /// How many of the first of them have all run.
    ran: usize,
    /// Whether each name lives in wasm locals ([`Fn_::core_flats`]).
    flat: Vec<bool>,
    /// The name built in the caller's storage ([`Fn_::core_home`]).
    home: Option<Name>,
    /// The field the next `push` takes its array from and a store puts it back in
    /// ([`Fn_::core_puts_back`]).
    back: Option<vyrn_frontend::core::Place>,
    /// Whether a push wrote its field, for the store after it.
    pushed: bool,
    /// Whether the append being written grows its receiver ([`Fn_::core_appends`]).
    append: bool,
}

mod slots {
    use vyrn_frontend::core::Name;

    /// Each name's frame slot, as the mark before it and its end, and the same slots in mark
    /// order, so [`super::core_row_done`] reads the slots a row took and no other name's. Only
    /// these methods write either table, so they agree.
    #[derive(Default)]
    pub(super) struct Slots {
        of: Vec<Option<(u32, u32)>>,
        by_mark: std::collections::BTreeSet<(u32, u32, Name)>,
    }

    impl Slots {
        /// No slot for each of `names` names.
        pub(super) fn new(names: usize) -> Slots {
            Slots {
                of: vec![None; names],
                by_mark: Default::default(),
            }
        }

        /// The slot `n` holds.
        pub(super) fn get(&self, n: Name) -> Option<(u32, u32)> {
            self.of[n.index()]
        }

        /// Gives `n` the slot `s`, or none, dropping the one it held.
        pub(super) fn set(&mut self, n: Name, s: Option<(u32, u32)>) {
            if let Some((from, to)) = std::mem::replace(&mut self.of[n.index()], s) {
                self.by_mark.remove(&(from, to, n));
            }
            if let Some((from, to)) = s {
                self.by_mark.insert((from, to, n));
            }
        }

        /// Takes the slot `n` holds.
        pub(super) fn take(&mut self, n: Name) -> Option<(u32, u32)> {
            let s = self.of[n.index()].take();
            if let Some((from, to)) = s {
                self.by_mark.remove(&(from, to, n));
            }
            s
        }

        /// The greatest end of a slot that starts at `mark` or past it, and `mark` where none
        /// does.
        pub(super) fn top_from(&self, mark: u32) -> u32 {
            (self.by_mark.range((mark, 0, Name(0))..)).fold(mark, |top, &(_, end, _)| top.max(end))
        }
    }
}

impl<'a, 'p> Fn_<'a, 'p> {
    /// Emit the rows held back for the read an exit hands back, in the order
    /// the core stated them.
    fn core_releases(&mut self, m: &mut Log, b: &mut Frame) -> Result<(), String> {
        for (name, holes) in std::mem::take(&mut self.core_rows) {
            self.core_drop(m, b, name, &Some(holes), 0)?;
        }
        Ok(())
    }

    /// Emit a release the core states as a statement (a `drop`, a temporary its reading site
    /// frees, a payload binder at its arm's end, an edge's release) at the name's place,
    /// around the row's holes.
    #[allow(clippy::too_many_arguments)]
    fn core_drop(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        n: Name,
        holes: &Option<Vec<String>>,
        line: usize,
    ) -> Result<(), String> {
        let body = self.body();
        let Some((place, ty)) = self.core_place(n) else {
            return internal("a release of a name with no place", line);
        };
        // Nothing in a region may name its allocator, so its release there leaves the region:
        // the region ends first, and the edge's own close finds it ended.
        let left = (self.regions.iter()).position(|r| matches!(r, Region::Placed(_, a) if *a == n));
        if let Some(at) = left {
            for &region in self.regions[at..].iter().rev() {
                if let Region::Placed(..) = region {
                    self.region_exit(b, region)?;
                }
            }
        }
        let info = &body.names[n.index()];
        let rel = match info.binding {
            Some(key) => self.rel_owed(key, &ty, line)?,
            None => self.rel_for(&ty, line)?,
        };
        let Some(rel) = rel else {
            return Ok(());
        };
        let rel = around(rel, body.drop_holes(n, holes));
        self.emit_rel(m, b, place, &rel, line)
    }

    /// Read a tag and choose an arm, off the row.
    ///
    /// The arms are a chain of `if`s in one `block`, tested by [`Fn_::tag_is`]. There is no
    /// join: the switch carries no value, and each arm stores its own into the name the reader
    /// bound. A layout the arm reads out of the scrutinee binds as its address inside the
    /// scrutinee; any other payload moves into a slot.
    #[allow(clippy::too_many_arguments)]
    fn core_switch(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        on: &Val,
        arms: &'a [Arm],
        owns: bool,
        line: usize,
        first: u32,
    ) -> Result<(), String> {
        let body = self.body();
        let Val::Name(n) = on else {
            return internal("a switch on a value the row does not name", line);
        };
        let Some((place, sty)) = self.core_place(*n) else {
            return internal("a switch on a name with no place", line);
        };
        let Some(sum) = self.sum_of(&sty) else {
            return internal("a switch on a value that is no sum", line);
        };
        let Repr::Agg(sl) = self.cx.repr(&sty, line)? else {
            return internal("a switch on a non-aggregate", line);
        };
        // The scrutinee's address, in the scratch local the arm takes for it. A value in
        // locals has none: the tag is its first word and a payload its slot's word.
        let words = match place {
            Place::Words(first) => Some(first),
            Place::Local(l) => {
                b.ins(&Instruction::LocalGet(l));
                None
            }
            _ => {
                place.addr(b, 0);
                None
            }
        };
        let addr = self.scratch(b, self.cx.width.val(), 3);
        if words.is_none() {
            b.ins(&Instruction::LocalSet(addr));
        }
        // The arm frees the boxes the binders come out of when the construct owns the value
        // ([`Fn_::frees_boxes`]); no row releases it whole afterwards.
        let free_box = owns;
        // A named `Bool` is the arm's own probe: the local that holds it.
        let mut probes = Vec::new();
        for a in arms {
            probes.push(match a.test {
                Test::Tag(t) => (Some(t as usize), None),
                Test::Else => (None, None),
                Test::Holds(h) => match self.core_place(h) {
                    Some((Place::Local(l), _)) => (Some(0), Some(l)),
                    _ => return internal("a switch on a predicate with no local", line),
                },
            });
        }
        let tags: Vec<Option<usize>> = probes.iter().map(|p| p.0).collect();
        // Each arm's points, from `first` in source order: a resume takes the arm that holds its
        // point, and its binders, restored with the frame, are not bound again.
        let pts: Vec<u32> = arms.iter().map(|a| list_points(&a.body)).collect();
        let starts: Vec<u32> = (pts.iter())
            .scan(first, |acc, p| {
                let at = *acc;
                *acc += p;
                Some(at)
            })
            .collect();
        let resume = self.resume.filter(|_| pts.iter().any(|p| *p > 0));
        // The switch carries no value, so the join is empty.
        let mut chain = self.chain_open(b, &tags, BlockType::Empty);
        for (slot, ix) in Self::chain_order(&chain, arms.len())
            .into_iter()
            .enumerate()
        {
            let arm = &arms[ix];
            let test = |b: &mut Frame| match (probes[ix], words) {
                ((_, Some(l)), _) => {
                    b.ins(&Instruction::LocalGet(l));
                }
                ((Some(tag), None), Some(first)) => {
                    b.ins(&Instruction::LocalGet(first));
                    b.ins(&Instruction::I64Const(tag as i64));
                    b.ins(&Instruction::I64Eq);
                }
                ((None, None), Some(_)) => {
                    b.ins(&Instruction::I32Const(1));
                }
                ((tag, None), None) => Self::tag_is(b, addr, tag.map(|t| t as u64)),
            };
            self.chain_enter(b, &mut chain, slot, |b| match resume {
                Some(r) => {
                    b.ins(&Instruction::LocalGet(r.at));
                    b.ins(&Instruction::If(BlockType::Result(ValType::I32)));
                    resuming_into(b, r.at, starts[ix] + 1, pts[ix]);
                    b.ins(&Instruction::Else);
                    test(b);
                    b.ins(&Instruction::End);
                }
                None => test(b),
            });
            if let Some(r) = resume {
                b.ins(&Instruction::LocalGet(r.at));
                b.ins(&Instruction::I32Eqz);
                b.ins(&Instruction::If(BlockType::Empty));
                self.depth += 1;
            }
            // A payload's slot depends on the widths before it, so the
            // binder needs the variant's whole payload list. The row binds in payload order.
            let ptys: Vec<Type> = match tags[ix] {
                Some(t) => sum[t].payload.clone(),
                None => Vec::new(),
            };
            let from = b.mark();
            let scope = self.scope.len();
            for (i, bn) in arm.binds.iter().enumerate() {
                let ty = body.names[bn.index()].ty.clone();
                // A `Unit` payload's word holds nothing to bind.
                if self.core_unit(&ty) {
                    continue;
                }
                let layout = matches!(self.cx.repr(&ty, line)?, Repr::Agg(_));
                let read = arm
                    .reads(on)
                    .iter()
                    .any(|r| matches!(r, St::Let(x, _) if x == bn));
                let at = match self.word2(&ty)? {
                    k @ (Word::Direct | Word::Ext(_) | Word::Float(_)) if words.is_some() => {
                        let w = words.unwrap_or(0) + self.cx.payload_slot(&ptys, i) as u32;
                        b.ins(&Instruction::LocalGet(w));
                        word_into(b, &k);
                        let l = b.local(
                            self.cx
                                .repr(&ty, line)?
                                .val(self.cx.width)
                                .unwrap_or(ValType::I64),
                        );
                        b.ins(&Instruction::LocalSet(l));
                        Place::Local(l)
                    }
                    _ if words.is_some() => {
                        return internal("a payload in locals that is no word", line)
                    }
                    // A layout the row reads out of the scrutinee is read
                    // where it lies ([`Arm::reads`]).
                    k @ (Word::Inline2 | Word::Boxed) if layout && read => {
                        let off = sl.fields[self.cx.payload_slot(&ptys, i)];
                        payload_at(b, addr, off, matches!(k, Word::Inline2));
                        let Place::Local(l) =
                            self.place_for(b, &Repr::Scalar(self.cx.width.val()), line)?
                        else {
                            return internal("an address with no local", line);
                        };
                        b.ins(&Instruction::LocalSet(l));
                        Place::Local(l)
                    }
                    _ => self.bind_payload(b, addr, &sl, &ptys, i, &ty, line, free_box)?,
                };
                self.core_bind(b, *bn, at, ty);
            }
            if resume.is_some() {
                b.ins(&Instruction::End);
                self.depth -= 1;
            }
            let to = b.mark();
            if let (true, Val::Name(n)) = (owns, on) {
                // The binders hold what the value held.
                self.note_gone(b, *n);
            }
            self.core_stmts(m, b, &arm.body[arm.reads(on).len()..], starts[ix])?;
            // A binder's scope is its arm, so its name and its slots go back
            // at the arm's end.
            self.leave(b, scope);
            if from < to {
                b.give_back(from, to);
            }
            self.chain_leave(b, &chain, slot);
        }
        self.chain_close(b, &chain);
        Ok(())
    }

    /// The frame's core body.
    ///
    /// Every caller runs under [`lower_body`]'s or [`lower_globals_init`]'s screen, which refuses
    /// a frame whose core is `None`.
    fn body(&self) -> &'a vyrn_frontend::core::Body {
        self.core.expect("a walk runs only in a frame with a core")
    }

    /// Reset the walk state for `core`, one entry per name; [`Fn_::core_body`] walks it.
    fn core_enter(&mut self, core: &vyrn_frontend::core::Body) {
        self.facts = Default::default();
        self.lists = Default::default();
        self.handed = Default::default();
        let occurs = core.occurrences();
        self.core_w = Walked {
            at: vec![None; core.names.len()],
            reads: core.reads(),
            extents: Extents::of(&core.stmts, &occurs),
            occurs,
            slot: slots::Slots::new(core.names.len()),
            held: None,
            stacked: Vec::new(),
            landed: None,
            walks: vec![None; core.names.len()],
            built: vec![None; core.names.len()],
            bufs: vec![None; core.names.len()],
            over: Vec::new(),
            picks: Vec::new(),
            pulled: vec![None; core.names.len()],
            checks: Vec::new(),
            ran: 0,
            flat: Vec::new(),
            home: None,
            back: None,
            pushed: false,
            append: false,
        };
        self.core_w.flat = self.core_flats();
        self.core_w.home = self.core_home();
    }

    /// The binding that every `return` hands back, at the result's type: it lives in the
    /// caller's storage from its `let` on, and no return copies it. The storage is apart from
    /// every argument's, as a literal built there needs too. A body that runs a block in memory
    /// of its own copies out of it, and so keeps its slot, and so does one that resumes.
    fn core_home(&self) -> Option<Name> {
        let body = self.body();
        if self.dest.is_none() || self.ret.out().is_none() || self.resume.is_some() {
            return None;
        }
        let mut back = None;
        let mut made = Vec::new();
        for (s, depth) in body.stmts.iter().flat_map(St::rows) {
            if s.awaits().is_some() {
                return None;
            }
            match s {
                St::Return { value, .. } => match value {
                    Some(Val::Name(n)) if back.is_none_or(|b| b == *n) => back = Some(*n),
                    _ => return None,
                },
                St::Block { memory, .. } if *memory != Memory::Around => return None,
                St::Let(n, _) if depth == 0 && back.is_none() => {
                    let info = &body.names[n.index()];
                    let whole = info.binding.is_some() && !info.borrow;
                    if whole && self.core_as_is(&info.ty, &self.ret_ty) {
                        made.push(*n);
                    }
                }
                _ => {}
            }
        }
        back.filter(|n| made.contains(n) && !self.core_flat(n))
    }

    /// Emit one function body from the core's statements; call [`Fn_::core_enter`] first. The
    /// emitter reads [`vyrn_frontend::core::Body`] and decides nothing.
    ///
    /// Runs only where [`Fn_::core_walkable`] says the rows carry the whole body;
    /// [`lower_body`] refuses any other.
    fn core_body(&mut self, m: &mut Log, b: &mut Frame) -> Result<(), String> {
        self.core_stmts(m, b, &self.body().stmts, 0)?;
        match self.core_w.checks.iter().find(|(_, ran)| !ran) {
            Some((c, _)) => internal("a check row no construct ran", c.site.line),
            None => Ok(()),
        }
    }

    /// Lift each lambda literal a call row in `rows` targets, at its slot's type, so the screen
    /// finds its signature ([`Cx::lambda_sig`]). [`lower_body`] calls it once, before either
    /// screen.
    fn core_lift_targets(&mut self, m: &mut Log, rows: &[St]) {
        /// `t` after each function it holds, whose signature its own lifting reads.
        fn held<'t>(t: &'t Target, out: &mut Vec<LambdaTarget<'t>>) {
            if let Target::Lambda(key, caps, slot, fns) = t {
                fns.iter().for_each(|(_, t)| held(t, out));
                out.push((key, caps, slot, fns));
            }
        }
        type LambdaTarget<'t> = (
            &'t String,
            &'t Vec<(String, Type)>,
            &'t Type,
            &'t Vec<(String, Target)>,
        );
        let mut lambdas = Vec::new();
        for (x, _) in rows.iter().flat_map(St::rows) {
            let (St::Let(_, rhs) | St::Do { rhs, .. }) = x else {
                continue;
            };
            if let Rhs::Call {
                targets,
                kind: Callee::Fn(_) | Callee::Bound,
                ..
            } = rhs
            {
                targets.iter().for_each(|t| held(t, &mut lambdas));
            }
        }
        for (key, caps, slot, fns) in lambdas {
            let Type::Fn(ptys, ret) = slot else { continue };
            if self.cx.lambda_sig(key, fns).is_some() || vyrn_frontend::types::mentions_param(slot)
            {
                continue;
            }
            // A side of a theorem placed here brings its lambdas with it.
            let placed = || vyrn_lower::core::lambda_at(key).map(|(line, _)| line);
            let Some(line) = self.literal(key).or_else(placed) else {
                continue;
            };
            let _ = self.lift_lambda(m, key, line, ptys, ret, Some(caps), fns);
        }
    }

    /// Where the row that wrote part `v` built it, taken once ([`Fn_::core_part_at`]).
    fn part_built(&mut self, v: &Val) -> Option<Dest> {
        match v {
            Val::Name(n) => self.core_w.built[n.index()].take(),
            Val::Lit(_) => None,
        }
    }

    /// Where one of the core's names lives: the place this walk bound it at, or
    /// the scope's.
    fn core_place(&self, n: Name) -> Option<(Place, Type)> {
        let body = self.body();
        if let Some(p) = self.core_w.at[n.index()].clone() {
            return Some(p);
        }
        let info = &body.names[n.index()];
        // `@` starts only a naming-pass temporary, which this walk binds or nobody does.
        if info.source.starts_with('@') {
            return None;
        }
        self.lookup(&info.source, info.line).ok()
    }

    /// Tells a debugger that the source name `n` is at `place` from here on.
    fn note(&mut self, b: &mut Frame, n: Name, place: Place, ty: &Type) {
        let info = &self.body().names[n.index()];
        // A projection inlined at its access site renames its bindings to `@b<tag>.<name>`.
        if !self.cx.debug || info.source.starts_with('@') {
            return;
        }
        let at = place.debug(b.base());
        if let Some(var) = b.var(&info.source, &self.cx.sub(ty), at) {
            self.notes.push(Noted {
                name: n,
                scope: self.scope.len(),
                var,
                gone: false,
            });
        }
    }

    /// Tells a debugger what row `s` did to the names it moves out, releases or
    /// stores again. Only a name that owns heap is unreadable after a move.
    fn note_row(&mut self, b: &mut Frame, s: &St) {
        if self.notes.is_empty() {
            return;
        }
        // The value of an owned name moves, though the row only reads it.
        if let St::Let(_, Rhs::Val(Val::Name(n))) = s {
            self.note_gone(b, *n);
        }
        s.operands(&mut |v, how| {
            if let (Val::Name(n), Use::Hand | Use::Release) = (v, how) {
                self.note_gone(b, *n);
            }
        });
        let notes = &mut self.notes;
        if let St::Store {
            place: vyrn_frontend::core::Place::Name(n),
            ..
        } = s
        {
            Self::note_back(b, notes.iter_mut().filter(|k| k.name == *n));
        }
    }

    /// Tells a debugger that `n` was moved out or released, where it owns heap.
    fn note_gone(&mut self, b: &mut Frame, n: Name) {
        if !self.body().names[n.index()].heap {
            return;
        }
        for k in (self.notes.iter_mut()).filter(|k| k.name == n && !k.gone) {
            b.var_gone(k.var, self.row);
            k.gone = true;
        }
    }

    /// Tells a debugger that the names of `notes` that are gone hold a value again.
    fn note_back<'n>(b: &mut Frame, notes: impl Iterator<Item = &'n mut Noted>) {
        for k in notes.filter(|k| k.gone) {
            if let Some(var) = b.var_back(k.var) {
                (k.var, k.gone) = (var, false);
            }
        }
    }

    /// The notes whose names hold a value, before rows that leave this path of the body.
    fn held_notes(&self) -> Vec<usize> {
        let held = self.notes.iter().enumerate().filter(|(_, k)| !k.gone);
        held.map(|(i, _)| i).collect()
    }

    /// Tells a debugger that `held` ([`Fn_::held_notes`]) hold their values on the path
    /// that did not leave.
    fn hold_again(&mut self, b: &mut Frame, held: &[usize]) {
        let notes = self.notes.iter_mut().enumerate();
        Self::note_back(b, notes.filter(|(i, _)| held.contains(i)).map(|(_, k)| k));
    }

    /// Leaves the names bound since `scope`, the length [`Fn_::scope`] had.
    fn leave(&mut self, b: &mut Frame, scope: usize) {
        self.scope.truncate(scope);
        while self.notes.last().is_some_and(|k| k.scope >= scope) {
            let k = self.notes.pop().expect("just seen");
            b.var_gone(k.var, usize::MAX);
        }
    }

    /// Marks where row `s` begins ([`Frame::line`]). A row this pass made up has no line and
    /// stays with the row before it.
    fn core_line(&self, b: &mut Frame, s: &St) {
        if !self.cx.named {
            return;
        }
        let line = match s {
            St::Let(n, _) => self.body().names[n.index()].line,
            St::Store { line, .. }
            | St::Do { line, .. }
            | St::Drop(_, _, line, _)
            | St::Break { line, .. }
            | St::Continue { line, .. }
            | St::Return { line, .. } => *line,
            _ => 0,
        };
        if line > 0 {
            b.line(line);
        }
    }

    /// Under the profile instrument, makes row `s`'s site the current one before the row runs,
    /// so a block the row makes, or a callee outside the root file makes for it, counts at the
    /// row's line. A row that costs nothing leaves the last site as it was.
    fn core_site(&self, m: &mut Log, b: &mut Frame, s: &St) {
        let (true, body) = (self.cx.profile, self.body()) else {
            return;
        };
        let Some((line, kind)) = vyrn_lower::insight::row(s, body, &self.cx.world, &self.cx.erased)
        else {
            return;
        };
        if body.file.is_some() {
            return;
        }
        let Some(verb) = kind.verb().filter(|v| v.blocks()) else {
            return;
        };
        let at = b.here();
        b.hole(
            m.site((self.owner.clone(), line, verb.word().to_string()), false)
                .0,
        );
        b.ins(&Instruction::GlobalSet(SITE));
        b.instrument_since(at);
    }

    /// [`Fn_::core_rows`] of the list `ss`. Where the list leaves, what it moved out or
    /// released is still held on the paths that did not take it.
    fn core_stmts(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        ss: &'a [St],
        base: u32,
    ) -> Result<(), String> {
        let leaves = matches!(
            ss.last(),
            Some(St::Return { .. } | St::Break { .. } | St::Continue { .. } | St::Trap)
        );
        let held = match leaves {
            true => self.held_notes(),
            false => Vec::new(),
        };
        self.core_rows(m, b, ss, base)?;
        // Each row told of the one before it.
        if let Some(s) = ss.last() {
            self.note_row(b, s);
        }
        self.hold_again(b, &held);
        Ok(())
    }

    fn core_rows(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        ss: &'a [St],
        base: u32,
    ) -> Result<(), String> {
        let body = self.body();
        let mut due = Vec::new();
        let (mut last, mut mark): (Option<usize>, u32) = (None, b.mark());
        // In a waiting body, row `i` holds the points after `firsts[i]`; a list that holds one
        // lands a resume before the row that holds it ([`Fn_::resume_dispatch`]).
        // Any other body allocates neither table.
        let (pts, firsts): (Vec<u32>, Vec<u32>) = match self.resume {
            Some(_) => {
                let pts: Vec<u32> = ss.iter().map(points).collect();
                let firsts = (pts.iter())
                    .scan(base, |acc, p| {
                        let at = *acc;
                        *acc += p;
                        Some(at)
                    })
                    .collect();
                (pts, firsts)
            }
            None => (Vec::new(), Vec::new()),
        };
        let pt = |i: usize| pts.get(i).copied().unwrap_or(0);
        let landings = self.resume_dispatch(b, &pts, base);
        // The first row no earlier row emitted: an `if` emits the rows it threads into.
        let mut next = 0;
        for (i, s) in ss.iter().enumerate() {
            if i < next {
                continue;
            }
            if let St::Check(c) = s {
                match &c.guard {
                    Guard::Clause {
                        atoms, or, says, ..
                    } => self.clause_check(m, b, c, atoms, or, says)?,
                    _ => self.core_w.checks.push((c.clone(), false)),
                }
                continue;
            }
            if let Some(j) = last {
                self.note_row(b, &ss[j]);
                core_row_done(b, &self.core_w, &ss[j], mark);
                self.core_give_back(b, &mut due, ss, j);
            }
            if landings.contains(&i) {
                b.ins(&Instruction::End);
                self.depth -= 1;
            }
            let first = firsts.get(i).copied().unwrap_or(0);
            self.awaiting = s.awaits().map(|c| (first + 1, c));
            (last, mark) = (Some(i), b.mark());
            self.row = b.here();
            self.core_line(b, s);
            self.core_site(m, b, s);
            if let St::Store {
                place: vyrn_frontend::core::Place::Name(n),
                line,
                ..
            } = s
            {
                if self.core_w.at[n.index()].is_none() && self.core_joins(*n) {
                    self.core_join_slot(b, *n, *line)?;
                }
            }
            self.core_w.append = self.core_appends(ss, i);
            // An append that grew the place's own buffer left nothing to release.
            let grown = matches!(s, St::Store { .. }) && self.core_appended(ss, i);
            match s {
                // A receiver rebuilt in place: the result is the receiver's
                // own storage, so the name takes the receiver's place.
                St::Let(
                    n,
                    rhs @ Rhs::Call {
                        callee, kind, args, ..
                    },
                ) if self.core_rebuild(rhs) => {
                    let line = body.names[n.index()].line;
                    self.core_w.back = self.core_back_field(ss, i);
                    let Some((Arg::Val(Val::Name(x)), _)) = args.first() else {
                        return internal("a rebuild of no named receiver", line);
                    };
                    {
                        let ty =
                            self.core_call(m, b, callee, *kind, &[], &[], args, None, None, line)?;
                        let back = self.core_rebuilt(ss, i + 1 + drops_ahead(ss[i + 1..].iter()));
                        // A later store writes the receiver's name again, so the result
                        // takes storage of its own.
                        if back.is_none() && self.core_restored(*x) {
                            let r = self.cx.repr(&ty, line)?;
                            let place = match &r {
                                Repr::Agg(l) => {
                                    let off = self.core_slot(b, *n, &r, line)?;
                                    let from = b.addr_local();
                                    b.ins(&Instruction::LocalSet(from));
                                    b.slot(off);
                                    b.ins(&Instruction::LocalGet(from));
                                    agg_landed(b, &l, false);
                                    Place::Slot(off)
                                }
                                _ => {
                                    let place = self.place_for(b, &r, line)?;
                                    self.put_place(b, place, &ty, line)?;
                                    place
                                }
                            };
                            self.core_bind(b, *n, place, body.names[n.index()].ty.clone());
                            continue;
                        }
                        let Some((place, _)) = self.core_place(*x) else {
                            return internal("a rebuild of a name with no place", line);
                        };
                        // An `Array`'s rebuild leaves the block that holds it: the
                        // write-back of the in-out receiver.
                        if self.cx.resolved(&ty).array_of().is_some() {
                            self.put_place(b, place, &ty, line)?;
                        } else {
                            b.ins(&Instruction::Drop);
                        }
                        // With no store to put it back, the result holds the receiver's
                        // slot for its own extent.
                        if back.is_none() {
                            self.core_hand_slot(ss, *x, *n);
                        }
                        self.core_bind(b, *n, place, body.names[n.index()].ty.clone());
                    }
                }
                // The head of a `for` over a stream: the element goes into a
                // place of its own, which the read at this row's name binds,
                // and the name is whether one came.
                St::Let(
                    n,
                    Rhs::Call {
                        callee, kind, args, ..
                    },
                ) if matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Pulls)) => {
                    let line = body.names[n.index()].line;
                    let [(Arg::Val(Val::Name(s)), _)] = args.as_slice() else {
                        return internal("a pull of no named stream", line);
                    };
                    let Some(elem) = self.core_stream_elem(*s) else {
                        return internal("a pull of no stream", line);
                    };
                    let src = self.core_addr_local(b, *s, line)?;
                    let r = self.cx.repr(&elem, line)?;
                    let from = b.mark();
                    let place = self.place_for(b, &r, line)?;
                    if let Place::Slot(_) = place {
                        self.core_w.slot.set(*n, Some((from, b.mark())));
                    }
                    let has = self.stream_next(m, b, src, place, &elem, line)?;
                    self.core_w.pulled[n.index()] = Some((place, elem));
                    self.core_bind(b, *n, Place::Local(has), Type::Bool);
                }
                St::Let(n, Rhs::Read(vyrn_frontend::core::Place::Elem(s, c)))
                    if self.core_pulls(s) =>
                {
                    let line = body.names[n.index()].line;
                    // The element's slot is its name's from here on.
                    let Some((place, ty)) = (match c {
                        Val::Name(c) => {
                            let slot = self.core_w.slot.take(*c);
                            self.core_w.slot.set(*n, slot);
                            self.core_w.pulled[c.index()].take()
                        }
                        Val::Lit(_) => None,
                    }) else {
                        return internal("an element read of a stream no pull wrote", line);
                    };
                    self.core_bind(b, *n, place, ty);
                }
                // The store that puts the rebuilt receiver back, which the
                // rebuild already wrote.
                St::Store { .. } if self.core_rebuilt(ss, i).is_some() => {}
                // A module-state receiver is read at its address by the
                // append, and by nothing else.
                St::Let(n, rhs @ Rhs::Val(_)) if self.core_flat(n) => {
                    self.core_call_words(m, b, *n, rhs, body.names[n.index()].line)?;
                }
                St::Store {
                    place: vyrn_frontend::core::Place::Name(n),
                    value: value @ Val::Name(v),
                    line,
                    ..
                } if self.wide(value).is_some() && (self.core_flat(n) || self.core_flat(v)) => {
                    let (_, parts) = self.vector_parts(m, b, value, *line)?;
                    if let Some((Place::Words(first), _)) = self.core_place(*n) {
                        for (p, l) in parts.iter().enumerate() {
                            b.ins(&Instruction::LocalGet(*l));
                            b.ins(&Instruction::LocalSet(first + p as u32));
                        }
                        continue;
                    }
                    self.core_addr_of(b, *n, *line)?;
                    let a = self.scratch(b, self.cx.width.val(), 1);
                    b.ins(&Instruction::LocalSet(a));
                    self.core_words_into(b, *v, a, *line)?;
                }
                // A layout made, built into the binding's own slot. The slot must exist before
                // the parts are written, and a record or array is never on the operand stack.
                St::Let(n, rhs) if self.core_flat(n) && self.core_ctor_or_record(rhs) => {
                    self.core_make_words(m, b, *n, rhs)?;
                }
                St::Let(n, rhs) if self.core_makes(&self.core_made_ty(*n), rhs) => {
                    let info = &body.names[n.index()];
                    let line = info.line;
                    let taken = self.core_w.bufs[n.index()].take();
                    if let Some(dest) = self.core_part_dest(b, ss, i, line)? {
                        let Some(at) = self.core_part_at(ss, i) else {
                            return internal("a part with no parent", line);
                        };
                        let ty = at.ty;
                        mark = b.mark();
                        self.core_make(m, b, dest, &ty, rhs, taken, line)?;
                        if self.core_ruled(ss, i) {
                            let place = match dest {
                                Dest::Slot(off) => Place::Slot(off),
                                Dest::Addr(l, off) => {
                                    Place::Local(self.addr_local(b, Place::Local(l), off))
                                }
                            };
                            self.core_bind(b, *n, place, ty);
                        }
                        continue;
                    }
                    // The storage a part took before this row.
                    let pre = self.core_w.built[n.index()].take();
                    if self.core_lands(ss, i, &self.core_w.reads) {
                        let dest = Dest::Addr(self.core_out(line)?, 0);
                        let ty = self.ret_ty.clone();
                        self.core_make(m, b, dest, &ty, rhs, taken, line)?;
                        let out = Place::Local(self.core_out(line)?);
                        self.note(b, *n, out, &ty);
                        self.core_w.landed = Some(*n);
                        continue;
                    }
                    let ty = self.core_made_ty(*n);
                    let r = self.cx.repr(&ty, line)?;
                    if self.core_made_in(ss, i) {
                        let St::Store { place, .. } = &ss[i + 1] else {
                            return internal("a value made in no place", line);
                        };
                        let (_, off) = self.core_addr(m, b, place, line)?;
                        self.core_step(b, off);
                        let a = b.addr_local();
                        b.ins(&Instruction::LocalSet(a));
                        self.core_make(m, b, Dest::Addr(a, 0), &ty, rhs, taken, line)?;
                        continue;
                    }
                    if let (Repr::Scalar(v), Rhs::Make(Ctor::Array, vs), Some(inner)) =
                        (&r, rhs, self.cx.resolve(&ty).array_of())
                    {
                        let l = b.local(*v);
                        self.array_word(m, b, &inner, vs, taken, line)?;
                        b.ins(&Instruction::LocalSet(l));
                        self.core_bind(b, *n, Place::Local(l), ty);
                        continue;
                    }
                    if !matches!(r, Repr::Agg(_)) {
                        return internal("a made layout with no layout", line);
                    }
                    let place = match pre {
                        Some(Dest::Slot(off)) => Place::Slot(off),
                        _ if self.core_w.home == Some(*n) => Place::Local(self.core_out(line)?),
                        _ => Place::Slot(self.core_slot(b, *n, &r, line)?),
                    };
                    let dest = match place {
                        Place::Local(out) => Dest::Addr(out, 0),
                        _ => Dest::of(place).expect("a slot is a destination"),
                    };
                    self.core_make(m, b, dest, &ty, rhs, taken, line)?;
                    self.core_bind(b, *n, place, ty);
                }
                // A layout taken out of a field in part position: the header moves to the part's
                // offset, as `consume t.d` in a literal does, and the field is the hole the
                // root's release carries.
                St::Let(n, Rhs::Take(p)) if self.core_part_at(ss, i).is_some() => {
                    let line = body.names[n.index()].line;
                    let Some(dest) = self.core_part_dest(b, ss, i, line)? else {
                        return internal("a taken layout with no parent", line);
                    };
                    let Repr::Agg(l) = self.cx.repr(&body.names[n.index()].ty, line)? else {
                        return internal("a taken layout with no layout", line);
                    };
                    dest.addr(b, 0);
                    let (_, off) = self.core_addr(m, b, p, line)?;
                    self.core_step(b, off);
                    agg_landed(b, &l, false);
                }
                // A header a loop walks, taken apart once so every element and length read in
                // the loop reads the parts. The kernel ends the borrow at any write under the
                // container, so the parts cannot go stale.
                St::Let(n, Rhs::Read(p)) if self.core_walked(*n) => {
                    // An outer loop walks this header too, and nothing in it moves the header.
                    if let Some(walk) = core_header(&self.core_w, p) {
                        self.core_w.walks[n.index()] = Some(walk);
                        continue;
                    }
                    let info = &body.names[n.index()];
                    let (line, ty) = (info.line, info.ty.clone());
                    if let Repr::Agg(_) = self.cx.repr(&ty, line)? {
                        let (_, off) = self.core_addr(m, b, p, line)?;
                        self.core_step(b, off);
                    } else {
                        self.core_read(m, b, p, line)?;
                    }
                    self.core_w.walks[n.index()] = Some(self.walk(b, &ty, line)?);
                }
                // A layout read out of a place, or taken and handed back: the place's address in
                // a local, as for a layout parameter.
                St::Let(n, Rhs::Read(p) | Rhs::Take(p)) if self.core_alias(*n).is_some() => {
                    let line = body.names[n.index()].line;
                    let (ty, off) = self.core_addr(m, b, p, line)?;
                    self.core_step(b, off);
                    let Place::Local(l) =
                        self.place_for(b, &Repr::Scalar(self.cx.width.val()), line)?
                    else {
                        return internal("an address with no local", line);
                    };
                    b.ins(&Instruction::LocalSet(l));
                    self.core_bind(b, *n, Place::Local(l), ty);
                }
                // A literal's growable array: `@list` takes the literal, which was made in its
                // heap buffer, so the name takes its place.
                St::Let(n, _) if self.core_lists().iter().any(|(_, a)| a == n) => {
                    let info = &body.names[n.index()];
                    let Some(&(x, _)) = self.core_lists().iter().find(|(_, a)| a == n) else {
                        return internal("a list of no literal", info.line);
                    };
                    // A literal made as its parent's part has no place of its
                    // own: the part the parent reads is this name.
                    if let Some(d) = self.core_w.built[x.index()].take() {
                        self.core_w.built[n.index()] = Some(d);
                        continue;
                    }
                    let Some((place, _)) = self.core_place(x) else {
                        return internal("a list of a literal with no place", info.line);
                    };
                    self.core_hand_slot(ss, x, *n);
                    self.core_bind(b, *n, place, info.ty.clone());
                }
                // A move of a layout: the name takes the moved name's place and slot extent.
                St::Let(n, rhs) if self.core_renames(*n).is_some() => {
                    let info = &body.names[n.index()];
                    let x = self.core_renames(*n).expect("the guard's");
                    let Some((place, _)) = self.core_place(x) else {
                        return internal("a move of a name with no place", info.line);
                    };
                    self.core_hand_slot(ss, x, *n);
                    self.core_bind(b, *n, place, info.ty.clone());
                    self.core_cross_check(m, b, *n, rhs)?;
                }
                St::Let(n, rhs) if self.core_copies(*n).is_some() => {
                    let line = body.names[n.index()].line;
                    let Some(p) = self.core_copies(*n) else {
                        return internal("a copy of no place", line);
                    };
                    let ty = body.names[n.index()].ty.clone();
                    let r = self.cx.repr(&ty, line)?;
                    let Repr::Agg(l) = &r else {
                        return internal("a copy of no layout", line);
                    };
                    let slot = self.core_slot(b, *n, &r, line)?;
                    b.slot(slot);
                    let (_, off) = self.core_addr(m, b, &p, line)?;
                    self.core_step(b, off);
                    agg_landed(b, &l, false);
                    self.core_bind(b, *n, Place::Slot(slot), ty);
                    self.core_cross_check(m, b, *n, rhs)?;
                }
                // An aggregate call result, written through the out-pointer ([`Fn_::out_ptr`])
                // into the binding's slot, into the caller's storage when the next `return`
                // hands it back, or into the slot of the join the next row stores it to
                // ([`Fn_::core_join_dest`]). Any other temporary keeps the storage the call wrote, handed on
                // to the reader or to the `match` or `for` the plan keys it by.
                St::Let(
                    n,
                    rhs @ (Rhs::Call { .. }
                    | Rhs::Prim(..)
                    | Rhs::Read(vyrn_frontend::core::Place::Key(..))),
                ) if self.core_agg_call(rhs) => {
                    let line = body.names[n.index()].line;
                    if self.core_flat(n) {
                        self.core_call_words(m, b, *n, rhs, line)?;
                        continue;
                    }
                    let lands = self.core_lands(ss, i, &self.core_w.reads);
                    let ty = if lands {
                        self.ret_ty.clone()
                    } else {
                        body.names[n.index()].ty.clone()
                    };
                    let r = self.cx.repr(&ty, line)?;
                    let Repr::Agg(l) = &r else {
                        return internal("an aggregate call with no layout", line);
                    };
                    let part = self.core_part_dest(b, ss, i, line)?;
                    let join = match part {
                        None if !lands => self.core_join_dest(b, ss, i, line)?,
                        _ => None,
                    };
                    mark = b.mark();
                    let back = self.core_back(ss, i);
                    let (dest, place) = if lands {
                        (Some(Dest::Addr(self.core_out(line)?, 0)), None)
                    } else if part.is_some() {
                        (part, None)
                    } else if let Some((d, p)) = join {
                        (Some(d), Some(p))
                    } else if let Some((d, p, from)) = back {
                        if let Some(a) = from {
                            self.core_hand_slot(ss, a, *n);
                        }
                        (Some(d), Some(p))
                    } else if self.core_w.home == Some(*n) {
                        let out = self.core_out(line)?;
                        (Some(Dest::Addr(out, 0)), Some(Place::Local(out)))
                    } else if body.names[n.index()].source.starts_with('@') && !core_copy(rhs) {
                        (None, None)
                    } else {
                        let off = self.core_slot(b, *n, &r, line)?;
                        (Some(Dest::Slot(off)), Some(Place::Slot(off)))
                    };
                    let from = b.mark();
                    if let Some(d) = dest {
                        d.addr(b, 0);
                    }
                    self.dest_used = false;
                    match rhs {
                        Rhs::Call {
                            callee,
                            kind,
                            args,
                            solved,
                            targets,
                            ret,
                            ..
                        } => {
                            let hint = dest.map(|d| (d, ty.clone()));
                            self.core_call(
                                m,
                                b,
                                callee,
                                *kind,
                                solved,
                                targets,
                                args,
                                ret.as_ref(),
                                hint,
                                line,
                            )?;
                        }
                        Rhs::Read(vyrn_frontend::core::Place::Key(base, k)) => {
                            let (mty, off) = self.core_addr(m, b, base, line)?;
                            self.core_step(b, off);
                            let mty = self.cx.resolve(&mty);
                            let Some((_, val)) = mty.map_of() else {
                                return internal("a key read of no map", line);
                            };
                            let val = val.clone();
                            self.map_at(m, b, &mty, &val, k, line)?;
                        }
                        Rhs::Prim(op, vs, _) => _ = self.core_prim(m, b, op, vs, line)?,
                        _ => return internal("an aggregate row that is no call", line),
                    }
                    let used = std::mem::take(&mut self.dest_used);
                    match (dest, place) {
                        // The name holds the call's own slot, to the end of
                        // its extent.
                        (None, _) => {
                            self.core_w.slot.set(*n, Some((from, b.mark())));
                            let a = b.addr_local();
                            b.ins(&Instruction::LocalSet(a));
                            self.core_bind(b, *n, Place::Local(a), ty);
                        }
                        (Some(_), place) => {
                            agg_landed(b, &l, used);
                            match place {
                                Some(place) => self.core_bind(b, *n, place, ty),
                                None if part.is_some() => {}
                                None => {
                                    let out = Place::Local(self.core_out(line)?);
                                    self.note(b, *n, out, &body.names[n.index()].ty);
                                    self.core_w.landed = Some(*n);
                                }
                            }
                        }
                    }
                }
                St::Let(n, rhs) => {
                    let info = &body.names[n.index()];
                    let line = info.line;
                    match self.core_unmasked(ss, i, *n, rhs) {
                        Some(e) => self.core_val(m, b, e, &info.ty, line)?,
                        None => self.core_rhs(m, b, rhs, &info.ty, line)?,
                    }
                    if self.core_unit(&info.ty) {
                        continue;
                    }
                    // `blackBox` of a layout returns the operand's own address. The slot
                    // goes to the name that ends last: a name read again keeps its own.
                    let barrier = self.core_barrier(rhs);
                    if let Some(x) = barrier {
                        let end = |m: Name| self.core_w.extents.end(ss, m);
                        if end(x) <= end(*n) {
                            self.core_hand_slot(ss, x, *n);
                        }
                    }
                    // A temporary the next statement reads once, first, and nothing else reads
                    // stays on the operand stack. Every other name takes a local, in row order,
                    // and so does one the source names where a debugger reads it.
                    let read = self.cx.debug && !info.source.starts_with('@');
                    if info.binding.is_none() && !read && self.core_holds(ss, i, *n) {
                        self.core_w.held = Some(*n);
                        continue;
                    }
                    let r = self.cx.repr(&info.ty, line)?;
                    let place = match r {
                        Repr::Agg(_) if barrier.is_some() => Place::Local(b.addr_local()),
                        _ => self.place_for(b, &r, line)?,
                    };
                    let Place::Local(l) = place else {
                        return internal("a core `let` of an aggregate", line);
                    };
                    b.ins(&Instruction::LocalSet(l));
                    self.core_bind(b, *n, place, info.ty.clone());
                }
                St::Store {
                    place: vyrn_frontend::core::Place::Name(n),
                    value,
                    line,
                    ..
                } if self.core_unit(&body.names[n.index()].ty) => {
                    self.core_val(m, b, value, &Type::Unit, *line)?;
                }
                St::Store {
                    place: vyrn_frontend::core::Place::Name(n),
                    value,
                    line,
                    ..
                } if self.core_w.stacked.contains(n) => {
                    let ty = body.names[n.index()].ty.clone();
                    self.core_val(m, b, value, &ty, *line)?;
                }
                St::Store {
                    place: vyrn_frontend::core::Place::Name(n),
                    value,
                    line,
                    releases,
                    ..
                } if self.core_framed(&body.names[n.index()].ty) => {
                    // The temporary an `if` expression joins through is stored
                    // by each branch and bound by the `let` after them,
                    // so the first store it meets takes its slot.
                    let (l, ty) = match self.core_place(*n) {
                        Some((Place::Local(l), ty)) => (l, ty),
                        Some(_) => {
                            return internal("a core store into a place with no local", *line)
                        }
                        None => {
                            let ty = body.names[n.index()].ty.clone();
                            let r = self.cx.repr(&ty, *line)?;
                            let Place::Local(l) = self.place_for(b, &r, *line)? else {
                                return internal("a core store of an aggregate", *line);
                            };
                            self.core_bind(b, *n, Place::Local(l), ty.clone());
                            (l, ty)
                        }
                    };
                    // The store releases what the name held where the row says
                    // so: the old value aside, the new one in, the old one
                    // freed.
                    let snap = match (*releases && !grown, self.cx.repr(&ty, *line)?) {
                        (false, _) => None,
                        (true, Repr::Scalar(v)) => self.snap_word(b, l, v, &ty, *line)?,
                        (true, _) => {
                            return internal("a core store that releases an aggregate", *line)
                        }
                    };
                    self.core_val(m, b, value, &ty, *line)?;
                    b.ins(&Instruction::LocalSet(l));
                    self.free_snap(m, b, snap, *line)?;
                }
                // A map entry: the insert or update the arm and a map literal
                // make ([`Fn_::map_set`]), which releases the value it
                // displaces where the row says so.
                St::Store {
                    place: vyrn_frontend::core::Place::Key(base, k),
                    value,
                    line,
                    releases,
                    ..
                } => {
                    let (mty, off) = self.core_addr(m, b, base, *line)?;
                    self.core_step(b, off);
                    let Some((key_t, val)) = self.cx.resolve(&mty).into_map() else {
                        return internal("a key store into no map", *line);
                    };
                    let hdr = b.addr_local();
                    b.ins(&Instruction::LocalSet(hdr));
                    let l = self.cx.layout(&mty, *line)?;
                    let kv = [k.clone(), value.clone()];
                    let parts = &kv;
                    self.map_set(m, b, hdr, &l, parts, 0, &key_t, &val, *releases, *line)?;
                }
                // A branch of a join that picks a place ([`Fn_::core_picks`]): the address.
                St::Store {
                    place: vyrn_frontend::core::Place::Name(n),
                    value: Val::Name(x),
                    line,
                    ..
                } if self.core_joins(*n)
                    && matches!(self.core_place(*n), Some((Place::Local(_), _))) =>
                {
                    let Some((Place::Local(l), _)) = self.core_place(*n) else {
                        return internal("a pick with no local", *line);
                    };
                    self.core_addr_of(b, *x, *line)?;
                    b.ins(&Instruction::LocalSet(l));
                }
                // `x = @t` after a call that ran in `x`'s storage ([`Fn_::core_back`]).
                St::Store {
                    place: vyrn_frontend::core::Place::Name(x),
                    value: Val::Name(t),
                    releases: false,
                    ..
                } if (self.core_place(*x))
                    .is_some_and(|p| Some(p.0) == self.core_place(*t).map(|q| q.0)) => {}
                // The value the row before made in this place.
                St::Store { .. } if i > 0 && self.core_made_in(ss, i - 1) => {}
                // The array a push took out of this field: the push wrote the field's word where
                // it moved the array.
                St::Store { line, .. } if self.core_puts_back(ss, i) => {
                    if !std::mem::take(&mut self.core_w.pushed) {
                        return internal("a push that wrote no field", *line);
                    }
                }
                // A place with an address, for `x = v`, `r.f = v` and `a[i] = v`: the address,
                // the old value kept aside where the row releases it, the value landed, the old
                // value freed. A layout lands as a byte copy.
                St::Store {
                    place,
                    value,
                    line,
                    releases,
                    holes,
                    ..
                } => {
                    let (ty, off) = self.core_addr(m, b, place, *line)?;
                    // A scalar store folds the field step; an aggregate's copy needs it added.
                    let r = self.cx.repr(&ty, *line)?;
                    let k = match r {
                        Repr::Scalar(_) => off.unwrap_or(0),
                        _ => {
                            self.core_step(b, off);
                            0
                        }
                    };
                    let snap = if *releases && !grown {
                        let a = b.addr_local();
                        b.ins(&Instruction::LocalTee(a));
                        self.snap_at(b, a, k, &ty, *line)?
                            .map(|(p, rel)| (p, around(rel, holes)))
                    } else {
                        None
                    };
                    match value {
                        Val::Name(v) if self.core_flat(v) => {
                            let a = self.scratch(b, self.cx.width.val(), 1);
                            b.ins(&Instruction::LocalSet(a));
                            self.core_words_into(b, *v, a, *line)?;
                        }
                        _ => {
                            self.core_val(m, b, value, &ty, *line)?;
                            match r {
                                Repr::Agg(l) => agg_landed(b, &l, false),
                                _ => {
                                    b.ins(&self.cx.store(&ty, k));
                                }
                            }
                        }
                    }
                    self.free_snap(m, b, snap, *line)?;
                }
                St::Loop {
                    body: inner, lanes, ..
                } => {
                    let out = match lanes {
                        Some(l) => {
                            let line = body.names[l.turn.index()].line;
                            self.take_turns_home(m, b, *l, inner, line)?;
                            self.turns_out(m, b, *l, line)?
                        }
                        None => false,
                    };
                    let over = self.core_w.over.len();
                    for p in ss[..i].iter().rev() {
                        match p {
                            St::Let(h, Rhs::Read(r))
                                if body.names[h.index()].walked
                                    == Some(vyrn_frontend::core::Walk::While) =>
                            {
                                self.core_w.over.push((r.clone(), *h))
                            }
                            // The tests of the headers, which the loop asks once.
                            St::Let(_, Rhs::Read(_) | Rhs::Prim(..) | Rhs::Val(_))
                            | St::If { .. } => {}
                            _ => break,
                        }
                    }
                    let picks = self.core_w.picks.len();
                    self.core_pick_once(b, inner);
                    let r = self.core_loops(m, b, inner, first);
                    self.core_w.over.truncate(over);
                    self.core_w.picks.truncate(picks);
                    r?;
                    if out {
                        self.depth -= 1;
                        b.ins(&Instruction::End);
                    }
                }
                St::Break { .. } | St::Continue { .. } => {
                    let Some(&(brk, cont, regions)) = self.loops.last() else {
                        return internal("a core exit outside a loop", 0);
                    };
                    // The frames the loop body opened are the rows before this
                    // one, each emitted where it stands.
                    self.exit_regions_above(b, regions, true)?;
                    let to = match s {
                        St::Break { .. } => brk,
                        _ => cont,
                    };
                    let d = self.br_to(to);
                    b.ins(&Instruction::Br(d));
                }
                St::If { .. } => {
                    let to = self.core_if(m, b, ss, i, first, pt(i) > 0, &mut due)?;
                    (last, next) = (Some(to), to + 1);
                }
                // `region { .. }` is the same block inside an arena scope. The depth is counted
                // here because it is a fact about the code being written.
                St::Block {
                    body: inner,
                    memory,
                    ..
                } => {
                    let scope = self.scope.len();
                    if *memory != Memory::Around {
                        match memory {
                            Memory::Placed => self.region_placed(b, &ss[..i])?,
                            _ => self.region_enter(b, pt(i) > 0)?,
                        }
                        let r = self.core_stmts(m, b, inner, first);
                        let region = self.regions.pop().expect("one scope per open region");
                        r?;
                        self.region_exit(b, region)?;
                    } else {
                        self.core_stmts(m, b, inner, first)?;
                    }
                    self.leave(b, scope);
                }
                St::Return { value, line, .. } => {
                    match (value, self.ret.out().cloned()) {
                        // The parts, into the locals the function leaves them in.
                        (Some(Val::Name(n)), _) if matches!(self.ret, Ret::Words(_)) => {
                            self.core_words_out(b, *n, *line)?;
                        }
                        // The caller's storage, which the `let` before this
                        // row built into or which the value is copied into:
                        // [`Fn_::ret_value`]'s two cases. A value in the
                        // parameter it is left in ([`Sig::in_place`]) is there.
                        (Some(Val::Name(n)), Some(_)) if self.core_flat(n) => {
                            let out = self.core_out(*line)?;
                            self.core_words_into(b, *n, out, *line)?;
                        }
                        (Some(Val::Name(n)), Some(l)) => {
                            let out = self.core_out(*line)?;
                            let home =
                                self.core_place(*n).map(|(p, _)| p) == Some(Place::Local(out));
                            if self.core_w.landed.take() != Some(*n) && !home {
                                Dest::Addr(out, 0).addr(b, 0);
                                self.core_addr_of(b, *n, *line)?;
                                agg_landed(b, &l, false);
                            }
                        }
                        (Some(v), _) => {
                            let want = self.ret_ty.clone();
                            self.core_val(m, b, v, &want, *line)?;
                        }
                        (None, _) if matches!(self.ret, Ret::Unit) => {}
                        (None, _) => {
                            return internal(
                                "a return whose value does not match the signature",
                                *line,
                            )
                        }
                    }
                    self.core_releases(m, b)?;
                    // A value built in a region points into the arena, and the caller owns it,
                    // so a region this return leaves is freed only where the value owns no
                    // heap.
                    let frees = !self.owns_heap(&self.ret_ty);
                    self.exit_regions_above(b, 0, frees)?;
                    b.ins(&Instruction::Br(self.depth));
                }
                // An exit's releases run after the read it hands back: the value is on the
                // operand stack and a release does not disturb it, so the two commute.
                St::Row { name, holes, .. } => {
                    self.core_rows.push((*name, holes.clone()));
                    if !matches!(
                        next_row(ss, i),
                        Some(St::Row { .. } | St::Return { value: Some(_), .. })
                    ) {
                        self.core_releases(m, b)?;
                    }
                }
                St::Switch {
                    on,
                    arms,
                    owns,
                    line,
                    ..
                } => self.core_switch(m, b, on, arms, *owns, *line, first)?,
                St::Drop(n, _, line, holes) => self.core_drop(m, b, *n, holes, *line)?,
                St::Trap => {
                    b.ins(&Instruction::Unreachable);
                }
                // Pushed to `w.checks` at the head of the loop.
                St::Check(_) => {}
                // An expression for its effect. What it leaves on the stack
                // is dropped, or the enclosing block's type will not check.
                St::Do { rhs, line, .. } if self.core_checks_made(rhs).is_some() => {
                    let (decl, n) = self.core_checks_made(rhs).expect("the guard's");
                    self.core_rule_check(m, b, &decl, n, *line)?;
                }
                // A call the World erases emits nothing.
                s @ St::Do { .. } if self.cx.erased.erases(&self.cx.world, s) => {}
                // A discarded layout read: its address, for the checks on the way.
                St::Do {
                    rhs: rhs @ Rhs::Read(p),
                    line,
                    ..
                } if !self.core_rhs_readable(rhs) => {
                    self.core_addr(m, b, core_discarded(p), *line)?;
                    b.ins(&Instruction::Drop);
                }
                St::Do { rhs, line, .. } => {
                    let got = self.core_rhs_ty(rhs, *line)?;
                    self.core_rhs(m, b, rhs, &got, *line)?;
                    if self.cx.repr(&got, *line)? != Repr::Unit {
                        b.ins(&Instruction::Drop);
                    }
                }
            }
        }
        if let Some(j) = last {
            core_row_done(b, &self.core_w, &ss[j], mark);
            self.core_give_back(b, &mut due, ss, j);
        }
        Ok(())
    }

    /// Opens a waiting body's list dispatch, for a list whose rows hold `pts` points from
    /// `base`: one block per row that holds a point, and a `br_table` on `resumeAt` that lands a
    /// resume at the start of that row and a running body at the first row. Returns the rows
    /// before which [`Fn_::core_stmts`] closes a block. A list that holds no point opens none.
    fn resume_dispatch(&mut self, b: &mut Frame, pts: &[u32], base: u32) -> Vec<usize> {
        let held: Vec<usize> = (0..pts.len()).filter(|&i| pts[i] > 0).collect();
        let Some(r) = self.resume.filter(|_| !held.is_empty()) else {
            return Vec::new();
        };
        for _ in 0..=held.len() {
            b.ins(&Instruction::Block(BlockType::Empty));
            self.depth += 1;
        }
        // The index is the point less `base`, or 0 while the body runs.
        let mut table = vec![0u32];
        for (j, &i) in held.iter().enumerate() {
            table.extend(std::iter::repeat_n(j as u32 + 1, pts[i] as usize));
        }
        b.ins(&Instruction::LocalGet(r.at))
            .ins(&Instruction::I32Const(base as i32))
            .ins(&Instruction::I32Sub)
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::LocalGet(r.at))
            .ins(&Instruction::Select)
            .ins(&Instruction::BrTable(table.into(), 0))
            .ins(&Instruction::End);
        self.depth -= 1;
        held
    }

    /// Opens an await site: the start, which a resume skips, inside `$poll`, inside
    /// `$settled`. [`Fn_::await_close`] closes both.
    fn await_open(&mut self, b: &mut Frame, line: usize) -> Result<Resume, String> {
        let Some(r) = self.resume else {
            return internal("an `await` in a frame that does not wait", line);
        };
        b.ins(&Instruction::Block(BlockType::Empty));
        b.ins(&Instruction::Block(BlockType::Empty));
        self.depth += 2;
        b.ins(&Instruction::LocalGet(r.at));
        b.ins(&Instruction::BrIf(0));
        Ok(r)
    }

    /// Closes the await site [`Fn_::await_open`] opened at point `k`, after the start left
    /// `results` and a status on the stack: a status of 2 or more waits, so the frame suspends
    /// at `k`; a resume at `k` runs `poll`, which pushes the same, until the status is 0 (the
    /// results go on) or 1 (the cancellation edge runs and the frame exits). `poll` gets the
    /// status local, which holds the callee's frame while it waits. The edge releases what the
    /// callee left in `spilled`: it may have moved a `modify` argument before it was cancelled.
    #[allow(clippy::too_many_arguments)]
    fn await_close(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        r: Resume,
        k: u32,
        cancel: &'a Await,
        results: &[ValType],
        spilled: &[Spill],
        poll: impl FnOnce(&mut Frame, u32),
    ) -> Result<(), String> {
        let st = b.addr_local();
        let held: Vec<u32> = results.iter().map(|t| b.local(*t)).collect();
        let settle = |s: &Self, b: &mut Frame, out: u32| -> Result<(), String> {
            b.ins(&Instruction::LocalSet(st));
            for l in held.iter().rev() {
                b.ins(&Instruction::LocalSet(*l));
            }
            b.ins(&Instruction::LocalGet(st))
                .addr(2)
                .addr_lt()
                .ins(&Instruction::BrIf(out));
            s.regions_suspend(b, cancel.line)?;
            b.ins(&Instruction::I32Const(k as i32))
                .ins(&Instruction::LocalSet(r.at))
                .ins(&Instruction::Br(s.depth + 1));
            Ok(())
        };
        settle(self, b, 1)?;
        b.ins(&Instruction::End);
        self.depth -= 1;
        b.ins(&Instruction::I32Const(0));
        b.ins(&Instruction::LocalSet(r.at));
        poll(b, st);
        settle(self, b, 0)?;
        b.ins(&Instruction::End);
        self.depth -= 1;
        b.ins(&Instruction::LocalGet(st))
            .addr(1)
            .addr_eq()
            .ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        reload(b, spilled);
        self.cancel_exit(m, b, r, &cancel.rows)?;
        self.depth -= 1;
        b.ins(&Instruction::End);
        for l in &held {
            b.ins(&Instruction::LocalGet(*l));
        }
        Ok(())
    }

    /// The cancellation edge of an await site: its releases `rows`, every region open here
    /// closed, and out of the body with status 1.
    fn cancel_exit(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        r: Resume,
        rows: &'a [St],
    ) -> Result<(), String> {
        // What this edge releases still holds its value where the wait went on.
        let (held, row) = (self.held_notes(), self.row);
        self.core_stmts(m, b, rows, 0)?;
        self.exit_regions_above(b, 0, true)?;
        b.ins(&Instruction::I32Const(1));
        b.ins(&Instruction::LocalSet(r.cancelled));
        if let Ret::Scalar(v) = self.ret {
            b.ins(&zero(v));
        }
        b.ins(&Instruction::Br(self.depth));
        self.hold_again(b, &held);
        self.row = row;
        Ok(())
    }

    /// A host wait, awaited: the start asks the host for the operation and its id, and the
    /// running task waits on the id, so the frame always suspends; a resume asks the run queue
    /// for the id's delivery. `hostSleep` passes its milliseconds; each of [`HOST_OPS`] passes
    /// its bytes as an address and a length and answers the bytes the host wrote into the
    /// module, the wake's payload.
    fn host_wait(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        args: &[(Val, vyrn_frontend::ast::Capability)],
        line: usize,
    ) -> Result<Type, String> {
        let (Some((k, cancel)), Some(w)) = (self.awaiting.take(), self.cx.waits) else {
            return internal(&format!("`{callee}` with no `await`"), line);
        };
        let (wait_on, delivery) = (
            self.cx.task("waitOn", line)?,
            self.cx.task("delivery", line)?,
        );
        let r = self.await_open(b, line)?;
        // What was printed shows before the host starts the operation, which may write too.
        flush(b, self.cx.rt.write_all);
        let (import, ret) = match (callee, args) {
            ("task$hostSleep", [(ms, _)]) => {
                self.core_val(m, b, ms, &Type::Int, line)?;
                (Some(w.sleep), Type::Unit)
            }
            ("task$taskWait", [(op, _)]) => {
                self.core_val(m, b, op, &Type::Int, line)?;
                (None, Type::Unit)
            }
            (_, [(req, _)]) if HOST_OPS.contains(&callee) => {
                let packed = Type::array(Type::IntN {
                    bits: 8,
                    signed: false,
                });
                self.core_val(m, b, req, &packed, line)?;
                let at = b.addr_local();
                b.ins(&Instruction::LocalTee(at));
                str_bytes(b);
                b.ins(&Instruction::LocalGet(at));
                str_len(b);
                let op = HOST_OPS.iter().position(|n| *n == callee);
                (op.map(|i| w.ops[i]), packed)
            }
            _ => return unsupported(&format!("the host wait `{callee}`"), line),
        };
        let id = b.local(ValType::I64);
        if let Some(import) = import {
            b.ins(&Instruction::Call(import));
        }
        b.ins(&Instruction::LocalSet(id));
        if ret.is_bytes() {
            b.addr(0);
        }
        // A host's operation is never delivered before its start returns; one of the run
        // queue's own may be, so its start reads the delivery ([`std/task`]'s `waitFor`).
        match import {
            Some(_) => b
                .ins(&Instruction::LocalGet(id))
                .ins(&Instruction::Call(wait_on))
                .addr(2),
            None => b
                .ins(&Instruction::LocalGet(id))
                .ins(&Instruction::Call(self.cx.task("waitFor", line)?))
                .addr_of_u32(),
        };
        let results: &[ValType] = if ret.is_bytes() {
            &[self.cx.width.val()]
        } else {
            &[]
        };
        let payload = self.cx.task("payloadOf", line)?;
        self.await_close(m, b, r, k, cancel, results, &[], |b, _| {
            if ret.is_bytes() {
                b.ins(&Instruction::LocalGet(id))
                    .ins(&Instruction::Call(payload))
                    .addr_of_i64();
            }
            b.ins(&Instruction::LocalGet(id));
            b.ins(&Instruction::Call(delivery)).addr_of_u32();
        })?;
        Ok(ret)
    }

    /// Places core name `n` in a slot and records the frame marks around it until
    /// [`Fn_::core_give_back`] hands the slot back.
    fn core_slot(&mut self, b: &mut Frame, n: Name, r: &Repr, line: usize) -> Result<u32, String> {
        let from = b.mark();
        let Place::Slot(off) = self.place_for(b, r, line)? else {
            return internal("a layout with no slot", line);
        };
        self.core_w.slot.set(n, Some((from, b.mark())));
        Ok(off)
    }

    /// Hands the slot of `x` to `n`, which takes its place. A name that a row outside this list
    /// reads keeps it: the other branch of an `if` still holds its value there, and `n` ends
    /// inside the row of the outer list that `x` ends at.
    fn core_hand_slot(&mut self, ss: &[St], x: Name, n: Name) {
        if self.core_w.extents.end(ss, x).is_some() {
            let s = self.core_w.slot.take(x);
            self.core_w.slot.set(n, s);
        }
    }

    /// Gives back the slots of names whose extent ended at row `i` of `ss`, just walked. A release
    /// deferred to the row's exit still reads its slot, so `due` waits until `core_rows` is empty.
    fn core_give_back(&mut self, b: &mut Frame, due: &mut Vec<Name>, ss: &[St], i: usize) {
        due.extend(self.core_w.extents.at(ss, i));
        if self.core_rows.is_empty() {
            for n in due.drain(..) {
                if let Some((from, to)) = self.core_w.slot.take(n) {
                    b.give_back(from, to);
                }
            }
        }
    }

    /// Emits a `let`'s right-hand side at type `want`.
    fn core_rhs(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        rhs: &Rhs,
        want: &Type,
        line: usize,
    ) -> Result<(), String> {
        match rhs {
            Rhs::Val(v) => self.core_val(m, b, v, want, line),
            Rhs::Prim(op, vs, ret) => {
                let got = self.core_prim(m, b, op, vs, line)?;
                if let (true, Some(r)) = (crate::observe::on(), ret) {
                    crate::observe::note_typing("prim", &format!("{op:?}"), &got, r);
                }
                let got = ret.clone().unwrap_or(got);
                self.coerce(m, b, &got, want, line)
            }
            Rhs::Call {
                callee,
                args,
                kind,
                solved,
                targets,
                ret,
                ..
            } => {
                let got = self.core_call(
                    m,
                    b,
                    callee,
                    *kind,
                    solved,
                    targets,
                    args,
                    ret.as_ref(),
                    None,
                    line,
                )?;
                if let (true, Some(r)) = (crate::observe::on(), ret) {
                    crate::observe::note_typing("call", callee, &got, r);
                }
                self.coerce(m, b, &got, want, line)
            }
            // A read and a take load the same address. The driver's release row walks around
            // the hole a take leaves.
            Rhs::Read(p) | Rhs::Take(p) => {
                let got = self.core_read(m, b, p, line)?;
                self.coerce(m, b, &got, want, line)
            }
            _ => internal("a core right-hand side this walk does not read", line),
        }
    }

    /// The operand `e` of `n = e & (bits - 1)` where `n` is read once, as the amount of a shift
    /// whose range check a pass proved. wasm's `shl` and `shr` mask their amount by the carrier's
    /// width, so the shift reads `e` as it reads `n`. Under the check oracle the proved check
    /// still runs on `n`, so the mask stays.
    fn core_unmasked<'r>(&self, ss: &[St], i: usize, n: Name, rhs: &'r Rhs) -> Option<&'r Val> {
        let Rhs::Prim(Op::Bin(BinOp::BitAnd), vs, _) = rhs else {
            return None;
        };
        let [e, Val::Lit(Lit::Int(c))] = vs.as_slice() else {
            return None;
        };
        let proved = |s: &St| match s {
            St::Check(k) => match k.guard {
                Guard::Below(Val::Name(d), bits) => {
                    d == n
                        && k.rule == Raises::Row(vyrn_frontend::trap::Rule::ShiftRange)
                        && k.verdict == Verdict::Proved
                        && matches!(bits, 32 | 64)
                        && *c == i64::from(bits) - 1
                }
                _ => false,
            },
            _ => false,
        };
        (self.cx.oracle.is_none()
            && self.core_w.reads[n.index()] == 1
            && ss[i + 1..]
                .iter()
                .flat_map(St::rows)
                .any(|(s, _)| proved(s)))
        .then_some(e)
    }

    /// The type a right-hand side produces, without emitting it. A `St::Do` needs it; a
    /// `St::Let` has the checker's type on its name.
    fn core_rhs_ty(&self, rhs: &Rhs, line: usize) -> Result<Type, String> {
        match rhs {
            Rhs::Call {
                kind: Callee::Fork(_),
                ret,
                ..
            } => ret
                .clone()
                .ok_or_else(|| defect("a fork the checker did not type", line)),
            Rhs::Call {
                callee,
                kind,
                args,
                ret: at,
                solved,
                targets,
                ..
            } => match core_builtin(self.cx, callee, *kind) {
                Some(Spec::Bits(_, ret) | Spec::Renders(ret) | Spec::Effect(ret)) => {
                    Ok(ret.clone())
                }
                Some(Spec::Traps(_)) => Ok(Type::Never),
                Some(Spec::HostWait(ret)) => Ok(ret.clone()),
                Some(Spec::Resumes) => Ok(self.cx.width.integer()),
                Some(Spec::DeviceTurns) => Ok(Type::Int),
                Some(Spec::Translated) => Ok(Type::array(Type::IntN {
                    bits: 8,
                    signed: false,
                })),
                Some(Spec::Claims) => Ok(Type::Unit),
                Some(Spec::Translates) => Ok(Type::Bool),
                Some(Spec::Joins) => Ok(Type::string()),
                Some(Spec::Tasks | Spec::Blocks | Spec::Loads | Spec::Kernels | Spec::Away(_)) => {
                    at.clone()
                        .ok_or_else(|| defect("a block the checker did not type", line))
                }
                // [`Fn_::lanes`] types a lane builtin as it emits; the row carries the
                // checker's type for the site.
                Some(Spec::Lanes) => at
                    .clone()
                    .ok_or_else(|| defect("a lane builtin the checker did not type", line)),
                Some(Spec::Unary(_)) => at
                    .clone()
                    .ok_or_else(|| defect("a unary builtin the checker did not type", line)),
                // A removal returns the element, or an `Option` of it.
                Some(Spec::Removes) => at
                    .clone()
                    .ok_or_else(|| defect("a removal the checker did not type", line)),
                Some(Spec::Finds) if callee == "find" => Ok(Type::Int),
                Some(Spec::Finds) => Ok(Type::Bool),
                Some(Spec::Barrier) => at
                    .clone()
                    .ok_or_else(|| defect("a `blackBox` the checker did not type", line)),
                Some(Spec::Host) => at
                    .clone()
                    .ok_or_else(|| defect("a host import the checker did not type", line)),
                _ => match self.core_mem_ty(callee, args.len()) {
                    Some(t) => Ok(t),
                    None => match self.core_sig(callee, *kind, solved, targets) {
                        Some(s) => Ok(s.ret_ty),
                        None if kind.direct() && self.is_extern(callee) => Ok(self
                            .cx
                            .externs
                            .get(callee)
                            .map_or(Type::Unit, |e| e.ret.clone())),
                        None => internal("a core call this walk does not read", line),
                    },
                },
            },
            Rhs::Read(p) => self
                .core_place_ty(p)
                .ok_or_else(|| defect("a discarded read the walk does not type", line)),
            Rhs::Val(v) => Ok(self.core_ty(v, &Type::Int)),
            Rhs::Prim(_, _, Some(ty)) => Ok(ty.clone()),
            _ => internal("a discarded value the row does not type", line),
        }
    }

    /// Emits one call. The ABI is the declaration's; the row states only who the callee is
    /// ([`Callee`]).
    fn core_call(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
        args: &[(Arg, vyrn_frontend::ast::Capability)],
        ret: Option<&Type>,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        self.keep_texts(m, b, args, line)?;
        if let Callee::Fork(f) = kind {
            return self.core_task(m, b, callee, f.into(), solved, targets, args, ret, line);
        }
        if let Some(vs) = arg_vals(args) {
            return self.core_call_vals(m, b, callee, kind, solved, targets, &vs, ret, hint, line);
        }
        if self.core_user_callee(callee, kind) {
            return self.core_user_call(m, b, callee, kind, solved, targets, args, hint, line);
        }
        // A place receiver shrinks where it lies ([`Fn_::core_removes`]).
        let ([(Arg::Place(p), _), rest @ ..], Some(Spec::Removes)) =
            (args, core_builtin(self.cx, callee, kind))
        else {
            return internal("a place argument to a builtin other than a removal", line);
        };
        let Some(rest) = arg_vals(rest) else {
            return internal("a removal with two places", line);
        };
        // An `Array` shrinks inside its block, so it is read as its value.
        let aty = match self.core_place_ty(p) {
            Some(t) if self.cx.resolved(&t).array_of().is_some() => {
                self.core_read(m, b, p, line)?
            }
            _ => {
                let (aty, off) = self.core_addr(m, b, p, line)?;
                self.core_step(b, off);
                aty
            }
        };
        let slot = b.addr_local();
        b.ins(&Instruction::LocalSet(slot));
        self.core_remove(m, b, callee, slot, &aty, &rest, line)
    }

    /// `fork f(..)`: a block for the task ([`task_block`]) that holds the arguments, and the
    /// call started over it in a task of its own by its root ([`lower_fork_root`]). Pushes the
    /// block, the `Task<T>`.
    #[allow(clippy::too_many_arguments)]
    fn core_task(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
        args: &[(Arg, vyrn_frontend::ast::Capability)],
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let Some(ty) = ret.cloned() else {
            return internal("a fork the checker did not type", line);
        };
        let instance = (self.core_instance(callee, kind, solved))
            .map(|(f, targs, _)| vyrn_lower::spell(&f.name, &targs));
        let frees: Vec<bool> = match self
            .cx
            .world
            .emitted_of(instance.as_deref().unwrap_or(callee))
        {
            Some(body) if kind.direct() || instance.is_some() => (body.params.iter())
                .map(|p| {
                    matches!(
                        body.names[p.index()].borrow_kind,
                        Some(BorrowKind::Param { cap: "read", .. })
                    )
                })
                .collect(),
            _ => return unsupported("a fork of a call through a value", line),
        };
        let (sig, args) = self.call_sig(m, callee, kind, solved, targets, args, line)?;
        if frees.len() != args.len() {
            return internal(
                "a fork whose arguments are not its callee's parameters",
                line,
            );
        }
        let l = task_block(self.cx, &sig)?;
        let root = self.fork_root(m, &sig, frees);
        let blk = b.addr_local();
        b.ins(&Instruction::I64Const(l.size as i64))
            .ins(&Instruction::Call(self.cx.rt.malloc))
            .ins(&Instruction::LocalTee(blk))
            .addr(0)
            .store_addr(8);
        for (((a, _), p), off) in args.iter().zip(&sig.params).zip(&l.fields[3..]) {
            let Arg::Val(v) = a else {
                return internal("a fork of a place argument", line);
            };
            match self.cx.repr(p, line)? {
                Repr::Unit => {}
                Repr::Scalar(_) => {
                    b.ins(&Instruction::LocalGet(blk));
                    self.core_val(m, b, v, p, line)?;
                    b.ins(&self.cx.store(p, *off));
                }
                Repr::Agg(al) => {
                    b.ins(&Instruction::LocalGet(blk)).offset(*off);
                    self.core_val(m, b, v, p, line)?;
                    b.copy_of(&al);
                }
            }
        }
        b.ins(&Instruction::LocalGet(blk))
            .ins(&Instruction::Call(root))
            .ins(&Instruction::Drop)
            .ins(&Instruction::LocalGet(blk));
        Ok(ty)
    }

    /// The index of the root a fork of `sig` starts its task with, reserved and queued on first
    /// request ([`Forks`]).
    fn fork_root(&self, m: &mut Log, sig: &Sig, frees: Vec<bool>) -> u32 {
        let mut reg = self.cx.reg.borrow_mut();
        if let Some(r) = (reg.forks.roots.iter()).find(|r| r.sig == *sig && r.frees == frees) {
            return r.index;
        }
        let index = m.func(Owner::Fork);
        reg.forks.roots.push(ForkRoot {
            index,
            sig: sig.clone(),
            frees,
        });
        index
    }

    /// `taskId`, `taskTake`, `taskFree` and `taskLeave` of a task's block ([`task_block`]). A
    /// leave hands the block to the running task's root ([`lower_fork_root`]). A take copies
    /// the result out, into `hint`'s storage where it holds the type, before it frees the
    /// block; a free releases the result of a task that returned first.
    fn task_op(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        args: &[(Val, Capability)],
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        let got = self.core_arg(m, b, callee, args, 0, None, line)?;
        let got_ty = self.cx.resolve(&got);
        let Some(t) = got_ty.task_of() else {
            return unsupported(&format!("`{callee}` of `{got}`"), line);
        };
        let blk = b.addr_local();
        b.ins(&Instruction::LocalSet(blk));
        let at = task_result_at(self.cx, &t)?;
        match callee {
            "task$taskId" => {
                b.ins(&Instruction::LocalGet(blk))
                    .ins(&Instruction::I64Load(mem_arg(0, 3)));
                return Ok(Type::Int);
            }
            "task$taskLeave" => return Ok(Type::Unit),
            _ => {}
        }
        match callee {
            "task$taskFree" => {
                self.core_arg(m, b, callee, args, 1, Some(&Type::Bool), line)?;
                b.ins(&Instruction::If(BlockType::Empty));
                self.depth += 1;
                let a = b.addr_local();
                b.ins(&Instruction::LocalGet(blk))
                    .addr(at)
                    .addr_add()
                    .ins(&Instruction::LocalSet(a));
                self.rel_at(m, b, a, &t, line)?;
                self.depth -= 1;
                b.ins(&Instruction::End);
            }
            _ => {
                self.block_take(b, blk, at, &t, hint, line)?;
                return Ok(t.clone());
            }
        }
        b.ins(&Instruction::LocalGet(blk))
            .ins(&Instruction::Call(self.cx.rt.free));
        Ok(Type::Unit)
    }

    /// Moves the `t` at `blk + at` out of its block, into `hint`'s storage where it holds the
    /// type, and frees the block.
    fn block_take(
        &mut self,
        b: &mut Frame,
        blk: u32,
        at: u32,
        t: &Type,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<(), String> {
        let ret = self.block_read(b, blk, at, t, hint, line)?;
        b.ins(&Instruction::LocalGet(blk))
            .ins(&Instruction::Call(self.cx.rt.free));
        self.block_push(b, ret);
        Ok(())
    }

    /// Pushes what [`Fn_::block_read`] read.
    fn block_push(&self, b: &mut Frame, ret: Option<Place>) {
        match ret {
            Some(Place::Local(x)) => {
                b.ins(&Instruction::LocalGet(x));
            }
            Some(p) => {
                p.addr(b, 0);
            }
            None => {}
        }
    }

    /// Reads the `t` at `blk + at`, which then owns what it holds, into `hint`'s storage where
    /// that holds the type, and answers where it is; `None` for a type of no size.
    fn block_read(
        &mut self,
        b: &mut Frame,
        blk: u32,
        at: u32,
        t: &Type,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Option<Place>, String> {
        Ok(match self.cx.repr(t, line)? {
            Repr::Unit => None,
            Repr::Scalar(v) => {
                let x = b.local(v);
                b.ins(&Instruction::LocalGet(blk))
                    .ins(&self.cx.load(t, at))
                    .ins(&Instruction::LocalSet(x));
                Some(Place::Local(x))
            }
            Repr::Agg(l) => {
                let (dest, used) = match hint {
                    Some((d, h)) if self.cx.shape(&h) == self.cx.shape(t) => (d, true),
                    _ => (Dest::Slot(b.alloc(l.size, l.align)), false),
                };
                dest.addr(b, 0);
                b.ins(&Instruction::LocalGet(blk)).offset(at);
                b.copy_of(&l);
                self.dest_used = used;
                Some(match dest {
                    Dest::Slot(off) => Place::Slot(off),
                    d => {
                        let a = b.addr_local();
                        d.addr(b, 0);
                        b.ins(&Instruction::LocalSet(a));
                        Place::Local(a)
                    }
                })
            }
        })
    }

    /// `std/parallel`'s blocks: `blockFor(like)` is a fresh block with room for the
    /// value `like` may hold, `blockPut(at, x)`, which is `std/allocators`' `moveInto` too,
    /// moves `x` into one, and `blockMoved(at, by)` is the value of the block at `at`, which
    /// another instance filled at `at - by` and whose every block lies `by` bytes past the
    /// address it names. The value owns its blocks; the one at `at` is freed.
    #[allow(clippy::too_many_arguments)]
    fn block_op(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        args: &[(Val, Capability)],
        ret: Option<&Type>,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        if callee == "runTurns" {
            let addr = self.cx.width.integer();
            for i in 0..2 {
                self.core_arg(m, b, callee, args, i, Some(&addr), line)?;
            }
            // No image starts turns in a program that does not link `std/parallel/turns`.
            b.ins(&match self.cx.turns_run {
                Some(run) => Instruction::Call(run),
                None => Instruction::Unreachable,
            });
            return Ok(addr);
        }
        if callee == "blockFor" {
            let t = self.core_arg(m, b, callee, args, 0, None, line)?;
            let t = self.cx.resolve(&t);
            let Some(t) = ftypes::option_payload(&t) else {
                return internal("`blockFor` of no `Option`", line);
            };
            let size = self.cx.layout(t, line)?.size;
            b.ins(&Instruction::Drop);
            b.ins(&Instruction::I64Const(size as i64))
                .ins(&Instruction::Call(self.cx.rt.malloc));
            return Ok(self.cx.width.integer());
        }
        let blk = b.addr_local();
        if matches!(callee, "blockPut" | "places$moveInto") {
            self.core_arg(m, b, callee, args, 0, Some(&self.cx.width.integer()), line)?;
            b.ins(&Instruction::LocalSet(blk));
            let t = self.core_arg(m, b, callee, args, 1, None, line)?;
            let v = match self.cx.repr(&t, line)? {
                Repr::Unit => return Ok(Type::Unit),
                Repr::Scalar(v) => Some(v),
                Repr::Agg(_) => None,
            };
            let x = b.local(v.unwrap_or(self.cx.width.val()));
            b.ins(&Instruction::LocalSet(x))
                .ins(&Instruction::LocalGet(blk))
                .ins(&Instruction::LocalGet(x));
            match v {
                Some(_) => {
                    b.ins(&self.cx.store(&t, 0));
                }
                None => {
                    b.copy_of(&*self.cx.layout(&t, line)?);
                }
            }
            return Ok(Type::Unit);
        }
        let Some(t) = ret.map(|t| self.cx.sub(t).into_owned()) else {
            return internal("a moved block the checker did not type", line);
        };
        b.addr(STATICS_LIMIT + moved_by(self.cx.width));
        self.core_arg(m, b, callee, args, 1, Some(&self.cx.width.integer()), line)?;
        b.store_addr(0);
        self.core_arg(m, b, callee, args, 0, Some(&self.cx.width.integer()), line)?;
        b.ins(&Instruction::LocalSet(blk));
        self.arrived(b, blk);
        self.dup = Dup::Moved;
        let walked = self.copy_at(m, b, blk, &t, line);
        self.dup = Dup::Fresh;
        walked?;
        self.block_take(b, blk, 0, &t, hint, line)?;
        Ok(t)
    }

    /// Pushes the part of `v` the fields of `path` lead to, of type `t`: a scalar, the word of an
    /// `Array`, or the address of another layout.
    fn leaf(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        v: &Val,
        path: &[String],
        t: &Type,
        line: usize,
    ) -> Result<(), String> {
        use vyrn_frontend::core::Place as At;
        let (Val::Name(n), [_, ..]) = (v, path) else {
            return self.core_val(m, b, v, t, line);
        };
        let place = (path.iter()).fold(At::Name(*n), |p, f| At::Field(Box::new(p), f.clone()));
        if let Repr::Agg(_) = self.cx.repr(t, line)? {
            let (_, off) = self.core_addr(m, b, &place, line)?;
            self.core_step(b, off);
            return Ok(());
        }
        self.core_read(m, b, &place, line).map(drop)
    }

    /// `std/gpu/kernels`' operations on an array `xs` a device holds. One whose elements are on the
    /// device alone is away: its length is 0 and its capacity the count below zero ([`arr_count`]).
    /// So an index of it fails its check, and nothing else asks where an array is.
    ///
    /// A program with no device host has no array away.
    fn away_op(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        op: Away,
        targets: &[Target],
        args: &[(Val, Capability)],
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        let ty = self.core_arg(m, b, "a device's hold", args, 0, None, line)?;
        let Some(of) = self.cx.resolve(&ty).into_array() else {
            return internal("a device's hold of no array", line);
        };
        let xs = b.addr_local();
        b.ins(&Instruction::LocalSet(xs));
        if op == Away::Element {
            let size = self.stride(&of, line)?;
            let from = b.addr_local();
            arr_data(b, xs);
            self.core_arg(m, b, "a device's hold", args, 1, Some(&Type::Int), line)?;
            b.addr_of_i64()
                .addr(size)
                .addr_mul()
                .addr_add()
                .ins(&Instruction::LocalSet(from));
            let read = self.block_read(b, from, 0, &of, hint, line)?;
            self.block_push(b, read);
            return Ok(of);
        }
        let hosts = self.device_hosts()?;
        if hosts.is_empty() {
            return Ok(match op {
                Away::Count => {
                    arr_length(b, xs);
                    Type::Int
                }
                Away::Home => {
                    b.ins(&Instruction::I32Const(1));
                    Type::Bool
                }
                Away::Send | Away::Ask => {
                    b.ins(&Instruction::LocalGet(xs));
                    ty
                }
                Away::About => self.core_arg(m, b, "a device's hold", args, 1, None, line)?,
                Away::Forget => Type::Unit,
                Away::Element => unreachable!(),
            });
        }
        if op == Away::Ask {
            b.ins(&Instruction::LocalGet(xs))
                .ins(&Instruction::Call(self.device_host(targets.first())?))
                .ins(&Instruction::Drop)
                .ins(&Instruction::LocalGet(xs));
            return Ok(ty);
        }
        let size = self.stride(&of, line)?;
        // The bytes the host names the array by.
        let (from, bytes) = (b.local(ValType::I64), b.local(ValType::I64));
        arr_data(b, xs);
        b.i64_of_addr().ins(&Instruction::LocalSet(from));
        arr_count(b, xs);
        b.ins(&Instruction::I64Const(size.into()))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::LocalSet(bytes));
        Ok(match op {
            Away::Count => {
                arr_count(b, xs);
                Type::Int
            }
            Away::Forget => {
                b.ins(&Instruction::LocalGet(from))
                    .ins(&Instruction::I64Const(1))
                    .ins(&Instruction::I64Add)
                    .ins(&Instruction::LocalSet(bytes));
                self.ask(b, &hosts, Asked::Drop, None, (from, bytes));
                b.ins(&Instruction::Drop);
                Type::Unit
            }
            Away::Send => {
                let host = self.device_host(targets.first())?;
                self.core_arg(m, b, "a device's hold", args, 1, Some(&Type::Int), line)?;
                let device = b.local(ValType::I64);
                b.ins(&Instruction::LocalSet(device));
                self.ask(b, &[host], Asked::Send, Some(device), (from, bytes));
                b.ins(&Instruction::Drop).ins(&Instruction::LocalGet(xs));
                ty
            }
            Away::Home => {
                self.bring_home(b, &hosts, xs, (from, bytes));
                Type::Bool
            }
            Away::About => {
                let table = self.core_arg(m, b, "a device's hold", args, 1, None, line)?;
                let (work, words) = (b.addr_local(), b.addr_local());
                b.ins(&Instruction::LocalSet(work));
                arr_data(b, work);
                b.ins(&Instruction::LocalSet(words));
                let (start, number) = (b.local(ValType::I64), b.local(ValType::I64));
                b.ins(&Instruction::LocalGet(words))
                    .i64_of_addr()
                    .ins(&Instruction::LocalSet(start))
                    .ins(&Instruction::I64Const(
                        (STATICS_LIMIT + memory_number(self.cx.width)).into(),
                    ))
                    .ins(&Instruction::LocalSet(number));
                for (k, l) in [
                    (0, start),
                    (WORK_HEAD - 1, number),
                    (WORK_HEAD, from),
                    (WORK_HEAD + 1, bytes),
                ] {
                    b.ins(&Instruction::LocalGet(words))
                        .ins(&Instruction::LocalGet(l))
                        .ins(&Instruction::I64Store(at(8 * k)));
                }
                // The first host that answers is the last one asked.
                b.ins(&Instruction::Block(BlockType::Empty));
                for host in &hosts {
                    b.ins(&Instruction::LocalGet(work))
                        .ins(&Instruction::Call(*host))
                        .ins(&Instruction::BrIf(0));
                }
                b.ins(&Instruction::End).ins(&Instruction::LocalGet(work));
                table
            }
            Away::Ask | Away::Element => unreachable!(),
        })
    }

    /// Copies the array at the local `xs` back if the device alone has it, where `pair` holds the
    /// bytes the host names it by, and pushes whether its elements are here.
    fn bring_home(&mut self, b: &mut Frame, hosts: &[u32], xs: u32, pair: (u32, u32)) {
        arr_capacity(b, xs);
        b.ins(&Instruction::I64Const(0))
            .ins(&Instruction::I64LtS)
            .ins(&Instruction::If(BlockType::Result(ValType::I32)));
        self.ask(b, hosts, Asked::Home, None, pair);
        b.ins(&Instruction::If(BlockType::Result(ValType::I32)));
        let n = b.local(ValType::I64);
        arr_count(b, xs);
        b.ins(&Instruction::LocalSet(n));
        for off in [arr_len(), arr_cap()] {
            b.ins(&Instruction::LocalGet(xs))
                .ins(&Instruction::LocalGet(n))
                .ins(&Instruction::I64Store(at(off)));
        }
        b.ins(&Instruction::I32Const(1))
            .ins(&Instruction::Else)
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::End)
            .ins(&Instruction::Else)
            .ins(&Instruction::I32Const(1))
            .ins(&Instruction::End);
    }

    /// Readies the array of `elem` at the local `xs` for turns that write it here: it comes back
    /// if the device alone has it, and no device holds what it was. One that is lost stays away,
    /// and the turns stop at their first index of it.
    fn take_home(
        &mut self,
        b: &mut Frame,
        xs: u32,
        elem: &Type,
        written: bool,
        line: usize,
    ) -> Result<(), String> {
        let hosts = self.device_hosts()?;
        if hosts.is_empty() {
            return Ok(());
        }
        let size = self.stride(elem, line)?;
        let (from, bytes) = (b.local(ValType::I64), b.local(ValType::I64));
        arr_data(b, xs);
        b.i64_of_addr().ins(&Instruction::LocalSet(from));
        arr_count(b, xs);
        b.ins(&Instruction::I64Const(size.into()))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::LocalSet(bytes));
        self.bring_home(b, &hosts, xs, (from, bytes));
        if !written {
            b.ins(&Instruction::Drop);
            return Ok(());
        }
        b.ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(from))
            .ins(&Instruction::I64Const(1))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::LocalSet(bytes));
        self.ask(b, &hosts, Asked::Drop, None, (from, bytes));
        b.ins(&Instruction::Drop).ins(&Instruction::End);
        Ok(())
    }

    /// Pushes whether the array at the local `xs`, whose elements are `elem`, may be module state
    /// that other code writes while the program waits. One inside an element of the state counts
    /// wherever it is; one that the state holds by itself or in a record is found by its address.
    fn is_state(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        xs: u32,
        elem: &Type,
        line: usize,
    ) -> Result<(), String> {
        use vyrn_frontend::core::Place as At;
        let cx = self.cx;
        let elem = cx.resolve(elem);
        let (mut alone, mut inside) = (Vec::new(), Vec::new());
        let read = (cx.device_state).get_or_init(|| cx.world.device_state());
        for g in (cx.program.globals.iter()).filter(|g| g.mutable && read.contains(g.name.as_str()))
        {
            let Some((_, ty)) = cx.globals.get(&g.name) else {
                continue;
            };
            for (path, leaf) in vyrn_lower::verdict::leaves(ty, cx.types) {
                let leaf = cx.resolve(&leaf);
                match leaf.array_of() {
                    Some(of) => {
                        alone.push((g.name.clone(), path));
                        inside.push(of.clone());
                    }
                    None => inside.push(leaf),
                }
            }
        }
        let mut seen = vyrn_frontend::hash::QuickSet::default();
        while let Some(t) = inside.pop() {
            let t = cx.resolve(&t);
            if t.array_of().is_some_and(|of| cx.resolve(of) == elem) {
                b.ins(&Instruction::I32Const(1));
                return Ok(());
            }
            if seen.insert(t.clone()) {
                inside.extend(t.children().cloned());
            }
        }
        b.ins(&Instruction::I32Const(0));
        for (name, path) in alone {
            let at = (path.iter()).fold(At::Global(name), |p, f| At::Field(Box::new(p), f.clone()));
            // The turns of a loop have no body of their own to read it in.
            let (ty, off) = self.core_addr(m, b, &at, line)?;
            b.ins(&cx.load(&ty, off.unwrap_or(0)))
                .ins(&Instruction::LocalGet(xs))
                .addr_eq()
                .ins(&Instruction::I32Or);
        }
        Ok(())
    }

    /// The index of the library's function `t` that hosts a device.
    fn device_host(&self, t: Option<&Target>) -> Result<u32, String> {
        match t {
            Some(Target::Fn(host)) => self.host_index(host),
            _ => Err("a device's host is a function by its name".into()),
        }
    }

    fn host_index(&self, host: &str) -> Result<u32, String> {
        match self.cx.sigs.get(host) {
            Some(sig) => Ok(sig.index),
            None => internal(&format!("a device's host and no `{host}`"), 0),
        }
    }

    /// The hosts of every device the program may use; none where nothing here calls C.
    fn device_hosts(&self) -> Result<Vec<u32>, String> {
        if !self.cx.device_code {
            return Ok(Vec::new());
        }
        (self.cx.devices().hosts())
            .map(|h| self.host_index(h))
            .collect()
    }

    /// A [`WORK_HEAD`] table with room for `spans` spans, as an `Array<Int64>` in the frame: its
    /// address and that of its first word.
    fn work(&mut self, b: &mut Frame, asked: Asked, spans: u32) -> (u32, u32) {
        let size = WORK_HEAD + WORK_SPAN * spans;
        let block = b.alloc(arr_data_at() + 8 * size, 8);
        for off in [arr_len(), arr_cap()] {
            b.slot(block)
                .ins(&Instruction::I64Const(size.into()))
                .ins(&Instruction::I64Store(at(off)));
        }
        let words = block + arr_data_at();
        let number = STATICS_LIMIT + memory_number(self.cx.width);
        table_word(b, words, 0, |b| {
            b.slot(words).i64_of_addr();
        });
        for (k, v) in [(1, asked as i64), (7, number.into())] {
            table_word(b, words, k, |b| {
                b.ins(&Instruction::I64Const(v));
            });
        }
        (block, words)
    }

    /// Asks each of `hosts` about the two words the locals `pair` hold, until one says yes, and
    /// pushes whether one did. A [`Asked::Drop`] goes to all. Only a [`Asked::Send`] names a
    /// `device`: an array is known by where it is.
    ///
    /// A memory with no number has no array on a device, so only a [`Asked::Send`] asks for one.
    /// It is the memory of a thread of `std/parallel` that ran no kernel.
    fn ask(
        &mut self,
        b: &mut Frame,
        hosts: &[u32],
        asked: Asked,
        device: Option<u32>,
        pair: (u32, u32),
    ) {
        let may_hold = !matches!(asked, Asked::Send);
        if may_hold {
            b.addr(STATICS_LIMIT + memory_number(self.cx.width))
                .ins(&Instruction::I32Load(word_at(0)))
                .ins(&Instruction::If(BlockType::Result(ValType::I32)));
        }
        let (block, words) = self.work(b, asked, 1);
        for (k, l) in [
            (2, device),
            (3, None),
            (4, None),
            (5, None),
            (6, None),
            (WORK_HEAD, Some(pair.0)),
            (WORK_HEAD + 1, Some(pair.1)),
            (WORK_HEAD + 2, None),
        ] {
            table_word(b, words, k, |b| {
                b.ins(&match l {
                    Some(l) => Instruction::LocalGet(l),
                    None => Instruction::I64Const(0),
                });
            });
        }
        for (i, host) in hosts.iter().enumerate() {
            let more = i > 0 && !matches!(asked, Asked::Drop);
            match (i, more) {
                (0, _) => {}
                (_, true) => {
                    b.ins(&Instruction::If(BlockType::Result(ValType::I32)))
                        .ins(&Instruction::I32Const(1))
                        .ins(&Instruction::Else);
                }
                (_, false) => {
                    b.ins(&Instruction::Drop);
                }
            }
            b.slot(block).ins(&Instruction::Call(*host));
            if more {
                b.ins(&Instruction::End);
            }
        }
        if may_hold {
            b.ins(&Instruction::Else)
                .ins(&Instruction::I32Const(0))
                .ins(&Instruction::End);
        }
    }

    /// Leaves what a translator makes of a function's checked code, as an array of its own.
    fn translated(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        targets: &[Target],
        solved: &[(String, Bound)],
    ) -> Result<Type, String> {
        let [f, Target::Fn(with)] = targets else {
            return Err("`translated` takes a function and a translator by its name".into());
        };
        let cx = self.cx;
        let Some(returns) = (solved.iter().find(|(p, _)| p == "R")).and_then(|(_, t)| t.ty())
        else {
            return Err("`translated` of a function with no known result".into());
        };
        let given = vyrn_lower::sends::given(solved).map(|t| cx.sub(t).into_owned());
        let returns = cx.sub(returns).into_owned();
        let given = crate::fncode::given(given.as_ref(), &cx.types)?;
        let code = crate::fncode::called(cx.program, &cx.world, &cx.erased, f, &returns, given)?;
        let of = Arc::new((with.clone(), code));
        let bytes = Type::array(Type::IntN {
            bits: 8,
            signed: false,
        });
        let (len, out) = (b.addr_local(), b.addr_local());
        b.hole(m.hole(Const::TranslatedSize(of.clone())).0)
            .ins(&Instruction::LocalTee(len))
            .i64_of_addr()
            .ins(&Instruction::I64Const(arr_data_at().into()))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::Call(cx.rt.malloc))
            .ins(&Instruction::LocalSet(out));
        for off in [arr_len(), arr_cap()] {
            b.ins(&Instruction::LocalGet(out))
                .ins(&Instruction::LocalGet(len))
                .i64_of_addr()
                .ins(&Instruction::I64Store(at(off)));
        }
        arr_data(b, out);
        b.hole(m.hole(Const::Translated(of)).0)
            .ins(&Instruction::LocalGet(len))
            .ins(&Instruction::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            })
            .ins(&Instruction::LocalGet(out));
        Ok(bytes)
    }

    /// `std/bytes`'s `numberAt(b, at)`: one load at the address of byte `at`, of the size of
    /// the result type and of no alignment.
    fn number_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        args: &[(Val, Capability)],
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let ty = ret.map(|t| self.cx.resolve(t));
        let Some((ty, (bits, _))) =
            ty.and_then(|t| Some((t.clone(), vyrn_frontend::validate::width(&t)?)))
        else {
            return internal("a load of no integer", line);
        };
        self.core_arg(m, b, "a load", args, 0, None, line)?;
        self.core_arg(m, b, "a load", args, 1, Some(&Type::Int), line)?;
        let at = mem_arg(arr_data_at(), 0);
        b.addr_of_i64().addr_add().ins(&match bits {
            8 => Instruction::I32Load8U(at),
            16 => Instruction::I32Load16U(at),
            32 => Instruction::I32Load(at),
            64 => Instruction::I64Load(at),
            _ => return unsupported(&format!("a load of `{ty}`"), line),
        });
        Ok(ty)
    }

    /// `std/gpu`'s `runLanes(n, device, how, f, code, host)`: an `Array` with room for `n` results, filled by a
    /// GPU's lanes 0 to `n` of the module `code`, or empty where none ran them or a lane failed a
    /// check. With `keep` the results stay on the GPU, and the array is away
    /// ([`Fn_::away_op`]). `f`'s captures follow `code` in `args`, and
    /// `host` is the library's function that runs the lanes.
    fn run_lanes(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        targets: &[Target],
        args: &[(Val, Capability)],
        ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let Some(aty) = ret.map(|t| self.cx.sub(t).into_owned()) else {
            return internal("a kernel run the checker did not type", line);
        };
        let Some(of) = self.cx.resolve(&aty).into_array() else {
            return internal("a kernel run of no array", line);
        };
        let (size, head) = (self.stride(&of, line)?, arr_data_at());
        self.core_arg(m, b, "a kernel run", args, 0, Some(&Type::Int), line)?;
        let (n, out) = (b.local(ValType::I64), b.addr_local());
        let (how, away) = (b.local(ValType::I32), b.local(ValType::I32));
        let (device, ran) = (b.local(ValType::I64), b.local(ValType::I32));
        b.ins(&Instruction::LocalSet(n));
        self.core_arg(m, b, "a kernel run", args, 1, Some(&Type::Int), line)?;
        b.ins(&Instruction::LocalSet(device));
        self.core_arg(m, b, "a kernel run", args, 2, Some(&INT32), line)?;
        b.ins(&Instruction::LocalTee(how))
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::I32Ne)
            .ins(&Instruction::LocalSet(away))
            .ins(&Instruction::LocalGet(n))
            .ins(&Instruction::I64Const(size.into()))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::I64Const(head.into()))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::Call(self.cx.rt.malloc))
            .ins(&Instruction::LocalSet(out));
        let cx = self.cx;
        let module = b.addr_local();
        self.core_arg(m, b, "a kernel run", args, 3, None, line)?;
        b.ins(&Instruction::LocalSet(module));
        let mut captures = Vec::new();
        for (v, _) in args.get(4..).unwrap_or_default() {
            let ty = cx.sub(&self.core_ty(v, &Type::Int)).into_owned();
            for (path, leaf) in vyrn_lower::verdict::captured(&ty, cx.types, &|_| false) {
                captures.push((v, path, leaf));
            }
        }
        let types: Vec<Type> = captures.iter().map(|(_, _, t)| t.clone()).collect();
        let host = self.device_host(targets.get(1))?;
        self.kernel(
            m,
            b,
            host,
            &|_, b| {
                arr_data(b, module);
                arr_length(b, module);
                b.addr_of_i64();
            },
            &types,
            Some((out, size, SPAN_RESULTS | self.span_parts(&of))),
            n,
            line,
            &mut |f, m, b, i| {
                let (v, path, t) = &captures[i];
                f.leaf(m, b, v, path, t, line)
            },
            &|_, _| 0,
            &|b| _ = b.ins(&Instruction::LocalGet(device)),
            &|b| {
                b.ins(&Instruction::LocalGet(how))
                    .ins(&Instruction::I64ExtendI32U);
            },
        )?;
        b.ins(&Instruction::LocalSet(ran));
        // The length is `n` where the results are here, and the capacity `-n` where they are away.
        b.ins(&Instruction::LocalGet(out))
            .ins(&Instruction::LocalGet(n))
            .ins(&Instruction::I64Const(0))
            .ins(&Instruction::LocalGet(ran))
            .ins(&Instruction::LocalGet(away))
            .ins(&Instruction::I32GtU)
            .ins(&Instruction::Select)
            .ins(&Instruction::I64Store(at(arr_len())))
            .ins(&Instruction::LocalGet(out))
            .ins(&Instruction::I64Const(0))
            .ins(&Instruction::LocalGet(n))
            .ins(&Instruction::I64Sub)
            .ins(&Instruction::LocalGet(n))
            .ins(&Instruction::LocalGet(ran))
            .ins(&Instruction::LocalGet(away))
            .ins(&Instruction::I32And)
            .ins(&Instruction::Select)
            .ins(&Instruction::I64Store(at(arr_cap())))
            .ins(&Instruction::LocalGet(out));
        Ok(aty)
    }

    /// What the role of a span says of elements of `elem`: [`SPAN_PARTS`] or nothing.
    fn span_parts(&self, elem: &Type) -> i32 {
        match vyrn_lower::verdict::cells(elem, self.cx.types).len() {
            0 | 1 => 0,
            _ => SPAN_PARTS,
        }
    }

    /// Runs the kernel `code` over `n` lanes on the device of `host`, and pushes whether it ran
    /// and no lane failed. `push` pushes the capture of an index of `types`, `role` says what the
    /// kernel does with it if it is an array of so many bytes an element, and `device` and
    /// `how` push those words of the table. The results of a kernel that answers any go to the
    /// array of `results`, by their size and with that role.
    #[allow(clippy::too_many_arguments)]
    fn kernel(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        host: u32,
        code: &dyn Fn(&mut Log, &mut Frame),
        types: &[Type],
        results: Option<(u32, u32, i32)>,
        n: u32,
        line: usize,
        push: &mut dyn FnMut(&mut Self, &mut Log, &mut Frame, usize) -> Result<(), String>,
        role: &dyn Fn(usize, u32) -> i32,
        device: &dyn Fn(&mut Frame),
        how: &dyn Fn(&mut Frame),
    ) -> Result<(), String> {
        if !self.cx.device_code {
            code(m, b);
            b.ins(&Instruction::Drop)
                .ins(&Instruction::Drop)
                .ins(&Instruction::I32Const(0));
            return Ok(());
        }
        // The spans: the slots, the results, then each array. The first lane is 0, and no lane
        // has failed: the last two slots are for the text a failed check prints and its number.
        let slots = b.alloc(8 * (types.len() as u32 + 4), 8);
        let arrays = types.iter().filter(|t| self.cx.resolve(t).is_seq()).count() as u32;
        let (work, words) = self.work(b, Asked::Run, 1 + u32::from(results.is_some()) + arrays);
        let spans = words + 8 * WORK_HEAD;
        let word = |b: &mut Frame, off: u32, v: &dyn Fn(&mut Frame)| {
            b.slot(off);
            v(b);
            b.ins(&Instruction::I64Store(at(0)));
        };
        let mut bound = 1 + u32::from(results.is_some());
        let mut changed = Vec::new();
        for (i, t) in types.iter().enumerate() {
            let slot = slots + 8 * i as u32;
            // The kernel takes every sequence ([`crate::fncode`]), and each keeps its elements
            // elsewhere.
            if self.cx.resolve(t).is_seq() {
                push(self, m, b, i)?;
                let w = self.walk(b, t, line)?;
                // One a device holds has a length only here.
                if self.cx.resolve(t).array_of().is_some() {
                    arr_count(b, w.data);
                    b.ins(&Instruction::LocalSet(w.len));
                }
                word(b, slot, &|b| _ = b.ins(&Instruction::LocalGet(w.len)));
                let span = spans + 8 * WORK_SPAN * bound;
                word(b, span, &|b| {
                    b.ins(&Instruction::LocalGet(w.data))
                        .offset(w.skip)
                        .i64_of_addr();
                });
                word(b, span + 8, &|b| {
                    b.ins(&Instruction::LocalGet(w.len))
                        .ins(&Instruction::I64Const(w.stride.into()))
                        .ins(&Instruction::I64Mul);
                });
                let is = match role(i, w.stride) {
                    0 => 0,
                    is => is | self.span_parts(&w.elem),
                };
                if is != 0 && self.cx.resolve(t).array_of().is_some() {
                    changed.push((w.data, span + 16));
                }
                let loose = b.local(ValType::I32);
                match self.cx.resolve(t).array_of() {
                    Some(of) => self.is_state(m, b, w.data, &of.clone(), line)?,
                    None => _ = b.ins(&Instruction::I32Const(1)),
                }
                b.ins(&Instruction::LocalSet(loose));
                word(b, span + 16, &|b| {
                    b.ins(&Instruction::LocalGet(loose))
                        .ins(&Instruction::I64ExtendI32U)
                        .ins(&Instruction::I64Const(SPAN_LOOSE))
                        .ins(&Instruction::I64Shl)
                        .ins(&Instruction::I64Const(is.into()))
                        .ins(&Instruction::I64Or);
                });
                bound += 1;
                continue;
            }
            b.slot(slot);
            push(self, m, b, i)?;
            // A `Bool` or a narrow integer rides an `i32`, which the slot holds.
            b.ins(&match self.cx.repr(t, line)?.val(self.cx.width) {
                Some(ValType::I32) => Instruction::I32Store(word_at(0)),
                Some(ValType::I64) => Instruction::I64Store(at(0)),
                Some(ValType::F32) => Instruction::F32Store(word_at(0)),
                _ => return internal("a kernel's capture of no scalar", line),
            });
        }
        let lane = slots + 8 * types.len() as u32;
        word(b, lane, &|b| _ = b.ins(&Instruction::I64Const(0)));
        word(b, lane + 8, &|b| _ = b.ins(&Instruction::LocalGet(n)));
        word(b, lane + 16, &|b| _ = b.ins(&Instruction::I64Const(0)));
        word(b, lane + 24, &|b| _ = b.ins(&Instruction::I64Const(0)));
        word(b, spans, &|b| _ = b.slot(slots).i64_of_addr());
        word(b, spans + 8, &|b| {
            b.ins(&Instruction::I64Const(8 * (types.len() as i64 + 4)));
        });
        word(b, spans + 16, &|b| _ = b.ins(&Instruction::I64Const(0)));
        if let Some((out, size, is)) = results {
            let span = spans + 8 * WORK_SPAN;
            word(b, span, &|b| {
                arr_data(b, out);
                b.i64_of_addr();
            });
            word(b, span + 8, &|b| {
                b.ins(&Instruction::LocalGet(n))
                    .ins(&Instruction::I64Const(size.into()))
                    .ins(&Instruction::I64Mul);
            });
            word(b, span + 16, &|b| {
                b.ins(&Instruction::I64Const(is.into()));
            });
        }
        let (code_at, size) = (b.addr_local(), b.addr_local());
        code(m, b);
        b.ins(&Instruction::LocalSet(size))
            .ins(&Instruction::LocalSet(code_at));
        word(b, words + 16, device);
        word(b, words + 24, &|b| _ = b.ins(&Instruction::LocalGet(n)));
        word(b, words + 32, how);
        for (off, l) in [(40, code_at), (48, size)] {
            word(b, words + off, &|b| {
                b.ins(&Instruction::LocalGet(l)).i64_of_addr();
            });
        }
        b.slot(work).ins(&Instruction::Call(host));
        for (xs, role) in changed {
            let n = b.local(ValType::I64);
            let is = |b: &mut Frame, bits: i64| {
                b.slot(role)
                    .ins(&Instruction::I64Load(at(0)))
                    .ins(&Instruction::I64Const(bits))
                    .ins(&Instruction::I64And)
                    .ins(&Instruction::I64Eqz);
            };
            is(b, SPAN_STAYS | SPAN_HERE);
            b.ins(&Instruction::I32Eqz)
                .ins(&Instruction::If(BlockType::Empty));
            arr_count(b, xs);
            b.ins(&Instruction::LocalSet(n))
                .ins(&Instruction::LocalGet(xs))
                .ins(&Instruction::LocalGet(n))
                .ins(&Instruction::I64Const(0));
            is(b, SPAN_STAYS);
            b.ins(&Instruction::Select)
                .ins(&Instruction::I64Store(at(arr_len())))
                .ins(&Instruction::LocalGet(xs))
                .ins(&Instruction::LocalGet(n))
                .ins(&Instruction::I64Const(0))
                .ins(&Instruction::LocalGet(n))
                .ins(&Instruction::I64Sub);
            is(b, SPAN_STAYS);
            b.ins(&Instruction::Select)
                .ins(&Instruction::I64Store(at(arr_cap())))
                .ins(&Instruction::End);
        }
        b.slot(lane + 16)
            .ins(&Instruction::I32Load(word_at(0)))
            .ins(&Instruction::I32GtU);
        Ok(())
    }

    /// [`Fn_::core_call`] with every argument a value.
    fn core_call_vals(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
        args: &[(Val, vyrn_frontend::ast::Capability)],
        ret: Option<&Type>,
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        let body = self.body();
        // A `std/runtime/memory` intrinsic is its instructions, never a call; [`mem_ins`] holds the table.
        if let Some(&(prim, decl)) = self.cx.mem.get(callee) {
            return self.core_mem(m, b, prim, decl, args, ret, line);
        }
        // Every [`Spec`] kind is answered here, so a kind added to it fails to compile
        // until this match handles it.
        match core_builtin(self.cx, callee, kind) {
            Some(Spec::Bits(from, to)) => {
                let ([(v, _)], Some(ins)) = (args, bits_ins(from, to)) else {
                    return internal(&format!("`{callee}` of other than one value"), line);
                };
                self.core_val(m, b, v, from, line)?;
                b.ins(&ins);
                return Ok(to.clone());
            }
            Some(Spec::Unary(_)) => {
                let [(v, _)] = args else {
                    return internal(&format!("`{callee}` of other than one value"), line);
                };
                let ty = self.cx.resolve(&self.core_ty(v, &Type::Int));
                let Some(ins) = unary_ins(callee, &ty) else {
                    return unsupported(&format!("`{callee}` of `{ty}`"), line);
                };
                self.core_val(m, b, v, &ty, line)?;
                for i in &ins {
                    b.ins(i);
                }
                return Ok(ty);
            }
            // `x.copy()`: the operand at its own type, then the duplication it asks for. The
            // core calls the `impl Copy` of `x`'s own type itself.
            Some(Spec::OwnType) => {
                let [(v, _)] = args else {
                    return internal("`copy` of other than one value", line);
                };
                let ty = self.core_ty(v, &Type::Int);
                self.core_val(m, b, v, &ty, line)?;
                self.copy_stack(m, b, &ty, line)?;
                return Ok(ty);
            }
            // `blackBox(v)`: a store to and a load from 16 bytes nothing else names, so clang
            // `-O2` on the native route cannot fold the measured work. Each site reserves its
            // own bytes: wasm2c forwards a global, and `data` shares identical contents.
            Some(Spec::Barrier) => {
                let [(v, _)] = args else {
                    return internal("`blackBox` of other than one value", line);
                };
                let Some(ty) = ret else {
                    return internal("a `blackBox` the checker did not type", line);
                };
                self.core_val(m, b, v, ty, line)?;
                let Some(t) = self.cx.repr(ty, line)?.val(self.cx.width) else {
                    return Ok(ty.clone());
                };
                let addr = m.reserve(16, 16);
                let tmp = self.scratch(b, t, 9);
                let (store, load) = word_ops(t);
                b.ins(&Instruction::LocalSet(tmp))
                    .hole(addr.0)
                    .ins(&Instruction::LocalGet(tmp))
                    .ins(&store)
                    .hole(addr.0)
                    .ins(&load);
                return Ok(ty.clone());
            }
            Some(Spec::Renders(ret)) => {
                let [(v, _)] = args else {
                    return internal("a rendering of other than one value", line);
                };
                let ty = self.core_ty(v, &Type::Int);
                self.core_val(m, b, v, &ty, line)?;
                match ret {
                    Type::Unit => {
                        self.print_value(b, &ty, line)?;
                        // A program that stops, or an entry that is stopped, shows what it
                        // printed before.
                        if self.cx.debug || self.cx.entry != 0 {
                            flush(b, self.cx.rt.write_all);
                        }
                    }
                    _ => self.str_value(b, &ty, line)?,
                }
                return Ok(ret.clone());
            }
            // `exit(code)`: the runtime function it names ends the program.
            Some(Spec::Traps(Some(run))) => {
                let Some(sig) = self.cx.sigs.get(*run).cloned() else {
                    return internal(&format!("`{callee}` with no `{run}`"), line);
                };
                for ((v, _), p) in args.iter().zip(&sig.params) {
                    self.core_val(m, b, v, p, line)?;
                }
                b.ins(&Instruction::Call(sig.index));
                return Ok(Type::Never);
            }
            // `panic(msg)` and `@panicAt(msg, site)`: the next row emits the `unreachable`.
            Some(Spec::Traps(None)) => {
                let [(v, _), site @ ..] = args else {
                    return unsupported("`panic` with other than one argument", line);
                };
                let at = match site {
                    [(Val::Lit(Lit::Str(at)), _)] => Some(at.as_str()),
                    _ => None,
                };
                self.panic_line(m, b, at, |s, m, b| {
                    s.core_val(m, b, v, &Type::string(), line)
                })?;
                return Ok(Type::Never);
            }
            // `xs.push(v)` and its siblings, and `m.tally(k, n)`: the call rebuilds the
            // receiver in place at its address.
            Some(Spec::Rebuilds) => {
                let [(Val::Name(x), _), rest @ ..] = args else {
                    return internal("a rebuild of no named receiver", line);
                };
                let aty = body.names[x.index()].ty.clone();
                self.core_recv(m, b, *x, &aty, line)?;
                if let ("@tally" | "@tallyBytes", [(k, _), (n, _)]) = (callee, rest) {
                    let hdr = b.addr_local();
                    b.ins(&Instruction::LocalSet(hdr));
                    return match callee {
                        "@tally" => self.map_tally(m, b, hdr, &aty, k, n, line),
                        _ => self.map_tally_bytes(m, b, hdr, &aty, k, n, line),
                    };
                }
                return self.arr_rebuild(m, b, callee, &aty, rest, line);
            }
            Some(Spec::Lanes) => {
                let span = match args {
                    [(Val::Name(x), _), (i, _), ..] => core_check(
                        &mut self.core_w,
                        line,
                        |g| matches!(g, Guard::Span(vyrn_frontend::core::Place::Name(p), v, _) if p == x && v == i),
                    )
                    .map(|c| self.row(m, b, c)),
                    _ => internal("a runtime check the core did not state", line),
                };
                return self.lanes(m, b, callee, args, span, ret, line);
            }
            // A generator host import: a quote's hole takes its tag from the type the row put
            // on its operand.
            Some(Spec::Host) => {
                return self.host(m, b, callee, args, line);
            }
            // `xs.pop()`, `xs.swapRemove(i)` and `m.remove(k)`: the call shrinks the
            // receiver in place at its address.
            Some(Spec::Removes) => {
                let [(Val::Name(x), _), rest @ ..] = args else {
                    return internal("a removal from no named receiver", line);
                };
                let aty = body.names[x.index()].ty.clone();
                let slot = b.addr_local();
                self.core_recv(m, b, *x, &aty, line)?;
                b.ins(&Instruction::LocalSet(slot));
                return self.core_remove(m, b, callee, slot, &aty, rest, line);
            }
            Some(Spec::Finds) => {
                let [(mv, _), (kv, _)] = args else {
                    return internal(&format!("`{callee}` at this arity"), line);
                };
                let mty = self.core_ty(mv, &Type::Int);
                self.core_val(m, b, mv, &mty, line)?;
                let hdr = b.addr_local();
                b.ins(&Instruction::LocalSet(hdr));
                let (idx, ..) = self.map_find(m, b, hdr, &mty, kv, line)?;
                b.ins(&Instruction::LocalGet(idx));
                // `std/map`'s `find` answers the position, or the hash a miss stored.
                if callee == "find" {
                    b.ins(&Instruction::I64ExtendI32S);
                    return Ok(Type::Int);
                }
                b.ins(&Instruction::I32Const(0));
                b.ins(&Instruction::I32GeS);
                return Ok(Type::Bool);
            }
            // Built in a slot of the call's own, which [`agg_landed`] copies into the
            // destination.
            Some(Spec::Builds) => {
                let range = match (callee, args) {
                    ("bytes" | "stringOf", [(s, _), (from, _), (to, _)]) => {
                        let c = core_check(
                            &mut self.core_w,
                            line,
                            |g| matches!(g, Guard::Range(x, y, z) if (x, y, z) == (s, from, to)),
                        )?;
                        self.row(m, b, c)
                    }
                    _ => None,
                };
                return match (callee, args) {
                    ("bytes", _) => self.bytes_of(m, b, range, args, line),
                    ("text$stringFromBytes", _) => self.string_from_bytes(m, b, args, line),
                    ("concat", [(x, _), (y, _)]) => self.concat(m, b, x, y, line),
                    ("bounded", [(v, _)]) => self.bounded(m, b, v, ret, hint, line),
                    ("heaped", [(v, _), (more, _)]) => self.heaped(m, b, v, more, line),
                    ("filled", [(v, _)]) => self.filled(m, b, v, ret, line),
                    ("stringOf", _) => self.string_of(m, b, range, args, line),
                    ("fromArray", [(v, _)]) => {
                        let aty = self.core_ty(v, &Type::Int);
                        let Some(inner) = self.cx.resolve(&aty).into_array() else {
                            return unsupported(&format!("`fromArray` of `{aty}`"), line);
                        };
                        self.core_val(m, b, v, &aty, line)?;
                        self.stream_from_array(b, &inner, line)
                    }
                    ("fromStep", [_, _, _]) => self.stream_from_step(m, b, args, line),
                    // The element type is the row's result: an address is an `Int64` and
                    // carries none.
                    ("unboxStream" | "pullAt", [(v, _)]) => {
                        let ret = ret.map(|t| self.cx.resolve(t));
                        match (callee, ret) {
                            ("unboxStream", Some(t)) if t.stream_of().is_some() => {
                                self.stream_unbox(m, b, t.stream_of().expect("a stream"), v, line)
                            }
                            ("pullAt", Some(opt)) => match ftypes::option_payload(&opt) {
                                Some(elem) => self.stream_pull_at(m, b, elem, v, line),
                                None => unsupported("a `pullAt` of no Option", line),
                            },
                            _ => internal(&format!("`{callee}` with no result type"), line),
                        }
                    }
                    ("@keys", [(v, _)]) => {
                        let mty = self.core_ty(v, &Type::Int);
                        self.core_val(m, b, v, &mty, line)?;
                        let hdr = b.addr_local();
                        b.ins(&Instruction::LocalSet(hdr));
                        self.map_keys(m, b, hdr, &mty, line)
                    }
                    _ => unsupported(&format!("`{callee}` as a built value"), line),
                };
            }
            Some(Spec::Effect(_)) => {
                // An intrinsic's arity is its declaration's, which the checker held the call to.
                let arity = vyrn_frontend::prelude::signature(callee).map(|f| f.params.len());
                if arity.is_some_and(|n| n != args.len()) {
                    return unsupported(&format!("`{callee}` with {} operands", args.len()), line);
                }
                return self.effect(m, b, callee, args, line);
            }
            // A pull binds two names, and [`Fn_::core_stmts`] emits it.
            Some(Spec::Pulls) => return internal("a pull apart from its loop head", line),
            Some(Spec::HostWait(_)) => return self.host_wait(m, b, callee, args, line),
            Some(Spec::Tasks) => return self.task_op(m, b, callee, args, hint, line),
            Some(Spec::Blocks) => return self.block_op(m, b, callee, args, ret, hint, line),
            Some(Spec::Loads) => return self.number_at(m, b, args, ret, line),
            Some(Spec::Translated) => return self.translated(m, b, targets, solved),
            Some(Spec::Translates) => {
                return Err(
                    "`translates` is known only to a `where` clause about a function".into(),
                )
            }
            Some(Spec::Kernels) => return self.run_lanes(m, b, targets, args, ret, line),
            Some(Spec::DeviceTurns) => {
                let devices = self.cx.devices();
                let [Target::Fn(with), Target::Fn(_)] = targets else {
                    return Err("`laneTurns` takes a translator and a host by their names".into());
                };
                let given = vyrn_lower::sends::given(solved).map(|t| self.cx.sub(t).into_owned());
                let Some(jobs) = devices.jobs(with, given.as_ref()) else {
                    return internal("a translator no row names", line);
                };
                // The device is in the high half of what is below 0 ([`Fn_::on_device`]).
                b.ins(&Instruction::I64Const(jobs));
                self.core_arg(m, b, "a device's turns", args, 0, Some(&Type::Int), line)?;
                b.ins(&Instruction::I64Const(1 << 32))
                    .ins(&Instruction::I64Mul)
                    .ins(&Instruction::I64Sub);
                return Ok(Type::Int);
            }
            Some(Spec::Away(op)) => return self.away_op(m, b, *op, targets, args, hint, line),
            Some(Spec::Claims) => return Ok(Type::Unit),
            Some(Spec::Joins) if std::mem::take(&mut self.core_w.append) => {
                return self.str_append(m, b, args, line);
            }
            Some(Spec::Joins) => return self.str_join(m, b, args, line),
            // The step of a task the run queue resumes: a call of the root dispatcher.
            Some(Spec::Resumes) => {
                let frame = self.cx.width.integer();
                for ((v, _), t) in args.iter().zip([&INT32, &frame]) {
                    self.core_val(m, b, v, t, line)?;
                }
                b.ins(&self.cx.wait_call(|w| w.resume));
                return Ok(frame);
            }
            // A routed builtin is a declared call, through the signature
            // [`Fn_::core_sig`] answers for the function it names.
            // A call of what a generator writes is a call of that function.
            Some(Spec::Routes(_) | Spec::Written(_)) | None => {}
        }
        // `T(v)` of a validated type: the operand at the base, then the check, which does
        // not run on a crossing the checker proved (`Callee::Proven`). A validated integer
        // built from a name checks from its row.
        if let Some(decl) = self.core_named(callee, kind) {
            let [(v, _)] = args else {
                return internal(&format!("`{callee}` at this arity"), line);
            };
            self.core_val(m, b, v, &decl.base, line)?;
            match (kind, v) {
                (Callee::Named, Val::Name(n)) if integer_rule(&decl) => {
                    self.core_scalar_check(m, b, &decl, *n, line)?
                }
                (Callee::Named, _) => {
                    let ty = Type::Named(decl.name.as_str().into());
                    self.emit_validation(m, b, &decl, &ty, line)?
                }
                _ => {}
            }
            return Ok(Type::Named(decl.name.clone().into()));
        }
        if kind.direct() && self.is_extern(callee) {
            return self.extern_call(m, b, callee, args, line);
        }
        let args: Vec<_> = args
            .iter()
            .map(|(v, c)| (Arg::Val(v.clone()), *c))
            .collect();
        self.core_user_call(m, b, callee, kind, solved, targets, &args, hint, line)
    }

    /// The signature a call of `callee` goes to and the arguments it passes: a call through a
    /// stored value calls the signature's dispatcher with the value first, and a specialization
    /// takes its arguments in its own order.
    #[allow(clippy::too_many_arguments)]
    fn call_sig<'x>(
        &mut self,
        m: &mut Log,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
        args: &'x [(Arg, vyrn_frontend::ast::Capability)],
        line: usize,
    ) -> Result<(Sig, Cow<'x, [(Arg, vyrn_frontend::ast::Capability)]>), String> {
        // A call through a stored value calls the signature's dispatcher, with the value as
        // the leading argument.
        let mut spliced = Vec::new();
        Ok(match self.core_through(kind) {
            Some((n, sig_ty)) => {
                let through =
                    std::iter::once((Arg::Val(Val::Name(n)), vyrn_frontend::ast::Capability::Read))
                        .chain(args.iter().cloned())
                        .collect();
                (self.dispatcher(m, &sig_ty, line)?, Cow::Owned(through))
            }
            None => {
                // A stored value's dispatcher is registered before the
                // instance is named, so the target carries its index.
                if let Some((.., bound)) = self.core_ho(callee, kind, solved, targets) {
                    for (t, ft) in targets.iter().zip(&bound) {
                        if matches!(t, Target::Value(_)) {
                            self.dispatcher(m, &ft.sig.params[0], line)?;
                        }
                    }
                }
                let ho = match targets {
                    [] => None,
                    _ => self.core_ho(callee, kind, solved, targets),
                };
                let sig = match (ho, self.core_instance(callee, kind, solved)) {
                    (Some((f, targs, subst, bound)), _) => {
                        let types = f.params.iter().map(|p| &p.ty);
                        let Some(ordered) = vyrn_lower::core::in_order(types, targets, args) else {
                            return internal("a core call this walk does not read", line);
                        };
                        spliced = ordered;
                        self.cx.specialize(m, f, targs, subst, bound)?
                    }
                    (None, Some((f, targs, subst))) => self.cx.instantiate(m, f, targs, subst)?,
                    (None, None) => match self.core_sig(callee, kind, solved, targets) {
                        Some(sig) => self.placed_sig(callee, sig),
                        None if self.cx.skipped.contains(callee) => {
                            return unsupported(&format!("the call `{callee}`"), line);
                        }
                        None => return internal("a core call this walk does not read", line),
                    },
                };
                (
                    sig,
                    if spliced.is_empty() {
                        Cow::Borrowed(args)
                    } else {
                        Cow::Owned(spliced)
                    },
                )
            }
        })
    }

    /// `sig`, the signature of `callee`, or that of `std/allocators`' function in its stead: in a
    /// program that links the module, the runtime's `malloc` and `free` are the heap under its
    /// `allocate` and `release`, which alone call them. So does a runtime function whose block
    /// outlives every region ([`HEAP_KEEPERS`]).
    fn placed_sig(&self, callee: &str, sig: Sig) -> Sig {
        let stead = match callee {
            HEAP_MALLOC => PLACES_ALLOCATE,
            HEAP_FREE => PLACES_RELEASE,
            _ => return sig,
        };
        match self.cx.sigs.get(stead) {
            Some(placed)
                if !self.owner.starts_with(PLACES_PREFIX)
                    && !HEAP_KEEPERS.contains(&self.owner.as_str()) =>
            {
                placed.clone()
            }
            _ => sig,
        }
    }

    /// Calls a declared function. A place argument ([`Arg`]) crosses as its address, as a
    /// layout name does.
    #[allow(clippy::too_many_arguments)]
    fn core_user_call(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
        args: &[(Arg, vyrn_frontend::ast::Capability)],
        hint: Option<(Dest, Type)>,
        line: usize,
    ) -> Result<Type, String> {
        let (sig, args) = self.call_sig(m, callee, kind, solved, targets, args, line)?;
        let args = &args[..];
        // An awaited call waits only through a callee whose frame waits, a waiting type's
        // dispatcher included. Into any other frame it is a plain call, which finishes at its
        // start: its point is never suspended at.
        let awaited = self.awaiting.take();
        let site = match (awaited, sig.waits) {
            (Some((k, c)), true) => Some((self.await_open(b, line)?, k, c)),
            (None, true) => {
                return internal("a call into a waiting frame with no `await`", line);
            }
            _ => None,
        };
        // The callee reads a `consume` argument at its address until it returns.
        let hint = hint.filter(|(d, _)| self.dest_apart(*d, &sig, args));
        let dest = self.out_ptr(b, &sig, hint);
        // An audit hook and its operands are the instrument's, not the program's.
        let hook = vyrn_frontend::loader::audit_hook(callee).then(|| b.here());
        let mut spilled = Vec::new();
        for (i, ((a, c), p)) in args.iter().zip(&sig.params).enumerate() {
            // `x = f(x)` passes `x`'s own storage as the destination ([`Fn_::core_back`]).
            let home = match (a, dest) {
                (Arg::Val(Val::Name(x)), Some((d, _))) => {
                    (self.core_place(*x)).is_some_and(|(pl, _)| d.holds(pl))
                }
                _ => false,
            };
            self.moved_in(b, &sig, dest, i, home, |s, b| {
                match (a, c) {
                    (Arg::Val(Val::Name(n)), vyrn_frontend::ast::Capability::Modify)
                        if !matches!(s.cx.repr(p, line)?, Repr::Agg(_)) =>
                    {
                        let Some((Place::Local(l), ty)) = s.core_place(*n) else {
                            return internal("a `modify` argument with no local", line);
                        };
                        spilled.push(s.spill(b, l, &ty, line)?);
                    }
                    (Arg::Val(v), _) => {
                        s.core_val(m, b, v, p, line)?;
                        // A Unit parameter's unread word ([`Cx::wasm_sig`]).
                        if s.core_unit(p) {
                            b.ins(&Instruction::I32Const(0));
                        }
                    }
                    (Arg::Place(pl), _) => {
                        let (_, off) = s.core_addr(m, b, pl, line)?;
                        s.core_step(b, off);
                    }
                }
                Ok(())
            })?;
        }
        match site {
            None => {
                b.ins(&Instruction::Call(sig.index));
            }
            Some((r, k, cancel)) => {
                let (params, mut results) = self.cx.wasm_sig(&sig, line)?;
                results.pop();
                let index = sig.index;
                b.addr(0).ins(&Instruction::Call(index));
                self.await_close(m, b, r, k, cancel, &results, &spilled, |b, st| {
                    for t in &params[..params.len() - 1] {
                        b.ins(&zero(*t));
                    }
                    b.ins(&Instruction::LocalGet(st));
                    b.ins(&Instruction::Call(index));
                })?;
            }
        }
        if let Some(at) = hook {
            b.instrument_since(at);
        }
        reload(b, &spilled);
        self.out_ptr_back(b, &sig, dest);
        Ok(sig.ret_ty)
    }

    /// Reads a place: the address from [`Fn_::core_addr`], then one scalar load at the
    /// value's type with the offset folded into the access. A place is never copied to
    /// read a field of it.
    ///
    /// A take reads the same address. The driver places the hole and its release, so a
    /// body holding one stands down at [`Fn_::core_walkable`].
    fn core_read(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        p: &vyrn_frontend::core::Place,
        line: usize,
    ) -> Result<Type, String> {
        let body = self.body();
        // A scalar name lives in a wasm local and has no address, so the read is the local.
        if let vyrn_frontend::core::Place::Name(n) = p {
            let ty = body.names[n.index()].ty.clone();
            self.core_val(m, b, &Val::Name(*n), &ty, line)?;
            return Ok(ty);
        }
        // A length is a header read ([`Fn_::length_of`]) of the base's value: an address
        // for a layout, the pointer for a String.
        if let vyrn_frontend::core::Place::Field(base, f) = p {
            if let vyrn_frontend::core::Place::Name(n) = &**base {
                if let Some((Place::Words(first), ty)) = self.core_place(*n) {
                    return self.core_word_field(b, first, &ty, f, line);
                }
            }
            if let Some(walk) =
                core_header(&self.core_w, base).filter(|_| vyrn_frontend::prelude::is_length(f))
            {
                b.ins(&Instruction::LocalGet(walk.len));
                return Ok(Type::Int);
            }
            if let Some(bty) = self
                .core_place_ty(base)
                .filter(|t| length_ty(f, &self.cx.resolved(t)).is_some())
            {
                if let Repr::Agg(_) = self.cx.repr(&bty, line)? {
                    let (_, off) = self.core_addr(m, b, base, line)?;
                    self.core_step(b, off);
                } else {
                    self.core_read(m, b, base, line)?;
                }
                return self
                    .length_of(b, &bty, f, line)?
                    .ok_or_else(|| defect("a length of no container", line));
            }
        }
        let (ty, off) = self.core_addr(m, b, p, line)?;
        match self.cx.repr(&ty, line)? {
            Repr::Scalar(_) => b.ins(&self.cx.load(&ty, off.unwrap_or(0))),
            // No bytes to load: the address goes unread.
            Repr::Unit => b.ins(&Instruction::Drop),
            Repr::Agg(_) => return internal("a read of a place this walk does not load", line),
        };
        Ok(ty)
    }

    /// A removal from the receiver of type `aty` whose address is in `slot`.
    fn core_remove(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        callee: &str,
        slot: u32,
        aty: &Type,
        rest: &[(Val, vyrn_frontend::ast::Capability)],
        line: usize,
    ) -> Result<Type, String> {
        match (callee, rest) {
            ("@pop", []) => self.pop_at(b, slot, aty, line),
            ("@swapRemove", [(i, _)]) => {
                let row = core_check(
                    &mut self.core_w,
                    line,
                    |g| matches!(g, Guard::Index(_, v) if v == i),
                )?;
                let row = self.row(m, b, row);
                self.swap_remove_at(m, b, slot, aty, row, i, line)
            }
            ("@replace", [(i, _), (v, _)]) => {
                let row = core_check(
                    &mut self.core_w,
                    line,
                    |g| matches!(g, Guard::Index(_, x) if x == i),
                )?;
                let row = self.row(m, b, row);
                self.replace_at(m, b, slot, aty, row, i, v, line)
            }
            ("@remove", [(k, _)]) => self.map_remove(m, b, slot, aty, k, line),
            ("insert", [(miss, _), (k, _), (v, _)]) => {
                self.map_insert(m, b, slot, aty, miss, k, v, line)
            }
            _ => internal(&format!("`{callee}` at this arity"), line),
        }
    }

    /// Pushes a place's address and returns its type and the offset the load still owes.
    /// `Some(off)` is a field step: a scalar load folds `off` into its access, an aggregate
    /// step adds it ([`Fn_::core_step`]). `None` means the address is the place's own.
    fn core_addr(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        p: &vyrn_frontend::core::Place,
        line: usize,
    ) -> Result<(Type, Option<u32>), String> {
        use vyrn_frontend::core::Place as At;
        match p {
            At::Name(n) => {
                let Some((place, ty)) = self.core_place(*n) else {
                    return internal("a core place with no storage", line);
                };
                match place {
                    // An aggregate in a local holds its address.
                    Place::Local(l) => {
                        b.ins(&Instruction::LocalGet(l));
                    }
                    other => {
                        if other.addr(b, 0).is_none() {
                            return unsupported("the address of a scalar local", line);
                        }
                    }
                }
                Ok((ty, None))
            }
            // Module state is storage at a fixed address.
            At::Global(name) => {
                let (place, ty) = self.global(name, line)?;
                let Place::Static(at) = place else {
                    return internal("module state that is not static", line);
                };
                b.addr(at);
                Ok((ty, None))
            }
            // Nested field steps sum into one offset.
            At::Field(base, f) => {
                let (bty, off) = self.core_addr(m, b, base, line)?;
                let (at, fty) = self.field_of(&bty, f, line)?;
                Ok((thunk_of(fty), Some(off.unwrap_or(0) + at)))
            }
            // The header read, the bounds check, and one stride multiply. A String is walked
            // from its pointer, which is its value. Its element is a `UInt8`, where the walk
            // hands a `for` the byte widened.
            At::Elem(base, i) => {
                let walk = self.core_seq(m, b, base, line)?;
                let column = match &**base {
                    At::Field(of, f) => self.core_column(of, f, line)?.is_some(),
                    _ => false,
                };
                let row = match column {
                    true => None,
                    false => {
                        let row = core_check(
                            &mut self.core_w,
                            line,
                            |g| matches!(g, Guard::Index(p, v) if p == &**base && v == i),
                        )?;
                        self.row(m, b, row)
                    }
                };
                self.core_val(m, b, i, &Type::Int, line)?;
                let ix = b.local(ValType::I64);
                b.ins(&Instruction::LocalSet(ix));
                if let Some(row) = row {
                    self.bounds_check(m, b, &walk, ix, &row);
                }
                self.elem_base(b, &walk, ix);
                let byte = Type::IntN {
                    bits: 8,
                    signed: false,
                };
                let off = (walk.skip != 0).then_some(walk.skip);
                Ok((if walk.byte { byte } else { walk.elem }, off))
            }
            // A key has no address; the aggregate `let` arm of [`Fn_::core_stmts`] emits its
            // lookup.
            At::Key(..) => unsupported("a read of a key", line),
        }
    }

    /// The parts of the indexed place `base`: a header a loop holds in locals, or one read
    /// here.
    fn core_seq(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        base: &vyrn_frontend::core::Place,
        line: usize,
    ) -> Result<Walk, String> {
        if let Some(walk) = core_header(&self.core_w, base) {
            return Ok(walk);
        }
        // A column of a built-in type: its elements, with no header before them. Only the
        // type's home names one, at a position it knows, so no test reads the length.
        if let vyrn_frontend::core::Place::Field(of, f) = base {
            if let Some((elem, field)) = self.core_column(of, f, line)? {
                let (_, off) = self.core_addr(m, b, of, line)?;
                let data = b.addr_local();
                b.load_addr(off.unwrap_or(0) + field);
                b.ins(&Instruction::LocalSet(data));
                return Ok(Walk {
                    data,
                    skip: 0,
                    len: b.local(ValType::I64),
                    stride: self.stride(&elem, line)?,
                    elem,
                    byte: false,
                    holes: None,
                });
            }
        }
        let ty = match self.core_place_ty(base) {
            Some(t) if self.cx.represented(&t).array_of().is_some() => {
                self.core_read(m, b, base, line)?
            }
            _ => {
                let (ty, off) = self.core_addr(m, b, base, line)?;
                self.core_step(b, off);
                ty
            }
        };
        self.walk(b, &ty, line)
    }

    /// The type of the elements of the column `f` of the value at `of`
    /// ([`vyrn_frontend::prelude::column`]), and the offset of the field that holds its
    /// address.
    fn core_column(
        &self,
        of: &vyrn_frontend::core::Place,
        f: &str,
        line: usize,
    ) -> Result<Option<(Type, u32)>, String> {
        let Some(ty) = self.core_place_ty(of) else {
            return Ok(None);
        };
        let ty = self.cx.resolved(&ty);
        let Some(elem) = vyrn_frontend::prelude::column(&ty, f) else {
            return Ok(None);
        };
        let (_, names, _) = (vyrn_frontend::prelude::layouts::NAMED.iter())
            .find(|(t, ..)| matches!(&*ty, Type::App(Head::Intrinsic(h), _) if h.name() == *t))
            .ok_or_else(|| defect("a column of a type with no layout", line))?;
        let at = names.iter().position(|n| *n == f).unwrap_or(0);
        Ok(Some((elem.clone(), self.cx.layout(&ty, line)?.fields[at])))
    }

    /// Adds a field step's offset to the address on the stack. An aggregate field needs
    /// it; a scalar load folds it.
    fn core_step(&self, b: &mut Frame, off: Option<u32>) {
        if let Some(off) = off {
            b.addr(off);
            b.addr_add();
        }
    }

    /// The type of a place, without emitting it; asks what [`Fn_::core_addr`] walks.
    fn core_place_ty(&self, p: &vyrn_frontend::core::Place) -> Option<Type> {
        let body = self.body();
        use vyrn_frontend::core::Place as At;
        match p {
            At::Name(n) => Some(body.names[n.index()].ty.clone()),
            At::Global(name) => {
                let (place, ty) = self.global(name, 0).ok()?;
                matches!(place, Place::Static(_)).then_some(ty)
            }
            At::Field(base, f) => {
                let bty = self.core_place_ty(base)?;
                if let Some(t) = vyrn_frontend::prelude::column(&self.cx.resolved(&bty), f) {
                    return Some(Type::array(t.clone()));
                }
                if let Some(t) = length_ty(f, &self.cx.resolved(&bty)) {
                    return Some(t);
                }
                Some(thunk_of(self.field_of(&bty, f, 0).ok()?.1))
            }
            At::Elem(base, _) => self
                .cx
                .represented(&self.core_place_ty(base)?)
                .nth()
                .cloned(),
            At::Key(..) => None,
        }
    }

    /// Whether `n` is a header a loop walks: a borrow of an array, a small array or a map
    /// that a `for` binds, or that a `while` indexes and never rebuilds.
    fn core_walked(&self, n: Name) -> bool {
        let body = self.body();
        let info = &body.names[n.index()];
        info.walked.is_some()
            && info.borrow
            && matches!(
                self.cx.represented(&info.ty),
                Type::App(Head::Intrinsic(Intrinsic::Array), _)
                    | Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _)
                    | Type::App(Head::Intrinsic(Intrinsic::Map), _)
            )
    }

    /// The place a layout name holds the address of, or `None` where the program can
    /// observe the copy.
    ///
    /// A place is never copied to read it, so a borrow bound by a read of a layout is that
    /// place for the read's extent. The kernel ends a borrow at every store, take and drop
    /// of the place, and refuses a read after one; a minted name that owns no heap is no
    /// borrow to it, so this function ends the alias at those rows itself.
    ///
    /// A layout that owns no heap is a borrow only where the core minted the name (a `for`
    /// head, a scrutinee or an argument). A `let` the reader wrote binds a value, and so does a
    /// minted name this refuses ([`Fn_::core_copies`]): `x = f(x, x.p)` reads a copy of `x.p`.
    /// An owned name read out of an element is the element: the container's release frees
    /// only the buffer ([`Fn_::rel_owed`]), and the name's release is its own row.
    ///
    /// `None` where the body stores into the binding or hands it to `modify`, where a store
    /// into an Array element writes the buffer ([`core_written`]), or where a row of the
    /// extent hands a root on the chain to `consume`, or the place under it to `modify`
    /// ([`vyrn_lower::kernel::modifies`]) or rebuilds it as a receiver (`out.push(v)`).
    fn core_alias(&self, n: Name) -> Option<&'a vyrn_frontend::core::Place> {
        let body = self.body();
        let info = &body.names[n.index()];
        if !matches!(self.cx.repr(&info.ty, 0), Ok(Repr::Agg(_))) {
            return None;
        }
        // A take a rebuild hands back is the place it was taken from: the arm rebuilds the
        // field in place (`s.keys.push(k)`). So is a take the next row moves on
        // ([`core_moves_on`]).
        if let Some(p) = core_taken(self.one_let(n)) {
            let moves_on = || core_moves_on(body, p, &self.core_w.occurs, n);
            return (self.core_hands_back(n) || moves_on()).then_some(p);
        }
        let minted = info.source.starts_with('@') && !info.heap && !self.owns_heap(&info.ty);
        let owned = info.releases && !info.borrow;
        if !(info.borrow || minted || owned) {
            return None;
        }
        let read = |m: Name| match self.one_let(m) {
            Some(Rhs::Read(p)) => Some(p),
            _ => None,
        };
        let place = read(n)?;
        let extent = core_extent(&body.stmts, n, &self.core_w.extents)?;
        // The name is read through itself and through what still points into it. A scalar
        // copied out that owns no heap holds nothing of it, so the judged rows end at the
        // last row that reads a holder: `xs[0] + eat(b)` reads `xs[0]` before the call.
        let mut holders = vec![n];
        let mut inner = Vec::new();
        extent.iter().for_each(|s| core_lets(s, &mut inner));
        for (m, rhs) in &inner {
            let Rhs::Read(p) = rhs else { continue };
            let ty = &body.names[m.index()].ty;
            if vyrn_lower::kernel::root_of(p).is_some_and(|(r, _)| holders.contains(&r))
                && (self.owns_heap(ty)
                    || !matches!(self.cx.repr(ty, 0), Ok(Repr::Scalar(_) | Repr::Unit)))
            {
                holders.push(*m);
            }
        }
        let last = extent.iter().rposition(|s| {
            let mut ns = Vec::new();
            vyrn_frontend::core::names_in(s, &mut ns);
            ns.iter().any(|x| holders.contains(x))
        })?;
        let extent = &extent[..=last];
        let mut rebuilt = Vec::new();
        extent
            .iter()
            .for_each(|s| core_written(&body.names, s, false, &mut rebuilt));
        if (self.written_of(n).iter()).any(|(_, c)| !(owned && *c == Some(Capability::Consume)))
            || matches!(place, vyrn_frontend::core::Place::Key(..))
            || (owned && !matches!(place, vyrn_frontend::core::Place::Elem(..)))
            || self
                .core_place_ty(place)
                .is_none_or(|t| !self.core_as_is(&t, &info.ty))
        {
            return None;
        }
        // Each name on the chain is bound once, before the name it reads, so
        // the walk ends within `body.names.len()` steps.
        let mut on = place;
        for _ in 0..body.names.len() {
            let Some((root, path)) = vyrn_lower::kernel::root_of(on) else {
                return Some(place);
            };
            // A heapless name is a value to the kernel, so nothing refuses a read of it after
            // its root is released: `show(mk()[1])` drops `mk()`'s array before the call.
            let released = (extent.iter()).any(|s| matches!(s, St::Drop(m, ..) if *m == root));
            if released
                || rebuilt.iter().any(|(m, c)| {
                    *m == root && matches!(c, Some(Capability::Consume | Capability::Modify))
                })
                || vyrn_lower::kernel::modifies(
                    extent,
                    vyrn_lower::kernel::Root::N(root),
                    &path,
                    &body.names,
                )
            {
                return None;
            }
            match read(root) {
                Some(p) => on = p,
                None => return Some(place),
            }
        }
        None
    }

    /// The name a row binds whole, and the type it is bound as: a move, or the constructor
    /// `T(x)` of a type with a `where` over a layout that is no record, such as a `Map`. `T`
    /// is held as its base is, so the row binds `x` and then checks it
    /// ([`Fn_::core_cross_check`]).
    fn core_bound<'t>(&'t self, rhs: &Rhs, ty: &'t Type) -> Option<(Name, &'t Type)> {
        match rhs {
            Rhs::Val(Val::Name(x)) => Some((*x, ty)),
            Rhs::Call {
                callee, args, kind, ..
            } if matches!(kind, Callee::Named | Callee::Proven) => {
                let [(Arg::Val(Val::Name(x)), vyrn_frontend::ast::Capability::Consume)] =
                    args.as_slice()
                else {
                    return None;
                };
                let decl = self.cx.types.get(callee)?;
                let crosses = decl.predicate.is_some()
                    && !matches!(decl.base, Type::Record(_))
                    && matches!(self.cx.repr(&decl.base, 0), Ok(Repr::Agg(_)));
                crosses.then_some((*x, &decl.base))
            }
            _ => None,
        }
    }

    /// Checks the layout `n` that the constructor `rhs` made ([`Fn_::core_bound`]); a move,
    /// or a crossing the checker proved, checks nothing.
    fn core_cross_check(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        n: Name,
        rhs: &Rhs,
    ) -> Result<(), String> {
        let Rhs::Call {
            callee,
            kind: Callee::Named,
            ..
        } = rhs
        else {
            return Ok(());
        };
        let Some(decl) = self.cx.types.get(callee).cloned() else {
            return Ok(());
        };
        let info = &self.body().names[n.index()];
        let (ty, line) = (info.ty.clone(), info.line);
        self.core_val(m, b, &Val::Name(n), &ty, line)?;
        self.emit_validation(m, b, &decl, &ty, line)?;
        b.ins(&Instruction::Drop);
        Ok(())
    }

    /// The place the layout name `n` holds a copy of: a layout that owns no heap, a take,
    /// or a move that is no rename. A store may fill that place while the name lives
    /// ([`Fn_::core_alias`]), so the name takes a slot and the bytes.
    fn core_copies(&self, n: Name) -> Option<vyrn_frontend::core::Place> {
        let body = self.body();
        let info = &body.names[n.index()];
        if !matches!(self.cx.repr(&info.ty, 0), Ok(Repr::Agg(_))) {
            return None;
        }
        let value = !info.heap && !self.owns_heap(&info.ty);
        let mut to = &info.ty;
        let p = match self.one_let(n) {
            Some(Rhs::Take(p)) => p.clone(),
            Some(Rhs::Read(p)) if value => p.clone(),
            // A move [`Fn_::core_renames`] refuses takes the bytes, as a take
            // does: the kernel refuses a read of `x` before its next store. `x` may be a
            // payload read out of a value that is kept, whose release walks around it.
            Some(rhs) if value || (info.heap && !info.borrow) => {
                let (x, at) = self.core_bound(rhs, &info.ty)?;
                to = at;
                vyrn_frontend::core::Place::Name(x)
            }
            _ => return None,
        };
        (!matches!(p, vyrn_frontend::core::Place::Key(..))
            && self
                .core_place_ty(&p)
                .is_some_and(|t| self.core_as_is(&t, to)))
        .then_some(p)
    }

    /// The name whose place the layout name `n` takes over: a move is a rename.
    ///
    /// `let y = x` of an owned layout that owns heap moves `x`, and the kernel refuses a
    /// read of `x` after it. So `y` is `x`'s place, with no slot or copy, and the driver's
    /// release for the value is `y`'s. `None` where the body stores into `x` after the
    /// move ([`core_after`]), because that store writes the storage `y` holds.
    fn core_renames(&self, n: Name) -> Option<Name> {
        let body = self.body();
        let info = &body.names[n.index()];
        if !matches!(self.cx.repr(&info.ty, 0), Ok(Repr::Agg(_))) {
            return None;
        }
        // Only a move is a rename, so only a move pays for the rows after it.
        let (x, to) = self.core_bound(self.one_let(n)?, &info.ty)?;
        let x = &x;
        let mut written = Vec::new();
        match core_after(&body.stmts, n) {
            Some(after) => after
                .into_iter()
                .for_each(|s| core_written(&body.names, s, true, &mut written)),
            None => {
                (body.stmts.iter()).for_each(|s| core_written(&body.names, s, true, &mut written))
            }
        }
        let from = &body.names[x.index()];
        let unwritten = |m: Name| !written.iter().any(|(w, _)| *w == m);
        // A join's stores are its branches', which run before the rename, so a borrow
        // takes over a join's place and neither name releases it. A borrowed layout
        // parameter holds the caller's address for the whole body, so a second name for it
        // is that address while neither is written: a scrutinee's temporary (a declared
        // release's `match consume self`) or a reader's `let data = d`. A bound `fn`
        // parameter that [`vyrn_lower::core::specialize`] makes is still that parameter, and
        // one it makes with captures releases them after the borrow's last row.
        let joins = self.core_joins(*x);
        let made = |r: &Rhs| matches!(r, Rhs::Make(Ctor::Closure(_), _));
        let param = ((from.borrow && body.params.contains(x))
            || self.lets_of(*x).iter().any(|(_, r)| made(r)))
            && (info.source.starts_with('@') || info.borrow)
            && unwritten(n);
        // So is a second name for a payload binder, or for a borrow of a place, which
        // holds the address of what it reads.
        let borrow = info.borrow
            && from.borrow
            && unwritten(n)
            && (from.lent.is_some()
                || self.core_alias(*x).is_some()
                || self.core_renames(*x).is_some());
        ((joins || param || borrow || (!info.borrow && self.owns_heap(&info.ty) && !from.borrow))
            && self.core_as_is(&from.ty, to)
            && (joins || unwritten(*x)))
        .then_some(*x)
    }

    /// Whether `cond` is the condition of a region with an `else`
    /// ([`vyrn_frontend::attempt`]).
    fn core_attempts(&self, cond: &Val) -> bool {
        let Val::Name(n) = cond else { return false };
        (self.lets_of(*n).iter())
            .any(|(_, r)| matches!(r, Rhs::Call { callee, .. } if callee == PLACES_ATTEMPT))
    }

    /// Emits a region with an `else`: `then`, and `els` where the region's memory runs out in
    /// it. `std/allocators` throws the region's buffer then, out of every function on the way here.
    ///
    /// ```text
    /// block $done
    ///   block $else
    ///     block $full (result i32)
    ///       try_table (catch $full) then end
    ///       br $done
    ///     end
    ///     ;; what the functions that were left had moved goes back, and the buffer ends
    ///   end
    ///   els
    /// end
    /// ```
    fn core_attempt(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        (then, els): (&'a [St], &'a [St]),
        first: u32,
        resumes: bool,
    ) -> Result<(), String> {
        let [sp, outside, mark, full] = [(); 4].map(|_| b.addr_local());
        let scope = self.scope.len();
        let rt = &self.cx.rt;
        let (region_sp, enter, exit) = (rt.region_sp, rt.region_enter, rt.region_exit);
        let abandon = self.cx.places(PLACES_ABANDON)?;
        b.ins(&Instruction::Block(BlockType::Empty));
        b.ins(&Instruction::Block(BlockType::Empty));
        if let Some(r) = self.resume.filter(|_| resumes) {
            // No region with an allocator holds an `await`, so the point is in `els`.
            b.ins(&Instruction::LocalGet(r.at))
                .ins(&Instruction::BrIf(0));
        }
        b.ins(&Instruction::GlobalGet(SP))
            .ins(&Instruction::LocalSet(sp))
            .addr(region_sp)
            .load_addr(0)
            .ins(&Instruction::LocalSet(outside))
            .ins(&Instruction::Call(enter))
            .ins(&Instruction::LocalSet(mark))
            .ins(&Instruction::Block(BlockType::Result(self.cx.width.val())))
            .ins(&Instruction::TryTable(
                BlockType::Empty,
                vec![Catch::One { tag: 0, label: 0 }].into(),
            ));
        self.depth += 4;
        self.core_stmts(m, b, then, first)?;
        self.leave(b, scope);
        self.depth -= 2;
        b.ins(&Instruction::End)
            .ins(&Instruction::Br(2))
            .ins(&Instruction::End)
            .ins(&Instruction::LocalTee(full))
            // Another region's memory ran out: one outside this one.
            .load_addr(0)
            .ins(&Instruction::LocalGet(outside))
            .addr_ne()
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(full))
            .ins(&Instruction::Throw(0))
            .ins(&Instruction::End)
            .ins(&Instruction::LocalGet(sp))
            .ins(&Instruction::GlobalSet(SP))
            .addr(STATICS_LIMIT)
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::I32Store(word_at(arena_on(self.cx.width))))
            .ins(&Instruction::LocalGet(mark))
            .ins(&Instruction::Call(exit));
        // The arrays of the region that a device holds.
        let hosts = self.device_hosts()?;
        if !hosts.is_empty() {
            let (from, end) = (b.local(ValType::I64), b.local(ValType::I64));
            b.ins(&Instruction::LocalGet(full))
                .i64_of_addr()
                .ins(&Instruction::LocalSet(from))
                .ins(&Instruction::LocalGet(full))
                .load_addr(part("Region.end", self.cx.width))
                .i64_of_addr()
                .ins(&Instruction::LocalSet(end));
            self.ask(b, &hosts, Asked::Drop, None, (from, end));
            b.ins(&Instruction::Drop);
        }
        b.ins(&Instruction::LocalGet(full))
            .ins(&Instruction::Call(abandon))
            .ins(&Instruction::End);
        self.depth -= 1;
        self.core_stmts(m, b, els, first + list_points(then))?;
        self.leave(b, scope);
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Emits the `if` at `ss[i]` and returns the last row it emitted: `i`, or the last row it
    /// threads into ([`Fn_::core_threads`]). `resumes` says whether a side holds a resume
    /// point; `due` is [`Fn_::core_rows`]'s for `ss`.
    #[allow(clippy::too_many_arguments)]
    fn core_if(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        ss: &'a [St],
        i: usize,
        first: u32,
        resumes: bool,
        due: &mut Vec<Name>,
    ) -> Result<usize, String> {
        let St::If {
            cond,
            then,
            els,
            site,
        } = &ss[i]
        else {
            return internal("a core `if` row that is no `if`", 0);
        };
        // A loop's exit. The pass makes up a two-way branch (`site: 0`) at the loop's
        // head whose else arm is one `break`, so this row is a conditional branch out
        // of the loop. The reader's own `if c { break }` has the reader's site and is
        // emitted as a plain two-way branch, and so is a head whose `break` releases
        // what another `break` took first.
        if *site == NodeId::NONE
            && then.is_empty()
            && matches!(els.as_slice(), [St::Break { .. }])
            && !self.loops.is_empty()
        {
            self.core_val(m, b, cond, &Type::Bool, 0)?;
            b.ins(&Instruction::I32Eqz);
            let brk = self.loops.last().expect("a loop is open").0;
            let out = self.br_to(brk);
            b.ins(&Instruction::BrIf(out));
            return Ok(i);
        }
        if self.core_attempts(cond) {
            // Its value says nothing yet.
            self.core_val(m, b, cond, &Type::Bool, 0)?;
            b.ins(&Instruction::Drop);
            self.core_attempt(m, b, (then, els), first, resumes)?;
            self.core_give_back(b, due, ss, i);
            return Ok(i);
        }
        // A resume takes the side that holds its point.
        match self.resume.filter(|_| resumes) {
            Some(r) => {
                b.ins(&Instruction::LocalGet(r.at));
                b.ins(&Instruction::If(BlockType::Result(ValType::I32)));
                self.depth += 1;
                resuming_into(b, r.at, first + 1, list_points(then));
                b.ins(&Instruction::Else);
                self.core_val(m, b, cond, &Type::Bool, 0)?;
                b.ins(&Instruction::End);
                self.depth -= 1;
            }
            None => {
                let one = match self.cx.oracle.is_none() {
                    true => self.core_one_index(ss, i),
                    false => None,
                };
                if let Some(p) = one {
                    self.core_picked_at(m, b, cond, p)?;
                    return Ok(i);
                }
                self.core_val(m, b, cond, &Type::Bool, 0)?
            }
        }
        let mark = self.scope.len();
        if let Some((n, on_then)) = self.core_threads(ss, i) {
            b.ins(&Instruction::If(BlockType::Empty));
            self.depth += 1;
            if on_then {
                b.ins(&Instruction::Else);
            }
            self.core_w.stacked.push(n);
            self.core_stmts(m, b, if on_then { els } else { then }, first)?;
            self.core_w.stacked.pop();
            self.core_w.held = Some(n);
            self.leave(b, mark);
            self.core_give_back(b, due, ss, i);
            let mut j = i + 1;
            while let Some(x) = self.core_passes(ss, j) {
                self.core_site(m, b, &ss[j]);
                self.core_w.held = Some(x);
                self.core_give_back(b, due, ss, j);
                j += 1;
            }
            self.core_site(m, b, &ss[j]);
            let to = self.core_if(m, b, ss, j, first, false, due)?;
            self.depth -= 1;
            b.ins(&Instruction::End);
            return Ok(to);
        }
        let stacked = self.core_stacked(ss, i);
        b.ins(&Instruction::If(match stacked {
            Some((n, v)) => {
                self.core_w.stacked.push(n);
                BlockType::Result(v)
            }
            None => BlockType::Empty,
        }));
        self.depth += 1;
        self.core_stmts(m, b, then, first)?;
        self.leave(b, mark);
        if !els.is_empty() {
            b.ins(&Instruction::Else);
            self.core_stmts(m, b, els, first + list_points(then))?;
            self.leave(b, mark);
        }
        self.depth -= 1;
        b.ins(&Instruction::End);
        if let Some((n, _)) = stacked {
            self.core_w.stacked.pop();
            self.core_w.held = Some(n);
        }
        Ok(i)
    }

    /// The `if` at `ss[i]` as one element access, where each side reads the element at one
    /// index out of a named array, or a field of one, into one join, or stores one scalar
    /// at it. A container that keeps its elements in one of two arrays does so
    /// (`if c { self.near[i] } else { self.far[i] }`).
    fn core_one_index(&self, ss: &'a [St], i: usize) -> Option<PickedAt<'a>> {
        use vyrn_frontend::core::Place as At;
        let St::If { then, els, .. } = &ss[i] else {
            return None;
        };
        type Side<'a> = (&'a At, &'a Val, Picked<'a>, Option<&'a Check>, usize);
        let side = |l: &'a [St]| -> Option<Side<'a>> {
            let (check, l) = match l {
                [St::Check(c), l @ ..] => (Some(c), l),
                l => (None, l),
            };
            let (base, at, does, line) = match l {
                [St::Let(x, Rhs::Read(At::Elem(base, at))), St::Store {
                    place: At::Name(n),
                    value: Val::Name(v),
                    releases: false,
                    line,
                    ..
                }] if v == x && self.core_w.reads[x.index()] == 1 => {
                    (base, at, Picked::Into(*n), *line)
                }
                [St::Store {
                    place: At::Elem(base, at),
                    value,
                    releases: false,
                    line,
                    ..
                }] => (base, at, Picked::Store(value), *line),
                _ => return None,
            };
            let indexed = check
                .is_none_or(|c| matches!(&c.guard, Guard::Index(p, v) if *p == **base && v == at));
            indexed.then_some((&**base, at, does, check, line))
        };
        let ((a, at, does, kept, line), (z, by, other, held, _)) = (side(then)?, side(els)?);
        if at != by || does != other {
            return None;
        }
        let elem = |p: &At| {
            let ty = self.cx.resolve(&self.core_place_ty(p)?);
            (fixed(p) && !ty.is_string()).then(|| ty.elem().cloned())?
        };
        let (near, far) = (elem(a)?, elem(z)?);
        let sides = [a, z];
        let fits = match does {
            Picked::Into(n) => {
                self.core_as_is(&near, &self.body().names[n.index()].ty)
                    && (self.core_stacked(ss, i).is_some() || self.core_picks(n))
            }
            Picked::Store(_) => core_scalar(&self.cx.resolve(&near)),
        };
        let one = self.stride(&near, line).ok()? == self.stride(&far, line).ok()?
            && self.core_as_is(&near, &far);
        (one && fits).then(|| PickedAt {
            at,
            check: [kept, held]
                .into_iter()
                .flatten()
                .find(|c| c.verdict == Verdict::Kept),
            stacked: self.core_stacked(ss, i).is_some(),
            sides,
            does,
            line,
        })
    }

    /// Emits `p`, which `cond` decides: the base and the length are picked, then one check
    /// and one access run.
    fn core_picked_at(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        cond: &Val,
        p: PickedAt<'a>,
    ) -> Result<(), String> {
        let once = self.core_w.picks.iter().find(|(c, [near, far], _)| {
            matches!(cond, Val::Name(n) if n == c) && *near == *p.sides[0] && *far == *p.sides[1]
        });
        let walk = match once {
            Some((.., walk)) => walk.clone(),
            None => {
                self.core_val(m, b, cond, &Type::Bool, 0)?;
                let c = b.local(ValType::I32);
                b.ins(&Instruction::LocalSet(c));
                let near = self.core_seq(m, b, p.sides[0], p.line)?;
                let far = self.core_seq(m, b, p.sides[1], p.line)?;
                pick(b, c, &near, &far, p.check.is_some())
            }
        };
        self.core_val(m, b, p.at, &Type::Int, p.line)?;
        let ix = b.local(ValType::I64);
        b.ins(&Instruction::LocalSet(ix));
        if let Some(row) = p.check {
            self.bounds_check(m, b, &walk, ix, row);
        }
        self.elem_base(b, &walk, ix);
        match p.does {
            Picked::Store(v) => {
                let ty = walk.elem.clone();
                self.core_val(m, b, v, &ty, p.line)?;
                b.ins(&self.cx.store(&ty, 0));
            }
            Picked::Into(n) if p.stacked => {
                self.load_elem(b, &walk, p.line)?;
                self.core_w.held = Some(n);
            }
            Picked::Into(n) => {
                self.core_join_slot(b, n, p.line)?;
                let Some((Place::Local(l), _)) = self.core_place(n) else {
                    return internal("a picked place with no local", p.line);
                };
                b.ins(&Instruction::LocalSet(l));
            }
        }
        Ok(())
    }

    /// The loop `body`. A read of a container that may have holes asks at each turn whether
    /// it has any, and clang vectorizes no loop that asks. A loop of plain rows
    /// ([`Fn_::core_plain`]) asks once instead and is written twice, the second time for
    /// containers without holes.
    fn core_loops(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        body: &'a [St],
        first: u32,
    ) -> Result<(), String> {
        let mut holed = Vec::new();
        if !self.core_plain(body, &mut holed) || holed.is_empty() {
            return self.core_loop(m, b, body, first);
        }
        for (i, (_, h)) in holed.iter().enumerate() {
            b.ins(&Instruction::LocalGet(*h));
            if i > 0 {
                b.ins(&Instruction::I32Or);
            }
        }
        b.ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        self.core_loop(m, b, body, first)?;
        b.ins(&Instruction::Else);
        let walks = self.core_w.walks.clone();
        for (n, _) in &holed {
            if let Some(w) = &mut self.core_w.walks[n.index()] {
                w.holes = None;
            }
        }
        let r = self.core_loop(m, b, body, first);
        self.core_w.walks = walks;
        self.depth -= 1;
        b.ins(&Instruction::End);
        r
    }

    /// Whether the rows `ss` of a loop only move and compute values of one local: no call,
    /// no loop, no check that runs and nothing to release. `holed` takes each header they read an
    /// element of that may have holes, and the local that says whether it has.
    fn core_plain(&self, ss: &[St], holed: &mut Vec<(Name, u32)>) -> bool {
        use vyrn_frontend::core::Place as At;
        if self.resume.is_some() || self.cx.oracle.is_some() || self.cx.debug {
            return false;
        }
        let framed = |n: Name| self.core_framed(&self.body().names[n.index()].ty);
        ss.iter().all(|s| match s {
            St::Let(n, rhs) => {
                if let Rhs::Read(At::Elem(of, _)) = rhs {
                    if let At::Name(of) = **of {
                        let walk = self.core_w.walks[of.index()].as_ref();
                        if let Some((_, h)) = walk.and_then(|w| w.holes) {
                            if !holed.contains(&(of, h)) {
                                holed.push((of, h));
                            }
                        }
                    }
                }
                let moves = match rhs {
                    Rhs::Read(_) | Rhs::Val(_) => true,
                    Rhs::Prim(op, ..) => !matches!(op, Op::Closure(_)),
                    _ => false,
                };
                moves && framed(*n)
            }
            St::Store {
                place: At::Name(n), ..
            } => framed(*n),
            St::Check(k) => !k.runs(),
            St::If { then, els, .. } => self.core_plain(then, holed) && self.core_plain(els, holed),
            St::Block { body, memory, .. } => {
                *memory == Memory::Around && self.core_plain(body, holed)
            }
            St::Break { .. } | St::Continue { .. } => true,
            _ => false,
        })
    }

    /// `block { loop { .. br 0 } }`: `St::Break` targets the block and `St::Continue` the
    /// loop. `St::Loop` is infinite, so the back edge is unconditional.
    fn core_loop(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        body: &'a [St],
        first: u32,
    ) -> Result<(), String> {
        let brk = self.depth;
        b.ins(&Instruction::Block(BlockType::Empty));
        self.depth += 1;
        let cont = self.depth;
        b.ins(&Instruction::Loop(BlockType::Empty));
        self.depth += 1;
        self.loops.push((brk, cont, self.regions.len()));
        let scope = self.scope.len();
        let r = self.core_stmts(m, b, body, first);
        self.leave(b, scope);
        self.loops.pop();
        r?;
        let back = self.br_to(cont);
        b.ins(&Instruction::Br(back));
        self.depth -= 1;
        b.ins(&Instruction::End);
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Picks, before the loop `body` runs, each array that every turn indexes on one side or
    /// the other of a test made before the loop. The headers are the ones the loop holds.
    fn core_pick_once(&mut self, b: &mut Frame, body: &'a [St]) {
        if self.resume.is_some() || self.cx.oracle.is_some() {
            return;
        }
        let mut found = Vec::new();
        self.core_picks_in(body, &mut found);
        if found.is_empty() {
            return;
        }
        let mut moves = Vec::new();
        for (s, _) in body.iter().flat_map(St::rows) {
            vyrn_lower::core::names_bound(s, &mut moves);
            let mut written = Vec::new();
            core_written(&self.body().names, s, true, &mut written);
            moves.extend(written.into_iter().map(|(n, _)| n));
        }
        for (c, sides) in found {
            let known = |(d, of, _): &(Name, [_; 2], Walk)| *d == c && *of == sides;
            if moves.contains(&c) || self.core_w.picks.iter().any(known) {
                continue;
            }
            let Some((Place::Local(l), _)) = self.core_place(c) else {
                continue;
            };
            let [near, far] = [&sides[0], &sides[1]].map(|p| core_header(&self.core_w, p));
            if let (Some(near), Some(far)) = (near, far) {
                let walk = pick(b, l, &near, &far, true);
                self.core_w.picks.push((c, sides, walk));
            }
        }
    }

    /// The test and the two arrays of each [`Fn_::core_one_index`] in `ss` and under it.
    fn core_picks_in(&self, ss: &'a [St], out: &mut Vec<(Name, [vyrn_frontend::core::Place; 2])>) {
        for (i, s) in ss.iter().enumerate() {
            if let St::If {
                cond: Val::Name(c), ..
            } = s
            {
                if let Some(p) = self.core_one_index(ss, i) {
                    out.push((*c, p.sides.map(Clone::clone)));
                    continue;
                }
            }
            s.lists().for_each(|l| self.core_picks_in(l, out));
        }
    }

    /// The Bool join of the `if` at `ss[i]` and whether its decided side is `then`, when
    /// that side stores a literal the rows after it run nothing for ([`Fn_::core_skips`]):
    /// `a && b` stores `false` on its `else` side, `a || b` stores `true` on its `then`
    /// side. The `if` then emits only its value side, with the next row inside it, so the
    /// decided side jumps past both, as nested `if`s do.
    fn core_threads(&self, ss: &[St], i: usize) -> Option<(Name, bool)> {
        let (n, _) = self.core_stacked(ss, i)?;
        let (k, on_then) = core_decided(&ss[i], n)?;
        (!matches!(ss.get(i + 1), Some(St::Check(_))) && self.core_skips(ss, i + 1, k))
            .then_some((n, on_then))
    }

    /// The temporary the `let` at `ss[j]` copies a held scalar of its own type into, when it
    /// is held in turn: the value on the operand stack passes on with no instruction.
    fn core_passes(&self, ss: &[St], j: usize) -> Option<Name> {
        let body = self.body();
        let Some(St::Let(x, Rhs::Val(Val::Name(y)))) = ss.get(j) else {
            return None;
        };
        let info = &body.names[x.index()];
        (info.binding.is_none()
            && info.ty == body.names[y.index()].ty
            && !matches!(ss.get(j + 1), Some(St::Check(_)))
            && self.core_holds(ss, j, *x))
        .then_some(*x)
    }

    /// Whether the rows from `ss[j]` run nothing when the held Bool is `k`: the `if` there,
    /// past any copy of the Bool ([`Fn_::core_passes`]), takes an empty side for `k`, or
    /// that side is the decided side of a join that threads ([`Fn_::core_threads`]). The
    /// recursion walks forward through `ss`, so it ends.
    fn core_skips(&self, ss: &[St], j: usize, k: bool) -> bool {
        if self.core_passes(ss, j).is_some() {
            return self.core_skips(ss, j + 1, k);
        }
        let Some(St::If { then, els, .. }) = ss.get(j) else {
            return false;
        };
        (if k { then } else { els }).is_empty()
            || (self.core_threads(ss, j)).is_some_and(|(_, on_then)| on_then == k)
    }

    /// The scalar temporary the `if` at `ss[i]` joins through, and its wasm type, when the
    /// value can stay on the operand stack as the `if`'s result: each branch ends storing
    /// it, no other row names it, and the next row reads it first, as a held `let` reads
    /// ([`Walked::held`]). `a && b`, `a || b` and a scalar `if` expression join this way.
    fn core_stacked(&self, ss: &[St], i: usize) -> Option<(Name, ValType)> {
        let St::If { then, els, .. } = &ss[i] else {
            return None;
        };
        let stored = |l: &[St]| match l.last() {
            Some(St::Store {
                place: vyrn_frontend::core::Place::Name(n),
                releases: false,
                ..
            }) => Some(*n),
            _ => None,
        };
        let n = stored(then).filter(|n| stored(els) == Some(*n))?;
        let info = &self.body().names[n.index()];
        let Ok(Repr::Scalar(v)) = self.cx.repr(&info.ty, info.line) else {
            return None;
        };
        (info.binding.is_none() && self.core_w.occurs[n.index()] == 3 && self.core_holds(ss, i, n))
            .then_some((n, v))
    }

    /// Whether the operand stack can carry `n` from row `ss[i]` to the next row: the next row
    /// reads it first and no other row reads it. A clause check between them reads the
    /// call's arguments where it stands, and a waiting body saves only its locals.
    fn core_holds(&self, ss: &[St], i: usize, n: Name) -> bool {
        let clause = (ss[i + 1..].iter())
            .map_while(|s| match s {
                St::Check(c) => Some(&c.guard),
                _ => None,
            })
            .any(|g| matches!(g, Guard::Clause { .. }));
        self.resume.is_none()
            && self.core_w.reads[n.index()] == 1
            && !clause
            && self.core_first_read(next_row(ss, i)) == Some(n)
    }

    /// Whether `n` is the temporary a layout `if` or `match` expression joins through: a
    /// minted name that no `let` binds and each branch stores whole. The first store takes
    /// its slot ([`Fn_::core_slot`]); the renaming `let` holds it to the end of its own
    /// extent ([`Fn_::core_renames`]).
    fn core_joins(&self, n: Name) -> bool {
        let body = self.body();
        let info = &body.names[n.index()];
        if !info.source.starts_with('@')
            || body.params.contains(&n)
            || !matches!(self.cx.repr(&info.ty, 0), Ok(Repr::Agg(_)))
        {
            return false;
        }
        let f = self.facts();
        let whole = f.stores[n.index()] as usize;
        whole > 0
            && self.lets_of(n).is_empty()
            && !f.binders[n.index()]
            && self.written_of(n).len() == whole
    }

    /// Whether the join `n` ([`Fn_::core_joins`]) holds the address of the place its branch
    /// read, and not a copy: every branch stores a name that holds one
    /// ([`Fn_::core_alias`]), and no row up to the join's last use writes, takes or releases
    /// what the places lie in, or writes the join. The roots outlive the join
    /// ([`Extents`]).
    fn core_picks(&self, n: Name) -> bool {
        let body = self.body();
        let info = &body.names[n.index()];
        let heapless = !info.heap && !self.owns_heap(&info.ty);
        if !(info.borrow || heapless) || !self.core_joins(n) {
            return false;
        }
        let Some((at, after)) = core_joined(&body.stmts, n) else {
            return false;
        };
        let mut inside = Vec::new();
        core_lets(at, &mut inside);
        // What the places lie in: the root each is read out of, up to one bound
        // before the branch.
        let mut roots = Vec::new();
        for (s, _) in at.rows() {
            let St::Store {
                place: vyrn_frontend::core::Place::Name(j),
                value,
                ..
            } = s
            else {
                continue;
            };
            if *j != n {
                continue;
            }
            let Val::Name(x) = value else { return false };
            let from = &body.names[x.index()].ty;
            if !self.core_as_is(from, &info.ty) {
                return false;
            }
            let mut on = *x;
            if self.core_alias(on).is_none() {
                return false;
            }
            for _ in 0..body.names.len() {
                let Some(Rhs::Read(p)) = self.one_let(on) else {
                    break;
                };
                let Some((root, _)) = vyrn_lower::kernel::root_of(p) else {
                    // A later call may change module state, which ends a borrow
                    // of it and not a value read out of it.
                    if heapless {
                        return false;
                    }
                    break;
                };
                roots.push(root);
                on = root;
            }
            if inside.iter().any(|(m, _)| *m == on) {
                return false;
            }
        }
        // The join is read through itself and through what still points into it.
        let mut holders = vec![n];
        let mut lets = Vec::new();
        after.iter().for_each(|s| core_lets(s, &mut lets));
        for (m, rhs) in &lets {
            let of = match rhs {
                Rhs::Read(p) => vyrn_lower::kernel::root_of(p).map(|(r, _)| r),
                Rhs::Val(Val::Name(x)) => Some(*x),
                _ => None,
            };
            let ty = &body.names[m.index()].ty;
            if of.is_some_and(|r| holders.contains(&r))
                && (self.owns_heap(ty)
                    || !matches!(self.cx.repr(ty, 0), Ok(Repr::Scalar(_) | Repr::Unit)))
            {
                holders.push(*m);
            }
        }
        let last = after.iter().rposition(|s| {
            let mut ns = Vec::new();
            vyrn_frontend::core::names_in(s, &mut ns);
            ns.iter().any(|x| holders.contains(x))
        });
        let after = &after[..last.map_or(0, |l| l + 1)];
        let mut written = Vec::new();
        (after.iter()).for_each(|s| core_written(&body.names, s, true, &mut written));
        // A store ends a borrow, which the kernel checks. A value stands.
        let changed = |r: Name| {
            let root = vyrn_lower::kernel::Root::N(r);
            match heapless {
                true => {
                    let state = Default::default();
                    let stores = |s: &St| {
                        matches!(s, St::Store { place, .. }
                            if vyrn_lower::kernel::root_of(place).is_some_and(|(m, _)| m == r))
                    };
                    vyrn_lower::kernel::writes(after, root, "", &body.names, None, &state)
                        || vyrn_frontend::core::rows(after).any(|(s, _)| stores(s))
                }
                false => vyrn_lower::kernel::modifies(after, root, "", &body.names),
            }
        };
        let ended = |r: &Name| {
            (after.iter()).any(|s| matches!(s, St::Drop(m, ..) if m == r))
                || written.iter().any(|(m, c)| m == r && c.is_some())
                || changed(*r)
        };
        !written.iter().any(|(m, _)| holders.contains(m)) && !roots.iter().any(ended)
    }

    /// Whether `n` lives in locals ([`Fn_::core_flats`]).
    fn core_flat(&self, n: &Name) -> bool {
        self.core_w.flat.get(n.index()) == Some(&true)
    }

    /// Which names live in wasm locals ([`Place::Words`]), by [`Name`]. Such a name is
    /// [`Flat`], no parameter, bound by one `let` that builds it there
    /// ([`Fn_::core_flat_let`]), and every other row names it as one of:
    /// - the scrutinee of a switch on tags, whose arms read its payloads;
    /// - the value a `return` hands back;
    /// - the record a scalar field is read from;
    /// - the value a store puts into a place with an address;
    /// - a release, which a heapless name makes no code for.
    ///
    /// Any other row needs the value's address, and the name keeps its frame slot.
    fn core_flats(&self) -> Vec<bool> {
        let body = self.body();
        // Empty when no name is a candidate, which is most bodies: no allocation.
        let mut ok: Vec<bool> = Vec::new();
        for (n, info) in body.names.iter().enumerate() {
            if !body.params.contains(&Name(n as u32)) && self.cx.flat(&info.ty).is_some() {
                ok.resize(body.names.len(), false);
                ok[n] = true;
            }
        }
        if ok.is_empty() {
            return ok;
        }
        // The rows at an arm's head that bind a payload of a candidate scrutinee, which
        // [`Fn_::core_switch`] reads off the words and does not emit.
        let mut heads: Vec<*const St> = Vec::new();
        let mut lets = vec![0u32; body.names.len()];
        each_list(&body.stmts, &mut |ss| {
            for s in ss {
                if let St::Switch {
                    on: on @ Val::Name(n),
                    arms,
                    ..
                } = s
                {
                    if ok[n.index()] {
                        heads.extend(
                            arms.iter()
                                .flat_map(|a| a.reads(on))
                                .map(|r| r as *const St),
                        );
                    }
                }
                if let St::Let(n, _) = s {
                    lets[n.index()] += 1;
                }
            }
        });
        // A vector copied into another, which reads it from locals only if it lives there too.
        let mut copied = Vec::new();
        each_list(&body.stmts, &mut |ss| {
            for (i, s) in ss.iter().enumerate() {
                if heads.contains(&(s as *const St)) {
                    continue;
                }
                let mut admitted = self.core_flat_uses(ss, i, &ok);
                let of_vector = match s {
                    St::Let(n, Rhs::Val(Val::Name(v))) if self.wide(&Val::Name(*v)).is_some() => {
                        copied.push((*n, *v));
                        true
                    }
                    St::Let(_, rhs) => self.core_vector_row(rhs).is_some(),
                    St::Store {
                        place: vyrn_frontend::core::Place::Name(_),
                        value: v,
                        ..
                    } => self.wide(v).is_some(),
                    _ => false,
                };
                s.operands(&mut |v, u| {
                    let Val::Name(n) = v else { return };
                    if !ok[n.index()] || (of_vector && u != Use::Bind && self.wide(v).is_some()) {
                        return;
                    }
                    if admitted == Some((*n, u)) {
                        admitted = None;
                    } else {
                        ok[n.index()] = false;
                    }
                });
            }
        });
        for (n, k) in lets.iter().enumerate() {
            ok[n] &= *k == 1;
        }
        while let Some((_, v)) = copied.iter().find(|(n, v)| ok[v.index()] && !ok[n.index()]) {
            ok[v.index()] = false;
        }
        ok
    }

    /// The one use of a [`Flat`] name that row `ss[i]` makes and [`Fn_::core_stmts`] emits on
    /// its words ([`Fn_::core_flats`]), if the row has one.
    fn core_flat_uses(
        &self,
        ss: &[St],
        i: usize,
        ok: &[bool],
    ) -> Option<(Name, vyrn_frontend::core::Use)> {
        use vyrn_frontend::core::{Place as At, Use};
        let body = self.body();
        let flat = |n: &Name| ok[n.index()].then(|| self.cx.flat(&body.names[n.index()].ty))?;
        match &ss[i] {
            St::Let(n, _) if ok[n.index()] && self.core_flat_let(ss, i) => Some((*n, Use::Bind)),
            St::Let(_, Rhs::Read(At::Field(base, f))) => match &**base {
                At::Name(n)
                    if flat(n).is_some_and(|fl| {
                        (self.field_of(&body.names[n.index()].ty, f, 0))
                            .is_ok_and(|(off, _)| fl.parts.iter().any(|p| p.0 == off))
                    }) =>
                {
                    Some((*n, Use::Root))
                }
                _ => None,
            },
            St::Switch {
                on: Val::Name(n),
                arms,
                ..
            } if arms.iter().all(|a| !matches!(a.test, Test::Holds(_))) => Some((*n, Use::Read)),
            St::Return {
                value: Some(Val::Name(n)),
                ..
            } if self.ret.layout().is_some() => Some((*n, Use::Hand)),
            St::Store {
                place,
                value: Val::Name(n),
                ..
            } if !matches!(place, At::Key(..) | At::Name(_))
                && self.core_rebuilt(ss, i).is_none() =>
            {
                Some((*n, Use::Hand))
            }
            St::Drop(n, ..) | St::Row { name: n, .. } => Some((*n, Use::Release)),
            _ => None,
        }
    }

    /// Whether the `let` at `ss[i]` is one [`Fn_::core_stmts`] builds in locals, that no parent
    /// holds as a part: a variant or a record literal its make arm takes and no `return`
    /// builds in the caller's storage, or a call its aggregate arm takes whose callee hands
    /// the parts over ([`Ret::Words`]).
    fn core_flat_let(&self, ss: &[St], i: usize) -> bool {
        let body = self.body();
        let St::Let(n, rhs) = &ss[i] else {
            return false;
        };
        let made = self.core_ctor_or_record(rhs)
            && self.core_makes(&self.core_made_ty(*n), rhs)
            && !self.core_lands(ss, i, &self.core_w.reads);
        let handed = match rhs {
            Rhs::Call {
                callee,
                kind,
                solved,
                targets,
                ..
            } => {
                let flat = self.cx.flat(&body.names[n.index()].ty);
                !self.core_ctor(rhs)
                    && !self.core_rebuild(rhs)
                    && !matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Pulls))
                    && self.core_copies(*n).is_none()
                    && self.core_agg_call(rhs)
                    && (self.core_sig(callee, *kind, solved, targets)).is_some_and(
                        |s| matches!(&s.ret, Ret::Words(f) if Some(f) == flat.as_ref()),
                    )
            }
            _ => false,
        };
        let vector = match rhs {
            Rhs::Val(Val::Name(v)) => self.wide(&Val::Name(*v)).is_some(),
            _ => self.core_vector_row(rhs) == Some(true),
        };
        (made || handed || vector)
            && !self.core_lists().iter().any(|(l, a)| l == n || a == n)
            && self.core_part_at(ss, i).is_none()
    }

    /// Whether `rhs` is an operator or a function of a vector, and then whether what it gives
    /// is a vector of more than one part. Such a row takes its vectors from locals or memory.
    fn core_vector_row(&self, rhs: &Rhs) -> Option<bool> {
        let (ret, on) = match rhs {
            Rhs::Prim(Op::Un(_) | Op::Bin(_), vs, ret) => (ret, vs.first()),
            Rhs::Call {
                callee, kind, ret, ..
            } if matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Lanes)) => (ret, None),
            _ => return None,
        };
        if on.is_some_and(|v| self.wide(v).is_none()) {
            return None;
        }
        Some(ret.as_ref().is_some_and(|t| self.wide_ty(t).is_some()))
    }

    /// Whether a row makes a variant or a record literal.
    fn core_ctor_or_record(&self, rhs: &Rhs) -> bool {
        self.core_ctor(rhs) || matches!(rhs, Rhs::Make(Ctor::Record(..), _))
    }

    /// Builds the variant or record row `rhs` states into fresh locals, one per part of `n`'s
    /// [`Flat`] type, and binds `n` there. A variant's tag is its first word, and a word its
    /// payload does not fill is 0, as [`Fn_::build_variant`] writes them.
    fn core_make_words(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        n: Name,
        rhs: &Rhs,
    ) -> Result<(), String> {
        let info = &self.body().names[n.index()];
        let (ty, line) = (info.ty.clone(), info.line);
        let Some(flat) = self.cx.flat(&ty) else {
            return internal("a value in locals of no flat type", line);
        };
        let first = flat.locals(b);
        match rhs {
            Rhs::Make(Ctor::Record(_, names), vs) => {
                let Some(decl) = self.cx.fields(&ty) else {
                    return internal("a record literal the row states", line);
                };
                for (i, f) in decl.iter().enumerate() {
                    let Some(at) = names.iter().position(|x| *x == f.name) else {
                        return unsupported(&format!("the missing field `{}`", f.name), line);
                    };
                    self.core_val(m, b, &vs[at], &f.ty, line)?;
                    b.ins(&Instruction::LocalSet(first + i as u32));
                }
            }
            Rhs::Call { args, .. } => {
                let Some((tag, payload)) =
                    core_ctor_name(rhs).and_then(|v| self.core_variant(&ty, v))
                else {
                    return internal("a variant the row states of no sum", line);
                };
                let Some(vs) = arg_vals(args) else {
                    return internal("a variant built from a place", line);
                };
                let mut filled = vec![false; flat.parts.len()];
                filled[0] = true;
                b.ins(&Instruction::I64Const(tag as i64));
                b.ins(&Instruction::LocalSet(first));
                for (i, ((v, _), t)) in vs.iter().zip(&payload).enumerate() {
                    self.core_val(m, b, v, t, line)?;
                    if self.cx.words(t) == 0 {
                        continue;
                    }
                    let slot = self.cx.payload_slot(&payload, i);
                    self.encode_word2(b, t, line)?;
                    b.ins(&Instruction::LocalSet(first + slot as u32));
                    filled[slot] = true;
                }
                for (slot, _) in filled.iter().enumerate().filter(|(_, f)| !**f) {
                    b.ins(&Instruction::I64Const(0));
                    b.ins(&Instruction::LocalSet(first + slot as u32));
                }
            }
            _ => return internal("a value in locals this walk does not make", line),
        }
        self.core_bind(b, n, Place::Words(first), ty);
        Ok(())
    }

    /// Emits the call row `rhs`, whose callee hands its [`Ret::Words`] result over on the
    /// operand stack, and binds `n` to fresh locals holding the parts.
    fn core_call_words(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        n: Name,
        rhs: &Rhs,
        line: usize,
    ) -> Result<(), String> {
        let ty = self.body().names[n.index()].ty.clone();
        let Some(fl) = self.cx.flat(&ty) else {
            return internal("a call in locals of no flat type", line);
        };
        self.words_wanted = true;
        match rhs {
            Rhs::Call {
                callee,
                kind,
                args,
                solved,
                targets,
                ret,
                ..
            } => {
                let (sv, tg, rt) = (solved, targets, ret.as_ref());
                self.core_call(m, b, callee, *kind, sv, tg, args, rt, None, line)?;
            }
            Rhs::Prim(op, vs, _) => _ = self.core_prim(m, b, op, vs, line)?,
            // A copy of a vector.
            Rhs::Val(v) => {
                self.words_wanted = false;
                for l in self.vector_parts(m, b, v, line)?.1 {
                    b.ins(&Instruction::LocalGet(l));
                }
            }
            _ => return internal("a row in locals that is no call", line),
        }
        if std::mem::take(&mut self.words_wanted) {
            return internal("a call in locals whose callee hands no parts over", line);
        }
        let first = fl.locals(b);
        fl.set(b, first);
        self.core_bind(b, n, Place::Words(first), ty);
        Ok(())
    }

    /// Stores the [`Flat`] value `n` holds in locals at the address in local `a`.
    fn core_words_into(&self, b: &mut Frame, n: Name, a: u32, line: usize) -> Result<(), String> {
        let Some((Place::Words(first), ty)) = self.core_place(n) else {
            return internal("a value in locals with no locals", line);
        };
        let Some(flat) = self.cx.flat(&ty) else {
            return internal("a value in locals of no flat type", line);
        };
        flat.store(self.cx, b, a, first);
        Ok(())
    }

    /// Sets the locals a [`Ret::Words`] result leaves in from the value `n`: its locals, or the
    /// parts at its address.
    fn core_words_out(&mut self, b: &mut Frame, n: Name, line: usize) -> Result<(), String> {
        let (Ret::Words(fl), Some(out)) = (self.ret.clone(), self.words) else {
            return internal("a result in locals with no locals", line);
        };
        match self.core_place(n) {
            Some((Place::Words(w), _)) => {
                for i in 0..fl.parts.len() as u32 {
                    b.ins(&Instruction::LocalGet(w + i));
                    b.ins(&Instruction::LocalSet(out + i));
                }
            }
            _ => {
                self.core_addr_of(b, n, line)?;
                let a = self.scratch(b, self.cx.width.val(), 1);
                b.ins(&Instruction::LocalSet(a));
                fl.load(self.cx, b, a);
                fl.set(b, out);
            }
        }
        Ok(())
    }

    /// Pushes field `f` of the [`Flat`] record of type `ty` held in the locals from `first`.
    fn core_word_field(
        &self,
        b: &mut Frame,
        first: u32,
        ty: &Type,
        f: &str,
        line: usize,
    ) -> Result<Type, String> {
        let (off, fty) = self.field_of(ty, f, line)?;
        let part = (self.cx.flat(ty)).and_then(|fl| fl.parts.iter().position(|p| p.0 == off));
        let Some(i) = part else {
            return internal("a field of a value in locals that is no part", line);
        };
        b.ins(&Instruction::LocalGet(first + i as u32));
        Ok(thunk_of(fty))
    }

    /// Whether [`Fn_::core_switch`] gives a payload binder of `ty` a place. A scalar loads
    /// into one local. A layout the row reads out of the scrutinee holds its address, and
    /// the kernel refuses a write to the scrutinee while the binder lives. Any other
    /// layout moves out.
    fn core_payload(&self, ty: &Type) -> bool {
        self.core_framed(ty)
            || self.core_unit(ty)
            || matches!(self.cx.repr(ty, 0), Ok(Repr::Agg(_)))
    }

    /// Builds a made layout into the binding's own slot. The two drops at the end stand
    /// for the copy an in-place build does not make.
    #[allow(clippy::too_many_arguments)]
    fn core_make(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        dest: Dest,
        ty: &Type,
        rhs: &Rhs,
        taken: Option<u32>,
        line: usize,
    ) -> Result<(), String> {
        if let Rhs::Make(Ctor::Closure(t), vs) = rhs {
            let Some((sig_ty, target)) = self.core_closure(ty, t, vs) else {
                return internal("a function value this walk does not make", line);
            };
            return self.fnval_into(m, b, dest, &sig_ty, target, vs, line);
        }
        // A lambda: lifted as the arm lifts it; the row lists its captures in the lifted
        // signature's order.
        if let Rhs::Prim(Op::Closure(key), vs, _) = rhs {
            let sig_ty = crate::normalize_fn_sig(&self.cx.sub(ty), &self.cx.types);
            let Some(at) = self.literal(key) else {
                return internal("a lambda this walk does not find", line);
            };
            if self.forwards(key, &sig_ty) && vs.len() == 1 {
                let Repr::Agg(l) = self.cx.repr(&sig_ty, line)? else {
                    return internal("a function value that is not an aggregate", line);
                };
                return self.own_part(m, b, dest, vs, 0, &sig_ty, &l, line);
            }
            let target = self.lift_stored(m, key, at, &sig_ty)?;
            return self.fnval_into(m, b, dest, &sig_ty, target, vs, line);
        }
        dest.addr(b, 0);
        match rhs {
            // A variant: its tag, then its payload in the sum's slots. The builder takes this
            // walk's destination as its hint, because the slot holds the type being built.
            Rhs::Call { args, .. } => {
                let Some((tag, payload)) =
                    core_ctor_name(rhs).and_then(|v| self.core_variant(ty, v))
                else {
                    return internal("a variant the row states of no sum", line);
                };
                let Some(vs) = arg_vals(args) else {
                    return internal("a variant built from a place", line);
                };
                let vs: Vec<Val> = vs.into_iter().map(|(v, _)| v).collect();
                let parts = &vs;
                let hint = Some((dest, ty.clone()));
                self.build_variant(m, b, ty, tag, parts, &payload, line, hint)?;
            }
            Rhs::Make(Ctor::Record(_, names), vs) => {
                let decl = self
                    .cx
                    .fields(ty)
                    .ok_or_else(|| defect("a record literal the row states", line))?;
                let Repr::Agg(l) = self.cx.repr(ty, line)? else {
                    return internal("a record literal the row states", line);
                };
                let mut order = Vec::new();
                for f in decl.iter() {
                    let at = names
                        .iter()
                        .position(|n| *n == f.name)
                        .ok_or_else(|| gap(&format!("the missing field `{}`", f.name), line))?;
                    order.push(at);
                }
                let parts = vs;
                self.record_into(m, b, dest, &decl, &l, &order, parts, line)?;
            }
            Rhs::Make(Ctor::Array, vs) => match self.cx.resolve(ty) {
                ref arr_ty if let Some(inner) = arr_ty.array_of() => {
                    let parts = vs;
                    self.array_lit_heap(m, b, dest, &inner, parts, taken, line, true)?;
                }
                t => match t.as_inline() {
                    Some((Intrinsic::ArrayN, inner, n)) if n == vs.len() => {
                        let parts = vs;
                        self.fixed_elems(m, b, dest, inner, parts, line)?;
                        dest.addr(b, 0);
                    }
                    Some((Intrinsic::BoundedArray, inner, n)) if vs.len() <= n => {
                        let parts = vs;
                        self.bounded_into(m, b, dest, ty, inner, parts, line)?;
                        dest.addr(b, 0);
                    }
                    _ => return internal("an array literal the row does not place", line),
                },
            },
            Rhs::Make(Ctor::Map, vs) => {
                let parts = vs;
                self.map_into(m, b, dest, ty, parts, line)?;
                dest.addr(b, 0);
            }
            Rhs::Make(Ctor::Try(name), vs) => {
                let [v] = vs.as_slice() else {
                    return internal(&format!("`{name}?` at this arity"), line);
                };
                let operand = |s: &mut Self, m: &mut Log, b: &mut Frame, base: &Type| {
                    s.core_val(m, b, v, base, line)
                };
                self.try_construct(m, b, name, line, operand, |_, _| dest)?;
            }
            _ => return internal("a made layout this walk does not build", line),
        }
        // This walk writes the in-place build's bytes itself.
        self.dest_used = false;
        b.ins(&Instruction::Drop);
        b.ins(&Instruction::Drop);
        Ok(())
    }

    /// Whether this walk stores a part of a made layout through [`Fn_::part`]: a value in
    /// one wasm local. [`Fn_::agg_part`] stores a layout part.
    fn core_part_ty(&self, t: &Type) -> bool {
        self.core_framed(t) || self.core_unit(t)
    }

    /// Whether a name of `t` gets a place of its own: a value in one wasm local, as a
    /// `String`, a stream cursor and a vector are. [`Fn_::place_for`] allocates it; a
    /// layout takes its slot in the make arm. A `where` type has its base's place.
    fn core_framed(&self, t: &Type) -> bool {
        matches!(self.cx.repr(t, 0), Ok(Repr::Scalar(_)))
    }

    /// Whether `t` is Unit: a name of it needs no place, a read of it writes nothing, and
    /// its `let` or store emits only the right-hand side's effects.
    fn core_unit(&self, t: &Type) -> bool {
        self.cx.repr(t, 0) == Ok(Repr::Unit)
    }

    /// Whether `v` names a layout, which a read position takes as its address
    /// ([`Fn_::core_val`]); [`Fn_::pack_key`] packs a map key from there. A layout of a
    /// validated type was checked where it was made.
    fn core_layout_name(&self, v: &Val) -> bool {
        let body = self.body();
        matches!(v, Val::Name(n) if {
            let t = &body.names[n.index()].ty;
            matches!(self.cx.repr(t, 0), Ok(Repr::Agg(_)))
        })
    }

    /// Whether this walk can push `v`: a name it frames or a literal it writes
    /// ([`Fn_::core_val`]). [`Fn_::core_operand`] answers what an arithmetic row computes
    /// with.
    fn core_val_readable(&self, v: &Val) -> bool {
        let body = self.body();
        match v {
            Val::Name(n) => {
                let ty = &body.names[n.index()].ty;
                self.core_framed(ty) || self.core_unit(ty)
            }
            Val::Lit(l) => !matches!(l, Lit::Const(_) | Lit::Opaque(_)),
        }
    }

    /// Whether a row calls a variant constructor, which is a made layout, not a `call`.
    fn core_ctor(&self, rhs: &Rhs) -> bool {
        core_ctor_name(rhs).is_some()
    }

    /// The `let` rows that bind `n`. Built once per body, as the tables below are: a
    /// rebuild or a scan per name made the screens quadratic in the body.
    fn lets_of(&self, n: Name) -> &[(Name, &'a Rhs)] {
        self.facts().lets.of(n)
    }

    /// The value of the one `let` that binds `n`; `None` where none or two do.
    fn one_let(&self, n: Name) -> Option<&'a Rhs> {
        match self.lets_of(n) {
            [(_, rhs)] => Some(*rhs),
            _ => None,
        }
    }

    /// Each capability a row writes `n` with ([`core_written`]).
    fn written_of(&self, n: Name) -> &[(Name, Option<Capability>)] {
        self.facts().written.of(n)
    }

    fn facts(&self) -> &BodyFacts<'a> {
        self.facts.get_or_init(|| {
            let body = self.body();
            let (mut lets, mut written, mut binders) = (Vec::new(), Vec::new(), Vec::new());
            for s in &body.stmts {
                core_lets(s, &mut lets);
                core_written(&body.names, s, true, &mut written);
                core_switched(s, true, &mut binders);
            }
            let names = body.names.len();
            let mut f = BodyFacts {
                lets: ByName::new(lets, names),
                written: ByName::new(written, names),
                binders: vec![false; names],
                stores: vec![0; names],
            };
            binders.iter().for_each(|n| f.binders[n.index()] = true);
            for (s, _) in vyrn_frontend::core::rows(&body.stmts) {
                if let St::Store {
                    place: vyrn_frontend::core::Place::Name(m),
                    ..
                } = s
                {
                    f.stores[m.index()] += 1;
                }
            }
            f
        })
    }

    /// Each fixed literal a `@list` row takes, with the name the row binds: `let l = [..]`
    /// at `[T; n]`, then `let a = @list(l)` at `Array<T>`. The literal is made at the
    /// growable type and `a` takes its place, so no fixed copy exists.
    fn core_lists(&self) -> &[(Name, Name)] {
        self.lists.get_or_init(|| self.core_lists_of_body())
    }

    fn core_lists_of_body(&self) -> Vec<(Name, Name)> {
        let body = self.body();
        (self.facts().lets.rows.iter())
            .filter_map(|(a, rhs)| match rhs {
                Rhs::Call {
                    kind: Callee::Reserved,
                    callee,
                    args,
                    ..
                } if callee == "@list" => match args.as_slice() {
                    [(Arg::Val(Val::Name(l)), vyrn_frontend::ast::Capability::Consume)] => {
                        Some((*l, *a))
                    }
                    _ => None,
                },
                _ => None,
            })
            .filter(|(l, a)| {
                (self.lets_of(*l).iter()).any(|(_, r)| matches!(r, Rhs::Make(Ctor::Array, _)))
                    && matches!(
                        (self.cx.resolve(&body.names[l.index()].ty).as_inline(), self.cx.resolve(&body.names[a.index()].ty)),
                        (Some((Intrinsic::ArrayN, e, _)), g) if g.array_of() == Some(e)
                    )
            })
            .collect()
    }

    /// The type a made name is built at: the growable array a `@list` row
    /// takes it into ([`Fn_::core_lists`]), and its own type otherwise.
    fn core_made_ty(&self, n: Name) -> Type {
        let body = self.body();
        match self.core_lists().iter().find(|(l, _)| *l == n) {
            Some((_, a)) => body.names[a.index()].ty.clone(),
            None => body.names[n.index()].ty.clone(),
        }
    }

    /// The tag and payload types of the variant `name` of the sum `ty`, or `None` where
    /// there is none. The row's binding type picks the variant.
    fn core_variant(&self, ty: &Type, name: &str) -> Option<(u64, Vec<Type>)> {
        let Type::Enum(vs) = &*self.cx.resolved(ty) else {
            return None;
        };
        let i = vs.iter().position(|v| v.name == name)?;
        Some((i as u64, vs[i].payload.clone()))
    }

    /// Whether this walk builds the layout a row makes: a [`Rhs::Make`] literal, a lambda,
    /// or a [`Callee::Ctor`] call, which is the same build with a tag in front.
    fn core_makes(&self, ty: &Type, rhs: &Rhs) -> bool {
        match rhs {
            Rhs::Make(c, vs) => self.core_made(ty, c, vs),
            Rhs::Prim(Op::Closure(key), vs, _) => self.core_lambda(key, ty, vs),
            Rhs::Call { args, .. } => {
                let Some(callee) = core_ctor_name(rhs) else {
                    return false;
                };
                matches!(self.cx.repr(ty, 0), Ok(Repr::Agg(_)))
                    && self.core_variant(ty, callee).is_some_and(|(_, p)| {
                        p.len() == args.len()
                            && args.iter().zip(&p).all(|((a, _), t)| {
                                let Arg::Val(v) = a else {
                                    return false;
                                };
                                (self.core_val_readable(v) && self.core_part_ty(t))
                                    || self.core_payload_layout(v, t)
                            })
                    })
            }
            _ => false,
        }
    }

    /// Whether `v` is a layout name that fills a payload or part of `t` from its address.
    fn core_payload_layout(&self, v: &Val, t: &Type) -> bool {
        let body = self.body();
        matches!(v, Val::Name(n) if {
            let nt = &body.names[n.index()].ty;
            matches!(self.cx.repr(nt, 0), Ok(Repr::Agg(_)))
                && self.core_unchecked(nt, t)
                && self.cx.shape(nt) == self.cx.shape(t)
        })
    }

    /// Whether this walk builds the layout a [`Rhs::Make`] row states: an offset for every
    /// part, parts this walk emits, and no construction check the row does not carry.
    /// [`Fn_::core_built`] decides where a layout part's bytes come from.
    fn core_made(&self, ty: &Type, ctor: &Ctor, vs: &[Val]) -> bool {
        let body = self.body();
        let agg = |t: &Type| matches!(self.cx.repr(t, 0), Ok(Repr::Agg(_)));
        // A record of a validated type is its own: the constructor row after it checks its
        // cross-field `where`, or the checker proved it.
        let own = matches!(ctor, Ctor::Record(name, _) if ftypes::decl_name(&self.cx.sub(ty)) == Some(name));
        // An `Array` literal is its block's address, a scalar this walk builds the same way.
        let block = self.cx.resolved(ty).array_of().is_some();
        if !((agg(ty) || block) && (own || !self.checks(ty))) {
            return false;
        }
        if let Ctor::Closure(t) = ctor {
            return self.core_closure(ty, t, vs).is_some();
        }
        self.core_part_tys(ty, ctor, vs.len()).is_some_and(|tys| {
            vs.iter().zip(&tys).all(|(v, t)| {
                (self.core_val_readable(v) && self.core_part_ty(t))
                    || (agg(t)
                        && matches!(v, Val::Name(n)
                            if agg(&body.names[n.index()].ty)
                                && self.core_unchecked(&body.names[n.index()].ty, t)))
            })
        })
    }

    /// The type of each part of a record, an array or a map literal of `ty`,
    /// in the order the row lists the `n` parts, and the one operand of `T?(v)`
    /// at `T`'s base where the base is one wasm local ([`Fn_::try_construct`]).
    /// `None` when the row does not fill the layout exactly.
    fn core_part_tys(&self, ty: &Type, ctor: &Ctor, n: usize) -> Option<Vec<Type>> {
        match (ctor, &*self.cx.resolved(ty)) {
            (Ctor::Record(_, names), _) => {
                let decl = self.cx.fields(ty)?;
                if decl.len() != n || names.len() != n {
                    return None;
                }
                names
                    .iter()
                    .map(|nm| decl.iter().find(|f| f.name == *nm).map(|f| f.ty.clone()))
                    .collect()
            }
            (Ctor::Array, t) if let Some(inner) = t.array_of() => Some(vec![inner.clone(); n]),
            (Ctor::Array, t @ Type::App(Head::Intrinsic(_), _)) => match t.as_inline()? {
                (Intrinsic::ArrayN, inner, k) if k == n => Some(vec![inner.clone(); n]),
                (Intrinsic::BoundedArray, inner, k) if n <= k => Some(vec![inner.clone(); n]),
                _ => None,
            },
            // A key and a value per entry.
            (Ctor::Map, t)
                if let Some((k, v)) = t.map_of()
                    && n % 2 == 0 =>
            {
                Some(
                    (0..n)
                        .map(|i| if i % 2 == 0 { k.clone() } else { v.clone() })
                        .collect(),
                )
            }
            (Ctor::Try(name), _) if n == 1 => {
                let base = &self.cx.types.get(name)?.base;
                self.core_framed(base).then(|| vec![base.clone()])
            }
            // A function value that captures nothing has no part.
            (Ctor::Closure(_), _) if n == 0 => Some(Vec::new()),
            _ => None,
        }
    }

    /// Whether this walk builds the layout the row at `ss[i]` makes at `ty`. A layout part
    /// is written at its offset by its own row ([`Fn_::core_part_at`]), or copied from a
    /// name of its layout: one a reader bound, one that holds a place's address, or a
    /// temporary with a slot of its own because a row before the parent's leaves the list.
    fn core_built(&self, ss: &[St], i: usize, ty: &Type, rhs: &Rhs) -> bool {
        if !matches!(ss[i], St::Let(..)) || !self.core_makes(ty, rhs) {
            return false;
        }
        // A function value's captures are read into its capture box ([`Fn_::core_closure`]).
        let Rhs::Make(ctor, vs) = rhs else {
            return true;
        };
        if let Ctor::Closure(_) = ctor {
            return true;
        }
        let Some(tys) = self.core_part_tys(ty, ctor, vs.len()) else {
            return false;
        };
        vs.iter().zip(&tys).all(|(v, t)| {
            self.core_part_ty(t) || self.core_payload_layout(v, t) || self.core_part_of(ss, i, v)
        })
    }

    /// Whether the part `v` of the layout made at `ss[i]` is written at its
    /// offset by its own row ([`Fn_::core_part_at`]).
    fn core_part_of(&self, ss: &[St], i: usize, v: &Val) -> bool {
        let Val::Name(n) = v else {
            return false;
        };
        let lists = self.core_lists();
        let n = &lists.iter().find(|(_, a)| a == n).map_or(*n, |(l, _)| *l);
        ss[..i]
            .iter()
            .rposition(|s| matches!(s, St::Let(l, _) if l == n))
            .and_then(|k| self.core_part_at(ss, k))
            .is_some_and(|at| at.row == i)
    }

    /// Where the row at `ss[i]` makes a part of a record or array literal, or of a variant's
    /// boxed payload. A variant or a literal is built at the part's type.
    ///
    /// The parent's storage is taken before the part's row ([`Fn_::core_part_dest`]), and
    /// every row stays in place, so no effect moves. No row between leaves the list, so an
    /// early part never sits in storage no row owns. The temporary occurs twice, in its
    /// `let` and in the parent, and once more in its `where` row ([`Fn_::core_ruled`]),
    /// so no release row reads it.
    fn core_part_at(&self, ss: &[St], i: usize) -> Option<PartAt> {
        let body = self.body();
        let St::Let(t, rhs) = &ss[i] else {
            return None;
        };
        // A resume runs the row's start again, which would take the part's buffer twice.
        if ss[i].awaits().is_some() {
            return None;
        }
        // An `Array` is a word its parent reads from a local, like any scalar part.
        // A literal a `@list` row takes is made at the array type.
        let made = (self.core_lists().iter())
            .find(|(l, _)| l == t)
            .map_or(*t, |&(_, a)| a);
        if self
            .cx
            .resolved(&body.names[made.index()].ty)
            .array_of()
            .is_some()
        {
            return None;
        }
        let made =
            matches!(rhs, Rhs::Make(..) | Rhs::Prim(Op::Closure(_), ..)) || self.core_ctor(rhs);
        let taken = self.core_take_part(rhs);
        let ruled = self.core_ruled(ss, i);
        if body.names[t.index()].binding.is_some()
            || self.core_w.occurs.get(t.index()) != Some(&(2 + ruled as u32))
            || !(made || taken || self.core_agg_call(rhs))
        {
            return None;
        }
        // A literal is made at the part's type, and a call's result or a
        // taken field must already have its layout.
        let fits = |part: &Type| {
            if made {
                self.core_makes(part, rhs)
            } else {
                self.core_payload_layout(&Val::Name(*t), part)
            }
        };
        // A literal a `@list` row takes is a part under the name that row
        // binds ([`Fn_::core_lists`]).
        let named = self
            .core_lists()
            .iter()
            .find(|(l, _)| l == t)
            .map_or(*t, |(_, a)| *a);
        let j = (i + 1..ss.len()).find(|&j| match &ss[j] {
            St::Let(_, Rhs::Make(_, ps)) => ps.contains(&Val::Name(named)),
            St::Let(_, r @ Rhs::Call { args, .. }) if self.core_ctor(r) => {
                args.iter().any(|(v, _)| *v == Arg::Val(Val::Name(named)))
            }
            _ => false,
        })?;
        if ss[i + 1..j].iter().any(core_leaves) {
            return None;
        }
        let St::Let(parent, prhs) = &ss[j] else {
            return None;
        };
        let made = self.core_made_ty(*parent);
        let ty = if self.core_lands(ss, j, &self.core_w.reads) {
            &self.ret_ty
        } else {
            &made
        };
        let (ctor, ps) = match prhs {
            Rhs::Make(c, ps) => (c, ps),
            Rhs::Call { args, .. } => {
                let (_, payload) = self.core_variant(ty, core_ctor_name(prhs)?)?;
                let at = args
                    .iter()
                    .position(|(v, _)| *v == Arg::Val(Val::Name(named)))?;
                let part = payload.get(at)?.clone();
                let Ok(Repr::Agg(l)) = self.cx.repr(&part, 0) else {
                    return None;
                };
                return (self.word2(&part).ok()? == Word::Boxed && fits(&part)).then_some(PartAt {
                    row: j,
                    parent: *parent,
                    off: 0,
                    into: PartIn::Box(l.size),
                    ty: part,
                });
            }
            _ => return None,
        };
        let at = ps.iter().position(|v| *v == Val::Name(named))?;
        let (part, off, into) = match (ctor, self.cx.resolve(ty)) {
            (Ctor::Record(_, names), _) => {
                let Ok(Repr::Agg(l)) = self.cx.repr(ty, 0) else {
                    return None;
                };
                let decl = self.cx.fields(ty)?;
                let k = decl.iter().position(|f| f.name == names[at])?;
                (decl[k].ty.clone(), l.fields[k], PartIn::Parent)
            }
            (Ctor::Array, Type::App(Head::Intrinsic(Intrinsic::ArrayN), args)) => {
                let (inner, n) = inline(&args, 0).ok()?;
                if n != ps.len() {
                    return None;
                }
                let off = self.stride(inner, 0).ok()? * at as u32;
                (inner.clone(), off, PartIn::Parent)
            }
            (Ctor::Array, t) if t.array_of().is_some() => {
                let inner = t.into_array().expect("an array");
                let off = arr_data_at() + self.stride(&inner, 0).ok()? * at as u32;
                let bytes = arr_data_at() + self.extent(&inner, ps.len(), 0).ok()?;
                (inner, off, PartIn::Buffer(bytes))
            }
            (Ctor::Array, Type::App(Head::Intrinsic(Intrinsic::BoundedArray), args)) => {
                let (inner, n) = inline(&args, 0).ok()?;
                let Ok(Repr::Agg(l)) = self.cx.repr(ty, 0) else {
                    return None;
                };
                if ps.len() > n {
                    return None;
                }
                let off = l.fields[bounded_array::INLINE] + self.stride(inner, 0).ok()? * at as u32;
                (inner.clone(), off, PartIn::Parent)
            }
            _ => return None,
        };
        fits(&part).then_some(PartAt {
            row: j,
            parent: *parent,
            off,
            into,
            ty: part,
        })
    }

    /// Whether a `where` row checks the validated record the row at `ss[i]` makes
    /// (`core::Builder`'s `bind`). A part made in its parent's storage is checked
    /// there, before the parent's row: no slot, no copy.
    fn core_ruled(&self, ss: &[St], i: usize) -> bool {
        let St::Let(t, _) = &ss[i] else {
            return false;
        };
        matches!(ss[i + 1..].iter().find(|s| !matches!(s, St::Check(_))),
            Some(St::Do { rhs, .. }) if self.core_checks_made(rhs).is_some_and(|(_, n)| n == *t))
    }

    /// Whether a row takes a layout out of a field, which in part position
    /// moves the header to the part's offset ([`Fn_::core_part_at`]). The
    /// field is a hole from the take on, and the release of its root carries
    /// the hole ([`vyrn_frontend::core::Body::drop_holes`]).
    fn core_take_part(&self, rhs: &Rhs) -> bool {
        matches!(rhs, Rhs::Take(p @ vyrn_frontend::core::Place::Field(..))
        if self.core_place_ty( p).is_some_and(|t| {
            matches!(self.cx.repr(&t, 0), Ok(Repr::Agg(_)))
        }))
    }

    /// Where the row at `ss[i]` writes a part of its parent ([`Fn_::core_part_at`]): a box
    /// for a variant's payload, a heap array's buffer, or the parent's storage (the
    /// caller's where the parent lands there, its offset in its own parent, or a slot).
    /// The first such part takes the parent's storage or buffer.
    fn core_part_dest(
        &mut self,
        b: &mut Frame,
        ss: &[St],
        i: usize,
        line: usize,
    ) -> Result<Option<Dest>, String> {
        let body = self.body();
        let Some(PartAt {
            row: j,
            parent: p,
            off,
            into,
            ..
        }) = self.core_part_at(ss, i)
        else {
            return Ok(None);
        };
        let St::Let(t, _) = &ss[i] else {
            return Ok(None);
        };
        if let Some(d) = self.core_w.built[t.index()] {
            return Ok(Some(d));
        }
        let d = match into {
            PartIn::Box(bytes) => Dest::Addr(self.heap_buf(b, bytes), 0),
            PartIn::Buffer(bytes) => {
                let buf = match self.core_w.bufs[p.index()] {
                    Some(buf) => buf,
                    None => self.heap_buf(b, bytes),
                };
                self.core_w.bufs[p.index()] = Some(buf);
                Dest::Addr(buf, off)
            }
            PartIn::Parent => {
                let base = match self.core_w.built[p.index()] {
                    Some(d) => d,
                    None if self.core_lands(ss, j, &self.core_w.reads) => {
                        Dest::Addr(self.core_out(line)?, 0)
                    }
                    None => match self.core_part_dest(b, ss, j, line)? {
                        Some(d) => d,
                        None => {
                            let r = self.cx.repr(&body.names[p.index()].ty, line)?;
                            Dest::Slot(self.core_slot(b, p, &r, line)?)
                        }
                    },
                };
                self.core_w.built[p.index()] = Some(base);
                base.at(off)
            }
        };
        self.core_w.built[t.index()] = Some(d);
        Ok(Some(d))
    }

    /// The storage of `x` where row `i` is `@t = f(.., x, ..)` and `f` leaves its result in the
    /// parameter `x` goes to ([`Sig::in_place`]), and the name whose frame slot the result takes
    /// over. The call runs in `x`'s own storage and moves nothing in where either:
    /// - the next row is `x = @t`. The store moves nothing, and `x` keeps its slot.
    /// - `x`'s extent ends at row `i` (`ended`) and `x` holds a frame slot of its own
    ///   ([`Walked::slot`]). No row reads `x` after the call, so `@t` takes the slot.
    ///
    /// Every other argument is a scalar or a layout in frame bytes apart from `x`'s, so none
    /// reads that storage while the callee writes it: `x = step(x, x.p)` reads a copy of `x.p`.
    fn core_back(&self, ss: &[St], i: usize) -> Option<(Dest, Place, Option<Name>)> {
        let body = self.body();
        let St::Let(
            t,
            Rhs::Call {
                callee,
                kind,
                solved,
                targets,
                args,
                ..
            },
        ) = &ss[i]
        else {
            return None;
        };
        if !targets.is_empty() {
            return None;
        }
        let k = self.core_sig(callee, *kind, solved, targets)?.in_place?;
        let (Arg::Val(Val::Name(x)), Capability::Consume) = args.get(k)? else {
            return None;
        };
        let stored = matches!(ss.get(i + 1), Some(St::Store {
                place: vyrn_frontend::core::Place::Name(s),
                value: Val::Name(v),
                releases: false,
                ..
            }) if s == x && v == t
                && body.names[t.index()].source.starts_with('@')
                && self.core_w.reads[t.index()] == 1);
        if !stored
            && !(self.core_w.extents.end(ss, *x) == Some(i) && self.core_w.slot.get(*x).is_some())
        {
            return None;
        }
        let (place, _) = self.core_place(*x)?;
        let d = match place {
            Place::Slot(off) => Dest::Slot(off),
            Place::Local(l) => Dest::Addr(l, 0),
            Place::Static(_) | Place::Words(_) => return None,
        };
        self.core_args_apart(*x, args, Some(k))
            .then_some((d, place, (!stored).then_some(*x)))
    }

    /// Whether the destination `d` of a call to `sig` lies apart from the storage of every
    /// `consume` layout argument in `args` but the one the result is left in
    /// ([`Sig::in_place`]). The callee reads such an argument at its address while it writes
    /// `d`, so [`Fn_::core_user_call`] passes a fresh slot instead of a destination this cannot
    /// prove apart. Frame bytes are apart from frame bytes they do not meet. A parameter's
    /// address names storage older than this frame, so it is apart from frame bytes and from a
    /// block this frame allocated for a part ([`Fn_::blocks`]); such a block is apart from frame
    /// bytes too. This function's own out-pointer is apart from frame bytes, and from a
    /// `consume` parameter's address because every caller proved it so by this rule.
    fn dest_apart(&self, d: Dest, sig: &Sig, args: &[(Arg, Capability)]) -> bool {
        // A [`Ret::Words`] callee writes no destination: its parts land after it returns.
        let Some(l) = sig.ret.out() else {
            return true;
        };
        let at = match d {
            Dest::Slot(o) => Some(Held::Frame(o..o + l.size)),
            Dest::Addr(o, _) if self.dest == Some(o) => Some(Held::Out(o)),
            Dest::Addr(o, _) if self.blocks.contains(&o) => Some(Held::Block),
            Dest::Addr(..) => None,
        };
        args.iter().enumerate().all(|(j, (arg, cap))| {
            let Arg::Val(v @ Val::Name(y)) = arg else {
                return true;
            };
            if *cap != Capability::Consume || Some(j) == sig.in_place || !self.core_layout_name(v) {
                return true;
            }
            let held = match self.core_place(*y) {
                Some((Place::Slot(s), ty)) => match self.cx.layout(&ty, 0) {
                    Ok(ly) => Held::Frame(s..s + ly.size),
                    Err(_) => return false,
                },
                Some((Place::Local(p), _)) if p < self.entry => Held::Param(p),
                // A name that holds a call's own slot by address ([`Fn_::core_slot`]'s span).
                Some((Place::Local(_), _)) => match self.core_w.slot.get(*y) {
                    Some((from, to)) => Held::Frame(from..to),
                    None => return false,
                },
                _ => return false,
            };
            match (at.as_ref(), held) {
                (Some(Held::Frame(a)), Held::Frame(b)) => a.end <= b.start || b.end <= a.start,
                (Some(Held::Frame(_) | Held::Block), Held::Param(_)) => true,
                (Some(Held::Block | Held::Out(_)), Held::Frame(_)) => true,
                (Some(Held::Out(o)), Held::Param(p)) => *o != p,
                _ => false,
            }
        })
    }

    /// Whether every layout argument in `args` but the `skip`th sits in frame bytes apart from
    /// `x`'s slot, so none reads the storage a callee writes when its result goes to `x`.
    fn core_args_apart(&self, x: Name, args: &[(Arg, Capability)], skip: Option<usize>) -> bool {
        let Some((place, ty)) = self.core_place(x) else {
            return false;
        };
        // The frame bytes a slot name holds, which no other held slot overlaps.
        let span = |p: Place, t: &Type| match p {
            Place::Slot(off) => (self.cx.layout(t, 0).ok()).map(|l| off..off + l.size),
            _ => None,
        };
        let apart = |y: &Name| {
            let (py, ty_y) = self.core_place(*y)?;
            let (sx, sy) = (span(place, &ty)?, span(py, &ty_y)?);
            Some(sx.end <= sy.start || sy.end <= sx.start)
        };
        args.iter().enumerate().all(|(j, (arg, _))| match arg {
            _ if Some(j) == skip => true,
            Arg::Val(v) if !self.core_layout_name(v) => true,
            Arg::Val(Val::Name(y)) => apart(y) == Some(true),
            _ => false,
        })
    }

    /// The slot of the join `j` where row `i` is `@t = f(..)` of a layout and the next row is
    /// `j = @t` ([`Fn_::core_joins`]): the call writes the join's slot, and the store moves
    /// nothing. Takes the join's slot if no branch before took it; a later branch's arguments
    /// must lie apart from it.
    fn core_join_dest(
        &mut self,
        b: &mut Frame,
        ss: &[St],
        i: usize,
        line: usize,
    ) -> Result<Option<(Dest, Place)>, String> {
        let body = self.body();
        let (
            St::Let(t, Rhs::Call { args, .. }),
            Some(St::Store {
                place: vyrn_frontend::core::Place::Name(j),
                value: Val::Name(v),
                releases: false,
                ..
            }),
        ) = (&ss[i], ss.get(i + 1))
        else {
            return Ok(None);
        };
        let (ti, ji) = (&body.names[t.index()], &body.names[j.index()]);
        if v != t
            || !ti.source.starts_with('@')
            || self.core_w.reads[t.index()] != 1
            || !self.core_as_is(&ti.ty, &ji.ty)
            || !self.core_joins(*j)
        {
            return Ok(None);
        }
        match self.core_place(*j) {
            // A fresh slot, which no argument's storage overlaps.
            None => self.core_join_slot(b, *j, line)?,
            Some(_) if !self.core_args_apart(*j, args, None) => return Ok(None),
            Some(_) => {}
        }
        Ok(match self.core_place(*j) {
            Some((p @ Place::Slot(off), _)) => Some((Dest::Slot(off), p)),
            _ => None,
        })
    }

    /// Gives the join `n` ([`Fn_::core_joins`]) its slot, at the first row that writes it.
    /// A join that picks a place ([`Fn_::core_picks`]) takes a local for the address.
    fn core_join_slot(&mut self, b: &mut Frame, n: Name, line: usize) -> Result<(), String> {
        let ty = self.body().names[n.index()].ty.clone();
        if self.core_picks(n) {
            let place = self.place_for(b, &Repr::Scalar(self.cx.width.val()), line)?;
            self.core_bind(b, n, place, ty);
            return Ok(());
        }
        let r = self.cx.repr(&ty, line)?;
        let off = self.core_slot(b, n, &r, line)?;
        self.core_bind(b, n, Place::Slot(off), ty);
        Ok(())
    }

    /// The local holding the caller's out-pointer.
    fn core_out(&self, line: usize) -> Result<u32, String> {
        self.dest
            .ok_or_else(|| defect("an aggregate result with no out-pointer", line))
    }

    fn core_stream_elem(&self, n: Name) -> Option<Type> {
        let body = self.body();
        self.cx
            .resolve(&body.names[n.index()].ty)
            .stream_of()
            .cloned()
    }

    /// Whether an element read of `base` is the read a stream's pull answers:
    /// a stream is pulled and never indexed.
    fn core_pulls(&self, base: &vyrn_frontend::core::Place) -> bool {
        matches!(base, vyrn_frontend::core::Place::Name(s) if self.core_stream_elem( *s).is_some())
    }

    /// A local holding the address of the layout `n`: its own, where its
    /// place is one, or a fresh one set from [`Fn_::core_addr_of`].
    fn core_addr_local(&self, b: &mut Frame, n: Name, line: usize) -> Result<u32, String> {
        if let Some((Place::Local(l), _)) = self.core_place(n) {
            return Ok(l);
        }
        self.core_addr_of(b, n, line)?;
        let l = b.addr_local();
        b.ins(&Instruction::LocalSet(l));
        Ok(l)
    }

    /// Pushes the address of the aggregate `n` holds: a slot's, or the one a parameter's
    /// local holds.
    /// Pushes the receiver `n` of a rebuild or a removal: an `Array`'s value, the address
    /// of any other layout.
    fn core_recv(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        n: Name,
        ty: &Type,
        line: usize,
    ) -> Result<(), String> {
        if self.cx.resolved(ty).array_of().is_some() {
            return self.core_val(m, b, &Val::Name(n), ty, line);
        }
        self.core_addr_of(b, n, line)
    }

    fn core_addr_of(&self, b: &mut Frame, n: Name, line: usize) -> Result<(), String> {
        let Some((place, _)) = self.core_place(n) else {
            return internal("a core name with no place", line);
        };
        match place {
            Place::Local(l) => {
                b.ins(&Instruction::LocalGet(l));
            }
            Place::Slot(_) | Place::Static(_) => {
                place.addr(b, 0);
            }
            Place::Words(_) => return internal("the address of a value in locals", line),
        }
        Ok(())
    }

    /// Binds the core name `n` at `place`. A name with a
    /// [`NameInfo::binding`] also goes on the scope.
    fn core_bind(&mut self, b: &mut Frame, n: Name, place: Place, ty: Type) {
        let body = self.body();
        let info = &body.names[n.index()];
        self.core_w.at[n.index()] = Some((place, ty.clone()));
        self.note(b, n, place, &ty);
        if info.binding.is_some() {
            self.scope.push((info.source.clone(), place, ty));
        }
    }

    /// The declaration a check row names: `T(v)` of a type with a `where`
    /// clause whose base is one wasm value.
    fn core_named(&self, callee: &str, kind: Callee) -> Option<&'a TypeDecl> {
        let decl = self
            .cx
            .types
            .get(callee)
            .filter(|d| d.predicate.is_some())?;
        (matches!(kind, Callee::Named | Callee::Proven)
            && matches!(self.cx.repr(&decl.base, 0), Ok(Repr::Scalar(_))))
        .then_some(decl)
    }

    /// The `where` check a validated record owes once made (`core::Builder`'s `bind`): the
    /// declaration, and the made layout `n` its constructor reads in place.
    fn core_checks_made(&self, rhs: &Rhs) -> Option<(&'a TypeDecl, Name)> {
        let body = self.body();
        let n = rhs.checks_rule(&body.names)?;
        let Rhs::Call { callee, .. } = rhs else {
            return None;
        };
        let decl = self
            .cx
            .types
            .get(callee)
            .filter(|d| d.predicate.is_some())?;
        matches!(self.cx.repr(&body.names[n.index()].ty, 0), Ok(Repr::Agg(_))).then_some((decl, n))
    }

    /// The signature this walk calls a [`Callee::Fn`] through; `None` for a callee whose
    /// emission is more than a `call`. `Cx::sigs` holds only the functions this module defines,
    /// without generics, higher-order shells and `std/runtime/memory` declarations.
    fn core_sig(
        &self,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
    ) -> Option<Sig> {
        if let Some((_, t)) = self.core_through(kind) {
            return self.value_sig(&t);
        }
        if let Some(t) = Target::called(callee, targets) {
            return Some(self.core_target(t)?.sig);
        }
        if !targets.is_empty() {
            let (f, targs, subst, bound) = self.core_ho(callee, kind, solved, targets)?;
            let key = vyrn_lower::spell(&f.name, &targs);
            return (self.cx)
                .signature(&ho_shell(self.cx, f, &subst, &bound).0, &key)
                .ok();
        }
        // A routed builtin is a call to the function its row names.
        let (callee, kind) = match core_builtin(self.cx, callee, kind) {
            Some(Spec::Routes(f)) => (*f, Callee::Bound),
            _ => (callee, kind),
        };
        if !kind.direct() {
            return None;
        }
        // A `modify` parameter crosses as the address of the caller's binding
        // ([`Fn_::core_args_readable`]); an aggregate result, through [`Fn_::out_ptr`].
        match self.core_instance(callee, kind, solved) {
            Some((f, targs, subst)) => {
                let key = vyrn_lower::spell(&f.name, &targs);
                self.cx.signature(&instance_shell(f, &subst), &key).ok()
            }
            None => self.cx.sigs.get(callee).cloned(),
        }
    }

    /// The generic function a call row names and the instance the checker solved for it.
    /// `None` for a callee with no type parameters.
    fn core_instance(
        &self,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
    ) -> Option<(&'p Function, Vec<Bound>, QuickMap<String, Bound>)> {
        let f = (self.cx.generics.get(callee).copied()).filter(|_| kind.direct())?;
        let (targs, subst) = solved_instance(f, solved)?;
        Some((f, targs, subst))
    }

    /// The specialization a call row names: the higher-order function, its type arguments and
    /// substitution, and the target of each `fn` parameter. `None` where a target has no
    /// [`FnTarget`] or a type parameter is unsolved.
    #[allow(clippy::type_complexity)]
    fn core_ho(
        &self,
        callee: &str,
        kind: Callee,
        solved: &[(String, Bound)],
        targets: &[Target],
    ) -> Option<(
        &'p Function,
        Vec<Bound>,
        QuickMap<String, Bound>,
        Vec<FnTarget>,
    )> {
        let f = (self.cx.higher_order.get(callee).copied()).filter(|_| kind.direct())?;
        let (targs, subst) = solved_instance(f, solved)?;
        let fns: Vec<&Type> = (f.params.iter())
            .map(|p| &p.ty)
            .filter(|t| matches!(t, Type::Fn(..)))
            .collect();
        if fns.len() != targets.len() {
            return None;
        }
        let bound = (targets.iter().zip(fns))
            .map(|(t, p)| match t {
                Target::Value(_) => self.core_dispatch(&ftypes::substitute(p, &subst)),
                t => self.core_target(t),
            })
            .collect::<Option<_>>()?;
        Some((f, targs, subst, bound))
    }

    /// The function a [`Target`] calls. `None` for a pass-through or a stored value, and for a
    /// function with a `modify` parameter, which no function value may name.
    fn core_target(&self, t: &Target) -> Option<FnTarget> {
        match t {
            Target::Fn(name) => {
                let sig = (self.cx.sigs.get(name)).filter(|s| !s.modify.iter().any(|m| *m))?;
                Some(FnTarget {
                    sig: sig.clone(),
                    ncaps: 0,
                })
            }
            Target::Lambda(key, caps, _, fns) => Some(FnTarget {
                sig: self.cx.lambda_sig(key, fns)?,
                ncaps: caps.len(),
            }),
            Target::Param(..) | Target::Value(_) => None,
        }
    }

    /// The target a stored value of the `fn` type `p` is: its signature's dispatcher, with the
    /// value as its one capture. The index is 0 until [`Fn_::core_call`] registers the dispatcher.
    fn core_dispatch(&self, p: &Type) -> Option<FnTarget> {
        let sig_ty = crate::normalize_fn_sig(&self.cx.sub(p), &self.cx.types);
        let Type::Fn(ptys, ret) = &sig_ty else {
            return None;
        };
        (self.cx.queries.borrow_mut()).push(Query::Dispatch(sig_ty.clone()));
        let index = (self.cx.reg.borrow().dispatch.sigs.iter())
            .find(|(t, _)| *t == sig_ty)
            .map_or(0, |(_, s)| s.index);
        let params: Vec<Type> = std::iter::once(sig_ty.clone())
            .chain(ptys.iter().cloned())
            .collect();
        Some(FnTarget {
            sig: Sig {
                index,
                modify: vec![false; params.len()],
                params,
                ret: self.cx.ret(ret, 0).ok()?,
                ret_ty: (**ret).clone(),
                in_place: None,
                waits: false,
            },
            ncaps: 1,
        })
    }

    /// The stored value a call row calls through, and its signature. `None`
    /// also for a parameter a specialization bound.
    fn core_through(&self, kind: Callee) -> Option<(Name, Type)> {
        let body = self.body();
        let n = kind.value()?;
        let info = &body.names[n.index()];
        // A call through a bound `fn` parameter goes to its binding, and a local
        // that shadows the parameter is a value like any other.
        if body.params.contains(&n) && self.fn_binds.contains_key(&info.source) {
            return None;
        }
        let sig_ty = crate::normalize_fn_sig(&self.cx.sub(&info.ty), &self.cx.types);
        matches!(sig_ty, Type::Fn(..)).then_some((n, sig_ty))
    }

    /// The signature a call through a value of `sig_ty` sees. Its index names no function; the
    /// call goes to the dispatcher ([`Fn_::core_call`]).
    fn value_sig(&self, sig_ty: &Type) -> Option<Sig> {
        let Type::Fn(ps, r) = sig_ty else {
            return None;
        };
        Some(Sig {
            index: 0,
            modify: vec![false; ps.len()],
            params: ps.clone(),
            ret: self.cx.ret(r, 0).ok()?,
            ret_ty: (**r).clone(),
            in_place: None,
            waits: self.cx.world.waits_through(sig_ty),
        })
    }

    /// The function type and the target of a function value a row makes from the captures
    /// `parts`. `None` where `ty` is no function type.
    fn core_closure(&self, ty: &Type, t: &Target, parts: &[Val]) -> Option<(Type, FnTarget)> {
        let body = self.body();
        let sig_ty = crate::normalize_fn_sig(&self.cx.sub(ty), &self.cx.types);
        if !matches!(sig_ty, Type::Fn(..)) {
            return None;
        }
        let target = self.core_target(t)?;
        let readable = parts.iter().all(|v| {
            matches!(v, Val::Name(c)
                if self.core_val_readable( v)
                    || self.core_payload_layout( v, &body.names[c.index()].ty))
        });
        (target.ncaps == parts.len() && readable).then_some((sig_ty, target))
    }

    /// Whether this walk makes the lambda `key` at `ty` ([`Fn_::core_make`]'s screen). The row
    /// lists the captures in the lifted signature's order, its frame's ([`Fn_::lambda_frame`]),
    /// and each is a name this walk reads.
    fn core_lambda(&self, key: &str, ty: &Type, vs: &[Val]) -> bool {
        let body = self.body();
        let sig_ty = crate::normalize_fn_sig(&self.cx.sub(ty), &self.cx.types);
        let (Type::Fn(ptys, _), Some(_), Some((_, params))) =
            (&sig_ty, self.literal(key), self.lambda_frame(key))
        else {
            return false;
        };
        matches!(self.cx.repr(&sig_ty, 0), Ok(Repr::Agg(_)))
            && params.len() == ptys.len()
            && vs.iter().all(|v| {
                matches!(v, Val::Name(c)
                    if self.core_val_readable( v)
                        || self.core_payload_layout( v, &body.names[c.index()].ty))
            })
    }

    /// An operator with its operands read off the row. [`Fn_::bin_ins`] and [`Fn_::un_ins`]
    /// choose the instruction.
    fn core_prim(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        op: &Op,
        vs: &[Val],
        line: usize,
    ) -> Result<Type, String> {
        match (op, vs) {
            (Op::Un(_) | Op::Bin(_), [v, ..]) if let Some(of) = self.wide(v) => {
                self.wide_prim(m, b, op, vs, of, line)
            }
            (Op::Un(u), [v]) => {
                let t = self.cx.resolve(&self.core_ty(v, &Type::Int));
                self.core_val(m, b, v, &t, line)?;
                self.un_ins(b, *u, &t, line)
            }
            // A conversion is the operand at its own type, then the coercion plan's rungs.
            (Op::Conv(to), [v]) => {
                let from = self.core_ty(v, &Type::Int);
                self.core_val(m, b, v, &from, line)?;
                self.coerce(m, b, &from, to, line)?;
                Ok(to.clone())
            }
            // A String operator is a call; the builder states its operand releases as rows.
            (Op::Bin(o), [l, r]) if self.core_str_op(*o, l, r) => {
                self.core_val(m, b, l, &Type::string(), line)?;
                if let (BinOp::Match, Val::Lit(Lit::Str(pat))) = (o, r) {
                    self.str_match(m, b, r, pat, line)?;
                    return Ok(Type::Bool);
                }
                self.core_val(m, b, r, &Type::string(), line)?;
                self.str_bin(b, *o, line)
            }
            (Op::Bin(o), [l, r]) if self.core_code_concat(*o, l, r) => {
                let Some(g) = self.cx.gen else {
                    return unsupported("`+` outside a generator", line);
                };
                let code = Type::Named("Code".into());
                self.core_val(m, b, l, &code, line)?;
                self.core_val(m, b, r, &code, line)?;
                b.ins(&Instruction::Call(g.concat));
                Ok(code)
            }
            (Op::Bin(o), [l, r]) => {
                // A float literal takes its sibling's type: `0.0 - o` with `o: Float32` runs
                // at `Float32`. An integer literal widens by [`Fn_::op_width`] below.
                let lt = match (l, r) {
                    (Val::Lit(Lit::Float(_)), Val::Name(_)) => self.core_ty(r, &Type::Int),
                    _ => self.core_ty(l, &Type::Int),
                };
                let lt = self.cx.resolve(&lt);
                self.core_val(m, b, l, &lt, line)?;
                let opty = match Num::of(&lt) {
                    Some(n) if n == Num::PLAIN && matches!(r, Val::Name(_)) => {
                        let rt = self.core_ty(r, &lt);
                        self.op_width(&lt, Some(&rt))
                    }
                    _ => lt.clone(),
                };
                if opty != lt {
                    self.coerce(m, b, &lt, &opty, line)?;
                }
                self.core_val(m, b, r, &opty, line)?;
                let mut rows = [None, None];
                if !o.row().traps.is_empty() && Num::of(&opty).is_some() {
                    let Some(k) = self.core_w.checks.iter().rposition(|(c, _)| {
                        matches!(&c.guard, Guard::NonZero(d) | Guard::Below(d, _) if d == r)
                    }) else {
                        return internal("a runtime check the core did not state", line);
                    };
                    // A signed quotient's row follows its divisor's.
                    let quotient = |c: &Check| matches!(&c.guard, Guard::NoOverflow(x, d, _) if x == l && d == r);
                    for (j, row) in [k, k + 1].into_iter().zip(&mut rows) {
                        if let Some((c, ran)) = self
                            .core_w
                            .checks
                            .get_mut(j)
                            .filter(|(c, _)| j == k || quotient(c))
                        {
                            *ran = true;
                            let check = c.clone();
                            *row = self.row(m, b, check);
                        }
                    }
                }
                self.bin_ins(m, b, *o, &opty, &lt, rows, line)
            }
            _ => internal("an operator of this arity", line),
        }
    }

    /// Emits operand `i` of the call to `name` at `want`, or at the type it carries where `want` is
    /// `None`, and returns that type. A call with no operand `i` is refused.
    #[allow(clippy::too_many_arguments)]
    fn core_arg(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        name: &str,
        args: &[(Val, Capability)],
        i: usize,
        want: Option<&Type>,
        line: usize,
    ) -> Result<Type, String> {
        let Some((v, _)) = args.get(i) else {
            return unsupported(&format!("`{name}` with too few operands"), line);
        };
        let t = want.cloned().unwrap_or_else(|| self.core_ty(v, &Type::Int));
        self.core_val(m, b, v, &t, line)?;
        Ok(t)
    }

    /// One value: the name's own place, or the literal the row names.
    fn core_val(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        v: &Val,
        want: &Type,
        line: usize,
    ) -> Result<(), String> {
        let body = self.body();
        let got = match v {
            Val::Name(n) => {
                // The operand stack already holds it.
                if self.core_w.held == Some(*n) {
                    self.core_w.held = None;
                    let ty = body.names[n.index()].ty.clone();
                    return self.coerce(m, b, &ty, want, line);
                }
                if self.core_unit(&body.names[n.index()].ty) {
                    return Ok(());
                }
                let Some((place, ty)) = self.core_place(*n) else {
                    return internal("a core name with no place", line);
                };
                match place {
                    Place::Local(l) => {
                        b.ins(&Instruction::LocalGet(l));
                    }
                    // A layout pushes its address, as the `Expr::Var` arm does.
                    _ if matches!(self.cx.repr(&ty, line)?, Repr::Agg(_))
                        && place.addr(b, 0).is_some() => {}
                    _ => return internal("a core name that is not a local", line),
                }
                ty
            }
            // A literal is emitted at its own type and coerced: an integer literal is an
            // `Int64` that its destination narrows.
            Val::Lit(l) => match l {
                Lit::Int(n) => {
                    b.ins(&Instruction::I64Const(*n));
                    Type::Int
                }
                Lit::Byte(n) => {
                    b.ins(&Instruction::I64Const(i64::from(*n)));
                    Type::Int
                }
                Lit::Bool(v) => {
                    b.ins(&Instruction::I32Const(i32::from(*v)));
                    Type::Bool
                }
                Lit::Float(f) => {
                    b.ins(&Instruction::F64Const((*f).into()));
                    Type::Float
                }
                Lit::Str(s) => {
                    let at = m.intern(s);
                    b.hole(at.0);
                    Type::string()
                }
                Lit::Const(_) | Lit::Opaque(_) => {
                    return internal("a value the row does not name", line)
                }
            },
        };
        self.coerce(m, b, &got, want, line)
    }

    /// The result of a `std/runtime/memory` primitive call; `None` for another callee or an arity the
    /// table does not state.
    fn core_mem_ty(&self, callee: &str, args: usize) -> Option<Type> {
        let &(prim, decl) = self.cx.mem.get(callee)?;
        match (prim, args) {
            ("addr", 1) => return Some(self.cx.width.integer()),
            ("adopt", 1) => return Some(Type::Param("T".into())),
            _ => {}
        }
        mem_ins(self.cx, prim)?;
        (decl.params.len() == args).then(|| decl.ret.clone())
    }

    /// The checker's type of `v`; `lit` for an integer or byte literal.
    fn core_ty(&self, v: &Val, lit: &Type) -> Type {
        let body = self.body();
        match v {
            Val::Name(n) => body.names[n.index()].ty.clone(),
            Val::Lit(Lit::Bool(_)) => Type::Bool,
            Val::Lit(Lit::Float(_)) => Type::Float,
            Val::Lit(Lit::Str(_)) => Type::string(),
            Val::Lit(_) => lit.clone(),
        }
    }

    /// Whether the core's rows carry this whole body, so this walk may emit it. A screen, not a
    /// judgement: a refused body is emitted from the AST.
    fn core_walkable(&self) -> bool {
        let body = self.body();
        // An aggregate result crosses through the caller's out-pointer ([`Fn_::core_lands`]).
        // A result checked where it is returned is refused, because the row states no check;
        // a value of the result's own validated type was checked where it was made.
        if self.ret.layout().is_some() && self.checks(&self.ret_ty) {
            let crosses = body.stmts.iter().flat_map(St::rows).any(|(x, _)| {
                matches!(x, St::Return { value: Some(v), .. }
                    if !matches!(v, Val::Name(r) if body.names[r.index()].ty == self.ret_ty))
            });
            if crosses {
                return false;
            }
        }
        let mut binders = Vec::new();
        for st in &body.stmts {
            core_switched(st, false, &mut binders);
        }
        let mut binder = vec![false; body.names.len()];
        binders.iter().for_each(|b| binder[b.index()] = true);
        let occurs = body.occurrences();
        for (n, info) in body.names.iter().enumerate() {
            // Every name a row names needs a place. It is one of: a wasm local (a `where` type
            // is not one, it is a `check` row the core does not carry); a layout parameter,
            // whose local holds the caller's address; a layout this walk makes; a layout read
            // out of a place ([`Fn_::core_alias`], [`Fn_::core_copies`], [`Fn_::core_walked`]);
            // a layout bound by a move ([`Fn_::core_renames`]) or by `blackBox` of a name; a
            // payload binder ([`Fn_::core_payload`]); an aggregate call result
            // ([`Fn_::out_ptr`]); a layout `if` or `match` join ([`Fn_::core_joins`]).
            // [`Fn_::core_val_readable`] refuses reading a layout as a value. A Unit name
            // and a name no row names need no place.
            if occurs[n] != 0
                && !(self.core_framed(&info.ty)
                    || self.core_unit(&info.ty)
                    || (body.params.contains(&Name(n as u32))
                        && matches!(self.cx.repr(&info.ty, 0), Ok(Repr::Agg(_)))))
                && !(!self.annotated_apart(info)
                    && self.lets_of(Name(n as u32)).iter().any(|(b, rhs)| {
                        self.core_makes(&self.core_made_ty(*b), rhs)
                            || self.core_agg_call(rhs)
                            || self.core_take_part(rhs)
                            || self.core_rebuild(rhs)
                            || self.core_barrier(rhs).is_some()
                            || matches!(rhs, Rhs::Read(vyrn_frontend::core::Place::Elem(s, _))
                                    if self.core_pulls( s))
                    }))
                && self.core_alias(Name(n as u32)).is_none()
                && self.core_copies(Name(n as u32)).is_none()
                && self.core_renames(Name(n as u32)).is_none()
                && !self.core_lists().iter().any(|(_, a)| a.index() == n)
                && !binder[n]
                && !self.core_walked(Name(n as u32))
                && !self.core_joins(Name(n as u32))
            {
                return false;
            }
        }
        // The core types a `let` by its value except where it states the annotation's check,
        // so an annotated check on a binding of another type is one the rows do not state.
        if self.annotates_a_check() {
            return false;
        }
        let reads = body.reads();
        self.core_readable(&body.stmts, &reads, &[])
    }

    /// Whether a name's `let` annotates a type that is not the name's own as is
    /// ([`Fn_::core_as_is`]). A made layout is built into the annotation's layout, and this walk
    /// builds into the value's type, so the row does not state the annotation's layout.
    fn annotated_apart(&self, info: &NameInfo) -> bool {
        (info.annotation.as_ref()).is_some_and(|t| !self.core_as_is(&info.ty, t))
    }

    /// Whether a `let` annotates a `where` type and binds a name of another type: a check the
    /// rows do not state.
    fn annotates_a_check(&self) -> bool {
        (self.body().names.iter()).any(|i| {
            (i.annotation.as_ref()).is_some_and(|t| self.checks(t) && i.ty != *self.cx.sub(t))
        })
    }

    /// Whether a value of `from` lands in a place of `to` with no check: `to` has no `where`
    /// clause, or it is `from`, whose value was checked where it was made.
    fn core_unchecked(&self, from: &Type, to: &Type) -> bool {
        !self.checks(to) || self.cx.sub(from) == self.cx.sub(to)
    }

    /// Whether `t`, under this instance's type arguments, names a declaration with a `where`
    /// clause, so a value of it is checked where it is made or stored.
    fn checks(&self, t: &Type) -> bool {
        ftypes::ruled(&self.cx.sub(t), &self.cx.types)
    }

    /// The name `blackBox` is given, where `rhs` is a call of it: a layout's
    /// result is that name's own address.
    fn core_barrier(&self, rhs: &Rhs) -> Option<Name> {
        match rhs {
            Rhs::Call {
                callee, kind, args, ..
            } if matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Barrier)) => {
                match args.as_slice() {
                    [(Arg::Val(Val::Name(x)), _)] => Some(*x),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether every statement of `ss` is one [`Fn_::core_stmts`] reads.
    /// `bound` holds the names with a place on the path to `ss`: the payload
    /// binders of the arms it is inside, and the names an enclosing list made
    /// before it, whose slots the walk holds to the end of their extent.
    fn core_readable(&self, ss: &[St], reads: &[u32], bound: &[Name]) -> bool {
        let body = self.body();
        // The names rows made, with their row. Built on the first compound row, so a list of
        // plain rows pays nothing; asking per row would scan `ss[..i]` each time.
        let made = std::cell::OnceCell::new();
        let path = |i: usize| -> Vec<Name> {
            let made = made.get_or_init(|| {
                (ss.iter().enumerate())
                    .filter_map(|(j, p)| match p {
                        St::Let(l, rhs)
                            if matches!(rhs, Rhs::Make(..))
                                || self.core_ctor(rhs)
                                || self.core_agg_call(rhs)
                                || self.core_barrier(rhs).is_some() =>
                        {
                            Some((j, *l))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            let before = made.partition_point(|&(j, _)| j < i);
            let names = made[..before].iter().map(|&(_, l)| l);
            bound.iter().copied().chain(names).collect()
        };
        ss.iter().enumerate().all(|(i, s)| match s {
            // A made layout is built into the name's slot, held to the end of its extent, or
            // into the caller's storage when the `return` after it hands it back
            // ([`Fn_::core_lands`]).
            St::Let(n, rhs)
                if matches!(rhs, Rhs::Make(..) | Rhs::Prim(Op::Closure(_), ..))
                    || self.core_ctor(rhs) =>
            {
                let part = self.core_part_at(ss, i);
                let made = self.core_made_ty(*n);
                let ty = match &part {
                    Some(at) => &at.ty,
                    None if self.core_lands(ss, i, reads) => &self.ret_ty,
                    None => &made,
                };
                self.core_built(ss, i, ty, rhs)
            }
            // An aggregate call result has its own slot: one the `let` takes before the call,
            // the storage the call wrote, or the caller's storage.
            St::Let(_, rhs) if self.core_agg_call(rhs) => true,
            St::Let(_, Rhs::Take(_)) if self.core_part_at(ss, i).is_some() => true,
            St::Let(_, rhs) if self.core_rebuild(rhs) => true,
            St::Let(n, Rhs::Read(p)) if self.core_walked(*n) => self.core_place_ty(p).is_some(),
            // The head of a `for` over a stream: the element goes into a
            // place of its own, a local or a slot ([`Spec::Pulls`]).
            St::Let(
                _,
                Rhs::Call {
                    callee, kind, args, ..
                },
            ) if matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Pulls)) => {
                matches!(args.as_slice(), [(Arg::Val(Val::Name(s)), _)]
                    if self.core_stream_elem( *s).is_some())
            }
            St::Let(_, Rhs::Read(vyrn_frontend::core::Place::Elem(s, _))) if self.core_pulls(s) => {
                true
            }
            St::Let(n, _)
                if self.core_alias(*n).is_some()
                    || self.core_copies(*n).is_some()
                    || self.core_renames(*n).is_some()
                    || self.core_lists().iter().any(|(_, a)| a == n) =>
            {
                true
            }
            St::Let(_, rhs) => self.core_rhs_readable(rhs),
            St::Store { .. } if self.core_rebuilt(ss, i).is_some() => true,
            // A store into a place with an address, a name's slot or module state's static one.
            // A layout's value is a name of its type, whose bytes are copied.
            St::Store { place, value, .. } => {
                use vyrn_frontend::core::Place as At;
                let ty = match place {
                    At::Name(n) => Some(body.names[n.index()].ty.clone()),
                    At::Key(_, k) if !self.core_val_readable(k) && !self.core_layout_name(k) => {
                        None
                    }
                    At::Key(m, _) => match self.core_place_ty(m).map(|t| self.cx.resolve(&t)) {
                        Some(t) => t.into_map().map(|(_, v)| v),
                        _ => None,
                    },
                    p => self.core_place_ty(p),
                };
                // A value of the place's own validated type crosses nothing;
                // any other one is a check the row does not state.
                ty.is_some_and(|t| {
                    let fits = match self.cx.repr(&t, 0) {
                        Ok(Repr::Unit | Repr::Scalar(_)) => self.core_val_readable(value),
                        Ok(Repr::Agg(_)) => {
                            matches!(value, Val::Name(v)
                                    if self.core_as_is(&body.names[v.index()].ty, &t))
                        }
                        _ => false,
                    };
                    fits && match value {
                        Val::Name(n) => self.core_unchecked(&body.names[n.index()].ty, &t),
                        _ => !self.checks(&t),
                    }
                })
            }
            St::If {
                cond, then, els, ..
            } => {
                self.core_val_readable(cond)
                    && self.core_readable(then, reads, &path(i))
                    && self.core_readable(els, reads, &path(i))
            }
            St::Block { body: inner, .. } => self.core_readable(inner, reads, &path(i)),
            St::Loop { body: inner, .. } => self.core_readable(inner, reads, &path(i)),
            St::Break { .. } | St::Continue { .. } => true,
            // [`Fn_::core_switch`] needs a scrutinee this walk can take the address of, a tag
            // on every arm, and a place for every payload binder ([`Fn_::core_payload`]).
            St::Switch { on, arms, .. } => {
                let Val::Name(n) = on else {
                    return false;
                };
                // The place is one this walk bound (a made layout, or an enclosing switch's
                // payload binder) or the scope's.
                let path = path(i);
                let placed = path.contains(n)
                    || self.core_place(*n).is_some()
                    || self.core_alias(*n).is_some()
                    || self.core_copies(*n).is_some()
                    || self.core_renames(*n).is_some();
                placed
                    && self.sum_of(&body.names[n.index()].ty).is_some()
                    && arms.iter().all(|a| {
                        a.test
                            .reads()
                            .is_none_or(|h| self.core_framed(&body.names[h.index()].ty))
                            && a.binds
                                .iter()
                                .all(|bn| self.core_payload(&body.names[bn.index()].ty))
                            && self.core_readable(
                                &a.body[a.reads(on).len()..],
                                reads,
                                &[&path[..], &a.binds[..]].concat(),
                            )
                    })
            }
            // A release is the row's, at every exit, and the walk emits it
            // where it stands ([`Fn_::core_drop`]).
            St::Row { name, .. } => body.names[name.index()].binding.is_some(),
            // A `?` on an `Option` returns `None` with no value on the row,
            // which is the return type's tag and no value this walk writes.
            St::Return { value, .. } => match value {
                None => matches!(self.ret, Ret::Unit),
                Some(Val::Name(n)) if self.ret.layout().is_some() => {
                    self.core_as_is(&body.names[n.index()].ty, &self.ret_ty)
                }
                Some(v) => self.core_val_readable(v),
            },
            // A discarded read drops its place's value, or a layout's address.
            St::Do {
                rhs: Rhs::Read(p), ..
            } => self.core_place_ty(core_discarded(p)).is_some(),
            // Any other discarded value drops at the type its call row states
            // ([`Fn_::core_rhs_ty`]). A discarded layout is a slot of the row's own, given
            // back at the row's end.
            St::Do { rhs, line, .. } => {
                self.core_checks_made(rhs).is_some()
                    || (self.core_rhs_readable(rhs) || self.core_agg_call(rhs))
                        && self.core_rhs_ty(rhs, *line).is_ok()
            }
            // A release ([`Fn_::core_drop`]) needs the name's place, which
            // [`Fn_::core_walkable`]'s name clause has already asked about.
            St::Drop(n, ..) => {
                let ty = &body.names[n.index()].ty;
                self.core_framed(ty) || matches!(self.cx.repr(ty, 0), Ok(Repr::Agg(_)))
            }
            St::Trap | St::Check(_) => true,
        })
    }

    /// Whether this walk writes every argument of a call row.
    ///
    /// A heap value crosses as its pointer; the call arm decides who owns it after. A layout
    /// crosses as the address of its slot, whatever the capability. [`Fn_::spill`] gives a
    /// scalar `modify` argument an address for the call. A name holding another place's
    /// address ([`Fn_::core_alias`]) is not written through. A place argument is a removal's
    /// receiver ([`Fn_::core_removes`]) or a layout a declared function modifies.
    fn core_args_readable(&self, args: &[(Arg, vyrn_frontend::ast::Capability)]) -> bool {
        let body = self.body();
        use vyrn_frontend::ast::Capability as Cap;
        args.iter().all(|(a, c)| {
            let v = match a {
                Arg::Val(v) => v,
                // A place a `modify` parameter writes crosses as its address,
                // as a layout name does: it lies in memory, so nothing reloads.
                Arg::Place(p) => return *c == Cap::Modify && self.core_place_ty(p).is_some(),
            };
            let layout = self.core_layout_name(v);
            match c {
                Cap::Read | Cap::Consume => self.core_val_readable(v) || layout,
                Cap::Modify => match v {
                    Val::Name(n) if layout => self.core_alias(*n).is_none(),
                    // A temporary may ride the operand stack, which has no
                    // local to reload into.
                    Val::Name(n) => {
                        self.core_val_readable(v)
                            && (body.names[n.index()].binding.is_some() || body.params.contains(n))
                    }
                    Val::Lit(_) => false,
                },
            }
        })
    }

    /// Whether a row is a call whose aggregate result crosses through an out-pointer
    /// ([`Fn_::out_ptr`]).
    ///
    /// A map key read is one: the lookup builds the `Option` in its own slot ([`Fn_::map_at`])
    /// and the binding copies it. The row keeps the place because the kernel's alias of `m[..]`
    /// refuses a write to the map while the read is live. A boxed value stays in the arm: no
    /// row releases the box the lookup copies it into.
    fn core_agg_call(&self, rhs: &Rhs) -> bool {
        let body = self.body();
        match rhs {
            _ if self.core_vector_row(rhs) == Some(true) => true,
            Rhs::Call {
                callee,
                args,
                kind,
                solved,
                targets,
                ret,
                ..
            } => {
                self.core_removes(callee, *kind, args) == Some(true)
                    || self.core_args_readable(args)
                        && (arg_vals(args).is_some() || self.core_user_callee(callee, *kind))
                        && (match core_builtin(self.cx, callee, *kind) {
                            // The result type is the row's, which a stream
                            // reader's operands do not carry.
                            Some(Spec::Builds) => ret
                                .as_ref()
                                .is_some_and(|t| matches!(self.cx.repr(t, 0), Ok(Repr::Agg(_)))),
                            // `taskTake` and `blockMoved` of a layout copy it into the
                            // destination.
                            Some(Spec::Tasks | Spec::Blocks | Spec::Kernels | Spec::Away(_)) => ret
                                .as_ref()
                                .is_some_and(|t| matches!(self.cx.repr(t, 0), Ok(Repr::Agg(_)))),
                            // `x.copy()` of a layout: [`Fn_::copy_stack`] builds
                            // the copy in a slot of its own, as `Builds` does.
                            Some(Spec::OwnType) => {
                                matches!(args.as_slice(), [(Arg::Val(Val::Name(n)), _)]
                                if matches!(self.cx.repr(&body.names[n.index()].ty, 0), Ok(Repr::Agg(_))))
                            }
                            // `std/runtime/memory`'s `adopt` hands its operand's slot on.
                            _ => {
                                self.cx
                                    .mem
                                    .get(callee.as_str())
                                    .is_some_and(|(p, _)| *p == "adopt")
                                    && ret.as_ref().is_some_and(|t| {
                                        matches!(self.cx.repr(t, 0), Ok(Repr::Agg(_)))
                                    })
                            }
                        } || self
                            .core_sig(callee, *kind, solved, targets)
                            .is_some_and(|s| {
                                s.params.len() == args.len() && s.ret.layout().is_some()
                            }))
            }
            Rhs::Read(vyrn_frontend::core::Place::Key(base, k)) => {
                (self.core_val_readable(k) || self.core_layout_name(k))
                    && matches!(
                        self.core_place_ty(base).map(|t| self.cx.resolve(&t)),
                        Some(Type::App(Head::Intrinsic(Intrinsic::Map), _))
                    )
            }
            _ => false,
        }
    }

    /// Whether a row rebuilds a named `Array` or `Map` receiver,
    /// or a `BoundedArray` one it pushes to, in place
    /// ([`Spec::Rebuilds`]), with operands this walk writes.
    fn core_rebuild(&self, rhs: &Rhs) -> bool {
        let body = self.body();
        let Rhs::Call {
            callee, kind, args, ..
        } = rhs
        else {
            return false;
        };
        matches!(core_builtin(self.cx, callee, *kind), Some(Spec::Rebuilds))
            && matches!(args.split_first(), Some(((Arg::Val(Val::Name(x)), _), rest))
                if matches!(
                        (callee.as_str(), &*self.cx.resolved(&body.names[x.index()].ty)),
                        (_, Type::App(Head::Intrinsic(Intrinsic::Array), _))
                            | ("@push", Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _))
                            | ("@tally" | "@tallyBytes", Type::App(Head::Intrinsic(Intrinsic::Map), _))
                    )
                    && self.core_args_readable( rest))
    }

    /// Whether `callee` is a declared function, whose arguments
    /// [`Fn_::core_user_call`] writes, place arguments included, and not a
    /// builtin, a validated type or a host import, whose readers take values.
    fn core_user_callee(&self, callee: &str, kind: Callee) -> bool {
        matches!(
            core_builtin(self.cx, callee, kind),
            None | Some(Spec::Routes(_) | Spec::Written(_))
        ) && self.core_named(callee, kind).is_none()
            && !(kind.direct() && self.is_extern(callee))
            && !self.cx.mem.contains_key(callee)
    }

    /// Whether a row removes from a receiver, a name or a place
    /// ([`Spec::Removes`]), with operands this walk writes, and if so whether
    /// what it hands back is an aggregate, which lands through a slot.
    fn core_removes(
        &self,
        callee: &str,
        kind: Callee,
        args: &[(Arg, vyrn_frontend::ast::Capability)],
    ) -> Option<bool> {
        let body = self.body();
        if !matches!(core_builtin(self.cx, callee, kind), Some(Spec::Removes)) {
            return None;
        }
        let [recv, rest @ ..] = args else {
            return None;
        };
        let (ty, readable) = match &recv.0 {
            Arg::Val(Val::Name(x)) => (
                body.names[x.index()].ty.clone(),
                self.core_args_readable(std::slice::from_ref(recv)),
            ),
            Arg::Place(p) => (self.core_place_ty(p)?, true),
            Arg::Val(Val::Lit(_)) => return None,
        };
        let agg = match (callee, &*self.cx.resolved(&ty)) {
            ("@remove" | "insert", Type::App(Head::Intrinsic(Intrinsic::Map), _)) => false,
            (
                "@pop",
                Type::App(Head::Intrinsic(Intrinsic::Array), _)
                | Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _),
            ) => true,
            ("@swapRemove" | "@replace", t) if t.is_seq() => {
                matches!(self.cx.repr(t.elem()?, 0), Ok(Repr::Agg(_)))
            }
            _ => return None,
        };
        let arity = vyrn_frontend::prelude::signature(callee).map(|f| f.params.len());
        let fits = arity.is_none_or(|n| n == args.len());
        (readable && self.core_args_readable(rest) && fits).then_some(agg)
    }

    /// Whether `ss[i]` is an append ([`vyrn_lower::core::APPEND`]) whose result the store after
    /// it puts back into the place the receiver was read from, and that store releases what the
    /// place held. Nothing reads the old buffer after the two rows, so the append may grow it
    /// and the store then has nothing to release. A map's entry is no place a store writes
    /// without a lookup of its own.
    fn core_appends(&self, ss: &[St], i: usize) -> bool {
        use vyrn_frontend::core::Place as P;
        let Some(St::Let(t, Rhs::Call { callee, args, .. })) = ss.get(i) else {
            return false;
        };
        let Some((Arg::Val(Val::Name(r)), _)) = args.first() else {
            return false;
        };
        let Some(St::Store {
            place,
            value: Val::Name(v),
            releases: true,
            ..
        }) = ss.get(i + 1 + drops_ahead(ss[i + 1..].iter()))
        else {
            return false;
        };
        let same = match place {
            P::Name(x) if x == r => true,
            P::Key(..) => false,
            p => matches!(self.one_let(*r), Some(Rhs::Read(q)) if q == p),
        };
        callee == vyrn_lower::core::APPEND && v == t && same
    }

    /// Whether the append before the store `ss[i]` grew what the place holds
    /// ([`Fn_::core_appends`]).
    fn core_appended(&self, ss: &[St], i: usize) -> bool {
        let k = drops_ahead(ss[..i].iter().rev());
        i.checked_sub(k + 1)
            .is_some_and(|j| self.core_appends(ss, j))
    }

    /// The receiver and result of the rebuild before `ss[i]`, when `ss[i]` stores the result back
    /// into the receiver or the place it was taken from, which [`Fn_::arr_rebuild`] has already
    /// written. Only releases of the call's argument temporaries stand between the two.
    fn core_rebuilt(&self, ss: &[St], i: usize) -> Option<(Name, Name)> {
        let body = self.body();
        let k = drops_ahead(ss[..i].iter().rev());
        let (
            St::Let(t, rhs @ Rhs::Call { args, .. }),
            St::Store {
                place,
                value: Val::Name(v),
                ..
            },
        ) = (ss.get(i.checked_sub(k + 1)?)?, ss.get(i)?)
        else {
            return None;
        };
        let Some((Arg::Val(Val::Name(r)), _)) = args.first() else {
            return None;
        };
        let back = match place {
            vyrn_frontend::core::Place::Name(x) => x == r,
            // An `Array` taken out of a field is a copy of its word in a local, which the
            // store puts back.
            p => {
                core_taken(self.one_let(*r)) == Some(p)
                    && self
                        .cx
                        .resolve(&body.names[r.index()].ty)
                        .array_of()
                        .is_none()
            }
        };
        (t == v && back && self.core_rebuild(rhs)).then_some((*r, *t))
    }

    /// Whether `ss[i]` makes a layout of scalars alone that the next row stores into a field
    /// or a name holding nothing to release, so it is built there. No part reads the place, and
    /// none stops the program once the first is written.
    fn core_made_in(&self, ss: &[St], i: usize) -> bool {
        let St::Let(n, Rhs::Make(Ctor::Array, vs)) = &ss[i] else {
            return false;
        };
        let Some(St::Store {
            place,
            value: Val::Name(v),
            releases: false,
            ..
        }) = ss.get(i + 1)
        else {
            return false;
        };
        let names = &self.body().names;
        let ty = &names[n.index()].ty;
        let scalar = |v: &Val| match v {
            Val::Lit(_) => true,
            Val::Name(p) => matches!(self.cx.repr(&names[p.index()].ty, 0), Ok(Repr::Scalar(_))),
        };
        v == n
            && self.core_w.reads[n.index()] == 1
            && fixed(place)
            && !matches!(place, vyrn_frontend::core::Place::Name(x) if self.core_flat(x) || self.core_joins(*x))
            && matches!(self.cx.repr(ty, 0), Ok(Repr::Agg(_)))
            && self
                .core_place_ty(place)
                .is_some_and(|t| self.core_as_is(ty, &t))
            && vs.iter().all(scalar)
    }

    /// Whether `ss[i]` puts an `Array` back in the field a `take` left it from, right after a
    /// push into it.
    fn core_puts_back(&self, ss: &[St], i: usize) -> bool {
        let body = self.body();
        let St::Store {
            place: place @ vyrn_frontend::core::Place::Field(..),
            value: Val::Name(v),
            releases: false,
            ..
        } = &ss[i]
        else {
            return false;
        };
        let Some(k) = i.checked_sub(drops_ahead(ss[..i].iter().rev()) + 1) else {
            return false;
        };
        let St::Let(t, Rhs::Call { callee, args, .. }) = &ss[k] else {
            return false;
        };
        let Some((Arg::Val(Val::Name(r)), _)) = args.first() else {
            return false;
        };
        t == v
            && callee == "@push"
            && fixed(place)
            && core_taken(self.one_let(*r)) == Some(place)
            && (self.cx.resolve(&body.names[r.index()].ty).array_of()).is_some()
    }

    /// The field the row after the push `ss[i]` puts its array back in.
    fn core_back_field(&self, ss: &[St], i: usize) -> Option<vyrn_frontend::core::Place> {
        let St::Let(_, Rhs::Call { callee, .. }) = &ss[i] else {
            return None;
        };
        let after = &ss[i + 1..];
        let j = i + 1 + drops_ahead(after.iter());
        match ss.get(j) {
            Some(St::Store { place, .. }) if callee == "@push" && self.core_puts_back(ss, j) => {
                Some(place.clone())
            }
            _ => None,
        }
    }

    /// Whether some store writes `x` whole other than the one that puts a
    /// rebuilt `x` back ([`Fn_::core_rebuilt`]).
    fn core_restored(&self, x: Name) -> bool {
        let body = self.body();
        let mut found = false;
        each_list(&body.stmts, &mut |ss| {
            found |= (0..ss.len()).any(|i| {
                matches!(ss[i], St::Store { place: vyrn_frontend::core::Place::Name(m), .. } if m == x)
                    && self.core_rebuilt( ss, i).is_none()
            });
        });
        found
    }

    /// Whether a rebuild hands `n` back to the place it was taken from
    /// ([`Fn_::core_rebuilt`]). Built once per body.
    fn core_hands_back(&self, n: Name) -> bool {
        let handed = self.handed.get_or_init(|| {
            let body = self.body();
            let mut out = vec![false; body.names.len()];
            each_list(&body.stmts, &mut |ss| {
                for i in (1..ss.len()).filter(|&i| matches!(ss[i], St::Store { .. })) {
                    if let Some((r, _)) = self.core_rebuilt(ss, i) {
                        out[r.index()] = true;
                    }
                }
            });
            out
        });
        handed[n.index()]
    }

    /// Whether a value of `from` is one of `to` with no instruction ([`layout::coerce_plan`]):
    /// an alias's type, or a function type under another spelling.
    fn core_as_is(&self, from: &Type, to: &Type) -> bool {
        matches!(
            layout::coerce_plan(&self.cx.sub(from), &self.cx.sub(to), &self.cx.types),
            layout::Rung::Identity | layout::Rung::FnRetag
        )
    }

    /// Whether the `let` at `ss[i]` binds a temporary the next `return` hands back, read once at
    /// the result's type with only other names' releases between, so it is built in `dest`.
    fn core_lands(&self, ss: &[St], i: usize, reads: &[u32]) -> bool {
        let body = self.body();
        let St::Let(n, _) = &ss[i] else {
            return false;
        };
        let info = &body.names[n.index()];
        self.dest.is_some()
            && info.binding.is_none()
            && reads[n.index()] == 1
            && self.core_as_is(&info.ty, &self.ret_ty)
            && matches!(ss[i + 1..].iter().find(|s| {
                    !matches!(s, St::Row { .. } | St::Check(_))
                        && !matches!(s, St::Drop(d, ..) if d != n)
                }),
                Some(St::Return { value: Some(Val::Name(r)), .. }) if r == n)
    }

    /// The first name the statement `s` reads, which is the only one the
    /// operand stack can be carrying for it. None for an aggregate call, a
    /// variant, a closure and a store into a place, whose destination goes on
    /// the stack before their parts, for a quote, whose first push is a part's pointer
    /// or a hole's tag, for a call through a stored value, whose value goes
    /// there first, and for a fork, whose block does.
    fn core_first_read(&self, s: Option<&St>) -> Option<Name> {
        let body = self.body();
        match s? {
            s if self.cx.erased.erases(&self.cx.world, s) => None,
            St::Let(_, Rhs::Call { kind, .. })
            | St::Do {
                rhs: Rhs::Call { kind, .. },
                ..
            } if matches!(kind, Callee::Fork(_)) || self.core_through(*kind).is_some() => None,
            St::Let(_, rhs)
                if self.core_ctor(rhs)
                    || self.core_agg_call(rhs)
                    || self.core_rebuild(rhs)
                    || matches!(
                        rhs,
                        Rhs::Prim(Op::Closure(_), ..) | Rhs::Make(Ctor::Closure(_), _)
                    )
                    || matches!(rhs, Rhs::Call { callee, kind, args, .. }
                        if self.core_removes( callee, *kind, args).is_some()
                            || callee == vyrn_frontend::ast::QUOTE) =>
            {
                None
            }
            St::Store { place, .. }
                if !matches!(place, vyrn_frontend::core::Place::Name(n)
                    if self.core_framed(&body.names[n.index()].ty)) =>
            {
                None
            }
            // A higher-order call pushes its arguments in its instance's
            // order ([`vyrn_lower::core::in_order`]), which puts a target's captures where the
            // `fn` parameter stands.
            St::Let(
                _,
                Rhs::Call {
                    callee,
                    kind,
                    solved,
                    targets,
                    args,
                    ..
                },
            )
            | St::Do {
                rhs:
                    Rhs::Call {
                        callee,
                        kind,
                        solved,
                        targets,
                        args,
                        ..
                    },
                ..
            } if !targets.is_empty() && Target::called(callee, targets).is_none() => {
                let (f, ..) = self.core_ho(callee, *kind, solved, targets)?;
                let types = f.params.iter().map(|p| &p.ty);
                let ordered = vyrn_lower::core::in_order(types, targets, args)?;
                let (a, _) = ordered.first()?;
                match a.val()? {
                    Val::Name(n) => Some(*n),
                    Val::Lit(_) => None,
                }
            }
            s => first_read(s),
        }
    }

    /// Whether a call row's builtin is one [`Fn_::core_call`] emits. The checker counted the
    /// operands against the row ([`vyrn_frontend::prelude::Arity`]); the arms below read only
    /// what it did not state.
    fn core_builtin_readable(
        &self,
        callee: &str,
        kind: Callee,
        args: &[(Arg, vyrn_frontend::ast::Capability)],
    ) -> bool {
        let body = self.body();
        match core_builtin(self.cx, callee, kind) {
            Some(
                Spec::Bits(..)
                | Spec::Unary(_)
                | Spec::OwnType
                | Spec::Barrier
                | Spec::Renders(_)
                | Spec::Effect(_)
                | Spec::HostWait(_)
                | Spec::Resumes
                | Spec::Joins
                | Spec::Tasks
                | Spec::Blocks
                | Spec::Loads
                | Spec::Kernels
                | Spec::DeviceTurns
                | Spec::Translated
                | Spec::Translates
                | Spec::Away(_)
                | Spec::Claims
                | Spec::Traps(_),
            ) => true,
            // A build into a slot is an aggregate call ([`Fn_::core_agg_call`]); one that
            // hands back a word, an `Array`, leaves it on the stack.
            Some(Spec::Builds) => true,
            Some(Spec::Lanes) => true,
            Some(Spec::Host) => self.cx.gen.is_some(),
            // A removal that hands back a scalar leaves it on the stack; one
            // that hands back an aggregate is an aggregate call.
            Some(Spec::Removes) => self.core_removes(callee, kind, args) == Some(false),
            Some(Spec::Finds) => matches!(args, [(Arg::Val(Val::Name(x)), _), _]
                if matches!(*self.cx.resolved(&body.names[x.index()].ty), Type::App(Head::Intrinsic(Intrinsic::Map), _))),
            // A rebuild is read together with the store after it
            // ([`Fn_::core_rebuilt`]), a built aggregate as an aggregate call
            // ([`Fn_::core_agg_call`]), and a routed builtin as the declared
            // call [`Fn_::core_sig`] answers for; none alone.
            Some(Spec::Rebuilds | Spec::Routes(_) | Spec::Written(_) | Spec::Pulls) | None => false,
        }
    }

    /// Whether `l o r` is `Code + Code`, the host's concatenation
    /// ([`Fn_::host`]), which exists only while a generator runs.
    fn core_code_concat(&self, o: BinOp, l: &Val, r: &Val) -> bool {
        let is_code = |v: &Val| matches!(&*self.cx.resolved(&self.core_ty( v, &Type::Int)), Type::Named(n) if n == "Code");
        self.cx.gen.is_some() && o == BinOp::Add && is_code(l) && is_code(r)
    }

    /// Whether `l o r` is a String operator [`Fn_::str_bin`] or
    /// [`Fn_::str_match`] writes: a String on the left, and a String or, for
    /// `=~`, the pattern literal on the right.
    fn core_str_op(&self, o: BinOp, l: &Val, r: &Val) -> bool {
        let is_str = |v: &Val| self.cx.resolved(&self.core_ty(v, &Type::Int)).is_string();
        is_str(l)
            && match o {
                BinOp::Match => matches!(r, Val::Lit(Lit::Str(_))),
                BinOp::Add
                | BinOp::Eq
                | BinOp::NotEq
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq => is_str(r),
                _ => false,
            }
    }

    fn core_rhs_readable(&self, rhs: &Rhs) -> bool {
        match rhs {
            Rhs::Val(v) => self.core_val_readable(v),
            Rhs::Prim(Op::Closure(_), ..) => false,
            Rhs::Prim(Op::Bin(o), vs, _) if matches!(vs.as_slice(), [l, r] if self.core_str_op( *o, l, r)) => {
                vs.iter().all(|v| self.core_val_readable(v))
            }
            Rhs::Prim(Op::Bin(o), vs, _) if matches!(vs.as_slice(), [l, r] if self.core_code_concat( *o, l, r)) => {
                vs.iter().all(|v| self.core_val_readable(v))
            }
            Rhs::Prim(_, vs, _) => vs.iter().all(|v| self.core_operand(v)),
            // A fork's call is read as the call it starts ([`Fn_::core_task`]).
            Rhs::Call {
                callee,
                args,
                kind: Callee::Fork(f),
                solved,
                targets,
                ..
            } => {
                self.core_args_readable(args)
                    && self
                        .core_sig(callee, (*f).into(), solved, targets)
                        .is_some()
            }
            // A handed-back receiver asks nothing extra: the builder states the call and the
            // store back as two rows, each read where it stands.
            Rhs::Call {
                callee,
                args,
                kind,
                solved,
                targets,
                ..
            } => {
                self.core_removes(callee, *kind, args) == Some(false)
                    || self.core_args_readable(args)
                        && (arg_vals(args).is_some() || self.core_user_callee(callee, *kind))
                        && (self.core_builtin_readable(callee, *kind, args)
                            || (kind.direct() && self.is_extern(callee))
                            || (kind.direct() && self.cx.skipped.contains(callee))
                            || self.core_named(callee, *kind).is_some()
                            || self.core_mem_ty(callee, args.len()).is_some()
                            || self
                                .core_sig(callee, *kind, solved, targets)
                                .is_some_and(|s| {
                                    // A plain `call` has no out-pointer for an aggregate
                                    // result; [`Fn_::core_agg_call`] admits those.
                                    s.params.len() == args.len()
                                        && matches!(
                                            self.cx.repr(&s.ret_ty, 0),
                                            Ok(Repr::Scalar(_) | Repr::Unit)
                                        )
                                }))
            }
            // A place whose value fits one wasm local, a String pointer as much as an `Int64`
            // ([`Fn_::core_read`]). A take loads the same value and leaves a hole, which the
            // place's release rows carry. A Unit place loads nothing.
            Rhs::Read(p) | Rhs::Take(p) => {
                (self.core_place_ty(p)).is_some_and(|t| self.core_framed(&t) || self.core_unit(&t))
            }
            _ => false,
        }
    }

    /// Whether `v` is an operand this walk's arithmetic rows compute with, which is narrower
    /// than [`Fn_::core_val_readable`]. A `where` type computes as its base, and a vector as one
    /// `v128`. A String literal is refused here: `"a" < "b"` has no name for another screen.
    fn core_operand(&self, v: &Val) -> bool {
        let body = self.body();
        match v {
            Val::Name(n) => {
                let t = self.cx.resolve(&body.names[n.index()].ty);
                core_scalar(&t) || t.lanes().is_some()
            }
            Val::Lit(l) => !matches!(l, Lit::Const(_) | Lit::Opaque(_) | Lit::Str(_)),
        }
    }
}

/// Gives back the slots row `s` took for its own work once it is written: every slot above
/// `mark`, the frame before the row, and above each slot the row took for a name, which may be
/// a parent's ([`Fn_::core_part_dest`]). A row that holds rows gives back through each of them.
fn core_row_done(b: &mut Frame, w: &Walked, s: &St, mark: u32) {
    if matches!(
        s,
        St::If { .. } | St::Loop { .. } | St::Block { .. } | St::Switch { .. }
    ) {
        return;
    }
    let from = w.slot.top_from(mark);
    if from < b.mark() {
        b.give_back(from, b.mark());
    }
}

/// The first name a statement READS, which is the only one the operand stack
/// can be carrying for it.
fn first_read(s: &St) -> Option<Name> {
    let name = |v: &Val| match v {
        Val::Name(n) => Some(*n),
        Val::Lit(_) => None,
    };
    match s {
        St::Let(_, Rhs::Val(v)) | St::Store { value: v, .. } => name(v),
        St::Let(_, Rhs::Prim(_, vs, _)) => vs.first().and_then(name),
        // A call pushes its arguments in order, so only the FIRST of them can
        // be the value the stack is already carrying.
        St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } => args.first().and_then(|(a, _)| a.val()).and_then(name),
        St::Return { value: Some(v), .. } | St::If { cond: v, .. } => name(v),
        _ => None,
    }
}

/// What a field of type `ty` holds: a `lazy T` field holds its stored nullary
/// closure, `fn() -> T`, which the core reads and calls.
fn thunk_of(ty: Type) -> Type {
    match ty {
        Type::Lazy(inner) => Type::Fn(Vec::new(), inner),
        ty => ty,
    }
}

/// The place a name was taken from, when its one `let` ([`Fn_::one_let`]) is a take.
fn core_taken(rhs: Option<&Rhs>) -> Option<&vyrn_frontend::core::Place> {
    match rhs {
        Some(Rhs::Take(p)) => Some(p),
        _ => None,
    }
}

/// Whether the take `n` of `taken` moves on at the next row and nowhere else: the value a
/// store writes, or a `consume` argument no other argument's root shares. The part then moves
/// straight to its destination and needs no slot. The store does not write the take's root, so
/// no row between the take and the move writes the field. A rebuild's receiver does not move on:
/// the result is built in the receiver's own storage and outlives the row.
fn core_moves_on(
    body: &vyrn_frontend::core::Body,
    taken: &vyrn_frontend::core::Place,
    occurs: &[u32],
    n: Name,
) -> bool {
    let Some((root, _)) = vyrn_lower::kernel::root_of(taken) else {
        return false;
    };
    let rooted = |p: &vyrn_frontend::core::Place| {
        vyrn_lower::kernel::root_of(p).is_some_and(|(r, _)| r == root)
    };
    let mut found = false;
    each_list(&body.stmts, &mut |ss| {
        let Some(i) = ss
            .iter()
            .position(|s| matches!(s, St::Let(t, _) if *t == n))
        else {
            return;
        };
        found = match next_row(ss, i) {
            Some(St::Store {
                place,
                value: Val::Name(v),
                ..
            }) => *v == n && !rooted(place),
            Some(St::Let(_, Rhs::Call { callee, args, .. })) => {
                let moved = (Arg::Val(Val::Name(n)), Capability::Consume);
                args.contains(&moved)
                    && !(vyrn_frontend::prelude::rebuilds(callee) && args[0] == moved)
                    && args.iter().all(|(a, _)| match a {
                        Arg::Val(v) => {
                            *v == Val::Name(n) || !matches!(v, Val::Name(m) if *m == root)
                        }
                        Arg::Place(p) => !rooted(p),
                    })
            }
            _ => false,
        };
    });
    found && occurs[n.index()] == 2
}

/// The variant a constructor row builds.
fn core_ctor_name(rhs: &Rhs) -> Option<&str> {
    match rhs {
        Rhs::Call {
            kind: Callee::Ctor,
            callee,
            ..
        } => Some(callee),
        _ => None,
    }
}

/// Every `let` a statement's rows bind, itself and everything under it.
fn core_lets<'r>(s: &'r St, out: &mut Vec<(Name, &'r Rhs)>) {
    out.extend(s.rows().filter_map(|(r, _)| match r {
        St::Let(n, rhs) => Some((*n, rhs)),
        _ => None,
    }));
}

/// Whether `rhs` is `x.copy()`. A copy of a layout that owns no heap answers with the
/// address of `x`, whose slot ends with `x` and whose bytes a later row may write, so
/// the copy's name takes a slot of its own.
fn core_copy(rhs: &Rhs) -> bool {
    matches!(rhs, Rhs::Call { callee, .. } if matches!(callee.as_str(), vyrn_lower::core::COPY | vyrn_lower::core::COPY_PARTS))
}

/// `ss` and every list of rows inside it, each before the lists inside it.
fn each_list(ss: &[St], f: &mut dyn FnMut(&[St])) {
    f(ss);
    ss.iter().flat_map(St::lists).for_each(|l| each_list(l, f));
}

/// The parts of `near` where the local `c` holds, and of `far` where it does not. The count
/// is read only where `len` says so.
fn pick(b: &mut Frame, c: u32, near: &Walk, far: &Walk, len: bool) -> Walk {
    let one = |b: &mut Frame, ty: ValType| {
        b.ins(&Instruction::LocalGet(c));
        b.ins(&Instruction::Select);
        let l = b.local(ty);
        b.ins(&Instruction::LocalSet(l));
        l
    };
    let count = len.then(|| {
        b.ins(&Instruction::LocalGet(near.len));
        b.ins(&Instruction::LocalGet(far.len));
        one(b, ValType::I64)
    });
    for w in [near, far] {
        b.ins(&Instruction::LocalGet(w.data));
        if w.skip != 0 {
            b.addr(w.skip);
            b.addr_add();
        }
    }
    Walk {
        data: one(b, b.width.val()),
        skip: 0,
        len: count.unwrap_or(near.len),
        ..near.clone()
    }
}

/// The place a discarded read of `p` emits: a key read emits its map's, because a
/// lookup cannot trap and nothing reads its `Option`.
fn core_discarded(p: &vyrn_frontend::core::Place) -> &vyrn_frontend::core::Place {
    match p {
        vyrn_frontend::core::Place::Key(map, _) => map,
        p => p,
    }
}

/// Whether `p` is a name, module state or a field of either.
fn fixed(p: &vyrn_frontend::core::Place) -> bool {
    use vyrn_frontend::core::Place as At;
    match p {
        At::Name(_) | At::Global(_) => true,
        At::Field(of, _) => fixed(of),
        At::Elem(..) | At::Key(..) => false,
    }
}

/// The parts of the header `base` names, when it is a borrow a loop walks.
fn core_header(w: &Walked, base: &vyrn_frontend::core::Place) -> Option<Walk> {
    if let vyrn_frontend::core::Place::Name(n) = base {
        if let Some(Some(walk)) = w.walks.get(n.index()) {
            return Some(walk.clone());
        }
    }
    let (_, h) = w.over.iter().rev().find(|(r, _)| r == base)?;
    w.walks[h.index()].clone()
}

/// The names a statement writes, with the capability: a store's root with `None`, and a
/// `modify` or `consume` argument. [`Fn_::core_alias`] reads it, without the arguments
/// that are places (`places`): [`vyrn_lower::kernel::modifies`] tells those apart by field.
///
/// A store into an element of an Array writes none: it lands in the buffer,
/// which a name and a copy of its header share, and it moves no header
/// ([`vyrn_lower::kernel::in_element`]).
fn core_written(
    names: &[NameInfo],
    s: &St,
    places: bool,
    out: &mut Vec<(Name, Option<Capability>)>,
) {
    let args = |r: &Rhs, out: &mut Vec<(Name, Option<Capability>)>| {
        if let Rhs::Call {
            args, write_back, ..
        } = r
        {
            for (k, (a, c)) in args.iter().enumerate() {
                match (a, c) {
                    // A write-back receiver is taken and stored back by the
                    // row after, so it changes no owner: a modify.
                    (Arg::Val(Val::Name(n)), Capability::Consume) if k == 0 && *write_back => {
                        out.push((*n, Some(Capability::Modify)))
                    }
                    (Arg::Val(Val::Name(n)), Capability::Modify | Capability::Consume) => {
                        out.push((*n, Some(*c)))
                    }
                    (Arg::Place(p), _) if places => out.extend(
                        vyrn_lower::kernel::root_of(p).map(|(n, _)| (n, Some(Capability::Modify))),
                    ),
                    _ => {}
                }
            }
        }
    };
    for (s, _) in s.rows() {
        match s {
            St::Let(_, r) | St::Do { rhs: r, .. } => args(r, out),
            St::Store { place, .. } => out.extend(
                vyrn_lower::kernel::root_of(place)
                    .filter(|(n, path)| {
                        !(vyrn_lower::kernel::in_element(path)
                            && matches!(
                                names[n.index()].ty,
                                Type::App(Head::Intrinsic(Intrinsic::Array), _)
                            ))
                    })
                    .map(|(n, _)| (n, None)),
            ),
            _ => {}
        }
    }
}

/// The rows that run after the `let` of `n`: its later siblings and those of
/// every statement around it. `None` where no list binds `n`. A loop's
/// earlier rows run again only after `n`'s extent ends, since the `let` in
/// the loop binds `n` anew each turn.
fn core_after(ss: &[St], n: Name) -> Option<Vec<&St>> {
    ss.iter().enumerate().find_map(|(i, s)| {
        let mut after = match s {
            St::Let(b, _) if *b == n => Vec::new(),
            s => s.lists().find_map(|l| core_after(l, n))?,
        };
        after.extend(&ss[i + 1..]);
        Some(after)
    })
}

/// The branch that stores the join `n`, and the rows of its list after it.
/// `None` where a branch alone names `n`.
fn core_joined(ss: &[St], n: Name) -> Option<(&St, &[St])> {
    let names = |s: &St| {
        let mut ns = Vec::new();
        vyrn_frontend::core::names_in(s, &mut ns);
        ns.contains(&n)
    };
    let i = ss.iter().position(names)?;
    match ss[i + 1..].iter().any(names) {
        true => Some((&ss[i], &ss[i + 1..])),
        false => ss[i].lists().find_map(|l| core_joined(l, n)),
    }
}

/// The rows of `ss`, or of a list inside it, from the `let` of `n` to the row
/// its extent ends at ([`Extents`]). `None` where no
/// list both binds `n` and holds every row that names it.
fn core_extent<'r>(ss: &'r [St], n: Name, ends: &Extents) -> Option<&'r [St]> {
    if let Some(at) = ss
        .iter()
        .position(|s| matches!(s, St::Let(m, _) if *m == n))
    {
        return Some(&ss[at..=ends.end(ss, n)?]);
    }
    (ss.iter().flat_map(St::lists)).find_map(|l| core_extent(l, n, ends))
}

/// The signature of one instance of the generic `f`: its parameters and its
/// result under `subst`, with no type parameters and no body.
fn instance_shell(f: &Function, subst: &QuickMap<String, Bound>) -> Function {
    let mut sf = shell_of(f);
    for p in &f.params {
        sf.params.push(Param {
            id: Id::NEW,
            name: p.name.clone(),
            capability: p.capability,
            ty: ftypes::substitute(&p.ty, subst),
            line: p.line,
            col: p.col,
            clause: p.clause.clone(),
            effects: None,
            default: None,
        });
    }
    // A shared constant is a hidden `Int64` after the written parameters,
    // as the core body binds it (`vyrn_lower::shared_consts`).
    for tp in f.type_params.iter().filter(|tp| open_const(tp, subst)) {
        sf.params.push(Param {
            id: Id::NEW,
            name: tp.name.as_str().into(),
            capability: Capability::Read,
            ty: Type::Int,
            line: f.line,
            col: 0,
            clause: None,
            effects: None,
            default: None,
        });
    }
    sf.ret = ftypes::substitute(&f.ret, subst);
    sf
}

/// Whether `subst` leaves the const parameter `tp` open, as a shared one is.
fn open_const(tp: &vyrn_frontend::ast::TypeParam, subst: &QuickMap<String, Bound>) -> bool {
    subst
        .get(&tp.name)
        .and_then(Bound::norm)
        .and_then(|n| n.as_param())
        == Some(&tp.name)
}

/// The instance of `f` a call row names by the checker's solution (the row's
/// `solved`): the type arguments in `f`'s own order, and the substitution.
/// `None` where a type parameter is unsolved or names a parameter, except a
/// shared constant left open; the walk solves nothing itself.
fn solved_instance(
    f: &Function,
    solved: &[(String, Bound)],
) -> Option<(Vec<Bound>, QuickMap<String, Bound>)> {
    let subst: QuickMap<String, Bound> = solved.iter().cloned().collect();
    let targs: Vec<Bound> = (f.type_params.iter())
        .map(|p| subst.get(&p.name).cloned())
        .collect::<Option<_>>()?;
    let closed = (f.type_params.iter().zip(&targs))
        .all(|(tp, a)| open_const(tp, &subst) || !vyrn_frontend::types::bound_mentions_param(a));
    closed.then_some((targs, subst))
}

/// The signature of `f`'s specialization per `targets`, and what each `fn` parameter is bound
/// to inside it. A `fn` parameter becomes its target's captures at the same place, so
/// arguments evaluate in the interpreter's order. A capture parameter's name holds an `@`,
/// which no Vyrn identifier can, so nothing the body names shadows it.
fn ho_shell(
    cx: &Cx<'_>,
    f: &Function,
    subst: &QuickMap<String, Bound>,
    targets: &[FnTarget],
) -> (Function, QuickMap<String, FnBinding>) {
    let mut sf = shell_of(f);
    let mut binds = QuickMap::default();
    let mut bound = targets.iter();
    for p in &f.params {
        if !matches!(p.ty, Type::Fn(..)) {
            sf.params.push(Param {
                id: Id::NEW,
                name: p.name.clone(),
                capability: p.capability,
                ty: ftypes::substitute(&p.ty, subst),
                line: p.line,
                col: p.col,
                clause: p.clause.clone(),
                effects: None,
                default: None,
            });
            continue;
        }
        let Some(target) = bound.next() else { break };
        // A stored value's one capture is the value itself, so a `consume` parameter consumes
        // it and the prologue releases it. A lambda's captures are read.
        let value = cx.is_dispatcher(target.sig.index);
        let mut cap_srcs = Vec::new();
        for t in &target.sig.params[..target.ncaps] {
            let n = format!("@cap{}", sf.params.len());
            sf.params.push(Param {
                capability: match p.capability {
                    Capability::Consume if value => Capability::Consume,
                    _ => Capability::Read,
                },
                ..Param::synth(n.clone(), t.clone())
            });
            cap_srcs.push(n);
        }
        binds.insert(
            p.name.to_string(),
            FnBinding {
                target: target.clone(),
                cap_srcs,
            },
        );
    }
    sf.ret = ftypes::substitute(&f.ret, subst);
    (sf, binds)
}

/// The names a run's switches place themselves: every payload binder, and each scrutinee when
/// `ons`. [`Fn_::core_switch`] binds a payload binder on entering the arm and reads a
/// scrutinee as an address, so the screen's place clause asks about neither.
fn core_switched(s: &St, ons: bool, out: &mut Vec<Name>) {
    for (r, _) in s.rows() {
        let St::Switch { on, arms, .. } = r else {
            continue;
        };
        if let (Val::Name(n), true) = (on, ons) {
            out.push(*n);
        }
        arms.iter().for_each(|a| out.extend(&a.binds));
    }
}

/// `rel`, walking around the holes a core row names. The row spells a hole
/// with the leading dot a path has, and a walk names the field. A declared
/// release takes its value whole, so a value with a hole, which only its
/// type's module takes apart, is walked instead.
fn around(rel: Rel, holes: &[String]) -> Rel {
    match rel {
        Rel::Call(_, ty) | Rel::Deep(ty, _) if !holes.is_empty() => Rel::Deep(
            ty,
            holes
                .iter()
                .filter_map(|h| h.strip_prefix('.').map(str::to_string))
                .collect(),
        ),
        rel => rel,
    }
}

/// Whether a run leaves the list it stands in anywhere under it: a `return`,
/// or a `break` or a `continue` outside a loop of its own.
fn core_leaves(s: &St) -> bool {
    s.rows().any(|(r, depth)| match r {
        St::Return { .. } => true,
        St::Break { .. } | St::Continue { .. } => depth == 0,
        _ => false,
    })
}

/// Pushes the `i64` word at `off` past the address in local `a` as a distance: a length, a
/// capacity or a box pointer, which memory holds as `i64` at every width.
fn load_wrapped(b: &mut Frame, a: u32, off: u32) {
    b.ins(&Instruction::LocalGet(a))
        .ins(&Instruction::I64Load(at(off)))
        .addr_of_i64();
}

/// Push whether the columns of the map whose header is at local `a` have holes.
fn map_holed(b: &mut Frame, a: u32, l: &Layout) {
    load_i32(b, a, l.fields[map::USED]);
    b.ins(&Instruction::LocalGet(a))
        .ins(&Instruction::I64Load(at(l.fields[map::LEN])))
        .ins(&Instruction::I32WrapI64)
        .ins(&Instruction::I32Ne);
}

/// Push the `i32` field at `off` of the header at local `a`.
fn load_i32(b: &mut Frame, a: u32, off: u32) {
    b.ins(&Instruction::LocalGet(a))
        .ins(&Instruction::I32Load(word_at(off)));
}

/// Push the address of the payload at `off` in the sum at `addr`: inside the
/// sum where the payload is two words `inline`, and the box's otherwise.
fn payload_at(b: &mut Frame, addr: u32, off: u32, inline: bool) {
    b.ins(&Instruction::LocalGet(addr));
    if inline {
        b.addr(off);
        b.addr_add();
    } else {
        b.ins(&Instruction::I64Load(at(off)));
        b.addr_of_i64();
    }
}

/// How many releases lead `ss`: the argument temporaries the builder releases
/// between a rebuild and its store ([`Fn_::core_rebuilt`]). A check row emits
/// nothing where it stands, so it counts with them.
fn drops_ahead<'s>(ss: impl Iterator<Item = &'s St>) -> usize {
    ss.take_while(|s| matches!(s, St::Drop(..) | St::Check(_)))
        .count()
}

/// The row after `ss[i]` that emits where it stands: a check row runs inside
/// the row it guards.
/// The literal one side of the `if` `s` stores into `n` and does nothing else, and whether
/// that side is `then`. The `else` side is asked first.
fn core_decided(s: &St, n: Name) -> Option<(bool, bool)> {
    let St::If { then, els, .. } = s else {
        return None;
    };
    let lit = |l: &[St]| match l {
        [St::Store {
            place: vyrn_frontend::core::Place::Name(m),
            value: Val::Lit(Lit::Bool(k)),
            ..
        }] if *m == n => Some(*k),
        _ => None,
    };
    (lit(els).map(|k| (k, false))).or_else(|| lit(then).map(|k| (k, true)))
}

fn next_row(ss: &[St], i: usize) -> Option<&St> {
    ss[i + 1..].iter().find(|s| !matches!(s, St::Check(_)))
}

/// The latest check row walked whose guard `hit` accepts: the row a check the
/// emitter is about to run stands for ([`Fn_::row`] says whether it runs). A row
/// stands before the row it guards, and a store that puts a taken element back
/// follows the take's row. One row may hold the same guard twice, as a call does that
/// lends two fields of `xs[0]`: the first place evaluated takes the first of them, since
/// what holds of a later one may rest on it.
fn core_check(w: &mut Walked, line: usize, hit: impl Fn(&Guard) -> bool) -> Result<Check, String> {
    let Some(last) = w.checks.iter().rposition(|(c, _)| hit(&c.guard)) else {
        return internal("a runtime check the core did not state", line);
    };
    w.ran += w.checks[w.ran..].iter().take_while(|(_, ran)| *ran).count();
    let waits = w.checks[w.ran..]
        .iter()
        .position(|(c, ran)| !ran && c.guard == w.checks[last].0.guard);
    let k = waits.map_or(last, |k| w.ran + k);
    let (c, ran) = &mut w.checks[k];
    *ran = true;
    Ok(c.clone())
}

fn core_scalar(t: &Type) -> bool {
    matches!(
        t,
        Type::Int | Type::IntN { .. } | Type::Float | Type::Float32 | Type::Bool
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single-source program loaded as the CLI loads it, with the `std/runtime` the loader
    /// injects into every program.
    fn linked(src: &str) -> Result<Program, String> {
        let files = vyrn_frontend::loader::MapResolver(
            [
                ("main.vyrn", src),
                (
                    "std/runtime.vyrn",
                    include_str!("../../../std/runtime.vyrn"),
                ),
                (
                    "std/runtime/memory.vyrn",
                    include_str!("../../../std/runtime/memory.vyrn"),
                ),
                (
                    "std/runtime/address.vyrn",
                    include_str!("../../../std/runtime/address.vyrn"),
                ),
                // The loader links it into every program.
                ("std/text.vyrn", include_str!("../../../std/text.vyrn")),
                // The runtime imports `panic`, and a program imports `print`.
                ("std/assert.vyrn", include_str!("../../../std/assert.vyrn")),
                ("std/io.vyrn", include_str!("../../../std/io.vyrn")),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        );
        let opts = vyrn_frontend::loader::LoadOptions {
            std_root: Some("std".into()),
            expansions: vyrn_frontend::project::Expansions::shared(),
            ..Default::default()
        };
        vyrn_lower::load(src, "main.vyrn", &opts, &files, None)
            .map_err(|ds| ds.iter().map(|d| d.render()).collect::<Vec<_>>().join("\n"))
    }

    /// The gap message is the ladder's grouping key, so its shape is pinned:
    /// one construct, one line, no site-specific text in between.
    #[test]
    fn a_gap_names_the_construct_and_the_line() {
        let e: Result<(), String> = unsupported("`while`", 12);
        assert_eq!(
            e.unwrap_err(),
            "direct backend: no lowering for `while` at line 12"
        );
    }

    /// The core's row states the types of a specified builtin and [`bits_ins`] or [`unary_ins`]
    /// the instruction, so a row with no instruction would be a call the gap
    /// screen promises this walk reads and it cannot.
    #[test]
    fn builtin_rows_all_emit() {
        for (name, spec) in vyrn_lower::core::builtin_rows() {
            match spec {
                Spec::Bits(from, to) => assert!(
                    bits_ins(from, to).is_some(),
                    "`{name}` has a row and no instruction"
                ),
                Spec::Unary(admits) => {
                    let sizes = |t: &Type| match t.open_int() {
                        Some(s) => [8, 16, 32, 64]
                            .map(|n| Type::sized(s, vyrn_frontend::ast::Norm::lit(n)))
                            .to_vec(),
                        None => vec![t.clone()],
                    };
                    for t in admits.iter().flat_map(sizes) {
                        assert!(
                            unary_ins(name, &t).is_some(),
                            "`{name}` has no instruction at `{t}`"
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// `addr` and `adopt` change a type and emit nothing, so [`Fn_::core_mem`] answers them
    /// before the table; the core builder lowers each `...At`.
    #[test]
    fn every_mem_declaration_has_a_row() {
        let program = linked("fn main() -> Int64 {\n    return 0\n}\n").unwrap();
        let c = cx();
        for f in program.intrinsics() {
            if let Some(prim) = f.name.strip_prefix(vyrn_frontend::loader::MEM_PREFIX) {
                let emits = mem_ins(&c, prim).is_some();
                assert_eq!(
                    emits,
                    !(matches!(
                        prim,
                        "addr" | "adopt" | "addrBytes" | "addrShift" | "addrMax" | "fieldBytes"
                    ) || prim.ends_with("At")),
                    "`std/runtime/memory.{prim}`"
                );
            }
        }
    }

    /// A runtime name is declared once, so [`VyrnRt::reserve`] hands out one index per row and
    /// [`VyrnRt::take`] finds the row a body belongs to. [`VyrnRt::check`] refuses a link where a
    /// row has no body.
    #[test]
    fn every_runtime_helper_is_declared_once() {
        let names: vyrn_frontend::hash::QuickSet<&str> =
            RUNTIME_CALLS.iter().map(|(n, ..)| *n).collect();
        assert_eq!(
            names.len(),
            RUNTIME_CALLS.len(),
            "a runtime function is declared twice"
        );
    }

    fn cx() -> Cx<'static> {
        let base = Box::leak(Box::new(Base {
            world: Default::default(),
            erased: Default::default(),
            program: Box::leak(Box::new(
                vyrn_frontend::parser::parse_accum(vyrn_frontend::lexer::lex("").unwrap()).0,
            )),
            types: Box::leak(Box::default()),
            oracle: None,
            width: Width::W32,
            debug: false,
            entry: 0,
            sigs: QuickMap::default(),
            turns_run: None,
            devices: Default::default(),
            device_state: Default::default(),
            device_code: true,
            gen: None,
            generics: QuickMap::default(),
            higher_order: QuickMap::default(),
            skipped: vyrn_frontend::hash::QuickSet::default(),
            mem: QuickMap::default(),
            host: QuickMap::default(),
            fnval_copy: 0,
            fnval_move: 0,
            fnval_free: 0,
            globals: QuickMap::default(),
            aliasing: vyrn_frontend::hash::QuickSet::default(),
            externs: QuickMap::default(),
            // `Program`'s defaults: nothing here logs.
            audit: false,
            profile: false,
            named: false,
            compares: false,
            waits: None,
            // Every index 0: a `Cx` for a type-level test never emits a call.
            rt: Rt::default(),
            seed: Caches::default(),
        }));
        Cx::new(base, Reg::default())
    }

    /// The whole aggregate ABI in one assertion: a scalar is a wasm value, an
    /// aggregate is an `i32` address.
    #[test]
    fn an_aggregate_travels_as_the_address_of_its_slot() {
        let c = cx();
        assert_eq!(c.repr(&Type::Int, 0).unwrap(), Repr::Scalar(ValType::I64));
        assert_eq!(c.repr(&Type::Bool, 0).unwrap(), Repr::Scalar(ValType::I32));
        // A String is a pointer, so it is a scalar.
        assert_eq!(
            c.repr(&Type::string(), 0).unwrap(),
            Repr::Scalar(ValType::I32)
        );
        assert_eq!(c.repr(&Type::Unit, 0).unwrap(), Repr::Unit);
        let r = c.repr(
            &Type::Record(vec![
                Field {
                    name: "a".into(),
                    ty: Type::Bool,
                    placed: false,
                },
                Field {
                    name: "b".into(),
                    ty: Type::Int,
                    placed: false,
                },
            ]),
            0,
        );
        // `{ i1, i64 }`: the byte, then seven bytes of padding.
        assert_eq!(
            r.unwrap(),
            Repr::Agg(Arc::new(Layout {
                size: 16,
                align: 8,
                fields: vec![0, 8]
            }))
        );
        assert_eq!(
            c.repr(&Type::option(Type::Int), 0).unwrap().val(c.width),
            Some(ValType::I32)
        );
    }

    /// `shape_of` gives `Void` for an escaped type parameter, which would shrink a function
    /// silently. Every type goes through [`Cx::sub`] first; this asserts the refusal outside an
    /// instance and the substitution inside one.
    #[test]
    fn a_type_parameter_is_substituted_before_it_can_reach_a_layout() {
        let t = Type::Param("T".into());
        let mut c = cx();
        // Outside a monomorphization: refused, and the shape is `Void`.
        assert!(c.repr(&t, 0).is_err());
        assert_eq!(c.shape(&t), Shape::Void);
        // Inside one: the type the instantiation fixed, at every entry point.
        c.subst.insert("T".into(), Bound::Type(Type::Int));
        assert_eq!(c.repr(&t, 0).unwrap(), Repr::Scalar(ValType::I64));
        let i64 = Shape::Leaf(layout::Leaf::I64);
        assert_eq!(c.shape(&t), i64);
        assert_eq!(c.resolve(&t), Type::Int);
        assert!(c.ty_gap(&t, 0).is_none());
        // Through a constructor too: the element stride depends on `T`.
        assert_eq!(
            c.shape(&Type::inline(Intrinsic::ArrayN, t.clone(), 3)),
            Shape::Array(3, Box::new(i64.clone()))
        );
        assert_eq!(
            c.shape(&Type::option(t)),
            Shape::Struct(vec![i64.clone(), i64])
        );
    }

    /// A validated type has its base's representation, so a lowering that forgets the check
    /// passes every refinement example. This asserts the check is emitted, bare and inside a
    /// record field.
    #[test]
    fn a_validated_type_is_checked_wherever_it_is_reached() {
        let msg = "validation failed for `Age`";
        let bare = "type Age = Int64 where value >= 18 \
                    fn f(n: Int64) -> Int64 { let a: Age = n return a }
                    fn main() -> Int64 { return f(20) }";
        // Inside a record field: nothing about `{ i64 }` says the word is refined.
        let hidden = "type Age = Int64 where value >= 18 \
                      type U = { age: Age } \
                      fn f(n: Int64) -> Int64 { let u = U { age: n } return u.age }
                      fn main() -> Int64 { return f(20) }";
        for (what, src) in [("bare", bare), ("in a record", hidden)] {
            let p = linked(src).expect(what);
            let bytes = compile(&p, vyrn_lower::analyze(&p), &no_translator).expect(what);
            assert!(
                bytes.windows(msg.len()).any(|w| w == msg.as_bytes()),
                "{what}: no `where` check was emitted"
            );
        }
        // The message is the constructor's `panic` string, so any module declaring the type
        // carries it; the check is the call. A constant the checker proved emits no call,
        // so its module is the smaller.
        let proved = "type Age = Int64 where value >= 18                       fn f(n: Int64) -> Int64 { let a = Age(20) return a }
                      fn main() -> Int64 { return f(20) }";
        let p = linked(proved).unwrap();
        let small = compile(&p, vyrn_lower::analyze(&p), &no_translator).unwrap();
        let p = linked(bare).unwrap();
        let big = compile(&p, vyrn_lower::analyze(&p), &no_translator).unwrap();
        assert!(
            big.len() > small.len(),
            "a proven constant emitted a check: {} against {}",
            big.len(),
            small.len()
        );
    }

    /// A branch yielding `Ok(..)`/`Err(..)`, the shape `std/json` re-wraps a `stringFromBytes`
    /// result with, is typed by its position.
    #[test]
    fn a_branch_yields_a_result_when_the_position_names_one() {
        let src = "import { stringFromBytes } from \"std/text\"\n\
                   fn f(b: Array<UInt8>) -> Result<String, String> { \
                       return match stringFromBytes(b) { \
                           Ok(v) => Ok(v), \
                           Err(e) => Err(e), \
                       } } \
                   fn main() -> Int64 { \
                       return match f(bytes(\"hi\")) { Ok(s) => s.byteLength, Err(e) => 0 - 1 } }";
        let p = linked(src).unwrap();
        assert!(compile(&p, vyrn_lower::analyze(&p), &no_translator).is_ok());
    }

    /// `.length` in a branch, on every receiver that has one ([`length_ty`]).
    #[test]
    fn a_branch_reads_a_length_on_every_receiver_that_has_one() {
        let each = [
            ("a String", "String", "\"hi\"", "byteLength"),
            ("an Array", "Array<Int64>", "[1, 2]", "length"),
            ("a Map", "Map<String, Int64>", "[\"a\": 1]", "length"),
            ("a BoundedArray", "BoundedArray<Int64, 4>", "[]", "length"),
        ];
        for (what, ty, lit, field) in each {
            let src = format!(
                "fn main() -> Int64 {{ \
                     let v: {ty} = {lit} \
                     let o: Option<Int64> = Some(1) \
                     return match o {{ Some(n) => v.{field}, None => 0 }} }}"
            );
            let p = linked(&src).expect(what);
            assert!(
                compile(&p, vyrn_lower::analyze(&p), &no_translator).is_ok(),
                "{what}: {:?}",
                compile(&p, vyrn_lower::analyze(&p), &no_translator).unwrap_err()
            );
        }
    }

    /// Each shape below compiles outside a branch and must type inside one.
    #[test]
    fn a_branch_types_every_shape_the_emitting_path_lowers() {
        let cases = [
            // `Int32(n)`: the frontend's conversion table, which `call` also reads.
            (
                "a numeric conversion",
                "fn main() -> Int64 { let o: Option<Int64> = Some(1)                      let x: Int32 = match o { Some(n) => Int32(n), None => Int32(0) } return 0 }",
            ),
            // An empty `[]` is typed by the position, in an arm like anywhere.
            (
                "an empty array",
                "fn main() -> Int64 { let o: Option<Int64> = Some(1)                      let a: Array<Int64> = match o { Some(n) => [], None => [] }                      return a.length }",
            ),
            // `?` in an arm: the sum's success half.
            (
                "a propagation",
                "fn f(n: Int64) -> Option<Int64> { return Some(n) }                  fn g() -> Option<Int64> { let o: Option<Int64> = Some(1)                      return Some(match o { Some(n) => f(n)?, None => 0 }) }                  fn main() -> Int64 { return 0 }",
            ),
            // `Age?(n)` in an arm: an `Option` of the named type.
            (
                "a fallible construction",
                "type Age = Int64 where value >= 0                  fn main() -> Int64 { let o: Option<Int64> = Some(1)                      let r: Option<Age> = match o { Some(n) => Age?(n), None => Age?(0) }                      return 0 }",
            ),
        ];
        for (what, src) in cases {
            let p = linked(src).expect(what);
            let r = compile(&p, vyrn_lower::analyze(&p), &no_translator);
            assert!(r.is_ok(), "{what}: {}", r.unwrap_err());
        }
    }
}
