//! The model gate: each function of the toy fragment (`vyrn_lower::model`)
//! that a corpus root under `examples/`, `std/` or `site/` declares, run on
//! sampled arguments twice: its model, `std/logic/body-model`'s `run`, evaluated by
//! the logic kernel, and its wasm. The two agree on every sample: the same
//! value, or both trap. A sample whose model runs out of fuel is skipped and
//! counted. The run prints the functions, the samples and the time.

use std::path::{Path, PathBuf};

use vyrn_frontend::ast::{Capability, Type};
use vyrn_lower::bodyproof::run::{self, Ended};
use vyrn_lower::{model, vcgen};

use crate::common;
use common::roots_in;

/// The loop turns the model may take before it is out of fuel.
const FUEL: u64 = 300;

/// Samples per function.
const SAMPLES: usize = 48;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The `n`th sample of an `Int64` argument `k`: the edges first, then values
/// from a fixed sequence, three in four of them between -100 and 99.
fn sample(n: usize, k: usize, bool: bool) -> i64 {
    const EDGES: [i64; 10] = [0, 1, -1, 2, 3, 10, 999, -1000, i64::MAX, i64::MIN];
    let mut x = (n as u64 * 31 + k as u64 * 7919 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 29;
    match (bool, n) {
        (true, _) => (x & 1) as i64,
        (false, n) if n < EDGES.len() => EDGES[(n + k) % EDGES.len()],
        (false, n) if n % 4 != 3 => (x % 200) as i64 - 100,
        (false, _) => x as i64,
    }
}

#[derive(Default)]
struct Tally {
    functions: Vec<String>,
    unfit: std::collections::BTreeMap<&'static str, usize>,
    agreed: usize,
    out: usize,
    /// Toy functions of a root with no `main`, which no module runs.
    no_main: usize,
    disagreed: Vec<String>,
}

/// Checks the toy functions `rel` declares and adds them to `t`.
fn gate_root(rel: &str, t: &mut Tally) {
    let path = repo_root().join(rel);
    let src = std::fs::read_to_string(&path).expect("the root reads");
    let opts = common::cli_load(&slash(&path));
    let engine = vyrn_genwasm::engine();
    let loaded = vyrn_lower::load_warned(
        &src,
        &slash(&path),
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        Some(&*engine),
    );
    let Ok((mut program, world)) = loaded.0 else {
        return;
    };
    let scalar = |ty: &Type| matches!(ty, Type::Int | Type::Bool);
    let types = vyrn_frontend::types::decl_map(&program);
    let toy: Vec<usize> = (0..program.functions.len())
        .filter(|&i| {
            let f = &program.functions[i];
            let fits = f.module.is_none()
                && f.type_params.is_empty()
                && !f.is_extern
                && !f.is_gen
                && f.name != "main"
                && scalar(&f.ret)
                && f.params.iter().all(|p| scalar(&p.ty))
                // A `modify` parameter crosses as an address, which no sample is.
                && f.params.iter().all(|p| p.capability != Capability::Modify)
                // The harness exports each toy function, and the host checks
                // no parameter clause, so the checker refuses one there.
                && f.params.iter().all(|p| p.clause.is_none());
            let Some(body) = world.body_of(&f.name).filter(|_| fits) else {
                return false;
            };
            // A model that leaves a row any value holds every run the row
            // may take, which one run of the wasm cannot match.
            let built = model::Slots::of(body, &types).and_then(|slots| {
                model::prog(body, &slots)?;
                Ok(model::exact(body, &slots))
            });
            match built {
                Ok(exact) => exact,
                Err(why) => {
                    *t.unfit.entry(why).or_default() += 1;
                    false
                }
            }
        })
        .collect();
    if toy.is_empty() {
        return;
    }
    // The emitter builds a module only around a `main`.
    if !program.functions.iter().any(|f| f.name == "main") {
        t.no_main += toy.len();
        return;
    }
    for &i in &toy {
        program.functions[i].is_export_extern = true;
    }
    let world = vyrn_lower::analyze(&program);
    let bytes = vyrn_codegen::direct::compile(&program, world.clone(), &|with, fns| {
        let linker = (
            &*slash(&path),
            &opts,
            &vyrn_frontend::loader::DiskResolver as _,
        );
        vyrn_frontend::gen::translate(&program, with, fns, Some(&*engine), Some(linker))
    })
    .expect("the root compiles");
    let run = vyrn_cli::wasmrun::Run {
        argv: vec![rel.to_string()],
        capture_stdout: true,
        capture_stderr: true,
        virtual_clock: true,
        ..Default::default()
    };
    // The toy functions call nothing, so the instance needs no `main` run.
    let compiled = vyrn_cli::wasmrun::compile(&bytes, vyrn_cli::wasmrun::Gauge::None)
        .expect("the module translates");
    let mut wasm =
        vyrn_cli::wasmrun::instantiate(&compiled, &run, None).expect("the module instantiates");
    for i in toy {
        let f = &program.functions[i];
        let name = f.name.to_string();
        let body = world.body_of(&name).expect("a toy function has a body");
        let bools: Vec<bool> = f.params.iter().map(|p| p.ty == Type::Bool).collect();
        t.functions.push(format!("{rel}\t{name}"));
        let ss = (model::Slots::of(body, &types).and_then(|at| model::prog(body, &at)))
            .expect("the model was built once");
        for n in 0..SAMPLES {
            let args: Vec<i64> = (bools.iter().enumerate())
                .map(|(k, b)| sample(n, k, *b))
                .collect();
            let slots: Vec<(usize, i64)> = (body.params.iter().map(|p| p.index()))
                .zip(args.iter().copied())
                .collect();
            let model = match run::ends(&ss, &slots, FUEL) {
                Ended::Gave(v) => Some(v),
                Ended::Trapped => None,
                Ended::Short => {
                    t.out += 1;
                    continue;
                }
                Ended::Unknown => panic!("{rel} {name}{args:?}: the model does not evaluate"),
            };
            let vals: Vec<wasmtime::Val> = (bools.iter().zip(&args))
                .map(|(b, a)| match b {
                    true => wasmtime::Val::I32(*a as i32),
                    false => wasmtime::Val::I64(*a),
                })
                .collect();
            let ran = wasm.ask(&name, &vals).ok().map(|v| match v {
                wasmtime::Val::I32(x) => i128::from(x),
                wasmtime::Val::I64(x) => i128::from(x),
                other => panic!("{name} answered {other:?}"),
            });
            match ran == model {
                true => t.agreed += 1,
                false => t.disagreed.push(format!(
                    "{rel} {name}{args:?}: the model gives {model:?}, the wasm {ran:?}"
                )),
            }
        }
    }
}

impl Tally {
    fn merge(&mut self, o: Tally) {
        self.functions.extend(o.functions);
        for (why, n) in o.unfit {
            *self.unfit.entry(why).or_default() += n;
        }
        self.agreed += o.agreed;
        self.out += o.out;
        self.no_main += o.no_main;
        self.disagreed.extend(o.disagreed);
    }
}

#[test]
#[ignore = "runs every toy function of the corpus; run explicitly with --ignored"]
fn the_model_agrees_with_the_wasm() {
    let start = std::time::Instant::now();
    let mut roots = Vec::new();
    for dir in ["examples", "std", "site"] {
        roots_in(&repo_root().join(dir), &mut roots);
    }
    let mut rels: Vec<String> = (roots.iter())
        .map(|p| slash(p.strip_prefix(repo_root()).expect("under the repo")))
        .collect();
    rels.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut t = Tally::default();
    let tallies: Vec<Tally> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let deep = std::thread::Builder::new().stack_size(1 << 30);
                deep.spawn_scoped(s, || {
                    let mut t = Tally::default();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(rel) = rels.get(i) else { break };
                        gate_root(rel, &mut t);
                    }
                    t
                })
                .expect("a gate worker starts")
            })
            .collect();
        (workers.into_iter())
            .map(|w| w.join().expect("a gate worker finishes"))
            .collect()
    });
    for o in tallies {
        t.merge(o);
    }
    t.functions.sort();
    for f in &t.functions {
        println!("toy\t{f}");
    }
    for (why, n) in &t.unfit {
        println!("unfit\t{n}\t{why}");
    }
    println!(
        "{} toy functions run, {} in roots with no main, {} samples agreed, {} out of fuel, {} disagreed, in {:.1} s",
        t.functions.len(),
        t.no_main,
        t.agreed,
        t.out,
        t.disagreed.len(),
        start.elapsed().as_secs_f64()
    );
    assert!(t.disagreed.is_empty(), "{}", t.disagreed.join("\n"));
    assert!(t.agreed > 0, "the gate compared no sample");
}

const COUNT_UP: &str =
    "fn countUp(n: Int64 where value >= 0 && value < 1000) -> Int64 where value == 2 * n {
    let mut s = 0
    let mut i = 0
    while i < n {
        s = s + STEP
        i = i + 1
    }
    return s
}

fn main() -> Int64 {
    return countUp(10)
}
";

/// The program `src` states and its world, checked as `file` at the root.
fn checked(
    src: &str,
    file: &str,
) -> (
    vyrn_frontend::ast::Program,
    std::sync::Arc<vyrn_lower::World>,
) {
    let path = slash(&repo_root().join(file));
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        ..Default::default()
    };
    let loaded = vyrn_lower::load_warned(
        src,
        &path,
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        None,
    );
    loaded.0.map_err(drop).expect("the program checks")
}

/// The core body of `countUp` adding `step` on each turn.
fn count_up(step: i64) -> vyrn_frontend::core::Body {
    let (_, world) = checked(&COUNT_UP.replace("STEP", &step.to_string()), "countup.vyrn");
    world
        .body_of("countUp")
        .expect("countUp has a body")
        .clone()
}

