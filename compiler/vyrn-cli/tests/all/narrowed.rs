//! A type with a `where` over a layout of more than one word, a `Map` or an `Array<T, N>`:
//! its value is the base's own, moved or copied, and checked wherever it is made.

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

fn run(last: &str) -> (Option<i32>, String, String) {
    let dir = scratch("narrowed");
    let file = dir.join("n.vyrn");
    std::fs::write(&file, PROGRAM.replace("BROKEN", last)).unwrap();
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
