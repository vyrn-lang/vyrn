//! `vyrn why --cost` over eleven programs, each pinned in `tests/cost/`.
//!
//! The pin is the command's whole standard output, run from the repository
//! root so the header names a relative path. `VYRN_PIN=write` rewrites it.
//! Each test saves profiles in a directory of its own (`VYRN_PROFILE_DIR`), so the
//! pins do not depend on the profiles the machine's user has saved.

use crate::common;
use common::*;
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// An empty directory for the profiles of the test `name`, owned by the guard.
fn profiles(name: &str) -> Scratch {
    scratch(&format!("cost-{name}"))
}

/// The standard output of `vyrn why --cost file`, from the repository root.
fn cost(file: &str, profiles: &Path) -> String {
    let out = vyrn()
        .current_dir(root())
        .env("VYRN_PROFILE_DIR", profiles)
        .args(["why", "--cost", file])
        .output()
        .expect("vyrn why --cost");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    norm(&out.stdout)
}

/// Holds the output of `vyrn why --cost file` equal to `tests/cost/<name>.txt`, with no profile
/// saved.
fn holds(name: &str, file: &str) {
    holds_with(name, file, &profiles(name));
}

fn holds_with(name: &str, file: &str, profiles: &Path) {
    let got = cost(file, profiles);
    let pin = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/cost/{name}.txt"));
    if pin_write() {
        std::fs::write(&pin, &got).expect("write the pin");
        return;
    }
    let want = std::fs::read_to_string(&pin).unwrap_or_default();
    if let Some(diff) = first_diff(name, "pinned", &want, "reported", &got) {
        panic!("tests/cost/{name}.txt has moved; rewrite it with VYRN_PIN=write\n{diff}");
    }
}

/// A call into a generated module names it as a diagnostic does, and a `where` type a
/// generated module declares states no row and no verdict under the root's lines.
#[test]
fn a_generated_module_is_named_and_its_rules_stay_its_own() {
    holds("generated", "examples/dsl/calc.editor.vyrn");
}

/// A function that reaches a wait has `waits` in its effect set.
#[test]
fn a_waiting_function_has_waits_in_its_effect_set() {
    holds(
        "waits",
        "compiler/vyrn-cli/tests/check/a_function_that_reaches_a_wait_waits.vyrn",
    );
}

/// Nothing in `advance` or `energy` allocates, copies or keeps a check.
#[test]
fn nbody_costs_nothing_in_its_hot_loops() {
    holds("nbody", "examples/nbody.vyrn");
}

/// A call into `std/strings` counts at the calling line.
#[test]
fn knucleotide_counts_a_std_call_at_its_line() {
    holds("knucleotide", "examples/knucleotide.vyrn");
}

#[test]
fn binarytrees_allocates_in_its_constructor_call() {
    holds("binarytrees", "examples/binarytrees.vyrn");
}

/// A `mut` name rebound to a borrow stores a copy, and the report shows it.
#[test]
fn a_name_rebound_to_a_borrow_copies() {
    holds(
        "rebound",
        "compiler/vyrn-cli/tests/shapes/a-name-rebound-to-a-borrow-keeps-its-copy.vyrn",
    );
}

/// A function that holds a lambda shows what it returns, and a lambda shows
/// what its own rows owe.
#[test]
fn a_function_with_a_lambda_shows_its_contracts() {
    holds("lambdas", "compiler/vyrn-cli/tests/cost/lambdas.vyrn");
}

/// A default's rows are rows of the function it is written in, which has one verdict.
#[test]
fn a_default_costs_in_its_function() {
    holds("defaults", "compiler/vyrn-cli/tests/cost/defaults.vyrn");
}

/// Each kept check says why it stays: one function per reason (input, a call's result, a
/// parameter, a resize, a field read, a counter, unproved).
#[test]
fn a_kept_check_says_why_it_stays() {
    holds("reasons", "compiler/vyrn-cli/tests/cost/reasons.vyrn");
}

/// A parameter clause's check stands at each call: proved where the caller shows it, kept with
/// the caller's reason where it does not. The exported body proves its index from the clause.
#[test]
fn a_parameter_clause_checks_at_the_call() {
    holds("clauses", "compiler/vyrn-cli/tests/cost/clauses.vyrn");
}

