//! The wasm emitter ([`direct`]) and the helpers and constants it shares with
//! the rest of the compiler: `shape_of`, the type-to-shape match that [`layout`]
//! measures; [`coerce_plan`], the boundary coercion ladder; generic type-argument
//! solving; the instantiation limits; the generator-host imports and constants;
//! and the [`observe`] hooks a gate reads.

pub mod direct;
pub mod layout;
pub mod toolchain;
pub mod wasm;

use std::collections::HashMap;

use vyrn_frontend::ast::*;
use vyrn_frontend::prelude::{layouts, LayoutPart};
use vyrn_frontend::types::solve_param;

use layout::{Leaf, Shape};

/// Returns the index of the arm that tests a tag, and the tag, when a switch has
/// the `if let` shape: two arms, one testing a tag and one the default. Such a
/// switch lowers to a two-way branch. `tags` holds one entry per arm, `None` for
/// the default.
pub(crate) fn two_way(tags: &[Option<usize>]) -> Option<(usize, usize)> {
    match tags {
        [Some(t), None] => Some((0, *t)),
        [None, Some(t)] => Some((1, *t)),
        _ => None,
    }
}

/// The I/O error wording. The list lives in
/// [`vyrn_frontend::trap::IO`] so every engine reads one copy.
pub use vyrn_frontend::trap::{io as io_message, IO as IO_MESSAGES};

/// The wasm type one `extern` parameter or result crosses as: its leaf's
/// [`layout::Leaf::val_type`], or `None` for `Unit`. A `String` parameter
/// crosses as a `(ptr, len)` pair and is handled apart.
///
/// # Panics
///
/// On an aggregate: the checker's `extern_abi_type_ok` admits the scalars,
/// `String` and `Unit` only.
pub(crate) fn extern_abi(ty: &Type) -> Option<wasm::ValType> {
    match shape_of(ty, &HashMap::new()) {
        Shape::Void => None,
        Shape::Leaf(l) => Some(l.val_type()),
        s => unreachable!("the checker admits no `extern` of the shape {s:?}"),
    }
}

/// Records the instances the emitter emits, the coercion rungs it takes and the
/// type it derives for each core right-hand side, so a gate can compare them with
/// the checker's and `vyrn-lower`'s. Every hook records a decision already made.
/// Off (the default) it costs one thread-local read per hook; on, it grows one row
/// per decision, so only gates turn it on.
pub mod observe {
    use vyrn_frontend::ast::{Arg, Type};

    /// One body the emitter emitted: a function and its type arguments, for the
    /// gate that compares them with `vyrn-lower`'s instances. A lifted lambda is
    /// not recorded: it has no name the lowering can key against.
    #[derive(Debug, Clone)]
    pub struct Inst {
        pub name: String,
        pub args: Vec<Arg>,
    }

