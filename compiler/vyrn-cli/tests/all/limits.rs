//! The compiler's resource limits. Each counts the thing that grows, declares a
//! number and refuses at it with a message naming the cause and the usual refusal
//! exit code, where the process would otherwise overflow its stack, run out of
//! memory or emit a module that traps at a wild address.
//!
//! The numbers are read from the code that enforces them, so a test cannot pin a
//! limit the compiler does not take.

use std::path::Path;
use std::process::{Command, Output};

use crate::common;

fn run(cmd: &str, src: &str, name: &str) -> Output {
    run_args(&common::scratch("limits"), cmd, src, name, &[])
}

/// [`run`] with extra arguments after the file, in `dir`.
fn run_args(dir: &Path, cmd: &str, src: &str, name: &str, args: &[String]) -> Output {
    let f = dir.join(format!("{name}.vyrn"));
    std::fs::write(&f, common::with_imports(&src)).unwrap();
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg(cmd)
        .arg(&f)
        .args(args)
        .output()
        .unwrap()
}

/// `vyrn build --target wasm` of `src` in `dir`, giving the output and the
/// module path.
fn build_wasm(dir: &Path, src: &str, name: &str) -> (Output, std::path::PathBuf) {
    let out = dir.join(format!("{name}.wasm"));
    let o = run_args(
        dir,
        "build",
        src,
        name,
        &[
            "--target".into(),
            "wasm".into(),
            "-o".into(),
            out.display().to_string(),
        ],
    );
    (o, out)
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).replace("\r\n", "\n")
        + &String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n")
}

/// The compiler parses source the user did not write (remote
/// modules), and the LSP parses whatever is on disk. Five shapes, because the
/// parser has four recursive edges a file can drive and the lexer one, the
/// braces of an interpolation hole, and one limit covers all.
#[test]
fn deeply_nested_source_is_a_diagnostic_not_an_abort() {
    let deep = 200_000;
    let cases = [
        (
            "parens",
            format!(
                "fn main() -> Int64 {{\n    return {}0{}\n}}\n",
                "(".repeat(deep),
                ")".repeat(deep)
            ),
        ),
        (
            "prefix",
            format!(
                "fn main() -> Int64 {{\n    return {}0\n}}\n",
                "-".repeat(deep)
            ),
        ),
        (
            "types",
            format!(
                "fn main() -> Int64 {{\n    let x: {}Int64{} = 0\n    return 0\n}}\n",
                "Option<".repeat(5000),
                ">".repeat(5000)
            ),
        ),
        (
            "blocks",
            format!(
                "fn main() -> Int64 {{\n{}    return 0\n{}    return 0\n}}\n",
                "    if true {\n".repeat(5000),
                "    }\n".repeat(5000)
            ),
        ),
        (
            "holes",
            format!(
                "fn main() -> Int64 {{\n    print(\"\\{{{}0{}}}\")\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n",
                "{".repeat(deep),
                "}".repeat(deep)
            ),
        ),
    ];
    for (what, src) in cases {
        let out = run("check", &src, what);
        let got = text(&out);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{what}: a refusal exits 1, like every other check failure — got:\n{got}"
        );
        assert!(
            got.contains("nesting exceeds 1024 levels"),
            "{what}: expected the nesting limit, got:\n{got}"
        );
        assert!(
            got.contains(&format!("{what}.vyrn:")),
            "{what}: the diagnostic must name the file and position, got:\n{got}"
        );
    }
}

/// The control: a limit that refused real code would pass the test above.
#[test]
fn source_just_under_the_nesting_limit_still_runs() {
    let n = 1_020;
    let src = format!(
        "fn main() -> Int64 {{\n    print(\"\\{{{}7{}}}\")\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n",
        "(".repeat(n),
        ")".repeat(n)
    );
    let out = run("run", &src, "undernest");
    assert_eq!(text(&out).trim(), "7", "{}", text(&out));
    assert_eq!(out.status.code(), Some(0));
}