/// A panic ends the run, so a whole-body proof asks nothing past it: what the
/// test before it found false bounds the read after it, inside a loop too.
#[test]
fn a_whole_body_proof_ends_the_run_at_a_panic() {
    const SRC: &str = "import { panic } from \"std/assert\"

fn pick(xs: Array<Int64>, i: Int64) -> Int64 {
    if i < 0 || i >= xs.length {
        panic(\"no such element\")
    }
    return xs[i]
}

fn summed(xs: Array<Int64>, n: Int64) -> Float64 {
    if n > xs.length {
        panic(\"too few elements\")
    }
    let mut s = 0.0
    let mut i = 0
    while i < n {
        s = s + Float64(xs[i])
        i = i + 1
    }
    return s
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    if summed(xs, 2) > 8.5 {
        return 1
    }
    return pick(xs, 0)
}
";
    let (program, world) = checked(SRC, "panics.vyrn");
    for name in ["pick", "summed"] {
        let v = (vyrn_lower::verdict::table(&program, &world).into_iter())
            .find(|v| program.functions[v.id.index()].name == name)
            .expect("the function has a verdict");
        assert!(v.trap.is_some(), "{name} reaches a panic");
        assert_eq!(world.whole(v.id), Some(1), "{name}");
    }
}

/// A removal the fact walk got wrong stays a check: the kernel has no proof
/// that `past` reads within the array, whoever asks for the check to go. The
/// two reads of the same body it does prove stay out.
#[test]
fn a_check_removed_without_a_proof_is_kept() {
    use vyrn_frontend::core::check::{Verdict, Why};
    use vyrn_frontend::core::{rows, St};
    const SRC: &str = "export fn past(xs: Array<Int64>, i: Int64) -> Int64 {
    if i < 1 {
        return 0
    }
    if i >= xs.length {
        return 0
    }
    let a = xs[i]
    let b = xs[i + 1]
    let c = xs[i - 1]
    return a + b + c
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5, 8]
    return past(xs, 1)
}
";
    let (_, world) = checked(SRC, "past.vyrn");
    let mut body = world.body_of("past").expect("past has a body").clone();
    let verdicts = |body: &vyrn_frontend::core::Body| {
        rows(&body.stmts)
            .filter_map(|(s, _)| match s {
                St::Check(c) => Some((c.site.line, c.verdict == Verdict::Proved)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let right = verdicts(&body);
    assert_eq!(right.iter().filter(|(_, gone)| !gone).count(), 1);
    fn remove(ss: &mut [St]) {
        for s in ss {
            if let St::Check(c) = s {
                c.verdict = Verdict::Proved;
            }
            s.lists_mut().into_iter().for_each(|l| remove(l));
        }
    }
    remove(&mut body.stmts);
    world.keep_unproved(&mut body);
    assert_eq!(verdicts(&body), right);
    let kept = rows(&body.stmts).find_map(|(s, _)| match s {
        St::Check(c) if c.verdict == Verdict::Kept => Some(c.why.clone()),
        _ => None,
    });
    assert!(matches!(kept, Some(Why::NoProof)));
}

/// Asserts that the logic kernel proves function `name` of `src` whole, for
/// each `(name, rows)`, removing `rows` checks.
fn proves_whole(src: &str, file: &str, names: &[(&str, usize)]) {
    let (program, world) = checked(src, file);
    for (name, rows) in names {
        let v = (vyrn_lower::verdict::table(&program, &world).into_iter())
            .find(|v| program.functions[v.id.index()].name == *name)
            .expect("the function has a verdict");
        assert_eq!(world.whole(v.id), Some(*rows), "{name}");
    }
}

/// A branch on the negation of a call reads what a true answer states.
#[test]
fn a_whole_body_proof_reads_the_negation_of_a_test() {
    proves_whole(
        "fn within(xs: Array<Int64>, i: Int64) -> Bool {
    if i < 0 || i >= xs.length {
        return false
    }
    return true
}

fn pick(xs: Array<Int64>, i: Int64) -> Int64 {
    if !within(xs, i) {
        return 0
    }
    return xs[i]
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return pick(xs, 1)
}
",
        "within.vyrn",
        &[("pick", 1)],
    );
}

/// What a search returns is known where it is the variant that holds it.
#[test]
fn a_result_fact_names_what_a_variant_holds() {
    proves_whole(
        "fn find(xs: Array<Int64>, v: Int64, from: Int64 where value >= 0) -> Option<Int64> {
    let mut i = from
    while i < xs.length {
        if xs[i] == v {
            return Some(i)
        }
        i = i + 1
    }
    return None
}

fn next(xs: Array<Int64>, v: Int64) -> Int64 {
    if let Some(at) = find(xs, v, 1) {
        return xs[at - 1]
    }
    return 0
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return next(xs, 5)
}
",
        "find.vyrn",
        &[("next", 2)],
    );
}

/// A Bool a body returns as `a && b` states both where it is true.
#[test]
fn a_returned_conjunction_states_its_parts() {
    proves_whole(
        "fn within(xs: Array<Int64>, i: Int64) -> Bool {
    return i >= 0 && i < xs.length
}

fn pick(xs: Array<Int64>, i: Int64) -> Int64 {
    if within(xs, i) {
        return xs[i]
    }
    return 0
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return pick(xs, 1)
}
",
        "conjunction.vyrn",
        &[("pick", 1)],
    );
}

/// A counter and the list its loop fills stay in step past the loop, also
/// past a second loop that writes neither, and a list one branch fills is
/// as long wherever that branch's test holds.
#[test]
fn a_list_a_loop_fills_is_as_long_as_its_counter() {
    proves_whole(
        "fn table(s: String, n: Int64) -> Array<UInt32> {
    let mut out: Array<UInt32> = []
    let mut k = 0
    while k < 256 {
        out.push(UInt32(1))
        k = k + 1
    }
    let mut j = 0
    while j < n && j < 256 {
        out[j] = UInt32(2)
        j = j + 1
    }
    return out
}

fn third(t: Array<UInt32> where value.length >= 256) -> Int64 {
    return Int64(t[3])
}

fn wide(s: String, n: Int64) -> Bool {
    return s.byteLength >= 2 && n >= 512
}

fn total(a: String, n: Int64) -> Int64 {
    let big = wide(a, n)
    let t: Array<UInt32> = if big { table(a, n) } else { [] }
    let mut s = 0
    let mut i = 0
    while i < n {
        if big {
            s = s + third(t)
        }
        i = i + 1
    }
    return s
}

fn main() -> Int64 {
    return total(\"ab\", 200)
}
",
        "table.vyrn",
        &[("table", 1), ("total", 1)],
    );
}

/// A counter stays at least where it started, also where the bound that keeps
/// its step from wrapping comes from an inner loop left by either half of its
/// test.
#[test]
fn a_loop_keeps_where_its_counter_started() {
    proves_whole(
        "fn place(xs: Array<Int64>, ys: Array<Int64>, from: Int64 where value >= 0) -> Int64 {
    let n = ys.length
    let mut i = from
    while i < xs.length {
        let mut j = 0
        while j < n && ys[j] != xs[i] {
            j = j + 1
        }
        if j == n {
            return i
        }
        i = i + 1
    }
    return i
}

fn beyond(xs: Array<Int64>, ys: Array<Int64>, from: Int64 where value >= 0) -> Int64 {
    let at = place(xs, ys, from)
    if at < xs.length {
        return xs[at - from]
    }
    return 0
}

fn main() -> Int64 {
    return beyond([3, 5], [3], 1)
}
",
        "place.vyrn",
        &[("beyond", 2)],
    );
}

/// A step by a 32-bit word up to a length never wraps, though a sum in the
/// same body may.
#[test]
fn a_step_by_a_word_up_to_a_length_does_not_wrap() {
    proves_whole(
        "fn sparse(xs: Array<Int64>, steps: Array<UInt32> where value.length >= 1) -> Int64 {
    let n = xs.length
    let mut i = 0
    let mut s = 0
    while i < n {
        s = s + xs[i]
        i = i + Int64(steps[0])
    }
    return s
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    let steps: Array<UInt32> = [1]
    return sparse(xs, steps)
}
",
        "sparse.vyrn",
        &[("sparse", 2)],
    );
}

/// No array is longer than an allocation may be, so an index below a length
/// has room for a small step, whether a call made the array or the caller.
#[test]
fn a_small_step_below_a_length_does_not_wrap() {
    proves_whole(
        "fn escapes(text: String) -> Int64 {
    let raw = bytes(text)
    let mut i = 0
    let mut n = 0
    while i < raw.length {
        if raw[i] == 92 && i + 5 < raw.length {
            n = n + Int64(raw[i + 5])
            i = i + 6
        } else {
            i = i + 1
        }
    }
    return n
}

fn within(b: Array<UInt8>, e: Int64 where 0 <= value && value <= b.length) -> Int64 {
    let mut i = 0
    let mut n = 0
    while i < e {
        if b[i] == 92 && i + 5 < e {
            n = n + Int64(b[i + 5])
            i = i + 6
        } else {
            i = i + 1
        }
    }
    return n
}

fn main() -> Int64 {
    let b: Array<UInt8> = [3, 5]
    return escapes(\"abc\") + within(b, 2)
}
",
        "escapes.vyrn",
        &[("escapes", 2), ("within", 2)],
    );
}

/// The difference of two values that are at least zero never wraps. A callee
/// that takes one by `modify` may leave it below zero, and so a copy of it.
#[test]
fn a_length_a_callee_may_write_is_no_longer_at_least_zero() {
    const SRC: &str = "fn sink(n: modify Int64) {
    n = -9223372036854775807
}

fn kept(xs: Array<Int64>, ys: Array<Int64>) -> Int64 {
    let n = xs.length
    let m = ys.length
    let d = m - n
    return if d >= 0 && d < ys.length { ys[d] } else { 0 }
}

fn lent(xs: Array<Int64>, ys: Array<Int64>) -> Int64 {
    let mut n = xs.length
    sink(n)
    let m = ys.length
    let d = m - n
    return if d >= 0 && d < ys.length { ys[d] } else { 0 }
}

fn copied(xs: Array<Int64>, ys: Array<Int64>) -> Int64 {
    let mut n = xs.length
    sink(n)
    let k = n
    let m = ys.length
    let d = m - k
    return if d >= 0 && d < ys.length { ys[d] } else { 0 }
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return kept(xs, xs) + lent(xs, xs) + copied(xs, xs)
}
";
    /// Whether `ss` sets local `d` to a difference on every path, with no
    /// test that it fits.
    fn exact(ss: &[model::Stmt], d: usize) -> bool {
        ss.iter().any(|s| match s {
            model::Stmt::Set(x, model::Ex::Op(model::Calc::Sub, _)) => *x == d,
            model::Stmt::Block(b) => exact(b, d),
            _ => false,
        })
    }
    let (program, world) = checked(SRC, "lent.vyrn");
    let types = vyrn_frontend::types::decl_map(&program);
    for (name, never_wraps) in [("kept", true), ("lent", false), ("copied", false)] {
        let body = world.body_of(name).expect("the function has a body");
        let slots = model::Slots::of(body, &types).expect("the model reads the body");
        let ss = model::removed(body, &slots, model::Mode::Wraps, None)
            .expect("the model reads the body");
        let d = (body.names.iter().position(|n| n.source == "d")).expect("the body names `d`");
        assert_eq!(exact(&ss, d), never_wraps, "{name}");
    }
}

/// Pushes to two fields in turn keep the fields equal in length: each push
/// takes and stores its own field, and shows nothing of the record.
#[test]
fn pushes_to_each_field_keep_a_records_lengths_equal() {
    proves_whole(
        "type Rows = { keys: Array<Int64>, seats: Array<Int64> }

fn join(r: modify Rows, key: Int64) {
    let seat = r.keys.length
    r.keys.push(key)
    r.seats.push(seat)
}

fn seat(r: Rows, i: Int64) -> Int64 {
    if i < 0 || i >= r.keys.length {
        return 0
    }
    return r.seats[i]
}

fn main() -> Int64 {
    let mut r = Rows { keys: [], seats: [] }
    join(r, 7)
    return seat(r, 0)
}
",
        "rows.vyrn",
        &[("seat", 1)],
    );
}