    thread_local! {
        static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static INSTS: std::cell::RefCell<Vec<Inst>> = const { std::cell::RefCell::new(Vec::new()) };
        static CROSSINGS: std::cell::RefCell<Vec<Crossing>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static TYPINGS: std::cell::RefCell<Vec<Typing>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Start recording on this thread, discarding anything already collected.
    pub fn start() {
        INSTS.with(|r| r.borrow_mut().clear());
        CROSSINGS.with(|r| r.borrow_mut().clear());
        TYPINGS.with(|r| r.borrow_mut().clear());
        ON.with(|o| o.set(true));
    }

    /// Stop recording. The `take_*` functions then hand over what was collected.
    pub fn stop() {
        ON.with(|o| o.set(false));
    }

    /// The instantiations recorded since [`start`]. Read after [`stop`].
    pub fn take_insts() -> Vec<Inst> {
        INSTS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    /// One boundary crossing an engine made: the type pair, which is its
    /// identity, and the rung it took.
    #[derive(Debug, Clone)]
    pub struct Crossing {
        pub from: Type,
        pub to: Type,
        pub rung: crate::Rung,
    }

    /// Records the rung an engine took. Every `return` path of a `coerce` calls
    /// this once, so the corpus gate's floor sees a rung that stops being
    /// reachable.
    pub(crate) fn note_rung(from: &Type, to: &Type, rung: crate::Rung) {
        if !on() {
            return;
        }
        CROSSINGS.with(|r| {
            r.borrow_mut().push(Crossing {
                from: from.clone(),
                to: to.clone(),
                rung,
            })
        });
    }

    /// The crossings recorded since [`start`]. Read after [`stop`].
    pub fn take_crossings() -> Vec<Crossing> {
        CROSSINGS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    /// One right-hand side of the core the emitter typed: the type it derived
    /// from the callee or the operator, and the producer type the checker wrote
    /// on the row.
    #[derive(Debug, Clone)]
    pub struct Typing {
        /// `"call"` or `"prim"`.
        pub kind: &'static str,
        /// The callee, or the operator.
        pub what: String,
        pub got: Type,
        pub checker: Type,
    }

    /// Records one typing. The emitter calls this, behind [`on`], at every `Call`
    /// and `Prim` it emits whose row carries the checker's type.
    pub(crate) fn note_typing(kind: &'static str, what: &str, got: &Type, checker: &Type) {
        TYPINGS.with(|r| {
            r.borrow_mut().push(Typing {
                kind,
                what: what.to_string(),
                got: got.clone(),
                checker: checker.clone(),
            })
        });
    }

    /// The typings recorded since [`start`]. Read after [`stop`].
    pub fn take_typings() -> Vec<Typing> {
        TYPINGS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    pub(crate) fn note_inst(name: &str, args: &[Arg]) {
        if !on() {
            return;
        }
        INSTS.with(|r| {
            r.borrow_mut().push(Inst {
                name: name.to_string(),
                args: args.to_vec(),
            })
        });
    }

    pub(crate) fn on() -> bool {
        ON.with(|o| o.get())
    }

    /// Runs `f` recording on this thread as the thread that started a parallel pass does (`on`
    /// is its [`on`]), then restores this thread's own setting, on unwind too: a helper thread
    /// outlives the pass and keeps no setting past the item.
    pub(crate) fn following<T>(on: bool, f: impl FnOnce() -> T) -> T {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                ON.with(|o| o.set(self.0));
            }
        }
        let _restore = Restore(ON.with(|o| o.replace(on)));
        f()
    }

    /// The crossings and typings one body recorded, which its merge hands back in body order.
    #[derive(Default)]
    pub(crate) struct Rows(Vec<Crossing>, Vec<Typing>);

    /// How many crossings and typings this thread holds, for [`since`].
    pub(crate) fn mark() -> (usize, usize) {
        (
            CROSSINGS.with(|r| r.borrow().len()),
            TYPINGS.with(|r| r.borrow().len()),
        )
    }

    /// Takes the rows this thread recorded after `at`, a [`mark`].
    pub(crate) fn since(at: (usize, usize)) -> Rows {
        Rows(
            CROSSINGS.with(|r| r.borrow_mut().split_off(at.0)),
            TYPINGS.with(|r| r.borrow_mut().split_off(at.1)),
        )
    }

    /// Appends rows [`since`] took, on the thread that reads them.
    pub(crate) fn absorb(rows: Rows) {
        CROSSINGS.with(|r| r.borrow_mut().extend(rows.0));
        TYPINGS.with(|r| r.borrow_mut().extend(rows.1));
    }
}

/// Every `wasi_snapshot_preview1` call a module imports, with its witx signature, in import
/// order. `std/mem` names each in lowerCamelCase: `fd_write` is `fdWrite`.
///
/// Each host implements exactly this set, and a test on each side compares its set with this
/// table: `vyrn-genwasm/src/wasi.rs` for the embedded engine, `wasi_host.c` for the wasm2c
/// route. `std/mem` declares each call as a Vyrn function and `web/wasi-min.js` implements it
/// for the browser, degraded: no argv, EOF on stdin, no preopens, every `path_open` NOENT.
pub const WASI_IMPORTS: &[(&str, &[wasm::ValType], &[wasm::ValType])] = {
    use wasm::ValType::{I32, I64};
    &[
        ("fd_write", &[I32, I32, I32, I32], &[I32]),
        ("fd_read", &[I32, I32, I32, I32], &[I32]),
        ("fd_close", &[I32], &[I32]),
        ("proc_exit", &[I32], &[]),
        (
            "path_open",
            &[I32, I32, I32, I32, I32, I64, I64, I32, I32],
            &[I32],
        ),
        ("path_rename", &[I32, I32, I32, I32, I32, I32], &[I32]),
        ("fd_sync", &[I32], &[I32]),
        ("fd_prestat_get", &[I32, I32], &[I32]),
        ("args_sizes_get", &[I32, I32], &[I32]),
        ("args_get", &[I32, I32], &[I32]),
        ("environ_sizes_get", &[I32, I32], &[I32]),
        ("environ_get", &[I32, I32], &[I32]),
        ("clock_time_get", &[I32, I64, I32], &[I32]),
        ("random_get", &[I32, I32], &[I32]),
        // `listDir`'s entries, in the host's order; `list_dir` sorts them.
        ("fd_readdir", &[I32, I32, I32, I64, I32], &[I32]),
    ]
};

/// The `WASI_IMPORTS` name of a `std/mem` host primitive: `fdWrite` is `fd_write`.
pub(crate) fn wasi_snake(camel: &str) -> String {
    camel
        .chars()
        .flat_map(|c| {
            [
                c.is_ascii_uppercase().then_some('_'),
                Some(c.to_ascii_lowercase()),
            ]
        })
        .flatten()
        .collect()
}

/// Every `vyrn_gen` import a generator module makes, with its wasm signature,
/// in import order. An `I32` argument is a guest address except `splice`'s
/// first, its tag, and `read`'s second, its mode.
///
/// The host side of each is the interpreter's own code (the piece arena,
/// `render_code`, the splice table, the lexer, the linker), so escaping,
/// identifier validation and float formatting match by construction.
pub(crate) const CODE_IMPORTS: &[(&str, &[wasm::ValType], &[wasm::ValType])] = {
    use wasm::ValType::{I32, I64};
    &[
        // A quote's part: its text, the key of the module that wrote it, and
        // the part's line and column there.
        ("text", &[I32, I32, I64, I64], &[I64]),
        // A String as the call site's data: a reflected type's spelling, or a
        // companion's answer.
        ("data", &[I32], &[I64]),
        // A hole's value: its tag, its word, its String, and the indentation
        // of the hole's line.
        ("splice", &[I32, I64, I32, I32], &[I64]),
        ("name", &[I32], &[I64]),
        // A report: its severity word, its anchor and its message.
        ("diag", &[I32, I32, I32], &[I64]),
        ("codeAt", &[I32, I64, I64, I32], &[I64]),
        // The parser a grammar writes.
        ("syntaxParser", &[I32], &[I64]),
        // The reports of a grammar's refusals.
        ("syntaxReporter", &[I32], &[I64]),
        ("at", &[I64, I32, I64, I64], &[I64]),
        ("concat", &[I64, I64], &[I64]),
        ("render", &[I64], &[I64]),
        // `render` answers with a length and the guest allocates, then `fetch`
        // copies: the host must not allocate inside guest memory.
        ("fetch", &[I32], &[]),
        // `reflect` asks the host for a value of a named type (`lex`,
        // `moduleInterface`, `contractOf`) as a flat atom stream; `nextInt` and
        // `nextStr` pull the atoms in the order the decoder walks the type.
        // `nextStr` answers with a length, as `render` does.
        ("reflect", &[I64, I32], &[]),
        ("nextInt", &[], &[I64]),
        ("nextStr", &[], &[I64]),
        // The mediated read that serves `readFile`, `readFileBytes` and `listDir`.
        ("read", &[I32, I32], &[I64]),
        // A `Code` generator's result, handed over as its handle.
        ("result", &[I64], &[]),
    ]
};

/// The `reflect` import's kinds: which builtin the host answers. The argument
/// is the module path, the contract name, or the source to lex or classify.
pub const REFLECT_MODULE_INTERFACE: i64 = 0;
pub const REFLECT_CONTRACT_OF: i64 = 1;
pub const REFLECT_LEX: i64 = 2;
pub const REFLECT_TYPE_ARG: i64 = 3;
pub const REFLECT_MODULE_CODE: i64 = 4;
pub const REFLECT_CODE_RUNS: i64 = 5;
pub const REFLECT_VYRN_MODULE: i64 = 6;
pub const REFLECT_VYRN_TYPE: i64 = 7;
pub const REFLECT_TEST_IMPORTS: i64 = 8;

pub use vyrn_frontend::checker::{
    GEN_ENTRY_CODE_RUNS, GEN_ENTRY_LEX, GEN_ENTRY_MODULE_CODE, GEN_ENTRY_MODULE_INTERFACE,
    GEN_ENTRY_TEST_IMPORTS, GEN_ENTRY_TYPE_ARG, GEN_ENTRY_VYRN_MODULE, GEN_ENTRY_VYRN_TYPE,
};

/// The atom-stream primitives the synthesized decoders call. The checker
/// declares and types them on a generator host; the emitter lowers them and
/// `vyrn-genwasm` writes the decoders.
pub use vyrn_frontend::checker::{GEN_CODE, GEN_NEXT_INT, GEN_NEXT_STR, GEN_REFLECT, GEN_RESULT};

/// The `splice` import's value tags: which interpreter `Val` the host rebuilds
/// from the word. Exactly the set `gen::gen_code_splice` accepts; `pub` so the
/// host reads this numbering.
pub const TAG_STR: i32 = 0;
pub const TAG_CODE: i32 = 1;
pub const TAG_BOOL: i32 = 2;
pub const TAG_INT: i32 = 3;
pub const TAG_UINT: i32 = 4;
pub const TAG_F64: i32 = 5;
pub const TAG_F32: i32 = 6;

/// The instantiation bounds. They live in `vyrn_frontend::types` because
/// `vyrn-lower`, below this crate, runs the same worklist.
pub use vyrn_frontend::types::{MONO_DEPTH_LIMIT, MONO_SIZE_LIMIT};

/// The phrase every instantiation-limit refusal contains. `vyrn check` matches
/// it to promote this one codegen error to a check failure.
pub const MONO_LIMIT_NEEDLE: &str = "past the instantiation limit";

/// The phrase every frame-size refusal contains, so a test pins the limit and
/// not its sentence.
pub const FRAME_LIMIT_NEEDLE: &str = "past the frame limit";

/// The phrase every statics-size refusal contains.
pub const STATICS_LIMIT_NEEDLE: &str = "past the statics limit";

/// Refuses an instantiation whose type arguments pass [`MONO_DEPTH_LIMIT`] or
/// [`MONO_SIZE_LIMIT`]. The message names the type, not the call chain: the type
/// is the chain written down (`P<P<P<..>>>`), and it is what the author changes.
pub fn check_inst_depth<'a>(
    name: &str,
    args: impl Iterator<Item = &'a Type>,
    line: usize,
    types: &HashMap<String, vyrn_frontend::ast::TypeDecl>,
) -> Result<(), String> {
    for a in args {
        let d = vyrn_frontend::types::type_depth(a);
        let too_deep = d > MONO_DEPTH_LIMIT;
        let size = vyrn_frontend::types::expanded_size(a, types, MONO_SIZE_LIMIT);
        if !too_deep && size.is_some() {
            continue;
        }
        let what = if too_deep {
            format!("nests {d} levels deep, past the limit of {MONO_DEPTH_LIMIT}")
        } else {
            format!("has more than {MONO_SIZE_LIMIT} parts once its records are written out")
        };
        let mut shown = a.to_string();
        if shown.len() > 80 {
            // The lexer accepts Unicode identifiers, and `truncate` panics
            // mid-character, so cut at a char boundary.
            let mut cut = 80;
            while !shown.is_char_boundary(cut) {
                cut -= 1;
            }
            shown.truncate(cut);
            shown.push_str("...");
        }
        return Err(format!(
            "instantiating `{name}` needs a type {MONO_LIMIT_NEEDLE}: it {what}\n  \
             note: `{name}` is declared on line {line}, and the type is `{shown}`\n  \
             note: a generic function that calls itself with a BIGGER type has no \
             finite set of instances \u{2014} the recursion has to shrink the type, not \
             only the count"
        ));
    }
    Ok(())
}

/// Reports the monomorphization limit's refusal, for `vyrn check`; other
/// codegen errors stay outside `check`'s contract. Of the calls the worklist
/// stopped at past the limit ([`vyrn_lower::World::unresolved`]), it words the
/// first by the callee's line, then its name and type arguments.
/// `vyrn-cli/tests/lowered.rs` asserts over the corpus that every instance the
/// emitter builds is one the lowering's worklist has.
///
/// # Panics
///
/// `world` was judged under an armed judgment memo, which only the editor arms.
pub fn check_instantiations(world: &vyrn_lower::World) -> Result<(), String> {
    let decls = world.ownership.proto.types();
    let stops = (world.unresolved.as_ref()).expect("the placer ran to its fixpoint");
    let past = (stops.iter()).filter(|u| u.why == vyrn_lower::Why::PastTheLimit);
    let at = |u: &&vyrn_lower::Unresolved| {
        (
            u.line,
            u.callee.clone(),
            u.args.iter().map(Arg::to_string).collect::<Vec<_>>(),
        )
    };
    past.min_by_key(at).map_or(Ok(()), |u| {
        check_inst_depth(&u.callee, u.args.iter().filter_map(Arg::ty), u.line, decls)
    })
}

pub(crate) use vyrn_frontend::types::normalize_fn_sig;

/// Bjoern Hoehrmann's UTF-8 validation DFA: 256 byte-class entries, then a
/// 108-entry (9 states x 12 classes) transition table. State 0 accepts, 12
/// rejects. The wasm emitter puts it in a data segment for `@__vyrn_utf8valid`,
/// which rejects what `String::from_utf8` rejects (overlong forms, surrogates,
/// code points above U+10FFFF).
///
/// The table is his, byte for byte, and the one piece of third-party code in
/// this repository. His MIT terms require the notice to travel with every copy,
/// including the binaries this emits it into:
///
/// ```text
/// Copyright (c) 2008-2009 Bjoern Hoehrmann <bjoern@hoehrmann.de>
/// See http://bjoern.hoehrmann.de/utf-8/decoder/dfa/ for details.
/// ```
///
/// The full notice is in `THIRD-PARTY-NOTICES.md`, which the release archive
/// ships.
pub(crate) fn utf8d_table() -> Vec<u8> {
    let mut t = vec![0u8; 256];
    for b in 0x80..=0x8F {
        t[b] = 1;
    }
    for b in 0x90..=0x9F {
        t[b] = 9;
    }
    for b in 0xA0..=0xBF {
        t[b] = 7;
    }
    t[0xC0] = 8;
    t[0xC1] = 8;
    for b in 0xC2..=0xDF {
        t[b] = 2;
    }
    t[0xE0] = 10;
    for b in 0xE1..=0xEC {
        t[b] = 3;
    }
    t[0xED] = 4;
    t[0xEE] = 3;
    t[0xEF] = 3;
    t[0xF0] = 11;
    for b in 0xF1..=0xF3 {
        t[b] = 6;
    }
    t[0xF4] = 5;
    for b in 0xF5..=0xFF {
        t[b] = 8;
    }
    #[rustfmt::skip]
    let trans: [u8; 108] = [
        0,12,24,36,60,96,84,12,12,12,48,72,
        12,12,12,12,12,12,12,12,12,12,12,12,
        12, 0,12,12,12,12,12, 0,12, 0,12,12,
        12,24,12,12,12,12,12,24,12,24,12,12,
        12,12,12,12,12,12,12,24,12,12,12,12,
        12,24,12,12,12,12,12,12,12,24,12,12,
        12,12,12,12,12,12,12,36,12,36,12,12,
        12,36,12,12,12,12,12,36,12,36,12,12,
        12,36,12,12,12,12,12,12,12,12,12,12,
    ];
    t.extend_from_slice(&trans);
    t
}

/// The type arguments a call or construction site instantiates a generic with:
/// `declared` are the parametric types (parameters, variant payloads, record
/// fields), `actual` the concrete types supplied. Each type parameter comes back
/// `Some` if the match fixed it, `None` if not. The caller decides what `None`
/// means; the wasm emitter refuses, because a `void` in a wasm signature makes a
/// different function.
pub(crate) fn solve_type_args(
    type_params: &[TypeParam],
    declared: &[Type],
    actual: &[Type],
) -> (HashMap<String, Arg>, Vec<Option<Arg>>) {
    let mut subst: HashMap<String, Arg> = HashMap::new();
    for (d, a) in declared.iter().zip(actual) {
        solve_param(d, a, &mut subst);
    }
    let args = (type_params.iter())
        .map(|p| subst.get(&p.name).cloned())
        .collect();
    (subst, args)
}

/// The declaration whose `where` predicate a value flowing from `from` into `to`
/// must satisfy, if any. Stated in `vyrn-frontend` so the interpreter
/// reads the same rule.
pub(crate) use vyrn_frontend::validate::required as validation_required;

/// One rung of the boundary ladder: how a value crosses into a declared type.
/// [`coerce_plan`] picks the rung and the emitter's `coerce` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rung {
    /// A `Never` reaching a boundary: the `panic` already left, so
    /// there is no value to reconcile.
    Never,
    /// A refined named type: coerce into the base, then run its `where`
    /// predicate. The base crossing is a rung of its own, at its own pair.
    Validate,
    /// A function value between `fn`-typed spellings: a re-tag, no instruction.
    FnRetag,
    /// A fixed array whose ELEMENT type changes: element by element, so each
    /// element crosses its own boundary (and validates, if it has one).
    Elementwise,
    /// A fixed array into the growable `{ptr,len,cap}` triple.
    Heapify,
    /// A fixed array into a `SmallArray`'s inline buffer.
    Inline,
    /// An integer resize: truncate, extend, or renormalise.
    Resize,
    /// Across the int/float line, or between the two float widths.
    FloatCross,
    /// A borrowed record read as a differently shaped record: its fields copied,
    /// owning nothing. An owned wider record is rebuilt by the core (`vyrn_lower::core::Builder::fit`).
    Rebuild,
    /// One sum at another shape of itself: the same variant names, a different
    /// slot count (`Validation<Unit>` and `Validation<Point>`, or a bare `None`
    /// built at the narrowest `Option`). The tag and the shared slots move; the
    /// rest is zero.
    Reshape,
    /// The bits are already right.
    Identity,
    /// No rung handles this pair.
    Refuse,
}

