//! Fails when a compiler phase allocates faster than its input grows.
//!
//! Each shape is a program generated at `N` and at `4N` items and built to
//! wasm on one thread under `VYRN_BUILD_PROFILE=allocs`. A phase that is
//! linear in the program makes 4 times the allocations and requests 4 times the
//! bytes at `4N`. A fixed cost lowers the ratio and nothing linear raises it.
//! The limit is 4.6, growth of exponent 1.10, so 15 percent over linear. The
//! counts of a linear phase repeat to 1 percent, so the margin is for the
//! growth that is not linear. An `n log n` phase is at 4.8 from 1000 to 4000
//! items and fails; a quadratic one is at 16.
//!
//! Bytes matter as much as counts. A pass that rebuilds a table of the whole
//! body for each of its `n` names makes `log n` allocations per rebuild but
//! requests `n` bytes: the revert of 80cae5be9 (`core_alias` and its
//! siblings) leaves the count of `codegen: bodies` at 1.6 times for the shape
//! `many locals`, and the bytes at 13.8 times.
//!
//! Rows count as allocations do: the core rows the phase's walks visit
//! (`vyrn_frontend::prof::visit`). A pass that rescans the body for each of
//! its `n` names allocates nothing for the scan but visits `n` rows each
//! time, and its time grows with them. Time itself would flake.
//!
//! This test sees what `scripts/check-allocs.sh` cannot: that script compares
//! the examples, and a pass that is quadratic in a shape none of them has
//! stays inside its threshold.
//!
//!   cargo test --release -p vyrn-cli --features allocs --test compiler_scaling -- --ignored

#![cfg(feature = "allocs")]

mod common;
use common::*;
use std::fmt::Write;

const SMALL: usize = 1000;
const LIMIT: f64 = 4.6;
/// Added to the limit, so a phase of a few dozen allocations or rows or a few
/// KiB is not a ratio: one extra table is no growth.
const TINY_COUNT: f64 = 64.0;
const TINY_BYTES: f64 = 65536.0;

/// Phases that are superlinear today, as `(shape, phase, most, cause)`: each
/// grows at most `most` times. The test fails when one stops being
/// superlinear, so a fix removes its row.
const KNOWN: &[(&str, &str, f64, &str)] = &[
    (
        "ordered parameters",
        "vcgen",
        40.0,
        "a proof reads the pairs of parameters once for each check, up to bodyproof::WORK",
    ),
    (
        "ordered parameters",
        "codegen: checks",
        8.0,
        "each walk of the body holds the pairs of parameters",
    ),
    (
        "checks that stay",
        "elide: summaries",
        18.0,
        "facts::State::prover indexes every fact of the state for each check",
    ),
];

/// A union `T` of `n` records `V0`, `V1`, .. that are each `record`.
fn union(n: usize, record: &str) -> String {
    let cases: Vec<String> = (0..n).map(|i| format!("V{i}")).collect();
    let mut s: String = (cases.iter())
        .map(|c| format!("type {c} = {record}\n"))
        .collect();
    writeln!(s, "type T = {}", cases.join(" | ")).unwrap();
    s
}

