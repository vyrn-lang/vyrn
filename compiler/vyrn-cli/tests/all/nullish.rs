//! `??`, handle-or-default. The parser desugars it to a `match` over
//! `Pattern::Success` and `Pattern::Failure`, which source cannot spell, so drops,
//! ownership, validation and short-circuiting are inherited. These tests pin what a
//! desugar can still get wrong: the shape, the precedence, and the arm not taken. The
//! three-engine parity case is in `parity.rs`.

use std::path::PathBuf;
use std::process::Command;

use crate::common;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

fn norm(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// Writes `src` as `name.vyrn` in a scratch directory the returned guard owns.
fn write(name: &str, src: &str) -> (common::Scratch, PathBuf) {
    let dir = common::scratch("nullish");
    let path = dir.join(format!("{name}.vyrn"));
    std::fs::write(&path, src).unwrap();
    (dir, path)
}

/// The sums under test, plus `loud`, whose call is observable.
const PRELUDE: &str = "\
fn half(n: Int64) -> Option<Int64> {
    if n % 2 == 0 {
        return Some(n / 2)
    }
    return None
}

fn toNum(s: String) -> Result<Int64, String> {
    if s == \"one\" {
        return Ok(1)
    }
    return Err(\"bad: \" + s)
}

fn flag(b: Bool) -> Option<Bool> {
    return Some(b)
}

