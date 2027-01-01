//! One fact per test: each rule of the logic kernel, accepted and refused.
//! Terms are built by hand with de Bruijn indices; `#0` is the nearest binder.

use std::io::BufReader;
use vyrn_logic::{
    export, Decl, Env, Expr, ExprId, Hint, IndType, Inductive, KernelError, Level, LevelId, Name,
};

struct T {
    env: Env,
    bvars: Vec<ExprId>,
}

impl T {
    fn new() -> T {
        T::with(Env::default())
    }
    fn with(mut env: Env) -> T {
        let bvars = (0..8).map(|i| env.store.bvar(i)).collect();
        T { env, bvars }
    }
    fn n(&mut self, s: &str) -> Name {
        self.env.store.name(s)
    }
    fn c(&mut self, s: &str, ls: &[LevelId]) -> ExprId {
        let n = self.n(s);
        self.env.store.cnst(n, ls)
    }
    fn sort(&mut self, k: u32) -> ExprId {
        let mut l = self.env.store.zero();
        for _ in 0..k {
            l = self.env.store.succ(l);
        }
        self.env.store.sort(l)
    }
    fn b(&self, i: usize) -> ExprId {
        self.bvars[i]
    }
    fn app(&mut self, f: ExprId, args: &[ExprId]) -> ExprId {
        self.env.store.apps(f, args)
    }
    fn pi(&mut self, d: ExprId, b: ExprId) -> ExprId {
        self.env.store.pi(d, b)
    }
    fn lam(&mut self, d: ExprId, b: ExprId) -> ExprId {
        self.env.store.lam(d, b)
    }
    fn u(&mut self) -> (Name, LevelId) {
        let u = self.n("u");
        (u, self.env.store.param(u))
    }

    /// `Nat` with `zero` and `succ`, and `Eq.{u} {a : Sort u} (x : a) : a -> Prop` with `refl`.
    fn nat_eq(&mut self) {
        let ty = self.sort(1);
        let nat = self.c("std.logic.Nat", &[]);
        let succ = self.pi(nat, nat);
        let d = Inductive {
            params: vec![],
            num_params: 0,
            types: vec![IndType {
                name: self.n("std.logic.Nat"),
                ty,
                ctors: vec![
                    (self.n("std.logic.Nat.Zero"), nat),
                    (self.n("std.logic.Nat.Succ"), succ),
                ],
            }],
        };
        self.env.add(Decl::Inductive(d)).unwrap();
        let (u, lu) = self.u();
        let sort_u = self.env.store.sort(lu);
        let prop = self.sort(0);
        let eq_ty = {
            let inner = self.pi(self.b(1), prop);
            let mid = self.pi(self.b(0), inner);
            self.pi(sort_u, mid)
        };
        let eq = self.c("Eq", &[lu]);
        let refl_body = {
            let (a, x) = (self.b(1), self.b(0));
            self.app(eq, &[a, x, x])
        };
        let refl_ty = {
            let mid = self.pi(self.b(0), refl_body);
            self.pi(sort_u, mid)
        };
        let d = Inductive {
            params: vec![u],
            num_params: 2,
            types: vec![IndType {
                name: self.n("Eq"),
                ty: eq_ty,
                ctors: vec![(self.n("Eq.refl"), refl_ty)],
            }],
        };
        self.env.add(Decl::Inductive(d)).unwrap();
    }

    /// Defines `d` as `value` of type `ty`, over the universes `params`.
    fn def(&mut self, params: Vec<Name>, ty: ExprId, value: ExprId) -> Result<(), KernelError> {
        let name = self.n("d");
        let hint = Hint::Abbrev;
        self.env.add(Decl::Def {
            name,
            params,
            ty,
            value,
            hint,
        })
    }

    /// Declares the type `name` in `Sort u` of one constructor `mk`, whose
    /// type `ctor` makes from the type's.
    fn one_ctor(&mut self, name: &str, u: u32, ctor: impl FnOnce(&mut T, ExprId) -> ExprId) {
        let (ty, own) = (self.sort(u), self.c(name, &[]));
        let mk = ctor(self, own);
        let d = Inductive {
            params: vec![],
            num_params: 0,
            types: vec![IndType {
                name: self.n(name),
                ty,
                ctors: vec![(self.n(&format!("{name}.mk")), mk)],
            }],
        };
        self.env.add(Decl::Inductive(d)).unwrap();
    }