/// A record invariant that holds only by another is kept where the body
/// breaks a third: each is judged under all of them. The model reads
/// `ys.length - free` as any value, so `mark` shows nothing of `free`.
#[test]
fn an_invariant_is_shown_under_the_others() {
    proves_whole(
        "type Marks = { xs: Array<Int64>, ys: Array<Int64>, last: Int64, free: Int64 }

fn mark(m: modify Marks, k: Int64) {
    if k < 0 || k >= m.ys.length - m.free {
        return
    }
    let end = m.ys.length - m.free - 1
    m.ys[end] = k
    m.free = m.free + 1
    m.last = m.ys.length
}

fn freed(m: Marks) -> Int64 {
    if m.free > 0 {
        return m.ys[m.ys.length - m.free]
    }
    return 0
}

fn top(m: Marks) -> Int64 {
    if m.last > 0 {
        return m.xs[m.last - 1]
    }
    return 0
}

fn main() -> Int64 {
    let mut m = Marks { xs: [4, 6], ys: [1, 2], last: 0, free: 0 }
    mark(m, 0)
    return top(m) + freed(m)
}
",
        "marks.vyrn",
        &[("top", 1)],
    );
}

/// A call of a generic function reads what its instance states, and a
/// generic record keeps invariants as any record does.
#[test]
fn generic_functions_and_records_have_contracts() {
    proves_whole(
        "type Rows<T> = { items: Array<T>, seats: Array<Int64> }

fn within<T>(xs: Array<T>, i: Int64) -> Bool {
    if i < 0 || i >= xs.length {
        return false
    }
    return true
}

fn pick(xs: Array<Int64>, i: Int64) -> Int64 {
    if within(xs, i) {
        return xs[i]
    }
    return 0
}

fn join<T>(r: modify Rows<T>, v: consume T) {
    let seat = r.seats.length
    r.items.push(v)
    r.seats.push(seat)
}

fn seat(r: Rows<Int64>, i: Int64) -> Int64 {
    if i < 0 || i >= r.items.length {
        return 0
    }
    return r.seats[i]
}

fn main() -> Int64 {
    let mut r: Rows<Int64> = Rows { items: [], seats: [] }
    join(r, 7)
    return pick(r.items, 0) + seat(r, 0)
}
",
        "generic.vyrn",
        &[("pick", 1), ("seat", 1)],
    );
}

/// Whether the body of `name` in each of `srcs` shows what the contracts of
/// `src` ask of it. Each is `src` with a body edited, so the functions keep
/// their ids and an edit that breaks a contract meets it as it stood.
fn shows(src: &str, name: &str, srcs: &[&str]) -> Vec<Option<bool>> {
    use vyrn_lower::vcgen::Owed;
    let (_, right) = checked(src, "right.vyrn");
    (srcs.iter())
        .map(|src| {
            let (program, world) = checked(src, "edited.vyrn");
            let types = vyrn_frontend::types::decl_map(&program);
            let body = world.body_of(name).expect("the function has a body");
            let owed = vyrn_lower::vcgen::obliged(
                body,
                &types,
                right.contracts(),
                right.contracts(),
                vyrn_lower::model::Mode::Wraps,
                false,
            );
            match owed {
                Owed::Shown => Some(true),
                Owed::But(_) | Owed::Open => Some(false),
                Owed::Capped(_) => None,
            }
        })
        .collect()
}

/// A call owes each of its callee's facts whatever the model makes of the
/// others: one it cannot state hides none of them.
#[test]
fn a_call_owes_each_fact_beside_one_it_cannot_state() {
    use vyrn_frontend::core::Name;
    use vyrn_lower::facts::{Lin, Term};
    use vyrn_lower::model::{Contracts, Mode};
    let src = "fn first(xs: Array<Int64>) -> Int64 {
    return xs[0]
}

fn main() -> Int64 {
    let xs: Array<Int64> = [1, 2]
    return first(xs)
}
";
    let (program, world) = checked(src, "owes.vyrn");
    let types = vyrn_frontend::types::decl_map(&program);
    let first = world.body_of("first").and_then(|b| b.id).expect("an id");
    let body = world.body_of("main").expect("a body");
    let owes = |facts: &[Term]| {
        let some = |t: &Term| Lin {
            c: -1,
            ..Lin::of(*t)
        };
        let shows = Contracts {
            pre: [(first, facts.iter().map(some).collect())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        vyrn_lower::vcgen::owes(body, &types, &Default::default(), &shows, Mode::Wraps)
    };
    // An array has no field.
    let (some, field) = (Term::Len(Name(1)), Term::Field(Name(1), 0));
    let each = [owes(&[some]), owes(&[field])];
    assert_ne!(each[0], each[1]);
    assert!(vyrn_lower::vcgen::same_goals(&owes(&[some, field]), &each));
}

/// Whether the kernel proves each removed check of `body` and of its lambdas.
fn whole(
    body: &vyrn_frontend::core::Body,
    types: &vyrn_frontend::hash::QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    contracts: &vyrn_lower::model::Contracts,
) -> bool {
    vyrn_lower::vcgen::removed(body, types, contracts, false).none()
        && body.lambdas.iter().all(|l| whole(l, types, contracts))
}

/// `src` with `from` replaced by `to`, which it holds once.
fn edited(src: &str, from: &str, to: &str) -> String {
    assert_eq!(src.matches(from).count(), 1, "{from}");
    src.replace(from, to)
}

const LINKS: &str = "fn links(n: Int64 where value >= 1) -> Array<Int64> {
    let mut out: Array<Int64> = []
    let mut i = 0
    while i < n {
        out.push(i)
        i = i + 1
    }
    return out
}

fn swapEnds(p: modify Array<Int64>) {
    let mut i = 0
    let mut j = p.length - 1
    while i < j {
        let t = p[i]
        p[i] = p[j]
        p[j] = t
        i = i + 1
        j = j - 1
    }
}

fn hops(p: Array<Int64>) -> Int64 {
    let mut sum = 0
    let mut s = 0
    while s < p.length {
        sum = sum + p[p[s]]
        s = s + 1
    }
    return sum
}

fn main() -> Int64 {
    let mut p = links(4)
    swapEnds(p)
    return hops(p) + p[0]
}
";

/// An index read out of an array is still in range: the array's elements are
/// bounded where a loop fills it, through a call that swaps them, and at the
/// callee that follows them.
#[test]
fn an_index_read_back_out_of_an_array_keeps_its_range() {
    proves_whole(LINKS, "links.vyrn", &[("hops", 2)]);
}

/// A value out of range stored into the array, by the caller or by the callee
/// that writes it, and a callee that shortens it: none shows the contracts.
#[test]
fn a_body_that_breaks_the_range_of_an_arrays_elements_is_refused() {
    let past = edited(
        LINKS,
        "    return hops(p)",
        "    p[1] = 4\n    return hops(p)",
    );
    let under = edited(
        LINKS,
        "    return hops(p)",
        "    p[1] = -1\n    return hops(p)",
    );
    let within = edited(
        LINKS,
        "    return hops(p)",
        "    p[1] = 3\n    return hops(p)",
    );
    assert_eq!(
        shows(LINKS, "main", &[LINKS, &within, &past, &under]),
        [Some(true), Some(true), Some(false), Some(false)]
    );
    let raised = edited(LINKS, "p[j] = t\n", "p[j] = t + 1\n");
    let shorter = edited(LINKS, "    while i < j {", "    p.pop()\n    while i < j {");
    assert_eq!(
        shows(LINKS, "swapEnds", &[LINKS, &raised, &shorter]),
        [Some(true), Some(false), Some(false)]
    );
    let long = edited(LINKS, "out.push(i)", "out.push(i + 1)");
    assert_eq!(
        shows(LINKS, "links", &[LINKS, &long]),
        [Some(true), Some(false)]
    );
}

const BOOK: &str = "type Book = { rows: Array<Int64>, order: Array<Int64> }

fn enter(b: modify Book, v: Int64) {
    b.rows.push(v)
}

fn place(b: modify Book, row: Int64) {
    if row < 0 || row >= b.rows.length {
        return
    }
    b.order.push(row)
}

fn move(b: modify Book, at: Int64, row: Int64) {
    if at < 0 || at >= b.order.length || row < 0 || row >= b.rows.length {
        return
    }
    b.order[at] = row
}

fn total(b: Book) -> Int64 {
    let mut sum = 0
    let mut k = 0
    while k < b.order.length {
        sum = sum + b.rows[b.order[k]]
        k = k + 1
    }
    return sum
}

fn main() -> Int64 {
    let mut b = Book { rows: [], order: [] }
    enter(b, 7)
    place(b, 0)
    move(b, 0, 0)
    return total(b)
}
";

/// A record a program declares keeps the bound of its array's elements, as
/// every push and every store shows it.
#[test]
fn a_records_array_of_indexes_keeps_their_range() {
    proves_whole(BOOK, "book.vyrn", &[("total", 2), ("move", 1)]);
}

/// A store or a push of a row past the end does not show it, nor does a pop
/// of the rows it indexes, nor a store through an array that holds the record.
#[test]
fn a_body_that_breaks_the_range_of_a_records_elements_is_refused() {
    let stored = edited(BOOK, "b.order[at] = row", "b.order[at] = row + 1");
    assert_eq!(
        shows(BOOK, "move", &[BOOK, &stored]),
        [Some(true), Some(false)]
    );
    let pushed = edited(BOOK, "b.order.push(row)", "b.order.push(row + 1)");
    assert_eq!(
        shows(BOOK, "place", &[BOOK, &pushed]),
        [Some(true), Some(false)]
    );
    let popped = edited(
        BOOK,
        "    return total(b)",
        "    b.rows.pop()\n    return total(b)",
    );
    let held = edited(
        BOOK,
        "    return total(b)",
        "    let mut bs: Array<Book> = [b.copy()]\n    bs[0].order[0] = 9\n    return total(bs[0])",
    );
    assert_eq!(
        shows(BOOK, "main", &[BOOK, &popped, &held]),
        [Some(true), Some(false), Some(false)]
    );
}