/// The variant names of a sum in tag order, or `None` for any other type.
/// [`coerce_plan`] compares them to decide whether two sums are one sum.
pub(crate) fn sum_variants(ty: &Type) -> Option<Vec<String>> {
    match ty {
        Type::Enum(vs) => Some(vs.iter().map(|v| v.name.clone()).collect()),
        _ => None,
    }
}

/// The variants of a sum in tag order, or `None` for any other type. `Option<T>`
/// resolves to `| None | Some(T)` and `Result<T, E>` to `| Err(E) | Ok(T)`.
pub(crate) fn sum_variants_of(
    ty: &Type,
    types: &HashMap<String, TypeDecl>,
) -> Option<Vec<EnumVariant>> {
    match vyrn_frontend::types::resolve(ty, types) {
        Type::Enum(vs) => Some(vs),
        _ => None,
    }
}

/// The error when a `coerce` arm cannot destructure the pair [`coerce_plan`]
/// sent it: the plan and the arm have come apart. One sentence for every arm.
pub(crate) fn plan_disagrees(from: &Type, to: &Type, rung: Rung) -> String {
    format!("the coercion plan placed {rung:?} for `{from}` into `{to}` and the emitter's arm for it cannot take that pair")
}

/// The rung a value crossing from `from` into `to` takes.
///
/// The interpreter's `coerce` has no `from`, so it is not held to this plan.
/// The middle rungs' guards are disjoint except for an integer pair that shares
/// one leaf (`I8` for `Int8` and `UInt8`), which is why the resize comes before
/// [`Rung::Identity`]. Equal shapes are one representation, so the rungs that
/// move bytes unchanged test shape equality. The five SIMD types share `V128`:
/// the checker, not this plan, keeps an `F32x4` out of an `F64x2`.
pub fn coerce_plan(from: &Type, to: &Type, types: &HashMap<String, TypeDecl>) -> Rung {
    let (rf, rt) = (
        vyrn_frontend::types::resolved(from, types),
        vyrn_frontend::types::resolved(to, types),
    );
    // Integers compare by resolved spelling: `Int` and `Int64` are one type,
    // and that pair needs no rung.
    let num = |t: &Type| matches!(t, Type::Int | Type::IntN { .. });
    let flt = |t: &Type| matches!(t, Type::Float | Type::Float32);
    if matches!(from, Type::Never) {
        return Rung::Never;
    }
    if validation_required(from, to, types).is_some() {
        return Rung::Validate;
    }
    if num(&rf) && num(&rt) && rf != rt {
        return Rung::Resize;
    }
    if (flt(&rf) || flt(&rt)) && (num(&rf) || num(&rt) || flt(&rf) && flt(&rt)) && rf != rt {
        return Rung::FloatCross;
    }
    if matches!(*rf, Type::Fn(..)) && matches!(*rt, Type::Fn(..)) {
        return Rung::FnRetag;
    }
    match (rf.as_inline(), rt.as_inline(), &*rt) {
        (Some((Intrinsic::ArrayN, fi, fnn)), Some((Intrinsic::ArrayN, ti, tn)), _)
            if fi != ti && fnn == tn =>
        {
            return Rung::Elementwise
        }
        (Some((Intrinsic::ArrayN, fi, _)), _, Type::Array(ti))
            if fi == &**ti || shape_of(fi, types) == shape_of(ti, types) =>
        {
            return Rung::Heapify
        }
        (Some((Intrinsic::ArrayN, fi, len)), Some((Intrinsic::SmallArray, ti, n)), _)
            if shape_of(fi, types) == shape_of(ti, types) && len <= n =>
        {
            return Rung::Inline
        }
        _ => {}
    }
    if shape_of(from, types) == shape_of(to, types) {
        return Rung::Identity;
    }
    // Two shapes of one sum. The variant names decide, so a generic enum at two
    // instantiations qualifies and two different enums of one width do not.
    if let (Some(a), Some(b)) = (sum_variants(&rf), sum_variants(&rt)) {
        if a == b {
            return Rung::Reshape;
        }
    }
    match (
        vyrn_frontend::types::record_fields(&rf, types),
        vyrn_frontend::types::record_fields(&rt, types),
    ) {
        (Some(_), Some(_)) => Rung::Rebuild,
        _ => Rung::Refuse,
    }
}