/// Each cause a function that is not trap-free gives, once: a `panic`, a kept check, a call
/// through a function value, an extern, a callee and a `=~` that backtracks, whose line says it
/// backtracks; and recursion with no cause is trap-free.
#[test]
fn a_function_that_is_not_trap_free_names_its_first_cause() {
    holds("traps", "compiler/vyrn-cli/tests/cost/traps.vyrn");
}

/// A vector operation with no instruction of its own says so, and one with an
/// instruction says nothing.
#[test]
fn a_vector_operation_of_several_instructions_is_named() {
    holds("vectors", "compiler/vyrn-cli/tests/cost/vectors.vyrn");
}

/// A trap-free function says when the logic kernel proves its removed checks for the whole
/// body: a sum that wraps, a loop that needs the walk's head fact, and one that needs a copy of
/// a length, and one that reads a callee's result fact its returns show.
#[test]
fn a_whole_body_proof_of_the_removed_checks_is_named() {
    holds("whole", "compiler/vyrn-cli/tests/cost/whole.vyrn");
}

/// A whole-body proof reads a record's invariant where the record arrives, which every body
/// that hands such a record on shows: `behind` indexes one before a cursor no body moves past
/// its text.
#[test]
fn a_whole_body_proof_reads_a_record_invariant_every_body_shows() {
    holds("invariants", "compiler/vyrn-cli/tests/cost/invariants.vyrn");
}

/// A record literal over an array of records holds that array's length, and a body that hands
/// an error on with `?` still shows the record's invariant: `line` indexes a field array no body
/// moves past.
#[test]
fn a_whole_body_proof_reads_a_field_array_bound_past_a_try() {
    holds("tries", "compiler/vyrn-cli/tests/cost/tries.vyrn");
}

/// An early return where two lengths differ leaves them equal for a later loop: `same` reads
/// `b[i]` below `a.length`.
#[test]
fn a_whole_body_proof_reads_the_equality_an_early_return_leaves() {
    holds("equal", "compiler/vyrn-cli/tests/cost/equal.vyrn");
}

/// A loop that grows a list once a turn keeps its counter and the length in step: `grown`
/// ensures `n <= result.length`, so `third` reads `w[2]`.
#[test]
fn a_whole_body_proof_keeps_two_names_a_loop_writes_in_step() {
    holds("step", "compiler/vyrn-cli/tests/cost/step.vyrn");
}

/// A list stored back into a name keeps its length there: `pinned` pushes onto copies of both
/// of `Pins`'s lists and stores them, so the record's inferred invariant proves and `pathOf`
/// reads `paths[i]` below `keys.length`.
#[test]
fn a_whole_body_proof_reads_the_length_of_a_stored_list() {
    holds("pins", "compiler/vyrn-cli/tests/cost/pins.vyrn");
}

/// An inner loop's exit keeps what the outer loop knows about a list it never writes: `relax`
/// stores `w[i]` below the length its callers give, and `rounds` keeps each list's length
/// across its calls.
#[test]
fn a_whole_body_proof_keeps_an_outer_loops_facts_past_an_inner_loop() {
    holds("nested", "compiler/vyrn-cli/tests/cost/nested.vyrn");
}

/// A `for` writes its index before its body, so an inner loop starts after the write: `shared`
/// and `sorted` still know past theirs that the index is a position of `names`.
#[test]
fn a_whole_body_proof_keeps_a_for_loops_index_past_an_inner_loop() {
    holds("forloops", "compiler/vyrn-cli/tests/cost/forloops.vyrn");
}

/// A list one arm makes is bounded in that arm alone: `skipped` keeps its other bounds past
/// the arms, so its loop reads `xs`.
#[test]
fn a_whole_body_proof_keeps_only_the_list_bounds_every_arm_makes() {
    holds("arms", "compiler/vyrn-cli/tests/cost/arms.vyrn");
}

/// A clause on a row's length reads the length the model holds for it: `firsts` shows
/// `first`'s need of each row.
#[test]
fn a_whole_body_proof_reads_a_clause_on_an_inner_lists_length() {
    holds("inner", "compiler/vyrn-cli/tests/cost/inner.vyrn");
}