    /// `add m n` by recursion on `n`, through `Nat.rec`.
    fn add(&mut self, name: &str) -> Result<(), KernelError> {
        let nat = self.c("std.logic.Nat", &[]);
        let one = self.env.store.succ(self.env.store.zero());
        let rec = self.c("std.logic.Nat.rec", &[one]);
        let succ = self.c("std.logic.Nat.Succ", &[]);
        let motive = self.lam(nat, nat);
        let step = {
            let ih = self.b(0);
            let s = self.app(succ, &[ih]);
            let inner = self.lam(nat, s);
            self.lam(nat, inner)
        };
        let body = {
            let (m, n) = (self.b(1), self.b(0));
            self.app(rec, &[motive, m, step, n])
        };
        let value = {
            let inner = self.lam(nat, body);
            self.lam(nat, inner)
        };
        let ty = {
            let inner = self.pi(nat, nat);
            self.pi(nat, inner)
        };
        let name = self.n(name);
        self.env.add(Decl::Def {
            name,
            params: vec![],
            ty,
            value,
            hint: Hint::Regular(1),
        })
    }

    fn num(&mut self, k: u32) -> ExprId {
        let mut e = self.c("std.logic.Nat.Zero", &[]);
        let succ = self.c("std.logic.Nat.Succ", &[]);
        for _ in 0..k {
            e = self.app(succ, &[e]);
        }
        e
    }

    /// `theorem name : Eq Nat lhs rhs := Eq.refl Nat rhs`.
    fn by_rfl(&mut self, name: &str, lhs: ExprId, rhs: ExprId) -> Result<(), KernelError> {
        let one = self.env.store.succ(self.env.store.zero());
        let nat = self.c("std.logic.Nat", &[]);
        let eq = self.c("Eq", &[one]);
        let refl = self.c("Eq.refl", &[one]);
        let ty = self.app(eq, &[nat, lhs, rhs]);
        let value = self.app(refl, &[nat, rhs]);
        let name = self.n(name);
        self.env.add(Decl::Theorem {
            name,
            params: vec![],
            ty,
            value,
        })
    }
}

#[test]
fn nat_rec_has_lean_type() {
    let mut t = T::new();
    t.nat_eq();
    let (_, lu) = t.u();
    let nat = t.c("std.logic.Nat", &[]);
    let zero = t.c("std.logic.Nat.Zero", &[]);
    let succ = t.c("std.logic.Nat.Succ", &[]);
    let sort_u = t.env.store.sort(lu);
    let motive_ty = t.pi(nat, sort_u);
    let m_zero = t.app(t.b(0), &[zero]);
    let m_succ = {
        let goal = {
            let n = t.b(1);
            let sn = t.app(succ, &[n]);
            t.app(t.b(3), &[sn])
        };
        let ih_ty = t.app(t.b(2), &[t.b(0)]);
        let inner = t.pi(ih_ty, goal);
        t.pi(nat, inner)
    };
    let result = t.app(t.b(3), &[t.b(0)]);
    let expected = {
        let r = t.pi(nat, result);
        let r = t.pi(m_succ, r);
        let r = t.pi(m_zero, r);
        t.pi(motive_ty, r)
    };
    let rec = t.n("std.logic.Nat.rec");
    assert_eq!(t.env.get(rec).unwrap().ty, expected);
}

#[test]
fn rfl_proves_a_computation() {
    let mut t = T::new();
    t.nat_eq();
    t.add("add").unwrap();
    let add = t.c("add", &[]);
    let (two, four) = (t.num(2), t.num(4));
    let lhs = t.app(add, &[two, two]);
    assert_eq!(t.by_rfl("two_add_two", lhs, four), Ok(()));
}

#[test]
fn rfl_refuses_a_false_equation() {
    let mut t = T::new();
    t.nat_eq();
    t.add("add").unwrap();
    let add = t.c("add", &[]);
    let (two, three) = (t.num(2), t.num(3));
    let lhs = t.app(add, &[two, two]);
    assert!(matches!(
        t.by_rfl("bad", lhs, three),
        Err(KernelError::Mismatch { .. })
    ));
}