/// A container a program declares, read by its own ticket: the test's answer
/// states facts of the ticket's and the container's fields.
#[test]
fn a_test_of_a_records_fields_bounds_a_read_through_them() {
    proves_whole(
        "import { panic } from \"std/assert\"

type Ticket<T> = { row: Int64, stamp: Int64 }
type Pool<T> = { items: Array<T>, stamps: Array<Int64>, seats: Array<Int64> }

fn join<T>(p: modify Pool<T>, v: consume T) -> Ticket<T> {
    let row = p.stamps.length
    p.items.push(v)
    p.stamps.push(1)
    p.seats.push(row)
    return Ticket { row: row, stamp: 1 }
}

fn holds<T>(p: Pool<T>, t: Ticket<T>) -> Bool {
    if t.row < 0 || t.row >= p.stamps.length {
        return false
    }
    return p.stamps[t.row] == t.stamp
}

fn seat(p: Pool<Int64>, t: Ticket<Int64>) -> Int64 {
    if !holds(p, t) {
        panic(\"no such ticket\")
    }
    return p.seats[t.row]
}

fn main() -> Int64 {
    let mut p: Pool<Int64> = Pool { items: [], stamps: [], seats: [] }
    let t = join(p, 7)
    return seat(p, t)
}
",
        "pool.vyrn",
        &[("seat", 1)],
    );
}

fn slot(body: &vyrn_frontend::core::Body, name: &str) -> vyrn_frontend::core::Name {
    let at = (body.names.iter()).position(|n| n.source == name);
    vyrn_frontend::core::Name(at.expect("the name is in the body") as u32)
}

/// Gives the loop of `body` the invariant `0 <= i && s == 2 * i && i <= n &&
/// n <= 999`.
fn with_invariant(mut body: vyrn_frontend::core::Body) -> vyrn_frontend::core::Body {
    use vyrn_frontend::ast::BinOp;
    use vyrn_frontend::core::check::{Atom, Invariant, Operand, Side};
    use vyrn_frontend::core::{Lit, St, Val};
    let side = |k: i64, v: Val| Side {
        first: (k, Operand { of: v, part: None }),
        rest: Vec::new(),
    };
    let name = |x: &str| Val::Name(slot(&body, x));
    let atom = |l: Side, op: BinOp, r: Side| Atom {
        l,
        op,
        r,
        ty: Type::Int,
    };
    let atoms = vec![
        atom(
            side(1, Val::Lit(Lit::Int(0))),
            BinOp::LtEq,
            side(1, name("i")),
        ),
        atom(side(1, name("s")), BinOp::Eq, side(2, name("i"))),
        atom(side(1, name("i")), BinOp::LtEq, side(1, name("n"))),
        atom(
            side(1, name("n")),
            BinOp::LtEq,
            side(1, Val::Lit(Lit::Int(999))),
        ),
    ];
    fn find(ss: &mut [St]) -> Option<&mut Option<Box<Invariant>>> {
        ss.iter_mut().find_map(|s| match s {
            St::Loop { invariant, .. } => Some(invariant),
            St::Block { body, .. } => find(body),
            _ => None,
        })
    }
    let lp = find(&mut body.stmts);
    *lp.expect("countUp has a loop") = Some(Box::new(Invariant {
        atoms,
        opaque: Vec::new(),
        products: Vec::new(),
        bounded: Vec::new(),
        says: "0 <= i && s == 2 * i && i <= n && n <= 999".into(),
        measure: None,
        line: 0,
        end: 0,
    }));
    body
}

/// The invariant proves `countUp`; a body adding 3 a turn, and an invariant
/// or a result clause that says too much, prove nothing.
#[test]
fn count_up_is_proved_and_its_wrong_body_is_refuted() {
    let types = model::Types::default();
    let right = with_invariant(count_up(2));
    assert!(vcgen::closes(&right, &types), "countUp is proved");
    assert!(vcgen::refute(&right, &types).is_none(), "no call breaks it");

    for body in [count_up(3), with_invariant(count_up(3))] {
        assert!(!vcgen::closes(&body, &types), "the wrong body is unproved");
    }
    let wrong = count_up(3);
    let found = vcgen::refute(&wrong, &types).expect("a call breaks the wrong body");
    assert_ne!(found.args, ["0"], "0 turns add nothing");

    let slots = model::Slots::of(&wrong, &types).expect("a body of scalars");
    let ss = model::prog(&wrong, &slots).expect("countUp is in the fragment");
    let n = slot(&wrong, "n").index();
    assert_eq!(run::ends(&ss, &[(n, 0)], 10), Ended::Gave(0));
    assert_eq!(run::ends(&ss, &[(n, 1)], 10), Ended::Trapped);
    assert_eq!(run::ends(&ss, &[(n, 9)], 3), Ended::Short);
    assert!(
        run::traps(&ss, &[(n, 1)], 10),
        "the kernel accepts the trap"
    );
    assert!(
        !run::traps(&ss, &[(n, 0)], 10),
        "a run that returns is no trap"
    );
    assert!(!run::traps(&ss, &[(n, 9)], 3), "nor is one out of turns");
}

const DECK: &str = "fn order(n: Int64 where value >= 1) -> Array<Int64> {
    let mut out: Array<Int64> = []
    let mut i = 0
    while i < n {
        out.push(i)
        i = i + 1
    }
    return out
}

fn turned(p: consume Array<Int64>, k: Int64) -> Array<Int64> {
    let mut a = p
    let t = a[0]
    a[0] = a[k]
    a[k] = t
    return a
}

fn climbs(p: consume Array<Int64>) -> Int64 {
    let mut a = p
    let mut n = 0
    let mut k = a[0]
    while k != 0 && n < 9 {
        a = turned(a, k)
        n = n + 1
        k = a[0]
    }
    return n
}

fn joined(n: Int64) -> Int64 {
    let mut a: Array<Int64> = [1, 2]
    let b: Array<Int64> = [3]
    a.append(b)
    return a[2] + n
}

fn main() -> Int64 {
    let p = order(4)
    let mut q: Array<Int64> = []
    q.copyFrom(p)
    return p[0] + joined(1) + climbs(consume q)
}
";

/// A copy, a refill and an append are as long as what they copy, and hold the
/// elements of what they copy. A function that takes an array and answers it
/// says how long the answer is and where its elements lie, so a loop that
/// gives its array away each turn keeps both.
#[test]
fn an_array_given_away_and_answered_keeps_its_length_and_its_range() {
    proves_whole(
        DECK,
        "deck.vyrn",
        &[("turned", 4), ("climbs", 2), ("joined", 1)],
    );
}

/// An answer that is longer than what was given, or holds an element the
/// array given does not bound, is not shown; nor is a call that gives an
/// index outside the array, or an array not refilled first.
#[test]
fn an_answer_that_breaks_the_length_or_the_range_is_not_shown() {
    let grown = edited(DECK, "    a[k] = t\n", "    a[k] = t\n    a.push(t)\n");
    let past = edited(DECK, "    a[k] = t\n", "    a[k] = t + 1\n");
    assert_eq!(
        shows(DECK, "turned", &[DECK, &grown, &past]),
        [Some(true), Some(false), Some(false)]
    );
    let late = edited(DECK, "turned(a, k)", "turned(a, k + 1)");
    assert_eq!(
        shows(DECK, "climbs", &[DECK, &late]),
        [Some(true), Some(false)]
    );
    let empty = edited(DECK, "    q.copyFrom(p)\n", "");
    let added = edited(
        DECK,
        "    q.copyFrom(p)\n",
        "    q.copyFrom(p)\n    q.push(9)\n",
    );
    assert_eq!(
        shows(DECK, "main", &[DECK, &empty, &added]),
        [Some(true), Some(false), Some(false)]
    );
}

/// An append adds as many elements as the array it reads has, and no more.
#[test]
fn an_append_of_nothing_adds_no_element() {
    let none = edited(DECK, "= [3]", "= []");
    let (program, world) = checked(&none, "none.vyrn");
    let v = (vyrn_lower::verdict::table(&program, &world).into_iter())
        .find(|v| program.functions[v.id.index()].name == "joined")
        .expect("the function has a verdict");
    assert_eq!(world.whole(v.id), None);
}

const TRAY: &str = "type Tray = { slots: Array<Int64> }

fn order(n: Int64 where value >= 1) -> Array<Int64> {
    let mut out: Array<Int64> = []
    let mut i = 0
    while i < n {
        out.push(i)
        i = i + 1
    }
    return out
}

fn swapped(t: consume Tray) -> Tray {
    let mut a = t
    let mut i = 0
    let mut j = a.slots[0]
    while i < j {
        let v = a.slots[i]
        a.slots[i] = a.slots[j]
        a.slots[j] = v
        i = i + 1
        j = j - 1
    }
    return a
}

fn settles(p: consume Array<Int64>) -> Int64 {
    let mut a = Tray { slots: p }
    let mut n = 0
    while a.slots[0] != 0 && n < 9 {
        a = swapped(a)
        n = n + 1
    }
    return n
}

fn main() -> Int64 {
    let p = order(4)
    return p[0] + settles(consume p)
}
";

/// That each element of a field lies in the field's array says nothing of
/// how many it has, so a record's facts keep that the array is not empty.
#[test]
fn a_records_element_range_leaves_its_length_bound_standing() {
    proves_whole(TRAY, "tray.vyrn", &[("swapped", 5), ("settles", 1)]);
    let empty = edited(TRAY, "swapped(a)", "swapped(Tray { slots: [] })");
    assert_eq!(
        shows(TRAY, "settles", &[TRAY, &empty]),
        [Some(true), Some(false)]
    );
}

const WIDE: &str = "type Cursor = { text: String, at: Int64 }

fn mixed(data: Array<UInt8>) -> UInt64 {
    let step: UInt64 = 1099511628211
    let mut h: UInt64 = 14695981039346656037
    let mut i = 0
    while i < data.length {
        h = (h ^ UInt64(data[i])) * step
        i = i + 1
    }
    return h
}

fn matches(c: Cursor, word: String) -> Bool {
    if c.at < 0 || c.at + word.byteLength > c.text.byteLength {
        return false
    }
    let mut j = 0
    while j < word.byteLength {
        if c.text[c.at + j] != word[j] {
            return false
        }
        j = j + 1
    }
    return true
}

fn wheel(n: Int64) -> Int64 {
    let spokes: Array<Int64> = [2, 3, 5, 7]
    let mut sum = 0
    let mut i = 0
    while i < n {
        sum = sum + spokes[i % 4] + spokes[i & 3]
        i = i + 1
    }
    return sum
}