/// No engine counts calls: a recursion runs until a stack runs out, then traps
/// with one sentence. `examples/recdepth.vyrn` pins it in the fixture corpus,
/// and `tests/route.rs` holds the native route to the same bytes.
#[test]
fn recursion_runs_until_the_stack_runs_out() {
    let src = |n: u32| {
        format!(
            "fn down(n: Int64) -> Int64 {{\n    if n <= 0 {{\n        return 0\n    }}\n    \
             let r = down(n - 1)\n    return (r * 31 + n) % 1000003\n}}\n\n\
             fn main() -> Int64 {{\n    print(\"\\{{down({n})}}\")\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n"
        )
    };
    let ok = run("run", &src(5_000), "depthok");
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok));
    let over = run("run", &src(1_000_000_000), "depthover");
    let got = text(&over);
    assert!(
        got.contains(&vyrn_frontend::trap::line(
            vyrn_frontend::trap::STACK_EXHAUSTED
        )),
        "expected the stack trap, got:\n{got}"
    );
    assert_eq!(over.status.code(), Some(1), "a trap exits 1:\n{got}");
}

/// Wide frames run as deep as narrow ones need: 400 values live across the
/// recursive call spill into the engine's stack, and at wasmtime's default of
/// 512 KiB the run stopped near depth 128. `trap::WASM_STACK_BYTES` holds the
/// stack.
#[test]
fn wide_frames_run_a_thousand_deep() {
    let k = 400;
    let values: Vec<String> = (0..k).map(|i| i.to_string()).collect();
    let lets: String = (0..k).map(|i| format!("    let v{i} = g[{i}]\n")).collect();
    let sum: Vec<String> = (0..k).map(|i| format!("v{i}")).collect();
    let src = format!(
        "let mut g: Array<Int64> = [{}]\nfn wide(d: Int64) -> Int64 {{\n    g[0] = g[0] + 1\n    \
         if d <= 0 {{\n        return 0\n    }}\n{lets}    let r = wide(d - 1)\n    return r + {}\n}}\n\
         fn main() -> Int64 {{\n    print(wide(1000).toString())\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n",
        values.join(", "),
        sum.join(" + "),
    );
    let out = run("run", &src, "wideframes");
    let got = text(&out);
    assert_eq!(out.status.code(), Some(0), "got:\n{got}");
    assert!(
        got.trim().parse::<i64>().is_ok(),
        "expected the sum, got:\n{got}"
    );
}