#[test]
fn a_negative_occurrence_is_refused() {
    let mut t = T::new();
    t.nat_eq();
    let bad = t.c("Bad", &[]);
    let nat = t.c("std.logic.Nat", &[]);
    let arrow = t.pi(bad, nat);
    let mk = t.pi(arrow, bad);
    let ty = t.sort(1);
    let d = Inductive {
        params: vec![],
        num_params: 0,
        types: vec![IndType {
            name: t.n("Bad"),
            ty,
            ctors: vec![(t.n("Bad.mk"), mk)],
        }],
    };
    let r = t.env.add(Decl::Inductive(d));
    assert_eq!(
        r,
        Err(KernelError::NotPositive {
            ctor: "Bad.mk".into(),
            arg: 1
        })
    );
    let bad = t.n("Bad");
    assert!(t.env.get(bad).is_none(), "a refused block adds nothing");
}

#[test]
fn a_field_above_its_universe_is_refused() {
    let mut t = T::new();
    let ty = t.sort(1);
    let big = t.c("Big", &[]);
    let mk = t.pi(ty, big);
    let d = Inductive {
        params: vec![],
        num_params: 0,
        types: vec![IndType {
            name: t.n("Big"),
            ty,
            ctors: vec![(t.n("Big.mk"), mk)],
        }],
    };
    assert_eq!(
        t.env.add(Decl::Inductive(d)),
        Err(KernelError::Universe {
            ctor: "Big.mk".into(),
            arg: 1
        })
    );
}

#[test]
fn type_in_type_is_refused() {
    let mut t = T::new();
    let ty = t.sort(1);
    let name = t.n("typeInType");
    let r = t.env.add(Decl::Def {
        name,
        params: vec![],
        ty,
        value: ty,
        hint: Hint::Abbrev,
    });
    assert!(matches!(r, Err(KernelError::Mismatch { .. })));
}

#[test]
fn an_undeclared_universe_parameter_is_refused() {
    let mut t = T::new();
    let (_, lu) = t.u();
    let ty = t.env.store.sort(lu);
    let ty2 = t.env.store.succ(lu);
    let ty2 = t.env.store.sort(ty2);
    let name = t.n("s");
    let r = t.env.add(Decl::Def {
        name,
        params: vec![],
        ty: ty2,
        value: ty,
        hint: Hint::Abbrev,
    });
    assert_eq!(r, Err(KernelError::UnknownLevel("u".into())));
}

#[test]
fn an_unknown_constant_is_refused() {
    let mut t = T::new();
    let (prop, gone) = (t.sort(0), t.c("gone", &[]));
    assert_eq!(
        t.def(vec![], prop, gone),
        Err(KernelError::Unknown("gone".into()))
    );
}

#[test]
fn a_name_is_declared_once() {
    let mut t = T::new();
    let (prop, ty) = (t.sort(0), t.sort(1));
    assert_eq!(t.def(vec![], ty, prop), Ok(()));
    let again = t.def(vec![], ty, prop);
    assert_eq!(again, Err(KernelError::AlreadyDeclared("d".into())));
}

#[test]
fn a_universe_parameter_is_declared_once() {
    let mut t = T::new();
    let ((u, _), prop, ty) = (t.u(), t.sort(0), t.sort(1));
    assert_eq!(
        t.def(vec![u, u], ty, prop),
        Err(KernelError::DuplicateLevel("u".into()))
    );
}

#[test]
fn a_constant_takes_as_many_universes_as_it_declares() {
    let mut t = T::new();
    t.nat_eq();
    let zero = t.env.store.zero();
    let (nat, eq) = (t.c("std.logic.Nat", &[zero]), t.c("Eq", &[]));
    let (prop, ty) = (t.sort(0), t.sort(1));
    let few = |n: &str| Err(KernelError::LevelCount(n.into()));
    assert_eq!(t.def(vec![], ty, nat), few("std.logic.Nat"));
    assert_eq!(t.def(vec![], prop, eq), few("Eq"));
}

#[test]
fn a_declared_term_has_no_loose_or_free_variable() {
    let mut t = T::new();
    let (prop, loose) = (t.sort(0), t.b(0));
    let free = t.env.session().local(prop);
    for e in [loose, free] {
        let open = Err(KernelError::NotClosed("d".into()));
        assert_eq!(t.def(vec![], prop, e), open);
        assert_eq!(t.def(vec![], e, prop), open);
    }
}