/// A payload's word count, stated in [`vyrn_frontend::types`] because `own`
/// asks the same question of the same types.
pub(crate) use vyrn_frontend::types::payload_words as payload_words_of;

/// The shape of a Vyrn type: the one match from a type to a memory layout.
/// `ty` is resolved here but not substituted; a caller inside a monomorphized
/// body substitutes first.
pub(crate) fn shape_of(ty: &Type, types: &HashMap<String, TypeDecl>) -> Shape {
    let leaf = Shape::Leaf;
    let words = |n: usize| vec![leaf(Leaf::I64); n];
    let st = Shape::Struct;
    match &*vyrn_frontend::types::resolved(ty, types) {
        Type::Int => leaf(Leaf::I64),
        Type::IntN { bits, .. } => leaf(match *bits {
            8 => Leaf::I8,
            16 => Leaf::I16,
            32 => Leaf::I32,
            64 => Leaf::I64,
            _ => unreachable!("the frontend builds `IntN` at 8, 16, 32 and 64 bits only"),
        }),
        Type::Float => leaf(Leaf::F64),
        Type::Float32 => leaf(Leaf::F32),
        // `I32x4` and `Mask32x4` share one representation, so an `I32x4`
        // comparison yields a `Mask32x4` with no conversion.
        Type::F32x4 | Type::I32x4 | Type::Mask32x4 | Type::F64x2 | Type::Mask64x2 => {
            leaf(Leaf::V128)
        }
        Type::Bool => leaf(Leaf::I1),
        // A logger handle is a pointer to its name string, a task one to its block.
        Type::Str | Type::Logger | Type::Task(_) => leaf(Leaf::Ptr),
        // `Never` carries no value, so it lowers like `Unit`.
        Type::Unit | Type::Never => Shape::Void,
        Type::Array(_) => header(layouts::array::PARTS, Shape::Void),
        // `{ ptr data, i64 len, i64 tag, i64 pay, i64 cur, i64 gen }`. A
        // negative `tag` is a buffer: `data`/`len` are the array and `cur` the
        // read position. Otherwise it is a step: `tag`/`pay` are a `fn` value,
        // `cur`/`gen` the `Ref<Int64>` cursor it is called with, `len` is 1 once
        // the step answers `None`, and `data` is null. The pairs sit 8-aligned so
        // `&s + 16` and `&s + 32` are those values. Nothing reads a field whose
        // variant it has not tested.
        Type::Stream(_) => st([vec![leaf(Leaf::Ptr)], words(5)].concat()),
        Type::Map(..) => header(layouts::map::PARTS, Shape::Void),
        t @ Type::App(Head::Intrinsic(_), _) => match t.as_inline() {
            Some((Intrinsic::ArrayN, inner, n)) => {
                Shape::Array(n, Box::new(shape_of(inner, types)))
            }
            Some((Intrinsic::SmallArray, inner, n)) => header(
                layouts::small_array::PARTS,
                Shape::Array(n, Box::new(shape_of(inner, types))),
            ),
            None => Shape::Void,
        },
        Type::Record(fields) => st(in_layout_order(fields, types)
            .into_iter()
            .map(|(_, s)| s)
            .collect()),
        // `{ i64 tag, i64 slot0, ... }`: one slot per payload word of the widest
        // variant, so a two-word payload rides inline, not in a heap box.
        Type::Enum(vs) => st(words(1 + enum_slots_of(vs, types))),
        // On a generator host, `Code` is an opaque `i64` handle into the host's
        // piece arena: the one `Named` that survives `resolve` undeclared.
        Type::Named(n) if vyrn_frontend::ast::is_gen_handle(n) => leaf(Leaf::I64),
        // Unreachable after `resolve` (Named/Union/App/transformers/params reduced
        // away), or an intrinsic the parser did not build. `Err` is the checker's
        // recovery sentinel, and a program
        // with an `Err` has diagnostics and never reaches codegen. An order is
        // a type argument only, and `Elem` of a parameter is substituted away.
        Type::Order(_) | Type::Elem(_) => Shape::Void,
        Type::Named(_)
        | Type::Union(_)
        | Type::App(Head::Decl(_), _)
        | Type::Omit(..)
        | Type::Pick(..)
        | Type::Merge(..)
        | Type::Partial(..)
        | Type::Param(_)
        | Type::Err => Shape::Void,
        // A stored function value: `{ i64 tag, i64 payload }`. The tag selects
        // the named function or lifted lambda; the payload is 0 or a pointer to
        // the malloc'd capture block. `resolve` answers `Fn([], T)` for a
        // `lazy T` field, so the `Lazy` arm is unreachable.
        Type::Fn(..) | Type::Lazy(_) => st(words(2)),
    }
}

