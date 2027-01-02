//! What the loader does, checked by running the linked program through the direct
//! backend in the driver's WASI host: a right link answers 42.
//!
//! The tests live here, not in `src/loader.rs`: `vyrn-codegen` and `vyrn-cli` depend on
//! `vyrn-frontend`, so a unit test reaching for them links a second copy of the crate with
//! a distinct `Program` type. Tests of the loader's internals stay in `src/loader.rs`.

use std::collections::HashMap;
use vyrn_frontend::loader::*;
use vyrn_genwasm::engine;

mod common;
use common::run_compiled;

/// Links `root`, then runs the rewrites the check reads a program through, as
/// the compiler does before each check.
fn load(
    root: &str,
    root_id: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&vyrn_frontend::gen::GenEngine>,
) -> Result<vyrn_frontend::ast::Program, Vec<vyrn_frontend::diagnostics::Diagnostic>> {
    let mut program = vyrn_frontend::loader::load(root, root_id, opts, resolver, engine)?;
    let refused = vyrn_frontend::ctor::before_check(&mut program);
    if refused.is_empty() {
        Ok(program)
    } else {
        Err(refused)
    }
}

/// Every runtime module a builtin can inject, their imports, and `std/runtime`,
/// where the compiled route finds builtin bodies. Added to every resolver: injection
/// depends on the mention, so a test need not know which files a builtin implies.
const RT_FILES: &[(&str, &str)] = &[
    ("std/json.vyrn", include_str!("../../../std/json.vyrn")),
    (
        "std/validation.vyrn",
        include_str!("../../../std/validation.vyrn"),
    ),
    (
        "std/json/reader.vyrn",
        include_str!("../../../std/json/reader.vyrn"),
    ),
    (
        "std/json/decoder.vyrn",
        include_str!("../../../std/json/decoder.vyrn"),
    ),
    (
        "std/numbers.vyrn",
        include_str!("../../../std/numbers.vyrn"),
    ),
    ("std/parse.vyrn", include_str!("../../../std/parse.vyrn")),
    (
        "std/generator/code.vyrn",
        include_str!("../../../std/generator/code.vyrn"),
    ),
    (
        "std/encoding.vyrn",
        include_str!("../../../std/encoding.vyrn"),
    ),
    ("std/text.vyrn", include_str!("../../../std/text.vyrn")),
    (
        "std/strings.vyrn",
        include_str!("../../../std/strings.vyrn"),
    ),
    ("std/hash.vyrn", include_str!("../../../std/hash.vyrn")),
    ("std/bytes.vyrn", include_str!("../../../std/bytes.vyrn")),
    ("std/crypto.vyrn", include_str!("../../../std/crypto.vyrn")),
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
    (
        "std/types/int64.vyrn",
        include_str!("../../../std/types/int64.vyrn"),
    ),
    (
        "std/types/uint64.vyrn",
        include_str!("../../../std/types/uint64.vyrn"),
    ),
    (
        "std/types/float32.vyrn",
        include_str!("../../../std/types/float32.vyrn"),
    ),
    (
        "std/types/float64.vyrn",
        include_str!("../../../std/types/float64.vyrn"),
    ),
    ("std/assert.vyrn", include_str!("../../../std/assert.vyrn")),
    ("std/io.vyrn", include_str!("../../../std/io.vyrn")),
    ("std/arrays.vyrn", include_str!("../../../std/arrays.vyrn")),
    ("std/files.vyrn", include_str!("../../../std/files.vyrn")),
];

#[cfg(test)]
mod tests {
    use super::*;
    use vyrn_frontend::prelude::{intrinsic_op, intrinsic_ops};

    /// A builtin row spells its route's reserved name in full, so [`routed_builtin`]
    /// returns a `&'static str`; a route naming a spelling the decl rename never
    /// produces calls an undefined function. One module's prefix claims each route.
    #[test]
    fn every_route_is_spelled_with_its_modules_prefix() {
        for b in vyrn_frontend::prelude::builtins() {
            for reserved in &b.gen_route {
                let owners = RT_MODULES
                    .iter()
                    .filter(|rt| reserved.starts_with(rt.prefix))
                    .count();
                assert_eq!(
                    owners, 1,
                    "`{}` routes to `{reserved}`, which {owners} modules' prefixes claim",
                    b.name
                );
            }
            assert_eq!(routed_builtin(b.name, false), None);
        }
        for o in intrinsic_ops() {
            for reserved in o.route(false).iter().chain(&o.gen_route) {
                let owners = (RT_MODULES.iter())
                    .filter(|rt| reserved.starts_with(rt.prefix))
                    .count();
                assert_eq!(owners, 1, "`{}` routes to `{reserved}`", o.name);
            }
        }
        for rt in RT_MODULES {
            assert!(rt.prefix.ends_with('$'), "`{}` must end in `$`", rt.prefix);
            // An intrinsic's desugared spelling is its own call, whose row routes.
            let builtins = rt.desugared.iter().filter(|b| intrinsic_op(b).is_none());
            for b in builtins {
                assert!(
                    routed_builtin(b, false).is_none(),
                    "`{b}` is a desugar, not a route"
                );
            }
        }
        assert!(routed_builtin("print", false).is_none());
    }

    /// [`F64_STR`] is called by two backends, so its module must be in the table with a
    /// matching prefix; a mismatch is a link error in any program that formats a float.
    #[test]
    fn the_float_formatter_is_std_nums() {
        let num = RT_MODULES
            .iter()
            .find(|rt| rt.spec == "std/numbers")
            .expect("std/numbers is linked");
        for f in [F64_STR, F32_STR] {
            assert!(f.starts_with(num.prefix), "`{f}` vs `{}`", num.prefix);
            assert!(routed_builtin(f, false).is_none());
        }
        // Both spellings that reach it, and neither is a route: the float case is
        // one case of a type-directed builtin.
        assert!(num.desugared.contains(&"@str") && num.desugared.contains(&"print"));
    }

    /// [`STRING_FAULT`] needs the same guard: three engines call it, and a prefix
    /// mismatch is a link error in every program that makes a `String` from bytes.
    #[test]
    fn the_string_check_is_std_texts() {
        let text = RT_MODULES
            .iter()
            .find(|rt| rt.spec == "std/text")
            .expect("std/text is linked");
        assert!(
            STRING_FAULT.starts_with(text.prefix),
            "`{STRING_FAULT}` vs `{}`",
            text.prefix
        );
        // Declared beside its check, and no route, because each engine builds it.
        assert!(routed_builtin("text$stringFromBytes", false).is_none());
    }