#[test]
fn the_type_of_a_declaration_and_of_a_binder_is_a_type() {
    let mut t = T::new();
    t.nat_eq();
    let (nat, zero) = (t.c("std.logic.Nat", &[]), t.c("std.logic.Nat.Zero", &[]));
    let not = |t: &T| Err(KernelError::NotAType(t.env.store.show(zero)));
    let refused = not(&t);
    assert_eq!(t.def(vec![], zero, zero), refused);
    let (pi, lam) = (t.pi(zero, nat), t.lam(zero, nat));
    let ty = t.sort(1);
    assert_eq!(t.def(vec![], ty, pi), refused);
    assert_eq!(t.def(vec![], ty, lam), refused);
}

#[test]
fn only_a_function_is_applied() {
    let mut t = T::new();
    t.nat_eq();
    let (nat, zero) = (t.c("std.logic.Nat", &[]), t.c("std.logic.Nat.Zero", &[]));
    let applied = t.app(zero, &[zero]);
    let r = t.def(vec![], nat, applied);
    assert!(matches!(r, Err(KernelError::NotAFunction(_))), "{r:?}");
}

/// A projection reads a field a structure has, by the structure's own name,
/// and of a proof only what is itself a proof: a witness read back out of a
/// proposition would tell equal proofs apart.
#[test]
fn a_projection_reads_a_field_of_its_structure() {
    let mut t = T::new();
    t.nat_eq();
    let (nat, zero) = (t.c("std.logic.Nat", &[]), t.c("std.logic.Nat.Zero", &[]));
    t.one_ctor("Box", 1, |t, own| t.pi(nat, own));
    t.one_ctor("Other", 1, |t, own| t.pi(nat, own));
    // `Some.mk : (n : Nat) -> n = n -> Some`, a proposition.
    t.one_ctor("Some", 0, |t, own| {
        let one = t.env.store.succ(t.env.store.zero());
        let eq = t.c("Eq", &[one]);
        let same = t.app(eq, &[nat, t.b(0), t.b(0)]);
        let held = t.pi(same, own);
        t.pi(nat, held)
    });
    let mk = t.c("Box.mk", &[]);
    let boxed = t.app(mk, &[zero]);
    let mut read = |of: &str, i: u32, x: ExprId| {
        let of = t.n(of);
        let e = t.env.store.mk(Expr::Proj(of, i, x));
        let r = t.env.session().infer(e);
        r.map(|ty| ty == nat)
    };
    assert_eq!(read("Box", 0, boxed), Ok(true));
    let bad = |r| assert!(matches!(r, Err(KernelError::BadProj(_))), "{r:?}");
    bad(read("Box", 1, boxed));
    bad(read("Other", 0, boxed));
    bad(read("std.logic.Nat", 0, zero));
    let some = t.c("Some", &[]);
    let name = t.n("Some");
    let field = t.env.store.mk(Expr::Proj(name, 0, t.bvars[0]));
    let (ty, value) = (t.pi(some, nat), t.lam(some, field));
    bad(t.def(vec![], ty, value).map(|()| true));
}

#[test]
fn proofs_of_one_proposition_are_equal() {
    let mut t = T::new();
    t.nat_eq();
    let prop = t.sort(0);
    let two = t.c("Two", &[]);
    let d = Inductive {
        params: vec![],
        num_params: 0,
        types: vec![IndType {
            name: t.n("Two"),
            ty: prop,
            ctors: vec![(t.n("Two.a"), two), (t.n("Two.b"), two)],
        }],
    };
    t.env.add(Decl::Inductive(d)).unwrap();
    let zero = t.env.store.zero();
    let eq = t.c("Eq", &[zero]);
    let refl = t.c("Eq.refl", &[zero]);
    let (a, b) = (t.c("Two.a", &[]), t.c("Two.b", &[]));
    let ty = t.app(eq, &[two, a, b]);
    let value = t.app(refl, &[two, a]);
    let name = t.n("irrelevant");
    assert_eq!(
        t.env.add(Decl::Theorem {
            name,
            params: vec![],
            ty,
            value
        }),
        Ok(())
    );
}