/// The programs of one size. Each reaches every item from `main`.
fn shapes(n: usize) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();

    // Many functions: a binary tree of calls, so every function is reachable
    // and the call chain is `log n` deep.
    let mut s = String::new();
    for i in 0..n {
        let kids: String = [2 * i + 1, 2 * i + 2]
            .iter()
            .filter(|&&k| k < n)
            .map(|k| format!(" + f{k}(x)"))
            .collect();
        writeln!(s, "fn f{i}(x: Int64) -> Int64 {{ return x + {i}{kids} }}").unwrap();
    }
    s.push_str("fn main() -> Int64 { return f0(1) }\n");
    out.push(("many functions", s));

    // A chain of calls as deep as the program is long.
    let mut s = String::from("fn f0(xs: Array<Int64>) -> Int64 { return xs.length }\n");
    for i in 1..n {
        writeln!(
            s,
            "fn f{i}(xs: Array<Int64>) -> Int64 {{ return f{}(xs) + 1 }}",
            i - 1
        )
        .unwrap();
    }
    writeln!(s, "fn main() -> Int64 {{ return f{}([1, 2]) }}", n - 1).unwrap();
    out.push(("deep calls", s));

    // One long body: `n` statements in `main`.
    let mut s = String::from("fn main() -> Int64 {\n    let mut s: Int64 = 0\n");
    for i in 0..n {
        writeln!(s, "    s = s + {i}").unwrap();
    }
    s.push_str("    return s\n}\n");
    out.push(("one long body", s));

    // Many locals, each read once in one body.
    let mut s = String::from("fn main() -> Int64 {\n    let mut s: Int64 = 0\n");
    for i in 0..n {
        writeln!(s, "    let a{i}: Int64 = {i} * 3").unwrap();
    }
    for i in 0..n {
        writeln!(s, "    s = s + a{i}").unwrap();
    }
    s.push_str("    return s\n}\n");
    out.push(("many locals", s));

    // A long `match`: one union of `n` cases, one arm each.
    let mut s = union(n, "{}");
    s.push_str("fn pick(t: T) -> Int64 {\n    return match t {\n");
    for i in 0..n {
        writeln!(s, "        V{i} => {i},").unwrap();
    }
    s.push_str("    }\n}\nfn main() -> Int64 { return pick(V0) }\n");
    out.push(("long match", s));

    // A match over a union of `n` records that each carry a String,
    // `n` arms that each bind it.
    let mut s = union(n, "{ value: String }");
    s.push_str(
        "fn pick(t: T) -> Int64 {
    return match t {
",
    );
    for i in 0..n {
        writeln!(s, "        V{i}(s) => s.byteLength + {i},").unwrap();
    }
    s.push_str(
        "    }
}
fn main() -> Int64 { return pick(V0(\"a\")) }
",
    );
    out.push(("payload match", s));

    // Many generic instances: one generic function at `n` record types.
    let mut s = String::from("fn id<T>(x: T) -> T {\n    return x.copy()\n}\n");
    for i in 0..n {
        writeln!(s, "type R{i} = {{ v: Int64 }}").unwrap();
    }
    s.push_str("fn main() -> Int64 {\n    let mut s: Int64 = 0\n");
    for i in 0..n {
        writeln!(s, "    s = s + id(R{i} {{ v: {i} }}).v").unwrap();
    }
    s.push_str("    return s\n}\n");
    out.push(("many generic instances", s));

    // Many private helpers whose facts are summaries: a binary tree of calls,
    // each leaf sorting, so every summary is solved and the root's is read.
    let mut s = String::from("import { Asc, sort, lowerBound } from \"std/sorting\"\n");
    for i in 0..n {
        let ret = |k: usize| format!("return h{k}(xs, c)");
        let body = match (2 * i + 1 < n, 2 * i + 2 < n) {
            (true, true) => format!("if c {{ {} }}\n    {}", ret(2 * i + 1), ret(2 * i + 2)),
            (true, false) => ret(2 * i + 1),
            _ => "return sort<Asc<Int64>>(xs)".to_string(),
        };
        let head = format!("fn h{i}(xs: consume Array<Int64>, c: Bool) -> Array<Int64>");
        writeln!(s, "{head} {{\n    {body}\n}}").unwrap();
    }
    s.push_str("fn main() -> Int64 {\n    return lowerBound<Asc<Int64>>(h0([3, 1], true), 2)\n}\n");
    out.push(("many summarized helpers", s));

    // One rule of a written parser: `n / 4` alternatives in one body, each
    // an `if` on two flags, so every branch has the earlier alternatives'
    // temporaries in scope. A lexeme is a record, so its `Option` is a
    // layout the emitter places.
    let mut s = String::from(
        "type P = { pos: Int64, stop: Int64, refused: Bool }
type Lexeme = { text: String, start: Int64 }
fn lit(text: String, p: modify P) -> Option<Lexeme> {
    if p.pos < p.stop && text[p.pos] == 'a' {
        p.pos = p.pos + 1
        return Some(Lexeme { text: \"a\", start: p.pos - 1 })
    }
    return None
}
fn refuse(p: modify P) -> Bool {
    p.refused = true
    return false
}
fn rule(text: String, p: modify P) -> Option<Lexeme> {
    let mut kept: Option<Lexeme> = None
    let mut done = false
",
    );
    for i in 0..n / 4 {
        s.push_str("    if !done && !p.refused {\n");
        match i % 2 {
            0 => s.push_str(
                "        if let Some(v) = lit(text, p) {
            kept = Some(v)
            done = true
        }
",
            ),
            _ => writeln!(
                s,
                "        let a{i} = p.pos + 1 <= p.stop && text[p.pos] == '*'
        let mut b{i} = a{i}
        if b{i} {{
            b{i} = refuse(p)
        }}
        done = b{i}"
            )
            .unwrap(),
        }
        s.push_str("    }\n");
    }
    s.push_str(
        "    if !done {
        return None
    }
    return kept
}
fn main() -> Int64 {
    let mut p = P { pos: 0, stop: 1, refused: false }
    if let Some(l) = rule(\"a\", p) {
        return l.start
    }
    return 1
}
",
    );
    out.push(("one written rule", s));

    // A long `if` chain that is no parser: `n / 4` tests of a parameter, each
    // binding a name and indexing by it, so each test leaves its condition
    // behind for the rest of the body.
    let mut s = String::from(
        "fn chain(k: Int64, xs: Array<Int64>) -> Int64 {
    let mut s: Int64 = 0
",
    );
    for i in 0..n / 4 {
        writeln!(
            s,
            "    if k == {i} {{
        let j{i} = k - {i}
        if j{i} < xs.length {{
            s = s + xs[j{i}]
        }}
    }}"
        )
        .unwrap();
    }
    s.push_str(
        "    return s
}
fn main() -> Int64 {
    let xs: Array<Int64> = [1, 2, 3]
    return chain(1, xs)
}
",
    );
    out.push(("long if chain", s));

    // A user `match` of `n / 4` records, each arm indexing by its
    // binder.
    let mut s = union(n / 4, "{ value: Int64 }");
    s.push_str(
        "fn pick(t: T, xs: Array<Int64>) -> Int64 {
    let mut s: Int64 = 0
    match t {
",
    );
    for i in 0..n / 4 {
        writeln!(
            s,
            "        V{i}(k) => {{
            if k >= 0 && k < xs.length {{
                s = s + xs[k] * {i}
            }}
        }}"
        )
        .unwrap();
    }
    s.push_str(
        "    }
    return s
}
fn main() -> Int64 {
    let xs: Array<Int64> = [1, 2, 3]
    return pick(V0(1), xs)
}
",
    );
    out.push(("match of checks", s));

    // `n / 4` blocks in one body, each binding a `String` that one edge of an
    // `if` consumes and a counter a `while` walks, so no fact outlives its
    // block. A kernel state sized to every name the body declares grows
    // quadratically here.
    let mut s = String::from(
        "fn take(v: consume String) -> Int64 {
    drop v
    return 0
}
fn f(flag: Bool) -> Int64 {
    let mut acc = 0
",
    );
    for k in 0..n / 4 {
        writeln!(
            s,
            "    if flag {{
        let s{k} = \"ab\" + \"cd\"
        if flag {{
            acc = acc + take(consume s{k})
        }} else {{
            acc = acc + s{k}.byteLength
        }}
        let mut i{k} = 0
        while i{k} < 2 {{
            acc = acc + i{k}
            i{k} = i{k} + 1
        }}
    }}"
        )
        .unwrap();
    }
    s.push_str(
        "    return acc
}
fn main() -> Int64 {
    return f(true)
}
",
    );
    out.push(("blocks of copies", s));

    // Many calls of a built-in generic method: `n` on a local, and `n` on the
    // parameter of a generic function.
    let calls = |recv: &str| format!("    {recv}.clear()\n").repeat(n);
    let s = format!(
        "fn g<T>(xs: consume Array<T>) -> Int64 {{
    let mut v = xs
{}    return v.length
}}
fn main() -> Int64 {{
    let mut w: Array<UInt8> = []
{}    let e: Array<Int64> = []
    return w.length + g(e)
}}
",
        calls("v"),
        calls("w")
    );
    out.push(("many method calls", s));

    // A `match` on a number and one on a text, `n` arms each, and an `else if`
    // chain of `n` tests: each arm is a branch inside the one before it.
    let arms = |arm: &dyn Fn(usize) -> String| -> String { (0..n).map(arm).collect() };
    let s = format!(
        "fn f(x: Int64) -> Int64 {{\n    return match x {{\n{}        _ => 0,\n    }}\n}}\n\
         fn main() -> Int64 {{ return f(3) }}\n",
        arms(&|i| format!("        {i} => {},\n", i + 1))
    );
    out.push(("match on numbers", s));
    let s = format!(
        "fn f(x: String) -> Int64 {{\n    return match x {{\n{}        _ => 0,\n    }}\n}}\n\
         fn main() -> Int64 {{ return f(\"k3\") }}\n",
        arms(&|i| format!("        \"k{i}\" => {i},\n"))
    );
    out.push(("match on texts", s));
    let s = format!(
        "fn f(x: Int64) -> Int64 {{\n    {}{{ return 0 }}\n}}\n\
         fn main() -> Int64 {{ return f(3) }}\n",
        arms(&|i| format!("if x == {} {{ return {i} }} else ", 3 * i))
    );
    out.push(("else if chain", s));

    // `String` locals that each early return after them releases. The releases
    // are the square of the locals, so the locals are the root of `n`.
    let root = n.isqrt();
    let mut s = String::from("fn f(a: String, k: Int64) -> Int64 {\n    let mut t = 0\n");
    for i in 0..2 * root {
        writeln!(
            s,
            "    let s{i} = a + \"{i}\"\n    if k == {i} {{ return {i} }}\n    t = t + s{i}.byteLength"
        )
        .unwrap();
    }
    s.push_str("    return t\n}\nfn main() -> Int64 { return f(\"a\", 0) }\n");
    out.push(("early returns past strings", s));

    // Parameters that guards put in order, then an index by each. The facts
    // are the pairs of parameters, so these are the root of `n` too.
    let params: String = (0..root).map(|i| format!(", k{i}: Int64")).collect();
    let mut s = format!("fn f(xs: Array<Int64>{params}) -> Int64 {{\n    let mut s = 0\n");
    s.push_str("    if k0 < 0 { return 0 }\n");
    for i in 1..root {
        writeln!(s, "    if k{i} < k{} {{ return {i} }}", i - 1).unwrap();
    }
    writeln!(s, "    if k{} >= xs.length {{ return 0 }}", root - 1).unwrap();
    for i in 0..root {
        writeln!(s, "    s = s + xs[k{i}]").unwrap();
    }
    let zeros = ", 0".repeat(root);
    write!(
        s,
        "    return s\n}}\nfn main() -> Int64 {{ return f([1, 2]{zeros}) }}\n"
    )
    .unwrap();
    out.push(("ordered parameters", s));

    // Index checks that no fact proves, one after the other.
    let mut s = String::from("fn f(xs: Array<Int64>, k: Int64) -> Int64 {\n    let mut s = 0\n");
    for i in 0..n / 4 {
        writeln!(s, "    s = s + xs[k + {i}]").unwrap();
    }
    s.push_str("    return s\n}\nfn main() -> Int64 { return f([1, 2], 0) }\n");
    out.push(("checks that stay", s));

    // Loops inside each other, each bound checked by the innermost body. Each loop is a round of
    // the one around it, and the proof reads each loop's counter at each, so these are the
    // fourth root of `n`.
    let deep = (1.5 * (n as f64).powf(0.25)) as usize;
    let mut s = String::from("fn f(xs: Array<Int64>) -> Int64 {\n    let mut s = 0\n");
    for i in 0..deep {
        writeln!(s, "let mut i{i} = 0\nwhile i{i} < xs.length {{").unwrap();
    }
    for i in 0..deep {
        writeln!(s, "s = s + xs[i{i}]").unwrap();
    }
    for i in (0..deep).rev() {
        writeln!(s, "i{i} = i{i} + 1\n}}").unwrap();
    }
    s.push_str("    return s\n}\nfn main() -> Int64 { return f([1, 2]) }\n");
    out.push(("loops inside each other", s));

    // A union of `n` texts, each used once.
    let texts: Vec<String> = (0..n).map(|i| format!("\"key{i}\"")).collect();
    let mut s = format!(
        "type T = {}\nfn f(t: T) -> Int64 {{ return t.byteLength }}\n\
         fn main() -> Int64 {{\n    let mut s = 0\n",
        texts.join(" | ")
    );
    for t in &texts {
        writeln!(s, "    s = s + f({t})").unwrap();
    }
    s.push_str("    return s\n}\n");
    out.push(("a union of texts", s));
    out
}

