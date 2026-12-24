//! The model gate: each function of the toy fragment (`vyrn_lower::model`)
//! that a corpus root under `examples/`, `std/` or `site/` declares, run on
//! sampled arguments twice: its model evaluated by the logic kernel
//! (`Vyrn.exec`), and its wasm. The two agree on every sample: the same
//! value, or both trap. A sample whose model runs out of fuel is skipped and
//! counted. The run prints the functions, the samples and the time.

use std::io::BufReader;
use std::path::{Path, PathBuf};

use vyrn_frontend::ast::Type;
use vyrn_lower::model::{self, ExprId, Logic};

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
fn gate_root(rel: &str, logic: &mut Logic, t: &mut Tally) {
    let path = repo_root().join(rel);
    let src = std::fs::read_to_string(&path).expect("the root reads");
    let manifest = vyrn_frontend::manifest::find(path.parent().expect("a file has a directory"));
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        artifacts: manifest.ok().flatten().and_then(|m| m.artifacts),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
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
                logic.scoped(|lg| model::stmt(lg, body, &slots).map(drop))?;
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
    let bytes = vyrn_codegen::direct::compile(&program, world.clone()).expect("the root compiles");
    let run = vyrn_cli::wasmrun::Run {
        argv: vec![rel.to_string()],
        capture_stdout: true,
        capture_stderr: true,
        virtual_clock: true,
        ..Default::default()
    };
    // The toy functions call nothing, so the instance needs no `main` run.
    let compiled = vyrn_cli::wasmrun::compile(&bytes, false).expect("the module translates");
    let mut wasm =
        vyrn_cli::wasmrun::instantiate(&compiled, &run, None).expect("the module instantiates");
    for i in toy {
        let f = &program.functions[i];
        let name = f.name.to_string();
        let body = world.body_of(&name).expect("a toy function has a body");
        let bools: Vec<bool> = f.params.iter().map(|p| p.ty == Type::Bool).collect();
        t.functions.push(format!("{rel}\t{name}"));
        for n in 0..SAMPLES {
            let args: Vec<i64> = (bools.iter().enumerate())
                .map(|(k, b)| sample(n, k, *b))
                .collect();
            let slots: Vec<(usize, i64)> = (body.params.iter().map(|p| p.index()))
                .zip(args.iter().copied())
                .collect();
            let model = logic.scoped(|lg| {
                let at = model::Slots::of(body, &types).expect("the model was built once");
                let p = model::stmt(lg, body, &at).expect("the model was built once");
                lg.exec(p, &slots, FUEL)
            });
            let model = match model {
                Ok(v) => v,
                Err(why) if why == "out of fuel" => {
                    t.out += 1;
                    continue;
                }
                Err(why) => panic!("{rel} {name}{args:?}: the model does not evaluate: {why}"),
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

fn std_logic() -> Logic {
    let export = repo_root().join("compiler/vyrn-logic/logic/logic.ndjson");
    let input = std::fs::File::open(export).expect("std/logic's export");
    Logic::load(BufReader::new(input)).expect("the kernel accepts std/logic")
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
                    let mut logic = std_logic();
                    let mut t = Tally::default();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(rel) = rels.get(i) else { break };
                        gate_root(rel, &mut logic, &mut t);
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

fn at(xs: Array<Int64>, i: Int64) -> Int64 {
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
    return at(xs, 0)
}
";
    let (program, world) = checked(SRC, "panics.vyrn");
    for name in ["at", "summed"] {
        let v = (vyrn_lower::verdict::table(&program, &world).into_iter())
            .find(|v| program.functions[v.id.index()].name == name)
            .expect("the function has a verdict");
        assert!(v.trap.is_some(), "{name} reaches a panic");
        assert_eq!(world.whole(v.id), Some(1), "{name}");
    }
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

fn at(xs: Array<Int64>, i: Int64) -> Int64 {
    if !within(xs, i) {
        return 0
    }
    return xs[i]
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return at(xs, 1)
}
",
        "within.vyrn",
        &[("at", 1)],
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

fn at(xs: Array<Int64>, i: Int64) -> Int64 {
    if within(xs, i) {
        return xs[i]
    }
    return 0
}

fn main() -> Int64 {
    let xs: Array<Int64> = [3, 5]
    return at(xs, 1)
}
",
        "conjunction.vyrn",
        &[("at", 1)],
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
            model::Stmt::Set(x, model::Ex::Op("Vyrn.Ex.sub", _)) => *x == d,
            model::Stmt::Block(b) => exact(b, d),
            _ => false,
        })
    }
    let (program, world) = checked(SRC, "lent.vyrn");
    let types = vyrn_frontend::types::decl_map(&program);
    for (name, never_wraps) in [("kept", true), ("lent", false), ("copied", false)] {
        let body = world.body_of(name).expect("the function has a body");
        let slots = model::Slots::of(body, &types).expect("the model reads the body");
        let every = (0..slots.r).collect();
        let ss = model::removed(body, &slots, model::Wraps(&every), None)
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

fn at(xs: Array<Int64>, i: Int64) -> Int64 {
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
    return at(r.items, 0) + seat(r, 0)
}
",
        "generic.vyrn",
        &[("at", 1), ("seat", 1)],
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

/// A certificate for `0 <= g` from `0 <= h` for `h` in `hs`: coefficients in
/// 0 to 2, the residual a constant at least 0.
fn certificate(hs: &[model::Poly], g: &model::Poly) -> Option<Vec<(i128, usize)>> {
    (0..3usize.pow(hs.len() as u32)).find_map(|code| {
        let ks: Vec<i128> = (0..hs.len())
            .map(|j| (code / 3usize.pow(j as u32) % 3) as i128)
            .collect();
        let r = (ks.iter().zip(hs)).fold(g.clone(), |r, (k, h)| r.plus(h, -k));
        (r.ts.is_empty() && r.c >= 0).then(|| {
            (ks.iter().enumerate())
                .filter(|(_, k)| **k > 0)
                .map(|(j, k)| (*k, j))
                .collect()
        })
    })
}

/// The slots of a body that names no record.
fn scalar_slots(body: &vyrn_frontend::core::Body) -> model::Slots {
    model::Slots::of(body, &model::Types::new()).expect("a body of scalars")
}

/// The pre- and postcondition of `countUp` over `body`'s slots, the result
/// in slot `r`: `0 <= n <= 999` and `r == 2 * n`.
fn count_up_spec(lg: &mut Logic, body: &vyrn_frontend::core::Body) -> (usize, ExprId, ExprId) {
    let slots = scalar_slots(body);
    let r = slots.r;
    let promised = (body.promises.iter())
        .filter(|(n, _)| body.params.contains(n))
        .flat_map(|(_, p)| &p.atoms);
    let pre: Vec<model::Poly> = (body.assumes.iter().chain(promised))
        .flat_map(|a| model::atom_polys(a, &slots).expect("a toy clause"))
        .collect();
    let n = slot(body, "n").index();
    let lin = |c: i128, ks: &[(usize, i128)]| {
        (ks.iter()).fold(model::Poly::constant(c), |p, (x, k)| {
            p.plus(&model::Poly::var(*x, *k), 1)
        })
    };
    let post = [lin(0, &[(r, 1), (n, -2)]), lin(0, &[(r, -1), (n, 2)])];
    let pre = lg.polys(&pre);
    let post = lg.polys(&post);
    let post = lg.app("Vyrn.F.conj", 0, &[post]);
    (r, pre, post)
}

#[test]
fn count_up_is_proved_and_its_wrong_body_is_refuted() {
    let run = || {
        let mut lg = std_logic();
        let body = with_invariant(count_up(2));
        lg.scoped(|lg| {
            let p = model::stmt(lg, &body, &scalar_slots(&body))
                .expect("countUp is in the toy fragment");
            let (r, pre, post) = count_up_spec(lg, &body);
            let ff = lg.k("Vyrn.F.ff", 0);
            let q = lg.app("Vyrn.Post.mk", 0, &[ff, ff, ff, post]);
            let rn = lg.nat(r as u64);
            let wp = lg.app("Vyrn.wp", 0, &[rn, p, q]);
            let (_, args) = lg.ctor(wp).expect("wp evaluates");
            let (_, qo) = lg.ctor(args[1]).expect("wp gives a pair");
            let pre = lg.app("Vyrn.F.conj", 0, &[pre]);
            let (fty, imps) = (lg.k("Vyrn.F", 0), lg.app("Vyrn.F.imp", 0, &[pre, qo[2]]));
            let fs = lg.app("List.cons", 1, &[fty, imps, qo[3]]);
            let goals = lg.app("Vyrn.goalsAll", 0, &[fs]);
            let (some, args) = lg.ctor(goals).expect("the goals evaluate");
            assert_eq!(
                some, "Option.some",
                "countUp's conditions are in the fragment"
            );
            let goals = lg.list_value(args[1]).expect("a list of goals");
            let mut certs = Vec::new();
            for goal in &goals {
                let (_, hg) = lg.ctor(*goal).expect("a goal is a pair");
                let hs = lg.list_value(hg[2]).expect("a list of premises");
                let mut atom = |f| {
                    let (head, l) = lg.ctor(f).expect("a formula");
                    assert_eq!(head, "Vyrn.F.atom", "countUp's goals are comparisons");
                    lg.poly_value(l[0]).expect("a comparison")
                };
                let hs: Vec<model::Poly> = hs.into_iter().map(&mut atom).collect();
                let g = atom(hg[3]);
                let found = certificate(&hs, &g)
                    .unwrap_or_else(|| panic!("no certificate for {g:?} from {hs:?}"));
                let uses: Vec<(i128, Vec<usize>)> =
                    found.iter().map(|(k, j)| (*k, vec![*j])).collect();
                let c = lg.pcert(&uses);
                certs.push(lg.app("Vyrn.Pf.arith", 0, &[c]));
            }
            let cert = lg.k("Vyrn.Pf", 0);
            let certs = lg.list(cert, &certs);
            let yes = lg.refl_true();
            // No typing: every slot holds any `Word`, and no goal gains a fact.
            let (t, cs) = (lg.typing(&model::Typing::default()), lg.nats(&[]));
            let proof = lg.app("Vyrn.toy_sound", 0, &[t, cs, rn, p, pre, post, certs, yes]);
            let ty = lg.triple(r, t, p, pre, post);
            lg.check(ty, proof)
                .expect("the kernel accepts the proof of countUp");
            println!(
                "countUp: {} conditions, each closed by a certificate",
                goals.len()
            );
        });

        let body = count_up(3);
        lg.scoped(|lg| {
            let p = model::stmt(lg, &body, &scalar_slots(&body))
                .expect("the wrong body is in the toy fragment");
            let (r, pre, post) = count_up_spec(lg, &body);
            let n = slot(&body, "n").index();
            assert_eq!(
                lg.exec(p, &[(n, 1)], 10),
                Ok(None),
                "countUp(1) traps at its result check"
            );
            let args = lg.args(&[(n, 1)]);
            let s = lg.app("Vyrn.Env.ofArgs", 0, &[args]);
            let f = lg.nat(10);
            let t = lg.k("Vyrn.Trap.check", 0);
            let (run, ctl, env) = (
                lg.app("Vyrn.Stmt.run", 0, &[p, s, f]),
                lg.k("Vyrn.Ctl", 0),
                lg.k("Vyrn.Env", 0),
            );
            let pair = lg.app("Prod", 2, &[ctl, env]);
            let trap = lg.app("Vyrn.Outcome.trap", 0, &[pair, t]);
            let outcome = lg.app("Vyrn.Outcome", 0, &[pair]);
            let one = {
                let z = lg.store().zero();
                lg.store().succ(z)
            };
            let (refl, eq) = (lg.store().name("Eq.refl"), lg.store().name("Eq"));
            let refl = lg.store().cnst(refl, &[one]);
            let hrun = lg.store().apps(refl, &[outcome, trap]);
            let eq = lg.store().cnst(eq, &[one]);
            let claim = lg.store().apps(eq, &[outcome, run, trap]);
            lg.check(claim, hrun).expect("the run of countUp(1) traps");
            let yes = lg.refl_true();
            let rn = lg.nat(r as u64);
            let typing = lg.typing(&model::Typing::default());
            let refute = lg.app(
                "Vyrn.Toy.refute",
                0,
                &[typing, rn, p, pre, post, args, f, t, hrun, yes, yes],
            );
            let pre = lg.app("Vyrn.F.conj", 0, &[pre]);
            let triple = lg.triple(r, typing, p, pre, post);
            let not = lg.app("Not", 0, &[triple]);
            lg.check(not, refute)
                .expect("the kernel accepts the refutation");
        });
    };
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run)
        .expect("a thread")
        .join()
        .unwrap();
}