/// A list the arms of a `match` store has the length the taken arm gives it: `positive` reads
/// `words` below it.
#[test]
fn a_whole_body_proof_reads_the_length_an_arm_stores() {
    holds("joined", "compiler/vyrn-cli/tests/cost/joined.vyrn");
}

/// An array literal of records sets the length of the array it makes: `pairs` ensures
/// `result.length >= 2`, so `second` reads `pairs()[1]`.
#[test]
fn a_whole_body_proof_reads_the_length_of_an_array_literal_of_records() {
    holds("records", "compiler/vyrn-cli/tests/cost/records.vyrn");
}

/// A private function's entry fact, which each caller shows at its call,
/// lets a whole-body proof read an index bound the callers keep.
#[test]
fn a_whole_body_proof_reads_an_entry_fact_every_caller_shows() {
    holds("entries", "compiler/vyrn-cli/tests/cost/entries.vyrn");
}

/// A callee's result fact, which each of its returns shows, lets a
/// caller's whole-body proof read the bound of an index it computes.
#[test]
fn a_whole_body_proof_reads_a_result_fact_every_return_shows() {
    holds("posts", "compiler/vyrn-cli/tests/cost/posts.vyrn");
}

/// Each rule a function fails as a kernel, once and in the order checked, and a kernel of each
/// form: native with 32-bit integers alone and with a counter loop and a `read` array, packed,
/// emulated, and emulated by a callee's form.
#[test]
fn a_function_that_is_no_kernel_names_its_first_rule() {
    holds("kernels", "compiler/vyrn-cli/tests/cost/kernels.vyrn");
}

/// A call that runs a kernel names each array a GPU gets a copy of: under a device that is a type
/// parameter, of a record's fields, and of a value with no name. One the device holds has no row.
#[test]
fn a_kernel_names_the_arrays_it_copies() {
    holds("sends", "compiler/vyrn-cli/tests/cost/sends.vyrn");
}

/// `vyrn run --profile` saves its counts, and `why --cost` prints them beside the rows whose
/// source and imports it ran.
#[test]
fn the_last_run_shows_beside_the_rows() {
    let dir = profiles("last-run");
    let run = vyrn()
        .current_dir(root())
        .env("VYRN_PROFILE_DIR", &*dir)
        .args(["run", "--profile", "examples/knucleotide.vyrn"])
        .stdin(std::fs::File::open(root().join("examples/knucleotide.stdin")).unwrap())
        .output()
        .expect("vyrn run --profile");
    assert!(run.status.success(), "{}", norm(&run.stderr));
    holds_with("knucleotide-last-run", "examples/knucleotide.vyrn", &dir);
}

/// `word` renders a number into a String and concatenates: 2 blocks, 48 bytes per call.
const WORD: &str = "fn word(n: Int64) -> String {
    return \"w\\{n}\"
}

fn main() -> Int64 {
    print(word(7))
    return 0
}
import { print } from \"std/io\"\n";

/// An edit to the source after the run makes the profile stale: one line says so, and no row
/// carries a count.
#[test]
fn an_edited_source_makes_the_last_run_stale() {
    let dir = profiles("stale");
    let src_dir = scratch("cost-stale-src");
    let src = src_dir.join("stale.vyrn");
    let text = WORD;
    std::fs::write(&src, text).unwrap();
    let file = src.to_string_lossy().replace('\\', "/");
    let run = vyrn()
        .env("VYRN_PROFILE_DIR", &*dir)
        .args(["run", "--profile", &file])
        .output()
        .expect("vyrn run --profile");
    assert!(run.status.success(), "{}", norm(&run.stderr));
    let fresh = cost(&file, &dir);
    assert!(fresh.contains("last run: 2 blocks, 48 bytes"), "{fresh}");
    std::fs::write(&src, format!("{text}\n")).unwrap();
    let stale = cost(&file, &dir);
    assert!(stale.contains("profile: stale"), "{stale}");
    assert!(!stale.contains("last run"), "{stale}");
}