#[test]
fn a_theorem_states_a_proposition() {
    let mut t = T::new();
    t.nat_eq();
    let nat = t.c("std.logic.Nat", &[]);
    let zero = t.c("std.logic.Nat.Zero", &[]);
    let name = t.n("notProp");
    let r = t.env.add(Decl::Theorem {
        name,
        params: vec![],
        ty: nat,
        value: zero,
    });
    assert_eq!(r, Err(KernelError::TheoremNotProp("notProp".into())));
}

#[test]
fn only_the_three_axioms_are_accepted() {
    let mut t = T::new();
    let prop = t.sort(0);
    let pi = t.pi(prop, t.b(0));
    let name = t.n("False.elim'");
    assert_eq!(
        t.env.add(Decl::Axiom {
            name,
            params: vec![],
            ty: pi
        }),
        Err(KernelError::Axiom("False.elim'".into()))
    );
}

#[test]
fn quot_needs_eq() {
    let mut t = T::new();
    assert!(t.env.add(Decl::Quot).is_err());
    let mut t = T::with(Env::lean());
    assert_eq!(
        t.env.add(Decl::Quot),
        Err(KernelError::Quot("`Eq` is not declared"))
    );
    t.nat_eq();
    assert_eq!(t.env.add(Decl::Quot), Ok(()));
}

#[test]
fn level_order_reads_imax() {
    let mut t = T::new();
    let (_, u) = t.u();
    let v = t.n("v");
    let v = t.env.store.param(v);
    let s = &mut t.env.store;
    let zero = s.zero();
    let imax_u0 = s.level(Level::IMax(u, zero));
    let imax_uv = s.level(Level::IMax(u, v));
    let max_uv = s.level(Level::Max(u, v));
    let su = s.succ(u);
    assert!(s.level_eq(imax_u0, zero));
    assert!(s.level_leq(imax_uv, max_uv));
    assert!(!s.level_leq(max_uv, imax_uv));
    assert!(!s.level_leq(su, u));
}

const NAT_COMM: &str = include_str!("natcomm.ndjson");

#[test]
fn lean_export_of_nat_add_comm_checks() {
    let mut env = Env::lean();
    let r = export::check(&mut env, BufReader::new(NAT_COMM.as_bytes())).unwrap();
    assert_eq!((r.accepted, r.refused.len()), (37, 0));
}

/// `leanexport` of `tt_free`, whose proof is `Iff.rfl`, in this file:
///
/// ```lean
/// structure Env where
///   v : Nat -> Nat
/// def Env.set (rho : Env) (x w : Nat) : Env := Env.mk (fun y => cond (Nat.beq y x) w (rho.v y))
/// inductive F where
///   | tt
///   | big (k : Nat)
/// def F.holds (rho : Env) : F -> Prop
///   | .tt => True
///   | .big k => rho.v k + 9223372036854775808 = 0
/// theorem tt_free (x w : Nat) (rho : Env) : F.tt.holds (rho.set x w) <-> F.tt.holds rho := Iff.rfl
/// ```
const MATCH_ARMS: &str = include_str!("matcharms.ndjson");

/// Two applications of one matcher unfold before their arguments compare: the
/// `big` arm would add the literal in unary.
#[test]
fn a_matcher_unfolds_before_its_arms_compare() {
    let mut env = Env::lean();
    let r = export::check(&mut env, BufReader::new(MATCH_ARMS.as_bytes())).unwrap();
    assert_eq!((r.accepted, r.refused.len()), (42, 0));
}

#[test]
fn a_wrong_recursor_in_an_export_is_refused() {
    let at = NAT_COMM.find("\"rhs\":").expect("a recursor rule") + "\"rhs\":".len();
    let end = at + NAT_COMM[at..].find(|c: char| !c.is_ascii_digit()).unwrap();
    let tampered = format!("{}0{}", &NAT_COMM[..at], &NAT_COMM[end..]);
    let mut env = Env::lean();
    let r = export::check(&mut env, BufReader::new(tampered.as_bytes())).unwrap();
    let (_, e) = &r.refused[0];
    assert!(matches!(
        e,
        KernelError::Inductive {
            reason: "the export's recursor differs from the kernel's",
            ..
        }
    ));
}

