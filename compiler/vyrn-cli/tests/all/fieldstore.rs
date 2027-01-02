//! Pins place-based stores and frames by counting instructions in the
//! emitted WAT. The parser desugars `a[i].f = v` into copy-out, store, copy-back;
//! the core states it as one store into the element's field. The counts matter
//! because a wasm engine keeps the copies LLVM deletes (nbody ran 13x slower).

use crate::common;

use common::{scratch, vyrn};

/// The one function in `src`'s module whose body contains `marker`, as WAT.
/// Found by content because the module carries no name section.
fn wat_func_containing(src: &str, marker: &str) -> String {
    let dir = scratch("places-wat");
    let file = dir.join("p.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = vyrn()
        .arg("emit-wat")
        .arg(&file)
        .output()
        .expect("vyrn emit-wat");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wat = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let bodies: Vec<&str> = wat
        .split("\n  (func ")
        .skip(1)
        .map(|f| &f[..f.find("\n  )").expect("unterminated function")])
        .filter(|f| f.contains(marker))
        .collect();
    assert_eq!(
        bodies.len(),
        1,
        "expected exactly one function containing `{marker}`, found {}",
        bodies.len()
    );
    bodies[0].to_string()
}

/// A store of `1234567.0` is the marker: no other function in the module holds
/// that constant.
const MARK: &str = "1234567";

/// How many `memory.copy` of exactly `size` bytes `body` holds, so element
/// copies are told apart from the 24-byte array-header copies.
fn copies_of(body: &str, size: u32) -> usize {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    lines
        .windows(2)
        .filter(|w| w[0] == format!("i32.const {size}") && w[1] == "memory.copy")
        .count()
}

#[test]
fn a_field_write_into_a_heapless_element_is_one_store_and_no_copy() {
    let body = wat_func_containing(
        "type P = { x: Float64, y: Float64 }\n\
         fn bump(ps: consume Array<P>, i: Int64) -> Array<P> {\n\
         let mut a = ps\n\
         a[i].y = 1234567.0\n\
         return a\n\
         }\n\
         fn main() -> Int64 {\n\
         let ps: Array<P> = [P { x: 1.0, y: 2.0 }]\n\
         let out = bump(ps, 0)\n\
         print(out[0].y)\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    // `P` is 16 bytes.
    assert_eq!(
        copies_of(&body, 16),
        0,
        "the element was copied out or back around one field store:\n{body}"
    );
    // `y` is at offset 8 of an element 16 bytes past the block, which the store carries.
    assert!(
        body.contains("f64.store offset=24"),
        "the field store does not fold its offset:\n{body}"
    );
}

/// How many header reads `body` holds: an `i64.load` of an array's length
/// from the block address in a local.
fn len_loads(body: &str) -> usize {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    lines
        .windows(2)
        .filter(|w| w[0].starts_with("local.get") && w[1] == "i64.load")
        .count()
}

#[test]
fn a_loop_that_only_reads_an_array_loads_its_header_once() {
    let body = wat_func_containing(
        "fn sum(xs: Array<Int64>, n: Int64) -> Int64 {\n\
         let mut i = 0\n\
         let mut s = 1234567\n\
         while i < n {\n\
         s = s + xs[i] + xs[i]\n\
         i = i + 1\n\
         }\n\
         return s\n\
         }\n\
         fn main() -> Int64 {\n\
         let xs: Array<Int64> = [1, 2, 3]\n\
         print(sum(xs, 3))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(
        len_loads(&body),
        1,
        "the header is reloaded inside the loop:\n{body}"
    );
    // The two bounds checks share one trap call after the body, with the index
    // parked in a local; a call per check cost nbody's loop 3.56 s against
    // 1.71 s under Cranelift.
    assert_eq!(
        body.matches("call ").count(),
        1,
        "a bounds check carries its own trap call:\n{body}"
    );
}

/// A store into an element moves no header, so the loop still reads it once.
#[test]
fn a_loop_that_stores_into_its_elements_reads_them_through_one_header() {
    let body = wat_func_containing(
        "fn twice(xs: modify Array<Int64>, n: Int64) {
         let mut i = 0
         while i < n {
         xs[i] = xs[i] + xs[i] + 1234567
         i = i + 1
         }
         }
         fn main() -> Int64 {
         let mut xs: Array<Int64> = [1, 2, 3]
         twice(xs, 3)
         print(xs[0])
         return 0
         }
import { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(
        len_loads(&body),
        1,
        "the reads reload the header inside the loop:
{body}"
    );
}

#[test]
fn a_loop_that_grows_the_array_it_indexes_reloads_the_header() {
    let body = wat_func_containing(
        "fn grow(n: Int64) -> Int64 {\n\
         let mut xs: Array<Int64> = [1234567]\n\
         let mut i = 0\n\
         let mut s = 0\n\
         while i < n {\n\
         xs.push(i)\n\
         s = s + xs[i] + xs[i]\n\
         i = i + 1\n\
         }\n\
         return s\n\
         }\n\
         fn main() -> Int64 {\n\
         print(grow(3))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert!(
        len_loads(&body) >= 2,
        "a loop that pushes into the array must reload its header at each \
         access:\n{body}"
    );
}

/// The field's old value is the store's to release.
#[test]
fn a_field_write_into_an_element_that_holds_heap_is_one_store() {
    let body = wat_func_containing(
        "type Q = { name: String, y: Float64 }\n\
         fn bump(qs: consume Array<Q>, i: Int64) -> Array<Q> {\n\
         let mut a = qs\n\
         a[i].y = 1234567.0\n\
         return a\n\
         }\n\
         fn main() -> Int64 {\n\
         let qs: Array<Q> = [Q { name: \"n\", y: 2.0 }]\n\
         let out = bump(qs, 0)\n\
         print(out[0].y)\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    // `Q`'s size is the layout's, so count every copy but the header's.
    let elem_copies = body.matches("memory.copy").count() - copies_of(&body, 24);
    assert_eq!(
        elem_copies, 0,
        "a field write copies the element it writes into:\n{body}"
    );
}

/// The bytes `body`'s prologue claims from the shadow stack: the `i32.const`
/// between `global.get 0` and `i32.sub`. Zero for a body with no frame.
fn frame_of(body: &str) -> u32 {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    lines
        .windows(3)
        .find(|w| w[0] == "global.get 0" && w[2] == "i32.sub")
        .and_then(|w| w[1].strip_prefix("i32.const "))
        .map(|n| n.parse().expect("a frame size"))
        .unwrap_or(0)
}

/// A literal is built where its consumer wants it: `o`'s 48-byte slot is the
/// whole frame, and the `return` copies `o` out without a slot of its own.
#[test]
fn a_nested_literal_costs_the_frame_of_its_outermost_value_only() {
    let body = wat_func_containing(
        "type Inner = { a: Float64, b: Float64 }\n\
         type Outer = { p: Inner, q: Inner, r: Inner }\n\
         fn build() -> Outer {\n\
         let o = Outer { p: Inner { a: 1234567.0, b: 1.0 }, q: Inner { a: 2.0, b: 3.0 }, \
         r: Inner { a: 4.0, b: 5.0 } }\n\
         return o\n\
         }\n\
         fn main() -> Int64 {\n\
         let o = build()\n\
         print(o.q.b)\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(
        frame_of(&body),
        48,
        "a nested literal took a slot of its own:\n{body}"
    );
    assert_eq!(
        copies_of(&body, 16),
        0,
        "an `Inner` literal was built beside its field and copied in:\n{body}"
    );
}

/// Three calls each need a 24-byte result slot; none is live past its
/// statement, so the frame is one slot, not three.
#[test]
fn a_statements_temporaries_are_given_back_at_its_end() {
    let body = wat_func_containing(
        "type Inner = { a: Float64, b: Float64, c: Float64 }\n\
         fn make(x: Float64) -> Inner {\n\
         return Inner { a: x, b: x, c: x }\n\
         }\n\
         fn work() -> Float64 {\n\
         let mut s = 1234567.0\n\
         s = s + make(1.0).a\n\
         s = s + make(2.0).a\n\
         s = s + make(3.0).a\n\
         return s\n\
         }\n\
         fn main() -> Int64 {\n\
         print(work())\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    // One 24-byte slot, in a frame aligned to 16 bytes.
    assert_eq!(
        frame_of(&body),
        32,
        "a call's result slot outlived its statement:\n{body}"
    );
}

/// A nullary constructor bound by a `let` is built in the binding's slot, as
/// `Some(v)` is: one 16-byte slot, no temporary and no copy into the binding.
#[test]
fn a_let_of_a_nullary_constructor_is_built_in_its_slot() {
    let body = wat_func_containing(
        "fn pick(o: Option<Int64>) -> Int64 {\n\
         return match o {\n\
         Some(v) => v,\n\
         None => 0,\n\
         }\n\
         }\n\
         fn work() -> Int64 {\n\
         let o: Option<Int64> = None\n\
         return pick(o) + 1234567\n\
         }\n\
         fn main() -> Int64 {\n\
         print(work())\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(
        frame_of(&body),
        16,
        "a nullary constructor took a slot of its own:\n{body}"
    );
    assert_eq!(
        copies_of(&body, 16),
        0,
        "a nullary constructor was copied into its binding:\n{body}"
    );
}

/// A flat value its rows only build, match and read a field of lives in wasm locals
/// (`Fn_::core_flats`): the function claims no frame and stores nothing.
#[test]
fn a_flat_value_built_and_matched_takes_no_frame() {
    let body = wat_func_containing(
        "type P = { x: Int64, y: Float64 }\n\
         fn work(k: Int64) -> Int64 {\n\
         let p = P { x: k, y: 2.0 }\n\
         let o = Some(p.x + 1234567)\n\
         match o {\n\
         Some(v) => {\n\
         return v\n\
         }\n\
         None => {\n\
         return 0\n\
         }\n\
         }\n\
         }\n\
         fn main() -> Int64 {\n\
         print(work(1))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(frame_of(&body), 0, "a flat value took a slot:\n{body}");
    assert!(
        !body.contains(".store"),
        "a flat value went through memory:\n{body}"
    );
}

/// A flat result crosses as wasm results, one per part, and the caller matches it in
/// locals: no out-pointer, no frame, no load or store.
#[test]
fn a_flat_result_crosses_as_values() {
    let body = wat_func_containing(
        "fn find(k: Int64) -> Option<Int64> {\n\
         if k > 3 {\n\
         return Some(k)\n\
         }\n\
         return None\n\
         }\n\
         fn work(k: Int64) -> Int64 {\n\
         if let Some(v) = find(k) {\n\
         return v + 1234567\n\
         }\n\
         return 0\n\
         }\n\
         fn main() -> Int64 {\n\
         print(work(5))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
        MARK,
    );
    assert_eq!(frame_of(&body), 0, "a flat result took a slot:\n{body}");
    assert!(
        !body.contains(".store") && !body.contains(".load"),
        "a flat result went through memory:\n{body}"
    );
}

/// The witnesses of a result left in a `consume` parameter
/// (`vyrn_lower::core::returned_param`). `Cell` is 40 bytes and owns heap, `P` owns none.
const HANDED: &str =
    "type Cell = { a: Float64, b: Float64, c: Float64, d: Float64, tag: String }\n\
    type P = { x: Float64, y: Float64, z: Float64, w: Float64 }\n\
    type Box<T> = { v: T, n: Int64, m: Int64, k: Int64 }\n\
    fn grow(c: consume Cell, v: Float64) -> Cell {\n\
    let mut d = c\n\
    d.a = d.a + v\n\
    d.b = 1234567.0\n\
    d.tag = d.tag + \"+\"\n\
    return d\n\
    }\n\
    fn pick(c: consume Cell, fresh: Bool) -> Cell {\n\
    if fresh {\n\
    return Cell { a: 2345678.0, b: 0.0, c: 0.0, d: 0.0, tag: \"new\" }\n\
    }\n\
    return c\n\
    }\n\
    fn shift(p: consume P, s: Float64) -> P {\n\
    let mut q = p\n\
    q.x = q.x + s\n\
    return q\n\
    }\n\
    fn inc<T>(b: consume Box<T>) -> Box<T> {\n\
    let mut c = b\n\
    c.n = c.n + 3456789\n\
    return c\n\
    }\n\
    fn run(n: Int64) -> Float64 {\n\
    let mut c = Cell { a: 1.0, b: 2.0, c: 3.0, d: 4.0, tag: \"t\" }\n\
    let mut i = 0\n\
    while i < n {\n\
    c = grow(c, 7654321.0)\n\
    i = i + 1\n\
    }\n\
    return c.a\n\
    }\n\
    fn main() -> Int64 {\n\
    print(run(3))\n\
    let e = grow(Cell { a: 1.0, b: 2.0, c: 3.0, d: 4.0, tag: \"t\" }, 10.0)\n\
    print(e.a)\n\
    print(e.tag)\n\
    let kept = pick(e, false)\n\
    print(kept.tag)\n\
    print(pick(kept, true).tag)\n\
    let q = shift(P { x: 1.0, y: 0.0, z: 0.0, w: 0.0 }, 2.0)\n\
    print(q.x)\n\
    let r = shift(q, 5.0)\n\
    print(r.x)\n\
    let mut bx = Box { v: \"s\", n: 0, m: 0, k: 0 }\n\
    bx = inc(bx)\n\
    print(bx.n)\n\
    return 0\n\
    }\nimport { print } from \"std/io\"\n";

/// `grow` hands back `c`: it works in the caller's storage and writes no result.
#[test]
fn a_parameter_handed_back_is_copied_neither_in_nor_out() {
    let body = wat_func_containing(HANDED, MARK);
    assert_eq!(copies_of(&body, 40), 0, "`grow` copied its record:\n{body}");
}

/// `c = grow(c, v)` passes `c`'s own storage and copies nothing back.
#[test]
fn a_call_that_hands_back_its_argument_runs_in_the_arguments_storage() {
    let body = wat_func_containing(HANDED, "7654321");
    assert_eq!(copies_of(&body, 40), 0, "the loop copied `c`:\n{body}");
}

/// `pick` returns a fresh record on one path, so it keeps the out-pointer: it reads
/// its argument in place and writes it out at `return c`.
#[test]
fn a_second_result_keeps_the_out_pointer() {
    let body = wat_func_containing(HANDED, "2345678");
    assert_eq!(
        copies_of(&body, 40),
        1,
        "`pick` changed convention:\n{body}"
    );
}

/// `inc<String>` hands back its `Box<String>` as a declared function does.
#[test]
fn a_generic_instance_hands_back_its_parameter() {
    let body = wat_func_containing(HANDED, "3456789");
    assert_eq!(copies_of(&body, 32), 0, "`inc` copied its record:\n{body}");
}

/// The convention moves no output and no release, under the free audit.
#[test]
fn a_parameter_handed_back_prints_what_a_copy_prints() {
    let dir = scratch("handed");
    let file = dir.join("h.vyrn");
    std::fs::write(&file, HANDED).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (
            Some(0),
            "22962964.0\n11.0\nt+\nt+\nnew\n3.0\n8.0\n3456789\n".to_string()
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A record passed to a `consume` parameter is gone after the call, wherever the
/// callee leaves its result.
#[test]
fn an_argument_handed_back_is_still_consumed() {
    let dir = scratch("handed");
    let file = dir.join("u.vyrn");
    std::fs::write(
        &file,
        HANDED.replace(
            "let kept = pick(e, false)\n",
            "let kept = pick(e, false)\nprint(e.a)\n",
        ),
    )
    .unwrap();
    let out = vyrn().arg("check").arg(&file).output().expect("vyrn check");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("`e.a` is used here but was already consumed by `pick(..)` on line 41"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A heapless `x` consumed beside a read of its own part. The part is copied before `step`
/// writes `x`'s storage, so each `r.y` is the value before the call.
const PART: &str = "type P = { x: Float64, y: Float64, z: Float64, w: Float64 }\n\
    type Q = { p: P, n: Int64 }\n\
    type In = { p: P, q: Q, ps: Array<P, 2>, k: Float64 }\n\
    fn step(a: consume In, r: P) -> In {\n\
    let o = P { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }\n\
    let mut d = a\n\
    d.p = o\n\
    d.q = Q { p: o, n: 0 }\n\
    d.ps = [o, o]\n\
    d.k = d.k + r.y\n\
    return d\n\
    }\n\
    fn fresh(a: consume In, r: P) -> In {\n\
    return In { p: r, q: a.q, ps: a.ps, k: a.k + r.y }\n\
    }\n\
    fn main() -> Int64 {\n\
    let v = P { x: 1.0, y: 2.0, z: 3.0, w: 4.0 }\n\
    let u = P { x: 5.0, y: 6.0, z: 7.0, w: 8.0 }\n\
    let mut x = In { p: v, q: Q { p: u, n: 1 }, ps: [u, v], k: 0.0 }\n\
    x = step(x, x.p)\n\
    print(x.k)\n\
    x = In { p: v, q: Q { p: u, n: 1 }, ps: [u, v], k: x.k }\n\
    x = step(x, x.q.p)\n\
    print(x.k)\n\
    x = In { p: v, q: Q { p: u, n: 1 }, ps: [u, v], k: x.k }\n\
    x = step(x, x.ps[0])\n\
    print(x.k)\n\
    x = In { p: v, q: Q { p: u, n: 1 }, ps: [u, v], k: x.k }\n\
    let y = fresh(x, x.ps[1])\n\
    print(y.k)\n\
    return 0\n\
    }\nimport { print } from \"std/io\"\n";

/// A field, a nested field and an element of an array field, into a callee that hands
/// back its parameter and into one that returns a fresh record.
#[test]
fn a_part_read_beside_its_consumed_record_is_the_value_before_the_call() {
    let dir = scratch("handed");
    let file = dir.join("part.vyrn");
    std::fs::write(&file, PART).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (Some(0), "2.0\n8.0\n14.0\n16.0\n".to_string()),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A record that owns heap is not copied: its part beside it is refused.
#[test]
fn a_part_read_beside_its_consumed_heap_record_is_refused() {
    let dir = scratch("handed");
    let file = dir.join("heap.vyrn");
    std::fs::write(
        &file,
        "type C = { a: Float64, tag: String }\n\
         type In = { c: C, k: Float64 }\n\
         fn step(a: consume In, r: C) -> In {\n\
         let mut d = a\n\
         d.k = r.a\n\
         return d\n\
         }\n\
         fn main() -> Int64 {\n\
         let mut x = In { c: C { a: 2.0, tag: \"t\" }, k: 1.0 }\n\
         x = step(x, x.c)\n\
         print(x.k)\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
    )
    .unwrap();
    let out = vyrn().arg("check").arg(&file).output().expect("vyrn check");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "`x` is consumed by `step(..)`, and `x.c` is passed to the same call, so the callee \
             could read what it frees"
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A temporary handed to an in-place callee. `P` is 32 bytes.
const HEAPLESS: &str = "type P = { x: Float64, y: Float64, z: Float64, w: Float64 }\n\
    fn shift(p: consume P, s: Float64) -> P {\n\
    let mut q = p\n\
    q.x = q.x + s\n\
    return q\n\
    }\n\
    fn main() -> Int64 {\n\
    let q = shift(P { x: 1.0, y: 0.0, z: 0.0, w: 7654321.0 }, 2.0)\n\
    print(q.x)\n\
    return 0\n\
    }\nimport { print } from \"std/io\"\n";

/// The temporary's own slot is the storage `shift` works in, and `q` takes it over.
#[test]
fn a_temporary_handed_to_an_in_place_callee_is_not_moved() {
    let body = wat_func_containing(HEAPLESS, "7654321");
    assert_eq!(
        copies_of(&body, 32),
        0,
        "`main` moved the temporary:\n{body}"
    );
}

/// The shapes a handed-over slot must not reach: a part read beside its record, and two
/// results built from temporaries that live at once.
const KEPT: &str = "type P = { x: Float64, y: Float64, z: Float64, w: Float64 }\n\
    type In = { p: P, k: Float64 }\n\
    fn step(a: consume In, r: P) -> In {\n\
    let mut d = a\n\
    d.p = P { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }\n\
    d.k = d.k + r.y\n\
    return d\n\
    }\n\
    fn shift(p: consume P, s: Float64) -> P {\n\
    let mut q = p\n\
    q.x = q.x + s\n\
    return q\n\
    }\n\
    fn main() -> Int64 {\n\
    let x = In { p: P { x: 1.0, y: 2.0, z: 3.0, w: 4.0 }, k: 0.5 }\n\
    let y = step(x, x.p)\n\
    print(y.k)\n\
    let b = shift(P { x: 10.0, y: 0.0, z: 0.0, w: 0.0 }, 1.0)\n\
    let c = shift(P { x: 20.0, y: 0.0, z: 0.0, w: 0.0 }, 2.0)\n\
    print(b.x)\n\
    print(c.x)\n\
    return 0\n\
    }\nimport { print } from \"std/io\"\n";

/// The shapes print what a move into a fresh destination prints, under the free audit.
#[test]
fn a_handed_over_slot_keeps_what_the_call_reads_and_the_result() {
    let dir = scratch("handed");
    let file = dir.join("kept.vyrn");
    std::fs::write(&file, KEPT).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (Some(0), "2.5\n11.0\n22.0\n".to_string()),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Module state that may hold an argument, and a callee for each way it can change under the
/// argument: a store, a store two calls down, one through a function value and one in one generic
/// instance. `renamed` writes module state through its `modify` parameter.
const ALIASED: &str = r#"type P = { a: Int64, b: Int64 }

let mut g: P = P { a: 1, b: 2 }
let mut names: Array<String> = ["a".copy()]
let mut turns: Int64 = 0

protocol Note {
    fn note(read self)
}

impl Note for Int64 {
    fn note(read self) {
        g.a = g.a + self
    }
}

impl Note for Bool {
    fn note(read self) {
    }
}

fn bump() {
    g.a = g.a + 100
}

fn calm() {
}

fn mid() {
    bump()
}

fn renamed(x: modify Array<String>) -> Int64 {
    turns = turns + 1
    x.push("b\{turns}")
    return x.length
}

fn direct(x: P) -> Int64 {
    bump()
    return x.a
}

fn twoDown(x: P) -> Int64 {
    mid()
    return x.a
}

fn through(x: P, k: fn()) -> Int64 {
    k()
    return x.a
}

fn noted<T: Note>(x: P, t: T) -> Int64 {
    t.note()
    return x.a
}

fn main() -> Int64 {
    print("\{direct(g)} \{twoDown(g)} \{through(g, calm)} \{through(g, bump)}")
    print("\{noted(g, true)} \{noted(g, 100)} \{g.a}")
    print("\{renamed(names)} \{renamed(names)} \{names[2]}")
    return 0
}
import { print } from "std/io"
"#;

/// An argument module state may hold is copied in when the callee may store into that state:
/// each callee prints what the copy prints, under the free audit. A `modify` one is written where
/// it lies, though the callee stores into other module state.
#[test]
fn an_argument_module_state_may_hold_keeps_its_entry_copy() {
    let dir = scratch("aliased");
    let file = dir.join("aliased.vyrn");
    std::fs::write(&file, ALIASED).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (Some(0), "1 101 201 201\n301 301 401\n2 3 b2\n".to_string()),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `calm` stores no module state, so it reads its 40-byte record at the caller's address in a
/// module whose state is a record; `writer` stores into that state and copies the record in.
#[test]
fn a_callee_that_stores_no_module_state_reads_its_argument_in_place() {
    let src = r#"type Q = { a: Int64, b: Int64, c: Int64, d: Int64, e: Int64 }

let mut g: Q = Q { a: 1, b: 2, c: 3, d: 4, e: 5 }

fn calm(x: Q) -> Int64 {
    return x.a + 1234567
}

fn writer(x: Q) -> Int64 {
    g.b = 7654321
    return x.a
}

fn main() -> Int64 {
    let q = Q { a: 1, b: 2, c: 3, d: 4, e: 5 }
    print("\{calm(q)} \{writer(q)} \{calm(g)}")
    return 0
}
import { print } from "std/io"
"#;
    let calm = wat_func_containing(src, "1234567");
    let writer = wat_func_containing(src, "7654321");
    assert_eq!(
        (copies_of(&calm, 40), copies_of(&writer, 40)),
        (0, 1),
        "{calm}\n{writer}"
    );
}

/// `consume` arguments the callee reads at the caller's address: a name renewed in a loop
/// (`x = renew(x)`), a name reassigned after it is consumed, a temporary built each turn, a field
/// taken out of a record, the elements of a consuming loop, and two instances of a generic.
const CONSUMED: &str = r#"type Q = { s: String, n: Int64 }
type O = { q: Q, k: Int64 }

fn renew(p: consume Q) -> Q {
    return Q { s: "n" + "\{p.n}" + p.s, n: p.n + 1 }
}

fn show(p: consume Q) {
    print("\{p.s} \{p.n}")
}

fn eat(p: consume Q) -> Int64 {
    return p.s.byteLength + p.n
}

fn eatAny<T>(x: consume T) -> Int64 {
    let kept: Array<T> = [x]
    return kept.length
}

fn main() -> Int64 {
    let mut x = Q { s: "a" + "b", n: 1 }
    let mut i = 0
    while i < 3 {
        x = renew(x)
        i = i + 1
    }
    show(x)
    let mut total = 0
    let mut y = Q { s: "y" + "0", n: 0 }
    i = 0
    while i < 3 {
        show(y)
        y = Q { s: "y" + "\{i + 1}", n: i + 1 }
        total = total + eat(Q { s: "t" + "\{i}", n: i })
        let t = Q { s: "u" + "\{i}", n: 10 * i }
        total = total + eat(t)
        i = i + 1
    }
    show(y)
    let mut o = O { q: Q { s: "f" + "!", n: 5 }, k: 7 }
    total = total + eat(consume o.q)
    o.q = Q { s: "g" + "!", n: 6 }
    show(consume o.q)
    o.q = Q { s: "h" + "!", n: 8 }
    let qs: Array<Q> = [Q { s: "e" + "1", n: 100 }, Q { s: "e" + "22", n: 200 }]
    for q in consume qs {
        total = total + eat(q)
    }
    total = total + eatAny(Q { s: "z" + "z", n: 1 }) + eatAny(O { q: Q { s: "w" + "w", n: 2 }, k: 3 })
    print("\{total} \{o.q.s} \{o.k}")
    return 0
}
import { print } from "std/io"
"#;

/// A `consume` parameter of a callee with no aggregate result is the caller's storage: each
/// argument prints what a copy prints, under the free audit.
#[test]
fn a_consumed_argument_read_in_place_prints_what_a_copy_prints() {
    let dir = scratch("consumed");
    let file = dir.join("consumed.vyrn");
    std::fs::write(&file, CONSUMED).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (
            Some(0),
            "n3n2n1ab 4\ny0 0\ny1 1\ny2 2\ny3 3\ng! 6\n359 h! 7\n".to_string()
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `eat` returns a scalar and `grow` a record through an out-pointer; each reads its 40-byte
/// record at the caller's address.
#[test]
fn a_consume_parameter_is_read_in_place_with_or_without_an_out_pointer() {
    let src = r#"type R = { a: Int64, b: Int64, c: Int64, d: Int64, e: Int64 }

fn eat(p: consume R) -> Int64 {
    return p.a + 1234567
}

fn grow(p: consume R) -> R {
    return R { a: p.b + 7654321, b: p.a, c: p.c, d: p.d, e: p.e }
}

fn main() -> Int64 {
    let r = R { a: 1, b: 2, c: 3, d: 4, e: 5 }
    let s = grow(r)
    print("\{eat(s)}")
    return 0
}
import { print } from "std/io"
"#;
    let eat = wat_func_containing(src, "1234567");
    let grow = wat_func_containing(src, "7654321");
    assert_eq!(
        (copies_of(&eat, 40), copies_of(&grow, 40)),
        (0, 0),
        "{eat}\n{grow}"
    );
}

/// `consume` arguments of callees with an aggregate result: a name renewed in place
/// (`x = renew(x)`), a callee that hands its argument back on every path or on one, a field and
/// an element renewed, two `if` joins, and a generic instance at a record that owns heap and at
/// one that does not.
const OUTPTR: &str = r#"type Q = { s: String, n: Int64 }
type O = { q: Q, k: Int64 }
type P = { a: Int64, b: Int64, c: Int64 }

fn renew(p: consume Q) -> Q {
    return Q { s: "n" + "\{p.n}" + p.s, n: p.n + 1 }
}

fn same(p: consume Q) -> Q {
    return p
}

fn maybe(p: consume Q, fresh: Bool) -> Q {
    if fresh {
        return Q { s: "m" + p.s, n: p.n * 2 }
    }
    return p
}

fn swap(p: consume P) -> P {
    return P { a: p.b, b: p.a, c: p.c + 1 }
}

fn pair<T>(a: consume T, b: consume T) -> Array<T> {
    return [b, a]
}

fn main() -> Int64 {
    let mut x = Q { s: "a" + "b", n: 1 }
    let mut i = 0
    while i < 3 {
        x = renew(x)
        x = same(x)
        x = maybe(x, i % 2 == 0)
        i = i + 1
    }
    print("\{x.s} \{x.n}")
    let mut o = O { q: Q { s: "f" + "!", n: 5 }, k: 7 }
    o.q = renew(consume o.q)
    o.q = maybe(consume o.q, true)
    print("\{o.q.s} \{o.q.n} \{o.k}")
    let mut ps: Array<P> = [P { a: 1, b: 2, c: 3 }, P { a: 4, b: 5, c: 6 }]
    ps[1] = swap(ps[1])
    ps[0] = swap(ps[0])
    print("\{ps[0].a} \{ps[0].b} \{ps[0].c} \{ps[1].a} \{ps[1].b} \{ps[1].c}")
    let y = Q { s: "y" + "y", n: 3 }
    let z = Q { s: "z" + "z", n: 4 }
    let mut j = if x.n > 100 { renew(y) } else { renew(z) }
    j = if j.n > 2 { renew(j) } else { same(j) }
    print("\{j.s} \{j.n}")
    let qs = pair(Q { s: "p" + "1", n: 1 }, Q { s: "p" + "2", n: 2 })
    let rs = pair(P { a: 7, b: 8, c: 9 }, swap(P { a: 1, b: 2, c: 3 }))
    print("\{qs[0].s} \{qs[1].s} \{rs[0].a} \{rs[1].a}")
    return 0
}
import { print } from "std/io"
"#;

/// A call's out-pointer lies apart from every `consume` argument the callee reads in place
/// ([`Fn_::dest_apart`]): each prints what a copy prints, under the free audit.
#[test]
fn an_out_pointer_apart_from_a_consumed_argument_prints_what_a_copy_prints() {
    let dir = scratch("outptr");
    let file = dir.join("outptr.vyrn");
    std::fs::write(&file, OUTPTR).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (
            Some(0),
            "mn5n4mn1ab 12\nmn5f! 12 7\n2 1 4 5 4 7\nn5n4zz 6\np2 p1 2 7\n".to_string()
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A call through a function value builds a value of its own, so `out = f(out)`
/// frees the one it replaces: `f` a parameter, module state, and in a loop.
#[test]
fn a_store_through_a_function_value_frees_what_it_replaces() {
    let dir = scratch("fnvalue-store");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r#"import { print } from "std/io"

let mut mark: fn(String) -> String = s -> s + "!"

fn joined(xs: Array<String>, f: fn(String, String) -> String) -> String {
    let mut out = "start \{xs.length}"
    for x in xs {
        out = f(out, x)
    }
    out = mark(out)
    return out
}

fn main() -> Int64 {
    print(joined(["a\{1}", "b\{2}", "c\{3}"], (a, b) -> a + b))
    return 0
}
"#,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.trim()),
        (Some(0), "start 3a1b2c3!"),
        "{err}"
    );
}

/// A push, a pop and a compound assignment reach an array two and more steps
/// below module state and a local, and the store frees nothing the call handed
/// back.
#[test]
fn a_push_at_any_depth_keeps_the_buffer_it_hands_back() {
    let dir = scratch("push-deep");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r#"import { print } from "std/io"

type Row = { cells: Array<Int64>, words: Array<String>, n: Int64 }
type Sheet = { rows: Array<Row>, last: Row }
type Book = { sheet: Sheet }

fn row() -> Row {
    return Row { cells: [], words: [], n: 0 }
}

fn book() -> Book {
    return Book { sheet: Sheet { rows: [row(), row()], last: row() } }
}

let mut books: Array<Book> = []
let mut one: Book = Book { sheet: Sheet { rows: [], last: Row { cells: [], words: [], n: 0 } } }

fn global(i: Int64, j: Int64) {
    for k in 0..5 {
        books[i].sheet.last.cells.push(k)
        books[i].sheet.last.words.push("w\{k}")
        books[i].sheet.rows[j].cells.push(k * 2)
        books[i].sheet.rows[j].words.push("r\{k}")
        one.sheet.last.cells.push(k * 3)
        one.sheet.rows[j].words.push("o\{k}")
        books[i].sheet.rows[j].n += k
        books[i].sheet.rows[j].cells[k] += 1
    }
    books[i].sheet.last.cells.push(books[i].sheet.last.cells[1])
    books[i].sheet.last.words.push(books[i].sheet.last.words[1].copy())
    one.sheet.rows[j].words.push("\{one.sheet.rows[j].words.length}")
    let a = books[i].sheet.last.cells.pop() ?? -1
    let b = books[i].sheet.rows[j].words.pop() ?? "none"
    let c = one.sheet.rows[j].words.pop() ?? "none"
    print("\{a} \{b} \{c}")
    show(books[i])
    show(one)
}

fn local(i: Int64, j: Int64) {
    let mut bs: Array<Book> = [book(), book()]
    for k in 0..5 {
        bs[i].sheet.last.cells.push(k)
        bs[i].sheet.rows[j].words.push("r\{k}")
        bs[i].sheet.rows[j].n += k
    }
    bs[i].sheet.rows[j].words.push(bs[i].sheet.rows[j].words[0].copy())
    let b = bs[i].sheet.rows[j].words.pop() ?? "none"
    print(b)
    show(bs[i])
}

fn show(b: Book) {
    let mut out = ""
    for r in b.sheet.rows {
        out += "[\{r.n}"
        for c in r.cells {
            out += " \{c}"
        }
        for w in r.words {
            out += " \{w}"
        }
        out += "]"
    }
    for c in b.sheet.last.cells {
        out += " \{c}"
    }
    for w in b.sheet.last.words {
        out += " \{w}"
    }
    print(out)
}

fn main() -> Int64 {
    books = [book(), book()]
    one = book()
    global(1, 0)
    local(1, 0)
    return 0
}
"#,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (
            Some(0),
            "1 r4 5\n\
             [10 1 3 5 7 9 r0 r1 r2 r3][0] 0 1 2 3 4 w0 w1 w2 w3 w4 w1\n\
             [0 o0 o1 o2 o3 o4][0] 0 3 6 9 12\n\
             r0\n\
             [10 r0 r1 r2 r3 r4][0] 0 1 2 3 4\n",
            ""
        )
    );
}

/// A record or tuple pattern over module state, an element of it and a field of
/// an element reads the place: the same call reads the same values again, and
/// the free audit finds nothing released twice.
#[test]
fn a_pattern_over_module_state_leaves_it_whole() {
    let dir = scratch("pattern-state");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r#"import { print } from "std/io"

type Pair = { a: String, b: Array<String> }
type Row = { p: Pair, t: (String, Int64) }

let mut one: Pair = Pair { a: "", b: [] }
let mut rows: Array<Row> = []

fn pair(s: String) -> Pair {
    return Pair { a: "a\{s}", b: ["b\{s}"] }
}

fn row(s: String) -> Row {
    return Row { p: pair(s), t: ("t\{s}", 7) }
}

fn show(i: Int64) {
    let Pair { a, b } = one
    let Row { p: Pair { a: c, b: d }, t: (s, n) } = rows[i]
    let (u, _) = rows[i].t
    print("\{a} \{b[0]} \{c} \{d[0]} \{s} \{n} \{u}")
    match rows[i].p {
        Pair { a: e, b: f } => print("\{e} \{f[0]}")
    }
}

fn swap(i: Int64) {
    let Pair { a, b } = rows[i].p.copy()
    let (s, n) = rows[i].t.copy()
    rows[i] = row("9")
    one = Pair { a: a, b: b }
    rows[0].t = (s, n + 1)
}

fn main() -> Int64 {
    one = pair("1")
    rows = [row("2"), row("3")]
    show(1)
    show(1)
    swap(1)
    show(0)
    show(1)
    return 0
}
"#,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (
            Some(0),
            "a1 b1 a3 b3 t3 7 t3\na3 b3\n\
             a1 b1 a3 b3 t3 7 t3\na3 b3\n\
             a3 b3 a2 b2 t3 8 t3\na2 b2\n\
             a3 b3 a9 b9 t9 7 t9\na9 b9\n",
            ""
        )
    );
}

/// `?` on a binding hands on a record or a union the binding holds, before the
/// binding's release frees it.
#[test]
fn a_try_of_a_binding_keeps_its_failure() {
    let dir = scratch("try-held");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r#"import { print } from "std/io"

type Lost = { why: String }
type Refused = { code: String, why: String }
type Fault = Lost | Refused

fn next(n: Int64) -> Result<Int64, Fault> {
    if n == 3 {
        return Err(Lost("lost \{n}"))
    }
    return if n > 3 { Err(Refused { code: "c\{n}", why: "why \{n}" }) } else { Ok(n) }
}

fn single(n: Int64) -> Result<Int64, Lost> {
    return if n > 2 { Err(Lost("one \{n}")) } else { Ok(n) }
}

fn thru(n: Int64) -> Result<Int64, Fault> {
    let rows = ["row \{n}"]
    let came = next(n)
    let m = came?
    return Ok(m + rows.length)
}

fn alone(n: Int64) -> Result<Int64, Lost> {
    let came = single(n)
    let m = came?
    return Ok(m)
}

fn looped(from: Int64) -> Result<Int64, Fault> {
    let mut n = from
    while true {
        let came = next(n)
        n += came?
    }
    return Ok(n)
}

fn said(r: Result<Int64, Fault>) -> String {
    return match r {
        Ok(n) => "\{n}",
        Err(e) => match e { Lost(why) => why.copy(), Refused(code, why) => code + " " + why },
    }
}

fn main() -> Int64 {
    let kept = [thru(1), thru(3), thru(4), looped(1), looped(2)]
    let one = alone(3)
    for r in kept {
        print(said(r))
    }
    print(match one { Ok(n) => "\{n}", Err(e) => e.why.copy() })
    return 0
}
"#,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (
            Some(0),
            "2\nlost 3\nc4 why 4\nc4 why 4\nc4 why 4\none 3\n",
            ""
        )
    );
}

/// A call may change one field and read another field of the same value: the two
/// are apart, at any depth, and what it reads is neither copied nor released.
#[test]
fn a_call_changes_one_field_and_reads_another() {
    let dir = scratch("two-fields");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r##"import { print } from "std/io"

type Pen = { ink: String, width: Int64 }
type Page = { lines: Array<String>, pen: Pen, old: Array<Pen> }
type Book = { page: Page, name: Pen }

fn draw(lines: modify Array<String>, pen: Pen, n: Int64) {
    for i in 0..n {
        lines.push("\{pen.ink}\{pen.width + i}")
    }
}

fn swap(pen: modify Pen, old: Pen) {
    pen = Pen { ink: old.ink + "!", width: old.width }
    print("\{old.ink} \{pen.ink}")
}

fn grow(old: modify Array<Pen>, p: Pen) {
    for i in 0..9 {
        old.push(Pen { ink: p.ink + "o", width: i })
    }
    print("\{p.ink} \{old.length}")
}

fn change(p: modify Page, by: Pen) {
    p.pen = Pen { ink: by.ink + "p", width: by.width }
    grow(p.old, p.pen)
}

fn fill(b: modify Book) {
    draw(b.page.lines, b.page.pen, 3)
    draw(b.page.lines, b.name, 2)
    swap(b.page.pen, b.name)
    swap(b.name, b.page.pen)
    change(b.page, b.name)
}

fn main() -> Int64 {
    let mut b = Book { page: Page { lines: [], pen: Pen { ink: "a", width: 1 }, old: [] }, name: Pen { ink: "n", width: 7 } }
    fill(b)
    draw(b.page.lines, b.page.pen, 1)
    for l in b.page.lines { print(l) }
    return 0
}
"##,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (
            Some(0),
            "n n!\nn! n!!\nn!!p 9\na1\na2\na3\nn7\nn8\nn!!p7\n",
            ""
        )
    );
}

/// The other forms that end a function with a value a binding holds: an
/// `Option`, a `return` of what a `match` borrowed, a `?` in a block lambda and
/// in an argument, and a failure that owns an array of records and a map.
#[test]
fn each_form_that_hands_on_a_held_failure_keeps_it() {
    let dir = scratch("try-forms");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r#"import { print } from "std/io"

type Row = { name: String, n: Int64 }
type Many = { rows: Array<Row>, by: Map<String, String> }
type Why = { text: String }

fn many(n: Int64) -> Result<String, Many> {
    if n > 2 {
        return Err(Many { rows: [Row { name: "r\{n}", n: n }, Row { name: "s\{n}", n: 1 }], by: ["k\{n}": "v\{n}"] })
    }
    return Ok("ok \{n}")
}

fn why(n: Int64) -> Result<String, Why> {
    return if n > 2 { Err(Why("why \{n}")) } else { Ok("fine \{n}") }
}

fn row(n: Int64) -> Option<Row> {
    return if n > 2 { None } else { Some(Row { name: "o\{n}", n: n }) }
}

fn held(n: Int64) -> Result<String, Many> {
    let came = many(n)
    let s = came?
    return Ok(s + "!")
}

fn option(n: Int64) -> Option<Row> {
    let came = row(n)
    let r = came?
    return Some(Row { name: r.name + "+", n: r.n + 1 })
}

fn matched(n: Int64) -> Result<String, Why> {
    let came = why(n)
    match came {
        Ok(s) => print("saw \{s}"),
        Err(e) => print("saw \{e.text}"),
    }
    return came
}

fn with(n: Int64, f: fn(Int64) -> Result<String, Why>) -> Result<String, Why> {
    return f(n)
}

fn lambda(n: Int64) -> Result<String, Why> {
    return with(n, k -> {
        let came = why(k)
        let s = came?
        return Ok("in \{s}")
    })
}

fn joined(a: String, b: String) -> String {
    return a + "," + b
}

fn argument(n: Int64) -> Result<String, Why> {
    let a = why(1)
    let b = why(n)
    return Ok(joined(a?, b?))
}

fn said(r: Result<String, Why>) -> String {
    return match r { Ok(s) => s.copy(), Err(e) => "no: " + e.text }
}

fn main() -> Int64 {
    for n in [1, 3] {
        let m = held(n)
        match m {
            Ok(s) => print(s),
            Err(e) => print("\{e.rows.length} \{e.rows[0].name} \{e.rows[1].name} \{e.by["k3"] ?? "none"}"),
        }
        let o = option(n)
        print(match o { Some(r) => "\{r.name} \{r.n}", None => "none" })
        print(said(matched(n)))
        print(said(lambda(n)))
        print(said(argument(n)))
    }
    return 0
}
"#,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (
            Some(0),
            "ok 1!\no1+ 2\nsaw fine 1\nfine 1\nin fine 1\nfine 1,fine 1\n\
             2 r3 s3 v3\nnone\nsaw why 3\nno: why 3\nno: why 3\nno: why 3\n",
            ""
        )
    );
}

/// A generic parameter of a record type written in place binds by the fields of
/// the argument, whatever its name and its other fields, and so does a payload.
#[test]
fn a_generic_record_parameter_binds_by_the_fields_of_the_argument() {
    let dir = scratch("record-parameter");
    let file = dir.join("s.vyrn");
    std::fs::write(
        &file,
        r##"import { print } from "std/io"
type Box<T> = { value: T }
type Two<T> = { tag: String, value: T }
type Deep<T> = { box: Box<T>, value: Array<T> }
type W<T> = { value: { v: T } }
type Empty = {}
type Wrap<T> = Empty | W<T>
type Name = { n: Bool, v: String }
fn said<T: Show>(x: Wrap<T>) -> String { return match x { Empty => "none", W(c) => "\{c.v}" } }
fn both<T: Copy, U: Show>(b: { value: Array<T> }, c: { tag: U }) -> String { return "\{b.value.length} \{c.tag}" }
fn main() -> Int64 {
    print(both(Deep { box: Box { value: "q" }, value: ["a", "b"] }, Two { tag: "tt" + "x", value: 3 }))
    let f: fn(Box<Int64>) -> Int64 = b -> b.value
    print("\{f(Box { value: 9 })}")
    print(said(W(Name { n: true, v: "a" + "b" })))
    return 0
}
"##,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        (out.status.code(), text.as_ref(), err.as_ref()),
        (Some(0), "2 ttx\n9\nab\n", "")
    );
}

/// The result of a rebuilding call under a name of its own is freed once, and a later store into
/// the receiver, or into the field it was taken from, does not reach it.
#[test]
fn a_rebuilt_value_with_its_own_name_is_freed_and_shares_no_storage() {
    let dir = scratch("rebuilt");
    let file = dir.join("rebuilt.vyrn");
    std::fs::write(
        &file,
        r##"import { print } from "std/io"
import { SmallArray } from "std/collections/small-array"
type R = { xs: Array<String>, s: SmallArray<String, 2>, m: Map<String, Int64> }

fn returned(n: Int64) -> Array<String> {
    let e: Array<String> = ["\{n}"]
    let k = e.push("\{n}b").push("\{n}c")
    return k
}

fn each(h: Array<String>, n: Int64) -> Int64 {
    let a = h.copy().push("\{n}")
    let b = h.copy().reserve(40)
    let c = h.copy().append(["\{n}"])
    let d = h.copy().clear()
    let e = h.copy().copyFrom(h)
    let m: Map<String, Int64> = ["\{n}": 1]
    let t = m.tally("\{n}t", 2)
    return a.length + b.length * 10 + c.length * 100 + d.length * 1000 + e.length * 10000 + t.length * 100000
}

fn looped(n: Int64) -> Int64 {
    let mut t = 0
    let mut i = 0
    let mut acc: Array<String> = []
    while true {
        i += 1
        let e: Array<String> = ["\{i}"]
        let k = e.push("\{i}x")
        let next = acc.push("\{i}")
        acc = next.reserve(9)
        if i == 2 { continue }
        if i == n { break }
        t += k.length
    }
    return t * 10 + acc.length
}

fn field(n: Int64) -> String {
    let mut r = R { xs: ["\{n}a"], s: ["\{n}c"], m: ["\{n}": 1] }
    let q = r.xs.push("\{n}b")
    r.s.push("\{n}d")
    let s = r.s.copy()
    let m = r.m.tally("\{n}t", 2)
    r.xs = ["\{n}z"]
    r.s = ["\{n}z"]
    r.m = [:]
    return "\{q[0]} \{q.length} \{s[0]} \{s.length} \{m.length} \{r.xs[0]} \{r.s[0]} \{r.m.length}"
}

fn again(n: Int64) -> String {
    let mut e: Array<String> = ["\{n}"]
    let k = e.push("\{n}b")
    e = ["\{n}z"]
    e.push("\{n}y")
    let mut s: SmallArray<String, 2> = ["\{n}"]
    s.push("\{n}b")
    s.push("\{n}c")
    let t = s.copy()
    s = ["\{n}z"]
    return "\{k[0]} \{k.length} \{e[0]} \{e.length} \{t[0]} \{t.length} \{s[0]} \{s.length}"
}

fn main() -> Int64 {
    print(returned(1)[2])
    print(each(["\{7}"], 3))
    print(looped(4))
    print(field(5))
    print(again(6))
    return 0
}
"##,
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert_eq!(
        (out.status.code(), text.as_str(), err.as_ref()),
        (
            Some(0),
            "1c\n210212\n44\n5a 2 5c 2 2 5z 5z 0\n6 2 6z 2 6 3 6z 1\n",
            ""
        )
    );
}

/// A loop over a map nobody else owns copies its keys and is then done with the map, on
/// every way out of the loop.
#[test]
fn a_map_only_the_loop_owns_is_released_once() {
    let dir = scratch("looped");
    let file = dir.join("m.vyrn");
    std::fs::write(
        &file,
        "import { print } from \"std/io\"\n\
         fn made(n: Int64) -> Map<String, Int64> {\n    \
             let mut m: Map<String, Int64> = [:]\n    \
             for i in 0..n { m[\"k\\{i}\"] = i }\n    return m\n}\n\
         fn first(n: Int64) -> Int64 {\n    \
             for k in made(n) { if k == \"k2\" { return k.byteLength } }\n    return 0\n}\n\
         fn main() -> Int64 {\n    let mut out: Array<String> = []\n    \
             for k in made(3) { out.push(k) }\n    let m = made(2)\n    \
             for k in consume m { out.push(k) }\n    \
             for k in made(4) { if k == \"k1\" { break } out.push(k) }\n    \
             print(\"\\{out.length} \\{first(4)}\")\n    return 0\n}\n",
    )
    .unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
        ),
        (Some(0), "6 2\n".to_string()),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_loop_over_a_map_asks_for_holes_once() {
    let body = wat_func_containing(
        "fn total(m: Map<Int64, Int64>) -> Int64 {\n\
         let mut s = 1234567\n\
         for k in m {\n\
         s = s + k\n\
         }\n\
         return s\n\
         }\n\
         fn main() -> Int64 {\n\
         let m: Map<Int64, Int64> = [1: 2, 3: 4]\n\
         return total(m)\n\
         }\n",
        MARK,
    );
    // The loop over a map with holes, then the one over a map without: the second
    // finds its keys with no call and no branch but the loop's own two.
    let loops: Vec<&str> = body.split("loop ;;").skip(1).collect();
    let [holed, whole] = loops.as_slice() else {
        panic!("expected two loops:\n{body}");
    };
    let whole = &whole[..whole.find(" end").expect("a loop ends")];
    assert!(holed.contains("call "), "{body}");
    assert!(
        !whole.contains("call ") && !whole.contains(" if "),
        "{body}"
    );
    assert_eq!(whole.matches("br").count(), 2, "{body}");
}

/// A local of the same name makes the link rename the function, which the host does not see.
#[test]
fn a_host_finds_an_export_by_the_name_its_module_wrote() {
    let dir = scratch("host-export-name");
    let (lib, file) = (dir.join("lib.vyrn"), dir.join("p.vyrn"));
    std::fs::write(
        lib,
        "export extern fn refresh() -> Int64 {\n    return 1\n}\n",
    )
    .unwrap();
    std::fs::write(
        &file,
        "import * as lib from \"./lib\"\n\nfn main() -> Int64 {\n    let refresh = 4\n    \
         return lib.refresh() + refresh\n}\n",
    )
    .unwrap();
    let out = vyrn().arg("emit-wat").arg(&file).output().unwrap();
    let wat = String::from_utf8_lossy(&out.stdout);
    assert!(wat.contains("(export \"refresh\""), "{wat}");
}

/// Each `s += x` is one append in place, whatever function reads `s` between two of them.
#[test]
fn a_text_grows_in_place_beside_calls_that_read_it() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_text_grows_in_place_beside_calls_that_read_it.vyrn");
    let out = |args: &[&str]| {
        let mut c = vyrn();
        c.args(args).arg(&file).env("VYRN_LEAK_CHECK", "1");
        let out = c.output().unwrap();
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    let lowered = out(&["emit-lowered"]);
    assert_eq!(lowered.matches("@strAppend").count(), 5, "{lowered}");
    let printed = out(&["run"]);
    let (log, rest) = printed.split_once('\n').unwrap();
    assert_eq!(log.len(), 66, "{log}");
    assert!(
        rest.starts_with("qabqababqabqabab\nab\nabzz2abzzab\n"),
        "{rest}"
    );
}