fn main() -> Int64 {
    let c = Cursor { text: \"a word\", at: 2 }
    let hit = if matches(c, \"word\") { 1 } else { 0 }
    return Int64(mixed([1, 2]) % 7) + wheel(9) + hit
}
";

/// An operation of any width wraps, as the wasm does, and is exact where a
/// test of its operands shows it fits: a hash's product, a cursor's field and
/// a counter added, and a counter's remainder and mask.
#[test]
fn a_whole_body_proof_reads_arithmetic_that_may_wrap() {
    proves_whole(
        WIDE,
        "wide.vyrn",
        &[("mixed", 1), ("matches", 2), ("wheel", 2)],
    );
}

/// Marks each check of `ss` that runs as removed.
fn removed_all(ss: &mut [vyrn_frontend::core::St]) {
    use vyrn_frontend::core::{check::Verdict, St};
    for s in ss {
        match s {
            St::Check(c) if c.runs() => c.verdict = Verdict::Proved,
            _ => s.lists_mut().for_each(|b| removed_all(b)),
        }
    }
}

/// Whether the logic kernel proves the body of `name` in `src`, were each
/// check of it removed.
fn removable_in(src: &str, name: &str) -> bool {
    let (program, world) = checked(src, "at.vyrn");
    let types = vyrn_frontend::types::decl_map(&program);
    let mut body = world
        .body_of(name)
        .expect("the function has a body")
        .clone();
    removed_all(&mut body.stmts);
    whole(&body, &types, &Default::default())
}

/// The lines of the checks of function `at` of `src` that no proof shows,
/// each check of it removed: those a search failed on, and those none told
/// apart.
fn left_of(src: &str) -> (Vec<usize>, Vec<usize>) {
    let (program, world) = checked(src, "at.vyrn");
    let types = vyrn_frontend::types::decl_map(&program);
    let mut body = world.body_of("pick").expect("a body").clone();
    removed_all(&mut body.stmts);
    let left = vyrn_lower::vcgen::removed(&body, &types, &Default::default(), false);
    let lines = |at: Vec<vyrn_frontend::core::check::Site>| at.iter().map(|s| s.line).collect();
    (lines(left.failed), lines(left.open))
}

/// One proof names every check no search shows and proves the others, so a
/// build asks no more of the body.
#[test]
fn one_proof_names_each_check_it_leaves_out() {
    let src = "fn pick(xs: Array<Int64>, i: Int64, j: Int64) -> Int64 {
    if i < 0 || i >= xs.length {
        return 0
    }
    let a = xs[i]
    let b = xs[j]
    let c = xs[i]
    let d = xs[j + 1]
    return max(max(a, b), max(c, d))
}

fn max(a: Int64, b: Int64) -> Int64 {
    if a > b {
        return a
    }
    return b
}

fn main() -> Int64 {
    return pick([1, 2, 3], 1, 0)
}
";
    assert_eq!(left_of(src), (vec![6, 8], vec![]));
}

/// Two branches that run the same rows are one to the proof: a check it
/// leaves out there is one of each.
#[test]
fn a_check_of_two_like_branches_is_left_out_of_both() {
    let src = "fn pick(xs: Array<Int64>, i: Int64, up: Bool) -> Int64 {
    let mut a = 0
    if up {
        a = xs[i]
    } else {
        a = xs[i]
    }
    return a
}

fn main() -> Int64 {
    return pick([1, 2, 3], 1, true)
}
";
    assert_eq!(left_of(src), (vec![4, 6], vec![]));
}

/// [`removable_in`] of a function `at` that holds `rows`.
fn removable(rows: &str) -> bool {
    let src = format!(
        "fn pick(i: Int64, j: Int64, b: UInt8, u: UInt64, xs: Array<Int64>) -> Int64 {{
    let four: Array<Int64> = [2, 3, 5, 7]
{rows}
    return 0
}}

fn main() -> Int64 {{
    let xs: Array<Int64> = [1]
    return pick(1, 2, 3, 4, xs)
}}
"
    );
    removable_in(&src, "pick")
}

/// A record whose arrays hold words, records, strings and arrays, one of a
/// type of its own name.
const GROWN: &str = "type Item = { x: Int64, y: Int64 }

type Items = Array<Item>

type Bag = { words: Array<Int64>, items: Array<Item>, named: Items, texts: Array<String>, rows: Array<Array<Int64>> }

fn emit(b: modify Bag, v: Int64) {
    b.words.push(v)
    b.items.push(Item { x: v, y: v })
    b.named.push(Item { x: v, y: v })
    b.texts.push(\"a\")
    b.rows.push([v])
}

fn grown(b: modify Bag) -> Int64 {
    let two: Array<Int64> = [1, 2]
    let before = b.FIELD.length
    CALL
    let after = b.FIELD.length
    if after == before {
        return two[1]
    }
    return two[5]
}

fn main() -> Int64 {
    let mut b = Bag { words: [], items: [], named: [], texts: [], rows: [] }
    return grown(b)
}
";

/// A call that may write a record may grow each array of it, whatever the
/// array holds, as a push or a store does; a row that writes none of it leaves
/// each length as it was.
#[test]
fn a_write_of_a_record_may_change_each_length_in_it() {
    for (field, elem) in [
        ("words", "7"),
        ("items", "Item { x: 7, y: 7 }"),
        ("named", "Item { x: 7, y: 7 }"),
        ("texts", "\"b\""),
        ("rows", "[7]"),
    ] {
        let of = |row: &str| GROWN.replace("FIELD", field).replace("CALL", row);
        // The length of an array of a type of its own name reads as any value.
        let exact = field != "named";
        assert_eq!(
            removable_in(&of("let k = 0"), "grown"),
            exact,
            "{field}: no write"
        );
        for row in [
            "emit(b, 7)".to_string(),
            format!("b.{field}.push({elem})"),
            format!("b.{field} = [{elem}, {elem}, {elem}]"),
            format!("while b.{field}.length < 3 {{ b.{field}.push({elem}) }}"),
            format!("let o = Some(b.{field}.copy())\n    emit(b, 7)\n    b.{field} = match o {{ Some(xs) => xs, None => [] }}\n    b.{field}.push({elem})"),
        ] {
            assert!(!removable_in(&of(&row), "grown"), "{field}: {row}");
        }
    }
}

/// A width a function answers stays inside the array from where it starts:
/// the sum that tests it is exact, though either side is a computed word.
#[test]
fn a_width_a_callee_answers_ends_inside_the_array() {
    proves_whole(
        "fn width(b: Array<Int64>, i: Int64) -> Int64 {
    if i < 0 || i >= b.length {
        return 0
    }
    let mut w = 1
    if b[i] > 9 {
        w = 2
    }
    if b[i] > 99 {
        w = 3
    }
    if i + w > b.length {
        return 0
    }
    return w
}

fn walk(b: Array<Int64>) -> Int64 {
    let mut i = 0
    let mut sum = 0
    while i < b.length {
        let w = width(b, i)
        if w == 0 {
            return sum
        }
        sum = b[i]
        i = i + w
    }
    return sum
}

fn main() -> Int64 {
    return walk([1, 20, 3])
}
",
        "width.vyrn",
        &[("width", 2), ("walk", 1)],
    );
}

/// The lengths a type's `where` rule states equal bound a read, though another
/// function writes a field of the same name in an array.
#[test]
fn the_lengths_a_types_rule_states_equal_bound_a_read() {
    proves_whole(
        "type Row = { x: Int64, y: Int64 }

type Cols = { x: Array<Int64>, y: Array<Int64> } where x.length == y.length

fn shift(rows: modify Array<Row>) {
    let mut i = 0
    while i < rows.length {
        rows[i].x = 7
        i = i + 1
    }
}

fn dot(c: Cols) -> Int64 {
    let mut sum = 0
    let mut i = 0
    while i < c.x.length {
        sum = c.y[i]
        i = i + 1
    }
    return sum
}

fn main() -> Int64 {
    let mut rows: Array<Row> = [Row { x: 1, y: 2 }]
    shift(rows)
    return dot(Cols { x: [1, 2], y: [3, 4] }) + rows[0].x
}
",
        "columns.vyrn",
        &[("dot", 1)],
    );
}

/// A sum of a cursor and a length does not wrap, as the cursor is inside an
/// array of the record, which no allocation makes longer than 2^31.
#[test]
fn an_array_in_a_record_parameter_has_the_ceiling_of_an_allocation() {
    proves_whole(
        "type Text = { src: Array<Int64>, pos: Int64, n: Int64 }

fn after(t: modify Text, name: Array<Int64>) -> Int64 {
    let close = t.pos + name.length + 1
    if close >= t.n || t.src[t.pos] != 7 {
        return 0
    }
    t.pos = close
    return 1
}

fn main() -> Int64 {
    let mut t = Text { src: [7, 2, 3], pos: 0, n: 3 }
    return after(t, [1])
}
",
        "cursor.vyrn",
        &[("after", 1)],
    );
}

/// The proof of every fact `both` shows is past the cap, as its paths double
/// with each test. Each of the two records' facts reads half the tests.
#[test]
fn a_body_past_the_cap_shows_its_facts_in_parts() {
    let of = |t: &str| {
        "type T = { at: Array<Int64>, pos: Int64 }

fn readT(t: T) -> Int64 {
    if t.pos >= t.at.length {
        return 0
    }
    return t.at[t.pos]
}

fn turnT(t: modify T, x: Int64) {
    if x > 0 {
        t.pos = 0
        t.at.push(x)
    }
}

"
        .replace('T', t)
        .replace(&format!("{t}ype"), "type")
    };
    let calls: String = (0..14)
        .map(|j| {
            let (t, side) = [("Tape", "left"), ("Reel", "right")][j % 2];
            format!("    if x > {j} {{\n        turn{t}(p.{side}, x)\n    }}\n")
        })
        .collect();
    let src = format!(
        "{}{}type Pair = {{ left: Tape, right: Reel }}

fn both(p: modify Pair, x: Int64) {{
{calls}}}

fn main() -> Int64 {{
    let mut p = Pair {{ left: Tape {{ at: [1], pos: 0 }}, right: Reel {{ at: [1], pos: 0 }} }}
    both(p, 3)
    return readTape(p.left) + readReel(p.right)
}}
",
        of("Tape"),
        of("Reel")
    );
    proves_whole(&src, "tapes.vyrn", &[("readTape", 1), ("readReel", 1)]);
}

/// A record a callee writes, one row of which `ROW` stands for.
const LEFT: &str =
    "type Log = { at: Array<Int64>, words: Array<Int64>, notes: Array<String>, bad: Int64 }

