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

/// The core body of `countUp` adding `step` on each turn.
fn count_up(step: i64) -> vyrn_frontend::core::Body {
    let src = COUNT_UP.replace("STEP", &step.to_string());
    let path = slash(&repo_root().join("countup.vyrn"));
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        ..Default::default()
    };
    let loaded = vyrn_lower::load_warned(
        &src,
        &path,
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        None,
    );
    let (_, world) = loaded.0.map_err(drop).expect("countUp checks");
    world
        .body_of("countUp")
        .expect("countUp has a body")
        .clone()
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
        says: "0 <= i && s == 2 * i && i <= n && n <= 999".into(),
        measure: None,
        line: 0,
        end: 0,
    }));
    body
}

/// A certificate for `0 <= g` from `0 <= h` for `h` in `hs`: coefficients in
/// 0 to 2, the residual a constant at least 0.
fn certificate(hs: &[model::Lin], g: &model::Lin) -> Option<Vec<(i128, usize)>> {
    let width = (hs.iter().map(|h| h.ts.len())).chain([g.ts.len()]).max()?;
    let at = |l: &model::Lin, i: usize| l.ts.get(i).copied().unwrap_or(0);
    (0..3usize.pow(hs.len() as u32)).find_map(|code| {
        let ks: Vec<i128> = (0..hs.len())
            .map(|j| (code / 3usize.pow(j as u32) % 3) as i128)
            .collect();
        let term =
            |i: usize| at(g, i) - (ks.iter().zip(hs)).map(|(k, h)| k * at(h, i)).sum::<i128>();
        let c = g.c - (ks.iter().zip(hs)).map(|(k, h)| k * h.c).sum::<i128>();
        ((0..width).all(|i| term(i) == 0) && c >= 0).then(|| {
            (ks.iter().enumerate())
                .filter(|(_, k)| **k > 0)
                .map(|(j, k)| (*k, j))
                .collect()
        })
    })
}

/// The type `toy_sound` gives: `Triple (fun s => (F.all pre).holds s) p
/// (fun v s' => post.holds (s'.set r v))`.
fn triple(lg: &mut Logic, r: usize, p: ExprId, pre: ExprId, post: ExprId) -> ExprId {
    let env = lg.k("Vyrn.Env", 0);
    let int64 = lg.k("Vyrn.Int64", 0);
    let all = lg.app("Vyrn.F.all", 0, &[pre]);
    let s = lg.store().bvar(0);
    let holds = lg.app("Vyrn.F.holds", 0, &[s, all]);
    let pre_fn = lg.store().lam(env, holds);
    let (v, s1) = (lg.store().bvar(1), lg.store().bvar(0));
    let r = lg.nat(r as u64);
    let set = lg.app("Vyrn.Env.set", 0, &[s1, r, v]);
    let holds = lg.app("Vyrn.F.holds", 0, &[set, post]);
    let inner = lg.store().lam(env, holds);
    let post_fn = lg.store().lam(int64, inner);
    lg.app("Vyrn.Triple", 0, &[pre_fn, p, post_fn])
}

/// `@Eq.refl Bool true`.
fn refl_true(lg: &mut Logic) -> ExprId {
    let one = {
        let z = lg.store().zero();
        lg.store().succ(z)
    };
    let refl = lg.store().name("Eq.refl");
    let refl = lg.store().cnst(refl, &[one]);
    let (bool, yes) = (lg.k("Bool", 0), lg.k("Bool.true", 0));
    lg.store().apps(refl, &[bool, yes])
}