/// The shape of a built-in type's header: its declared `parts` in order, the
/// type's inline elements (`inline`) where a part says so.
fn header(parts: &[LayoutPart], mut inline: Shape) -> Shape {
    Shape::Struct(
        (parts.iter())
            .map(|p| match p {
                LayoutPart::Ptr => Shape::Leaf(Leaf::Ptr),
                LayoutPart::U32 => Shape::Leaf(Leaf::I32),
                LayoutPart::I64 => Shape::Leaf(Leaf::I64),
                LayoutPart::Inline => std::mem::replace(&mut inline, Shape::Void),
            })
            .collect(),
    )
}

/// A record's fields with their shapes, in memory order: descending alignment, then name.
/// The order is a function of the field set, so two record types with the same fields share
/// one layout whatever order each declares, and a value crosses between them with no
/// instruction (`language.md`: they are interchangeable). No member pads before another.
pub(crate) fn in_layout_order<'a>(
    fields: &'a [Field],
    types: &HashMap<String, TypeDecl>,
) -> Vec<(&'a Field, Shape)> {
    let mut members: Vec<_> = fields.iter().map(|f| (f, shape_of(&f.ty, types))).collect();
    members.sort_by(|(f, s), (g, t)| t.align().cmp(&s.align()).then_with(|| f.name.cmp(&g.name)));
    members
}