fn refuse(l: modify Log, why: Int64) {
    if l.bad == 0 {
        l.bad = why
        l.notes.push(\"bad\")
        ROW
    }
}

fn clear(l: modify Log) {
    l.words = []
}

fn reset(l: modify Log, from: Array<Int64>) {
    let mut i = 0
    while i < l.at.length {
        let pc = l.at[i]
        if pc >= 0 && pc < l.words.length {
            if from.length > 3 {
                refuse(l, pc)
            }
            l.words[pc] = i
        }
        i = i + 1
    }
}

fn main() -> Int64 {
    let mut l = Log { at: [0, 1, 7], words: [5, 6], notes: [], bad: 0 }
    reset(l, [1, 2, 3, 4])
    return l.words[1]
}
";

/// A caller keeps the lengths a callee leaves alone, and no length of an array
/// the callee writes: the index it checked before the call reads after it.
#[test]
fn a_call_keeps_the_lengths_its_callee_leaves_alone() {
    proves_whole(
        &LEFT.replace("ROW", "l.bad = 2"),
        "left.vyrn",
        &[("reset", 2)],
    );
    let index = |row: &str| {
        let src = LEFT.replace("ROW", row);
        let (program, world) = checked(&src, "left.vyrn");
        let types = vyrn_frontend::types::decl_map(&program);
        let mut body = world.body_of("reset").expect("the body reads").clone();
        removed_all(&mut body.stmts);
        whole(&body, &types, world.contracts())
    };
    assert!(index("l.words[0] = 2"));
    assert!(index("l.at.pop()"), "a write of another field");
    for row in ["l.words.pop()", "l.words = [1]", "clear(l)"] {
        assert!(!index(row), "{row}");
    }
}

/// A record in a field of another, which a call modifies there.
const INNER: &str = "type Prog = { op: Array<Int64>, a: Array<Int64>, start: Int64 }

type Scan = { next: Array<Int64>, accepts: Array<Bool>, gen: Int64, at: Int64 }

type Search = { fwd: Scan, rev: Scan }

fn add(re: Prog, list: modify Array<Int64>, sc: modify Scan, pc: Int64) {
    if pc >= 0 && pc < re.op.length {
        list.push(re.a[pc])
        sc.next.push(pc)
        sc.accepts.push(true)
    }
}

fn look(re: Prog, from: Int64, se: modify Search) -> Int64 {
    let mut list: Array<Int64> = []
    add(re, list, se.fwd, re.start)
    CALL
    return list.length
}

fn count(sc: Scan) -> Int64 {
    let mut n = 0
    let mut i = 0
    while i < sc.next.length {
        if sc.accepts[i] {
            n = n + 1
        }
        i = i + 1
    }
    return n
}

fn main() -> Int64 {
    let mut se = Search { fwd: Scan { next: [], accepts: [], gen: 0, at: 0 }, rev: Scan { next: [], accepts: [], gen: 0, at: 0 } }
    let re = Prog { op: [1, 2], a: [3, 4], start: 0 }
    return look(re, 1, se) + count(se.fwd)
}
";

/// A call that modifies the record in a field shows that record's facts, and
/// the caller's own write into it shows them or loses them.
#[test]
fn a_call_that_modifies_a_record_in_a_field_leaves_its_facts() {
    let of = |row: &str| INNER.replace("CALL", row);
    let whole = |src: &str| {
        let (program, world) = checked(src, "inner.vyrn");
        let v = (vyrn_lower::verdict::table(&program, &world).into_iter())
            .find(|v| program.functions[v.id.index()].name == "count")
            .expect("the function has a verdict");
        world.whole(v.id).is_some()
    };
    assert!(whole(&of("add(re, list, se.rev, 1)")));
    assert!(!whole(&of("se.fwd.next = [1]")));
}

/// A record with a map beside its arrays.
const KEYED: &str =
    "type Index = { ids: Map<String, Int64>, words: Array<Int64>, marks: Array<Bool> }

fn enter(x: modify Index, key: consume String, v: Int64) -> Int64 {
    let at = x.words.length
    x.ids[key] = at
    x.words.push(v)
    x.marks.push(false)
    return at
}

fn total(x: Index) -> Int64 {
    let mut sum = 0
    let mut i = 0
    while i < x.words.length {
        if x.marks[i] {
            sum = sum + x.words[i]
        }
        i = i + 1
    }
    return sum
}

fn main() -> Int64 {
    let mut x = Index { ids: [:], words: [], marks: [] }
    enter(x, \"a\", 4)
    return total(x)
}
";

/// A store into a map that is a record's field changes no fact the proof
/// holds: the body that makes it still shows the record's.
#[test]
fn a_store_into_a_map_in_a_record_keeps_the_records_facts() {
    proves_whole(KEYED, "keyed.vyrn", &[("total", 2)]);
}

/// Each index is in range where nothing wraps, and one input makes it wrap out
/// of range where the bound that rules it out is gone.
#[test]
fn an_index_that_may_wrap_keeps_its_check() {
    for (right, wrong) in [
        (
            "    if i >= 0 && j >= 0 && i <= 9 && j <= 9 && i + j < xs.length { return xs[i + j] }",
            "    if i >= 0 && j >= 0 && i + j < xs.length { return xs[i + j] }",
        ),
        (
            "    if i >= 0 && i <= 9 && i * 4 < xs.length { return xs[i * 4] }",
            "    if i >= 0 && i * 4 < xs.length { return xs[i * 4] }",
        ),
        (
            "    if i >= 0 { return four[i % 4] }",
            "    return four[i % 4]",
        ),
        ("    return four[i & 3]", "    return four[i & 4]"),
        (
            "    if b >= 200 && b <= 203 { return four[Int64(b - 200)] }",
            "    if b <= 203 { return four[Int64(b - 200)] }",
        ),
        (
            "    if b < 3 { return four[Int64(b + 1)] }",
            "    if b < 3 { return four[Int64(b + 254)] }",
        ),
        (
            "    if u >= 1 && u < 4 { return four[Int64(u - 1)] }",
            "    if u < 4 { return four[Int64(u - 1)] }",
        ),
        (
            "    if u < 4 { return four[Int64(u)] }",
            "    if Int64(u) < 4 { return four[Int64(u)] }",
        ),
        (
            "    if i >= 0 && i < 4 { return four[Int64(UInt8(i))] }",
            "    if i >= 0 && i < 260 { return four[Int64(UInt8(i))] }",
        ),
    ] {
        assert!(removable(right), "{right}");
        assert!(!removable(wrong), "{wrong}");
    }
}

const FORKED: &str = "type Pair = { a: Array<Int64>, b: Array<Int64> }

fn sumOver(p: Pair) -> Int64 {
    let mut sum = 0
    let mut i = 0
    while i < p.a.length {
        sum = sum + p.b[i]
        i = i + 1
    }
    return sum
}

fn made(k: Int64) -> Option<Pair> {
    let mut p = Pair { a: [], b: [] }
    p.a.push(k)
    p.b.push(k)
    if k < 0 {
        return None
    }
    return Some(p)
}

fn forked(k: Int64) -> Option<Pair> {
    let mut p = Pair { a: [], b: [] }
    p.a.push(k)
    p.b.push(k)
    if k > 3 {
        return Some(p)
    } else {
        return Some(p)
    }
}

fn main() -> Int64 {
    let first = match made(4) {
        Some(p) => sumOver(p),
        None => 0,
    }
    let second = match forked(2) {
        Some(p) => sumOver(p),
        None => 0,
    }
    return first + second
}
";

/// A record a call hands on inside an `Option` keeps its type's facts where a
/// `match` takes it out, as the row that put it there showed them.
#[test]
fn a_payload_a_match_takes_out_holds_what_its_maker_showed() {
    let long = edited(
        FORKED,
        "    if k < 0 {\n",
        "    p.a.push(k)\n    if k < 0 {\n",
    );
    assert_eq!(
        shows(FORKED, "made", &[FORKED, &long]),
        [Some(true), Some(false)]
    );
    assert_eq!(shows(FORKED, "main", &[FORKED]), [Some(true)]);
    proves_whole(FORKED, "forked.vyrn", &[("sumOver", 1)]);
}

/// Each branch shows what it hands on: a fact shown in one says nothing of a
/// run that takes the other.
#[test]
fn a_branch_shows_a_record_for_itself() {
    let half = edited(
        FORKED,
        "    if k > 3 {\n",
        "    if k <= 3 {\n        p.a.push(k)\n    }\n    if k > 3 {\n",
    );
    let one = edited(
        &half,
        "    } else {\n        return Some(p)",
        "    } else {\n        return None",
    );
    assert_eq!(
        shows(FORKED, "forked", &[FORKED, &one, &half]),
        [Some(true), Some(true), Some(false)]
    );
}

/// Two below a length does not wrap, so an insertion sort of pairs keeps its
/// index two below it, though its sums may wrap.
#[test]
fn a_step_down_from_a_length_is_exact() {
    proves_whole(
        "fn sorted(ranges: Array<Int64>) -> Int64 {
    let mut v: Array<Int64> = []
    let mut i = 0
    while i + 1 < ranges.length {
        let lo = ranges[i]
        v.push(lo)
        v.push(ranges[i + 1])
        let mut j = v.length - 2
        while j >= 2 && v[j - 2] > lo {
            v[j] = v[j - 2]
            v[j + 1] = v[j - 1]
            j = j - 2
        }
        v[j] = lo
        v[j + 1] = ranges[i + 1]
        i = i + 2
    }
    let mut s = 0
    for x in v {
        s = s * 3 + x
    }
    return s
}

fn main() -> Int64 {
    return sorted([5, 6, 1, 2])
}
",
        "pairs.vyrn",
        &[("sorted", 11)],
    );
}

/// `s` is an entry of `next`, each of which lies more than three below the
/// length, so the next turn reads a row at `s`.
#[test]
fn a_loop_keeps_a_value_it_reads_to_what_each_element_keeps() {
    proves_whole(
        "type Table = { next: Array<Int64>, hits: Int64 }

fn row(t: modify Table) -> Int64 {
    let at = t.next.length - 4
    let mut j = 0
    while j < 4 {
        t.next.push(0 - 4)
        j = j + 1
    }
    return at
}

fn walk(t: modify Table, hay: Array<Int64>) -> Int64 {
    let mut s = 0
    let mut i = 0
    while i < hay.length {
        let mut to = t.next[s + (hay[i] & 3)]
        if to < 0 {
            to = row(t)
            if to < 0 || to > t.next.length - 4 {
                return i
            }
        }
        s = to
        i = i + 1
    }
    return s
}

fn main() -> Int64 {
    let mut t = Table { next: [0, 0, 0, 0], hits: 0 }
    return walk(t, [1, 2, 3])
}
",
        "table.vyrn",
        &[("walk", 2)],
    );
}

/// A caller reads the result clause a callee declares, also of the length of
/// a field.
#[test]
fn a_whole_body_proof_reads_a_declared_result_clause() {
    proves_whole(
        "type Window = { data: Array<Int64>, seen: Int64 }

fn half(d: Int64 where value >= 1) -> Int64 where value >= 0 && value < d {
    return d / 2
}

fn middle(xs: Array<Int64>) -> Int64 {
    if xs.length < 1 {
        return 0
    }
    return xs[half(xs.length)]
}

fn size(w: Window) -> Int64 where value == w.data.length {
    return w.data.length
}

fn total(w: Window) -> Int64 {
    let mut s = 0
    let mut i = 0
    while i < size(w) {
        s = s + w.data[i]
        i = i + 1
    }
    return s
}

fn main() -> Int64 {
    let w = Window { data: [3, 4, 5], seen: 0 }
    return total(w) + middle(w.data)
}
",
        "clause.vyrn",
        &[("middle", 2), ("total", 1)],
    );
}

/// A mask is from zero to its literal also in a body whose remainders are too
/// many to read exactly.
#[test]
fn a_mask_by_a_literal_has_its_range_past_the_cap() {
    let sums: String = (0..12)
        .map(|k| format!("        t = t + (s[i] + {k}) % {}\n", k + 3))
        .collect();
    let src = "fn step(s: Array<Int64>, x: Int64) -> Int64 {
    let mut t = 0
    let mut i = 0
    while i < s.length {
        let w = x & 7
SUMS        i = i + w
        if w == 0 {
            return t
        }
    }
    return t
}

fn main() -> Int64 {
    return step([1, 2, 3], 1)
}
"
    .replace("SUMS", &sums);
    proves_whole(&src, "mask.vyrn", &[("step", 24)]);
}

