//! Tests JSON's two writers. The inline suites of `std/json` and `std/json/reader`
//! run in `std_suite.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::common;

fn repo_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap()
}

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

/// JSON has no `NaN` and no infinity, so `toJson` panics rather than write one. That
/// a `JsonNumber` holds nothing else is a test of `std/json`.
#[test]
fn to_json_refuses_a_float_that_is_no_json_number() {
    let dir = common::scratch("json-badnum");
    for (name, ty, value, word) in [
        ("nan", "Float64", "0.0 / 0.0", "NaN"),
        ("inf", "Float64", "1.0 / 0.0", "inf"),
        ("minus-inf", "Float32", "Float32(-1.0 / 0.0)", "-inf"),
    ] {
        let file = dir.join(format!("{name}.vyrn"));
        std::fs::write(
            &file,
            format!(
                "import {{ print }} from \"std/io\"\n\
                 type R = {{ x: {ty} }}\n\
                 fn main() -> Int64 {{\n    print(toJson(R {{ x: {value} }}))\n    return 0\n}}\n"
            ),
        )
        .unwrap();
        let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "`{value}` was written:\n{text}");
        assert!(
            text.contains(&format!("json: `{word}` is not a number JSON can hold")),
            "`{value}`: unexpected failure:\n{text}"
        );
    }
}

/// `fromJson` fills private fields, so the types of a `JsonNumber` alone keep a decoded one
/// valid: with no bound on the places, a document of 85 bytes made `emit` write 300 MB.
#[test]
fn a_decoded_json_number_is_one_json_can_hold() {
    let placed = |digits: &str, places: &str| {
        format!("{{\"PlacedNumber\":{{\"digits\":{digits},\"places\":{places}}}}}")
    };
    let written = |text: &str| format!("{{\"WrittenNumber\":{{\"text\":\"{text}\"}}}}");
    let forms = [
        (placed("12", "1"), "1.2"),
        (placed("12", "300000000"), "refused"),
        (placed("12", "256"), "refused"),
        (placed("12", "-1"), "refused"),
        (written("1e3"), "1e3"),
        (written("1,2"), "refused"),
    ];
    let mut src = String::from(
        "import { print } from \"std/io\"\nimport { Json, emit } from \"std/json\"\n\
         type Box = { x: Json }\n\
         fn show(s: String) {\n    match fromJson<Box>(s) {\n        Valid(b) => print(emit(b.x)),\n        \
         Invalid(e) => print(\"refused\"),\n    }\n}\nfn main() -> Int64 {\n",
    );
    for (form, _) in &forms {
        let doc = format!("{{\"x\":{{\"JNum\":{{\"value\":{{\"form\":{form}}}}}}}}}");
        src += &format!("    show({doc:?})\n");
    }
    src += "    return 0\n}\n";
    let dir = common::scratch("json-decoded-number");
    let file = dir.join("main.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    let want: Vec<&str> = forms.iter().map(|(_, want)| *want).collect();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        want,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A program that mentions `toJson` links `std/json` without saying so.
/// Every name here is one `std/json` also declares; the case `JStr` is the
/// sharpest, since a clash with a name of a linked module is otherwise refused.
#[test]
fn an_injected_runtime_module_cannot_collide_with_the_users_names() {
    let dir = common::scratch("m2b-inject");
    let file = dir.join("collide.vyrn");
    std::fs::write(
        &file,
        "type Mine = {} type JStr = { value: String } type Json = Mine | JStr\n\
         type P = { n: Int64 }\n\
         fn emit(x: Int64) -> String { return \"user emit \" + x.toString() }\n\
         fn hex2(b: Int64) -> String { return \"user hex2\" }\n\
         fn emitString(s: String) -> String { return \"user emitString\" }\n\
         fn main() -> Int64 {\n\
         print(emit(7))\n\
         print(hex2(3))\n\
         print(emitString(\"q\"))\n\
         let j: Json = JStr(\"v\")\n\
         print(match j { Mine => \"mine\", JStr(s) => s })\n\
         print(toJson(P { n: 5 }))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
    )
    .unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "collision program failed:\n{combined}"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        "user emit 7\nuser hex2\nuser emitString\nv\n{\"n\":5}\n",
        "the user's own names must win, and `toJson` must still work:\n{combined}"
    );
}

/// Nothing else runs an example's `test` blocks, so without this row the pins in
/// `examples/jsonbytes.vyrn` are decoration.
#[test]
fn tojson_byte_pins_hold() {
    let example = repo_file("examples/jsonbytes.vyrn");
    let out = vyrn()
        .arg("test")
        .arg(&example)
        .output()
        .expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "toJson byte pins failed:\n{combined}");
    assert!(
        combined.contains("7 passed, 0 failed"),
        "expected 7 green pins:\n{combined}"
    );
}