/// `s += ..` grows the text in the place that keeps it: a local, a `modify` parameter, a
/// field, an array element, a map's entry and module state. Each append allocated a text of its
/// own before, 36 MB in all, for every place but the local and module state. std/web joins the
/// header lines of one name this way, so a copy per line would cost the square of a head.
#[test]
fn an_append_grows_the_text_in_the_place_that_keeps_it() {
    let (out, blocks) = profiled(
        "append-places",
        r#"type Out = { text: String, n: Int64 }
let mut kept = ""
fn field(o: modify Out) { o.text += "hello world" }
fn toState() { kept += "hello world" }
fn param(s: modify String) { s += "hello world" }
fn main() -> Int64 {
    let mut o = Out { text: "", n: 0 }
    let mut xs = ["", ""]
    let mut p = ""
    let mut m: Map<String, String> = [:]
    for i in 0..1000 {
        field(o)
        o.text += "hello world"
        xs[1] += "hello world"
        toState()
        param(p)
        m.getOrInsert("a", "") += "hello world"
    }
    print("\{o.text.byteLength} \{xs[1].byteLength} \{kept.byteLength} \{p.byteLength} \{(m["a"] ?? "").byteLength}")
    return 0
}
import { print } from "std/io"
"#,
    );
    assert_eq!(out, "22000 11000 11000 11000 11000");
    assert!(blocks < 100, "{blocks} blocks");
}

/// `bytes(text)` copies only where the program keeps or changes the bytes, or changes the
/// text while it reads them.
#[test]
fn bytes_that_are_only_read_are_the_texts_own() {
    let (out, blocks) = profiled(
        "bytes-read",
        r#"import { print } from "std/io"
type Doc = { text: String, n: Int64 }
fn sum(text: String) -> Int64 {
    let mut n = 0
    for b in bytes(text) { n += Int64(b) }
    return n
}
fn field(d: Doc) -> Int64 {
    let bs = bytes(d.text)
    return bs.length + Int64(bs[0])
}
fn changed(text: String) -> Array<UInt8> {
    let mut bs = bytes(text)
    bs[0] = 'z'
    return bs
}
fn while_it_changes(d: modify Doc) -> Int64 {
    let bs = bytes(d.text)
    d.text = "-"
    return Int64(bs[1])
}
fn main() -> Int64 {
    let text = "ab"
    let mut d = Doc { text: "ab", n: 0 }
    let mut n = 0
    for i in 0..1000 { n += sum(text) + field(d) }
    let kept = changed(text)
    print("\{n} \{kept[0]} \{text} \{while_it_changes(d)} \{d.text}")
    return 0
}
"#,
    );
    assert_eq!(out, "294000 122 ab 98 -");
    assert!(blocks < 50, "{blocks} blocks");
}

/// A call in an append that may write the place runs after the sum before it is made.
#[test]
fn an_append_to_state_that_a_part_writes_joins_first() {
    let (out, _) = profiled(
        "append-state",
        r#"import { print } from "std/io"
let mut kept = "k"
fn grow() -> String {
    kept += "grown"
    return "!"
}
fn own(s: modify String) -> String {
    s += "own"
    return "?"
}
fn main() -> Int64 {
    kept = kept + "a" + grow() + kept
    let mut t = "t"
    t = t + "b" + own(t) + t
    print("\{kept} \{t}")
    return 0
}
"#,
    );
    assert_eq!(out, "ka!kgrown tb?town");
}

/// A part of an append may be the text that grows, and a literal never grows in place.
#[test]
fn an_append_reads_its_parts_before_the_text_grows() {
    let (out, _) = profiled(
        "append-parts",
        r#"type Out = { text: String, n: Int64 }
fn around(s: modify String) { s = s + "a" + s }
fn twice(s: modify String) { s += s }
fn field(o: modify Out) { o.text = o.text + "b" + o.text + "c" }
fn lit(o: modify Out) {
    o.text = "start"
    o.text += "!"
}
fn pair(xs: modify Array<String>, i: Int64) where i >= 0 && i + 1 < xs.length {
    xs[i] = xs[i] + xs[i + 1] + xs[i]
}
fn main() -> Int64 {
    let mut p = "p"
    around(p)
    twice(p)
    let mut o = Out { text: "o", n: 0 }
    field(o)
    field(o)
    let texts = o.text.copy()
    lit(o)
    let mut xs = ["x", "y", "z"]
    for i in 0..2 { pair(xs, i) }
    let mut held = o.text
    held += "?"
    held += held
    print("\{p} \{texts} \{o.text} \{xs[0]} \{xs[1]} \{held}")
    return 0
}
import { print } from "std/io"
"#,
    );
    assert_eq!(out, "pappap obocbobocc start! xyx yzy start!?start!?");
}