#[test]
#[ignore = "builds forty generated programs on one thread; named in the gate list"]
fn no_phase_allocates_faster_than_its_input() {
    let dir = scratch("scaling");
    let cache = scratch("scaling-gen");
    let build = |n: usize| -> Vec<(&'static str, Vec<(String, u64, u64, u64)>)> {
        shapes(n)
            .into_iter()
            .map(|(name, src)| {
                let file = dir.join(format!("{}-{n}.vyrn", name.replace(' ', "-")));
                std::fs::write(&file, src).unwrap();
                let wasm = dir.join("out.wasm");
                let args = [
                    "build",
                    "--target",
                    "wasm",
                    file.to_str().unwrap(),
                    "-o",
                    wasm.to_str().unwrap(),
                ];
                (name, alloc_phases(&args, &dir, &cache))
            })
            .collect()
    };
    let (small, large) = (build(SMALL), build(4 * SMALL));

    let mut failures = Vec::new();
    for ((name, a), (_, b)) in small.iter().zip(&large) {
        for (phase, allocs, bytes, rows) in b {
            let (a_allocs, a_bytes, a_rows) = a
                .iter()
                .find(|p| p.0 == *phase)
                .map_or((0, 0, 0), |p| (p.1, p.2, p.3));
            let over = |limit: f64| {
                let over =
                    |big: u64, little: u64, tiny: f64| big as f64 > limit * little as f64 + tiny;
                over(*allocs, a_allocs, TINY_COUNT)
                    || over(*bytes, a_bytes, TINY_BYTES)
                    || over(*rows, a_rows, TINY_COUNT)
            };
            let grew = over(LIMIT);
            let known = (KNOWN.iter()).find(|k| (k.0, k.1) == (*name, phase.as_str()));
            let report = format!(
                "{name}: phase `{phase}`: allocations {a_allocs} to {allocs}, bytes {a_bytes} to {bytes}, rows {a_rows} to {rows}, from {SMALL} to {} items (limit {LIMIT} times)",
                4 * SMALL
            );
            match (grew, known) {
                (true, None) => failures.push(report),
                (true, Some(k)) if over(k.2) => {
                    failures.push(format!("{report}; KNOWN allows {} times", k.2));
                }
                (false, Some(_)) => failures.push(format!(
                    "{report}; it is no longer superlinear, so remove its row from KNOWN"
                )),
                _ => {}
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a phase grew faster than its input
{}",
        failures.join(
            "
"
        )
    );
}
