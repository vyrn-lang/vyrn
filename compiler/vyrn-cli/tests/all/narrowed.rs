//! A type with a `where` over a layout of more than one word, a `Map` or an `Array<T, N>`:
//! its value is the base's own, moved or copied, and checked wherever it is made. Its text
//! and its `==` are the base's too.

use crate::common;

use common::{norm, runtime_err, scratch, vyrn};

const PROGRAM: &str = r#"import { print } from "std/io"

type Few = Map<String, String> where value.length > 1

type Row = Array<Int64, 3> where value[0] > 0

type Held = { few: Few }

fn few(n: Int64) -> Few {
    let mut m: Map<String, String> = [:]
    for i in 0..n {
        m[i.toString()] = "x\{i}"
    }
    return m
}

fn row(first: Int64) -> Row {
    let a: Array<Int64, 3> = [first, 2, 3]
    return a
}

fn some() -> Option<Few> {
    return Some(["a": "1", "b": "2"])
}

fn head(r: Row) -> Int64 {
    return r[0]
}

fn main() -> Int64 {
    print(few(3).length)
    let named: Few = ["a": "1", "b": "2"]
    print(named["b"] ?? "")
    let plain: Map<String, String> = ["c": "3", "d": "4"]
    let held = Held { few: plain }
    print(held.few.length)
    let all: Array<Few> = [few(2), ["e": "5", "f": "6"]]
    print(all[1].has("f"))
    if let Some(m) = some() {
        print(m.length)
    }
    let mut a: Array<Int64, 3> = [1, 2, 3]
    let kept: Row = a
    a[0] = 9
    print("\{kept[0]} \{a[0]} \{head(a)} \{row(4)[0]}")
    print(BROKEN)
    return 0
}
"#;

const SAID: &str = "3\n2\n2\ntrue\n2\n1 9 9 4\n";

/// The text, the equality and a bounded call of a type over a container are its base's,
/// inside other values too, unless the type has an impl of its own.
const ANSWERS: &str = r#"import { print } from "std/io"

type Few = Array<Int64> where value.length <= 3
type Loud = Array<Int64> where value.length <= 3
impl Show for Loud {
    fn toString(self) -> String {
        return "loud"
    }
}
impl Eq for Loud {
    fn eq(self, other: Loud) -> Bool {
        return self.length == other.length
    }
}
type Tag = { name: String }
type Tags = Map<String, Tag> where value.length > 0
type Grid = Array<Few> where value.length > 0
protocol Sized {
    fn size2(self) -> Int64
}
impl<T> Sized for Array<T> {
    fn size2(self) -> Int64 {
        return self.length * 2
    }
}
fn twice<S: Sized>(s: S) -> Int64 {
    return s.size2()
}
fn main() -> Int64 {
    let f: Few = [1, 2]
    let l: Loud = [1, 2]
    let k: Loud = [3, 4]
    print(f)
    print(l)
    print("\{[l.copy(), k.copy()]}")
    print(l == k)
    print([l.copy()] == [k.copy()])
    let t: Tags = ["a": Tag { name: "x" }]
    let u: Tags = ["a": Tag { name: "y" }]
    print(t)
    print(t == u)
    let g: Grid = [f.copy(), [3]]
    print(g)
    print(g == g.copy())
    print(f.size2())
    print(twice(f))
    let a: any Show = f.copy()
    print(a)
    print(f != [1, 2])
    return 0
}
"#;

const ANSWERED: &str = "[1, 2]\nloud\n[loud, loud]\ntrue\ntrue\n[a: Tag { name: x }]\nfalse\n\
                        [[1, 2], [3]]\ntrue\n4\n4\n[1, 2]\nfalse\n";

fn run(last: &str) -> (Option<i32>, String, String) {
    run_of(&PROGRAM.replace("BROKEN", last))
}

fn run_of(source: &str) -> (Option<i32>, String, String) {
    let dir = scratch("narrowed");
    let file = dir.join("n.vyrn");
    std::fs::write(&file, source).unwrap();
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = runtime_err(&out.stderr);
    (out.status.code(), norm(&out.stdout), err)
}

#[test]
fn a_narrowed_layout_is_made_wherever_its_base_is() {
    let (code, said, err) = run("0");
    assert_eq!((code, said), (Some(0), format!("{SAID}0\n")), "{err}");
}

#[test]
fn a_narrowed_layout_is_checked_where_it_is_made() {
    for (last, ty) in [("few(1).length", "Few"), ("row(0)[0]", "Row")] {
        let (code, said, err) = run(last);
        assert_eq!((code, said.as_str()), (Some(1), SAID), "{err}");
        let want = format!("validation failed for `{ty}`");
        assert!(err.contains(&want), "{last}: {err}");
    }
}

#[test]
fn a_narrowed_container_answers_as_its_base() {
    let (code, said, err) = run_of(ANSWERS);
    assert_eq!((code, said.as_str()), (Some(0), ANSWERED), "{err}");
}
