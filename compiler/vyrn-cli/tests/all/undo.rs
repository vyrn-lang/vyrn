//! What a trap leaves of module state with a `where` rule. `vyrn test` runs on after a trap, as
//! a server does, so a later test reads what an earlier one left.

use crate::common;
use common::vyrn;

fn tested(name: &str, src: &str) -> String {
    let dir = common::scratch(name);
    let file = dir.join("main.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = vyrn().arg("test").arg(&file).output().expect("vyrn test");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Each of the first tests traps after a store into a value with a rule, and no later
/// one sees that store.
#[test]
fn a_trap_in_a_group_of_stores_leaves_the_state_before_it() {
    let said = tested(
        "undo-group",
        r#"import { assertEq } from "std/assert"
type Pairs = { names: Array<Int64>, values: Array<Int64> } where names.length == values.length
type Span = { lo: Int64, hi: Int64 } where lo <= hi
type Small = Array<Int64> where value.length <= 3
type Few = { xs: Array<Int64>, n: Int64 } where xs.length <= n
type Texts = { a: Array<String>, n: Int32 } where a.length <= 2
let mut s: Pairs = Pairs { names: [7], values: [8] }
let mut sp: Span = Span { lo: 1, hi: 5 }
let mut sm: Small = [1, 2, 3]
let mut fw: Few = Few { xs: [1, 2, 3], n: 3 }
let mut tx: Texts = Texts { a: ["a", "b".repeat(3)], n: 1 }
fn add(p: modify Pairs, n: Int64) { p.names.push(n)
    p.values.push(100 / n) }
fn setLo(p: modify Span, v: Int64) { p.lo = v }
fn shift(p: modify Span, v: Int64) { p.lo += v
  p.hi += 10 / (v - 9) }
fn grow(p: modify Small, v: Int64) { p.push(v) }
fn growF(p: modify Few, v: Int64) { p.xs.push(v) }
fn setF(p: modify Few, xs: consume Array<Int64>) { p.xs = xs }
fn setT(p: modify Texts, xs: consume Array<String>) { p.a = xs }
fn branch(p: modify Span, v: Int64) {
    p.lo += 100
    if v > 3 { p.hi += 200 } else { p.hi += 1 }
}
let mut zero = 0
fn see() -> String {
    return "\{s.names} \{s.values} | \{sp.lo} \{sp.hi} | \{sm} | \{fw.xs} | \{tx.a} \{tx.a.length}"
}
test "a" { add(s, zero) }
test "b" { setLo(sp, zero + 9) }
test "b2" { shift(sp, 9 + zero) }
test "b3" { branch(sp, zero) }
test "c" { grow(sm, 1) }
test "d" { growF(fw, 1) }
test "e" { setF(fw, [4, 5, 6, 7, zero]) }
test "f" { setT(tx, ["x", "y", "z".repeat(4)]) }
test "see" { assertEq(see(), "[7] [8] | 1 5 | [1, 2, 3] | [1, 2, 3] | [a, bbb] 2") }
test "good" {
    add(s, 1)
    setLo(sp, 2)
    branch(sp, 5)
    setF(fw, [9])
    growF(fw, 8)
    setT(tx, ["x", "z".repeat(4)])
    assertEq(see(), "[7, 1] [8, 100] | 102 205 | [1, 2, 3] | [9, 8] | [x, zzzz] 2")
}
"#,
    );
    for t in ["see", "good"] {
        assert!(said.contains(&format!("test \"{t}\" ... ok")), "{said}");
    }
    assert!(said.contains("2 passed, 8 failed"), "{said}");
}

/// An element a trapped group took out is gone, so nothing may read the record again.
#[test]
fn state_that_cannot_be_put_back_is_read_no_more() {
    let said = tested(
        "undo-lost",
        r#"type Pairs = { names: Array<Int64>, values: Array<Int64> } where names.length == values.length
let mut s: Pairs = Pairs { names: [1], values: [1] }
let mut zero = 0
fn take(p: modify Pairs, n: Int64) {
    let a = p.names.pop()
    let b = p.values.swapRemove(100 / n)
}
test "takes" { take(s, zero) }
test "reads" { zero = s.values[0] }
"#,
    );
    assert!(
        said.contains("\"takes\" ... FAILED: division by zero"),
        "{said}"
    );
    let over = "an earlier trap left a value of the module's state with a broken `where` rule";
    assert!(
        said.contains(&format!("\"reads\" ... FAILED: {over}")),
        "{said}"
    );
}