#[test]
fn nat_literals_compute() {
    let mut env = Env::lean();
    export::check(&mut env, BufReader::new(NAT_COMM.as_bytes())).unwrap();
    let mut t = T::with(env);
    let add = t.c("Nat.add", &[]);
    let big = |t: &mut T, s: &str| t.env.store.nat_lit(s.parse().unwrap());
    let a = big(&mut t, "340282366920938463463374607431768211456");
    let sum = big(&mut t, "680564733841876926926749214863536422912");
    let wrong = big(&mut t, "680564733841876926926749214863536422913");
    let lhs = t.app(add, &[a, a]);
    assert_eq!(t.by_rfl("big", lhs, sum), Ok(()));
    assert!(t.by_rfl("bigWrong", lhs, wrong).is_err());
}

/// The kernel computes std/logic's `+` on literals because the definition
/// satisfies the equations of addition, by which it is addition.
#[test]
fn an_operation_of_std_logic_computes_on_literals() {
    let mut t = T::new();
    t.nat_eq();
    t.add("std.logic.Nat.add").unwrap();
    let add = t.c("std.logic.Nat.add", &[]);
    let [a, sum, wrong] = ["36893488147419103232", "73786976294838206464", "1"]
        .map(|n| t.env.store.nat_lit(n.parse().unwrap()));
    let lhs = t.app(add, &[a, a]);
    assert_eq!(t.by_rfl("sum", lhs, sum), Ok(()));
    assert!(t.by_rfl("wrongSum", lhs, wrong).is_err());
}

/// An operand that reads a local it does not depend on is a literal too, and
/// one that waits for a local unrolls no count beside it.
#[test]
fn an_operation_computes_under_locals() {
    let mut t = T::new();
    t.nat_eq();
    t.add("std.logic.Nat.add").unwrap();
    let nat = t.c("std.logic.Nat", &[]);
    let add = t.c("std.logic.Nat.add", &[]);
    let (big, twice) = ["36893488147419103232", "73786976294838206464"]
        .map(|n| t.env.store.nat_lit(n.parse().unwrap()))
        .into();
    let mut s = t.env.session();
    let x = s.local(nat);
    let b = s.store().mk(Expr::BVar(0));
    // `(fun _ => big) x + big`, and `x + big` beside it.
    let konst = s.store().mk(Expr::Lam(nat, big));
    let read = s.store().app(konst, x);
    let sum = s.store().apps(add, &[read, big]);
    assert_eq!(s.is_def_eq(sum, twice), Ok(true));
    assert_eq!(s.is_def_eq(sum, big), Ok(false));
    let waits = s.store().apps(add, &[x, big]);
    let nested = s.store().apps(add, &[waits, big]);
    let id = s.store().mk(Expr::Lam(nat, b));
    let same = s.store().app(id, nested);
    assert_eq!(s.is_def_eq(same, nested), Ok(true));
}

/// A definition under the name of std/logic's `*` or std/logic/arithmetic's difference
/// that adds is refused, so the name computes nothing its definition does not
/// say.
#[test]
fn an_operation_of_std_logic_satisfies_its_equations() {
    let mut t = T::new();
    t.nat_eq();
    t.add("std.logic.Nat.add").unwrap();
    for name in ["std.logic.Nat.mul", "std.logic.arithmetic.apart"] {
        assert_eq!(t.add(name), Err(KernelError::Operation(name.into())));
    }
}

/// A constructor `C : Nat -> Nat -> E` under an operation's name is refused:
/// computed as the operation, `C 1 2` and `C 2 1` would be one term.
#[test]
fn a_constructor_takes_no_name_the_kernel_computes() {
    for name in ["std.logic.Nat.add", "Nat.add", "Nat.log2"] {
        let mut t = T::with(Env::lean());
        t.nat_eq();
        let (nat, e, ty) = (t.c("std.logic.Nat", &[]), t.c("E", &[]), t.sort(1));
        let ctor = t.pi(nat, e);
        let ctor = t.pi(nat, ctor);
        let d = Inductive {
            params: vec![],
            num_params: 0,
            types: vec![IndType {
                name: t.n("E"),
                ty,
                ctors: vec![(t.n(name), ctor)],
            }],
        };
        let refused = Err(KernelError::Operation(name.into()));
        assert_eq!(t.env.add(Decl::Inductive(d)), refused);
    }
}