/// The first entry of a row is at least zero, as `build` pushes a length, which
/// each of its loops keeps to at least zero.
#[test]
fn a_loop_keeps_a_length_in_a_field_to_at_least_zero() {
    proves_whole(
        "type Rows = { ends: Array<Int64>, cells: Array<Int64> }

fn build(n: Int64) -> Rows {
    let mut r = Rows { ends: [0], cells: [] }
    let mut v = 0
    while v < n {
        let mut e = 0
        while e < v {
            r.cells.push(e)
            e = e + 1
        }
        r.ends.push(r.cells.length)
        v = v + 1
    }
    return r
}

fn first(r: Rows, v: Int64) -> Int64 {
    if v < 0 || v >= r.ends.length {
        return 0
    }
    let at = r.ends[v]
    if at >= r.cells.length {
        return 0
    }
    return r.cells[at]
}

fn main() -> Int64 {
    return first(build(4), 2)
}
",
        "rows.vyrn",
        &[("first", 2)],
    );
}

/// `e` is inside `cells` as it is below an entry of `ends`, whose elements the
/// model follows because an index is compared with one.
#[test]
fn a_whole_body_proof_follows_what_bounds_an_index() {
    proves_whole(
        "type Rows = { ends: Array<Int64>, cells: Array<Int64> }

fn build(n: Int64) -> Rows {
    let mut r = Rows { ends: [0], cells: [] }
    let mut v = 0
    while v < n {
        let mut e = 0
        while e < v {
            r.cells.push(e)
            e = e + 1
        }
        r.ends.push(r.cells.length)
        v = v + 1
    }
    return r
}

fn sum(r: Rows, v: Int64) -> Int64 {
    if v < 0 || v + 1 >= r.ends.length {
        return 0
    }
    let mut s = 0
    let mut e = r.ends[v]
    while e < r.ends[v + 1] {
        s = s + r.cells[e]
        e = e + 1
    }
    return s
}

fn main() -> Int64 {
    return sum(build(4), 2)
}
",
        "row.vyrn",
        &[("sum", 1)],
    );
}

/// Each test doubles the paths to the loop only where its push matters: no
/// check reads `out`, and that its length lies in its range is no goal.
#[test]
fn a_push_no_check_reads_leaves_the_paths_alone() {
    let tests: String = (0..18)
        .map(|k| format!("    if flags > {k} {{\n        out.push({k})\n    }}\n"))
        .collect();
    let src = "fn notes(flags: Int64, xs: Array<Int64>, out: modify Array<Int64>) {
TESTS    let mut i = 0
    while i < xs.length {
        out.push(xs[i])
        i = i + 1
    }
}

fn main() -> Int64 {
    let mut out: Array<Int64> = []
    notes(3, [1, 2], out)
    return out.length
}
"
    .replace("TESTS", &tests);
    proves_whole(&src, "notes.vyrn", &[("notes", 1)]);
}

/// Two arrays a loop only pushes to, as long as each other, stay at least as
/// long as they were before it, so an index of one from there is one of both.
#[test]
fn an_array_that_only_grows_keeps_its_old_length_below() {
    proves_whole(
        "type T = {
    next: Array<Int64>,
    accepts: Array<Bool>,
}

fn widen(t: modify T, n: Int64) -> Int64 {
    if t.next.length < 2 {
        return 0
    }
    let off = t.next.length - 2
    let mut j = 0
    while j < n {
        t.next.push(0 - 1)
        t.accepts.push(false)
        j = j + 1
    }
    t.accepts[off] = true
    return off
}

fn main() -> Int64 {
    let mut t = T { next: [], accepts: [] }
    while t.next.length < 2 {
        t.next.push(0)
        t.accepts.push(false)
    }
    return widen(t, 2)
}
",
        "widen.vyrn",
        &[("widen", 1)],
    );
}

/// A loop that fills an array until it is `n` long leaves it so, through the
/// loops after it that only store into it.
#[test]
fn a_filled_array_is_as_long_as_its_loop_asks() {
    proves_whole(
        "type P = {
    op: Array<Int64>,
    b: Array<Int64>,
}

fn heads(p: P, xs: Array<Int64>) -> Int64 {
    let n = p.op.length
    let mut first: Array<Int64> = []
    while first.length < n {
        first.push(0 - 1)
    }
    let mut s = 0
    for x in xs {
        for y in p.b {
            if y >= 0 && y < n && x > y {
                s = first[y]
                first[y] = x
            }
        }
    }
    return s
}

fn main() -> Int64 {
    let mut p = P { op: [], b: [] }
    while p.op.length < 2 {
        p.op.push(0)
        p.b.push(1)
    }
    return heads(p, [1, 2])
}
",
        "heads.vyrn",
        &[("heads", 4)],
    );
}

/// What `first` shows of its call holds before the tests after it, each of
/// which doubles the paths, so the proof ends at the call.
#[test]
fn a_caller_shows_nothing_past_its_last_call() {
    let tests: String = (0..24)
        .map(|k| {
            format!(
                "    if (flags ^ {k}) > 3 {{\n        x = {k}\n    }}\n    if x == n {{\n        return {k}\n    }}\n"
            )
        })
        .collect();
    let src = "fn pick(xs: Array<Int64>, i: Int64) -> Int64 {
    return xs[i]
}

fn first(xs: Array<Int64>, flags: Int64, n: Int64) -> Int64 {
    let mut x = 0
    if xs.length > 0 {
        x = pick(xs, 0)
    }
TESTS    return x
}

fn main() -> Int64 {
    return first([1, 2], 3, 4)
}
"
    .replace("TESTS", &tests);
    proves_whole(&src, "calls.vyrn", &[("pick", 1)]);
}

/// Each kind of check the walk removes is a goal the kernel proves: a shift's
/// amount, a divisor and its overflow, a byte range and a vector's lanes.
const GUARDED: &str = "fn rotl(x: Int64, k: Int64) -> Int64 {
    if LOW k > 63 {
        return x
    }
    return (x << k) | (x >> (64 - k))
}

fn mean(xs: Array<Int64>) -> Int64 {
    if xs.length == EMPTY {
        return 0
    }
    let mut s = 0
    for x in xs {
        s = s ^ x
    }
    return s / xs.length
}

fn head(s: String, n: Int64) -> Array<UInt8> {
    if n < 0 || n > s.byteLengthMORE {
        return bytes(s, 0, 0)
    }
    return bytes(s, 0, n)
}

fn lanes(xs: Array<Float32>) -> Simd<Float32, 4> {
    let mut s = Simd<Float32, 4>.splat(0.0)
    let mut i = 0
    while i + LANES <= xs.length {
        s = s + Simd<Float32, 4>.load(xs, i)
        i = i + 4
    }
    return s
}

fn main() -> Int64 {
    let v = lanes([1.0, 2.0, 3.0, 4.0])
    return rotl(3, 2) + mean([1, 2]) + head(\"abc\", 2).length
}
";

#[test]
fn a_whole_body_proof_shows_every_kind_of_check() {
    let src = (GUARDED.replace("LOW", "k < 1 ||").replace("EMPTY", "0"))
        .replace("MORE", "")
        .replace("LANES", "4");
    let rows = [("rotl", 2), ("mean", 3), ("head", 2), ("lanes", 1)];
    proves_whole(&src, "guarded.vyrn", &rows);
}

/// Asserts that no proof of a body of `names` closes with every check it runs
/// removed, each of which a run may fail.
fn proves_none(src: &str, file: &str, names: &[&str]) {
    use vyrn_frontend::core::{check::Verdict, St};
    fn remove(ss: &mut [St]) {
        for s in ss {
            match s {
                St::Check(c) => c.verdict = Verdict::Proved,
                St::If { then, els, .. } => {
                    remove(then);
                    remove(els);
                }
                St::Loop { body, .. } | St::Block { body, .. } => remove(body),
                _ => {}
            }
        }
    }
    fn everywhere(body: &mut vyrn_frontend::core::Body) {
        remove(&mut body.stmts);
        body.lambdas.iter_mut().for_each(everywhere);
    }
    let (program, world) = checked(src, file);
    let types = vyrn_frontend::types::decl_map(&program);
    for name in names {
        let mut body = world.body_of(name).expect("a body").clone();
        everywhere(&mut body);
        let kept = vyrn_frontend::core::rows(&body.stmts)
            .filter(|(s, _)| matches!(s, St::Check(c) if c.runs()));
        assert_eq!(kept.count(), 0, "{name}");
        let none = model::Contracts::default();
        assert!(!whole(&body, &types, &none), "{name}");
    }
}

/// With each test one off, a run may fail the check past it: where the walk
/// removed that check all the same, no proof of the body closes.
#[test]
fn a_check_a_run_may_fail_is_not_proved_whole() {
    let src = (GUARDED.replace("LOW", "k < 0 ||").replace("EMPTY", "1"))
        .replace("MORE", " + 1")
        .replace("LANES", "3");
    proves_none(&src, "guarded.vyrn", &["rotl", "mean", "head", "lanes"]);
    // A shift of a value below zero, the next element past a mask, and a
    // value the body computes, whose own check is what its type's rule says.
    let src = "type Idx = Int64 where value >= 0 && value < 8

fn below(xs: Array<Int64, 24>, i: Int64) -> Int64 {
    if i >= 192 {
        return 0
    }
    return xs[i >> 3]
}

fn past(xs: Array<Int64, 8>, i: Int64) -> Int64 {
    return xs[(i & 7) + 1]
}

fn after(i: Idx) -> Idx {
    let next: Idx = i + 1
    return next
}

fn main() -> Int64 {
    let xs: Array<Int64, 24> = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    return below(xs, 9) + past([1, 2, 3, 4, 5, 6, 7, 8], 2) + after(3)
}
";
    proves_none(src, "received.vyrn", &["below", "past", "after"]);
}

/// An array of a fixed length has the length its type states, at a check and
/// where a loop's test reads it, through a record's field too.
#[test]
fn a_fixed_length_is_what_the_type_states() {
    let src = "type Grid = { cells: Array<Int64, 4>, n: Int64 }

fn total(xs: Array<Int64, 8>) -> Int64 {
    let mut s = 0
    for x in xs {
        s = s ^ x
    }
    return s ^ xs[7]
}

fn cell(g: Grid, i: Int64) -> Int64 {
    if i < 0 || i >= g.cells.length {
        return 0
    }
    return g.cells[i]
}

fn main() -> Int64 {
    let g = Grid { cells: [1, 2, 3, 4], n: 1 }
    return total([1, 2, 3, 4, 5, 6, 7, 8]) + cell(g, 2)
}
";
    proves_whole(src, "fixedlength.vyrn", &[("total", 2), ("cell", 1)]);
}

/// A shift right by a literal is a whole number of its powers of two, and a
/// mask one below a power of two what they leave, of a value at least zero.
#[test]
fn a_shift_and_its_mask_split_an_index() {
    let src = "fn bits(xs: Array<Int64, 24>, i: Int64) -> Int64 {
    if i < 0 || i >= 192 {
        return 0
    }
    return (xs[i >> 3] >> (i & 7)) & 1
}

fn main() -> Int64 {
    let xs: Array<Int64, 24> = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    return bits(xs, 9)
}
";
    proves_whole(src, "shiftmask.vyrn", &[("bits", 3)]);
}