/// Two shapes, because two bounds catch them: a spine grows deep, a record grows
/// wide and doubles per level. `check` must predict what the build refuses.
/// The record starts from an empty one, so every frame stays empty: from an
/// `Int64` the frame limit answers first (`InlineTooLarge`).
///
/// `.copy()` where a `read` parameter reaches a literal is the borrow rule, not
/// a concession to the limit: `mk` would otherwise give one buffer two owners.
#[test]
fn polymorphic_recursion_is_refused_by_check_and_by_the_backends() {
    let spine =
        "fn f<T>(x: T, n: Int64) -> Int64 {\n    if n <= 0 {\n        return 0\n    }\n    \
                 let xs: Array<T> = [x.copy()]\n    return f(xs, n - 1)\n}\n\n\
                 fn main() -> Int64 {\n    print(\"\\{f(1, 3)}\")\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let record = "type E = {}\ntype P<T> = { a: T, b: T }\n\n\
                  fn mk<T>(x: T) -> P<T> {\n    return P { a: x.copy(), b: x.copy() }\n}\n\n\
                  fn f<T>(x: T, n: Int64) -> Int64 {\n    if n <= 0 {\n        return 0\n    }\n    \
                  return f(mk(x), n - 1)\n}\n\n\
                  fn main() -> Int64 {\n    print(\"\\{f(E {}, 3)}\")\n    return 0\n}\nimport { print } from \"std/io\"\n";
    for (what, src, why) in [
        ("spine", spine, "nests 65 levels deep, past the limit of 64"),
        (
            "record",
            record,
            "has more than 65536 parts once its records are written out",
        ),
    ] {
        for cmd in ["check", "emit-wat"] {
            let out = run(cmd, src, &format!("mono{what}"));
            let got = text(&out);
            assert!(
                got.contains(vyrn_codegen::MONO_LIMIT_NEEDLE) && got.contains(why),
                "{what}/{cmd}: expected the instantiation limit ({why}), got:\n{got}"
            );
            assert!(
                got.contains("`f` is declared on line"),
                "{what}/{cmd}: the refusal must name the function and its line, got:\n{got}"
            );
            assert_eq!(
                out.status.code(),
                Some(1),
                "{what}/{cmd}: a refusal exits 1 — got:\n{got}"
            );
        }
    }
}

/// The control: a limit that refused everything would pass the test above.
/// `.copy()` because `x` is borrowed: the array would hold the caller's buffer twice.
#[test]
fn an_ordinary_generic_still_compiles() {
    let src = "fn twice<T>(x: T) -> Array<T> {\n    return [x.copy(), x.copy()]\n}\n\n\
               fn main() -> Int64 {\n    let a = twice(1)\n    let b = twice(\"s\")\n    \
               print(\"\\{a.length}\\{b.length}\")\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let out = run("run", src, "genok");
    assert_eq!(text(&out).trim(), "22", "{}", text(&out));
    assert_eq!(out.status.code(), Some(0));
}

/// A literal's length is a compile-time cost in both backends, so the front end
/// refuses it, and every command that reads a program refuses it too.
#[test]
fn an_array_literal_past_the_limit_is_a_diagnostic_not_a_two_minute_crash() {
    let dir = common::scratch("limits");
    let limit = vyrn_frontend::trap::ARRAY_LIT_LIMIT;
    let n = limit + 1;
    let elems: Vec<String> = (0..n).map(|i| (i % 97).to_string()).collect();
    let src = format!(
        "fn main() -> Int64 {{\n    let xs: Array<Int64> = [{}]\n    \
         print(\"\\{{xs.length}}\")\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n",
        elems.join(", ")
    );
    for cmd in ["check", "run", "emit-wat", "build"] {
        let (out, _) = if cmd == "build" {
            build_wasm(&dir, &src, "biglit")
        } else {
            (run(cmd, &src, "biglit"), Default::default())
        };
        let got = text(&out);
        assert!(
            got.contains(&format!(
                "this array literal has {n} elements, past the limit of {limit}"
            )),
            "{cmd}: expected the literal limit, got:\n{got}"
        );
        assert!(
            got.contains("biglit.vyrn:2:"),
            "{cmd}: the diagnostic must name the file and position, got:\n{got}"
        );
        assert_eq!(
            out.status.code(),
            Some(1),
            "{cmd}: a refusal exits 1 — got:\n{got}"
        );
    }
}

/// The control. It also ties two limits: the largest literal the checker admits
/// must fit in a frame the backend admits, beside the array it becomes.
#[test]
fn an_array_literal_at_the_limit_still_runs() {
    let dir = common::scratch("limits");
    let limit = vyrn_frontend::trap::ARRAY_LIT_LIMIT;
    let elems: Vec<String> = (0..limit).map(|i| (i % 97).to_string()).collect();
    let src = format!(
        "fn main() -> Int64 {{\n    let xs: Array<Int64> = [{}]\n    \
         print(\"\\{{xs.length}}\")\n    return 0\n}}\nimport {{ print }} from \"std/io\"\n",
        elems.join(", ")
    );
    let out = run("run", &src, "litok");
    assert_eq!(text(&out).trim(), limit.to_string(), "{}", text(&out));
    assert_eq!(out.status.code(), Some(0));
    let (build, _) = build_wasm(&dir, &src, "litok");
    assert!(
        build.status.success(),
        "a literal at the limit must still build:\n{}",
        text(&build)
    );
}

/// A frame the shadow stack cannot hold at every allowed depth would build into
/// a module that traps. The refusal names the function: the size is the sum of
/// its own locals, and its author can shrink them.
#[test]
fn a_frame_that_cannot_fit_is_a_diagnostic_not_a_module_that_traps() {
    let dir = common::scratch("limits");
    // Three 4 KB records: past the limit by a whole record, so no rounding decides.
    let src = "type K8 = { a: Int64, b: Int64, c: Int64, d: Int64, e: Int64, f: Int64, \
               g: Int64, h: Int64 }\n\
               type K64 = { a: K8, b: K8, c: K8, d: K8, e: K8, f: K8, g: K8, h: K8 }\n\
               type K512 = { a: K64, b: K64, c: K64, d: K64, e: K64, f: K64, g: K64, h: K64 }\n\n\
               fn mk8(n: Int64) -> K8 {\n    \
               return K8 { a: n, b: n, c: n, d: n, e: n, f: n, g: n, h: n }\n}\n\n\
               fn mk64(n: Int64) -> K64 {\n    let q = mk8(n)\n    \
               return K64 { a: q, b: q, c: q, d: q, e: q, f: q, g: q, h: q }\n}\n\n\
               fn mk512(n: Int64) -> K512 {\n    let q = mk64(n)\n    \
               return K512 { a: q, b: q, c: q, d: q, e: q, f: q, g: q, h: q }\n}\n\n\
               fn wide(n: Int64) -> Int64 {\n    let one = mk512(n)\n    let two = mk512(n + 1)\n    let three = mk512(n + 2)\n    \
               return one.a.a.h - two.b.b.h + three.c.c.h\n}\n\n\
               fn main() -> Int64 {\n    print(\"\\{wide(3)}\")\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let (out, module) = build_wasm(&dir, src, "bigframe");
    let got = text(&out);
    assert!(
        got.contains(vyrn_codegen::FRAME_LIMIT_NEEDLE)
            && got.contains(&format!(
                "past the frame limit of {}",
                vyrn_frontend::trap::FRAME_LIMIT
            )),
        "expected the frame limit, got:\n{got}"
    );
    assert!(
        got.contains("`wide` needs") && got.contains("`wide` is declared on line 19"),
        "the refusal must name the function and its line, got:\n{got}"
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a refusal exits 1 — got:\n{got}"
    );
    assert!(
        !module.exists(),
        "a refused build must not leave a module behind"
    );
}

/// `Array<T, N>` takes any non-negative literal, so its size can pass the address
/// space. The refusal sits at the measurement because a wrapped size misleads
/// every bound downstream: `536870912 * 8` is 2^32, which wraps to zero, and a
/// 4 GiB array would pass the frame limit as needing no stack.
#[test]
fn a_shape_past_the_address_space_is_a_diagnostic_not_a_wrapped_number() {
    let dir = common::scratch("limits");
    let cases = [
        // A parameter, which is where a big fixed array is cheapest to write.
        (
            "hugeparam",
            "fn sum(xs: Array<Int64, 600000000>) -> Int64 {\n    return xs[0]\n}\n\n\
             fn main() -> Int64 {\n    return 0\n}\n",
            "4800000000",
        ),
        // The wrap that lands on zero.
        (
            "wrapstozero",
            "fn sum(xs: Array<Int64, 536870912>) -> Int64 {\n    return xs[0]\n}\n\n\
             fn main() -> Int64 {\n    return 0\n}\n",
            "4294967296",
        ),
        // Nested: each factor is unremarkable, the product is not.
        (
            "hugefield",
            "type Grid = { cells: Array<Array<Int64, 100000>, 100000> }\n\n\
             fn first(g: Grid) -> Int64 {\n    return g.cells[0][0]\n}\n\n\
             fn main() -> Int64 {\n    return 0\n}\n",
            "80000000000",
        ),
    ];
    for (name, src, bytes) in cases {
        let (out, module) = build_wasm(&dir, src, name);
        let got = text(&out);
        assert!(
            got.contains(&format!("needs {bytes} bytes")),
            "{name}: the refusal must state the TRUE size, got:\n{got}"
        );
        assert!(
            got.contains("past the 4294967295 one shape may occupy")
                && got.contains("belongs on the heap as `Array<T>`"),
            "{name}: the refusal must name the limit and the remedy, got:\n{got}"
        );
        assert!(
            got.contains("at line "),
            "{name}: the refusal must carry a source position, got:\n{got}"
        );
        assert_eq!(
            out.status.code(),
            Some(1),
            "{name}: a refusal exits 1:\n{got}"
        );
        assert!(
            !module.exists(),
            "{name}: a refused build left a module behind"
        );
    }
}

/// The control: a compiler that refused every fixed array would pass the test
/// above. Both shapes are too big for a frame but not to describe, so the frame
/// limit must answer, from the checker (`InlineTooLarge`). The local `ys`
/// holds the copy in the frame; the parameter alone is the caller's storage.
#[test]
fn a_shape_under_the_bound_is_still_measured() {
    let dir = common::scratch("limits");
    for (name, n, exact) in [
        // 8 MB, reported to the byte.
        ("undersize", 1_000_000usize, "`sum` needs 8000000 bytes"),
        // 4 GB minus 8, the largest `[N x i64]`.
        ("justunder", 536_870_911, "`sum` needs 4294967288 bytes"),
    ] {
        let src = format!(
            "fn sum(xs: consume Array<Int64, {n}>) -> Int64 {{\n    let mut ys = xs\n    return ys[0]\n}}\n\n\
             fn main() -> Int64 {{\n    return 0\n}}\n"
        );
        let got = text(&build_wasm(&dir, &src, name).0);
        assert!(
            got.contains(vyrn_codegen::FRAME_LIMIT_NEEDLE),
            "{name}: the frame limit is the bound this breaks, got:\n{got}"
        );
        assert!(
            !got.contains("one shape may occupy"),
            "{name}: the layout engine can describe this and must not refuse it, got:\n{got}"
        );
        assert!(got.contains(exact), "{name}: expected {exact}, got:\n{got}");
    }
}

/// A large i18n catalogue or generator output can reach this.
///
/// Ninety distinct literals, because `Module::data` shares identical contents:
/// ninety copies of one string are one 100 KB segment. The control lives in
/// `wasm.rs`, because a build at the limit is an 8 MB module to link.
#[test]
fn statics_past_what_the_module_holds_are_a_diagnostic_not_a_panic() {
    let dir = common::scratch("limits");
    let mut src = String::from("fn main() -> Int64 {\n");
    for i in 0..90 {
        src.push_str(&format!("    print(\"s{i}-{}\")\n", "q".repeat(100_000)));
    }
    src.push_str("    return 0\n}\n");

    let (out, module) = build_wasm(&dir, &src, "bigstatics");
    let got = text(&out);
    assert!(
        got.contains(vyrn_codegen::STATICS_LIMIT_NEEDLE),
        "expected the statics limit, got:\n{got}"
    );
    // The room runs from where the data segments start to the statics limit.
    let room = vyrn_codegen::wasm::STATICS_LIMIT - vyrn_codegen::wasm::DATA_BASE;
    assert!(
        got.contains(&format!("past the statics limit of {room}")),
        "the refusal must name the room a module actually has ({room}), got:\n{got}"
    );
    assert!(
        !got.contains("panicked at"),
        "a limit is a sentence, not a Rust panic:\n{got}"
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a refusal exits 1, like every other one — got:\n{got}"
    );
    assert!(
        !module.exists(),
        "a refused build must not leave a module behind"
    );
}

/// Each limit is one number, and the others derive from it. The relations are
/// asserted, not the values: raising `FRAME_LIMIT` moves the stack with it, and
/// a stack sized by hand fails here.
#[test]
fn every_limit_has_one_source() {
    let dir = common::scratch("limits");
    use vyrn_frontend::trap::{ARRAY_LIT_LIMIT, FRAME_LIMIT, LENGTH_LIMIT, REGION_MAX};
    assert_eq!(
        vyrn_codegen::wasm::DATA_BASE,
        vyrn_codegen::wasm::STACK_BYTES,
        "the data segments start where the stack ends, or a frame push walks into them"
    );
    let runtime = include_str!("../../../../std/runtime.vyrn");
    let refuses = format!("if UInt64(n) > {} {{", u64::from(LENGTH_LIMIT) + 1);
    assert_eq!(
        runtime.matches(&refuses).count(),
        2,
        "`malloc` and `arenaAlloc` trap past the length limit; a bound written by hand          is a limit the passes do not assume"
    );
    assert_eq!(
        ARRAY_LIT_LIMIT * 16,
        FRAME_LIMIT as usize,
        "the literal bound is HALF the frame bound over the width of an Int64 — the \
         other half is for the array the literal becomes, in the same frame"
    );

    // The region bound, in the wording the module interns and the wording a run
    // prints. A copy written by hand shows a different number in one of them.
    let src = "fn main() -> Int64 {\n    region {\n    }\n    return 0\n}\n";
    let msg = format!("error: region nesting exceeds {REGION_MAX}");
    let wat = text(&run("emit-wat", src, "regionsrc"));
    assert!(wat.contains(&msg), "the emitter's wording:\n{wat}");
    let (build, module) = build_wasm(&dir, src, "regionsrc");
    assert!(build.status.success(), "{}", text(&build));
    let bytes = std::fs::read(&module).unwrap();
    assert!(
        bytes.windows(msg.len()).any(|w| w == msg.as_bytes()),
        "the direct backend interns the same wording"
    );
    // The wording a run prints.
    let deep = format!(
        "fn main() -> Int64 {{\n{}    return 0\n{}}}\n",
        "    region {\n".repeat(REGION_MAX as usize + 1),
        "    }\n".repeat(REGION_MAX as usize + 1)
    );
    let out = run("run", &deep, "regiondeep");
    let got = text(&out);
    assert!(got.contains(&msg), "the interpreter's wording:\n{got}");
    assert_eq!(out.status.code(), Some(1));
}

/// `find_manifest` walks up from the working directory on every command, so a
/// `vyrn.json` anywhere above the cwd, corrupt or someone else's, reaches the
/// JSON parser through a file the user never named.
#[test]
fn a_deeply_nested_manifest_above_the_cwd_is_a_diagnostic_not_an_abort() {
    use vyrn_frontend::schema::MAX_JSON_DEPTH;
    let root = std::env::temp_dir().join(format!("vyrn-limits-manifest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("main.vyrn"),
        "fn main() -> Int64 {\n    return 0\n}\n",
    )
    .unwrap();

    let manifest = |depth: usize| {
        format!(
            "{{\"main\":\"main.vyrn\",\"x\":{}{}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        )
    };
    let check_in_sub = || {
        Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .arg("check")
            .arg("main.vyrn")
            .current_dir(&sub)
            .output()
            .unwrap()
    };

    // At the limit the manifest is read. The manifest object is the first level,
    // so the arrays inside it go one less deep.
    std::fs::write(root.join("vyrn.json"), manifest(MAX_JSON_DEPTH - 1)).unwrap();
    let at = check_in_sub();
    assert_eq!(at.status.code(), Some(0), "at the limit:\n{}", text(&at));

    // One level past it, and deep enough to overflow an unbounded parser.
    for depth in [MAX_JSON_DEPTH, 200_000] {
        std::fs::write(root.join("vyrn.json"), manifest(depth)).unwrap();
        let out = check_in_sub();
        let got = text(&out);
        assert_ne!(
            out.status.code(),
            Some(127),
            "depth {depth}: a stack overflow is not a diagnostic:\n{got}"
        );
        assert_eq!(
            out.status.code(),
            Some(2),
            "depth {depth}: an unreadable manifest is a refusal:\n{got}"
        );
        assert!(
            got.contains("vyrn.json"),
            "depth {depth}: the diagnostic must name the file it could not read:\n{got}"
        );
        assert!(
            got.contains(&MAX_JSON_DEPTH.to_string()),
            "depth {depth}: and the limit it hit:\n{got}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A pattern with a backreference backtracks, which takes exponential time in the
/// worst case: a search traps at its step budget instead of running on. The same
/// pattern without the backreference runs on the NFA and answers.
#[test]
fn a_catastrophic_backtracking_pattern_traps_at_its_budget() {
    let src = |pattern: &str| {
        format!(
            "import {{ Regex }} from \"std/regex\"\n\n\
             fn main() -> Int64 {{\n    match Regex.compile(\"{pattern}\") {{\n        \
             Ok(re) => match re.find(\"{}\") {{\n            \
             Some(m) => print(\"found\"),\n            None => print(\"none\"),\n        \
             }},\n        Err(w) => print(w),\n    }}\n    return 0\n}}\n",
            "a".repeat(30)
        )
    };
    let regular = run("run", &src("(a|a)*b"), "btregular");
    assert_eq!(regular.status.code(), Some(0), "{}", text(&regular));
    assert!(text(&regular).contains("none"), "{}", text(&regular));
    let over = run("run", &src("(a|a)*b\\\\1"), "btover");
    let got = text(&over);
    assert!(
        got.contains("a backtracking pattern ran past its step budget of 1030000 steps"),
        "expected the budget trap, got:\n{got}"
    );
    assert_eq!(over.status.code(), Some(1), "a trap exits 1:\n{got}");
}

/// A metric says one thing: a second declaration that differs traps, and so do
/// a counter that falls, buckets out of order and a label whose name the text form
/// does not take.
#[test]
fn a_metric_that_contradicts_itself_traps() {
    for (name, body, says) in [
        (
            "metrictwice",
            "    let a = Counter.of(\"x\", \"one\")\n    let b = Gauge.of(\"x\", \"one\")\n",
            "the metric x is declared twice, each time differently",
        ),
        (
            "metricfalls",
            "    Counter.of(\"x\", \"one\").add(0.0 - 1.0)\n",
            "the counter x cannot fall",
        ),
        (
            "metricbounds",
            "    let h = Histogram.of(\"x\", \"one\", [2.0, 1.0])\n",
            "the bounds of the histogram x do not rise",
        ),
        (
            "metriclabel",
            "    Counter.of(\"x\", \"one\").add(1.0, [\"page name\": \"a\"])\n",
            "`page name` is no name of a label",
        ),
        (
            "metricderived",
            "    Histogram.of(\"x\", \"one\").observe(1.0)\n    Counter.of(\"x_count\", \"two\").add()\n",
            "the metrics x and x_count both write x_count",
        ),
        (
            "metricderivedfirst",
            "    Gauge.of(\"x_bucket\", \"two\").set(1.0)\n    Histogram.of(\"x\", \"one\").observe(1.0)\n",
            "the metrics x_bucket and x both write x_bucket",
        ),
        (
            "metricserver",
            "    Counter.of(\"http_requests_total\", \"one\").add()\n",
            "the name http_requests_total is one of the server's own metrics",
        ),
        (
            "metricserversum",
            "    Gauge.of(\"http_handler_seconds_sum\", \"one\").set(1.0)\n",
            "the name http_handler_seconds_sum is one of the server's own metrics",
        ),
        (
            "metricname",
            "    Gauge.of(\"x\", \"one\").set(1.0, [\"__name__\": \"a\"])\n",
            "`__name__` is no name of a label",
        ),
        (
            "metricle",
            "    Histogram.of(\"x\", \"one\").observe(1.0, [\"le\": \"a\"])\n",
            "the histogram x writes the label `le` itself",
        ),
        (
            "metricnanbound",
            "    let h = Histogram.of(\"x\", \"one\", [0.0 / 0.0])\n",
            "the histogram x has the bound NaN, which is not finite",
        ),
        (
            "metricinfbound",
            "    let h = Histogram.of(\"x\", \"one\", [1.0, 1.0 / 0.0])\n",
            "the histogram x has the bound inf, which is not finite",
        ),
    ] {
        let src = format!(
            "import {{ Counter, Gauge, Histogram }} from \"std/metrics\"\n\nfn main() -> Int64 {{\n{body}    return 0\n}}\n"
        );
        let out = run("run", &src, name);
        assert!(text(&out).contains(says), "{name}: {}", text(&out));
        assert_eq!(out.status.code(), Some(1), "{name}");
    }
}

/// Each type stays small and each function calls the next with 41 new ones, so
/// only the count of copies, 41^3, passes a limit.
#[test]
fn a_function_with_too_many_copies_is_refused_by_check_and_by_the_backends() {
    let mut src = String::new();
    for t in 0..41 {
        src += &format!("type T{t}<T> = {{ a: T }}\n");
    }
    for f in 0..3 {
        src += &format!("fn f{f}<T>(x: T) -> Int64 {{\n    let mut n = 0\n");
        for t in 0..41 {
            src += &format!("    n += f{}(T{t} {{ a: x.copy() }})\n", f + 1);
        }
        src += "    return n\n}\n";
    }
    src += "fn f3<T>(x: T) -> Int64 {\n    return 1\n}\n\
            fn main() -> Int64 {\n    return f0(1)\n}\n";
    let line = src.lines().position(|l| l.starts_with("fn f3")).unwrap() + 1;
    for cmd in ["check", "emit-wat"] {
        let out = run(cmd, &src, "monocopies");
        let got = text(&out);
        for part in [
            vyrn_codegen::MONO_LIMIT_NEEDLE.to_string(),
            format!(
                "`f3` needs more than {} copies",
                vyrn_codegen::MONO_COPIES_LIMIT
            ),
            format!("`f3` is declared on line {line}"),
        ] {
            assert!(got.contains(&part), "{cmd}: expected {part}, got:\n{got}");
        }
        assert_eq!(out.status.code(), Some(1), "{cmd}: got:\n{got}");
    }
}