/// The type of the literals has the constructors the kernel reads literals
/// as. A type of its name with one more value, a constructor of its
/// constructor's name elsewhere, and a definition of either are refused.
#[test]
fn the_literals_type_has_zero_and_succ_alone() {
    let mut t = T::new();
    let (nat, ty) = (t.c("std.logic.Nat", &[]), t.sort(1));
    let step = t.pi(nat, nat);
    let mut three = |ctors: Vec<(&str, ExprId)>, name: &str| {
        let ctors = ctors.into_iter().map(|(n, ty)| (t.n(n), ty)).collect();
        let name = t.n(name);
        t.env.add(Decl::Inductive(Inductive {
            params: vec![],
            num_params: 0,
            types: vec![IndType { name, ty, ctors }],
        }))
    };
    let (zero, succ) = ("std.logic.Nat.Zero", "std.logic.Nat.Succ");
    let refused = |n: &str| Err(KernelError::Literals(n.into()));
    let more = vec![(zero, nat), (succ, step), ("std.logic.Nat.More", nat)];
    assert_eq!(three(more, "std.logic.Nat"), refused("std.logic.Nat"));
    let swapped = vec![(succ, step), (zero, nat)];
    assert_eq!(three(swapped, "std.logic.Nat"), refused("std.logic.Nat"));
    let e = t.c("E", &[]);
    let d = Inductive {
        params: vec![],
        num_params: 0,
        types: vec![IndType {
            name: t.n("E"),
            ty,
            ctors: vec![(t.n(zero), e)],
        }],
    };
    assert_eq!(t.env.add(Decl::Inductive(d)), refused(zero));
    let prop = t.sort(0);
    let name = t.n("std.logic.Nat");
    let def = Decl::Def {
        name,
        params: vec![],
        ty,
        value: prop,
        hint: Hint::Abbrev,
    };
    assert_eq!(t.env.add(def), refused("std.logic.Nat"));
    t.nat_eq();
}

/// `slow n x` recurses on `n` one step at a time, so unfolding it on a large
/// literal never ends. Compared with `inst.1 n x`, where `inst := S.mk slow`,
/// the kernel reduces the projection first, as Lean does, and never unfolds
/// `slow`.
#[test]
fn a_projection_reduces_before_the_other_side_unfolds() {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut t = T::new();
        t.nat_eq();
        let nat = t.c("std.logic.Nat", &[]);
        let nat2 = {
            let inner = t.pi(nat, nat);
            t.pi(nat, inner)
        };
        let one = t.env.store.succ(t.env.store.zero());
        let rec = t.c("std.logic.Nat.rec", &[one]);
        let motive = t.lam(nat, nat);
        let step = {
            let ih = t.b(0);
            let inner = t.lam(nat, ih);
            t.lam(nat, inner)
        };
        let body = {
            let (n, x) = (t.b(1), t.b(0));
            t.app(rec, &[motive, x, step, n])
        };
        let value = {
            let inner = t.lam(nat, body);
            t.lam(nat, inner)
        };
        let def = |t: &mut T, name: &str, ty, value| {
            let name = t.n(name);
            t.env.add(Decl::Def {
                name,
                params: vec![],
                ty,
                value,
                hint: Hint::Regular(1),
            })
        };
        def(&mut t, "slow", nat2, value).unwrap();
        let s = t.c("S", &[]);
        let mk_ty = t.pi(nat2, s);
        let ty1 = t.sort(1);
        let d = Inductive {
            params: vec![],
            num_params: 0,
            types: vec![IndType {
                name: t.n("S"),
                ty: ty1,
                ctors: vec![(t.n("S.mk"), mk_ty)],
            }],
        };
        t.env.add(Decl::Inductive(d)).unwrap();
        let (mk, slow) = (t.c("S.mk", &[]), t.c("slow", &[]));
        let inst_value = t.app(mk, &[slow]);
        def(&mut t, "inst", s, inst_value).unwrap();
        let big = t.env.store.nat_lit(1u64.wrapping_shl(40).into());
        let zero = t.c("std.logic.Nat.Zero", &[]);
        let lhs = t.app(slow, &[big, zero]);
        let inst = t.c("inst", &[]);
        let s_name = t.n("S");
        let field = t.env.store.mk(vyrn_logic::Expr::Proj(s_name, 0, inst));
        let rhs = t.app(field, &[big, zero]);
        done.send(t.by_rfl("viaProjection", rhs, lhs)).unwrap();
    });
    let r = wait.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(r, Ok(Ok(())));
}