    pub(super) fn map(entries: &[(&str, &str)]) -> MapResolver {
        MapResolver(
            entries
                .iter()
                .chain(RT_FILES.iter())
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    pub(super) fn opts() -> LoadOptions {
        LoadOptions {
            std_root: Some("std".into()),
            ..Default::default()
        }
    }

    /// [`opts`] with shared expansions, as a compile loads.
    pub(super) fn shared_opts() -> LoadOptions {
        LoadOptions {
            expansions: vyrn_frontend::project::Expansions::shared(),
            ..opts()
        }
    }

    fn run_multi(root: &str, files: &[(&str, &str)]) -> Result<i64, String> {
        let files: Vec<(&str, &str)> = files
            .iter()
            .copied()
            .chain(RT_FILES.iter().copied())
            .collect();
        let files = &files[..];
        // The pipeline's load checks the linked program, and its toJson sites
        // run through the load that linked it.
        let program = vyrn_lower::load(
            root,
            "main.vyrn",
            &shared_opts(),
            &map(files),
            Some(&*engine()),
        )
        .map_err(|ds| ds.iter().map(|d| d.render()).collect::<Vec<_>>().join("\n"))?;
        run_compiled(&program)
    }

    /// The trees of an expansion are keyed by node, and two programs number their nodes alike.
    #[test]
    fn two_loads_with_one_options_value_share_no_expansions() {
        let opts = shared_opts();
        let root = "fn main() -> Int64 { return 0 }";
        let load = || load(root, "main.vyrn", &opts, &map(&[]), None).expect("the root loads");
        let (a, b) = (load(), load());
        assert!(a.expansions.is_shared() && b.expansions.is_shared());
        assert!(!std::sync::Arc::ptr_eq(&a.expansions, &b.expansions));
    }

    /// A test body is typed under its own module's shadow set: the root's own
    /// `raw` is its function there too, not the generation-only builtin, though
    /// the linked program's last function is another module's.
    #[test]
    fn a_test_body_calls_its_own_modules_raw() {
        let root = "fn raw(s: String) -> String { return \"raw:\" + s }
                    fn main() -> Int64 { print(raw(\"main\")) return 0 }
                    test \"own raw\" { assertEq(raw(\"t\"), \"raw:t\") }
import { print } from \"std/io\"\nimport { assertEq } from \"std/assert\"\n";
        let program = load(root, "main.vyrn", &opts(), &map(&[]), None).expect("the root loads");
        let last = program
            .functions
            .last()
            .expect("a linked program has functions");
        assert!(
            last.module.is_some(),
            "the last function must be another module's"
        );
        let diags = vyrn_frontend::checker::check_accum_recording(&program).0;
        let text: Vec<String> = diags.iter().map(|d| d.render()).collect();
        assert!(text.is_empty(), "{text:?}");
    }

    fn load_err(root: &str, files: &[(&str, &str)]) -> String {
        match load(root, "main.vyrn", &opts(), &map(files), Some(&*engine())) {
            Ok(_) => panic!("expected a load error"),
            Err(ds) => ds
                .iter()
                .map(|d| d.message.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    #[test]
    fn imports_functions_and_types_across_modules() {
        let lib = "export fn double(x: Int64) -> Int64 { return x * 2 } \
                   export type Age = Int64 where value >= 18 \
                   fn hidden() -> Int64 { return 0 }";
        let root = "import { double, Age } from \"./lib\" \
                    fn main() -> Int64 { let a: Age = 21 return double(a) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 42);
    }

    #[test]
    fn import_alias_resolves_to_the_original_decl() {
        // `getUser as fetchUser`: the alias is the local name and resolves to the
        // original in the flat namespace.
        let lib = "export fn getUser(id: Int64) -> Int64 { return id * 10 } \
                   export type Age = Int64 where value >= 0";
        let root = "import { getUser as fetchUser, Age as Years } from \"./lib\" \
                    fn main() -> Int64 { let y: Years = 3 return fetchUser(y) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 30);
    }

    #[test]
    fn import_alias_clashing_with_a_local_decl_is_an_error() {
        let lib = "export fn getUser(id: Int64) -> Int64 { return id }";
        let root = "import { getUser as fetchUser } from \"./lib\" \
                    fn fetchUser() -> Int64 { return 0 } \
                    fn main() -> Int64 { return 0 }";
        let e = load_err(root, &[("lib.vyrn", lib)]);
        assert!(e.contains("clashes with a top-level declaration"), "{e}");
    }

    #[test]
    fn import_alias_lets_a_stub_share_the_real_name() {
        // The co-naming (RPC stub) pattern: the importing module defines its own
        // `getUser`, importing the real one under an alias it forwards to.
        let lib = "export fn getUser(id: Int64) -> Int64 { return id * 100 }";
        let root = "import { getUser as getUserReal } from \"./lib\" \
                    fn getUser(id: Int64) -> Int64 { return getUserReal(id) + 1 } \
                    fn main() -> Int64 { return getUser(2) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 201);
    }

    #[test]
    fn an_aliased_union_matches_by_its_cases_own_names() {
        let lib = "export type Red = {} export type Green = {} export type Blue = {} export type Color = Red | Green | Blue";
        let root = "import { Color as Hue, Red, Green, Blue } from \"./lib\" \
                    fn pick(h: Hue) -> Int64 { return match h { Red => 1, Green => 2, Blue => 3 } } \
                    fn main() -> Int64 { let c: Hue = Green return pick(c) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 2);
    }

    #[test]
    fn validated_type_auto_validates_across_modules() {
        let lib = "export type Age = Int64 where value >= 18";
        let root = "import { Age } from \"./lib\" \
                    fn mk(n: Int64) -> Age { return n } \
                    fn main() -> Int64 { let a = mk(5) return 0 }";
        let e = run_multi(root, &[("lib.vyrn", lib)]).unwrap_err();
        assert!(e.contains("validation failed for `Age`"), "{e}");
    }

    #[test]
    fn importing_a_private_name_is_an_error() {
        let lib = "fn secret() -> Int64 { return 1 }";
        let root = "import { secret } from \"./lib\" \
                    fn main() -> Int64 { return secret() }";
        let e = load_err(root, &[("lib.vyrn", lib)]);
        assert!(e.contains("not exported"), "{e}");
    }

    #[test]
    fn importing_a_missing_name_is_an_error() {
        let root = "import { nope } from \"./lib\" \
                    fn main() -> Int64 { return 0 }";
        let e = load_err(root, &[("lib.vyrn", "export fn f() -> Int64 { return 1 }")]);
        assert!(e.contains("does not define `nope`"), "{e}");
    }

    #[test]
    fn using_a_foreign_name_without_importing_it_is_an_error() {
        // `helper` exists (exported, even) in lib, but main never imported it.
        let lib = "export fn helper() -> Int64 { return 1 } \
                   export fn wanted() -> Int64 { return 2 }";
        let root = "import { wanted } from \"./lib\" \
                    fn main() -> Int64 { return wanted() + helper() }";
        let e = load_err(root, &[("lib.vyrn", lib)]);
        assert!(e.contains("not imported here"), "{e}");
    }

    #[test]
    fn std_result_and_option_imports_are_validated_noops() {
        // Importing the ambient builtins by name from `std/result` / `std/option` loads
        // no file; the names still resolve to the builtins.
        let root = "import { Result, Ok, Err } from \"std/result\" \
                    import { Option, Some, None } from \"std/option\" \
                    fn find(x: Int64) -> Result<Int64, String> { \
                        if x > 0 { return Ok(x) } return Err(\"neg\") } \
                    fn opt(x: Bool) -> Option<Int64> { \
                        if x { return Some(7) } return None } \
                    fn main() -> Int64 { \
                        let r = match find(5) { Ok(v) => v, Err(e) => 0 } \
                        let o = match opt(true) { Some(n) => n, None => 0 } \
                        return r + o }";
        assert_eq!(run_multi(root, &[]).unwrap(), 12);
    }

    #[test]
    fn std_result_namespace_import_is_rejected() {
        // `import * as r from "std/result"` would give a builtin a second spelling (`r.Ok`).
        let root = "import * as r from \"std/result\" \
                    fn main() -> Int64 { return 0 }";
        let e = load_err(root, &[]);
        assert!(e.contains("cannot be imported as a namespace"), "{e}");
    }

    #[test]
    fn import_cycles_are_errors() {
        let a = "import { b } from \"./b\" export fn a() -> Int64 { return 1 }";
        let b = "import { a } from \"./a\" export fn b() -> Int64 { return 2 }";
        let root = "import { a } from \"./a\" fn main() -> Int64 { return a() }";
        let e = load_err(root, &[("a.vyrn", a), ("b.vyrn", b)]);
        assert!(e.contains("import cycle"), "{e}");
    }

    #[test]
    fn a_module_pair_collision_is_one_error_that_names_the_fix() {
        // Two modules sharing top-level names is one mistake: one error, at the user's
        // import, naming only what the user wrote.
        let a = "export fn f() -> Int64 { return 1 } \
                 export fn g() -> Int64 { return 1 }";
        let b = "export fn f() -> Int64 { return 2 } \
                 export fn g() -> Int64 { return 2 }";
        let root = "import { f } from \"./a\" \n\
                    import { f } from \"./b\" \n\
                    fn main() -> Int64 { return f() }";
        let ds = match load(
            root,
            "main.vyrn",
            &opts(),
            &map(&[("a.vyrn", a), ("b.vyrn", b)]),
            None,
        ) {
            Ok(_) => panic!("expected a load error"),
            Err(ds) => ds,
        };
        let all = ds
            .iter()
            .map(|d| format!("{:?} {} {}", d.file, d.line, d.message))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(ds.len(), 1, "{all}");
        let d = &ds[0];
        // The user's own file, at the import they wrote, never a line from the other module.
        assert_eq!(d.file, None, "{all}");
        assert_eq!(d.line, 2, "{all}");
        assert!(d.message.contains("`f` is declared by both"), "{all}");
        let note = d.note.as_deref().unwrap_or("");
        assert!(note.contains("import * as b from \"./b\""), "{note}");
        // No module imports both `g`s, so `g` is renamed apart and stays out of it.
        assert!(!note.contains("`g`"), "{note}");
        assert!(!all.contains("is not defined in"), "{all}");
        assert!(!all.contains("imported twice"), "{all}");
    }

    #[test]
    fn the_same_module_imported_twice_still_says_so() {
        // The suppression above is only for the same name from DIFFERENT modules
        // (which the pair collision covers). A genuine double binding still errors.
        let a = "export fn f() -> Int64 { return 1 } export fn g() -> Int64 { return 2 }";
        let root = "import { f } from \"./a\" \
                    import { f } from \"./a\" \
                    fn main() -> Int64 { return f() }";
        let e = load_err(root, &[("a.vyrn", a)]);
        assert!(e.contains("`f` is imported twice"), "{e}");
        let root = "import { f as x } from \"./a\" \
                    import { g as x } from \"./a\" \
                    fn main() -> Int64 { return x() }";
        let e = load_err(root, &[("a.vyrn", a)]);
        assert!(e.contains("`x` is imported twice"), "{e}");
    }

    #[test]
    fn a_name_two_modules_export_links_where_no_module_imports_both() {
        // Both modules export `g`, and no module imports both flat, so the later is
        // renamed apart and each module keeps its own.
        let a = "export fn f() -> Int64 { return g() } \
                 export fn g() -> Int64 { return 1 }";
        let b = "export fn h() -> Int64 { return g() } \
                 export fn g() -> Int64 { return 2 }";
        let root = "import { f } from \"./a\" \n\
                    import { h } from \"./b\" \n\
                    fn main() -> Int64 { return f() * 10 + h() }";
        assert_eq!(run_multi(root, &[("a.vyrn", a), ("b.vyrn", b)]), Ok(12));
    }

    #[test]
    fn a_function_named_like_a_surface_builtin_leaves_other_modules_the_builtin() {
        // `m` declares its own `at`, and the generator in `g` calls the builtin.
        let g = "export gen fn made(path: String) -> Code { \
                     return at(vyrn\"export fn one() -> Int64 { return 1 }\", path, 1, 1) }";
        let root = "import { first } from \"./m\" \n\
                    import { made } from \"./g\" \n\
                    import { one } from made(\"./m.vyrn\") \n\
                    fn main() -> Int64 { let xs: Array<Int64> = [4] \n return first(xs) + one() }";
        for export in ["", "export "] {
            let m = format!(
                "{export}fn at(xs: Array<Int64>, i: Int64) -> Int64 {{ return xs[i] }} \
                 export fn first(xs: Array<Int64>) -> Int64 {{ return at(xs, 0) }}"
            );
            assert_eq!(run_multi(root, &[("m.vyrn", &m), ("g.vyrn", g)]), Ok(5));
        }
    }

    /// `e` declares a variant `Match`, and `t` a type of that name.
    const COLL: &str =
        "export type Match = {} export type Miss = {} export type Coll = Match | Miss \
                        export fn coll() -> Coll { return Match }";
    const MATCH: &str = "export type Match = { export n: Int64 } \
                         export fn mk(n: Int64) -> Match { return Match { n: n } }";

    #[test]
    fn a_type_linked_apart_from_a_variant_reads_as_written() {
        let root = "import { mk } from \"./t\" \n\
                    import { Coll, coll } from \"./e\" \n\
                    fn main() -> Int64 { let x: Int64 = mk(1) \n return x }";
        let e = run_multi(root, &[("e.vyrn", COLL), ("t.vyrn", MATCH)]).unwrap_err();
        assert!(e.contains("initializer is Match"), "{e}");
        assert!(!e.contains("__from"), "{e}");
    }

    /// `a` and `b` each declare a variant `Dup`, over an integer and a string.
    const DUPS: [(&str, &str); 2] = [
        (
            "a.vyrn",
            "export type Dup = { export value: Int64 } export type Ay = {} export type A = Dup | Ay \
             export fn mka() -> A { return Dup(3) } \
             export fn size(a: A) -> Int64 { return match a { Dup(n) => n, Ay => 0 } }",
        ),
        (
            "b.vyrn",
            "export type Dup = { export value: String } export type Bee = {} export type B = Dup | Bee \
             export fn mkb() -> B { return Dup(\"four\") }",
        ),
    ];

    #[test]
    fn two_modules_may_declare_one_variant_name() {
        // Each module means its own `Dup`, and the root the one it imports.
        let root = "import { mka, size } from \"./a\" \n\
                    import { B, Dup, Bee, mkb } from \"./b\" \n\
                    fn len(b: B) -> Int64 { \
                        return match b { Dup(s) => s.byteLength, Bee => 0 } } \n\
                    fn main() -> Int64 { \
                        return size(mka()) * 25 + len(mkb()) * 5 + len(Dup(\"ab\")) }";
        assert_eq!(run_multi(root, &DUPS), Ok(97));
        // The root's own case is its `Dup` too.
        let root = "import { mka, size } from \"./a\" \n\
                    type Dup = { value: Bool } type No = {} type Mine = Dup | No \n\
                    fn main() -> Int64 { let d: Mine = Dup(true) \n\
                        let n = match d { Dup(b) => 5, No => 0 } \n\
                        return size(mka()) * 10 + n }";
        assert_eq!(run_multi(root, &DUPS), Ok(35));
    }

    #[test]
    fn a_namespace_says_whose_variant_a_shared_name_is() {
        let root = "import * as a from \"./a\" \n\
                    import * as b from \"./b\" \n\
                    fn main() -> Int64 { let y: b.B = b.Dup(\"w\") \n\
                        return a.size(a.Dup(4)) * 20 + toJson(y).byteLength }";
        // `{"Dup":{"value":"w"}}`: the wire holds the written name.
        assert_eq!(run_multi(root, &DUPS), Ok(101));
    }

    #[test]
    fn a_pattern_over_another_modules_case_of_its_name_is_refused() {
        let other = "import { mka } from \"./a\" \n\
                     import { B } from \"./b\" \n\
                     fn main() -> Int64 { return match mka() { Dup(n) => n, Ay => 0 } }";
        let e = run_multi(other, &DUPS).unwrap_err();
        assert!(
            e.contains("`Dup` is defined in `./a` but not imported"),
            "{e}"
        );
        assert!(!e.contains('$'), "{e}");
    }

    /// `a` and `b` each declare records `Dup`, `Nil` and `Tag`, and a union of
    /// the first two.
    const RECORDS: [(&str, &str); 2] = [
        (
            "a.vyrn",
            "export type Dup = { export n: Int64 } \
             export type Nil = {} \
             export type Tag = { export kind: \"a\", export n: Int64 } \
             export type Own = Dup | Nil \
             export fn mk() -> Own { return Dup { n: 9 } } \
             export fn size(o: Own) -> Int64 { return match o { Dup(n) => n, Nil => 0 } }",
        ),
        (
            "b.vyrn",
            "export type Dup = { export s: String } \
             export type Nil = {} \
             export type Tag = { export kind: \"b\", export s: String } \
             export type Other = Dup | Nil",
        ),
    ];

    #[test]
    fn a_union_of_records_two_modules_name_alike_matches_and_encodes_as_written() {
        // `Dup` links apart in one of the modules, and each `match` still names it.
        let root = "import { mk, size } from \"./a\" \n\
                    import { Dup, Nil } from \"./FROM\" \n\
                    import { Other } from \"./b\" \n\
                    type U = Dup | Nil \n\
                    fn len(u: U) -> Int64 { \
                        return match u { Dup(x) => toJson(x).byteLength, Nil => 0 } } \n\
                    fn wire(u: U) -> String { return toJson(u) } \n\
                    fn back(s: String) -> Int64 { \
                        return match fromJson<U>(s) { Valid(u) => len(u), Invalid(i) => 90 } } \n\
                    fn main() -> Int64 { \
                        let text = wire(Dup { FIELD }) \n\
                        if text.startsWith(\"{\\\"Dup\\\":{\") == false { return 91 } \n\
                        let doc = jsonSchema<U>() \n\
                        if doc.contains(\"$defs/Dup\\\"\") == false { return 92 } \n\
                        if doc.contains(\"__from\") { return 93 } \n\
                        return size(mk()) + back(text) + back(\"\\\"Nil\\\"\") }";
        for (from, field, want) in [("a", "n: 7", 10), ("b", "s: \"seven\"", 16)] {
            let root = root.replace("FROM", from).replace("FIELD", field);
            assert_eq!(run_multi(&root, &RECORDS), Ok(want), "{from}");
        }
        // The other module's `Dup` is no member, and the sentence says whose is.
        let root = "import { mk } from \"./a\" \n\
                    import { Dup, Nil } from \"./b\" \n\
                    fn main() -> Int64 { return match mk() { Dup(n) => 1, Nil => 0 } }";
        let e = run_multi(root, &RECORDS).unwrap_err();
        assert!(e.contains("import { Dup as .. } from \"./a\""), "{e}");
    }

    #[test]
    fn a_union_holds_two_records_of_one_name() {
        let head = "import * as a from \"./a\" \n import * as b from \"./b\" \n";
        // A field tells the two apart on the wire, and the namespace in a pattern,
        // nested or not.
        let root = format!(
            "{head} type U = a.Tag | b.Tag \n\
             fn size(u: U) -> Int64 {{ \
                 return match u {{ a.Tag(n) => n, b.Tag(s) => s.byteLength }} }} \n\
             fn deep(o: Option<U>) -> Int64 {{ return match o {{ \
                 Some(a.Tag(n)) => n, Some(b.Tag(s)) => s.byteLength * 10, None => 0 }} }} \n\
             fn back(s: String) -> Int64 {{ \
                 return match fromJson<U>(s) {{ Valid(u) => size(u), Invalid(i) => 90 }} }} \n\
             fn main() -> Int64 {{ let u: U = b.Tag {{ kind: \"b\", s: \"xy\" }} \n\
                 let doc = jsonSchema<U>() \n\
                 if doc.contains(\"$defs/Tag_2\") == false {{ return 91 }} \n\
                 return size(a.Tag {{ kind: \"a\", n: 4 }}) + back(toJson(u)) \
                     + deep(Some(b.Tag {{ kind: \"b\", s: \"xy\" }})) }}"
        );
        assert_eq!(run_multi(&root, &RECORDS), Ok(26));
        // With no such field both would be `{{\"Dup\":..}}`, so neither has a wire form.
        let root = format!(
            "{head} type U = a.Dup | b.Dup \n\
             fn wire(u: U) -> String {{ return toJson(u) }} \n\
             fn main() -> Int64 {{ return 0 }}"
        );
        let e = run_multi(&root, &RECORDS).unwrap_err();
        assert!(e.contains("cannot encode"), "{e}");
    }

    #[test]
    fn a_union_joins_the_cases_it_imports() {
        let lib = "export type Idle = {} \n export type Loading = { export n: Int64 }";
        // An array, a map and an `if` hold the union, so no payload is dropped.
        let root = "import { Idle, Loading } from \"./lib\" \n\
                    type St = Idle | Loading \n\
                    fn n(s: St) -> Int64 { return match s { Idle => 1, Loading(n) => n } } \n\
                    fn main() -> Int64 { let mut t = 0 \n\
                        for x in [Idle, Loading(4)] { t = t + n(x) } \n\
                        let m = [\"a\": Idle, \"b\": Loading(50)] \n\
                        let l = if t > 0 { Loading(200) } else { Idle } \n\
                        return t + n(m[\"b\"] ?? Idle) + n(l) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]), Ok(255));
    }

    /// A member's flattened name starts with its protocol's and ends that at its first `$`, so a
    /// protocol the link renames holds none, in a module with a reserved prefix (`crypto$`) too.
    #[test]
    fn one_type_implements_two_modules_protocols_of_one_name() {
        let std_and_own = r#"
import { Hasher as StdHasher, Hmac, hmac } from "std/crypto"
protocol Hasher {
    fn finish(self) -> Int64 where value >= 0
}
type Sum = { n: Int64 }
impl Hasher for Sum {
    fn finish(self) -> Int64 where value >= 0 { return if self.n > 0 { self.n } else { 0 } }
}
impl StdHasher for Sum {
    let BLOCK: Int64 = 4
    fn start() -> Sum { return Sum { n: 0 } }
    fn update(modify self, data: Array<UInt8>) {
        for b in data {
            self.n = self.n + Int64(b)
        }
    }
    fn finish(consume self) -> Array<UInt8> { return [UInt8(self.n & 255)] }
}
fn total<H: Hasher>(h: H) -> Int64 where value >= 0 {
    return h.finish()
}
fn main() -> Int64 {
    let mut m: Hmac<Sum> = hmac([1])
    m.update([2])
    return Int64(m.finish()[0]) + total(Sum { n: 7 })
}"#;
        assert_eq!(run_multi(std_and_own, &[]), Ok(83));

        let decl = "fn size(self) -> Int64";
        let a = format!(
            "export protocol Weighs {{ {decl} where value >= 0 }}\n\
             export fn sizeA<T: Weighs>(x: T) -> Int64 where value >= 0 {{ return x.size() }}"
        );
        let b = format!(
            "export protocol Weighs {{ {decl} }}\n\
             export fn sizeB<T: Weighs>(x: T) -> Int64 {{ return x.size() + 100 }}"
        );
        let c = "import { Weighs } from \"./a\"\nexport type Box = { export n: Int64 }\n\
                 impl Weighs for Box { fn size(self) -> Int64 where value >= 0 { return 1 } }";
        let d = "import { Weighs } from \"./b\"\nimport { Box } from \"./c\"\n\
                 impl Weighs for Box { fn size(self) -> Int64 { return 2 } }\n\
                 export fn boxed(b: Box) -> Int64 { return b.n }";
        let root = "import { Box } from \"./c\"\nimport { boxed } from \"./d\"\n\
                    import { sizeA } from \"./a\"\nimport { sizeB } from \"./b\"\n\
                    fn main() -> Int64 { let b = Box { n: 100 }\n\
                    return sizeA(b) + sizeB(b) + boxed(b) }";
        let files = [
            ("a.vyrn", a.as_str()),
            ("b.vyrn", b.as_str()),
            ("c.vyrn", c),
            ("d.vyrn", d),
        ];
        assert_eq!(run_multi(root, &files), Ok(203));
    }

    #[test]
    fn a_modules_own_type_hides_the_preludes_of_its_name() {
        // Each type the prelude declares or a builtin's signature names, in turn,
        // as the root's own and as an import's, and each generation type, which
        // has no declaration and which the generator behind `toJson` names.
        use vyrn_frontend::{ast::Type, loader::type_heads, prelude};
        let mut names = std::collections::BTreeSet::new();
        let mut add = |t: &Type| {
            type_heads(t, &mut |n| {
                names.insert(n.to_string());
            })
        };
        for t in prelude::type_decls() {
            add(&Type::Named(t.name.as_str().into()));
            add(&t.base);
        }
        for f in prelude::all() {
            f.params.iter().for_each(|p| add(&p.ty));
            add(&f.ret);
        }
        names.extend(["Code", "Name", "Token", "VyrnNode", "AnnotationInfo"].map(String::from));
        for n in names.iter().filter(|n| prelude::ambient_type(n).is_none()) {
            let own = format!(
                "type {n} = {{ q: Int64 }} \n\
                 fn main() -> Int64 {{ let v = {n} {{ q: 7 }} \n\
                     if toJson(v) != \"{{\\\"q\\\":7}}\" {{ return 1 }} \n return v.q }}"
            );
            assert_eq!(run_multi(&own, &[]), Ok(7), "{n}");
            let lib = format!("export type {n} = {{ export q: Int64 }}");
            let root = format!(
                "import {{ {n} }} from \"./lib\" \n import * as lib from \"./lib\" \n\
                 fn main() -> Int64 {{ let v: {n} = lib.{n} {{ q: 7 }} \n return v.q }}"
            );
            assert_eq!(run_multi(&root, &[("lib.vyrn", &lib)]), Ok(7), "{n}");
        }
        // The prelude's `Validation` keeps its own cases, which an arm still
        // reads while no union holds the module's `Valid`. JSON has the written name.
        let root = "type Valid = { n: Int64 } \n type Issue = { t: Int64 } \n\
                    type Value = Issue | Port \n type Port = { p: Int64 } \n\
                    fn read(s: String) -> Int64 { return match fromJson<Port>(s) { \n\
                        Valid(v) => v.p, Invalid(is) => is[0].message().byteLength } } \n\
                    fn main() -> Int64 { let w: Value = Issue { t: 1 } \n\
                        if toJson(w) != \"{\\\"Issue\\\":{\\\"t\\\":1}}\" { return 1 } \n\
                        if read(\"{}\") == 0 { return 2 } \n\
                        return Valid(30).n + read(\"{\\\"p\\\":4}\") }";
        assert_eq!(run_multi(root, &[]), Ok(34));
    }

    #[test]
    fn a_type_takes_no_prelude_protocols_name_from_a_bound() {
        // `use` imports neither `Num`, and its bounds and its impl mean the
        // prelude's protocols. So do the root's, which declares both names.
        let lib = "export type Num = { export v: Int64 }";
        let use_ = "export fn twice<T: Num>(a: T) -> T { return a + a } \n\
                    export type P = { export x: Int64 } \n\
                    impl Show for P { fn toString(self) -> String { return \"P\" } }";
        let root = "import { twice, P } from \"./use\" \n import { Num as N } from \"./lib\" \n\
                    type Num = { q: Int64 } \n type Show = { q: Int64 } \n type R = { a: Int64 } \n\
                    impl Show for R { fn toString(self) -> String { return \"RR\" } } \n\
                    fn thrice<T: Num>(a: T) -> T { return a + a + a } \n\
                    fn main() -> Int64 { \n\
                        let s = \"\\{P { x: 1 }}\\{R { a: Show { q: 1 }.q }}\" \n\
                        return twice(N { v: 10 }.v) + thrice(Num { q: 5 }.q) + s.byteLength }";
        let files = [("lib.vyrn", lib), ("use.vyrn", use_)];
        assert_eq!(run_multi(root, &files), Ok(38));
        // Here only a bound of `use` names a protocol, and the root none.
        let root = "import { twice } from \"./use\" \n type Num = { q: Int64 } \n\
                    fn main() -> Int64 { return twice(Num { q: 5 }.q) }";
        let use_ = "export fn twice<T: Num>(a: T) -> T { return a + a }";
        assert_eq!(run_multi(root, &[("use.vyrn", use_)]), Ok(10));
    }

    #[test]
    fn a_renamed_type_is_a_constants_kind_and_an_annotations_subject() {
        // Two modules' private `Point` and the compiler's `Token` and `Num` each
        // rename the root's type apart.
        let lib = "type Point = { z: Int64 } \n export fn z() -> Int64 { return Point { z: 0 }.z }";
        let gen = "export gen fn sum(t: TypeCode, iface: ModuleInterface) -> Code { \n\
                       let f = name(\"sum\" + t.info.name) \n\
                       return vyrn\"fn \\{f}(v: \\{name(t.info.name)}) -> Int64 { return v.x + v.y }\" }";
        for n in ["Point", "Token", "Num"] {
            let root = format!(
                "import {{ z }} from \"./lib\" \n import {{ sum }} from \"./gen\" \n\
                 @sum \n type {n} = {{ x: Int64, y: Int64 }} \n\
                 fn main() -> Int64 {{ return sum{n}({n} {{ x: 3, y: 4 }}) + z() }}"
            );
            let files = [("lib.vyrn", lib), ("gen.vyrn", gen)];
            assert_eq!(run_multi(&root, &files), Ok(7), "{n}");
            let root = format!(
                "import {{ z }} from \"./lib\" \n type {n} = UInt32 where value >= 1 \n\
                 type Ring<T, N: {n}> = {{ items: BoundedArray<T, N>, head: Int64 }} \n\
                 fn size<N: {n}>(r: Ring<Int64, N>) -> Int64 {{ return N + z() }} \n\
                 fn main() -> Int64 {{ let r: Ring<Int64, 4> = Ring {{ items: [], head: 0 }} \n\
                     return size(r) }}"
            );
            assert_eq!(run_multi(&root, &[("lib.vyrn", lib)]), Ok(4), "{n}");
        }
    }

    #[test]
    fn a_sentence_names_a_renamed_type_as_written() {
        let refused = |root: &str| run_multi(root, &[]).unwrap_err();
        let e = refused(
            "type Name = String where value.byteLength >= 3 \n\
             fn main() -> Int64 { let n: Name = \"ab\" \n return n.byteLength }",
        );
        assert!(e.contains("does not satisfy `Name` ("), "{e}");
        // The trap of a value no constant decides.
        let e = refused(
            "type Name = String where value.byteLength >= 3 \n\
             fn of(s: consume String) -> Name { return s } \n\
             fn main() -> Int64 { return of(\"ab\").byteLength }",
        );
        assert!(e.contains("validation failed for `Name`"), "{e}");
    }

    #[test]
    fn a_protocol_and_an_impl_name_a_type_by_its_alias_or_namespace() {
        // The root declares its own `Meter` and `Take`, so a name the rename missed
        // means the wrong declaration or none.
        let lib = "export type Meter = { export n: Int64 } \n\
                   export protocol Take { fn take(self) -> Int64 } \n\
                   impl Take for Meter { fn take(self) -> Int64 { return self.n } }";
        let root = "import { Meter as M, Take as Grab } from \"./lib\" \n\
                    import * as lib from \"./lib\" \n\
                    type Meter = { s: String } \n\
                    type Take = { s: String } \n\
                    protocol Q: Grab { type Other = M \n fn q(self, o: Other) -> Int64 \n\
                        fn r<T: Grab>(self, m: lib.Meter, t: T) -> Int64 } \n\
                    impl Q for M { fn q(self, o: M) -> Int64 { return self.n + o.n } \n\
                        fn r<T: Grab>(self, m: lib.Meter, t: T) -> Int64 { return m.n * t.take() } } \n\
                    protocol Size { fn size(self) -> Int64 } \n\
                    impl Size for lib.Meter { fn size(self) -> Int64 { return self.n * 100 } } \n\
                    type V = { x: Int64 } \n\
                    impl Mul for V { type Other = lib.Meter \n\
                        fn mul(self, m: lib.Meter) -> V { return V { x: self.x * m.n } } } \n\
                    fn main() -> Int64 { let m = M { n: 2 } \n\
                        return m.q(m) + m.r(m, m) + m.size() + (V { x: 3 } * m).x }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]), Ok(214));
    }

    #[test]
    fn a_namespace_call_is_not_a_bare_use_of_an_aliased_original() {
        // An aliased import hides the original name. `bt.routes()` is not a use of it: it
        // is a namespace call, which method sugar parses as `routes(bt)`. Counting it as a
        // bare reference would advise `bt.pageRoutes()`, which names nothing.
        let a = "export fn route() -> Int64 { return 1 } \
                 export fn routes() -> Int64 { return 2 }";
        let b = "export fn routes() -> Int64 { return 3 }";
        let root = "import { route, routes as pageRoutes } from \"./a\" \
                    import * as bt from \"./b\" \
                    fn main() -> Int64 { return route() + pageRoutes() + bt.routes() }";
        assert_eq!(run_multi(root, &[("a.vyrn", a), ("b.vyrn", b)]), Ok(6));
    }

    #[test]
    fn a_real_bare_use_of_an_aliased_original_is_still_reported() {
        // The other direction: a namespace call does not satisfy the check, so a bare
        // `routes()` is still an error.
        let a = "export fn routes() -> Int64 { return 2 }";
        let b = "export fn routes() -> Int64 { return 3 }";
        let root = "import { routes as pageRoutes } from \"./a\" \
                    import * as bt from \"./b\" \
                    fn main() -> Int64 { return routes() + bt.routes() }";
        let e = load_err(root, &[("a.vyrn", a), ("b.vyrn", b)]);
        assert!(
            e.contains("`routes` is not in scope: it was imported as `pageRoutes`"),
            "{e}"
        );
        // One cause, one error: the collision diagnostics next door do not pile on.
        assert!(!e.contains("is declared by both"), "{e}");
    }

    #[test]
    fn a_namespace_import_resolves_the_collision() {
        // The fix the diagnostic names has to actually work.
        let a = "export fn f() -> Int64 { return 1 }";
        let b = "export fn f() -> Int64 { return 2 }";
        let root = "import { f } from \"./a\" \
                    import * as b from \"./b\" \
                    fn main() -> Int64 { return f() + b.f() }";
        assert_eq!(run_multi(root, &[("a.vyrn", a), ("b.vyrn", b)]).unwrap(), 3);
    }

    #[test]
    fn a_case_is_imported_by_name() {
        let lib = "export type Circle = { export value: Int64 } export type Dot = {} export type Shape = Circle | Dot \
                   export fn area(s: Shape) -> Int64 { \
                       return match s { Circle(r) => 3 * r * r, Dot => 0 } }";
        let root = "import { Circle, area } from \"./lib\" \
                    fn main() -> Int64 { return area(Circle(2)) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 12);
    }

    #[test]
    fn importing_a_protocol_brings_its_methods() {
        let lib = "export protocol Loud { fn shout(self) -> Int64 } \
                   impl Loud for Int64 { fn shout(self) -> Int64 { return self * 10 } }";
        let root = "import { Loud } from \"./lib\" \
                    fn main() -> Int64 { return 4.shout() }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 40);
    }

    #[test]
    fn std_prefix_resolves_against_the_std_root() {
        let m = "export fn twice(x: Int64) -> Int64 { return x + x }";
        let root = "import { twice } from \"std/math\" \
                    fn main() -> Int64 { return twice(21) }";
        assert_eq!(run_multi(root, &[("std/math.vyrn", m)]).unwrap(), 42);
    }

    #[test]
    fn transitive_imports_load_once() {
        // Both a and b import shared; the diamond loads it once (no collision
        // with itself).
        let shared = "export fn one() -> Int64 { return 1 }";
        let a = "import { one } from \"./shared\" export fn a() -> Int64 { return one() + 10 }";
        let b = "import { one } from \"./shared\" export fn b() -> Int64 { return one() + 20 }";
        let root = "import { a } from \"./a\" \
                    import { b } from \"./b\" \
                    fn main() -> Int64 { return a() + b() }";
        assert_eq!(
            run_multi(
                root,
                &[("shared.vyrn", shared), ("a.vyrn", a), ("b.vyrn", b)]
            )
            .unwrap(),
            32
        );
    }

    #[test]
    fn non_root_module_state_is_legal_via_accessors() {
        // Any module may have a top-level `let`; other modules reach it through exported
        // accessors.
        let lib = "let mut count = 7 export fn f() -> Int64 { return count }";
        let root = "import { f } from \"./lib\" fn main() -> Int64 { return f() }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 7);
    }

    #[test]
    fn diamond_imports_share_one_state_instance() {
        // `left` and `right` both import `store`; it loads once, so both mutate one
        // `count` and the root sees 2.
        let store = "let mut count: Int64 = 0 \
                     export fn tally() -> Int64 { return count } \
                     export fn bump() { count = count + 1 }";
        let left = "import { bump } from \"./store\" export fn l() { bump() }";
        let right = "import { bump } from \"./store\" export fn r() { bump() }";
        let root = "import { tally } from \"./store\" \
                    import { l } from \"./left\" import { r } from \"./right\" \
                    fn main() -> Int64 { l() r() return tally() }";
        assert_eq!(
            run_multi(
                root,
                &[
                    ("store.vyrn", store),
                    ("left.vyrn", left),
                    ("right.vyrn", right)
                ]
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn initializer_may_read_imported_module_state() {
        // An initializer may call an imported accessor: imported modules initialize
        // first (post-order).
        let store = "let seed: Int64 = 41 export fn seedVal() -> Int64 { return seed }";
        let root = "import { seedVal } from \"./store\" \
                    let snapshot: Int64 = seedVal() + 1 \
                    fn main() -> Int64 { return snapshot }";
        assert_eq!(run_multi(root, &[("store.vyrn", store)]).unwrap(), 42);
    }

    #[test]
    fn two_modules_with_a_private_same_named_helper_link_cleanly() {
        // A non-exported decl is invisible outside its module and the linker renames it,
        // so two modules may each have a private `helper`.
        let a = "fn helper() -> Int64 { return 1 } \
                 export fn aVal() -> Int64 { return helper() }";
        let b = "fn helper() -> Int64 { return 2 } \
                 export fn bVal() -> Int64 { return helper() }";
        let root = "import { aVal } from \"./a\" \
                    import { bVal } from \"./b\" \
                    fn main() -> Int64 { return aVal() + bVal() }";
        assert_eq!(run_multi(root, &[("a.vyrn", a), ("b.vyrn", b)]).unwrap(), 3);
    }

    #[test]
    fn a_program_that_imports_a_program_keeps_its_entry_point() {
        // Importing a program (the website imports `examples/herofield.vyrn`) links a
        // second `main`. The root's entry keeps its spelling; the imported, unreachable
        // one is renamed. Renaming both leaves the program with no `main`.
        let lib = "export fn libValue() -> Int64 { return 5 } \
                   fn main() -> Int64 { return 99 }";
        let root = "import { libValue } from \"./lib\" \
                    fn main() -> Int64 { return libValue() }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 5);
    }

    #[test]
    fn local_may_shadow_a_private_std_internal_name() {
        // A foreign module's private name does not take the consumer's namespace: the
        // local `pad2` and `std/time`'s private `pad2` each resolve to their own.
        let lib = "fn pad2(n: Int64) -> Int64 { return n } \
                   export fn tick() -> Int64 { return pad2(7) }";
        let root = "import { tick } from \"./lib\" \
                    fn pad2(n: Int64) -> Int64 { return n + 100 } \
                    fn main() -> Int64 { return tick() + pad2(0) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 7 + 100);
    }

    #[test]
    fn module_state_assignment_survives_a_never_imported_foreign_namesake() {
        // `arrays::filter` is linked but not imported here, which forces the name-privacy
        // rename of this module's same-named state. The rename must reach assignment
        // targets as well as reads.
        let arrays = "export fn filter() -> Int64 { return 99 } \
                      export fn includes() -> Int64 { return 1 }";
        let ui = "import { includes } from \"./arrays\" \
                  export fn tag() -> Int64 { return includes() }";
        let root = "import { tag } from \"./ui\" \
                    let mut filter: Int64 = 0 \
                    let mut includes: Array<Int64> = [0] \
                    fn main() -> Int64 { \
                        filter = 7 \
                        includes[0] = 2 \
                        return filter + includes[0] + tag() \
                    }";
        assert_eq!(
            run_multi(root, &[("arrays.vyrn", arrays), ("ui.vyrn", ui)]).unwrap(),
            7 + 2 + 1
        );
    }

    #[test]
    fn global_name_collides_with_a_function() {
        // A global may not share a name with any other top-level declaration.
        let lib = "export fn tally() -> Int64 { return 1 }";
        let root = "import { tally } from \"./lib\" \
                    let tally = 0 \
                    fn main() -> Int64 { return tally }";
        let e = load_err(root, &[("lib.vyrn", lib)]);
        assert!(e.contains("`tally` is declared by both"), "{e}");
    }

    // A local, param, loop, lambda or match binding named like another linked module's
    // export shadows it: the visibility scan binds locals before imports.

    #[test]
    fn local_let_shadows_a_foreign_export_of_the_same_name() {
        // Module `ui` has a local `t`; module `strings` exports `t`; both are linked.
        let strings = "export fn t() -> Int64 { return 99 } \
                       export fn label() -> Int64 { return 1 }";
        let ui = "import { label } from \"./strings\" \
                  export fn render() -> Int64 { let t = 5 return t + label() }";
        let root = "import { render } from \"./ui\" \
                    import { t } from \"./strings\" \
                    fn main() -> Int64 { return render() + t() }";
        assert_eq!(
            run_multi(root, &[("strings.vyrn", strings), ("ui.vyrn", ui)]).unwrap(),
            5 + 1 + 99
        );
    }

    #[test]
    fn param_shadows_a_foreign_global_of_the_same_name() {
        // The shelf `loc` shape: a generated/library fn's PARAM `loc` shadows the
        // root's module-state global `loc`.
        let lib = "export fn greet(loc: Int64) -> Int64 { return loc + 1 }";
        let root = "import { greet } from \"./lib\" \
                    let mut loc = 10 \
                    fn main() -> Int64 { return greet(loc) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 11);
    }

    #[test]
    fn for_loop_var_shadows_a_foreign_export() {
        // The `std/web/pages` loop-var `t` shape.
        let strings = "export fn t() -> Int64 { return 7 }";
        let lib = "export fn total(xs: Array<Int64>) -> Int64 { \
                       let mut sum = 0 for t in xs { sum = sum + t } return sum }";
        let root = "import { total } from \"./lib\" \
                    import { t } from \"./strings\" \
                    fn main() -> Int64 { let xs: Array<Int64> = [1, 2, 3] return total(xs) + t() }";
        assert_eq!(
            run_multi(root, &[("strings.vyrn", strings), ("lib.vyrn", lib)]).unwrap(),
            6 + 7
        );
    }

    #[test]
    fn match_bind_shadows_a_foreign_export() {
        let lib = "export fn why() -> Int64 { return 100 }";
        let root = "import { why } from \"./lib\" \
                    fn pick(x: Result<Int64, Int64>) -> Int64 { \
                        return match x { Ok(why) => why, Err(e) => e } } \
                    fn main() -> Int64 { return pick(Ok(3)) + why() }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 3 + 100);
    }

    #[test]
    fn a_local_shadow_does_not_hide_a_later_genuine_reference() {
        // `t` is local only inside the `for`; a use outside it is a foreign reference
        // that `lib` never imported, so it errors.
        let strings = "export fn t() -> Int64 { return 7 }";
        let lib = "export fn f(xs: Array<Int64>) -> Int64 { \
                       let mut s = 0 for t in xs { s = s + t } return s + t() }";
        let root = "import { f } from \"./lib\" \
                    import { t } from \"./strings\" \
                    fn main() -> Int64 { let xs: Array<Int64> = [1] return f(xs) + t() }";
        let e = load_err(root, &[("strings.vyrn", strings), ("lib.vyrn", lib)]);
        assert!(e.contains("not imported here"), "{e}");
    }

    #[test]
    fn namespaced_module_local_shadows_another_modules_export() {
        // A namespaced module `ui` has a local `t`
        // while `strings` (also linked) exports `t`.
        let strings = "export fn t() -> Int64 { return 40 }";
        let ui = "export fn render() -> Int64 { let t = 2 return t }";
        let root = "import * as ui from \"./ui\" \
                    import { t } from \"./strings\" \
                    fn main() -> Int64 { return ui.render() + t() }";
        assert_eq!(
            run_multi(root, &[("strings.vyrn", strings), ("ui.vyrn", ui)]).unwrap(),
            2 + 40
        );
    }

    #[test]
    fn co_named_stub_with_a_local_shadowing_another_export() {
        // Co-naming AND local shadowing at once: the
        // root stubs `getUser` (co-naming) and also has a local `t` shadowing
        // `strings`'s exported `t`.
        let lib = "export fn getUser(id: Int64) -> Int64 { return id * 100 }";
        let strings = "export fn t() -> Int64 { return 5 }";
        let root = "import { getUser as getUserReal } from \"./lib\" \
                    import { t } from \"./strings\" \
                    fn getUser(id: Int64) -> Int64 { let t = 1 return getUserReal(id) + t } \
                    fn main() -> Int64 { return getUser(2) + t() }";
        assert_eq!(
            run_multi(root, &[("lib.vyrn", lib), ("strings.vyrn", strings)]).unwrap(),
            201 + 5
        );
    }

    #[test]
    fn generated_module_param_shadows_a_foreign_export() {
        // The `.vyx` `cls` shape: a generator-synthesized module has a fn whose
        // PARAM `cls` shadows `std/html`'s exported `cls`, both linked together.
        let html = "export fn cls(s: String) -> String { return s.copy() }";
        let gen = "export gen fn widgets(dir: String) -> Code { \
                       return vyrn\"export fn item(cls: String) -> String { return cls.copy() }\" }";
        let root = "import { cls } from \"./html\" \
                    import { widgets } from \"./gen\" \
                    import { item } from widgets(\"./w\") \
                    fn main() -> Int64 { let a = cls(\"x\") let b = item(\"y\") return 0 }";
        // Links html (exports `cls`) + the synthesized module (param `cls`) with
        // no false \"cls not imported\" error.
        assert_eq!(
            run_multi(root, &[("html.vyrn", html), ("gen.vyrn", gen)]).unwrap(),
            0
        );
    }

    #[test]
    fn a_local_shadow_survives_a_name_privacy_rename() {
        // After a name-privacy rename, a module's own reads and writes of a
        // same-named local keep the local, in statements and lambda bodies alike.
        let lib = "let mut flag = 9 \
                   export fn flip() -> Int64 { let flag = 1 return flag } \
                   export fn lam() -> Int64 { let g: fn(Int64) -> Int64 = flag -> flag + 1 return g(10) } \
                   export fn peek() -> Int64 { return flag }";
        let root = "import { flip, lam, peek } from \"./lib\" \
                    let mut flag = 7 \
                    fn main() -> Int64 { let f = flip() return f + lam() + peek() + flag }";
        // flip reads its LOCAL (1), lam's parameter is untouched by the global's
        // rename (11), peek reads lib's own state and main reads root's (9 + 7).
        assert_eq!(
            run_multi(root, &[("lib.vyrn", lib)]).unwrap(),
            1 + 11 + 9 + 7
        );
    }

    #[test]
    fn a_shadowed_use_of_an_aliased_original_is_not_reported() {
        // The hidden-original check is scoped: a local named like an aliased
        // import's original is not a reference to it.
        let ui = "export fn render() -> Int64 { return 1 }";
        let root = "import { render as draw } from \"./ui\" \
                    fn helper() -> Int64 { let render = 2 return render } \
                    fn main() -> Int64 { return helper() }";
        assert_eq!(run_multi(root, &[("ui.vyrn", ui)]).unwrap(), 2);
    }

    #[test]
    fn an_unimported_shared_method_name_lists_every_candidate_module() {
        // The refusal keeps its shape when the receiver's module is not imported but
        // reached through a third module: every candidate module is named.
        let a = "export protocol P { fn area(self) -> Int64 }";
        let b = "export protocol Q { fn area(self) -> Int64 }";
        let c = "import { P } from \"./a\" \
                 import { Q } from \"./b\" \
                 export type C = { v: Int64 } \
                 impl P for C { fn area(self) -> Int64 { return self.v } }";
        let root = "import { C } from \"./c\" \
                    fn main() -> Int64 { let x = C { v: 1 } return x.area() }";
        let e = load_err(root, &[("a.vyrn", a), ("b.vyrn", b), ("c.vyrn", c)]);
        assert!(e.contains("`area` is a member of the protocol `P`"), "{e}");
        assert!(
            e.contains("add `import { P } from \"./a\"`, or `Q` from `./b`"),
            "{e}"
        );
    }

    #[test]
    fn generated_importer_survives_an_at_in_the_path() {
        // The banner splits at the separator, not at " at ": relative imports, audience
        // and panic sites derive from the importer path.
        assert_eq!(
            generated_importer("generated by mk(\"./w\")\u{1f}N:/work/at acme/app/main.vyrn"),
            Some("N:/work/at acme/app/main.vyrn")
        );
        // A nested banner unwraps to the real on-disk file.
        assert_eq!(
            generated_importer(
                "generated by components(\"./w\")\u{1f}generated by i18n(\"./s\")\u{1f}proj/site.vyrn"
            ),
            Some("proj/site.vyrn")
        );
        // Banners without the separator parse the legacy way, blind spot included.
        assert_eq!(
            generated_importer("generated by mk(\"./w\") at N:/work at acme/main.vyrn"),
            Some("acme/main.vyrn")
        );
        assert_eq!(generated_importer("main.vyrn"), None);
    }

    #[test]
    fn namespace_record_construction() {
        let api = "export type Req = { export id: Int64 } \
                   export fn take(r: Req) -> Int64 { return r.id }";
        let root = "import * as api from \"./api\" \
                    fn main() -> Int64 { return api.take(api.Req { id: 41 }) + 1 }";
        assert_eq!(run_multi(root, &[("api.vyrn", api)]).unwrap(), 42);
    }

    #[test]
    fn a_namespace_names_a_case() {
        let lib = "export type Circle = { export value: Int64 } export type Dot = {} export type Shape = Circle | Dot \
                   export fn area(s: Shape) -> Int64 { return match s { Circle(r) => r * r, Dot => 0 } }";
        let root = "import * as g from \"./lib\" \
                    fn main() -> Int64 { return g.area(g.Circle(6)) }";
        assert_eq!(run_multi(root, &[("lib.vyrn", lib)]).unwrap(), 36);
    }

    #[test]
    fn namespace_composes_with_selective_import() {
        // A module may both selectively import and namespace the same module;
        // they resolve to the same decls.
        let api = "export fn getUser(id: Int64) -> Int64 { return id * 10 }";
        let root = "import { getUser } from \"./api\" \
                    import * as api from \"./api\" \
                    fn main() -> Int64 { return getUser(2) + api.getUser(3) }";
        assert_eq!(run_multi(root, &[("api.vyrn", api)]).unwrap(), 50);
    }

    #[test]
    fn local_binding_shadows_a_namespace() {
        // A local `api` shadows the namespace; `api.field` is then field access on
        // the local record, not a qualified reference.
        let api =
            "export type T = { export field: Int64 } export fn mk() -> T { return T { field: 9 } }";
        let root = "import * as api from \"./api\" \
                    fn main() -> Int64 { \
                        let rec = api.mk() \
                        let api = rec \
                        return api.field }";
        assert_eq!(run_multi(root, &[("api.vyrn", api)]).unwrap(), 9);
    }

    #[test]
    fn namespace_used_as_a_value_is_an_error() {
        let api = "export fn f() -> Int64 { return 1 }";
        let root = "import * as api from \"./api\" \
                    fn main() -> Int64 { let x = api return 0 }";
        let e = load_err(root, &[("api.vyrn", api)]);
        assert!(e.contains("namespace `api` is not a value"), "{e}");
    }

    #[test]
    fn namespace_member_must_be_exported() {
        let api = "fn secret() -> Int64 { return 1 } export fn ok() -> Int64 { return 2 }";
        let root = "import * as api from \"./api\" \
                    fn main() -> Int64 { return api.secret() }";
        let e = load_err(root, &[("api.vyrn", api)]);
        assert!(e.contains("no exported member `secret`"), "{e}");
    }

    #[test]
    fn namespaces_are_one_level_deep() {
        // `./a` namespaces `./b`; a root namespace of `./a` cannot reach `b.thing`.
        let b = "export fn thing() -> Int64 { return 7 }";
        let a = "import * as b from \"./b\" export fn viaA() -> Int64 { return b.thing() }";
        let root = "import * as a from \"./a\" \
                    fn main() -> Int64 { return a.b.thing() }";
        let e = load_err(root, &[("a.vyrn", a), ("b.vyrn", b)]);
        assert!(e.contains("no exported member `b`"), "{e}");
    }

    #[test]
    fn namespace_name_colliding_with_a_decl_is_an_error() {
        let api = "export fn f() -> Int64 { return 1 }";
        let root = "import * as api from \"./api\" \
                    fn api() -> Int64 { return 0 } \
                    fn main() -> Int64 { return 0 }";
        let e = load_err(root, &[("api.vyrn", api)]);
        assert!(e.contains("collides with a top-level declaration"), "{e}");
    }

    #[test]
    fn duplicate_namespace_name_is_an_error() {
        let a = "export fn f() -> Int64 { return 1 }";
        let b = "export fn g() -> Int64 { return 2 }";
        let root = "import * as x from \"./a\" \
                    import * as x from \"./b\" \
                    fn main() -> Int64 { return 0 }";
        let e = load_err(root, &[("a.vyrn", a), ("b.vyrn", b)]);
        assert!(e.contains("bound twice"), "{e}");
    }

    #[test]
    fn bare_expression_statement_diagnoses_at_its_own_line() {
        // A side-effect statement's un-imported foreign call reports at its own line.
        let lib = "export fn other() -> Int64 { return 1 }";
        let root = "import { helper } from \"./lib\"\n\
                    fn main() -> Int64 {\n\
                        helper()\n\
                        other()\n\
                        return 0\n\
                    }";
        let ds = load(root, "main.vyrn", &opts(), &map(&[("lib.vyrn", lib)]), None)
            .expect_err("expected a load error");
        let hit = ds
            .iter()
            .find(|d| d.message.contains("`other`") && d.message.contains("not imported"));
        let d = hit.expect("the un-imported reference must be diagnosed");
        assert_eq!(d.line, 4, "diagnostic must sit on the call site: {d:?}");
    }

    #[test]
    fn shared_private_externs_keep_their_host_abi_spelling() {
        // Two stub modules restating the same private `extern fn` are one
        // host-ABI contract, not a collision: neither may be renamed (the
        // backends emit the import under the SOURCE spelling and the JS host
        // supplies it by that name), the merged program keeps a single copy,
        // and each stub calls its own without an import.
        let rpc_a = "extern fn vyrnRpcCall(x: Int64) -> Int64 \
                     export fn pingA(x: Int64) -> Int64 { return vyrnRpcCall(x) }";
        let rpc_b = "extern fn vyrnRpcCall(x: Int64) -> Int64 \
                     export fn pingB(x: Int64) -> Int64 { return vyrnRpcCall(x) }";
        let root = "import { pingA } from \"./rpc_a\" \
                    import { pingB } from \"./rpc_b\" \
                    fn main() -> Int64 { return 0 }";
        let program = load(
            root,
            "main.vyrn",
            &opts(),
            &map(&[("rpc_a.vyrn", rpc_a), ("rpc_b.vyrn", rpc_b)]),
            None,
        )
        .unwrap();
        let externs: Vec<&str> = program
            .functions
            .iter()
            .filter(|f| f.is_extern)
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(externs, vec!["vyrnRpcCall"], "one copy, source spelling");
    }

    #[test]
    fn aliased_import_does_not_reject_a_protocol_method_call() {
        // `widget.render()` arrives as `render(widget)`, the shape of a direct use of an
        // aliased import's original. When `render` is a protocol method the call
        // dispatches to impls first and never reaches the import, so the hidden-original
        // check must not fire.
        let ui = "export fn render(w: Int64) -> Int64 { return w }";
        let gfx = "export protocol P { fn render(self) -> Int64 } \
                   export type G = { v: Int64 } \
                   impl P for G { fn render(self) -> Int64 { return self.v } }";
        let root = "import { render as draw } from \"./ui\" \
                    import { G } from \"./gfx\" \
                    fn main() -> Int64 { let g: G = G { v: 3 } return g.render() }";
        let loaded = load(
            root,
            "main.vyrn",
            &opts(),
            &map(&[("ui.vyrn", ui), ("gfx.vyrn", gfx)]),
            None,
        );
        assert!(
            loaded.is_ok(),
            "a method-sugar call must not read as a direct use: {:?}",
            loaded
                .err()
                .map(|ds| ds.iter().map(|d| d.message.clone()).collect::<Vec<_>>())
        );
    }

    #[test]
    fn hand_import_of_a_non_enum_decl_keeps_own_variant_spellings() {
        // Variant renames of an injected module follow only an import of the enum itself;
        // importing only `emit` leaves the consumer's own `JStr` alone.
        let root = "import { emit } from \"std/json\" \
                    type JStr = { value: Int64 } type JEnd = {} type T = JStr | JEnd \
                    fn main() -> Int64 { \
                        let t: T = JStr(41) \
                        return match t { JStr(n) => n, JEnd => 0 } \
                    }";
        assert_eq!(run_multi(root, RT_FILES).unwrap(), 41);
    }

    #[test]
    fn importing_the_injected_enum_still_folds_its_variants() {
        // The other half of the gate: an importer of the enum itself follows
        // the variant renames, so its own same-spelled variant is NOT created
        // and the folded constructor runs std/json's code.
        let root = "import { Json, emit, JStr } from \"std/json\" \
                    fn main() -> Int64 { \
                        let j: Json = JStr(\"hi\") \
                        return if emit(j).byteLength == 4 { 1 } else { 0 } \
                    }";
        assert_eq!(run_multi(root, RT_FILES).unwrap(), 1);
    }
}

#[cfg(test)]
mod remote_tests {
    use super::tests::{map, opts, shared_opts};
    use super::*;

    fn load_err_at(root: &str, files: &[(&str, &str)]) -> String {
        match load(root, "main.vyrn", &opts(), &map(files), Some(&*engine())) {
            Ok(_) => panic!("expected a load error"),
            Err(ds) => ds
                .iter()
                .map(|d| d.message.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    #[test]
    fn remote_specifiers_are_their_own_keys() {
        // A MapResolver keyed by the remote key stands in for the network, as the CLI's
        // cache does.
        let lib = "export fn pad(n: Int64) -> Int64 { return n + 1 }";
        let root = "import { pad } from \"github:acme/strings@v1/src/pad\" \
                    fn main() -> Int64 { return pad(41) }";
        let program = load(
            root,
            "main.vyrn",
            &shared_opts(),
            &map(&[("github:acme/strings@v1/src/pad.vyrn", lib)]),
            None,
        )
        .unwrap();
        assert_eq!(run_compiled(&program).unwrap(), 42);
    }

    #[test]
    fn relative_imports_inside_a_remote_stay_in_its_base() {
        let a = "import { b } from \"./b\" export fn a() -> Int64 { return b() }";
        let b = "export fn b() -> Int64 { return 7 }";
        let root = "import { a } from \"github:acme/x@abc/src/a\" \
                    fn main() -> Int64 { return a() }";
        let program = load(
            root,
            "main.vyrn",
            &shared_opts(),
            &map(&[
                ("github:acme/x@abc/src/a.vyrn", a),
                ("github:acme/x@abc/src/b.vyrn", b),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(run_compiled(&program).unwrap(), 7);
    }

    #[test]
    fn remote_relative_escapes_are_rejected() {
        let a = "import { x } from \"../../../etc/passwd\" \
                 export fn a() -> Int64 { return 0 }";
        let root = "import { a } from \"github:acme/x@abc/src/a\" \
                    fn main() -> Int64 { return a() }";
        let e = load_err_at(root, &[("github:acme/x@abc/src/a.vyrn", a)]);
        assert!(e.contains("escapes its remote module's base"), "{e}");
    }

    #[test]
    fn a_remote_specifier_that_climbs_out_of_its_base_is_rejected() {
        let root = "import { a } from \"github:acme/x@abc/../../../etc/a\" \
                    fn main() -> Int64 { return a() }";
        let e = load_err_at(root, &[]);
        assert!(e.contains("malformed remote specifier"), "{e}");
    }

    /// The file is there under each key the climb could end at.
    #[test]
    fn a_generator_call_in_a_remote_module_reads_its_base_only() {
        let gen = "import { readFile } from \"std/files\" \
                   export gen fn take(path: String) -> Code { \
                       return match readFile(path) { \
                           Ok(t) => vyrn\"export fn n() -> Int64 { return \\{t.byteLength} }\", \
                           Err(e) => vyrn\"\" } }";
        let lib = |path: &str| {
            format!(
                "import {{ take }} from \"./gen\" import {{ n }} from take(\"{path}\") \
                 export fn a() -> Int64 {{ return n() }}"
            )
        };
        let root = "import { a } from \"github:acme/x@abc/src/a\" \
                    fn main() -> Int64 { return a() }";
        let run = |path: &str| {
            let files = map(&[
                ("github:acme/x@abc/src/a.vyrn", &*lib(path)),
                ("github:acme/x@abc/src/gen.vyrn", gen),
                ("github:acme/x@abc/data.txt", "four"),
                ("secret.txt", "secret"),
                ("../secret.txt", "secret"),
                ("github:acme/secret.txt", "secret"),
                ("github:acme/x@abc/../secret.txt", "secret"),
            ]);
            let loaded = load(root, "main.vyrn", &shared_opts(), &files, Some(&*engine()));
            loaded
                .map(|p| run_compiled(&p).unwrap())
                .map_err(|ds| ds[0].message.clone())
        };
        assert_eq!(run("../data.txt"), Ok(4));
        for path in [
            "../../secret.txt",
            "../../../secret.txt",
            "../../../../secret.txt",
        ] {
            let e = run(path).unwrap_err();
            assert!(e.contains("leaves the package that asks for it"), "{e}");
        }
    }

    #[test]
    fn bare_specifiers_inside_remote_modules_are_rejected() {
        let a = "import { x } from \"money\" export fn a() -> Int64 { return 0 }";
        let root = "import { a } from \"gist:demko/abc123/a\" \
                    fn main() -> Int64 { return a() }";
        let mut o = opts();
        o.aliases.insert("money".into(), "./money".into());
        let e = match load(
            root,
            "main.vyrn",
            &o,
            &map(&[("gist:demko/abc123/a.vyrn", a)]),
            None,
        ) {
            Ok(_) => panic!("expected error"),
            Err(ds) => ds[0].message.clone(),
        };
        assert!(e.contains("cannot resolve import `money`"), "{e}");
    }

    #[test]
    fn http_imports_are_rejected() {
        let root = "import { x } from \"http://x.dev/y\" fn main() -> Int64 { return 0 }";
        let e = load_err_at(root, &[]);
        assert!(e.contains("insecure `http:`"), "{e}");
    }
}

#[cfg(test)]
mod gen_tests {
    use super::tests::{opts, shared_opts};
    use super::*;
    use std::cell::RefCell;

    /// An in-memory resolver that also keeps the generator cache in memory, so a second
    /// load in the same test observes cache hits.
    struct CachingResolver {
        files: HashMap<String, String>,
        cache: RefCell<HashMap<String, String>>,
    }
    impl CachingResolver {
        fn new(entries: &[(&str, &str)]) -> CachingResolver {
            CachingResolver {
                files: entries
                    .iter()
                    .chain(RT_FILES.iter())
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                cache: RefCell::new(HashMap::new()),
            }
        }

        /// The keys of the generations' entries: every entry but a std
        /// module's interface.
        fn generations(&self) -> Vec<String> {
            let keys = self.cache.borrow().keys().cloned().collect::<Vec<_>>();
            keys.into_iter()
                .filter(|k| !k.starts_with("interface-"))
                .collect()
        }
    }
    impl ModuleResolver for CachingResolver {
        fn read(&self, resolved: &str) -> Result<String, String> {
            self.files
                .get(resolved)
                .cloned()
                .ok_or_else(|| format!("not found: {resolved}"))
        }
        fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
            let prefix = format!("{}/", resolved.trim_end_matches('/'));
            let mut names: std::collections::BTreeSet<String> = Default::default();
            let mut any = false;
            for k in self.files.keys() {
                if let Some(rest) = k.strip_prefix(&prefix) {
                    any = true;
                    match rest.split_once('/') {
                        Some((seg, _)) if !seg.is_empty() => {
                            names.insert(format!("{seg}/"));
                        }
                        None if !rest.is_empty() => {
                            names.insert(rest.to_string());
                        }
                        _ => {}
                    }
                }
            }
            if any {
                Ok(names.into_iter().collect())
            } else {
                Err(vyrn_frontend::trap::io_at("listerr", resolved))
            }
        }
        fn gen_cache_get(&self, key: &str) -> Option<String> {
            self.cache.borrow().get(key).cloned()
        }
        fn gen_cache_put(&self, key: &str, value: &str) {
            self.cache
                .borrow_mut()
                .insert(key.to_string(), value.to_string());
        }
    }

    fn run_with(root: &str, r: &dyn ModuleResolver) -> Result<i64, String> {
        let mut program = load(root, "main.vyrn", &shared_opts(), r, Some(&*engine()))
            .map_err(|ds| ds.iter().map(|d| d.render()).collect::<Vec<_>>().join("\n"))?;
        let diags = vyrn_lower::check_and_synthesize(&mut program, Some(&*engine()));
        if let Some(d) = diags.first() {
            return Err(d.render());
        }
        run_compiled(&program)
    }

    fn map(entries: &[(&str, &str)]) -> MapResolver {
        MapResolver(
            entries
                .iter()
                .chain(RT_FILES.iter())
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }
    fn run(root: &str, files: &[(&str, &str)]) -> Result<i64, String> {
        run_with(root, &map(files))
    }
    /// The message a load+check produced.
    fn gen_err(root: &str, files: &[(&str, &str)]) -> String {
        match load(root, "main.vyrn", &opts(), &map(files), Some(&*engine())) {
            Ok(mut p) => match vyrn_lower::check_and_synthesize(&mut p, Some(&*engine())).first() {
                Some(d) => d.message.clone(),
                None => panic!("expected an error, load+check succeeded"),
            },
            Err(ds) => ds
                .iter()
                .map(|d| d.message.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    #[test]
    fn distinct_args_make_distinct_modules_same_args_dedup() {
        // Two calls with different args give two modules with different names.
        let gen = "export gen fn mk(tag: Int64) -> Code { \
                       let f = name(\"tag\" + tag.toString()) \
                       return vyrn\"export fn \\{f}() -> Int64 { return \\{tag} }\" }";
        let root = "import { mk } from \"./gen\" \
                    import { tag1 } from mk(1) \
                    import { tag2 } from mk(2) \
                    fn main() -> Int64 { return tag1() + tag2() }";
        assert_eq!(run(root, &[("gen.vyrn", gen)]).unwrap(), 3);
    }

    #[test]
    fn same_resolved_path_different_spellings_share_one_stateful_module() {
        // Path args spelled differently (`./data`, `./x/../data`) that resolve to one
        // file synthesize ONE module, so both importers mutate the same `n`.
        let gen = "export gen fn mk(dir: String) -> Code { \
                       return vyrn\"let mut n: Int64 = 0\\n\
                                export fn bump() -> Int64 { n = n + 1\\nreturn n }\\n\" }";
        let a = "import { mk } from \"./gen\" \
                 import { bump } from mk(\"./data\") \
                 export fn a() -> Int64 { return bump() }";
        let b = "import { mk } from \"./gen\" \
                 import { bump } from mk(\"./x/../data\") \
                 export fn b() -> Int64 { return bump() }";
        let root = "import { a } from \"./a\" \
                    import { b } from \"./b\" \
                    fn main() -> Int64 { return a() + b() }";
        // One shared `n`: a() = 1, b() = 2, sum = 3.
        assert_eq!(
            run(root, &[("gen.vyrn", gen), ("a.vyrn", a), ("b.vyrn", b)]).unwrap(),
            3,
        );
    }

    #[test]
    fn different_resolved_paths_stay_distinct_modules() {
        // Calls resolving to different targets stay two modules: each emits `bump`,
        // and no module imports both, so each keeps its own.
        let gen = "export gen fn mk(dir: String) -> Code { \
                       return vyrn\"export fn bump() -> Int64 { return 1 }\\n\" }";
        let a = "import { mk } from \"./gen\" \
                 import { bump } from mk(\"./data\") \
                 export fn a() -> Int64 { return bump() }";
        let b = "import { mk } from \"./gen\" \
                 import { bump } from mk(\"./other\") \
                 export fn b() -> Int64 { return bump() }";
        let root = "import { a } from \"./a\" \
                    import { b } from \"./b\" \
                    fn main() -> Int64 { return a() + b() }";
        let files = [("gen.vyrn", gen), ("a.vyrn", a), ("b.vyrn", b)];
        assert_eq!(run(root, &files), Ok(2));
    }

    #[test]
    fn generator_trap_becomes_a_load_diagnostic() {
        let gen = "export gen fn bad(x: Int64) -> Code { \
                       let q = 1 / x \
                       return vyrn\"\" }";
        let root = "import { bad } from \"./gen\" \
                    import { z } from bad(0) \
                    fn main() -> Int64 { return 0 }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        assert!(e.contains("generator `bad") && e.contains("failed"), "{e}");
    }

    #[test]
    fn generated_name_collision_is_a_load_error() {
        let gen = "export gen fn mk(d: String) -> Code { \
                       return vyrn\"export fn dup() -> Int64 { return 1 }\" }";
        // The root already defines `dup`, so the generated `dup` collides.
        let root = "import { mk } from \"./gen\" \
                    import { dup } from mk(\"./x\") \
                    fn dup() -> Int64 { return 2 } \
                    fn main() -> Int64 { return dup() }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        assert!(e.contains("`dup` is declared by both"), "{e}");
    }

    #[test]
    fn non_constant_generator_argument_is_rejected() {
        let gen = "export gen fn mk(d: String) -> Code { return vyrn\"\" }";
        let root = "import { mk } from \"./gen\" \
                    import { x } from mk(readLine()) \
                    fn main() -> Int64 { return 0 }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        assert!(e.contains("compile-time-constant"), "{e}");
    }

    #[test]
    fn missing_generator_is_a_clear_error() {
        let root = "import { x } from nope(\"./d\") fn main() -> Int64 { return 0 }";
        let e = gen_err(root, &[]);
        assert!(e.contains("not an imported `gen fn`"), "{e}");
    }

    #[test]
    fn module_interface_closure_reaches_imported_types() {
        // The contract NAMES only `Req` in its signature and declares no
        // types of its own; `Req`/`Book`/`Id` live in `wire`. `moduleInterface`
        // must reach the whole closure, so the generator counting `iface.types`
        // sees all three.
        let wire = "export type Id = Int64 where value >= 1 \
                    export type Book = { id: Id } \
                    export type Req = { export book: Book }";
        let contract = "import { Req } from \"./wire\" \
                        export fn make(r: Req) -> Req { return r }";
        let gen = "export gen fn cnt(path: String) -> Code { \
                       let iface = moduleInterface(path) \
                       let mut n = 0 \
                       for t in iface.types { n = n + 1 } \
                       return vyrn\"export fn n() -> Int64 { return \\{n} }\\n\" }";
        let root = "import { cnt } from \"./gen\" \
                    import { n } from cnt(\"./contract\") \
                    fn main() -> Int64 { return n() }";
        assert_eq!(
            run(
                root,
                &[
                    ("gen.vyrn", gen),
                    ("contract.vyrn", contract),
                    ("wire.vyrn", wire)
                ]
            )
            .unwrap(),
            3,
            "closure = Req + Book + Id"
        );
    }

    #[test]
    fn closure_type_file_edit_invalidates_the_cache_unrelated_edit_hits() {
        // Cache soundness: a closure type's defining FILE (`wire.vyrn`)
        // is never a generator ARGUMENT (the arg is `./contract`), yet editing it
        // must miss the cache. It joins the recorded inputs through the reflection
        // read, so the content hash changes on edit; an unrelated file does not.
        let wire = "export type T = { export a: Int64 } export fn seed(t: T) -> T { return t }";
        let contract = "import { T } from \"./wire\" export fn f(x: T) -> T { return x }";
        // The generator's output embeds the closure's field spelling, so a real
        // edit to `wire.vyrn` produces FRESH output, not just a re-run.
        let gen = "export gen fn refl(path: String) -> Code { \
                       let iface = moduleInterface(path) \
                       let mut src = \"\" \
                       for t in iface.types { src = src + t.source } \
                       let n = src.byteLength \
                       return vyrn\"export fn shape() -> Int64 { return \\{n} }\\n\" }";
        let root = "import { refl } from \"./gen\" \
                    import { shape } from refl(\"./contract\") \
                    fn main() -> Int64 { return shape() }";
        let mut r = CachingResolver::new(&[
            ("gen.vyrn", gen),
            ("contract.vyrn", contract),
            ("wire.vyrn", wire),
            ("noise.vyrn", "export fn unused() -> Int64 { return 0 }"),
        ]);

        let before = gen_run_count();
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 1, "warm: cache hit, no re-run");

        // An unrelated edit (a file the closure never reads) still hits.
        r.files.insert(
            "noise.vyrn".to_string(),
            "export fn unused() -> Int64 { return 1 }".to_string(),
        );
        run_with(root, &r).unwrap();
        assert_eq!(
            gen_run_count(),
            before + 1,
            "unrelated edit: still a cache hit"
        );

        // Editing the foreign closure type's file misses: re-run and fresh output.
        r.files.insert(
            "wire.vyrn".to_string(),
            "export type T = { export a: Int64, export b: Int64 } export fn seed(t: T) -> T { return t }"
                .to_string(),
        );
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 2, "closure type edited: re-run");
    }

    /// The generator's own sources, its module and everything it imports, are inputs of
    /// its cache entry: editing any of them re-runs the generator.
    #[test]
    fn editing_the_generator_or_its_imports_invalidates_the_cache() {
        let helper = r#"export fn tag() -> String { return "one" }"#;
        let gen = r#"import { tag } from "./helper"
export gen fn emit(x: String) -> Code { let t = tag() return vyrn"export fn shape() -> String { return \{t} }" }"#;
        let root = r#"import { emit } from "./gen"
import { shape } from emit("./seed")
fn main() -> Int64 { return shape().byteLength }"#;
        let mut r = CachingResolver::new(&[
            ("gen.vyrn", gen),
            ("helper.vyrn", helper),
            ("seed.vyrn", "export fn seed() -> Int64 { return 0 }"),
        ]);

        let before = gen_run_count();
        assert_eq!(run_with(root, &r).unwrap(), 3, "cold: `one`");
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        assert_eq!(run_with(root, &r).unwrap(), 3);
        assert_eq!(gen_run_count(), before + 1, "warm: cache hit, no re-run");

        // Edit a module only the generator imports: never an argument, never read by the
        // sandbox.
        r.files.insert(
            "helper.vyrn".to_string(),
            r#"export fn tag() -> String { return "three" }"#.to_string(),
        );
        assert_eq!(
            run_with(root, &r).unwrap(),
            5,
            "generator's import edited: fresh output, not the stale `one`"
        );
        assert_eq!(
            gen_run_count(),
            before + 2,
            "generator's import edited: re-run"
        );

        // Edit the generator module itself.
        r.files.insert(
            "gen.vyrn".to_string(),
            gen.replace("tag()", "tag() + \"!\""),
        );
        assert_eq!(
            run_with(root, &r).unwrap(),
            6,
            "generator edited: fresh output (`three` + `!`)"
        );
        assert_eq!(gen_run_count(), before + 3, "generator edited: re-run");
    }

    #[test]
    fn co_naming_rename_leaves_namespace_member_calls_alone() {
        // `mid` calls `store.get()` via a namespace while another module
        // co-names `get`. The co-naming rename must not rewrite the member into
        // `store.get__from0`; the namespace resolver owns it.
        let store = "let mut n = 41 \
                     export fn fetch() -> Int64 { n = n + 1 return n }";
        let mid = "import * as store from \"./store\" \
                   export fn fetch() -> Int64 { return store.fetch() }";
        let root = "import { fetch as fetch__real } from \"./mid\" \
                    fn fetch() -> Int64 { return fetch__real() } \
                    fn main() -> Int64 { return fetch() }";
        assert_eq!(
            run(root, &[("store.vyrn", store), ("mid.vyrn", mid)]).unwrap(),
            42
        );
    }

    #[test]
    fn a_type_call_reads_the_head_its_module_wrote() {
        // Both modules declare `Cfg`, so the link renames the root's apart.
        // `Cfg.make()` still finds the root's `impl Cfg`, and a refusal names
        // `Cfg`, not the linked name.
        let lib = "export type Cfg = { n: Int64 } \
                   impl Cfg { fn make() -> Cfg { return Cfg { n: 10 } } } \
                   export fn open() -> Int64 { return Cfg.make().n }";
        let root = "import { open } from \"./lib\" \
                    type Cfg = { n: Int64 } \
                    impl Cfg { fn make() -> Cfg { return Cfg { n: 2 } } } \
                    fn main() -> Int64 { return Cfg.make().n + open() }";
        assert_eq!(run(root, &[("lib.vyrn", lib)]).unwrap(), 12);
        let e = gen_err(
            &root.replace("Cfg.make()", "Cfg.mak()"),
            &[("lib.vyrn", lib)],
        );
        assert!(
            e.contains("`Cfg` has no function `mak`: no `impl Cfg`"),
            "the written head is named: {e}"
        );
    }

    #[test]
    fn a_private_function_and_a_protocol_method_share_a_name() {
        // The link renames the private `fetch` of two modules apart. `w.fetch()` keeps
        // its name, so it still dispatches to the impl.
        let proto = "export protocol Draw { fn fetch(self) -> Int64 } \
                     export type W = { export v: Int64 } \
                     impl Draw for W { fn fetch(self) -> Int64 { return self.v } }";
        let other = "fn fetch(n: Int64) -> Int64 { return n + 1 } \
                     export fn other() -> Int64 { return fetch(1) }";
        let root = "import { Draw, W } from \"./proto\" \
                    import { other } from \"./other\" \
                    fn fetch(n: Int64) -> Int64 { return n + 100 } \
                    fn main() -> Int64 { let w = W { v: 10 } return w.fetch() + fetch(0) + other() }";
        let files = [("proto.vyrn", proto), ("other.vyrn", other)];
        assert_eq!(run(root, &files).unwrap(), 112);
    }

    #[test]
    fn closure_name_collision_is_a_load_diagnostic_naming_both_modules() {
        // A closure holding two distinct `T` decls fails reflection with a load
        // diagnostic naming both modules; a wire format with two `T`s has no JSON spelling.
        let wire_a = "export type T = { export a: Int64 } export type A = { t: T }";
        let wire_b = "export type T = { export b: Int64 } export type B = { t: T }";
        let contract = "import { A } from \"./wireA\" \
                        import { B } from \"./wireB\" \
                        export fn f(a: A, b: B) -> Int64 { return 0 }";
        let gen = "export gen fn cnt(path: String) -> Code { \
                       let iface = moduleInterface(path) \
                       return vyrn\"export fn z() -> Int64 { return 0 }\\n\" }";
        let root = "import { cnt } from \"./gen\" \
                    import { z } from cnt(\"./contract\") \
                    fn main() -> Int64 { return z() }";
        let e = gen_err(
            root,
            &[
                ("gen.vyrn", gen),
                ("contract.vyrn", contract),
                ("wireA.vyrn", wire_a),
                ("wireB.vyrn", wire_b),
            ],
        );
        assert!(
            e.contains("wireA.vyrn") && e.contains("wireB.vyrn"),
            "names both modules: {e}"
        );
        assert!(e.contains('T'), "names the colliding type: {e}");
    }

    #[test]
    fn generated_module_imports_a_sibling() {
        // A synthesized module, keyed by a banner, resolves its relative imports against
        // the real importer's directory.
        let contract = "export fn calc() -> Int64 { return 21 }";
        let gen = "export gen fn wrap(path: String) -> Code { \
                       let iface = moduleInterface(path) \
                       return vyrn\"import { calc } from \\{path}\\n\" \
                            + vyrn\"export fn go() -> Int64 { return calc() + calc() }\\n\" }";
        let root = "import { wrap } from \"./gen\" \
                    import { go } from wrap(\"./contract\") \
                    fn main() -> Int64 { return go() }";
        assert_eq!(
            run(root, &[("gen.vyrn", gen), ("contract.vyrn", contract)]).unwrap(),
            42
        );
    }

    #[test]
    fn nested_generator_resolves_paths_against_the_real_importer() {
        // A generator imported by a generated module resolves its path args against the
        // real importing file's directory, not the banner key. `outer` emits a module
        // importing `inner("./sub/data")`, which must read `sub/data.vyrn`.
        let gen = "export gen fn inner(path: String) -> Code { \
                       let iface = moduleInterface(path) \
                       let mut n = 0 \
                       for f in iface.functions { n = n + 1 } \
                       return vyrn\"export fn cnt() -> Int64 { return \\{n} }\\n\" } \
                   export gen fn outer(dummy: String) -> Code { \
                       let g = \"./gen\"                        let d = \"./sub/data\" \
                       return vyrn\"import { inner } from \\{g}\\n\" \
                            + vyrn\"import { cnt } from inner(\\{d})\\n\" \
                            + vyrn\"export fn go() -> Int64 { return cnt() }\\n\" }";
        let data = "export fn a() -> Int64 { return 1 } export fn b() -> Int64 { return 2 }";
        let root = "import { outer } from \"./gen\" \
                    import { go } from outer(\"x\") \
                    fn main() -> Int64 { return go() }";
        // `sub/data` exports two functions, so `cnt()` and `go()` return 2.
        assert_eq!(
            run(root, &[("gen.vyrn", gen), ("sub/data.vyrn", data)]).unwrap(),
            2
        );
    }

    #[test]
    fn generated_module_may_declare_module_state() {
        // Module state is legal in a generated module. The generated global
        // initializes before `main` and persists across calls from the root.
        let gen = "export gen fn mk(tag: String) -> Code { \
                       return vyrn\"let mut cur = 10\\n\" \
                            + vyrn\"export fn bump() { cur = cur + 1 }\\n\" \
                            + vyrn\"export fn peek() -> Int64 { return cur }\\n\" }";
        let root = "import { mk } from \"./gen\" \
                    import { bump, peek } from mk(\"x\") \
                    fn main() -> Int64 { bump() bump() return peek() }";
        // 10 (init) + 1 + 1 = 12; state persists across the two `bump()` calls.
        assert_eq!(run(root, &[("gen.vyrn", gen)]).unwrap(), 12);
    }

    #[test]
    fn generated_module_calls_back_into_its_importer() {
        // The RPC dispatcher pattern: a generated module invokes a plain function
        // defined in the module that imported it (the callback convention). A
        // name the call site wrote resolves in the importer without an import.
        let gen = "export gen fn cb(handler: String) -> Code { \
                       let h = name(handler) \
                       return vyrn\"export fn dispatch() -> Int64 { return \\{h}() + 1 }\\n\" }";
        let root = "import { cb } from \"./gen\" \
                    import { dispatch } from cb(\"onEvent\") \
                    fn onEvent() -> Int64 { return 41 } \
                    fn main() -> Int64 { return dispatch() }";
        assert_eq!(run(root, &[("gen.vyrn", gen)]).unwrap(), 42);
    }

    #[test]
    fn a_name_a_generator_quote_spells_is_not_its_importers() {
        // Quote text is the generator module's own: a name it spells resolves
        // there, whoever imports the generated module.
        let gen = "export gen fn cb(tag: String) -> Code {                        return vyrn\"export fn dispatch() -> Int64 { return onEvent() + 1 }\n\" }";
        let root = "import { cb } from \"./gen\"                     import { dispatch } from cb(\"x\")                     fn onEvent() -> Int64 { return 41 }                     fn main() -> Int64 { return dispatch() }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        assert!(e.contains("function `onEvent` is defined in"), "{e}");
    }

    /// An annotation generator that writes `tag<Name>(v)`, returning `word`'s
    /// byte length.
    fn tag_gen(word: &str) -> String {
        format!(
            "export gen fn tag(t: TypeCode, iface: ModuleInterface) -> Code {{\n    \
             let mut out = vyrn\"\"\n    let w = \"{word}\"\n    let n = t.info.name\n    \
             return out + vyrn\"fn \\{{name(\"tag\" + n)}}(v: \\{{name(n)}}) -> String {{ return \\{{w}} }}\\n\"\n}}\n"
        )
    }

    const TAG_ROOT: &str = "import { tag } from \"./gen\"\n@tag\ntype P = { x: Int64 }\n\
                            fn main() -> Int64 {\n    return tagP(P { x: 1 }).byteLength\n}\n";

    /// Loads through the pipeline, which runs each annotation, and runs the
    /// program; an error is every diagnostic, rendered.
    fn tag_with(root: &str, r: &dyn ModuleResolver) -> Result<i64, String> {
        let program = vyrn_lower::load(root, "main.vyrn", &shared_opts(), r, Some(&*engine()))
            .map_err(|ds| ds.iter().map(|d| d.render()).collect::<Vec<_>>().join("\n"))?;
        run_compiled(&program)
    }

    /// An annotation generator's output is cached as an import generator's is: a
    /// warm load runs nothing and gives the cold load's output.
    #[test]
    fn an_annotation_hit_skips_the_run_and_gives_the_same_output() {
        let r = CachingResolver::new(&[("gen.vyrn", &tag_gen("one"))]);
        let before = gen_run_count();
        assert_eq!(tag_with(TAG_ROOT, &r), Ok(3), "cold");
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        assert_eq!(tag_with(TAG_ROOT, &r), Ok(3), "warm");
        assert_eq!(gen_run_count(), before + 1, "warm: a hit, no run");
    }

    /// A hit gives the cold load's diagnostics, byte for byte.
    #[test]
    fn an_annotation_hit_gives_the_same_diagnostics() {
        let gen = tag_gen("one").replace("let w = \"one\"", "let w = 7");
        let r = CachingResolver::new(&[("gen.vyrn", &gen)]);
        let before = gen_run_count();
        let cold = tag_with(TAG_ROOT, &r).expect_err("the written code is refused");
        assert_eq!(tag_with(TAG_ROOT, &r), Err(cold));
        assert_eq!(gen_run_count(), before + 1, "warm: a hit, no run");
    }

    /// A refused generator writes no entry, cold or warm.
    #[test]
    fn a_refused_annotation_generator_writes_no_entry() {
        let gen = tag_gen("one").replace("let mut out = vyrn\"\"", "let mut out = 1");
        let r = CachingResolver::new(&[("gen.vyrn", &gen)]);
        let cold = tag_with(TAG_ROOT, &r).expect_err("the generator is refused");
        assert!(r.generations().is_empty(), "cold: no entry");
        assert_eq!(tag_with(TAG_ROOT, &r), Err(cold));
        assert!(r.generations().is_empty(), "warm: no entry");
    }

    /// The generator's source is an input of its entry: editing it misses.
    #[test]
    fn editing_an_annotation_generator_misses() {
        let mut r = CachingResolver::new(&[("gen.vyrn", &tag_gen("one"))]);
        let before = gen_run_count();
        assert_eq!(tag_with(TAG_ROOT, &r), Ok(3));
        r.files.insert("gen.vyrn".to_string(), tag_gen("three"));
        assert_eq!(tag_with(TAG_ROOT, &r), Ok(5), "fresh output");
        assert_eq!(gen_run_count(), before + 2, "edited: a second run");
    }

    /// The `TypeCode` is in the key: editing the annotated type misses, and an
    /// edit that leaves every reflected type alone hits.
    #[test]
    fn editing_only_the_annotated_type_misses() {
        let r = CachingResolver::new(&[("gen.vyrn", &tag_gen("one"))]);
        let before = gen_run_count();
        assert_eq!(tag_with(TAG_ROOT, &r), Ok(3));
        let other = TAG_ROOT.replace(
            "fn main",
            "fn unused() -> Int64 {\n    return 0\n}\nfn main",
        );
        assert_eq!(tag_with(&other, &r), Ok(3));
        assert_eq!(gen_run_count(), before + 1, "another edit: a hit");
        let typed = TAG_ROOT
            .replace("{ x: Int64 }", "{ x: Int64, y: Int64 }")
            .replace("P { x: 1 }", "P { x: 1, y: 2 }");
        assert_eq!(tag_with(&typed, &r), Ok(3));
        assert_eq!(gen_run_count(), before + 2, "the type edited: a second run");
    }

    /// What `toJson`'s generator writes is checked once: a `toJson` in it is
    /// refused, because no second round runs. Only std writes that generator,
    /// so the witness serves a `std/json` whose encoders call `toJson`.
    #[test]
    fn a_to_json_generator_that_writes_to_json_is_refused() {
        let json = include_str!("../../../std/json.vyrn");
        let at = json
            .find("export gen fn jsonEncoders")
            .expect("std/json writes the encoders");
        let end = at
            + json[at..]
                .find("    return out\n}")
                .expect("the encoders return `out`");
        let wrote = format!(
            "{}    return out + vyrn\"fn again() -> String {{ return toJson(1) }}\\n\"\n}}{}",
            &json[..end],
            &json[end + "    return out\n}".len()..]
        );
        let mut files: HashMap<String, String> = (RT_FILES.iter())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        files.insert("std/json.vyrn".to_string(), wrote);
        let root = "fn main() -> Int64 {\n    print(toJson(1))\n    return 0\n}\nimport { print } from \"std/io\"\n";
        let ds = vyrn_lower::load(
            root,
            "main.vyrn",
            &shared_opts(),
            &MapResolver(files),
            Some(&*engine()),
        )
        .expect_err("the written `toJson` is refused");
        let said: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            said,
            ["a `toJson` or `fromJson` generator wrote a `toJson` or `fromJson` call"]
        );
    }

    #[test]
    fn two_generators_same_args_do_not_share_a_cache_entry() {
        // One module may export several `gen fn`s; distinct generators over the
        // same arguments must not collide in the content-addressed cache (the
        // cache key includes the generator name).
        let gen = "export gen fn a(p: String) -> Code { \
                       return vyrn\"export fn which() -> Int64 { return 1 }\" } \
                   export gen fn b(p: String) -> Code { \
                       return vyrn\"export fn which() -> Int64 { return 2 }\" }";
        let root_a = "import { a } from \"./gen\" \
                      import { which } from a(\"./x\") \
                      fn main() -> Int64 { return which() }";
        let root_b = "import { b } from \"./gen\" \
                      import { which } from b(\"./x\") \
                      fn main() -> Int64 { return which() }";
        let r = CachingResolver::new(&[("gen.vyrn", gen)]);
        assert_eq!(run_with(root_a, &r).unwrap(), 1, "generator `a` output");
        assert_eq!(
            run_with(root_b, &r).unwrap(),
            2,
            "generator `b` must not reuse `a`'s cache"
        );
    }

    #[test]
    fn cache_hit_skips_the_second_run_and_input_change_invalidates() {
        let gen = "export gen fn consts(dir: String) -> Code { \
                       return match readFile(\"./data/n.txt\") { \
                           Ok(s) => vyrn\"export fn n() -> String { return \\{s} }\", \
                           Err(e) => vyrn\"\" } } import { readFile } from \"std/files\"";
        let root = "import { consts } from \"./gen\" \
                    import { n } from consts(\"./data\") \
                    fn main() -> Int64 { return 0 }";
        let mut r = CachingResolver::new(&[("gen.vyrn", gen), ("data/n.txt", "one")]);

        let before = gen_run_count();
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 1, "warm: cache hit, no re-run");

        // Change the input file so its recorded hash misses.
        r.files.insert("data/n.txt".to_string(), "two".to_string());
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 2, "input changed: re-run");
    }

    #[test]
    fn app_path_spells_an_input_from_the_project_whatever_the_importer() {
        let gen = "export gen fn placed(dir: String) -> Code { \
                       let p = appPath(dir + \"/n.txt\") \
                       return vyrn\"export fn at() -> String { return \\{p} }\" }";
        let deep = "import { placed } from \"../gen\" \
                    import { at } from placed(\"../data\") \
                    export fn deep() -> String { return at() }";
        let root = "import { placed } from \"./gen\" \
                    import { at } from placed(\"./data\") \
                    import { deep } from \"./sub/deep\" \
                    fn main() -> Int64 { \
                        if at() == \"data/n.txt\" && deep() == \"data/n.txt\" { return 1 } \
                        return 0 }";
        let r = CachingResolver::new(&[
            ("gen.vyrn", gen),
            ("sub/deep.vyrn", deep),
            ("data/n.txt", "n"),
        ]);
        assert_eq!(run_with(root, &r).unwrap(), 1);
    }

    /// A generator that COUNTS the entries of a listed directory: the site's
    /// `repo.vyrn` in miniature. `-1` when the directory is not there at all.
    const COUNTER: &str = "export gen fn count(dir: String) -> Code { \
                               return match listDir(dir) { \
                                   Ok(names) => vyrn\"export fn n() -> Int64 { return \\{names.length} }\", \
                                   Err(e) => vyrn\"export fn n() -> Int64 { return 0 - 1 }\", \
                               } } import { listDir } from \"std/files\"";
    const COUNTER_ROOT: &str = "import { count } from \"./gen\" \
                                import { n } from count(\"./data\") \
                                fn main() -> Int64 { return n() }";

    #[test]
    fn a_file_added_to_a_listed_directory_re_runs_the_generator() {
        let mut r = CachingResolver::new(&[("gen.vyrn", COUNTER), ("data/a.txt", "1")]);
        let before = gen_run_count();
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 1);
        assert_eq!(gen_run_count(), before + 1, "cold: one run");

        r.files.insert("data/b.txt".to_string(), "2".to_string());
        assert_eq!(
            run_with(COUNTER_ROOT, &r).unwrap(),
            2,
            "counts the new file"
        );
        assert_eq!(gen_run_count(), before + 2, "listing changed: re-run");
    }

    #[test]
    fn a_file_removed_from_a_listed_directory_re_runs_the_generator() {
        let mut r = CachingResolver::new(&[
            ("gen.vyrn", COUNTER),
            ("data/a.txt", "1"),
            ("data/b.txt", "2"),
        ]);
        let before = gen_run_count();
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 2);
        assert_eq!(gen_run_count(), before + 1, "cold: one run");

        r.files.remove("data/b.txt");
        assert_eq!(
            run_with(COUNTER_ROOT, &r).unwrap(),
            1,
            "counts what is left"
        );
        assert_eq!(gen_run_count(), before + 2, "listing changed: re-run");
    }

    #[test]
    fn a_directory_that_appears_re_runs_the_generator() {
        // A failed listing is an input too: an absent directory is what the generator
        // saw, so creating it must re-run.
        let mut r = CachingResolver::new(&[("gen.vyrn", COUNTER)]);
        let before = gen_run_count();
        // 255, not -1: `main`'s answer is a process exit code here, masked to a byte.
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 255, "no directory yet");
        assert_eq!(gen_run_count(), before + 1, "cold: one run");

        r.files.insert("data/a.txt".to_string(), "1".to_string());
        assert_eq!(
            run_with(COUNTER_ROOT, &r).unwrap(),
            1,
            "the directory appeared: the cached miss is stale"
        );
        assert_eq!(gen_run_count(), before + 2, "directory appeared: re-run");
    }

    #[test]
    fn a_listing_with_a_subdirectory_hits_and_a_changed_kind_misses() {
        // A directory counts one more, so the answer follows the kind.
        let gen = "export gen fn kinds(dir: String) -> Code { \
                       let mut n = 0 \
                       if let Ok(names) = listDir(dir) { \
                           for e in names { n = n + e.name.byteLength + (if e.isDir { 1 } else { 0 }) } } \
                       return vyrn\"export fn n() -> Int64 { return \\{n} }\" } import { listDir } from \"std/files\"";
        let root = "import { kinds } from \"./gen\" \
                    import { n } from kinds(\"./data\") \
                    fn main() -> Int64 { return n() }";
        let mut r =
            CachingResolver::new(&[("gen.vyrn", gen), ("data/b", "1"), ("data/sub/x.txt", "2")]);
        let before = gen_run_count();
        assert_eq!(run_with(root, &r).unwrap(), 5, "`b` and `sub/`");
        run_with(root, &r).unwrap();
        assert_eq!(gen_run_count(), before + 1, "warm: cache hit, no re-run");

        r.files.remove("data/b");
        r.files.insert("data/b/c".to_string(), "3".to_string());
        assert_eq!(run_with(root, &r).unwrap(), 6, "`b/` and `sub/`");
        assert_eq!(gen_run_count(), before + 2, "a file became a directory");
    }

    #[test]
    fn an_unrelated_file_does_not_invalidate_a_listing() {
        // An entry records only what the generation read, so a file elsewhere keeps the
        // hit; a cache that never hits breaks the editor's keystroke budget.
        let mut r = CachingResolver::new(&[("gen.vyrn", COUNTER), ("data/a.txt", "1")]);
        let before = gen_run_count();
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 1);
        assert_eq!(gen_run_count(), before + 1, "cold: one run");

        r.files
            .insert("elsewhere/z.txt".to_string(), "irrelevant".to_string());
        r.files
            .insert("data.txt".to_string(), "a near miss".to_string());
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 1);
        assert_eq!(
            gen_run_count(),
            before + 1,
            "unrelated files: the cache must still hit"
        );
    }

    /// End to end through the loader: a poisoned entry sitting at the right key
    /// does not reach the program, and the generator runs instead.
    #[test]
    fn a_poisoned_entry_does_not_reach_the_program() {
        let r = CachingResolver::new(&[("gen.vyrn", COUNTER), ("data/a.txt", "1")]);
        let before = gen_run_count();
        assert_eq!(run_with(COUNTER_ROOT, &r).unwrap(), 1);
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        let keys = r.generations();
        assert_eq!(keys.len(), 1, "one generation, one entry");

        // What an attacker with write access to the cache directory writes.
        r.gen_cache_put(
            &keys[0],
            "v2 0\nexport fn count() -> Int64 { return 999 }\n",
        );
        assert_eq!(
            run_with(COUNTER_ROOT, &r).unwrap(),
            1,
            "the generator's own answer, not the entry's"
        );
        assert_eq!(gen_run_count(), before + 2, "the refused entry re-ran it");
    }

    #[test]
    fn generator_purity_violation_is_reported() {
        // A `gen fn` that writes a file fails the comptime-purity check.
        let gen = "export gen fn bad(d: String) -> Code { \
                       let w = writeFile(\"x\", \"y\") return vyrn\"\" } import { writeFile } from \"std/files\"";
        let root = "import { bad } from \"./gen\" \
                    import { z } from bad(\"./d\") \
                    fn main() -> Int64 { return 0 }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        assert!(e.contains("not comptime-pure"), "{e}");
    }

    #[test]
    fn same_relative_arg_in_different_dirs_does_not_collide_in_the_cache() {
        // Two modules in different directories call `consts("./data")`, each `./data` a
        // different file; the key folds in resolved inputs, so they never share an entry.
        let gen = "export gen fn consts(dir: String) -> Code { \
                       return match readFile(dir + \"/n.txt\") { \
                           Ok(s) => vyrn\"export fn val() -> Int64 { return \\{Int64.parse(s) ?? 0} }\", \
                           Err(e) => vyrn\"\" } } import { readFile } from \"std/files\"";
        let a = "import { consts } from \"../gen\" \
                 import * as g from consts(\"./data\") \
                 export fn na() -> Int64 { return g.val() }";
        let b = "import { consts } from \"../gen\" \
                 import * as g from consts(\"./data\") \
                 export fn nb() -> Int64 { return g.val() }";
        let root = "import { na } from \"./a/client\" \
                    import { nb } from \"./b/client\" \
                    fn main() -> Int64 { return na() * 10 + nb() }";
        let r = CachingResolver::new(&[
            ("gen.vyrn", gen),
            ("a/client.vyrn", a),
            ("a/data/n.txt", "1"),
            ("b/client.vyrn", b),
            ("b/data/n.txt", "2"),
        ]);
        // `b` must not see `a`'s warm entry: 1*10 + 2 = 12 (a shared entry gives 11).
        assert_eq!(run_with(root, &r).unwrap(), 12);
    }

    /// Editor analysis over a generator-call import: the generator runs, its
    /// module links, and the imported name is indexed for hover and go-to-def. The
    /// generated module links `std/runtime`, which `map()` supplies.
    #[test]
    fn analyze_linked_runs_a_generator_import() {
        let gen = "export gen fn mk(d: String) -> Code {                        return vyrn\"export fn magic() -> Int64 { return 7 }\" }";
        let root = "import { mk } from \"./gen\"
                    import { magic } from mk(\"./data\")
                    fn main() -> Int64 { return magic() }";
        let a = vyrn_frontend::symbols::analyze_linked(
            root,
            "main.vyrn",
            &opts(),
            &map(&[("gen.vyrn", gen)]),
            Some(&*engine()),
        );
        assert!(
            a.diagnostics.is_empty(),
            "diags: {:?}",
            a.diagnostics
                .iter()
                .map(|d| d.message.clone())
                .collect::<Vec<_>>()
        );
        assert!(
            a.symbols.iter().any(|s| s.name == "magic"),
            "generated `magic` is indexed"
        );
    }

    #[test]
    fn generator_over_output_cap_fails_loudly() {
        set_gen_budgets_for_test(None, Some(5));
        let gen = "export gen fn big(d: String) -> Code { \
                       return vyrn\"export fn far() -> Int64 { return 5 }\" }";
        let root = "import { big } from \"./gen\" \
                    import { z } from big(\"./d\") \
                    fn main() -> Int64 { return 0 }";
        let e = gen_err(root, &[("gen.vyrn", gen)]);
        set_gen_budgets_for_test(None, None);
        assert!(e.contains("exceeds the 5 byte cap"), "{e}");
    }

    #[test]
    fn identical_importer_and_arg_still_hits_the_cache() {
        // Same importer, same arg: a re-load hits the cache, so the generation runs once.
        let gen = "export gen fn consts(dir: String) -> Code { \
                       return match readFile(dir + \"/n.txt\") { \
                           Ok(s) => vyrn\"export fn val() -> Int64 { return \\{Int64.parse(s) ?? 0} }\", \
                           Err(e) => vyrn\"\" } } import { readFile } from \"std/files\"";
        let client = "import { consts } from \"../gen\" \
                      import { val } from consts(\"./data\") \
                      export fn na() -> Int64 { return val() }";
        let root = "import { na } from \"./a/client\" fn main() -> Int64 { return na() }";
        let r = CachingResolver::new(&[
            ("gen.vyrn", gen),
            ("a/client.vyrn", client),
            ("a/data/n.txt", "7"),
        ]);
        let before = gen_run_count();
        assert_eq!(run_with(root, &r).unwrap(), 7);
        assert_eq!(gen_run_count(), before + 1, "cold: one run");
        assert_eq!(run_with(root, &r).unwrap(), 7);
        assert_eq!(gen_run_count(), before + 1, "warm: cache hit, no re-run");
    }
}