fn loud(n: Int64) -> Int64 {
    print(\"loud\")
    return n
}
import { print } from \"std/io\"\n";

/// Runs `PRELUDE` plus a `main` printing each expression, and returns stdout.
fn prints(name: &str, exprs: &[&str]) -> String {
    let body: String = exprs.iter().map(|e| format!("    print({e})\n")).collect();
    let src = format!("{PRELUDE}\nfn main() -> Int64 {{\n{body}    return 0\n}}\n");
    let (_dir, path) = write(name, &src);
    let out = vyrn().arg("run").arg(&path).output().expect("vyrn run");
    assert!(
        out.status.success(),
        "{name} did not run:\n{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
    norm(&out.stdout)
}

/// `Failure`'s binder is read by nothing, so the error payload never reaches stdout.
#[test]
fn nullish_unwraps_a_result_and_discards_the_error() {
    let out = prints("res", &["toNum(\"one\") ?? -1", "toNum(\"two\") ?? -1"]);
    assert_eq!(out, "1\n-1\n");
    assert!(
        !out.contains("bad:"),
        "the error payload leaked into stdout: {out}"
    );
}

/// `??` yields an unwrapped `T`, so the left grouping would apply `??` to a non-sum
/// and the checker would refuse it.
#[test]
fn nullish_chains_right_associatively() {
    assert_eq!(
        prints(
            "chain",
            &["half(7) ?? half(4) ?? -1", "half(7) ?? half(3) ?? -1"]
        ),
        "2\n-1\n"
    );
}

/// Each case gives a different answer under the other grouping.
#[test]
fn nullish_binds_tighter_than_the_logical_operators() {
    assert_eq!(
        prints(
            "logic",
            &[
                "flag(true) ?? true && false",
                "flag(false) ?? false || true"
            ]
        ),
        "false\ntrue\n"
    );
}

#[test]
fn nullish_binds_tighter_than_comparison_and_looser_than_arithmetic() {
    // Both readings type-check on a `Bool` option, so only the parse decides:
    //   (flag(false) ?? true) == false  ->  false == false  ->  true
    //    flag(false) ?? (true == false) ->  Some(false)     ->  false
    assert_eq!(
        prints("cmp_bool", &["flag(false) ?? true == false"]),
        "true\n"
    );

    // The spelling a reader writes: default it, then compare.
    assert_eq!(prints("cmp_int", &["half(7) ?? 0 == 5"]), "false\n");
    assert_eq!(prints("cmp_some", &["half(10) ?? 0 == 5"]), "true\n");

    // The right-hand side is the fallback value, so it takes its arithmetic with it.
    assert_eq!(prints("arith_none", &["half(7) ?? 1 + 1"]), "2\n");
    assert_eq!(prints("arith_some", &["half(10) ?? 1 + 1"]), "5\n");
}

/// `loud` prints, so a lost short-circuit is visible rather than merely slow.
#[test]
fn the_right_hand_side_is_not_evaluated_when_the_left_succeeds() {
    assert_eq!(prints("lazy_ok", &["half(10) ?? loud(-1)"]), "5\n");
    assert_eq!(prints("lazy_none", &["half(7) ?? loud(-1)"]), "loud\n-1\n");
}

/// Maximal munch costs nothing: two postfix `?` would need a nested sum, which the
/// checker refuses.
#[test]
fn double_question_is_one_token_even_unspaced() {
    assert_eq!(prints("munch", &["half(7)??-1"]), "-1\n");
}

/// The two spellings compile to the same module, byte for byte, so the desugar adds
/// or drops no release.
#[test]
fn the_desugar_is_the_match_it_desugars_to() {
    let module = |name: &str, expr: &str| -> String {
        let src =
            format!("{PRELUDE}\nfn main() -> Int64 {{\n    let n = {expr}\n    return n\n}}\n");
        let (_dir, path) = write(name, &src);
        let out = vyrn()
            .arg("emit-wat")
            .arg(&path)
            .output()
            .expect("vyrn emit-wat");
        assert!(out.status.success(), "{name}: {}", norm(&out.stderr));
        norm(&out.stdout)
    };
    assert_eq!(
        module("sugar", "toNum(\"two\") ?? -1"),
        module("hand", "match toNum(\"two\") { Ok(v) => v, Err(e) => -1 }"),
        "`??` must be the `match` a user would write, and nothing else"
    );
}

/// Runs `src` under the leak check and returns what it prints, line by line.
fn leak_free(name: &str, src: &str) -> Vec<String> {
    let (_dir, path) = write(name, src);
    let out = (vyrn().arg("run").arg(&path))
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = norm(&out.stderr);
    assert_eq!((out.status.code(), err.as_str()), (Some(0), ""), "{name}");
    norm(&out.stdout).lines().map(str::to_string).collect()
}

/// Each value a default makes is released once: in a loop, a condition, a nested
/// `??`, an early exit, and with a `release` of its own.
#[test]
fn a_made_default_lives_while_it_is_read_and_is_released_once() {
    let src = r#"import { print } from "std/io"
type Door = { name: String }
impl Owned for Door {
    fn release(consume self) -> Unit { print("close \{self.name}") }
}
type R = { tags: Array<String>, by: Map<String, Array<String>> }
type Deep = { r: Option<R>, n: Int64 }
fn made(i: Int64) -> Array<String> { return ["m\{i}", "n\{i}"] }
fn total(xs: Array<String>) -> Int64 { let mut n = 0
 for x in xs { n += x.byteLength }
 return n }
fn nest(m: Map<String, Array<String>>, a: String, b: String, i: Int64) -> Int64 {
    return total(m[a] ?? (m[b] ?? made(i)))
}
fn conds(m: Map<String, Array<String>>, a: String) -> Int64 {
    let mut i = 0
    while i < (m[a] ?? made(i)).length + 1 { i += 1 }
    if i > 0 && (m[a] ?? made(i)).length > 1 { i += 10 }
    if i > 100 || (m[a] ?? made(i))[0].byteLength > 1 { i += 100 }
    return i
}
fn whole<T>(m: Map<String, Array<T>>, k: String) -> Int64 { return (m[k] ?? []).length }
fn early(m: Map<String, Array<String>>, k: String) -> Int64 {
    for i in 0..5 {
        let xs = m[k] ?? made(i)
        if i == 1 { continue }
        if xs[0] == "m2" { return xs.length + i }
        if i == 3 { break }
    }
    return 0
}
fn rec(d: Deep) -> Int64 {
    let r = d.r ?? R { tags: ["t\{d.n}"], by: [:] }
    let ys = r.by["x"] ?? r.tags
    return ys.length + r.tags.length
}
fn door(ds: Map<String, Door>, k: String) -> Int64 {
    print("in \{k}")
    let n = (ds[k] ?? Door { name: "spare \{k}" }).name.byteLength
    print("out \{k}")
    return n
}
fn main() -> Int64 {
    let mut m: Map<String, Array<String>> = [:]
    m["k"] = ["x1", "y2", "z\{3}"]
    print(nest(m, "k", "q", 1))
    print(nest(m, "q", "k", 1))
    print(nest(m, "q", "r", 12))
    print(conds(m, "k"))
    print(conds(m, "q"))
    print(whole(m, "k") + whole(m, "q"))
    print(early(m, "k"))
    print(early(m, "q"))
    print(rec(Deep { r: None, n: 1 }))
    print(rec(Deep { r: Some(R { tags: ["a\{1}"], by: ["x": ["p\{1}", "q"]] }), n: 1 }))
    let mut ds: Map<String, Door> = [:]
    ds["a"] = Door { name: "a\{1}" }
    print(door(ds, "a"))
    print(door(ds, "b"))
    for k in ["k", "q"] {
        for i in 0..2 { print((m[k] ?? made(i))[0] + "\{total(m[k] ?? made(i))}") }
        let ys = [(m[k] ?? made(7)).length, (m[k] ?? []).length]
        print(ys[0] + ys[1])
    }
    return 0
}
"#;
    let want = "6 | 6 | 6 | 114 | 113 | 3 | 0 | 4 | 2 | 3 | in a | out a | 2 | in b | close spare b | out b | 7 | x16 | x16 | 6 | m04 | m14 | 2 | close a1";
    assert_eq!(leak_free("joins1", src).join(" | "), want);
}

/// The same for `if`, `match`, `?` inside the made side, module state, a lambda
/// and recursion.
#[test]
fn a_join_of_a_borrow_and_a_made_value_is_a_borrow_in_every_form() {
    let src = r#"import { print } from "std/io"
type P = { a: String, tags: Array<String> }
type Shape = Dot | Named
type Dot = { n: Int64 }
type Named = { p: P }
type Tree = { kids: Array<Tree>, name: String }
let names: Map<String, Array<String>> = ["g": ["glob"]]
let mut state: Array<P> = []
fn mk(i: Int64) -> P { return P { a: "a\{i}", tags: ["t\{i}"] } }
fn iff(p: P, c: Bool, own: consume P) -> Int64 {
    let q = if c { p } else { own }
    let r = if c { mk(3) } else { p }
    let s = if c { p.a } else { "x" + p.a }
    print(q.a + r.a + s)
    return own.tags.length + q.tags.length
}
fn m1(s: Shape) -> Int64 {
    let p = match s { Named(p) => p, Dot(n) => mk(n) }
    for i in 0..3 {
        let t = match i { 0 => p.a, 1 => p.a + "\{i}", _ => "lit" }
        print(t)
    }
    return p.tags.length
}
fn q1(m: Map<String, Array<String>>, o: Option<Int64>) -> Option<Int64> {
    let xs = m["k"] ?? ["d\{1}"]
    let v = o?
    return Some(v + xs.length)
}
fn q2(m: Map<String, Array<String>>, o: Option<Int64>) -> Option<Int64> {
    return Some((m["k"] ?? ["d\{o?}"]).length + o?)
}
fn wl(m: Map<String, Array<Option<String>>>) -> Int64 {
    let mut i = 0
    while let Some(s) = (m["k"] ?? [Some("e\{i}"), None])[i] { print(s)
        i += 1 }
    if let Some(s) = (m["z"] ?? [Some("e\{i}")])[0] { print(s) }
    return i
}
fn glob(k: String) -> Int64 {
    let xs = names[k] ?? ["u\{1}", "v"]
    return xs.length
}
fn first() -> String { return (if state.length > 0 { state[0] } else { mk(9) }).a.copy() }
fn cl(m: Map<String, Array<String>>) -> Int64 {
    let xs = m["k"] ?? ["c\{1}", "d"]

    return xs[0].byteLength + [1, 2].map(i -> xs.length * i + (m["z"] ?? ["q\{i}"]).length).fold(0, (a, b) -> a + b)
}
fn deep(t: Tree, d: Int64) -> Int64 {
    let k = if t.kids.length > 0 { t.kids[0] } else { Tree { kids: [], name: "n\{d}" } }
    if d == 0 { return k.name.byteLength }
    return deep(k, d - 1)
}
fn rows(m: Map<String, Map<String, Array<Int64>>>) -> Int64 {
    let mut n = 0
    for x in (m["a"] ?? [:])["b"] ?? [1, 2, 3] { n += x }
    for x in (m["z"] ?? ["b": [5]])["b"] ?? [1, 2, 3] { n += x }
    return n
}
fn main() -> Int64 {
    print(iff(mk(1), true, mk(2)))
    print(iff(mk(1), false, mk(2)))
    print(m1(Dot(4)))
    print(m1(Named(mk(5))))
    let mut m: Map<String, Array<String>> = [:]
    print(q1(m, None) ?? -1)
    print(q1(m, Some(4)) ?? -1)
    print(q2(m, None) ?? -1)
    print(q2(m, Some(4)) ?? -1)
    print(cl(m))
    m["k"] = ["k\{1}", "l"]
    print(q1(m, None) ?? -1)
    print(q2(m, Some(4)) ?? -1)
    print(cl(m))
    print(wl([:]))
    print(glob("g") + glob("h"))
    print(first())
    state.push(mk(8))
    print(first())
    print(deep(Tree { kids: [Tree { kids: [], name: "z" }], name: "y\{1}" }, 0))
    print(deep(Tree { kids: [Tree { kids: [], name: "z" }], name: "y\{1}" }, 3))
    print(rows([:]))
    print(rows(["a": ["b": [7]]]))
    return 0
}
"#;
    let want = "a1a3a1 | 2 | a2a1xa1 | 2 | a4 | a41 | lit | 1 | a5 | a51 | lit | 1 | -1 | 5 | -1 | 5 | 10 | -1 | 6 | 10 | e0 | e1 | 1 | 3 | a9 | a8 | 1 | 2 | 11 | 12";
    assert_eq!(leak_free("joins2", src).join(" | "), want);
}

/// A loop variable and a capture lend themselves to the join.
#[test]
fn a_join_of_a_loop_variable_or_a_capture_is_a_borrow() {
    let src = r#"import { print } from "std/io"
type P = { a: String, t: Array<String> }
fn e(ps: Array<P>, c: Bool) -> Int64 {
    let mut n = 0
    for p in ps { let q = if n > 2 { p } else { P { a: "x\{n}", t: [] } }
        n += q.a.byteLength
        let f = ps.map(r -> (if r.a == "x" { r } else { p }).a.byteLength)
        n += f[0]
        let g = ps.map(r -> (if r.a == "x" { r } else { P { a: "long\{n}", t: [] } }).a.byteLength)
        n += g[0]
    }
    return n
}
fn main() -> Int64 { print(e([P { a: "abc\{1}", t: ["z\{1}"] }, P { a: "x", t: ["z\{1}"] }], true))
 return 0 }
"#;
    let want = "19";
    assert_eq!(leak_free("joins3", src).join(" | "), want);
}

/// A `match` whose result reads a part of a payload does not take its value, so
/// the payload lives while the result is read, and the frame releases it once.
#[test]
fn a_payload_read_after_its_match_is_not_freed_by_it() {
    let src = r#"import { print } from "std/io"
type P = { a: String, t: Array<String> }
type W = Box | Two | Nope
type Box = { p: P, s: String }
type Two = { l: P, r: P }
type Nope = {}
fn big(i: Int64, s: String) -> String { return "\{s}\{s}\{s}\{s}\{s}\{s}\{s}\{s}\{i}" }
fn mk(i: Int64) -> W { return if i == 1 { Box { p: P { a: big(i, "a"), t: [big(i, "t")] }, s: big(i, "s") } } else { if i == 2 { Two { l: P { a: big(i, "l"), t: [big(i, "m")] }, r: P { a: big(i, "r"), t: [] } } } else { Nope } } }
fn noise(i: Int64) -> Int64 { let x = [big(i, "z"), big(i, "z"), big(i, "z"), big(i, "z")]
    return x.length }
fn eat(p: consume P) -> Int64 { return p.t.length }
fn a(i: Int64) -> String { let r = match mk(i) { Box(p, s) => s, Two(l, r) => r.a, Nope => "lit" }
    print(noise(i))
    return r + "." }
fn b(i: Int64) -> String { let r = match mk(i) { Box(p, s) => p.t, Two(l, r) => l.t, Nope => [big(i, "n")] }
    print(noise(i))
    return r[0] + "." }
fn c(i: Int64) -> String { let w = mk(i)
    let r = match w { Box(p, s) => p, Two(l, r) => r, Nope => P { a: big(i, "n"), t: [] } }
    print(noise(i))
    return r.a + "." }
fn d(i: Int64) -> String { let w = mk(i)
    let r = match w { Box(p, s) => p, Two(l, r) => l, Nope => P { a: big(i, "n"), t: [] } }
    print(noise(i))
    let q = match w { Box(p, s) => s, Two(l, r) => r.a, Nope => "none" }
    return r.a + q }
fn f(i: Int64) -> String { let mut out = ""
    let w = mk(i)
    for k in 0..3 { let r = match w { Box(p, s) => p.a, Two(l, r) => big(k, "k"), Nope => out + "x" }
        print(noise(i))
        out += r }
    return out }
fn g(i: Int64) -> String { let r = match Some(mk(i)) { Some(x) =>  match x { Box(p, s) => p.a, Two(l, r) => l.t[0], Nope => "q" } , None => "none" }
    print(noise(i))
    return r + "." }
fn h(i: Int64) -> String { let o = if i > 1 { Some(mk(i)) } else { None }
    let x = o ?? mk(1)
    print(noise(i))
    return match x { Box(p, s) => p.a + s, Two(l, r) => l.a + r.a, Nope => "nope" } }
fn main() -> Int64 {
    for i in 0..3 { print(a(i))
        print(b(i))
        print(c(i))
        print(d(i))
        print(f(i))
        print(h(i))
        print(g(i)) }
    return 0
}
"#;
    let want = "4 | lit. | 4 | nnnnnnnn0. | 4 | nnnnnnnn0. | 4 | nnnnnnnn0none | 4 | 4 | 4 | xxxxxxx | 4 | aaaaaaaa1ssssssss1 | 4 | q. | 4 | ssssssss1. | 4 | tttttttt1. | 4 | aaaaaaaa1. | 4 | aaaaaaaa1ssssssss1 | 4 | 4 | 4 | aaaaaaaa1aaaaaaaa1aaaaaaaa1 | 4 | aaaaaaaa1ssssssss1 | 4 | aaaaaaaa1. | 4 | rrrrrrrr2. | 4 | mmmmmmmm2. | 4 | rrrrrrrr2. | 4 | llllllll2rrrrrrrr2 | 4 | 4 | 4 | kkkkkkkk0kkkkkkkk1kkkkkkkk2 | 4 | llllllll2rrrrrrrr2 | 4 | mmmmmmmm2.";
    assert_eq!(leak_free("k6", src).join(" | "), want);
}

/// The part read out of a payload is the part, not what a later value put in the
/// memory of a freed one.
#[test]
fn a_part_of_a_payload_outlives_its_match() {
    let src = r#"import { print } from "std/io"
type P = { a: String, t: Array<String> }
type W = Box | Nope
type Box = { p: P, s: String }
type Nope = {}
fn mk(i: Int64) -> W { return if i > 0 { Box { p: P { a: "aaaaaaaaaaaaaaaaaa\{i}", t: [] }, s: "s\{i}" } } else { Nope } }
fn f(i: Int64) -> Int64 {
    let w = mk(i)
    let r = match w { Box(p, s) => p.a, Nope => "lit" }
    let z = "zzzzzzzzzzzzzzzzzz\{i}"
    print(r + z)
    return 0
}
fn g(i: Int64) -> Int64 {
    let r = match mk(i) { Box(p, s) => match p { P(a, t) => a }, Nope => "lit" }
    let z = "zzzzzzzzzzzzzzzzzz\{i}"
    print(r + z)
    return 0
}
fn main() -> Int64 { print(f(1) + g(1) + f(0) + g(0))
 return 0 }
"#;
    let want = "aaaaaaaaaaaaaaaaaa1zzzzzzzzzzzzzzzzzz1 | aaaaaaaaaaaaaaaaaa1zzzzzzzzzzzzzzzzzz1 | litzzzzzzzzzzzzzzzzzz0 | litzzzzzzzzzzzzzzzzzz0 | 0";
    assert_eq!(leak_free("k1", src).join(" | "), want);
}

/// The same where the payload is a nested `match`'s.
#[test]
fn a_payload_of_a_nested_match_is_not_freed_by_the_outer_one() {
    let src = r#"import { print } from "std/io"
type Nil = {}
type Cons = { head: String, tail: List }
type List = Cons | Nil
fn build(n: Int64) -> List { let mut l: List = Nil
    for i in 0..n { l = Cons("h".repeat(i + 12), l) }
    return l }
fn noise() -> Int64 { let x = ["z".repeat(12), "z".repeat(13), "z".repeat(14), "z".repeat(15)]
    return x.length }
fn a(n: Int64) -> Int64 { let l = build(n)
    let r = match l { Cons(h, tail) => match tail { Cons(h2, t2) => h2, Nil => "lit" }, Nil => "li" }
    let k = noise()
    if r.endsWith("z") { return 0 - 1 }
    return r.byteLength }
fn b(n: Int64) -> Int64 {
    let r = match build(n) { Cons(h, tail) => match tail { Cons(h2, t2) => h2, Nil => h }, Nil => "li" }
    let k = noise()
    if r.endsWith("z") { return 0 - 1 }
    return r.byteLength }
fn c(n: Int64) -> Int64 {
    let r = match build(n) { Cons(h, tail) => match tail { Cons(h2, t2) => t2, Nil => build(2) }, Nil => Nil }
    let k = noise()
    let q = match r { Cons(h, t) => h, Nil => "l" }
    let k2 = noise()
    if q.endsWith("z") { return 0 - 1 }
    return q.byteLength }
fn main() -> Int64 {
    for i in 0..5 { print("\{a(i)} \{b(i)} \{c(i)}") }
    return 0
}
"#;
    let want = "2 2 1 | 3 12 13 | 12 12 1 | 13 13 12 | 14 14 13";
    assert_eq!(leak_free("k7", src).join(" | "), want);
}

/// A value a join keeps inside an arm of another construct, whose arms join after it.
#[test]
fn a_default_kept_inside_an_arm_outlives_the_arm() {
    let src = r#"import { print } from "std/io"
type Shape = Ring | Tag
type Ring = { n: Int64 }
type Tag = { text: String }
fn none() -> Array<String> { return [] }
fn f(s: Shape, m: Map<String, Array<String>>) -> Array<String> {
    return match s {
        Ring(_) => (m["a"] ?? []).copy(),
        Tag(t) => if t == "x" { (m["q"] ?? ["made".copy()]).copy() } else { [t.copy()] },
    }
}
fn main() -> Int64 {
    let m: Map<String, Array<String>> = ["a": ["one".copy()]]
    print("\{f(Ring { n: 1 }, m)[0]} \{f(Tag { text: "x".copy() }, m)[0]} \{f(Tag { text: "y".copy() }, m)[0]}")
    let o: Option<Array<String>> = None
    print((consume o ?? (m["a"] ?? []).copy()).length)
    print(m.length > 0 && (m["z"] ?? ["one".copy()]).copy() == (m["a"] ?? []).copy())
    for j in 0..3 {
        let r = match j { 0 => (m["z"] ?? ["zz".copy()]).copy(), 1 => (m["a"] ?? []).copy(), _ => none() }
        print(r.length)
    }
    return 0
}
"#;
    let want = "one made y | 1 | true | 1 | 1 | 0";
    assert_eq!(leak_free("arms", src).join(" | "), want);
}

/// `a.getOrInsert(k, d)` with `.push(v)` or `op= v` adds the default where the key is
/// missing and changes the entry where it lies, for every place that holds a map.
#[test]
fn an_entry_or_its_default_is_changed_in_place() {
    let src = r#"import { print } from "std/io"
type Lists = Map<String, Array<String>>
type Key = { a: Int64, b: String }
type Page = { path: String, tags: Array<String> }
type Site = { byTag: Map<String, Array<Page>>, n: Int64 }
let mut seen: Map<String, Array<String>> = [:]
let mut count: Map<String, Int64> = [:]
fn text(m: Lists) -> String {
    let mut s = ""
    for k in m { s += "\{k}="
        for v in m[k] ?? [] { s += "\{v}," } }
    return s
}
fn add(m: modify Lists, k: String, v: String) -> Unit { m.getOrInsert(k, []).push(v.copy()) }
fn load(s: String) -> Result<Array<String>, String> {
    if s == "bad" { return Err("no".copy()) }
    return Ok([s.copy()])
}
fn leaves(m: modify Lists, k: String) -> Result<Int64, String> {
    m.getOrInsert(k, load(k)?).push("x".copy())
    return Ok(1)
}
fn refills(m: modify Lists) -> Array<String> {
    m["fill"] = ["lost".copy()]
    return ["d".copy()]
}
fn say(s: String) -> String { print(s)
    return s.copy() }
fn main() -> Int64 {
    let mut m: Lists = [:]
    add(m, "a", "1")
    add(m, "a", "2")
    m.getOrInsert("b", (m["a"] ?? []).copy()).push("\{m.length}")
    m.getOrInsert("a", []).push((m["a"] ?? [])[0].copy())
    m.getOrInsert("fill", refills(m)).push("e".copy())
    for k in ["c", "bad", "c"] { let r = leaves(m, k) }
    print(text(m))
    seen.getOrInsert("s", []).push("1".copy())
    seen.getOrInsert("s", []).push("2".copy())
    count.getOrInsert("s", 40) += 2
    count.getOrInsert("s", 40) -= 1
    print("\{text(seen)} \{count["s"] ?? 0}")
    let mut site = [Site { byTag: [:], n: 0 }]
    for i in 0..5 { site[i - i].byTag.getOrInsert("t\{i % 2}", []).push(Page { path: "p\{i}", tags: ["z".copy()] }) }
    print("\{(site[0].byTag["t0"] ?? []).length} \{(site[0].byTag["t1"] ?? []).length}")
    let mut wide: Map<Int64, BoundedArray<String, 4>> = [:]
    for i in 0..7 { wide.getOrInsert(i % 2, []).push("\{i}") }
    print("\{(wide[0] ?? []).length} \{(wide[1] ?? []).length}")
    let mut keyed: Map<Key, Array<Int64>> = [:]
    for i in 0..6 { keyed.getOrInsert(Key { a: i % 2, b: "k".copy() }, []).push(i) }
    print("\{keyed.length} \{(keyed[Key { a: 1, b: "k".copy() }] ?? [])[2]}")
    let mut names: Map<String, String> = [:]
    names.getOrInsert("n", "x") += "y"
    names.getOrInsert("n", "x") += "z"
    print(names["n"] ?? "")
    m.getOrInsert(say("key"), [say("default")]).push(say("value"))
    m.getOrInsert(say("key"), [say("default")]).push(say("value"))
    return 0
}
"#;
    let want = "a=1,2,1,b=1,2,2,fill=lost,e,c=c,x,x, | s=1,2, 41 | 3 2 | 4 3 | 2 5 | xyz | \
                key | default | value | key | default | value";
    assert_eq!(leak_free("entries", src).join(" | "), want);
}

/// A store below such an entry takes what a store into a place of that type takes, a map in
/// it included, which inserts the key.
#[test]
fn a_map_inside_an_entry_takes_a_store() {
    let src = r#"import { print } from "std/io"
type Spot = { x: Int64, tags: Array<String> }
type Site = { spots: Map<String, Spot>, n: Int64 }
fn main() -> Int64 {
    let mut m: Map<Int64, Map<Int64, Int64>> = [:]
    for i in 0..100 { m.getOrInsert(i % 7, [:])[i % 11] = i }
    print("\{m.length} \{(m[3] ?? [:]).length} \{(m[3] ?? [:])[3] ?? 0}")
    let mut named: Map<String, Map<String, Spot>> = [:]
    for i in 0..6 {
        named.getOrInsert("a\{i % 2}", [:])["b\{i % 3}"] = Spot { x: i, tags: ["t\{i}"] }
    }
    for g in named.values() { for s in g.values() { print("\{s.x} \{s.tags[0]}") } }
    let mut sites: Map<String, Site> = [:]
    for i in 0..4 {
        sites.getOrInsert("s", Site { spots: [:], n: 0 }).spots["p\{i % 2}"] = Spot { x: i, tags: [] }
        sites.getOrInsert("s", Site { spots: [:], n: 0 }).n += i
    }
    for s in sites.values() { print("\{s.n} \{s.spots.length}") }
    let mut rows: Map<String, Array<Array<Int64>>> = [:]
    for i in 0..4 {
        rows.getOrInsert("r", [[], []])[i % 2].push(i)
        rows.getOrInsert("r", [[], []])[i % 2][0] += 10
    }
    for r in rows.values() { print("\{r[0][0]} \{r[1][0]} \{r[1][1]}") }
    return 0
}
"#;
    let want = "7 11 80 | 0 t0 | 2 t2 | 4 t4 | 1 t1 | 3 t3 | 5 t5 | 6 2 | 20 21 3";
    assert_eq!(leak_free("inner", src).join(" | "), want);
}

/// The same for a program's own container, whose index answers the entry of
/// the map it holds.
#[test]
fn an_entry_of_an_own_container_is_changed_in_place() {
    let src = r#"import { print } from "std/io"
type Groups<T> = { m: Map<String, Array<T>>, tag: String }
impl<T> Index for Groups<T> {
    fn at(read self, k: String) -> read Option<Array<T>> { return self.m[k] }
}
impl<T> IndexStore for Groups<T> {
    fn atSet(modify self, k: String) -> modify Array<T> { return self.m[k] }
}
impl<T> GetOrInsert for Groups<T> {
    fn getOrInsert(modify self, k: String, missing: consume Array<T>) -> modify Array<T> {
        return self.m.getOrInsert(k, missing)
    }
}
type Tally = { m: Map<Int64, Int64> }
impl Index for Tally {
    fn at(read self, k: Int64) -> read Option<Int64> { let j = k % 10
        return self.m[j] }
}
impl IndexStore for Tally {
    fn atSet(modify self, k: Int64) -> modify Int64 { let j = k % 10
        return self.m[j] }
}
impl GetOrInsert for Tally {
    fn getOrInsert(modify self, k: Int64, missing: consume Int64) -> modify Int64 {
        let j = k % 10
        return self.m.getOrInsert(j, missing)
    }
}
type Shelf = { groups: Array<Groups<String>> }
fn main() -> Int64 {
    let mut g: Groups<String> = Groups { m: [:], tag: "t".copy() }
    g.getOrInsert("a", []).push("1".copy())
    g.getOrInsert("a", []).push("2".copy())
    if let Some(v) = g["a"] { print(v[1]) }
    print("\{(g["a"] ?? []).length} \{(g["b"] ?? []).length}")
    let mut t = Tally { m: [:] }
    for i in 0..25 { t.getOrInsert(i, 0) += i }
    print("\{t[3] ?? 0} \{t.m.length}")
    let mut s = Shelf { groups: [Groups { m: [:], tag: "s".copy() }] }
    let i = 0
    s.groups[i].getOrInsert("q", []).push("1".copy())
    s.groups[i].getOrInsert("q", []).push("2".copy())
    print((s.groups[0]["q"] ?? []).length)
    return 0
}
"#;
    let want = "2 | 2 0 | 39 10 | 2";
    assert_eq!(leak_free("own", src).join(" | "), want);
}

/// `let q = p` of a borrow is a second name for the place `p` reads: it runs, and a
/// write of the place while `q` is read is refused.
#[test]
fn a_second_name_for_a_borrow_reads_its_place() {
    let read = r#"import { print } from "std/io"
type P = { a: String, b: Array<String> }
type R = { p: P, n: Int64 }
fn mk(i: Int64) -> R { return R { p: P { a: "a\{i}", b: ["b".copy()] }, n: i } }
fn main() -> Int64 {
    let mut r = mk(1)
    let rs = [mk(3), mk(4)]
    let a = r.p
    let q = a
    print("\{q.a} \{a.a}")
    r = mk(2)
    let c = r.p
    let d = c
    let e = d
    print("\{e.a} \{c.b[0]} \{d.b.length}")
    for x in rs { let y = x
      let z = y.p
      let zz = z
      print("\{zz.a} \{y.n} \{z.a}") }
    return 0
}
"#;
    let want = "a1 a1 | a2 b 1 | a3 3 a3 | a4 4 a4";
    assert_eq!(leak_free("place", read).join(" | "), want);
    let bound = r#"import { print } from "std/io"
type P = { a: String, b: Array<String> }
type W = Box | Nope
type Box = { p: P, s: String }
type Nope = { z: Int64 }
fn mk(i: Int64) -> W { return Box { p: P { a: "a\{i}", b: ["b".copy()] }, s: "s".copy() } }
fn main() -> Int64 {
    let mut w = mk(1)
    for i in 0..3 {
      match w { Box(p, s) => { let q = p
        let r = q
        let t = s
        let u = t
        print("\{q.a} \{r.b[0]} \{p.a} \{u} \{t}") }, Nope(z) => {} }
      w = mk(i + 2) }
    let ws = [mk(8), mk(9)]
    for x in ws { match x { Box(p, _) => { let q = p
       let r = q.b
       let v = r
       print("\{q.a} \{v[0]}") }, Nope(_) => {} } }
    match w { Box(p, s) => { let q = p
      w = mk(2)
      print("w") }, Nope(z) => {} }
    return 0
}
"#;
    let want = "a1 b a1 s s | a2 b a2 s s | a3 b a3 s s | a8 b | a9 b | w";
    assert_eq!(leak_free("bound", bound).join(" | "), want);
    let src = r#"type P = { a: String }
type W = Box | Nope
type Box = { p: P }
type Nope = { z: Int64 }
fn f(w: modify W, v: consume W) -> Int64 {
    match w { Box(p) => { let q = p
        w = v
        return q.a.byteLength }, Nope(z) => { return z } }
}
fn main() -> Int64 { return 0 }
"#;
    for src in [
        src.to_string(),
        src.replace("w: modify W", "at: consume W")
            .replace("    match", "    let mut w = at\n    match"),
    ] {
        let (_dir, path) = write("second", &src);
        let out = vyrn().arg("check").arg(&path).output().expect("vyrn check");
        let text = norm(&out.stderr) + &norm(&out.stdout);
        assert!(
            text.contains("`w` is written here while `q` still reads out of it"),
            "{text}"
        );
    }
}

/// A projection may write `self` before its `return`, whatever place the access site
/// gives it: a container adds a missing key when it is written.
#[test]
fn a_projection_writes_self_before_its_return() {
    let src = r#"import { print } from "std/io"
type Bag = { keys: Array<String>, vals: Array<Array<String>>, writes: Int64 }
fn find(b: Bag, k: String) -> Int64 { let mut i = 0
    while i < b.keys.length && b.keys[i] != k { i += 1 }
    return i }
impl Index for Bag {
    fn at(read self, k: String) -> read Array<String> { let i = find(self, k)
        return self.vals[i] }
}
impl IndexStore for Bag {
    fn atSet(modify self, k: String) -> modify Array<String> {
        let i = find(self, k)
        self.writes += 1
        if i == self.keys.length { self.keys.push(k.copy())
            self.vals.push([]) }
        return self.vals[i]
    }
}
type Shelf = { bags: Array<Bag> }
fn grow(xs: modify Array<String>) -> Unit { xs.push("g".copy()) }
fn main() -> Int64 {
    let mut b = Bag { keys: [], vals: [], writes: 0 }
    b["a"].push("1".copy())
    grow(b["a"])
    print("\{b["a"].length} \{b.writes}")
    let mut s = Shelf { bags: [Bag { keys: [], vals: [], writes: 0 }] }
    let i = 0
    s.bags[i + 0]["q"].push("1".copy())
    s.bags[i]["q"].push("2".copy())
    s.bags[i]["r"] = []
    print("\{s.bags[0]["q"].length} \{s.bags[0].writes} \{s.bags[0].keys.length}")
    return 0
}
"#;
    assert_eq!(leak_free("bag", src).join(" | "), "2 2 | 2 3 2");
}

/// A join that borrows is refused where a value is taken or its place written.
#[test]
fn a_default_that_reads_an_entry_is_not_taken() {
    let take = |body: &str| {
        let src = format!(
            "fn f(m: modify Map<String, Array<String>>) -> Int64 {{\n{body}\n}}\n\
             fn main() -> Int64 {{\n    return 0\n}}\n"
        );
        let (_dir, path) = write("taken", &src);
        let out = vyrn().arg("check").arg(&path).output().expect("vyrn check");
        assert!(!out.status.success(), "accepted:\n{src}");
        norm(&out.stderr) + &norm(&out.stdout)
    };
    let text = take("    let mut xs = m[\"k\"] ?? []\n    xs.push(\"z\")\n    return xs.length");
    assert!(text.contains("`m[..].copy()` if `xs` should own"), "{text}");
    let text = take("    let xs = m[\"k\"] ?? []\n    m[\"k\"] = [\"z\"]\n    return xs.length");
    assert!(
        text.contains("`m[..]` is written here while `xs` still reads out of it"),
        "{text}"
    );
    assert!(!text.contains('@'), "{text}");
    let src = "type P = { a: String }\n\nfn eat(p: consume P) -> String {\n    return p.a + \"!\"\n}\n\n\
               fn f(p: consume P, c: Bool) -> Int64 {\n    let r = if c { eat(p) } else { p.a }\n    \
               return r.byteLength\n}\n\nfn main() -> Int64 {\n    return 0\n}\n";
    let (_dir, path) = write("edge", src);
    let out = vyrn().arg("check").arg(&path).output().expect("vyrn check");
    let text = norm(&out.stderr) + &norm(&out.stdout);
    assert!(
        text.contains("`p` is written here while `p.a` still reads out of it"),
        "a value one edge takes and the other reads: {text}"
    );
}

/// The hint of a write under a borrow names a place the program can write: a value
/// with cases has no field, so a part of a payload is spelled through its binder.
#[test]
fn a_hint_spells_a_payload_through_its_binder() {
    let hint = |arm: &str| {
        let src = format!(
            "type P = {{ a: String, b: Array<String> }}\ntype Box = {{ p: P, s: String }}\n\
             type Nope = {{ z: Int64 }}\ntype W = Box | Nope\n\n\
             fn mk(n: Int64) -> W {{\n    return Nope {{ z: n }}\n}}\n\n\
             fn main() -> Int64 {{\n    let mut w = mk(1)\n    let r = match w {{\n        \
             Box(p, s) => {arm},\n        Nope(_) => \"lit\",\n    }}\n    w = mk(2)\n    \
             return r.byteLength\n}}\n"
        );
        let (_dir, path) = write("hint", &src);
        let out = vyrn().arg("check").arg(&path).output().expect("vyrn check");
        norm(&out.stderr) + &norm(&out.stdout)
    };
    for (arm, says) in [("p.a", "p.a"), ("p.b[0]", "p.b[0]"), ("s", "s")] {
        let text = hint(arm);
        assert!(
            text.contains(&format!("fix: `{says}.copy()` on line ")),
            "{text}"
        );
    }
}

/// An index below the place a member gives is tested as any other, and a value or a default
/// of a type with a rule is held to the rule.
#[test]
fn a_store_below_a_given_place_keeps_its_checks() {
    let src = |body: &str| {
        format!(
            "import {{ print }} from \"std/io\"
type Low = Int64 where value < 5
type Row = {{ xs: Array<Int64> }}
fn add(x: modify Int64, n: Int64) {{ x += n }}
fn main() -> Int64 {{
    let mut rows: Map<String, Row> = [:]
    let mut grid: Map<Int64, Array<Array<Int64>>> = [:]
    let mut low: Map<Int64, Low> = [:]
    let i = rows.length
{body}
    return 0
}}
"
        )
    };
    let run = |name: &str, body: &str| {
        let (_dir, path) = write(name, &src(body));
        let out = vyrn().arg("run").arg(&path).output().expect("vyrn run");
        norm(&out.stdout) + &norm(&out.stderr)
    };
    let held = "    rows.getOrInsert(\"a\", Row { xs: [1, 2] }).xs[1] += 5
    grid.getOrInsert(1, [[1, 2], [3]])[1][i] = 9
    add(grid.getOrInsert(1, [])[i][1], 5)
    low.getOrInsert(1, 2) = 3
    low.getOrInsert(1, i) += 1
    print(\"\\{rows[\"a\"] ?? Row { xs: [] }} \\{grid[1] ?? []} \\{low[1] ?? 0}\")";
    assert_eq!(run("held", held), "Row { xs: [1, 7] } [[1, 7], [9]] 4\n");
    for (name, body, want) in [
        (
            "index",
            "    grid.getOrInsert(1, [[1]])[i + 1][0] = 2",
            "array index 1 out of bounds",
        ),
        (
            "below",
            "    grid.getOrInsert(1, [[1]])[0][i + 1] = 2",
            "array index 1 out of bounds",
        ),
        (
            "value",
            "    low.getOrInsert(1, 2) += 9",
            "validation failed for `Low`",
        ),
        (
            "default",
            "    low.getOrInsert(1, i + 7) = 1",
            "validation failed for `Low`",
        ),
    ] {
        assert_eq!(run(name, body), format!("error: {want}\n"), "{name}");
    }
}

/// A member's body that stands at a read or a store stops with the file and the line of its
/// own `panic`, in std and in a module of the program, never with the line of the site.
#[test]
fn a_stop_in_a_member_names_the_line_it_is_written_at() {
    let dir = common::scratch("nullish-stop");
    let own = r#"import { panic } from "std/assert"

export type Box = { export vals: Array<Int64> }
impl Index for Box {
    fn at(read self, i: Int64) -> read Int64 {
        if i == 7 {
            panic("box: read")
        }
        return self.vals[i]
    }
}
impl IndexStore for Box {
    fn atSet(modify self, i: Int64) -> modify Int64 {
        if i == 7 {
            panic("box: store")
        }
        return self.vals[i]
    }
}
"#;
    std::fs::write(dir.join("box.vyrn"), own).expect("write box.vyrn");
    let slots =
        std::fs::read_to_string(common::examples_dir().join("../std/collections/slots.vyrn"))
            .expect("std/collections/slots.vyrn");
    let at = |head: &str| {
        let rest = slots
            .lines()
            .enumerate()
            .skip_while(|(_, l)| !l.contains(head));
        rest.skip_while(|(_, l)| !l.contains("panic("))
            .map(|(i, _)| i + 1)
            .next()
            .expect("the member panics")
    };
    let dead = "slots: handle is not alive (std/collections/slots.vyrn";
    for (name, body, want) in [
        ("read", "print(b[7])", "box: read (box.vyrn:7)".to_string()),
        ("store", "b[7] = 1", "box: store (box.vyrn:15)".to_string()),
        (
            "dead",
            "print(s[h])",
            format!("{dead}:{})", at("fn at(read self")),
        ),
        (
            "put",
            "s[h] = 1",
            format!("{dead}:{})", at("fn atSet(modify self")),
        ),
    ] {
        let src = format!(
            r#"import {{ print }} from "std/io"
import {{ Slots }} from "std/collections/slots"
import {{ Box }} from "./box"
fn main() -> Int64 {{
    let mut b = Box {{ vals: [1, 2, 3] }}
    let mut s: Slots<Int64> = Slots.new()
    let h = s.insert(4)
    s.remove(h)
    {body}
    return b.vals[0]
}}
"#
        );
        let path = dir.join(format!("{name}.vyrn"));
        std::fs::write(&path, src).expect("write the program");
        let out = vyrn().arg("run").arg(&path).output().expect("vyrn run");
        let said = norm(&out.stderr);
        assert!(said.contains(&want), "{name}: want {want}, got {said}");
    }
}
