//! The model gate: each function of the toy fragment (`vyrn_lower::model`)
//! that a corpus root under `examples/`, `std/` or `site/` declares, run on
//! sampled arguments twice: its model evaluated by the logic kernel
//! (`Vyrn.exec`), and its wasm. The two agree on every sample: the same
//! value, or both trap. A sample whose model runs out of fuel is skipped and
//! counted. The run prints the functions, the samples and the time.

use std::io::BufReader;
use std::path::{Path, PathBuf};

use vyrn_frontend::ast::Type;
use vyrn_lower::model::{self, Logic};

mod common;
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
    let toy: Vec<usize> = (0..program.functions.len())
        .filter(|&i| {
            let f = &program.functions[i];
            let fits = f.module.is_none()
                && f.type_params.is_empty()
                && !f.is_extern
                && !f.is_gen
                && f.name != "main"
                && scalar(&f.ret)
                && f.params.iter().all(|p| scalar(&p.ty));
            let Some(body) = world.body_of(&f.name).filter(|_| fits) else {
                return false;
            };
            match logic.scoped(|lg| model::stmt(lg, body).map(drop)) {
                Ok(()) => true,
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
                let p = model::stmt(lg, body).expect("the model was built once");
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
