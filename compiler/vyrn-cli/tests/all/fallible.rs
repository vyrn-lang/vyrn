//! `?` on a user type, where the corpus does not reach it; parity runs
//! `examples/fallible.vyrn`. The protocol is declared inline: the compiler reads
//! `Fallible` by its place in the prelude, so a program's own declaration of the name
//! replaces the prelude's.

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
    let dir = common::scratch("fallible");
    let path = dir.join(format!("{name}.vyrn"));
    std::fs::write(&path, src).unwrap();
    (dir, path)
}

/// The protocol as the prelude declares it.
const PROTOCOL: &str = "\
protocol Fallible {
    type Output
    type Failure
    fn isSuccess(self) -> Bool
    fn success(self) -> Output
    fn failure(self) -> Failure
    fn fail(f: consume Failure) -> Self
}
";

/// Two successes sharing one `Output`, and one failure whose `Failure` is a sum
/// of two, one carrying a payload.
const PRELUDE: &str = "\
type NotFound = {} type ServerError = { value: String } type Why = NotFound | ServerError

type Body = { value: String } type Created = { value: String } type Failed = { value: Why } type Http = Body | Created | Failed

impl Fallible for Http {
    type Output = String
    type Failure = Why
    fn isSuccess(self) -> Bool {
        return match self {
            Body(b) => true,
            Created(b) => true,
            Failed(w) => false,
        }
    }
    fn success(self) -> Output {
        return match self {
            Body(b) => b.copy(),
            Created(b) => b.copy(),
            Failed(w) => panic(\"unreachable\"),
        }
    }
    fn failure(self) -> Failure {
        return match self {
            Body(b) => panic(\"unreachable\"),
            Created(b) => panic(\"unreachable\"),
            Failed(w) => w.copy(),
        }
    }
    fn fail(f: consume Failure) -> Http {
        return Failed(f)
    }
}

fn say(h: Http) -> String {
    return match h {
        Body(b) => \"body \" + b,
        Created(b) => \"created \" + b,
        Failed(w) => match w {
            NotFound => \"not found\",
            ServerError(m) => \"server error: \" + m,
        },
    }
}
import { panic } from \"std/assert\"\n";

fn run(name: &str, src: &str) -> String {
    let (_dir, path) = write(name, src);
    let out = vyrn().arg("run").arg(&path).output().expect("vyrn run");
    assert!(
        out.status.success(),
        "{name} did not run:\n{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
    norm(&out.stdout)
}

/// Asserts `vyrn check` refuses `src` with a diagnostic containing `needle`.
fn rejects(name: &str, src: &str, needle: &str) {
    let (_dir, path) = write(name, src);
    let out = vyrn().arg("check").arg(&path).output().expect("vyrn check");
    let all = norm(&out.stdout) + &norm(&out.stderr);
    assert!(!out.status.success(), "{name} was accepted:\n{all}");
    assert!(
        all.contains(needle),
        "{name}: expected {needle:?}, got:\n{all}"
    );
}

/// `?` reads the failure out of a `read` parameter and `fail` rebuilds it, so
/// the payload reaches the caller intact and the operand needs no copy.
#[test]
fn a_failing_variant_propagates_with_its_payload_intact() {
    let src = format!(
        "{PROTOCOL}{PRELUDE}
fn pass(h: Http) -> Http {{
    let b = h?
    return Body(\"[\" + b + \"]\")
}}

fn main() -> Int64 {{
    print(say(pass(Body(\"one\"))))
    print(say(pass(Created(\"two\"))))
    print(say(pass(Failed(NotFound))))
    print(say(pass(Failed(ServerError(\"upstream\")))))
    return 0
}}
import {{ print }} from \"std/io\"\n"
    );
    assert_eq!(
        run("payload", &src),
        "body [one]\nbody [two]\nnot found\nserver error: upstream\n",
        "both successes unwrap to one Output; both failures propagate as themselves"
    );
}

/// `Output` is the impl head's `T`, and `?` monomorphizes per payload type.
/// `success` takes `read self`, so `Full(v) => v.copy()`: a generic impl reached
/// from `?` alone is judged too. `fail` is instantiated at the function's result,
/// so `count` returns a `Slot<String>` failure as a `Slot<Int64>`.
#[test]
fn a_generic_impl_serves_every_payload_type() {
    let src = format!(
        "{PROTOCOL}
type Full<T> = {{ value: T }} type Gone = {{ value: String }} type Slot<T> = Full<T> | Gone

impl<T> Fallible for Slot<T> {{
    type Output = T
    type Failure = String
    fn isSuccess(self) -> Bool {{
        return match self {{ Full(v) => true, Gone(m) => false }}
    }}
    fn success(self) -> Output {{
        return match self {{ Full(v) => v.copy(), Gone(m) => panic(\"unreachable\") }}
    }}
    fn failure(self) -> Failure {{
        return match self {{ Full(v) => panic(\"unreachable\"), Gone(m) => m.copy() }}
    }}
    fn fail(f: consume Failure) -> Slot<T> {{
        return Gone(f)
    }}
}}

fn twice(s: Slot<Int64>) -> Slot<Int64> {{
    let v = s?
    return Full(v * 2)
}}

fn shout(s: Slot<String>) -> Slot<String> {{
    let v = s?
    return Full(v + \"!\")
}}

fn count(s: Slot<String>) -> Slot<Int64> {{
    let v = s?
    return Full(v.byteLength)
}}

fn main() -> Int64 {{
    print(match twice(Full(21)) {{ Full(v) => v.toString(), Gone(m) => \"gone \" + m }})
    print(match twice(Gone(\"nope\")) {{ Full(v) => v.toString(), Gone(m) => \"gone \" + m }})
    print(match shout(Full(\"hi\")) {{ Full(v) => v, Gone(m) => \"gone \" + m }})
    print(match shout(Gone(\"bye\")) {{ Full(v) => v, Gone(m) => \"gone \" + m }})
    print(match count(Gone(\"none\")) {{ Full(v) => v.toString(), Gone(m) => \"gone \" + m }})
    return 0
}}
import {{ print }} from \"std/io\"\nimport {{ panic }} from \"std/assert\"\n"
    );
    assert_eq!(
        run("generic", &src),
        "42\ngone nope\nhi!\ngone bye\ngone none\n"
    );
}

/// The failure is returned through the result's own `fail`, so a result type
/// with no `Fallible` impl cannot take it.
#[test]
fn the_result_type_must_implement_fallible() {
    let src = format!(
        "{PROTOCOL}{PRELUDE}
fn takes(h: Http) -> String {{
    let b = h?
    return b
}}

fn main() -> Int64 {{
    print(takes(Failed(NotFound)))
    return 0
}}
import {{ print }} from \"std/io\"\n"
    );
    rejects(
        "result_type",
        &src,
        "`?` needs the function to return a type that implements `Fallible`, but it returns String",
    );
}

#[test]
fn a_type_with_no_impl_is_refused_and_the_message_names_the_protocol() {
    rejects(
        "no_impl",
        "\
type Body = { value: String } type NotFound = {} type Http = Body | NotFound

fn pass(h: Http) -> Http {
    let b = h?
    return Body(b)
}

fn main() -> Int64 { return 0 }
",
        "`?` needs a type that implements `Fallible`, found Http",
    );
}

/// `??` desugars to a `match` over `Success` and `Failure`. On a sum with
/// more than two variants the failure side is a wildcard over N-1 of them, and
/// `Pattern` has no wildcard; `?` never pattern-matches.
#[test]
fn nullish_does_not_follow_and_says_so_in_the_sources_own_words() {
    let src = format!(
        "{PROTOCOL}{PRELUDE}
fn main() -> Int64 {{
    let h: Http = Failed(NotFound)
    print(h ?? \"fallback\")
    return 0
}}
import {{ print }} from \"std/io\"\n"
    );
    rejects(
        "nullish",
        &src,
        "`??` works on an Option or a Result, not on Http",
    );
}

/// A bound asks for an impl that no name in the program spells: `traverse` needs the
/// `Zip` of what its function returns. Each program spells no other member of that type.
#[test]
fn a_bound_links_the_home_that_implements_it() {
    let option = "fn half(x: Int64) -> Option<Int64> {
    if x % 2 == 0 { return Some(x / 2) }
    return None
}
";
    let result = "fn half(x: Int64) -> Result<Int64, String> {
    if x % 2 == 0 { return Ok(x / 2) }
    return Err(\"odd\")
}
";
    let traverse = "match [2, 4].traverse(half)";
    let once = "match once(half)";
    let once_fn = "fn once<G<_>: Zip>(f: fn(Int64) -> G<Int64>) -> G<Int64> { return f(4) }\n";
    // The impl of a protocol that requires `Zip` asks for the `Zip` of its type.
    let mine = |ty| {
        format!(
            "protocol Mine: Zip {{}}\nimpl{ty}\n{}",
            once_fn.replace("Zip", "Mine")
        )
    };
    let arms = [
        (
            option,
            mine(" Mine for Option<_> {}"),
            "{ Some(v) => print(v), None => print(\"none\"), }",
        ),
        (
            result,
            mine("<E> Mine for Result<_, E> {}"),
            "{ Ok(v) => print(v), Err(e) => print(e), }",
        ),
    ];
    let dir = common::scratch("bounds");
    let lib = dir.join("lib.vyrn");
    std::fs::write(&lib, format!("export {once_fn}")).unwrap();
    for (half, mine, arms) in arms {
        for (head, scrutinee, want) in [
            ("", traverse, "[1, 2]"),
            (once_fn, once, "2"),
            (&mine, once, "2"),
            ("import { once } from \"./lib\"\n", once, "2"),
        ] {
            let src = format!(
                "import {{ print }} from \"std/io\"\n{head}{half}
fn main() -> Int64 {{
    {scrutinee} {arms}
    return 0
}}
"
            );
            let path = dir.join("main.vyrn");
            std::fs::write(&path, &src).unwrap();
            let out = common::vyrn().arg("run").arg(&path).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(said.trim(), want, "{src}\n{err}");
        }
    }
}

#[test]
fn an_impl_for_a_generic_type_with_no_arguments_says_so() {
    let src = "
protocol Mine { fn mine(self) -> Int64 }
impl Mine for Option { fn mine(self) -> Int64 { return 1 } }
fn main() -> Int64 { return 0 }
";
    rejects(
        "bare",
        src,
        "`Option` is generic; write `Option<...>` with type arguments",
    );
    let (_dir, path) = write("bare", src);
    let out = vyrn().arg("check").arg(&path).output().unwrap();
    assert!(!norm(&out.stderr).contains("is not supported"));
}