/// A parameter and a call's result hold the rule of their validated type:
/// what makes a value of it checked the rule.
#[test]
fn a_received_value_holds_the_rule_of_its_type() {
    let src = "type Idx = Int64 where value >= 0 && value < 8

fn after(i: Idx) -> Idx {
    if i < 7 {
        return i + 1
    }
    return 0
}

fn both(xs: Array<Int64>, i: Idx) -> Int64 {
    if xs.length < 8 {
        return 0
    }
    return xs[i] ^ xs[after(i)]
}

fn main() -> Int64 {
    return both([1], 3)
}
";
    proves_whole(src, "typerule.vyrn", &[("both", 2)]);
}

/// Every value that crosses into a type with a rule is checked, and a body
/// that may fail the check is not trap-free, whichever way the value crosses:
/// the emitter runs no check the verdict does not know of.
#[test]
fn a_check_at_a_crossing_is_a_trap_the_verdict_knows() {
    let src = "type Idx = Int64 where value >= 0 && value < 8

type Name = String where value.byteLength > 2

type Range = { start: Int64, end: Int64 } where start < end

type Plain = { start: Int64, end: Int64 }

type Rec = { i: Idx, k: Int64 }

type One = { value: Idx } type Zero = {}

type Choice = One | Zero

fn take(i: Idx) -> Int64 {
    return i
}

fn size(n: Name) -> Int64 {
    return n.byteLength
}

fn span(r: Range) -> Int64 {
    return r.end ^ r.start
}

fn byReturn(n: Int64) -> Idx {
    return n
}

fn byLet(n: Int64) -> Int64 {
    let i: Idx = n
    return i
}

fn byArg(n: Int64) -> Int64 {
    return take(n)
}

fn byField(n: Int64) -> Int64 {
    let r = Rec { i: n, k: 1 }
    return r.i
}

fn byVariant(n: Int64) -> Choice {
    return One(n)
}

fn byElem(n: Int64) -> Int64 {
    let xs: Array<Idx> = [n]
    return xs.length
}

fn byPush(n: Int64) -> Int64 {
    let mut xs: Array<Idx> = []
    xs.push(n)
    return xs.length
}

fn byOption(n: Int64) -> Option<Idx> {
    return Some(n)
}

fn byBranch(n: Int64) -> Idx {
    return if n > 3 { n } else { 1 }
}

fn byBorrow(s: String) -> Int64 {
    return size(s)
}

fn byBuilt(s: String) -> Int64 {
    return size(s + \"a\")
}

fn byRecord(p: Plain) -> Int64 {
    return span(p)
}

fn byRecordLet(p: Plain) -> Int64 {
    let r: Range = p
    return r.end
}

fn next(i: Idx) -> Idx {
    if i < 7 {
        return i + 1
    }
    return 0
}

fn main() -> Int64 {
    let p = Plain { start: 1, end: 2 }
    let picked = match byVariant(1) {
        One(i) => i,
        Zero => 0,
    }
    return byReturn(1) + byLet(1) + byArg(1) + byField(1) + byElem(1) + byPush(1) + byBranch(1) + byBorrow(\"abc\") + byBuilt(\"abc\") + byRecord(p) + byRecordLet(p) + next(1) + picked + (byOption(1) ?? 0)
}
";
    let (program, world) = checked(src, "crossing.vyrn");
    for v in &vyrn_lower::verdict::table(&program, &world) {
        let name = program.functions[v.id.index()].name.as_str();
        // `next` proves its check, and the others receive a checked value.
        let free = ["take", "size", "span", "next"].contains(&name);
        if free || name.starts_with("by") {
            assert_eq!(v.trap.is_none(), free, "{name}");
        }
    }
}

/// A lambda is a frame of its own: a body that holds one proves its own rows
/// and the lambda's, and none where a run of the lambda may fail its check.
#[test]
fn a_body_with_a_lambda_shows_the_lambdas_checks_too() {
    let src = "fn applied(f: fn(Int64) -> Int64, n: Int64) -> Int64 {
    return f(n)
}

fn held(xs: Array<Int64>, i: Int64) -> Int64 {
    if i < 0 || i >= xs.length {
        return 0
    }
    return xs[i] ^ applied(j -> 100 >> (AMOUNT), i)
}

fn main() -> Int64 {
    return held([1, 2, 3], 1)
}
";
    let masked = src.replace("AMOUNT", "j & 7");
    proves_whole(&masked, "lambda.vyrn", &[("held", 2)]);
    proves_none(&src.replace("AMOUNT", "j"), "lambda.vyrn", &["held"]);
}

/// A function whose clause is an implication between comparisons, and `USES`,
/// which calls it.
const IMPLIES: &str = "type Pair = { a: Int64, n: Int64 }

fn pair(xs: Array<Int64>) -> Pair where value.n >= 5 ==> xs.length > 3 {
    if xs.length > 3 {
        return Pair { a: 1, n: 5 }
    }
    return Pair { a: 1, n: 0 }
} proof {
    case result => omega
}

fn slot(xs: Array<Int64>, k: Int64) -> Pair where xs.length >= 5 ==> value.n <= 3 && value.n >= 0 {
    if xs.length >= 5 {
        return Pair { a: k, n: 3 }
    }
    return Pair { a: 1, n: k }
} proof {
    case result => omega
}

USES
fn main() -> Int64 {
    let mut xs: Array<Int64> = [1, 2, 3, 4]
    return CALLS
}
";

/// A caller reads an implication of its callee where the premise holds at the
/// call, or where a test after the call shows it.
#[test]
fn a_caller_reads_an_implication_whose_premise_it_shows() {
    let uses = "fn atCall(xs: Array<Int64>, k: Int64) -> Int64 {
    if xs.length >= 5 {
        let p = slot(xs, k)
        return xs[p.n]
    }
    return 0
}

fn tested(xs: Array<Int64>) -> Int64 {
    let p = pair(xs)
    if p.n >= 5 {
        return xs[3]
    }
    return 0
}

";
    let src = (IMPLIES.replace("USES\n", uses)).replace("CALLS", "atCall(xs, 9) + tested(xs)");
    proves_whole(&src, "implies.vyrn", &[("atCall", 1), ("tested", 1)]);
}

/// The check stays where the premise is not shown, or where a write since the
/// call changed what the premise or the conclusion names.
#[test]
fn a_caller_that_shows_no_premise_of_an_implication_keeps_its_check() {
    use vyrn_frontend::core::{check::Verdict, rows, St};
    let uses = "fn weaker(xs: Array<Int64>) -> Int64 {
    let p = pair(xs)
    return if p.n >= 4 { xs[3] } else { 0 }
}

fn otherSide(xs: Array<Int64>) -> Int64 {
    let p = pair(xs)
    return if p.n >= 5 { 0 } else { xs[3] }
}

fn fieldWritten(xs: Array<Int64>) -> Int64 {
    let mut p = pair(xs)
    p.n = 9
    return if p.n >= 5 { xs[3] } else { 0 }
}

fn rebound(xs: Array<Int64>) -> Int64 {
    let mut p = pair(xs)
    p = Pair { a: 1, n: 9 }
    return if p.n >= 5 { xs[3] } else { 0 }
}

fn cleared(xs: modify Array<Int64>) -> Int64 {
    let p = pair(xs)
    xs.clear()
    return if p.n >= 5 { xs[3] } else { 0 }
}

fn oneBranch(xs: Array<Int64>, ys: Array<Int64>, b: Bool) -> Int64 {
    let mut p = pair(xs)
    if b {
        p = pair(ys)
    }
    return if p.n >= 5 { xs[3] } else { 0 }
}

fn laterTurn(xs: modify Array<Int64>) -> Int64 {
    let p = pair(xs)
    let mut s = 0
    for i in 0..3 {
        if p.n >= 5 {
            s = xs[3]
        }
        if i == 1 {
            xs.clear()
        }
    }
    return s
}

";
    let names = [
        "weaker",
        "otherSide",
        "fieldWritten",
        "rebound",
        "cleared",
        "oneBranch",
        "laterTurn",
    ];
    let calls = "weaker(xs) + otherSide(xs) + fieldWritten(xs) + rebound(xs) + \
                 oneBranch(xs, xs, true) + laterTurn(xs) + cleared(xs)";
    let src = (IMPLIES.replace("USES\n", uses)).replace("CALLS", calls);
    let (_, world) = checked(&src, "implies.vyrn");
    for name in names {
        let body = world.body_of(name).expect("a body");
        let kept = rows(&body.stmts)
            .filter(|(s, _)| matches!(s, St::Check(c) if c.verdict == Verdict::Kept));
        assert_eq!(kept.count(), 1, "{name}");
    }
    proves_none(&src, "implies.vyrn", &names);
}

/// A caller reads the implication a returned number keeps: the premise a later
/// test shows, or two premises that one `&&` shows, the first over a name
/// nothing else in the caller reads.
#[test]
fn a_caller_reads_an_implication_over_a_returned_number() {
    let src = "fn find(xs: Array<Int64>, k: Int64) -> Int64 where value >= 0 ==> value < xs.length {
    if k >= 0 && k < xs.length {
        return k
    }
    return -1
} proof {
    case result => omega
}

fn pick(xs: Array<Int64>, k: Int64) -> Int64 where k > 0 && xs.length > 0 ==> value < xs.length && value >= 0 {
    if k > 0 && k < xs.length {
        return k
    }
    return 0
} proof {
    case result => omega
}

fn found(xs: Array<Int64>, k: Int64) -> Int64 {
    let i = find(xs, k)
    return if i >= 0 { xs[i] } else { 0 }
}

fn picked(xs: Array<Int64>, k: Int64) -> Int64 {
    if k > 0 && xs.length > 0 {
        return xs[pick(xs, k)]
    }
    return 0
}

fn main() -> Int64 {
    let xs: Array<Int64> = [1, 2, 3]
    return found(xs, 2) + picked(xs, 9)
}
";
    proves_whole(src, "returned.vyrn", &[("found", 1), ("picked", 1)]);
}