/// What `src` prints under the profiler, and how many blocks it allocated. It leaves none.
fn profiled(name: &str, src: &str) -> (String, u64) {
    let dir = profiles(name);
    let scratch = scratch(&format!("cost-{name}"));
    let file = scratch.join("program.vyrn");
    std::fs::write(&file, src).unwrap();
    let run = vyrn()
        .env("VYRN_PROFILE_DIR", &*dir)
        .args(["run", "--profile"])
        .arg(&file)
        .output()
        .expect("vyrn run --profile");
    let all = format!("{}\n{}", norm(&run.stdout), norm(&run.stderr));
    assert!(run.status.success(), "{all}");
    assert!(all.contains("live blocks at exit 0"), "{all}");
    let blocks = (all.split(" blocks;").next())
        .and_then(|t| t.rsplit(' ').next())
        .and_then(|n| n.replace(',', "").parse().ok())
        .unwrap_or_else(|| panic!("no block count in {all}"));
    let out = norm(&run.stdout).lines().next().unwrap_or("").to_string();
    (out, blocks)
}

/// One goal of a proof, split into cases again and again, stays near the cap
/// on what the walk reads. With no bound inside a goal the first body reads
/// 946,019 facts and the second 3,656,667, and one with a fourth test takes
/// minutes, so each ceiling lies between that and what it reads now (814,429
/// and 2,341,665). The count is the same on every machine.
#[test]
fn a_goal_of_many_cases_stays_within_the_proof_s_cap() {
    let xs = "0, 255, 0, 1, 254, 1, 128, 3, 111, 157, 11, 137, 245, 195, 102, 88, 184, 122, 164, 247, 73, 214, 245, 105, 239, 14, 246, 37, 204, 23, 239, 136";
    let ys = "1, 22, 50, 192, 0, 255, 255, 145, 45, 1, 255, 31, 92, 123, 127, 128, 128, 214, 192, 211, 82, 3, 128, 76, 3, 226, 95, 1, 1, 151, 211, 136";
    let dir = common::scratch("cost-many-cases");
    let read = |tests: usize| -> u64 {
        let test = "            if ys[k] != x - y || ys[k] != x + y { bad += 1 }\n";
        let src = format!(
            "import {{ print }} from \"std/io\"
fn check() -> Int64 {{
    let xs: Array<UInt8> = [{xs}]
    let ys: Array<UInt8> = [{ys}]
    let mut bad = 0
    let mut i = 0
    while i + 16 <= xs.length {{
        for k in 0..16 {{
            let (x, y) = (xs[i + k], ys[i + k])
{}        }}
        i += 16
    }}
    return bad
}}
fn main() -> Int64 {{ print(check()); return 0 }}
",
            test.repeat(tests)
        );
        let file = dir.join(format!("t{tests}.vyrn"));
        std::fs::write(&file, src).unwrap();
        let out = vyrn()
            .env("VYRN_BUILD_PROFILE", "1")
            .env("VYRN_GEN_CACHE_DIR", dir.join(format!("cache{tests}")))
            .args(["build", "--target", "wasm", "-o"])
            .arg(dir.join("t.wasm"))
            .arg(&file)
            .output()
            .expect("vyrn build");
        let table = String::from_utf8_lossy(&out.stderr);
        let row = table
            .lines()
            .find_map(|l| l.strip_prefix("vcgen: facts read"));
        let count = row.and_then(|r| r.split_whitespace().next()?.parse().ok());
        count.unwrap_or_else(|| panic!("no count of the facts read:\n{table}"))
    };
    let (one, three) = (read(1), read(3));
    assert!(one < 880_000, "{one} facts read for one test");
    assert!(three < 3_000_000, "{three} facts read for three tests");
}