/// `emitArr`/`emitObj` end with `return out + "]"`; if the in-place append
/// refuses that name, every element copies the whole result so far.
///
/// The pin is a ratio between two sizes, not a duration, so a loaded machine
/// slows both sides. Four times the elements costs four times the work when
/// appending in place and sixteen when copying; the threshold sits between.
#[test]
fn the_json_writer_does_not_copy_once_per_element() {
    const N: usize = 20_000;
    let dir = common::scratch("json-linear");
    let best_of_3 = |name: &str, n: usize| -> std::time::Duration {
        let src = format!(
            "fn main() -> Int64 {{\n\
             let mut a: Array<Int64> = []\n\
             let mut i = 0\n\
             while i < {n} {{ a.push(i)  i = i + 1 }}\n\
             print(toJson(a).byteLength)\n\
             return 0\n\
             }}\nimport {{ print }} from \"std/io\"\n"
        );
        let file = dir.join(format!("{name}.vyrn"));
        std::fs::write(&file, src).unwrap();
        (0..3)
            .map(|_| {
                let t = std::time::Instant::now();
                let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let small = best_of_3("linear-small", N);
    let big = best_of_3("linear-big", 4 * N);
    assert!(
        big.as_secs_f64() < 8.0 * small.as_secs_f64(),
        "`toJson` is copying its accumulator per element: {big:?} for {} \
         elements against {small:?} for {N}",
        4 * N
    );
}

/// `examples/jsondecbytes.vyrn` pins `fromJson`'s `Issue`s, their order and the
/// parse-error wording, where two readers differ. One block pins three rows where
/// `std/json/reader` reads the same input differently.
#[test]
fn fromjson_byte_pins_hold() {
    let example = repo_file("examples/jsondecbytes.vyrn");
    let out = vyrn()
        .arg("test")
        .arg(&example)
        .output()
        .expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "fromJson byte pins failed:\n{combined}"
    );
    assert!(
        combined.contains("10 passed, 0 failed"),
        "expected 10 green pins:\n{combined}"
    );
}

/// A synthesized decoder is judged like source, and one for a scalar alias
/// answers in the alias, which is its base (#527).
#[test]
fn a_decoder_for_a_scalar_alias_is_typed_as_written() {
    let dir = common::scratch("json-alias");
    let file = dir.join("alias.vyrn");
    std::fs::write(
        &file,
        r#"type I = Int64
type U = UInt64
type F = Float64
type B = Bool
type S = String
type R = { is: Array<I>, u: U, f: F, b: B, s: S }
fn main() -> Int64 {
    match fromJson<R>("{\"is\":[1,2],\"u\":3,\"f\":0.5,\"b\":true,\"s\":\"x\"}") {
        Valid(r) => print(toJson(r)),
        Invalid(_) => print("invalid"),
    }
    return 0
}
import { print } from "std/io"
"#,
    )
    .unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"{"is":[1,2],"u":3,"f":0.5,"b":true,"s":"x"}"#,
        "{text}"
    );
}

/// A runtime module's declarations take a reserved spelling (`json$Json`)
/// however it is linked, and a declared impl row is keyed by that one type key.
/// In `loader.rs` a flattened impl method follows its type's rename, and
/// `rewrite_module_refs` rewrites the impl head; if either stops, `Json`'s
/// declared `copy` binds to a spelling nothing looks up and the check fails.
#[test]
fn a_declared_impl_in_an_injected_module_is_reached_in_both_link_modes() {
    let dir = common::scratch("0096-keys");
    let cases = [
        (
            "handonly.vyrn",
            "import { Json, emit, JStr } from \"std/json\"\n\
             fn main() -> Int64 {\n\
             let v: Json = JStr(\"a\" + \"b\")\n\
             print(emit(v.copy()))\n\
             print(emit(v))\n\
             return 0\n\
             }\nimport { print } from \"std/io\"\n",
        ),
        (
            "both.vyrn",
            "import { Json, emit, JStr } from \"std/json\"\n\
             type P = { n: Int64 }\n\
             fn main() -> Int64 {\n\
             let v: Json = JStr(\"a\" + \"b\")\n\
             print(emit(v.copy()))\n\
             print(emit(v))\n\
             print(toJson(P { n: 5 }))\n\
             return 0\n\
             }\nimport { print } from \"std/io\"\n",
        ),
    ];
    for (name, src) in cases {
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        // A copy or a release that frees the wrong thing traps under the audit.
        let run = vyrn()
            .env("VYRN_LEAK_CHECK", "1")
            .arg("run")
            .arg(&file)
            .output()
            .expect("vyrn run");
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && stdout.starts_with("\"ab\"\n\"ab\"\n"),
            "{name} did not run:\n{stdout}{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