/// The pre- and postcondition of `countUp` over `body`'s slots, the result
/// in slot `r`: `0 <= n <= 999` and `r == 2 * n`.
fn count_up_spec(lg: &mut Logic, body: &vyrn_frontend::core::Body) -> (usize, ExprId, ExprId) {
    let r = body.names.len();
    let promised = (body.promises.iter())
        .filter(|(n, _)| body.params.contains(n))
        .flat_map(|(_, p)| &p.atoms);
    let pre: Vec<model::Lin> = (body.assumes.iter().chain(promised))
        .flat_map(|a| model::atom_lins(a).expect("a toy clause"))
        .collect();
    let n = slot(body, "n").index();
    let lin = |c: i128, ks: &[(usize, i128)]| {
        let mut ts = vec![0; r + 1];
        for (x, k) in ks {
            ts[*x] = *k;
        }
        model::Lin { c, ts }
    };
    let post = [lin(0, &[(r, 1), (n, -2)]), lin(0, &[(r, -1), (n, 2)])];
    let pre = lg.lins(&pre);
    let post = lg.lins(&post);
    let post = lg.app("Vyrn.F.all", 0, &[post]);
    (r, pre, post)
}

#[test]
fn count_up_is_proved_and_its_wrong_body_is_refuted() {
    let run = || {
        let mut lg = std_logic();
        let body = with_invariant(count_up(2));
        lg.scoped(|lg| {
            let p = model::stmt(lg, &body).expect("countUp is in the toy fragment");
            let (r, pre, post) = count_up_spec(lg, &body);
            let ff = lg.k("Vyrn.F.ff", 0);
            let q = lg.app("Vyrn.Post.mk", 0, &[ff, ff, ff, post]);
            let rn = lg.nat(r as u64);
            let wp = lg.app("Vyrn.wp", 0, &[rn, p, q]);
            let (_, args) = lg.ctor(wp).expect("wp evaluates");
            let (_, qo) = lg.ctor(args[1]).expect("wp gives a pair");
            let (fty, imps) = (lg.k("Vyrn.F", 0), lg.app("Vyrn.F.imps", 0, &[pre, qo[2]]));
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
                let hs: Vec<model::Lin> = (hs.into_iter())
                    .map(|h| lg.lin_value(h).expect("a premise"))
                    .collect();
                let g = lg.lin_value(hg[3]).expect("a goal");
                let found = certificate(&hs, &g)
                    .unwrap_or_else(|| panic!("no certificate for {g:?} from {hs:?}"));
                let int = lg.k("Int", 0);
                let lin = lg.k("Vyrn.Lin", 0);
                let pair = lg.app("Prod", 2, &[int, lin]);
                let uses: Vec<ExprId> = (found.iter())
                    .map(|(k, j)| {
                        let (k, h) = (lg.int(*k), lg.lin(&hs[*j]));
                        lg.app("Prod.mk", 2, &[int, lin, k, h])
                    })
                    .collect();
                let uses = lg.list(pair, &uses);
                certs.push(lg.app("Vyrn.Cert.sum", 0, &[uses]));
            }
            let cert = lg.k("Vyrn.Cert", 0);
            let certs = lg.list(cert, &certs);
            let yes = refl_true(lg);
            let proof = lg.app("Vyrn.toy_sound", 0, &[rn, p, pre, post, certs, yes]);
            let ty = triple(lg, r, p, pre, post);
            lg.check(ty, proof)
                .expect("the kernel accepts the proof of countUp");
            println!(
                "countUp: {} conditions, each closed by a certificate",
                goals.len()
            );
        });

        let body = count_up(3);
        lg.scoped(|lg| {
            let p = model::stmt(lg, &body).expect("the wrong body is in the toy fragment");
            let (r, pre, post) = count_up_spec(lg, &body);
            let n = slot(&body, "n").index();
            assert_eq!(
                lg.exec(p, &[(n, 1)], 10),
                Ok(None),
                "countUp(1) traps at its result check"
            );
            let s = lg.state(&[(n, 1)]);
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
            let yes = refl_true(lg);
            let rn = lg.nat(r as u64);
            let refute = lg.app(
                "Vyrn.Toy.refute",
                0,
                &[rn, p, pre, post, s, f, t, hrun, yes],
            );
            let triple = triple(lg, r, p, pre, post);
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
