//! Benchmark B1 of the proofs design, in its logic form: the sum of the first
//! `n` odd numbers is `n * n`, over std/logic's `Nat`, by induction, `simp`
//! and `ring`. The kernel adds the theorem only if the term checks.

use std::path::PathBuf;
use vyrn_logic::{image, Decl, Env, ExprId, Hint};
use vyrn_prove::{prove, Case, Dicts, Seen, Tactic, Term, Unsolved};

/// What `ring` and `omega` read of std/logic/arithmetic's theorems, as the compiler
/// embeds it.
fn laws(env: &mut Env) -> Dicts {
    let mut laws = Dicts::default();
    let text = include_str!("../../vyrn-logic/logic/prove.laws");
    laws.read(text, &mut env.store, |_| true)
        .expect("the committed laws");
    laws
}

fn env() -> Env {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vyrn-logic/logic/prove.image");
    image::load(&std::fs::read(path).expect("the image")).expect("the committed image loads")
}

/// `std.logic.Nat.<op>` applied to `args`.
fn op(env: &mut Env, op: &str, args: &[ExprId]) -> ExprId {
    let s = &mut env.store;
    let n = s.name(&format!("std.logic.Nat.{op}"));
    let c = s.cnst(n, &[]);
    s.apps(c, args)
}

fn lit(env: &mut Env, n: u64) -> ExprId {
    env.store.nat_lit(n.into())
}

/// Adds `oddSum` as the elaborator writes a structural function: the
/// recursor applied to the argument.
fn add_odd_sum(env: &mut Env) -> ExprId {
    let s = &mut env.store;
    let nat = s.name("std.logic.Nat");
    let nat = s.cnst(nat, &[]);
    let one = s.succ(s.zero());
    let rec = s.name("std.logic.Nat.rec");
    let rec = s.cnst(rec, &[one]);
    let motive = s.lam(nat, nat);
    let (k, ih) = (s.bvar(1), s.bvar(0));
    let two = lit(env, 2);
    let one_ = lit(env, 1);
    let twice = op(env, "mul", &[two, k]);
    let sum = op(env, "add", &[ih, twice]);
    let step = op(env, "add", &[sum, one_]);
    let s = &mut env.store;
    let step = s.lam(nat, step);
    let step = s.lam(nat, step);
    let zero = lit(env, 0);
    let s = &mut env.store;
    let n = s.bvar(0);
    let body = s.apps(rec, &[motive, zero, step, n]);
    let value = s.lam(nat, body);
    let ty = s.pi(nat, nat);
    let name = s.name("oddSum");
    env.add(Decl::Def {
        name,
        params: Vec::new(),
        ty,
        value,
        hint: Hint::Regular(0),
    })
    .expect("the kernel accepts oddSum");
    env.store.cnst(name, &[])
}

/// `forall n, oddSum n = rhs n`, with `n` as `BVar(0)` in `rhs`.
fn statement(env: &mut Env, odd: ExprId, rhs: impl Fn(&mut Env, ExprId) -> ExprId) -> ExprId {
    let n = env.store.bvar(0);
    let r = rhs(env, n);
    let s = &mut env.store;
    let nat = s.name("std.logic.Nat");
    let nat = s.cnst(nat, &[]);
    let zero = s.zero();
    let eq = s.name(vyrn_logic::EQ);
    let eq = s.cnst(eq, &[zero]);
    let l = s.app(odd, n);
    let body = s.apps(eq, &[nat, l, r]);
    s.pi(nat, body)
}

fn script() -> Vec<Tactic> {
    let name = |n: &str| Term::Name(n.into());
    vec![
        Tactic::Intro(vec!["n".into()]),
        Tactic::Induction(
            "n".into(),
            vec![
                Case {
                    ctor: "Zero".into(),
                    names: vec![],
                    tactics: vec![Tactic::Simp(vec![name("oddSum")])],
                },
                Case {
                    ctor: "Succ".into(),
                    names: vec!["k".into(), "ih".into()],
                    tactics: vec![Tactic::Simp(vec![name("oddSum"), name("ih")]), Tactic::Ring],
                },
            ],
        ),
    ]
}

#[test]
fn the_kernel_accepts_the_proof_of_odd_sum_square() {
    let mut env = env();
    let laws = laws(&mut env);
    let odd = add_odd_sum(&mut env);
    let ty = statement(&mut env, odd, |env, n| op(env, "mul", &[n, n]));
    let proof = prove(&mut env, ty, &script(), &laws, None).expect("the script closes every goal");
    let name = env.store.name("oddSumSquare");
    let theorem = Decl::Theorem {
        name,
        params: Vec::new(),
        ty,
        value: proof,
    };
    assert_eq!(env.add(theorem), Ok(()));
}

#[test]
fn a_false_statement_leaves_the_zero_case_open() {
    let mut env = env();
    let laws = laws(&mut env);
    let odd = add_odd_sum(&mut env);
    let ty = statement(&mut env, odd, |env, n| {
        let sq = op(env, "mul", &[n, n]);
        let one = lit(env, 1);
        op(env, "add", &[sq, one])
    });
    let Err(Unsolved {
        goal: Some(goal),
        reason,
        ..
    }) = prove(&mut env, ty, &script(), &laws, None)
    else {
        panic!("a false statement has no proof");
    };
    assert_eq!(reason, "no tactic closes the goal");
    let target = env.store.show(goal.target);
    assert!(target.contains("std.logic.Nat.Zero"), "{target}");
}

#[test]
fn a_trace_names_each_tactic_by_its_preorder_index() {
    let mut env = env();
    let laws = laws(&mut env);
    let odd = add_odd_sum(&mut env);
    let ty = statement(&mut env, odd, |env, n| op(env, "mul", &[n, n]));
    let mut trace = Vec::new();
    prove(&mut env, ty, &script(), &laws, Some(&mut trace)).expect("the script closes every goal");
    let seen: Vec<(usize, Option<usize>, usize, Option<usize>)> = (trace.iter())
        .map(|s| match s {
            Seen::Step { at, before, after } => {
                (*at, None, before.len(), after.as_ref().map(Vec::len))
            }
            Seen::Arm { at, arm, .. } => (*at, Some(*arm), 1, None),
        })
        .collect();
    let expected = [
        (0, None, 1, Some(1)),
        (1, None, 1, Some(0)),
        (1, Some(0), 1, None),
        (2, None, 1, Some(0)),
        (1, Some(1), 1, None),
        (3, None, 1, Some(1)),
        (4, None, 1, Some(0)),
    ];
    assert_eq!(seen, expected);
}