/// The slots one variant's payloads occupy, laid out consecutively.
fn variant_slots_of(payload: &[Type], types: &HashMap<String, TypeDecl>) -> usize {
    payload.iter().map(|p| payload_words_of(p, types)).sum()
}

/// A sum's slot count: the widest variant's.
fn enum_slots_of(vs: &[EnumVariant], types: &HashMap<String, TypeDecl>) -> usize {
    vs.iter()
        .map(|v| variant_slots_of(&v.payload, types))
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vyrn_frontend::check;

    /// The core builder lowers a header part by [`vyrn_frontend::prelude::header_part`], so its
    /// offset is the one [`header`] lays out, for every field of every type.
    #[test]
    fn each_header_offset_is_the_layouts() {
        for &(ty, names, parts) in layouts::NAMED {
            let l = header(parts, Shape::Void).layout().unwrap();
            let past = if ty == "String" { l.size } else { 0 };
            for (f, at) in names.iter().zip(&l.fields) {
                let off = vyrn_frontend::prelude::header_part(&format!("{ty}.{f}")).map(|p| p.0);
                assert_eq!(off, Some(i64::from(*at) - i64::from(past)), "{ty}.{f}");
            }
        }
    }

    /// Written out rather than derived, so a change to `shape_of` or to the
    /// layout arithmetic has to disagree with numbers a person wrote down.
    #[test]
    fn each_runtime_shape_has_the_layout_written_down() {
        let types: HashMap<String, TypeDecl> = HashMap::new();
        let rec = |fs: &[Type]| {
            Type::Record(
                fs.iter()
                    .enumerate()
                    .map(|(i, t)| Field {
                        name: format!("f{i}"),
                        ty: t.clone(),
                    })
                    .collect(),
            )
        };
        let int = |bits, signed| Type::IntN { bits, signed };
        let u8t = int(8, false);
        let fn0 = || Type::Fn(Vec::new(), Box::new(Type::Int));
        let cases: Vec<(Type, u32, u32, &[u32])> = vec![
            (Type::Int, 8, 8, &[]),
            (int(32, true), 4, 4, &[]),
            (int(16, true), 2, 2, &[]),
            (u8t.clone(), 1, 1, &[]),
            (Type::Bool, 1, 1, &[]),
            (Type::Float, 8, 8, &[]),
            (Type::Float32, 4, 4, &[]),
            (Type::Str, 4, 4, &[]),
            (Type::F32x4, 16, 16, &[]),
            (Type::Unit, 0, 1, &[]),
            // The built-in sums: an `i64` tag plus one slot per payload word.
            (Type::option(Type::Int), 16, 8, &[0, 8]),
            (Type::result(Type::Int, Type::Str), 16, 8, &[0, 8]),
            (Type::option(fn0()), 24, 8, &[0, 8, 16]),
            // A 4-byte hole after the data pointer.
            (Type::Array(Box::new(Type::Str)), 24, 8, &[0, 8, 16]),
            (
                Type::Stream(Box::new(Type::Int)),
                48,
                8,
                &[0, 8, 16, 24, 32, 40],
            ),
            // The trailing index pointer pads the size to 32, not 28.
            (
                Type::Map(Box::new(Type::Str), Box::new(Type::Int)),
                32,
                8,
                &[0, 4, 8, 16, 24],
            ),
            (fn0(), 16, 8, &[0, 8]),
            (rec(&[]), 0, 1, &[]),
            // Descending alignment, then name: f2, f4, f1, f0, f3, with no hole.
            (
                rec(&[Type::Bool, Type::Str, Type::Int, u8t.clone(), Type::Float]),
                24,
                8,
                &[0, 8, 16, 20, 21],
            ),
            // The vector goes first; the byte after it pads the size to 32.
            (rec(&[u8t.clone(), Type::F64x2]), 32, 16, &[0, 16]),
            (Type::inline(Intrinsic::ArrayN, Type::I32x4, 3), 48, 16, &[]),
            (Type::inline(Intrinsic::ArrayN, Type::Int, 4), 32, 8, &[]),
            (Type::inline(Intrinsic::ArrayN, u8t.clone(), 3), 3, 1, &[]),
            (
                Type::inline(Intrinsic::SmallArray, Type::Int, 4),
                56,
                8,
                &[0, 8, 16, 24],
            ),
            // The inline buffer ends at 23, and the tail pads to 24.
            (
                Type::inline(Intrinsic::SmallArray, u8t, 3),
                24,
                8,
                &[0, 8, 16, 20],
            ),
            (
                Type::inline(Intrinsic::SmallArray, Type::Str, 2),
                32,
                8,
                &[0, 8, 16, 20],
            ),
        ];
        for (ty, size, align, fields) in cases {
            let l = shape_of(&ty, &types).layout().unwrap();
            assert_eq!(
                (l.size, l.align, &l.fields[..]),
                (size, align, fields),
                "the layout of `{ty}`"
            );
        }
    }

    /// Two record types with one field set lay their fields out in one order.
    #[test]
    fn a_record_layout_ignores_the_declared_field_order() {
        let types = HashMap::new();
        let f = |name: &str, ty: Type| Field {
            name: name.into(),
            ty,
        };
        let a = [f("b", Type::Bool), f("x", Type::Int), f("y", Type::Str)];
        let b = [f("y", Type::Str), f("x", Type::Int), f("b", Type::Bool)];
        let names = |fs: &[Field]| -> Vec<String> {
            let order = in_layout_order(fs, &types);
            order.into_iter().map(|(f, _)| f.name.clone()).collect()
        };
        assert_eq!(names(&a), ["x", "y", "b"]);
        assert_eq!(names(&b), ["x", "y", "b"]);
    }

    /// `536870912 * 8` is 2^32, which wraps to zero: a 4 GiB array that would
    /// pass the frame limit as needing no bytes.
    #[test]
    fn a_shape_past_four_gigabytes_is_refused_rather_than_wrapped() {
        let types = HashMap::new();
        let i64s = |n| Type::inline(Intrinsic::ArrayN, Type::Int, n);
        let byte = Type::IntN {
            bits: 8,
            signed: true,
        };
        let field = |name: &str, ty| Field {
            name: name.into(),
            ty,
        };
        for (ty, wrapped) in [
            (i64s(600_000_000), 505_032_704u64),
            (i64s(536_870_912), 0),
            (
                Type::inline(Intrinsic::ArrayN, i64s(100_000), 100_000),
                2_690_588_672,
            ),
            (
                Type::Record(vec![field("b", byte), field("a", i64s(600_000_000))]),
                505_032_712,
            ),
        ] {
            let e = shape_of(&ty, &types)
                .layout()
                .expect_err(&format!("`{ty}` wrapped to {wrapped} instead"));
            assert!(
                e.contains("bytes, past the 4294967295 one shape may occupy")
                    && e.contains("belongs on the heap as `Array<T>`"),
                "`{ty}`: {e}"
            );
        }
        // The largest shape that fits keeps its exact size.
        let l = shape_of(&i64s(536_870_911), &types).layout().unwrap();
        assert_eq!(l.size, 4_294_967_288);
    }

    /// One `Type` per variant of the type enum. [`Type::VARIANTS`] and the
    /// exhaustive match in [`Type::variant_name`] hold it complete.
    fn layout_seeds() -> Vec<Type> {
        let b = |t: Type| Box::new(t);
        vec![
            Type::Int,
            Type::IntN {
                bits: 8,
                signed: false,
            },
            Type::IntN {
                bits: 16,
                signed: true,
            },
            Type::IntN {
                bits: 32,
                signed: true,
            },
            Type::Float,
            Type::Float32,
            Type::F32x4,
            Type::I32x4,
            Type::F64x2,
            Type::Mask32x4,
            Type::Mask64x2,
            Type::Bool,
            Type::Str,
            Type::Unit,
            Type::Named("Nowhere".into()),
            Type::Union(vec![Type::Named("Nowhere".into())]),
            Type::Record(Vec::new()),
            Type::Omit(b(Type::Record(Vec::new())), vec!["f".into()]),
            Type::Pick(b(Type::Record(Vec::new())), vec!["f".into()]),
            Type::Merge(b(Type::Record(Vec::new())), b(Type::Record(Vec::new()))),
            Type::Partial(b(Type::Record(Vec::new()))),
            Type::Enum(Vec::new()),
            Type::Param("T".into()),
            Type::app("Box", [Type::Int]),
            Type::Array(b(Type::Int)),
            Type::inline(Intrinsic::ArrayN, Type::Int, 4),
            Type::inline(Intrinsic::SmallArray, Type::Int, 3),
            Type::Map(b(Type::Str), b(Type::Int)),
            Type::Stream(b(Type::Int)),
            Type::Task(b(Type::Int)),
            Type::Logger,
            Type::Fn(vec![Type::Int], b(Type::Unit)),
            Type::Lazy(b(Type::Int)),
            Type::Never,
            Type::Err,
            Type::Order(Box::new(
                vyrn_frontend::order::Order::asc(
                    Type::Int,
                    &[],
                    &HashMap::<String, vyrn_frontend::ast::TypeDecl>::new(),
                )
                .expect("an integer orders by its value"),
            )),
            Type::Elem(b(Type::Param("O".into()))),
        ]
    }

    /// Three wrappers per type that [`grow`] lacks: a one-field record (the
    /// member's alignment), an `i8`-then-`t` record (the hole in front of it),
    /// and a one-payload enum.
    fn in_records(ts: &[Type]) -> Vec<Type> {
        let field = |n: &str, x: &Type| Field {
            name: n.into(),
            ty: x.clone(),
        };
        let byte = Type::IntN {
            bits: 8,
            signed: true,
        };
        ts.iter()
            .flat_map(|t| {
                [
                    Type::Record(vec![field("a", t)]),
                    Type::Record(vec![field("n", &byte), field("a", t)]),
                    Type::Enum(vec![EnumVariant {
                        name: "V".into(),
                        payload: vec![t.clone()],
                    }]),
                ]
            })
            .collect()
    }

    /// Every composite shape, over the types it is given: containers, both
    /// generic applications, function types of three arities, and the sized
    /// containers at two capacities.
    fn grow(base: &[Type], pairs: &[Type]) -> Vec<Type> {
        let mut out = Vec::new();
        for t in base {
            let b = || Box::new(t.clone());
            out.extend([
                Type::option(t.clone()),
                Type::Array(b()),
                Type::Stream(b()),
                Type::Lazy(b()),
                Type::inline(Intrinsic::ArrayN, t.clone(), 4),
                Type::inline(Intrinsic::ArrayN, t.clone(), 8),
                Type::inline(Intrinsic::SmallArray, t.clone(), 4),
                Type::inline(Intrinsic::SmallArray, t.clone(), 8),
                Type::app("P", [t.clone()]),
                Type::app("Q", [t.clone()]),
                Type::Fn(vec![], b()),
                Type::Fn(vec![t.clone()], Box::new(Type::Unit)),
            ]);
        }
        for a in pairs {
            for c in pairs {
                out.extend([
                    Type::result(a.clone(), c.clone()),
                    Type::Map(Box::new(a.clone()), Box::new(c.clone())),
                    Type::app("P", [a.clone(), c.clone()]),
                    Type::Fn(vec![a.clone(), c.clone()], Box::new(Type::Unit)),
                    Type::Fn(vec![a.clone()], Box::new(c.clone())),
                ]);
            }
        }
        out
    }

    /// Over a few thousand type trees built from [`layout_seeds`] by [`grow`]
    /// and [`in_records`]: every tree has a padded layout, and every [`Leaf`]
    /// is some tree's, so no leaf is dead.
    #[test]
    fn every_type_has_a_padded_layout_and_every_leaf_is_reached() {
        let types = HashMap::new();
        let seeds = layout_seeds();
        // `variant_name` is exhaustive, so a new variant stops this file
        // compiling; `VARIANTS` makes a named but unseeded variant fail the test.
        let seeded: std::collections::BTreeSet<&str> =
            seeds.iter().map(|t| t.variant_name()).collect();
        for v in Type::VARIANTS {
            assert!(seeded.contains(v), "no seed for Type::{v}");
        }
        assert!(
            seeded.iter().all(|s| Type::VARIANTS.contains(s)),
            "a seed names a variant Type::VARIANTS does not list"
        );
        let d1 = grow(&seeds, &seeds[..8]);
        let d2 = grow(&d1[..200], &d1[..20]);
        let all: Vec<Type> = seeds
            .iter()
            .chain(d1.iter())
            .chain(d2.iter())
            .chain(in_records(&seeds).iter())
            .chain(in_records(&d1[..60]).iter())
            .cloned()
            .collect();

        // Exhaustive, so a new leaf has to be given a slot here.
        let slot = |l: Leaf| match l {
            Leaf::I1 => 0,
            Leaf::I8 => 1,
            Leaf::I16 => 2,
            Leaf::I32 => 3,
            Leaf::I64 => 4,
            Leaf::Ptr => 5,
            Leaf::F32 => 6,
            Leaf::F64 => 7,
            Leaf::V128 => 8,
        };
        fn leaves(s: &Shape, out: &mut dyn FnMut(Leaf)) {
            match s {
                Shape::Void => {}
                Shape::Leaf(l) => out(*l),
                Shape::Struct(ms) => ms.iter().for_each(|m| leaves(m, out)),
                Shape::Array(_, e) => leaves(e, out),
            }
        }
        let mut reached = [false; 9];
        for ty in &all {
            let s = shape_of(ty, &types);
            let l = s
                .layout()
                .unwrap_or_else(|e| panic!("`{ty}` has no layout: {e}"));
            assert!(l.align.is_power_of_two(), "`{ty}`: align {}", l.align);
            assert_eq!(l.size % l.align, 0, "`{ty}`: size {} is not padded", l.size);
            leaves(&s, &mut |l| reached[slot(l)] = true);
        }
        assert_eq!(reached, [true; 9], "a leaf no type reaches");
        assert!(all.len() > 4_000, "the corpus shrank to {}", all.len());
    }

    /// Exercises the `Record`, `Enum` and `Lazy` arms of [`solve_param`]
    /// directly. The checker refuses the first two shapes (next test); a
    /// generic `lazy` field reaches the third.
    #[test]
    fn the_filled_arms_bind_a_parameter_the_fall_through_walked_past() {
        let t = || Type::Param("T".into());
        let fld = |n: &str, ty: Type| Field { name: n.into(), ty };
        let var = |n: &str, payload: Vec<Type>| EnumVariant {
            name: n.into(),
            payload,
        };
        let solved = |p: Type, a: Type| {
            let mut s = HashMap::new();
            solve_param(&p, &a, &mut s);
            s.get("T").and_then(Arg::ty).cloned()
        };

        // A record matches by field NAME, and a wider argument is still a match.
        assert_eq!(
            solved(
                Type::Record(vec![fld("v", t())]),
                Type::Record(vec![fld("other", Type::Bool), fld("v", Type::Str)]),
            ),
            Some(Type::Str),
        );
        // An enum matches by variant NAME, then payload-wise.
        assert_eq!(
            solved(
                Type::Enum(vec![var("Empty", vec![]), var("W", vec![t()])]),
                Type::Enum(vec![var("W", vec![Type::Int]), var("Empty", vec![])]),
            ),
            Some(Type::Int),
        );
        // `lazy T` in either spelling; the two are one type.
        assert_eq!(
            solved(Type::Lazy(Box::new(t())), Type::Lazy(Box::new(Type::Float))),
            Some(Type::Float),
        );
        assert_eq!(
            solved(
                Type::Lazy(Box::new(t())),
                Type::Fn(vec![], Box::new(Type::Float))
            ),
            Some(Type::Float),
        );
    }

    /// The checker refuses the record and enum shapes those arms handle
    /// (`Checker::unify`'s fall-through is a diagnostic), so `solve_param`
    /// never faces one. If one starts checking, this fails.
    #[test]
    fn the_checker_refuses_every_shape_the_fall_through_used_to_swallow() {
        let cases: &[(&str, &str)] = &[
            // A structural record parameter naming the type parameter.
            (
                "Record",
                "type Box<T> = { value: T }\n\
                 fn unwrap<T>(b: { value: T }) -> T { return b.value }\n\
                 fn main() -> Int64 { let n = Box { value: 7 }\n return unwrap(n) }",
            ),
            // An enum variant whose payload is a record naming the parameter.
            (
                "Enum",
                "type Cell = { v: Int64 }\n\
                 type Wrap<T> = enum { Empty, W({ v: T }) }\n\
                 fn main() -> Int64 { let c = Cell { v: 7 }\n let w = W(c)\n return 0 }",
            ),
        ];
        for (what, src) in cases {
            assert!(
                check(src).is_err(),
                "{what}: the checker accepted this, so `solve_param` now faces it \u{2014} \
                 see the arms above"
            );
        }
    }

    /// `std/mem` declares each `WASI_IMPORTS` call, with the table's signature, and no other:
    /// the checker reads these declarations and the emitter reads the table. A declaration is a
    /// wasi call when its doc line opens with the call's name and a parenthesis.
    #[test]
    fn std_mem_declares_exactly_the_wasi_calls() {
        use crate::wasm::ValType::{self, I32, I64};
        use std::collections::BTreeMap;
        let ty = |t: &str| match t.trim() {
            "Int32" => I32,
            "Int64" => I64,
            t => panic!("`{t}` is not a wasi type"),
        };
        let mut declared: BTreeMap<String, (Vec<ValType>, Vec<ValType>)> = BTreeMap::new();
        let mut doc = None;
        for line in include_str!("../../../std/mem.vyrn").lines() {
            if let Some(d) = line.strip_prefix("/// `") {
                let name = d.split_once('(').map(|(n, _)| n);
                doc = name.filter(|n| {
                    n.bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
                });
            }
            let Some(sig) = line.strip_prefix("export intrinsic fn ") else {
                continue;
            };
            let sig = sig.trim_end_matches(" effects trap");
            let Some(wasi) = doc.take() else { continue };
            let (name, sig) = sig.split_once('(').expect("a signature");
            let (params, ret) = sig.split_once(')').expect("a signature");
            assert_eq!(wasi_snake(name), wasi, "`{name}` is documented as `{wasi}`");
            let params = params.split(',').filter(|p| !p.is_empty());
            let params = params.map(|p| ty(p.split_once(':').expect("a parameter").1));
            let ret = ret.strip_prefix(" -> ").map(ty);
            declared.insert(
                wasi.to_string(),
                (params.collect(), ret.into_iter().collect()),
            );
        }
        let want: BTreeMap<_, _> = WASI_IMPORTS
            .iter()
            .map(|(n, p, r)| (n.to_string(), (p.to_vec(), r.to_vec())))
            .collect();
        assert_eq!(declared, want);
    }

    /// `web/wasi-min.js` implements every `WASI_IMPORTS` call. It also implements calls the
    /// table omits (`fd_seek`, `fd_fdstat_get`): wasi-libc's C route imports them and no module
    /// the direct backend emits does.
    #[test]
    fn the_browser_host_implements_every_wasi_call() {
        let js = include_str!("../../../web/wasi-min.js");
        let (_, object) = js
            .split_once(
                "  const wasi = {
",
            )
            .expect("the wasi object");
        let (object, _) = object
            .split_once(
                "
  };",
            )
            .expect("the wasi object");
        let keys: Vec<&str> = object
            .lines()
            .filter_map(|l| l.strip_prefix("    "))
            .map(|l| l.split([',', ':']).next().unwrap_or_default())
            .collect();
        for (name, ..) in WASI_IMPORTS {
            assert!(
                keys.contains(name),
                "web/wasi-min.js does not implement `{name}`"
            );
        }
    }
}