/// std/logic's axiom is taken with its own statement: a kernel that read its
/// name alone would take `forall p q: Prop, p == q` for it, and one that read
/// `Equal`'s name alone would take it over any other family.
#[test]
fn the_axiom_is_taken_by_its_statement() {
    assert!(matches!(axiom(false, true), Err(KernelError::Axiom(_))));
    assert!(matches!(axiom(true, false), Err(KernelError::Axiom(_))));
    assert_eq!(axiom(true, true), Ok(()));
}

/// Adds the axiom, with its `premises` or without, over an `Equal` with its
/// one rule if `least`, or with a second, `any(a, b): Equal(a, b)`.
fn axiom(premises: bool, least: bool) -> Result<(), KernelError> {
    let mut t = T::new();
    t.nat_eq();
    let (u, lu) = t.u();
    let (sort, prop) = {
        let up = t.env.store.succ(lu);
        (t.env.store.sort(up), t.sort(0))
    };
    let equal = t.c(vyrn_logic::EQ, &[lu]);
    let ty = {
        let inner = t.pi(t.b(1), prop);
        let mid = t.pi(t.b(0), inner);
        t.pi(sort, mid)
    };
    let refl = {
        let same = t.app(equal, &[t.b(1), t.b(0), t.b(0)]);
        let mid = t.pi(t.b(0), same);
        t.pi(sort, mid)
    };
    let mut ctors = vec![(t.n(vyrn_logic::REFL), refl)];
    if !least {
        let any = t.app(equal, &[t.b(2), t.b(1), t.b(0)]);
        let any = t.pi(t.b(1), any);
        let any = t.pi(t.b(0), any);
        ctors.push((t.n("std.logic.Equal.any"), t.pi(sort, any)));
    }
    let d = Inductive {
        params: vec![u],
        num_params: 2,
        types: vec![IndType {
            name: t.n(vyrn_logic::EQ),
            ty,
            ctors,
        }],
    };
    t.env.add(Decl::Inductive(d)).unwrap();
    let zero = t.env.store.zero();
    let same = t.c(vyrn_logic::EQ, &[zero]);
    let (p, q) = if premises { (3, 2) } else { (1, 0) };
    let mut ty = t.app(same, &[prop, t.b(p), t.b(q)]);
    if premises {
        let (there, back) = (t.pi(t.b(1), t.b(1)), t.pi(t.b(1), t.b(3)));
        ty = t.pi(back, ty);
        ty = t.pi(there, ty);
    }
    ty = t.pi(prop, ty);
    ty = t.pi(prop, ty);
    let name = t.n(vyrn_logic::EXTENSIONAL);
    t.env.add(Decl::Axiom {
        name,
        params: vec![],
        ty,
    })
}

/// The logic trusts none of Lean's names: `Nat.add` is a constant like any
/// other, and an axiom of Lean's is refused.
#[test]
fn the_logic_has_none_of_leans_rules() {
    let mut t = T::new();
    t.nat_eq();
    t.add("Nat.add").unwrap();
    let nat = t.c("std.logic.Nat", &[]);
    let ty = {
        let inner = t.pi(nat, nat);
        t.pi(nat, inner)
    };
    let name = t.n("Nat.mul");
    let (params, value) = (vec![], t.c("Nat.add", &[]));
    let hint = Hint::Regular(2);
    t.env
        .add(Decl::Def {
            name,
            params,
            ty,
            value,
            hint,
        })
        .unwrap();
    let mul = t.c("Nat.mul", &[]);
    let two = t.num(2);
    let three = t.num(3);
    let (lhs, five, six) = (t.app(mul, &[two, three]), t.num(5), t.num(6));
    assert_eq!(t.by_rfl("itsDefinition", lhs, five), Ok(()));
    assert!(t.by_rfl("itsName", lhs, six).is_err());
    let sort = t.sort(0);
    for axiom in ["propext", "Quot.sound", "Classical.choice"] {
        let name = t.n(axiom);
        let r = t.env.add(Decl::Axiom {
            name,
            params: vec![],
            ty: sort,
        });
        assert_eq!(r, Err(KernelError::Axiom(axiom.into())));
    }
}
