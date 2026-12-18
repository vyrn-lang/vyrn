//! Tactics: from a statement and a script, a proof term for the logic kernel.
//!
//! Nothing here is trusted. A tactic that builds a wrong term makes the
//! kernel refuse the theorem (`vyrn_logic::Env::add`); it can never make a
//! false statement pass. A tactic asks the kernel's [`Session`] for types and
//! reductions, so it fails early with the goal it could not close.
//!
//! # Data model
//!
//! A proof is a tree of holes. Each hole is a [`Goal`]: hypotheses (locals of
//! the session) and a target type. A tactic fills one hole with a builder
//! over the proofs of the holes it opens, as in LCF; [`prove`] runs a script
//! over the list of open holes, first hole first, as Lean's tactic blocks do,
//! and assembles the term once every hole is filled. Locals are never reused
//! within a session, so a builder may abstract the locals its hole introduced.
//!
//! # Entry point
//!
//! [`prove`] answers the closed proof of a closed statement, or the first
//! goal no tactic closed.

pub mod farkas;
pub mod omega;

use vyrn_logic::{Env, Expr, ExprId, Kind, Level, LevelId, Name, NamePart, Session, Store};

/// Metavariables of first-order matching: locals that stand for terms and
/// universe parameters that stand for levels, each assigned at most once.
/// The tactics match a lemma's conclusion with it, and the elaborator a
/// generic call's parameter types.
#[derive(Clone, Default)]
pub struct Metas {
    vars: Vec<(ExprId, Option<ExprId>)>,
    levels: Vec<(Name, Option<LevelId>)>,
}

impl Metas {
    pub fn var(&mut self, x: ExprId) {
        self.vars.push((x, None));
    }

    pub fn level(&mut self, n: Name) {
        self.levels.push((n, None));
    }

    /// The value assigned to the variable `x`.
    pub fn get(&self, x: ExprId) -> Option<ExprId> {
        self.vars
            .iter()
            .find(|(m, _)| *m == x)
            .and_then(|(_, v)| *v)
    }

    /// Whether every variable and level has a value.
    pub fn solved(&self) -> bool {
        self.vars.iter().all(|v| v.1.is_some()) && self.levels.iter().all(|l| l.1.is_some())
    }

    /// Whether `pat` matches `t` up to the metavariables, which it assigns;
    /// where it does not, the assignment is as before.
    pub fn matches(&mut self, st: &Store, pat: ExprId, t: ExprId) -> bool {
        let saved = self.clone();
        let hit = self.go(st, pat, t);
        if !hit {
            *self = saved;
        }
        hit
    }

    fn go(&mut self, st: &Store, pat: ExprId, t: ExprId) -> bool {
        if let Some(i) = self.vars.iter().position(|(m, _)| *m == pat) {
            return match self.vars[i].1 {
                Some(v) => v == t,
                None => {
                    self.vars[i].1 = Some(t);
                    true
                }
            };
        }
        match (st.node(pat), st.node(t)) {
            _ if pat == t => true,
            (Expr::App(f, a), Expr::App(g, b))
            | (Expr::Pi(f, a), Expr::Pi(g, b))
            | (Expr::Lam(f, a), Expr::Lam(g, b)) => self.go(st, f, g) && self.go(st, a, b),
            (Expr::Sort(l), Expr::Sort(m)) => self.level_go(st, l, m),
            (Expr::Const(n, ls), Expr::Const(m, ms)) if n == m => {
                let (ls, ms) = (st.levels(ls), st.levels(ms));
                ls.len() == ms.len() && ls.iter().zip(ms).all(|(l, m)| self.level_go(st, *l, *m))
            }
            _ => false,
        }
    }

    fn level_go(&mut self, st: &Store, l: LevelId, m: LevelId) -> bool {
        let at = match st.level_node(l) {
            Level::Param(n) => self.levels.iter().position(|(k, _)| *k == n),
            _ => None,
        };
        match (
            at.map(|i| (i, self.levels[i].1)),
            st.level_node(l),
            st.level_node(m),
        ) {
            (Some((_, Some(v))), ..) => v == m,
            (Some((i, None)), ..) => {
                self.levels[i].1 = Some(m);
                true
            }
            (None, Level::Succ(a), Level::Succ(b)) => self.level_go(st, a, b),
            (None, Level::Max(a, b), Level::Max(c, d)) => {
                self.level_go(st, a, c) && self.level_go(st, b, d)
            }
            _ => l == m,
        }
    }

    /// `e` with each assigned metavariable replaced by its value.
    pub fn subst(&self, st: &mut Store, e: ExprId) -> ExprId {
        let e = st.replace(e, &mut |s, y, _| {
            if !s.has_fvar(y) {
                return Some(y);
            }
            self.vars
                .iter()
                .find(|(m, _)| *m == y)
                .and_then(|(_, v)| *v)
        });
        let (names, levels): (Vec<Name>, Vec<LevelId>) = (self.levels.iter())
            .filter_map(|(n, v)| Some((*n, (*v)?)))
            .unzip();
        st.inst_params(e, &names, &levels)
    }
}

/// One step of a script.
pub enum Tactic {
    /// Introduces a `forall` or an implication under each name.
    Intro(Vec<String>),
    /// Closes the goal with a term of its type.
    Exact(Term),
    /// Closes the goal with a term whose conclusion matches it, opening a goal
    /// for each argument the match leaves.
    Apply(Term),
    /// Splits on the local named by each constructor, with an induction
    /// hypothesis for each recursive field.
    Induction(String, Vec<Case>),
    /// Splits on the hypothesis a name gives by each constructor, or on a
    /// proposition by its decision: the arm `true` holds it, `false` its
    /// negation, and each `if` on it takes that branch.
    Cases(Term, Vec<Case>),
    /// Rewrites with each equation, left to right, once.
    Rw(Vec<Term>),
    /// Unfolds each definition where its recursion reduces and rewrites with
    /// each equation until neither applies, then closes an equation whose
    /// sides are definitionally equal.
    Simp(Vec<Term>),
    /// Closes an equation of a commutative semiring `T` by the reflection
    /// theorem `T.ring_eq`.
    Ring,
    /// Closes an equation whose sides are definitionally equal.
    Rfl,
    /// Closes an equation or an order (`T.le`, `T.lt`) of linear arithmetic
    /// over `T` that follows from the equations and orders among the
    /// hypotheses, by the theorem `T.omega_eq` or `T.omega_le` and a
    /// certificate the kernel checks.
    Omega,
    /// Closes a proposition the kernel evaluates to true by the decision
    /// each connective and each `T.decEq` gives.
    Decide,
}

/// A term a tactic names: a hypothesis or a constant by name, a term the
/// caller built in the session's store, or a closed function of the named
/// hypotheses, applied to them where the tactic runs.
#[derive(Clone)]
pub enum Term {
    Name(String),
    /// A constant by its kernel name.
    Const(Name),
    Expr(ExprId),
    Open(ExprId, Vec<String>),
}

/// One arm of `induction` or `cases`: the constructor's last name part, the
/// names of its fields and then of its induction hypotheses, and the script
/// that closes the arm.
pub struct Case {
    pub ctor: String,
    pub names: Vec<String>,
    pub tactics: Vec<Tactic>,
}

#[derive(Clone)]
pub struct Goal {
    /// Each hypothesis by name, in the order introduced; a local of the session.
    pub hyps: Vec<(String, ExprId)>,
    pub target: ExprId,
}

/// The first goal a script did not close, and why. The caller prints it:
/// each term is in the environment's store.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsolved {
    /// `None` where a tactic follows the last closed goal.
    pub goal: Option<Open>,
    pub reason: String,
}

/// An open goal: each hypothesis's name, its local and its type, in the
/// order introduced, then the target. A hypothesis's type and the target
/// read earlier hypotheses as their locals.
#[derive(Debug, PartialEq, Eq)]
pub struct Open {
    pub hyps: Vec<(String, ExprId, ExprId)>,
    pub target: ExprId,
}

/// What a traced proof saw. A tactic is named by its index in the script's
/// preorder: each `induction` or `cases` is followed by its arms' tactics,
/// arm by arm in the order written ([`size`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// The goals before tactic `at` and after it; `None` after a tactic that
    /// fails.
    Step {
        at: usize,
        before: Vec<Open>,
        after: Option<Vec<Open>>,
    },
    /// The goal that arm `arm` of the split at `at` opens.
    Arm { at: usize, arm: usize, goal: Open },
}

/// The number of tactics `t` holds, itself included.
pub fn size(t: &Tactic) -> usize {
    match t {
        Tactic::Induction(_, cases) | Tactic::Cases(_, cases) => {
            1 + cases
                .iter()
                .flat_map(|c| &c.tactics)
                .map(size)
                .sum::<usize>()
        }
        _ => 1,
    }
}

type Builder = Box<dyn FnOnce(&mut Session, &[ExprId]) -> ExprId>;

/// A linear sum over atoms: a coefficient per atom and a constant.
#[derive(Clone)]
struct Sum(omega::Row);

impl Sum {
    fn constant(c: i128) -> Sum {
        Sum(omega::Row { ts: Vec::new(), c })
    }

    fn atom(i: usize) -> Sum {
        let mut ts = vec![0; i + 1];
        ts[i] = 1;
        Sum(omega::Row { ts, c: 0 })
    }

    /// `None` where a coefficient leaves `i128`.
    fn plus(&self, o: &Sum) -> Option<Sum> {
        let n = self.0.ts.len().max(o.0.ts.len());
        let at = |r: &omega::Row, i: usize| r.ts.get(i).copied().unwrap_or(0);
        let ts = (0..n).map(|i| at(&self.0, i).checked_add(at(&o.0, i)));
        Some(Sum(omega::Row {
            ts: ts.collect::<Option<_>>()?,
            c: self.0.c.checked_add(o.0.c)?,
        }))
    }

    /// `None` where a coefficient leaves `i128`.
    fn times(&self, k: i128) -> Option<Sum> {
        let ts = self.0.ts.iter().map(|t| t.checked_mul(k));
        Some(Sum(omega::Row {
            ts: ts.collect::<Option<_>>()?,
            c: self.0.c.checked_mul(k)?,
        }))
    }

    /// `self - o` as a row; `None` where a coefficient leaves `i128`.
    fn minus(&self, o: &Sum) -> Option<omega::Row> {
        Some(self.plus(&o.times(-1)?)?.0)
    }
}
type Res<T> = Result<T, Unsolved>;

/// `@Eq.{u} ty a b` as `(u, ty, a, b)`.
pub fn eq_sides(s: &mut Session, e: ExprId) -> Option<(LevelId, ExprId, ExprId, ExprId)> {
    let eq = s.env().eq();
    let st = s.store();
    let (head, args) = st.spine(e);
    let (n, ls) = st.head_const(head)?;
    match (&args[..], st.levels(ls)) {
        (&[ty, a, b], &[u]) if n == eq => Some((u, ty, a, b)),
        _ => None,
    }
}

/// The function `e` applies, read without allocating.
fn bare_head(st: &vyrn_logic::Store, mut e: ExprId) -> ExprId {
    while let Expr::App(f, _) = st.node(e) {
        e = f;
    }
    e
}

/// The two sides of `e` where it is an equation, read without allocating.
fn eq_parts(st: &vyrn_logic::Store, eq: Name, e: ExprId) -> Option<(ExprId, ExprId)> {
    let Expr::App(l, b) = st.node(e) else {
        return None;
    };
    let Expr::App(l, a) = st.node(l) else {
        return None;
    };
    let Expr::App(h, _) = st.node(l) else {
        return None;
    };
    matches!(st.node(h), Expr::Const(n, _) if n == eq).then_some((a, b))
}

/// A value as its constructor writes it: a literal, or a constructor's
/// application. Read without allocating or reducing.
#[derive(Clone, Copy, PartialEq)]
enum Written {
    /// A `Nat` literal: `Succ` of the one below where true, else `Zero`.
    Lit(bool),
    Ctor(Name),
}

fn written_ctor(env: &vyrn_logic::Env, e: ExprId) -> Option<Written> {
    let st = &env.store;
    if let Expr::Nat(i) = st.node(e) {
        return Some(Written::Lit(st.nat_value(i).bits() != 0));
    }
    match st.node(bare_head(st, e)) {
        Expr::Const(n, _) => matches!(env.get(n).map(|c| &c.kind), Some(Kind::Ctor { .. }))
            .then_some(Written::Ctor(n)),
        _ => None,
    }
}

/// Whether two written values may be of one constructor: a literal and a
/// constructor's application are compared by a reduction later.
fn may_match(a: Written, b: Written) -> bool {
    match (a, b) {
        (Written::Ctor(c), Written::Ctor(d)) => c == d,
        (Written::Lit(x), Written::Lit(y)) => x == y,
        _ => true,
    }
}

/// Whether two written values may be of different constructors.
fn may_differ(a: Written, b: Written) -> bool {
    match (a, b) {
        (Written::Ctor(c), Written::Ctor(d)) => c != d,
        (Written::Lit(x), Written::Lit(y)) => x != y,
        _ => true,
    }
}

/// Whether `e` holds the constant `n` anywhere, read without allocating.
fn holds_const(st: &vyrn_logic::Store, e: ExprId, n: Name) -> bool {
    match st.node(e) {
        Expr::Const(m, _) => m == n,
        Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => {
            holds_const(st, a, n) || holds_const(st, b, n)
        }
        Expr::Let(a, b, c) => {
            holds_const(st, a, n) || holds_const(st, b, n) || holds_const(st, c, n)
        }
        Expr::Proj(_, _, a) => holds_const(st, a, n),
        _ => false,
    }
}

/// The `N` arguments of `e` where it is the constant `head` applied to
/// exactly `N`, read without allocating.
fn applied<const N: usize>(st: &vyrn_logic::Store, e: ExprId, head: Name) -> Option<[ExprId; N]> {
    let mut args = [e; N];
    let mut f = e;
    for i in (0..N).rev() {
        let Expr::App(g, a) = st.node(f) else {
            return None;
        };
        args[i] = a;
        f = g;
    }
    matches!(st.node(f), Expr::Const(n, _) if n == head).then_some(args)
}

/// The constant `name` where the environment has it.
fn known(s: &mut Session, name: &str) -> Option<ExprId> {
    let n = s.store().name(name);
    s.env().get(n).is_some().then(|| s.store().cnst(n, &[]))
}

/// The `Decidable p` instance of the proposition `p`: each connective's from
/// its operands', an equation over `T` by `T.decEq`, and any other `r xs` by
/// the export's `r.dec xs`. `decide` evaluates it, `cases` splits on it, and
/// the elaborator's `if` reads it.
pub fn decision(s: &mut Session, p: ExprId) -> Option<ExprId> {
    if let Some((_, ty, a, b)) = eq_sides(s, p) {
        let dec = dec_eq(s, ty)?;
        return Some(s.store().apps(dec, &[a, b]));
    }
    let st = s.store();
    let (head, args) = st.spine(p);
    let name = match st.node(p) {
        Expr::Pi(d, b) if st.bvars(b) == 0 => return connective(s, "std.logic.decImp", &[d, b]),
        _ => st.show_name(st.head_const(head)?.0),
    };
    let dec = match name.as_str() {
        "Not" => "std.logic.decNot",
        "And" => "std.logic.decAnd",
        "Or" => "std.logic.decOr",
        _ => {
            let dec = known(s, &format!("{name}.dec"))?;
            return Some(s.store().apps(dec, &args));
        }
    };
    connective(s, dec, &args)
}

/// The decision of `ty`'s equality: `T.decEq` for a type `T`, and for a
/// type parameter the local its `Eq` bound gives ([`dec_eq_type`]).
pub fn dec_eq(s: &mut Session, ty: ExprId) -> Option<ExprId> {
    match s.store().head_const(ty) {
        Some((tn, _)) => {
            let tn = s.store().show_name(tn);
            known(s, &format!("{tn}.decEq"))
        }
        None => {
            let want = dec_eq_type(s, ty)?;
            s.local_of_type(want)
        }
    }
}

/// `(a b : ty) -> Decidable (a == b)`: the decision of `ty`'s equality,
/// which a type parameter's `Eq` bound gives a logic function or theorem.
pub fn dec_eq_type(s: &mut Session, ty: ExprId) -> Option<ExprId> {
    let sort = s.infer(ty).ok()?;
    let sort = s.whnf(sort).ok()?;
    let Expr::Sort(l) = s.store().node(sort) else {
        return None;
    };
    let st = s.store();
    let eq = st.name("Eq");
    let eq = st.cnst(eq, &[l]);
    let (a, b) = (st.bvar(1), st.bvar(0));
    let eq = st.apps(eq, &[ty, a, b]);
    let decidable = st.name("Decidable");
    let decidable = st.cnst(decidable, &[]);
    let body = st.app(decidable, eq);
    let inner = st.pi(ty, body);
    Some(st.pi(ty, inner))
}

/// `dec` applied to each operand and then to each operand's decision.
fn connective(s: &mut Session, dec: &str, ops: &[ExprId]) -> Option<ExprId> {
    let decs = (ops.iter())
        .map(|q| decision(s, *q))
        .collect::<Option<Vec<_>>>()?;
    let dec = known(s, dec)?;
    let dec = s.store().apps(dec, ops);
    Some(s.store().apps(dec, &decs))
}

/// The relation of a fact `omega` reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rel {
    Eq,
    Le,
    Lt,
}

struct Prover<'a> {
    s: Session<'a>,
    /// The builder of each hole and the holes it reads; `None` while open.
    fills: Vec<Option<(Vec<usize>, Builder)>>,
    /// The universe parameters made for the lemmas named so far.
    fresh: u64,
    /// What the proof saw, where the caller traces it.
    trace: Option<&'a mut Vec<Seen>>,
    /// The names `ite` and `Not`, interned once.
    ite_not: Option<(Name, Name)>,
    /// The stack `decided` walks a target with, kept between calls.
    walk: Vec<ExprId>,
}

/// The closed proof of the closed statement `ty` by `script`. Where `trace`
/// is given, each tactic run and each arm opened is appended to it, the
/// failing tactic included.
///
/// # Errors
///
/// The first goal the script leaves open or a tactic fails on. A term the
/// kernel would refuse is no error here: the caller adds the theorem.
pub fn prove(
    env: &mut Env,
    ty: ExprId,
    script: &[Tactic],
    trace: Option<&mut Vec<Seen>>,
) -> Res<ExprId> {
    let mut p = Prover {
        s: env.session(),
        fills: Vec::new(),
        fresh: 0,
        trace,
        ite_not: None,
        walk: Vec::new(),
    };
    let root = p.hole();
    let goal = Goal {
        hyps: Vec::new(),
        target: ty,
    };
    p.run(vec![(root, goal)], script, 0)?;
    Ok(p.build(root))
}

impl Prover<'_> {
    fn hole(&mut self) -> usize {
        self.fills.push(None);
        self.fills.len() - 1
    }

    fn build(&mut self, h: usize) -> ExprId {
        let (subs, f) = self.fills[h]
            .take()
            .expect("run returns Ok only once every hole is filled");
        let ps: Vec<ExprId> = subs.into_iter().map(|s| self.build(s)).collect();
        f(&mut self.s, &ps)
    }

    /// Runs `script`, whose first tactic is the `at`th of the whole script's
    /// preorder, on `goals`.
    fn run(&mut self, mut goals: Vec<(usize, Goal)>, script: &[Tactic], mut at: usize) -> Res<()> {
        for (i, t) in script.iter().enumerate() {
            if goals.is_empty() {
                return Err(Unsolved {
                    goal: None,
                    reason: "a tactic follows the last closed goal".into(),
                });
            }
            let traced = self.seen(&goals).map(|before| {
                let trace = self
                    .trace
                    .as_mut()
                    .expect("seen answers only a traced proof");
                trace.push(Seen::Step {
                    at,
                    before,
                    after: None,
                });
                trace.len() - 1
            });
            let (h, g) = goals.remove(0);
            // A script's last `simp` may close what it leaves by assuming
            // the premise ([`Prover::contextual`]).
            let opened = match t {
                Tactic::Simp(items) if i + 1 == script.len() => {
                    let open = self.simp(h, &g, items)?;
                    self.contextual(open, items)?
                }
                _ => self.step(h, &g, t, at)?,
            };
            goals.splice(0..0, opened);
            if let (Some(i), Some(now)) = (traced, self.seen(&goals)) {
                if let Some(Seen::Step { after, .. }) = self.trace.as_mut().map(|t| &mut t[i]) {
                    *after = Some(now);
                }
            }
            at += size(t);
        }
        match goals.first() {
            Some((_, g)) => Err(self.fail(g, "no tactic closes the goal")),
            None => Ok(()),
        }
    }

    /// Each of `goals` as [`Open`], where the proof is traced.
    fn seen(&mut self, goals: &[(usize, Goal)]) -> Option<Vec<Open>> {
        self.trace.as_ref()?;
        Some(goals.iter().map(|(_, g)| self.open(g)).collect())
    }

    fn open(&mut self, g: &Goal) -> Open {
        let hyps = (g.hyps.iter())
            .map(|(n, x)| (n.clone(), *x, self.s.local_type(*x)))
            .collect();
        Open {
            hyps,
            target: g.target,
        }
    }

    fn fail(&mut self, g: &Goal, reason: &str) -> Unsolved {
        Unsolved {
            goal: Some(self.open(g)),
            reason: reason.into(),
        }
    }

    fn kernel<T>(&mut self, g: &Goal, r: vyrn_logic::Res<T>) -> Res<T> {
        r.map_err(|e| self.fail(g, &e.to_string()))
    }

    /// Fills hole `h` by tactic `t`, the `at`th of the preorder, and answers
    /// the holes it opens.
    fn step(&mut self, h: usize, g: &Goal, t: &Tactic, at: usize) -> Res<Vec<(usize, Goal)>> {
        match t {
            Tactic::Intro(names) => self.intro(h, g, names),
            Tactic::Exact(term) => {
                let (e, _) = self.term(g, term)?;
                let ty = self.s.infer(e);
                let ty = self.kernel(g, ty)?;
                let eq = self.s.is_def_eq(ty, g.target);
                match self.kernel(g, eq)? {
                    true => self.close(h, e),
                    false => Err(self.fail(g, "`exact` gives a term of another type")),
                }
            }
            Tactic::Apply(term) => self.apply(h, g, term),
            Tactic::Induction(x, cases) => self.split(h, g, x, cases, true, at),
            Tactic::Cases(Term::Name(x), cases) if g.hyps.iter().any(|(n, _)| n == x) => {
                self.split(h, g, x, cases, false, at)
            }
            Tactic::Cases(t, cases) => {
                let (p, _) = self.term(g, t)?;
                self.split_prop(h, g, p, cases, at)
            }
            Tactic::Rw(eqs) => {
                let mut heads = Vec::new();
                let mut target = g.target;
                for t in eqs {
                    let e = self.term(g, t)?;
                    match self.rewrite(g, target, &e)? {
                        Some((next, head)) => {
                            heads.push(head);
                            target = next;
                        }
                        None => return Err(self.fail(g, "`rw` finds no instance of the equation")),
                    }
                }
                self.chain(h, g, heads, target, false)
            }
            Tactic::Simp(items) => self.simp(h, g, items),
            Tactic::Ring => self.ring(h, g),
            Tactic::Omega => self.omega(h, g),
            Tactic::Decide => self.decide(h, g),
            Tactic::Rfl => match self.refl(g, g.target)? {
                Some(p) => self.close(h, p),
                None => Err(self.fail(g, "the two sides differ")),
            },
        }
    }

    /// The goals a script's last `simp` left, `open`, unless the one it left
    /// is `p ==> q` that `simp` closes once it assumes `p`: then none. A conjunction `p`
    /// gives each of its equations, so `x == u && y == v ==> mk(x, y) ==
    /// mk(u, v)` closes.
    fn contextual(&mut self, open: Vec<(usize, Goal)>, items: &[Term]) -> Res<Vec<(usize, Goal)>> {
        let [(h, g)] = &open[..] else {
            return Ok(open);
        };
        let arrow = match self.s.store().node(g.target) {
            Expr::Pi(_, body) => self.s.store().bvars(body) == 0,
            _ => false,
        };
        if !arrow {
            return Ok(open);
        }
        let (h, g, len) = (*h, g.clone(), self.fills.len());
        let assumed = "@simp".to_string();
        let mut closes = || -> Res<bool> {
            let [(h2, g2)] = &self.intro(h, &g, std::slice::from_ref(&assumed))?[..] else {
                return Ok(false);
            };
            let (h2, g2) = (*h2, g2.clone());
            let mut with: Vec<Term> = items.to_vec();
            with.push(Term::Name(assumed.clone()));
            Ok(self.simp(h2, &g2, &with)?.is_empty())
        };
        if closes().unwrap_or(false) {
            return Ok(Vec::new());
        }
        self.fills.truncate(len);
        self.fills[h] = None;
        Ok(open)
    }

    fn close(&mut self, h: usize, e: ExprId) -> Res<Vec<(usize, Goal)>> {
        self.fills[h] = Some((Vec::new(), Box::new(move |_, _| e)));
        Ok(Vec::new())
    }

    /// Fills `h` with `heads` applied in turn to the proof of `target`, a
    /// goal it opens unless `target` closes by syntactic reflexivity, or by
    /// definitional reflexivity where `defeq`.
    fn chain(
        &mut self,
        h: usize,
        g: &Goal,
        heads: Vec<ExprId>,
        target: ExprId,
        defeq: bool,
    ) -> Res<Vec<(usize, Goal)>> {
        let wrap = move |s: &mut Session, p: ExprId| {
            heads
                .iter()
                .rev()
                .fold(p, |p, head| s.store().app(*head, p))
        };
        let closed = match self.eq_sides(target) {
            Some((_, _, a, b)) if a == b || defeq => match self.refl(g, target)? {
                Some(p) => Some(p),
                None => self.absurd(g, target)?,
            },
            Some(_) => self.absurd(g, target)?,
            None => match self.both(g, target)? {
                Some(p) => Some(p),
                None => self.absurd(g, target)?,
            },
        };
        if let Some(p) = closed {
            let p = wrap(&mut self.s, p);
            return self.close(h, p);
        }
        let sub = self.hole();
        self.fills[h] = Some((vec![sub], Box::new(move |s, ps| wrap(s, ps[0]))));
        let next = Goal {
            hyps: g.hyps.clone(),
            target,
        };
        Ok(vec![(sub, next)])
    }

    /// The term `t` names, and the universe parameters made for a
    /// constant's own, which a match of its type assigns.
    fn term(&mut self, g: &Goal, t: &Term) -> Res<(ExprId, Vec<Name>)> {
        let name = match t {
            Term::Expr(e) => return Ok((*e, Vec::new())),
            Term::Open(f, names) => {
                let mut xs = Vec::new();
                for n in names {
                    match g.hyps.iter().rev().find(|(m, _)| m == n) {
                        Some((_, x)) => xs.push(*x),
                        None => return Err(self.fail(g, &format!("`{n}` names no hypothesis"))),
                    }
                }
                let e = self.s.store().apps(*f, &xs);
                return Ok((self.beta(e), Vec::new()));
            }
            Term::Name(n) => n,
            Term::Const(n) => return self.constant(g, *n),
        };
        if let Some((_, x)) = g.hyps.iter().rev().find(|(n, _)| n == name) {
            return Ok((*x, Vec::new()));
        }
        let n = self.s.store().name(name);
        if self.s.env().get(n).is_none() {
            if let Some(c) = self.ctor_named(g, name)? {
                return self.constant(g, c);
            }
        }
        self.constant(g, n)
    }

    /// The constructor `name` of the inductive the goal is of: `apply intro`
    /// proves `p && q` from `p` and `q`, and `apply inl` proves `p || q`
    /// from `p`, as `cases` names their arms.
    fn ctor_named(&mut self, g: &Goal, name: &str) -> Res<Option<Name>> {
        let t = self.s.whnf(g.target);
        let t = self.kernel(g, t)?;
        let Some((ind, _)) = self.s.store().head_const(t) else {
            return Ok(None);
        };
        let ctors: Vec<Name> = match self.s.env().get(ind).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => ctors.to_vec(),
            _ => return Ok(None),
        };
        let c = self.s.store().name_str(ind, name);
        Ok(ctors.contains(&c).then_some(c))
    }

    /// The constant `n` at fresh universe levels, which a match solves.
    fn constant(&mut self, g: &Goal, n: Name) -> Res<(ExprId, Vec<Name>)> {
        let params = match self.s.env().get(n) {
            Some(c) => c.params.len(),
            None => {
                let name = self.s.store().show_name(n);
                return Err(self.fail(g, &format!("`{name}` names no hypothesis or constant")));
            }
        };
        let st = self.s.store();
        let root = st.name("_u");
        let fresh: Vec<Name> = (0..params as u64)
            .map(|i| st.name_num(root, self.fresh + i))
            .collect();
        self.fresh += params as u64;
        let levels: Vec<LevelId> = fresh.iter().map(|n| st.param(*n)).collect();
        Ok((st.cnst(n, &levels), fresh))
    }

    fn intro(&mut self, h: usize, g: &Goal, names: &[String]) -> Res<Vec<(usize, Goal)>> {
        let mut next = g.clone();
        let mut xs = Vec::new();
        for name in names {
            let t = self.s.whnf(next.target);
            let t = self.kernel(g, t)?;
            let Expr::Pi(d, b) = self.s.store().node(t) else {
                return Err(self.fail(
                    &next,
                    "`intro` needs a goal that is a forall or an implication",
                ));
            };
            let x = self.s.local(d);
            next.target = self.s.store().instantiate(b, &[x]);
            next.hyps.push((name.clone(), x));
            xs.push(x);
        }
        let sub = self.hole();
        self.fills[h] = Some((vec![sub], Box::new(move |s, ps| s.bind(false, &xs, ps[0]))));
        Ok(vec![(sub, next)])
    }

    /// `ty`'s binders as fresh locals, outermost first, and what remains. A
    /// binder's type is beta-reduced at its head, as a motive's application.
    fn open_pis(&mut self, mut ty: ExprId, limit: usize) -> (Vec<ExprId>, ExprId) {
        let mut xs = Vec::new();
        while let (Expr::Pi(d, b), true) = (self.s.store().node(ty), xs.len() < limit) {
            let d = self.beta(d);
            let x = self.s.local(d);
            ty = self.s.store().instantiate(b, &[x]);
            xs.push(x);
        }
        (xs, ty)
    }

    fn apply(&mut self, h: usize, g: &Goal, t: &Term) -> Res<Vec<(usize, Goal)>> {
        let (e, levels) = self.term(g, t)?;
        let ty = self.s.infer(e);
        let mut ty = self.kernel(g, ty)?;
        // `h: a != b` applies as the implication `a == b ==> False` it is.
        let not = self.s.store().name("Not");
        if self.s.store().head_const(ty).is_some_and(|(n, _)| n == not) {
            let t = self.s.whnf(ty);
            ty = self.kernel(g, t)?;
        }
        let (all, _) = self.open_pis(ty, usize::MAX);
        for k in (0..=all.len()).rev() {
            let (mv, concl) = self.open_pis(ty, k);
            let mut m = self.metas(&mv, &levels);
            if !m.matches(self.s.store(), concl, g.target) {
                continue;
            }
            let concl = m.subst(self.s.store(), concl);
            let ok = self.s.is_def_eq(concl, g.target);
            if !self.kernel(g, ok)? {
                continue;
            }
            // An argument the conclusion fixes fixes the arguments and
            // universes its type names: `r: fn(V, V) -> Bool` fixes `V` by
            // the type of `r`'s value, and `V` its universe. Only where the
            // conclusion left an argument unknown.
            if mv.iter().any(|x| m.get(*x).is_none()) {
                for _ in 0..2 {
                    for &y in &mv {
                        let Some(v) = m.get(y) else {
                            continue;
                        };
                        let want = self.s.local_type(y);
                        let want = m.subst(self.s.store(), want);
                        let got = self.s.infer(v);
                        let got = self.kernel(g, got)?;
                        let mut tried = m.clone();
                        if tried.matches(self.s.store(), want, got) {
                            m = tried;
                        }
                    }
                }
            }
            // A premise that names an argument the conclusion leaves unknown
            // fixes it by the hypothesis it matches: `apply extendedSnoc`
            // with `h: extended(d, t, xs, v)`.
            for &x in &mv {
                if m.get(x).is_some() {
                    continue;
                }
                let want = self.s.local_type(x);
                let want = m.subst(self.s.store(), want);
                if !mv
                    .iter()
                    .any(|y| m.get(*y).is_none() && *y != x && self.mentions(want, *y))
                {
                    continue;
                }
                for &(_, hx) in &g.hyps {
                    let t = self.s.infer(hx);
                    let t = self.kernel(g, t)?;
                    let mut tried = m.clone();
                    if tried.matches(self.s.store(), want, t) {
                        m = tried;
                        break;
                    }
                }
            }
            // An instance the conclusion leaves unknown, such as `K`'s
            // decision of `==`, is the hypothesis of its type.
            for &x in &mv {
                if m.get(x).is_some() {
                    continue;
                }
                let at = self.s.local_type(x);
                let at = m.subst(self.s.store(), at);
                if mv.iter().any(|y| self.mentions(at, *y)) {
                    continue;
                }
                let sort = self.sort_of(g, at)?;
                if self.s.store().level_is_zero(sort) {
                    continue;
                }
                for &(_, hx) in &g.hyps {
                    let t = self.s.infer(hx);
                    if self.kernel(g, t)? == at {
                        let mut tried = m.clone();
                        if tried.matches(self.s.store(), x, hx) {
                            m = tried;
                        }
                        break;
                    }
                }
            }
            let e = m.subst(self.s.store(), e);
            let mut opened = Vec::new();
            let mut args = Vec::new();
            for &x in &mv {
                match m.get(x) {
                    Some(v) => args.push(Ok(v)),
                    None => {
                        let at = self.s.local_type(x);
                        let at = m.subst(self.s.store(), at);
                        if mv.iter().any(|m| self.mentions(at, *m)) {
                            return Err(
                                self.fail(g, "`apply` leaves an argument a later one depends on")
                            );
                        }
                        let sub = self.hole();
                        let next = Goal {
                            hyps: g.hyps.clone(),
                            target: at,
                        };
                        args.push(Err(opened.len()));
                        opened.push((sub, next));
                    }
                }
            }
            let subs = opened.iter().map(|(s, _)| *s).collect();
            self.fills[h] = Some((
                subs,
                Box::new(move |s, ps| {
                    let args: Vec<ExprId> = (args.iter())
                        .map(|a| match a {
                            Ok(v) => *v,
                            Err(i) => ps[*i],
                        })
                        .collect();
                    s.store().apps(e, &args)
                }),
            ));
            return Ok(opened);
        }
        Err(self.fail(g, "`apply` finds no conclusion that matches the goal"))
    }

    fn mentions(&mut self, e: ExprId, x: ExprId) -> bool {
        let mut found = false;
        self.s.store().replace(e, &mut |s, y, _| {
            if found || y == x || !s.has_fvar(y) {
                found |= y == x;
                return Some(y);
            }
            None
        });
        found
    }

    fn metas(&mut self, vars: &[ExprId], levels: &[Name]) -> Metas {
        let mut m = Metas::default();
        vars.iter().for_each(|x| m.var(*x));
        levels.iter().for_each(|n| m.level(*n));
        m
    }

    fn eq_sides(&mut self, e: ExprId) -> Option<(LevelId, ExprId, ExprId, ExprId)> {
        eq_sides(&mut self.s, e)
    }

    /// `Eq.refl` proving `target` where its sides are definitionally equal.
    fn refl(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
        let Some((u, ty, a, b)) = self.eq_sides(target) else {
            return Ok(None);
        };
        let same = self.s.is_def_eq(a, b);
        if !self.kernel(g, same)? {
            return Ok(None);
        }
        let st = self.s.store();
        let r = st.name("Eq.refl");
        let r = st.cnst(r, &[u]);
        Ok(Some(st.apps(r, &[ty, a])))
    }

    /// A proof of `p && q` where reflexivity closes each side, or each
    /// side's own conjunction: a value equals itself, field by field.
    fn both(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
        let and = self.s.store().name("And");
        let Some([p, q]) = applied::<2>(self.s.store(), target, and) else {
            return Ok(None);
        };
        let side = |me: &mut Self, t: ExprId| match me.refl(g, t)? {
            Some(x) => Ok(Some(x)),
            None => me.both(g, t),
        };
        let (Some(hp), Some(hq)) = (side(self, p)?, side(self, q)?) else {
            return Ok(None);
        };
        let intro = self.cnst("And.intro", &[]);
        Ok(Some(self.s.store().apps(intro, &[p, q, hp, hq])))
    }

    /// A proof of `a == b ==> p` where `a` and `b` are values of different
    /// constructors: no value is both, so the premise refutes itself. The
    /// proof carries `True` along the premise through the function that is
    /// `True` at `a`'s constructor and `p` at every other.
    fn absurd(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
        // `a != b` is `Not (a == b)`, the implication to `False`.
        let not = self.s.store().name("Not");
        let target = match self.s.store().head_const(target) {
            Some((h, _)) if h == not => {
                let t = self.s.whnf(target);
                self.kernel(g, t)?
            }
            _ => target,
        };
        if let Expr::Pi(dom, body) = self.s.store().node(target) {
            let h = self.s.local(dom);
            let p = self.s.store().instantiate(body, &[h]);
            if !self.mentions(p, h) {
                if let Some(proof) = self.refuted(g, dom, h, p)? {
                    return Ok(Some(self.s.bind(false, &[h], proof)));
                }
                if let Some(proof) = self.denied(g, dom, h, p)? {
                    return Ok(Some(self.s.bind(false, &[h], proof)));
                }
            }
        }
        // A hypothesis `n: Not q` beside one of `q` proves any goal.
        let not = self.s.store().name("Not");
        for &(_, n) in &g.hyps {
            let t = self.s.infer(n);
            let t = self.kernel(g, t)?;
            let st = self.s.store();
            if !st.head_const(t).is_some_and(|(h, _)| h == not) {
                continue;
            }
            let q = st.spine(t).1[0];
            if let Some(r) = self.refl(g, q)? {
                let st = self.s.store();
                let falsity = st.app(n, r);
                let zero = st.zero();
                let rec = self.cnst("False.rec", &[zero]);
                let f = self.cnst("False", &[]);
                let x = self.s.local(f);
                let motive = self.s.bind(false, &[x], target);
                return Ok(Some(self.s.store().apps(rec, &[motive, falsity])));
            }
            for &(_, a) in &g.hyps {
                let ta = self.s.infer(a);
                if self.kernel(g, ta)? != q {
                    continue;
                }
                let st = self.s.store();
                let falsity = st.app(n, a);
                let zero = st.zero();
                let rec = self.cnst("False.rec", &[zero]);
                let f = self.cnst("False", &[]);
                let x = self.s.local(f);
                let motive = self.s.bind(false, &[x], target);
                return Ok(Some(self.s.store().apps(rec, &[motive, falsity])));
            }
        }
        // A hypothesis of two constructors' equality refutes itself, so it
        // proves any goal.
        for &(_, x) in &g.hyps {
            let t = self.s.infer(x);
            let t = self.kernel(g, t)?;
            let env = self.s.env();
            // One side as written is a constructor's; the other may reduce
            // to one, which `refuted` reads.
            let differ = eq_parts(&env.store, env.eq(), t).is_some_and(|(a, b)| {
                match (written_ctor(env, a), written_ctor(env, b)) {
                    (Some(c), Some(d)) => may_differ(c, d),
                    (c, d) => c.is_some() || d.is_some(),
                }
            });
            if !differ {
                continue;
            }
            if let Some(proof) = self.refuted(g, t, x, target)? {
                return Ok(Some(proof));
            }
        }
        Ok(None)
    }

    /// A proof of `p` from `h`, a proof of `dom`, where `dom` equates values
    /// of different constructors.
    /// A proof of `p` from `h : Not q` where reflexivity proves `q`: the
    /// premise denies what holds, so `False.rec` gives any goal.
    fn denied(&mut self, g: &Goal, dom: ExprId, h: ExprId, p: ExprId) -> Res<Option<ExprId>> {
        let st = self.s.store();
        let not = st.name("Not");
        let q = match st.head_const(dom) {
            Some((n, _)) if n == not => match st.spine(dom).1.as_slice() {
                [q] => *q,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(r) = self.refl(g, q)? else {
            return Ok(None);
        };
        let st = self.s.store();
        let falsity = st.app(h, r);
        let zero = st.zero();
        let rec = self.cnst("False.rec", &[zero]);
        let f = self.cnst("False", &[]);
        let x = self.s.local(f);
        let motive = self.s.bind(false, &[x], p);
        Ok(Some(self.s.store().apps(rec, &[motive, falsity])))
    }

    fn refuted(&mut self, g: &Goal, dom: ExprId, h: ExprId, p: ExprId) -> Res<Option<ExprId>> {
        let Some((u, ty, a, b)) = self.eq_sides(dom) else {
            return Ok(None);
        };
        let (Some(ca), Some(cb)) = (self.ctor_of(g, a)?, self.ctor_of(g, b)?) else {
            return Ok(None);
        };
        if ca == cb {
            return Ok(None);
        }
        let ty = self.s.whnf(ty);
        let ty = self.kernel(g, ty)?;
        let st = self.s.store();
        let (ihead, iargs) = st.spine(ty);
        let Some((ind, ils)) = st.head_const(ihead) else {
            return Ok(None);
        };
        let mut levels = st.levels(ils).to_vec();
        let rec_name = st.name_str(ind, "rec");
        let (np, nm) = match self
            .s
            .env()
            .get(rec_name)
            .map(|c| (c.params.len(), &c.kind))
        {
            Some((n, Kind::Rec(r)))
                if r.num_motives == 1 && r.num_indices == 0 && n > levels.len() =>
            {
                (r.num_params as usize, r.num_minors as usize)
            }
            _ => return Ok(None),
        };
        let ctors: Vec<Name> = match self.s.env().get(ind).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => ctors.to_vec(),
            _ => return Ok(None),
        };
        let st = self.s.store();
        let (zero, one) = (st.zero(), st.succ(st.zero()));
        let prop = st.sort(zero);
        levels.insert(0, one);
        let rec = st.cnst(rec_name, &levels);
        let truth = self.cnst("True", &[]);
        let x = self.s.local(ty);
        let motive = self.s.bind(false, &[x], prop);
        let rty = self.s.infer(rec);
        let mut rty = self.kernel(g, rty)?;
        let mut args: Vec<ExprId> = iargs[..np].to_vec();
        args.push(motive);
        for &arg in &args {
            let Expr::Pi(_, b) = self.s.store().node(rty) else {
                return Ok(None);
            };
            rty = self.s.store().instantiate(b, &[arg]);
        }
        for &k in ctors.iter().take(nm) {
            let Expr::Pi(minor, b) = self.s.store().node(rty) else {
                return Ok(None);
            };
            let dummy = self.s.local(minor);
            rty = self.s.store().instantiate(b, &[dummy]);
            let (xs, _) = self.open_pis(minor, usize::MAX);
            let value = if k == ca { truth } else { p };
            args.push(self.s.bind(false, &xs, value));
        }
        args.push(x);
        let at = self.s.store().apps(rec, &args);
        let d = self.s.bind(false, &[x], at);
        let st = self.s.store();
        let (da, db) = (st.app(d, a), st.app(d, b));
        let symm = st.name("Eq.symm");
        let symm = st.cnst(symm, &[u]);
        let back = st.apps(symm, &[ty, a, b, h]);
        let congr = st.name("congrArg");
        let congr = st.cnst(congr, &[u, one]);
        let congr = st.apps(congr, &[ty, prop, b, a, d, back]);
        let intro = st.name("True.intro");
        let intro = st.cnst(intro, &[]);
        let mpr = st.name("Eq.mpr");
        let mpr = st.cnst(mpr, &[zero]);
        let proof = st.apps(mpr, &[db, da, congr, intro]);
        Ok(Some(proof))
    }

    /// `C(as) == C(bs) ==> p` as `a1 == b1 ==> .. ==> p`, with the function
    /// from a proof of that to one of the target: a constructor is
    /// injective. Each `ai == bi` is `congrArg` of the function that reads
    /// field `i` of a `C` and is `ai` at every other constructor, which
    /// reduces to `ai` at `C(as)` and `bi` at `C(bs)`.
    fn inject(&mut self, g: &Goal, target: ExprId) -> Res<Option<(ExprId, ExprId)>> {
        let Expr::Pi(dom, body) = self.s.store().node(target) else {
            return Ok(None);
        };
        let env = self.s.env();
        let same = eq_parts(&env.store, env.eq(), dom).is_some_and(|(a, b)| {
            matches!((written_ctor(env, a), written_ctor(env, b)), (Some(c), Some(d)) if may_match(c, d))
        });
        if !same {
            return Ok(None);
        }
        let h = self.s.local(dom);
        let p = self.s.store().instantiate(body, &[h]);
        if self.mentions(p, h) {
            return Ok(None);
        }
        let Some(eqs) = self.field_eqs(g, dom, h)? else {
            return Ok(None);
        };
        let es: Vec<ExprId> = eqs.iter().map(|(t, _)| self.s.local(*t)).collect();
        let next = self.s.bind(true, &es, p);
        let q = self.s.local(next);
        let st = self.s.store();
        let proofs: Vec<ExprId> = eqs.iter().map(|(_, p)| *p).collect();
        let applied = st.apps(q, &proofs);
        let of_h = self.s.bind(false, &[h], applied);
        let head = self.s.bind(false, &[q], of_h);
        Ok(Some((next, head)))
    }

    /// The equations of the fields of `C(as) == C(bs)`, `h` its proof: each
    /// `ai == bi` with its proof, `congrArg` of the function that reads
    /// field `i` of a `C` and is `ai` at every other constructor. `None`
    /// where `dom` equates no two values of one constructor with fields.
    fn field_eqs(
        &mut self,
        g: &Goal,
        dom: ExprId,
        h: ExprId,
    ) -> Res<Option<Vec<(ExprId, ExprId)>>> {
        let Some((u, ty, a, b)) = self.eq_sides(dom) else {
            return Ok(None);
        };
        let (Some((ca, fa)), Some((cb, fb))) = (self.fields_of(a), self.fields_of(b)) else {
            return Ok(None);
        };
        if ca != cb || fa.is_empty() || fa.len() != fb.len() {
            return Ok(None);
        }
        let ty = self.s.whnf(ty);
        let ty = self.kernel(g, ty)?;
        let st = self.s.store();
        let (ihead, iargs) = st.spine(ty);
        let Some((ind, ils)) = st.head_const(ihead) else {
            return Ok(None);
        };
        let ils = st.levels(ils).to_vec();
        let rec_name = st.name_str(ind, "rec");
        let np = match self.s.env().get(rec_name).map(|c| &c.kind) {
            Some(Kind::Rec(r)) if r.num_motives == 1 && r.num_indices == 0 => r.num_params as usize,
            _ => return Ok(None),
        };
        let ctors: Vec<Name> = match self.s.env().get(ind).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => ctors.to_vec(),
            _ => return Ok(None),
        };
        let mut eqs = Vec::new();
        for (i, (&ai, &bi)) in fa.iter().zip(&fb).enumerate() {
            let fty = self.s.infer(ai);
            let fty = self.kernel(g, fty)?;
            let v = self.sort_of(g, fty)?;
            let st = self.s.store();
            let mut levels = ils.clone();
            levels.insert(0, v);
            let rec = st.cnst(rec_name, &levels);
            let x = self.s.local(ty);
            let motive = self.s.bind(false, &[x], fty);
            let rty = self.s.infer(rec);
            let mut rty = self.kernel(g, rty)?;
            let mut args: Vec<ExprId> = iargs[..np].to_vec();
            args.push(motive);
            for &arg in &args {
                let Expr::Pi(_, b) = self.s.store().node(rty) else {
                    return Ok(None);
                };
                rty = self.s.store().instantiate(b, &[arg]);
            }
            for &k in &ctors {
                let Expr::Pi(minor, b) = self.s.store().node(rty) else {
                    return Ok(None);
                };
                let dummy = self.s.local(minor);
                rty = self.s.store().instantiate(b, &[dummy]);
                let (xs, _) = self.open_pis(minor, usize::MAX);
                let value = match k == ca {
                    true => *xs
                        .get(i)
                        .ok_or_else(|| self.fail(g, "a field past its constructor's"))?,
                    false => ai,
                };
                args.push(self.s.bind(false, &xs, value));
            }
            args.push(x);
            let at = self.s.store().apps(rec, &args);
            let read = self.s.bind(false, &[x], at);
            let st = self.s.store();
            let congr = st.name("congrArg");
            let congr = st.cnst(congr, &[u, v]);
            let proof = st.apps(congr, &[ty, fty, a, b, read, h]);
            let eq = self.s.env().eq();
            let st = self.s.store();
            let eq = st.cnst(eq, &[v]);
            let stated = st.apps(eq, &[fty, ai, bi]);
            // The proof's own type reads the field through `read`; `Eq.mpr`
            // by reflexivity states it as `ai == bi`, which it reduces to.
            let (zero, one) = (st.zero(), st.succ(st.zero()));
            let prop = st.sort(zero);
            let read_ty = self.s.infer(proof);
            let read_ty = self.kernel(g, read_ty)?;
            let st = self.s.store();
            let refl = st.name("Eq.refl");
            let refl = st.cnst(refl, &[one]);
            let refl = st.apps(refl, &[prop, stated]);
            let mpr = st.name("Eq.mpr");
            let mpr = st.cnst(mpr, &[zero]);
            let proof = st.apps(mpr, &[stated, read_ty, refl, proof]);
            eqs.push((stated, proof));
        }
        Ok(Some(eqs))
    }

    /// `C(as) == C(bs)` where the two differ in one field `i` alone, as
    /// `ai == bi`, with the function from a proof of that to one of the
    /// target: `congrArg` of `C` with that field open.
    fn congruence(&mut self, g: &Goal, target: ExprId) -> Res<Option<(ExprId, ExprId)>> {
        let env = self.s.env();
        let same = eq_parts(&env.store, env.eq(), target).is_some_and(|(a, b)| {
            let st = &env.store;
            a != b
                && bare_head(st, a) == bare_head(st, b)
                && matches!(written_ctor(env, a), Some(Written::Ctor(_)))
        });
        if !same {
            return Ok(None);
        }
        let Some((u, ty, a, b)) = self.eq_sides(target) else {
            return Ok(None);
        };
        let st = self.s.store();
        let (ha, xa) = st.spine(a);
        let (hb, xb) = st.spine(b);
        let ctor = match (st.head_const(ha), st.head_const(hb)) {
            (Some((n, _)), Some((m, _))) if n == m && ha == hb => n,
            _ => return Ok(None),
        };
        let np = match self.s.env().get(ctor).map(|c| &c.kind) {
            Some(Kind::Ctor { num_params, .. }) => *num_params as usize,
            _ => return Ok(None),
        };
        if xa.len() != xb.len() || xa[..np.min(xa.len())] != xb[..np.min(xb.len())] {
            return Ok(None);
        }
        let differ: Vec<usize> = (np..xa.len()).filter(|&i| xa[i] != xb[i]).collect();
        let &[i] = &differ[..] else {
            return Ok(None);
        };
        let fty = self.s.infer(xa[i]);
        let fty = self.kernel(g, fty)?;
        let v = self.sort_of(g, fty)?;
        let y = self.s.local(fty);
        let mut args = xa.clone();
        args[i] = y;
        let at = self.s.store().apps(ha, &args);
        let open = self.s.bind(false, &[y], at);
        let eq = self.s.env().eq();
        let st = self.s.store();
        let eq = st.cnst(eq, &[v]);
        let next = st.apps(eq, &[fty, xa[i], xb[i]]);
        let q = self.s.local(next);
        let st = self.s.store();
        let congr = st.name("congrArg");
        let congr = st.cnst(congr, &[v, u]);
        let proof = st.apps(congr, &[fty, ty, xa[i], xb[i], open, q]);
        let head = self.s.bind(false, &[q], proof);
        Ok(Some((next, head)))
    }

    /// The constructor `e` is a value of and its fields, read after
    /// reducing it; a literal is `Zero` or the successor of the one below.
    fn fields_of(&mut self, e: ExprId) -> Option<(Name, Vec<ExprId>)> {
        // A constructor as written keeps its fields as written: `Succ(Zero)`
        // gives `Zero`, never the literal its reduction spells. Nothing is
        // reduced: `simp` unfolds what reduces first.
        let st = self.s.store();
        if let Expr::Nat(i) = st.node(e) {
            let n = st.nat_value(i).clone();
            let [_, z, s] = vyrn_logic::NAT;
            if n.bits() == 0 {
                return Some((st.name(z), Vec::new()));
            }
            let below = st.nat_lit(n - 1u32);
            return Some((st.name(s), vec![below]));
        }
        let (head, args) = st.spine(e);
        let (n, _) = st.head_const(head)?;
        match self.s.env().get(n).map(|c| &c.kind) {
            Some(Kind::Ctor { num_params, .. }) => {
                let np = *num_params as usize;
                args.get(np..).map(|fs| (n, fs.to_vec()))
            }
            _ => None,
        }
    }

    /// The constructor `e` is a value of, read after reducing it.
    fn ctor_of(&mut self, g: &Goal, e: ExprId) -> Res<Option<Name>> {
        let e = self.s.whnf(e);
        let e = self.kernel(g, e)?;
        let st = self.s.store();
        // A literal is `Zero` or the successor of one.
        if let Expr::Nat(i) = st.node(e) {
            let zero = st.nat_value(i).bits() == 0;
            let [_, z, s] = vyrn_logic::NAT;
            return Ok(Some(st.name(if zero { z } else { s })));
        }
        let (head, _) = st.spine(e);
        let Some((n, _)) = st.head_const(head) else {
            return Ok(None);
        };
        Ok(matches!(
            self.s.env().get(n).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        )
        .then_some(n))
    }

    /// The universe of the type `ty`.
    fn sort_of(&mut self, g: &Goal, ty: ExprId) -> Res<LevelId> {
        let s = self.s.infer(ty);
        let s = self.kernel(g, s)?;
        let s = self.s.whnf(s);
        let s = self.kernel(g, s)?;
        match self.s.store().node(s) {
            Expr::Sort(l) => Ok(l),
            _ => Err(self.fail(g, "a type that lives in no universe")),
        }
    }

    /// Rewrites the first instance of the equation `e`'s left side in
    /// `target`, and every copy of that instance: the next target, and the
    /// head that proves `target` from a proof of it. `None` where no
    /// instance occurs.
    fn rewrite(
        &mut self,
        g: &Goal,
        target: ExprId,
        &(e, ref levels): &(ExprId, Vec<Name>),
    ) -> Res<Option<(ExprId, ExprId)>> {
        let ty = self.s.infer(e);
        let ty = self.kernel(g, ty)?;
        let (mv, concl) = self.open_pis(ty, usize::MAX);
        let Some((_, _, l, _)) = self.eq_sides(concl) else {
            return Err(self.fail(g, "`rw` needs an equation"));
        };
        let mut m = self.metas(&mv, levels);
        // An equation whose left side is one of its arguments (`a == b`
        // from `a.eq(b) == true ==> a == b`) matches anything: its
        // premises fix the arguments first, each by a hypothesis it states.
        if mv.contains(&l) {
            for &x in &mv {
                let want = self.s.infer(x);
                let want = self.kernel(g, want)?;
                let mut dependent = false;
                self.s.store().replace(want, &mut |_, y, _| {
                    dependent |= mv.contains(&y);
                    None
                });
                if !dependent {
                    continue;
                }
                for &(_, h) in &g.hyps {
                    let t = self.s.infer(h);
                    let t = self.kernel(g, t)?;
                    let mut tried = m.clone();
                    if tried.matches(self.s.store(), want, t) && tried.matches(self.s.store(), x, h)
                    {
                        m = tried;
                        break;
                    }
                }
            }
        }
        let Some(found) = self.find(target, l, &mut m) else {
            return Ok(None);
        };
        // A premise the match leaves unknown is a hypothesis that states
        // it: `rw(ih)` with `ih: j != k ==> a == b` and `h: j != k`.
        // A premise that still names an unknown argument fixes it by the
        // hypothesis it matches: `rw(ih)` with `ih: forall ys, t.eq(ys) ==
        // true ==> t == ys` and `r: t.eq(u) == true`.
        for open in [true, false] {
            for &x in &mv {
                if m.get(x).is_some() {
                    continue;
                }
                let want = self.s.infer(x);
                let want = self.kernel(g, want)?;
                let want = m.subst(self.s.store(), want);
                let mut unknown = false;
                self.s.store().replace(want, &mut |_, y, _| {
                    unknown |= mv.contains(&y);
                    None
                });
                if unknown != open {
                    continue;
                }
                for &(_, h) in &g.hyps {
                    let t = self.s.infer(h);
                    let t = self.kernel(g, t)?;
                    let mut tried = m.clone();
                    if tried.matches(self.s.store(), want, t) && tried.matches(self.s.store(), x, h)
                    {
                        m = tried;
                        break;
                    }
                }
            }
        }
        if !m.solved() {
            return Err(self.fail(g, "`rw` leaves an argument of the equation unknown"));
        }
        let concl = m.subst(self.s.store(), concl);
        let (_, ty, _, r) = self.eq_sides(concl).expect("an instance of an equation");
        let args: Vec<ExprId> = mv.iter().filter_map(|x| m.get(*x)).collect();
        let e = m.subst(self.s.store(), e);
        let proof = self.s.store().apps(e, &args);
        self.replace_by(g, target, found, r, ty, proof).map(Some)
    }

    /// `target` with each copy of `found`, of type `ty`, replaced by `r`:
    /// the next target, and the head that proves `target` from a proof of
    /// it, by `proof : found = r`.
    fn replace_by(
        &mut self,
        g: &Goal,
        target: ExprId,
        found: ExprId,
        r: ExprId,
        ty: ExprId,
        proof: ExprId,
    ) -> Res<(ExprId, ExprId)> {
        let u = self.sort_of(g, ty)?;
        let x = self.s.local(ty);
        let body = self
            .s
            .store()
            .replace(target, &mut |_, y, _| (y == found).then_some(x));
        let motive = self.s.bind(false, &[x], body);
        let st = self.s.store();
        let Expr::Lam(_, b) = st.node(motive) else {
            unreachable!("bind makes a lambda")
        };
        let next = st.instantiate(b, &[r]);
        let (zero, one) = (st.zero(), st.succ(st.zero()));
        let prop = st.sort(zero);
        let congr = st.name("congrArg");
        let congr = st.cnst(congr, &[u, one]);
        let congr = st.apps(congr, &[ty, prop, found, r, motive, proof]);
        let mpr = st.name("Eq.mpr");
        let mpr = st.cnst(mpr, &[zero]);
        let head = st.apps(mpr, &[target, next, congr]);
        Ok((next, head))
    }

    /// The first subterm of `t`, outermost and leftmost first, that `pat`
    /// matches, with no loose bound variable.
    fn find(&mut self, t: ExprId, pat: ExprId, m: &mut Metas) -> Option<ExprId> {
        if self.s.store().bvars(t) == 0 && m.matches(self.s.store(), pat, t) {
            return Some(t);
        }
        let kids = match self.s.store().node(t) {
            Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => vec![a, b],
            Expr::Let(a, b, c) => vec![a, b, c],
            Expr::Proj(_, _, a) => vec![a],
            _ => Vec::new(),
        };
        kids.into_iter().find_map(|k| self.find(k, pat, m))
    }

    fn simp(&mut self, h: usize, g: &Goal, items: &[Term]) -> Res<Vec<(usize, Goal)>> {
        let mut defs = Vec::new();
        let mut eqs = Vec::new();
        let mut facts = Vec::new();
        for t in items {
            let te = self.term(g, t)?;
            let e = te.0;
            let st = self.s.store();
            let def = match st.node(e) {
                Expr::Const(n, _) => (st.head_const(e))
                    .filter(|_| {
                        matches!(self.s.env().get(n).map(|c| &c.kind), Some(Kind::Def { .. }))
                    })
                    .map(|_| n),
                _ => None,
            };
            match def {
                Some(n) => defs.push(n),
                None => {
                    // A fact that is no equation decides an `if`: `simp(a)`
                    // with `a: x != k`.
                    // Read without opening the binders: only the head of the
                    // conclusion decides.
                    let ty = self.s.infer(te.0);
                    let ty = self.kernel(g, ty)?;
                    // A conjunction gives each of its sides, `h: a == b &&
                    // c == d` the two equations.
                    let mut parts = vec![(te, ty)];
                    let and = self.s.store().name("And");
                    while let Some((te, ty)) = parts.pop() {
                        let sides = applied::<2>(self.s.store(), ty, and);
                        if let (Some([p, q]), true) = (sides, te.1.is_empty()) {
                            let st = self.s.store();
                            let l = st.mk(Expr::Proj(and, 0, te.0));
                            let r = st.mk(Expr::Proj(and, 1, te.0));
                            parts.extend([((r, Vec::new()), q), ((l, Vec::new()), p)]);
                            continue;
                        }
                        // An equation of two values of one constructor gives
                        // its fields' equations: `h: Succ(a) == Succ(b)`
                        // gives `a == b`.
                        if te.1.is_empty() {
                            if let Some(fields) = self.field_eqs(g, ty, te.0)? {
                                let fields = fields.into_iter().rev();
                                parts.extend(fields.map(|(t, p)| ((p, Vec::new()), t)));
                                continue;
                            }
                        }
                        let mut concl = ty;
                        while let Expr::Pi(_, b) = self.s.store().node(concl) {
                            concl = b;
                        }
                        let eq = self.s.env().eq();
                        let st = self.s.store();
                        let (h, _) = st.spine(concl);
                        let is_eq = matches!(st.head_const(h), Some((n, _)) if n == eq);
                        match is_eq || !te.1.is_empty() || concl != ty {
                            true => eqs.push(te),
                            false => facts.push((te.0, ty)),
                        }
                    }
                }
            }
        }
        // A definition's `Bool` result may decide a proposition, and
        // `decide p == true` is `p`.
        let decide = self.s.store().name("Decidable.decide");
        let env = self.s.env();
        let decides = |f: &Name| match env.get(*f).map(|c| &c.kind) {
            Some(Kind::Def { value, .. }) => holds_const(&env.store, *value, decide),
            _ => false,
        };
        if defs.iter().any(decides) {
            let n = self.s.store().name("decide_eq_true_eq");
            eqs.push(self.constant(g, n)?);
        }
        let mut heads = Vec::new();
        let mut target = g.target;
        let start = target;
        for _ in 0..64 {
            let before = target;
            for &f in &defs {
                target = self.unfold(g, target, f)?;
            }
            target = self.project(target);
            while let Some((next, head)) = self.decided(g, target, &facts)? {
                heads.push(head);
                target = next;
            }
            while let Some((next, head)) = self.inject(g, target)? {
                heads.push(head);
                target = next;
            }
            while let Some((next, head)) = self.congruence(g, target)? {
                heads.push(head);
                target = next;
            }
            for e in &eqs {
                if let Some((next, head)) = self.rewrite(g, target, e)? {
                    heads.push(head);
                    target = next;
                }
            }
            if target == before {
                break;
            }
        }
        if target == start
            && self.refl(g, target)?.is_none()
            && self.both(g, target)?.is_none()
            && self.absurd(g, target)?.is_none()
        {
            return Err(self.fail(g, "`simp` makes no progress"));
        }
        self.chain(h, g, heads, target, true)
    }

    /// The first `if` in `t` whose condition `simp` decides, replaced by
    /// its branch: a condition `a == a`, or one a fact of `simp`'s or a
    /// hypothesis states, is true (`if_pos`), and one whose negation one
    /// states is false (`if_neg`). The next target and the head that proves `t` from it.
    fn decided(
        &mut self,
        g: &Goal,
        t: ExprId,
        facts: &[(ExprId, ExprId)],
    ) -> Res<Option<(ExprId, ExprId)>> {
        let mut todo = std::mem::take(&mut self.walk);
        todo.clear();
        todo.push(t);
        let found = self.decide_first(g, t, facts, &mut todo);
        self.walk = todo;
        found
    }

    /// [`Prover::decided`] over the stack `todo`, which holds `t`.
    fn decide_first(
        &mut self,
        g: &Goal,
        t: ExprId,
        facts: &[(ExprId, ExprId)],
        todo: &mut Vec<ExprId>,
    ) -> Res<Option<(ExprId, ExprId)>> {
        // The hypotheses' types, read once the first `if` is found.
        let mut hyps: Vec<(ExprId, ExprId)> = Vec::new();
        let mut read = false;
        let (ite, not) = *self.ite_not.get_or_insert_with(|| {
            let st = self.s.store();
            (st.name("ite"), st.name("Not"))
        });
        while let Some(e) = todo.pop() {
            let st = self.s.store();
            if st.bvars(e) > 0 {
                continue;
            }
            if let Some([alpha, c, d, yes, no]) = applied::<5>(st, e, ite) {
                if !read {
                    read = true;
                    hyps.extend_from_slice(facts);
                    for (_, x) in &g.hyps {
                        let ty = self.s.infer(*x);
                        hyps.push((*x, self.kernel(g, ty)?));
                    }
                }
                let sides = self.eq_sides(c);
                let eq = self.s.env().eq();
                let refl = match sides {
                    Some((_, ty, a, b)) if a == b => {
                        let u = self.sort_of(g, ty)?;
                        let st = self.s.store();
                        let r = st.name("Eq.refl");
                        let r = st.cnst(r, &[u]);
                        Some(st.apps(r, &[ty, a]))
                    }
                    _ => None,
                };
                let st = self.s.store();
                let negated = |st: &mut vyrn_logic::Store, p: ExprId, c: ExprId| {
                    let (h, xs) = st.spine(p);
                    matches!(st.head_const(h), Some((n, _)) if n == not)
                        && xs.len() == 1
                        && xs[0] == c
                };
                // An equation's hypothesis may state it either way round:
                // `Eq.symm` and `Ne.symm` turn it.
                // `b == a` for the condition `a == b`, read without
                // building it.
                let flipped = |st: &vyrn_logic::Store, p: ExprId| {
                    let Some((u, ty, a, b)) = sides else {
                        return false;
                    };
                    let (h, xs) = st.spine(p);
                    matches!(st.head_const(h), Some((n, ls)) if n == eq && st.levels(ls) == [u])
                        && xs[..] == [ty, b, a]
                };
                let turned = |st: &mut vyrn_logic::Store, by: &str, h: ExprId| {
                    let (u, ty, a, b) = sides?;
                    let r = st.name(by);
                    let r = st.cnst(r, &[u]);
                    Some(st.apps(r, &[ty, b, a, h]))
                };
                let by = refl
                    .map(|r| ("if_pos", r, yes))
                    .or_else(|| {
                        hyps.iter()
                            .find(|(_, ty)| *ty == c)
                            .map(|(x, _)| ("if_pos", *x, yes))
                    })
                    .or_else(|| {
                        (hyps.iter())
                            .find(|(_, ty)| negated(st, *ty, c))
                            .map(|(x, _)| ("if_neg", *x, no))
                    })
                    .or_else(|| {
                        if let Some((x, _)) = hyps.iter().find(|(_, ty)| flipped(st, *ty)) {
                            return Some(("if_pos", turned(st, "Eq.symm", *x)?, yes));
                        }
                        let (x, _) = (hyps.iter()).find(|(_, ty)| {
                            let (h, xs) = st.spine(*ty);
                            matches!(st.head_const(h), Some((n, _)) if n == not)
                                && xs.len() == 1
                                && flipped(st, xs[0])
                        })?;
                        Some(("if_neg", turned(st, "Ne.symm", *x)?, no))
                    });
                if let Some((rule, why, branch)) = by {
                    let u = self.sort_of(g, alpha)?;
                    let st = self.s.store();
                    let r = st.name(rule);
                    let r = st.cnst(r, &[u]);
                    let proof = st.apps(r, &[c, d, why, alpha, yes, no]);
                    return self.replace_by(g, t, e, branch, alpha, proof).map(Some);
                }
            }
            let st = self.s.store();
            match st.node(e) {
                Expr::App(a, b) => todo.extend([b, a]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        Ok(None)
    }

    /// `t` with each field read of a constructor's value replaced by the
    /// field: `(Pair.mk a b).0` is `a`, by the kernel's projection rule.
    fn project(&mut self, t: ExprId) -> ExprId {
        let env = self.s.env();
        let fields: Vec<(ExprId, ExprId)> = {
            let st = &env.store;
            let mut found = Vec::new();
            let mut todo = vec![t];
            while let Some(e) = todo.pop() {
                match st.node(e) {
                    Expr::Proj(_, i, x) => {
                        let (head, args) = st.spine(x);
                        let ctor = (st.head_const(head)).and_then(|(n, _)| match env.get(n) {
                            Some(c) => match c.kind {
                                Kind::Ctor { num_params, .. } => Some(num_params as usize),
                                _ => None,
                            },
                            None => None,
                        });
                        match ctor.and_then(|p| args.get(p + i as usize)) {
                            Some(&field) if st.bvars(e) == 0 => found.push((e, field)),
                            _ => todo.push(x),
                        }
                    }
                    Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => todo.extend([a, b]),
                    Expr::Let(a, b, c) => todo.extend([a, b, c]),
                    _ => {}
                }
            }
            found
        };
        if fields.is_empty() {
            return t;
        }
        (self.s.store()).replace(t, &mut |_, y, _| {
            fields.iter().find(|(p, _)| *p == y).map(|(_, f)| *f)
        })
    }

    /// `t` with each application of the definition `f` replaced by its
    /// unfolding, where the unfolding's recursion reduces. A recursive call
    /// in the unfolding is folded back to `f`.
    fn unfold(&mut self, g: &Goal, t: ExprId, f: Name) -> Res<ExprId> {
        let mut calls = Vec::new();
        self.calls(t, f, &mut calls);
        let mut map: Vec<(ExprId, ExprId)> = Vec::new();
        // Innermost first: a call around one that unfolds waits a round, so
        // its own unfolding folds back to `f` with its argument in view.
        for c in calls.into_iter().rev() {
            let mut around = false;
            self.s.store().replace(c, &mut |_, y, _| {
                around |= map.iter().any(|(inner, _)| *inner == y);
                around.then_some(y)
            });
            if around {
                continue;
            }
            if let Some(r) = self.unfold_call(g, c, f)? {
                map.push((c, r));
            }
        }
        Ok(self.s.store().replace(t, &mut |_, y, _| {
            map.iter().find(|(c, _)| *c == y).map(|(_, r)| *r)
        }))
    }

    /// Each application of `f` in `t`, an outer one before those in its
    /// arguments; never a partial application inside a fuller one.
    fn calls(&mut self, t: ExprId, f: Name, out: &mut Vec<ExprId>) {
        let st = self.s.store();
        let (head, args) = st.spine(t);
        let kids = match st.node(t) {
            Expr::App(..) if matches!(st.head_const(head), Some((n, _)) if n == f) => {
                if st.bvars(t) == 0 {
                    out.push(t);
                }
                args
            }
            Expr::App(..) => std::iter::once(head).chain(args).collect(),
            Expr::Lam(a, b) | Expr::Pi(a, b) => vec![a, b],
            Expr::Let(a, b, c) => vec![a, b, c],
            Expr::Proj(_, _, a) => vec![a],
            _ => Vec::new(),
        };
        for k in kids {
            self.calls(k, f, out);
        }
    }

    fn unfold_call(&mut self, g: &Goal, c: ExprId, f: Name) -> Res<Option<ExprId>> {
        let (head, args) = self.s.store().spine(c);
        let Expr::Const(_, ls) = self.s.store().node(head) else {
            return Ok(None);
        };
        let Some(Kind::Def { value, .. }) = self.s.env().get(f).map(|k| &k.kind) else {
            return Ok(None);
        };
        let (value, params) = (*value, self.s.env().get(f).map(|k| k.params.clone()));
        let levels = self.s.store().levels(ls).to_vec();
        let value = (self.s.store()).inst_params(value, &params.unwrap_or_default(), &levels);
        let unfolded = self.s.store().apps(value, &args);
        let r = self.s.whnf_core(unfolded);
        let r = self.kernel(g, r)?;
        let r = self.fold(value, head, &args, r);
        // The unfolding is stuck where a recursor heads it, the call itself
        // included once folded back.
        let st = self.s.store();
        let stuck = (st.head_const(r)).is_some_and(|(n, _)| {
            matches!(self.s.env().get(n).map(|k| &k.kind), Some(Kind::Rec(_)))
        });
        Ok((!stuck && r != unfolded && r != c).then_some(r))
    }

    /// `r`, an unfolding of `head` applied to `args` whose definition is
    /// `value`, with each recursive call left in it folded back to `head`.
    fn fold(&mut self, value: ExprId, head: ExprId, args: &[ExprId], r: ExprId) -> ExprId {
        let st = self.s.store();
        let mut lams = 0;
        let mut body = value;
        while let (Expr::Lam(_, b), true) = (st.node(body), lams < args.len()) {
            body = b;
            lams += 1;
        }
        // The recursor's major premise and the generalized parameters after
        // it are bound variables; each recursive call left in `r` is the
        // recursor up to its minors applied to them.
        let (rec, rargs) = st.spine(body);
        let rec_head = st.head_const(rec).map(|h| h.0);
        let major = rec_head.and_then(|n| match self.s.env().get(n).map(|k| &k.kind) {
            Some(Kind::Rec(i)) => {
                Some((i.num_params + i.num_motives + i.num_minors + i.num_indices) as usize)
            }
            _ => None,
        });
        let st = self.s.store();
        let Some((fixed, rest)) = major.and_then(|m| rargs.split_at_checked(m)) else {
            return r;
        };
        let js: Option<Vec<usize>> = (rest.iter())
            .map(|&x| match st.node(x) {
                Expr::BVar(k) => Some(lams - 1 - k as usize),
                _ => None,
            })
            .collect();
        let (Some(js), false) = (js, rest.is_empty()) else {
            return r;
        };
        let rhead = st.apps(rec, fixed);
        let rhead = st.instantiate(rhead, &args[..lams]);
        let pre = st.spine(rhead);
        st.replace(r, &mut |s, y, _| {
            let (h, ys) = s.spine(y);
            let (true, Some(zs)) = (h == pre.0 && ys.starts_with(&pre.1), ys.get(pre.1.len()..))
            else {
                return None;
            };
            (zs.len() == js.len()).then(|| {
                let mut call = args.to_vec();
                for (&j, &z) in js.iter().zip(zs) {
                    call[j] = z;
                }
                s.apps(head, &call)
            })
        })
    }

    fn ring(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((_, ty, a, b)) = self.eq_sides(g.target) else {
            return Err(self.fail(g, "`ring` needs an equation"));
        };
        let st = self.s.store();
        let Some((tn, _)) = st.head_const(ty) else {
            return Err(self.fail(g, "`ring` needs an equation over a named type"));
        };
        let tn = st.show_name(tn);
        let ops = [".ring_eq", ".add", ".mul", ".ofNat"].map(|o| self.known(&format!("{tn}{o}")));
        let [Some(eq), Some(add), Some(mul), Some(of_nat)] = ops else {
            let why = format!("`ring` needs `{tn}.ring_eq`, `.add`, `.mul` and `.ofNat`");
            return Err(self.fail(g, &why));
        };
        let mut atoms = Vec::new();
        let ra = self.reflect(g, a, [add, mul, of_nat], &mut atoms)?;
        let rb = self.reflect(g, b, [add, mul, of_nat], &mut atoms)?;
        let ctx = self.context(ty, &atoms, of_nat);
        let refl = self.is_true();
        let proof = self.s.store().apps(eq, &[ctx, ra, rb, refl]);
        let found = self.s.infer(proof);
        let Ok(found) = found else {
            return Err(self.fail(g, "the two sides have different normal forms"));
        };
        let same = self.s.is_def_eq(found, g.target);
        match self.kernel(g, same)? {
            true => self.close(h, proof),
            false => Err(self.fail(g, "`ring` reads the goal other than the kernel does")),
        }
    }

    /// `atoms` as a `Lean.RArray` over `ty`, the variable `i` reading
    /// `atoms[i]`; one `ofNat 0` where there is none.
    fn context(&mut self, ty: ExprId, atoms: &[ExprId], of_nat: ExprId) -> ExprId {
        let zero = self.lit(0);
        let st = self.s.store();
        let last = match atoms.last() {
            Some(&x) => x,
            None => st.app(of_nat, zero),
        };
        let z = st.zero();
        let leaf = st.name("Lean.RArray.leaf");
        let leaf = st.cnst(leaf, &[z]);
        let branch = st.name("Lean.RArray.branch");
        let branch = st.cnst(branch, &[z]);
        let mut ctx = st.apps(leaf, &[ty, last]);
        for (i, x) in atoms.iter().enumerate().rev().skip(1) {
            let p = st.nat_lit((i as u64 + 1).into());
            let l = st.apps(leaf, &[ty, *x]);
            ctx = st.apps(branch, &[ty, p, l, ctx]);
        }
        ctx
    }

    /// `Eq.refl true`, the proof a reflection theorem's check takes.
    fn is_true(&mut self) -> ExprId {
        let st = self.s.store();
        let one = st.succ(st.zero());
        let tt = self.cnst("Bool.true", &[]);
        let bool_ty = self.cnst("Bool", &[]);
        let refl = self.cnst("Eq.refl", &[one]);
        self.s.store().apps(refl, &[bool_ty, tt])
    }

    fn cnst(&mut self, name: &str, levels: &[LevelId]) -> ExprId {
        let st = self.s.store();
        let n = st.name(name);
        st.cnst(n, levels)
    }

    fn known(&mut self, name: &str) -> Option<ExprId> {
        known(&mut self.s, name)
    }

    fn lit(&mut self, n: u64) -> ExprId {
        self.s.store().nat_lit(n.into())
    }

    fn som(&mut self, ctor: &str, args: &[ExprId]) -> ExprId {
        let st = self.s.store();
        let c = st.name(&format!("Nat.Internal.SOM.Expr.{ctor}"));
        let c = st.cnst(c, &[]);
        st.apps(c, args)
    }

    /// `e` as a `Nat.Internal.SOM.Expr` over `atoms`. A constructor
    /// application that is definitionally `x + 1` or `0` reads as that.
    fn reflect(
        &mut self,
        g: &Goal,
        e: ExprId,
        [add, mul, of_nat]: [ExprId; 3],
        atoms: &mut Vec<ExprId>,
    ) -> Res<ExprId> {
        let (head, args) = self.s.store().spine(e);
        let ops = [add, mul, of_nat];
        match (&args[..], ops.iter().position(|o| *o == head)) {
            (&[x, y], Some(i @ (0 | 1))) => {
                let x = self.reflect(g, x, ops, atoms)?;
                let y = self.reflect(g, y, ops, atoms)?;
                return Ok(self.som(["add", "mul"][i], &[x, y]));
            }
            (&[n], Some(2)) if matches!(self.s.store().node(n), Expr::Nat(_)) => {
                return Ok(self.som("num", &[n]));
            }
            _ => {}
        }
        match self.peano(e, add, of_nat) {
            Some(None) => {
                let zero = self.lit(0);
                return Ok(self.som("num", &[zero]));
            }
            Some(Some(x)) => {
                let x = self.reflect(g, x, ops, atoms)?;
                let one = self.lit(1);
                let o = self.som("num", &[one]);
                return Ok(self.som("add", &[x, o]));
            }
            None => {}
        }
        let i = match atoms.iter().position(|a| *a == e) {
            Some(i) => i,
            None => {
                atoms.push(e);
                atoms.len() - 1
            }
        };
        let i = self.lit(i as u64);
        Ok(self.som("var", &[i]))
    }

    /// `e` read as a numeral: `Some(None)` for a constructor application
    /// that is definitionally `ofNat 0`, `Some(Some(x))` for one that is
    /// definitionally `x + 1`.
    fn peano(&mut self, e: ExprId, add: ExprId, of_nat: ExprId) -> Option<Option<ExprId>> {
        let (head, args) = self.s.store().spine(e);
        let (n, _) = self.s.store().head_const(head)?;
        if !matches!(
            self.s.env().get(n).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        ) {
            return None;
        }
        let (zero, one) = (self.lit(0), self.lit(1));
        let z = self.s.store().app(of_nat, zero);
        if args.is_empty() && self.s.is_def_eq(e, z).unwrap_or(false) {
            return Some(None);
        }
        let &[x] = &args[..] else {
            return None;
        };
        let o = self.s.store().app(of_nat, one);
        let succ = self.s.store().apps(add, &[x, o]);
        self.s
            .is_def_eq(e, succ)
            .unwrap_or(false)
            .then_some(Some(x))
    }

    /// `p` as `a rel b` over the type `ty`: an equation, or an application
    /// of the export's `ty.le` or `ty.lt`.
    fn relation(&mut self, p: ExprId) -> Option<(Rel, ExprId, ExprId, ExprId)> {
        if let Some((_, ty, a, b)) = self.eq_sides(p) {
            return Some((Rel::Eq, ty, a, b));
        }
        let st = self.s.store();
        let (head, args) = st.spine(p);
        let (n, _) = st.head_const(head)?;
        let &[a, b] = &args[..] else {
            return None;
        };
        let (prefix, rel) = match st.name_part(n) {
            NamePart::Str(prefix, s) if &**s == "le" => (*prefix, Rel::Le),
            NamePart::Str(prefix, s) if &**s == "lt" => (*prefix, Rel::Lt),
            _ => return None,
        };
        let ty = self.s.infer(a).ok()?;
        let ty = self.s.whnf(ty).ok()?;
        (self.s.store().head_const(ty)?.0 == prefix).then_some((rel, ty, a, b))
    }

    /// A refuted order `!(a <= b)` or `!(a < b)` with its proof `x`, as the
    /// other order and its proof by the export's `T.lt_of_not_le` or
    /// `T.le_of_not_lt`.
    fn refuted_order(&mut self, t: ExprId, x: ExprId) -> Option<(ExprId, ExprId)> {
        let st = self.s.store();
        let (head, args) = st.spine(t);
        let (n, _) = st.head_const(head)?;
        let (&[q], "Not") = (&args[..], st.show_name(n).as_str()) else {
            return None;
        };
        let (rel, ty, a, b) = self.relation(q)?;
        let tn = self.s.store().head_const(ty)?.0;
        let tn = self.s.store().show_name(tn);
        let lemma = match rel {
            Rel::Le => "lt_of_not_le",
            Rel::Lt => "le_of_not_lt",
            Rel::Eq => return None,
        };
        let lemma = self.known(&format!("{tn}.{lemma}"))?;
        let proof = self.s.store().apps(lemma, &[a, b, x]);
        let t = self.s.infer(proof).ok()?;
        Some((t, proof))
    }

    fn omega(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((rel, ty, a, b)) = self.relation(g.target) else {
            return Err(self.fail(g, "`omega` needs an equation or an order"));
        };
        let Some((tn, _)) = self.s.store().head_const(ty) else {
            return Err(self.fail(g, "`omega` needs an equation over a named type"));
        };
        let tn = self.s.store().show_name(tn);
        let ops = [".omega_eq", ".omega_le", ".add", ".mul", ".ofNat"]
            .map(|o| self.known(&format!("{tn}{o}")));
        let [Some(omega_eq), Some(omega_le), Some(add), Some(mul), Some(of_nat)] = ops else {
            let why =
                format!("`omega` needs `{tn}.omega_eq`, `.omega_le`, `.add`, `.mul` and `.ofNat`");
            return Err(self.fail(g, &why));
        };
        let ops = [add, mul, of_nat];
        let overflow = |s: &mut Self| s.fail(g, "`omega` meets a coefficient past 2^127");
        // Each hypothesis that relates two values of `ty`, by its proof, its
        // sides read linearly, and whether it is an equation. `a < b` reads
        // as `a + 1 <= b`.
        let mut atoms = Vec::new();
        let mut facts = Vec::new();
        for &(_, x) in &g.hyps {
            let t = self.s.local_type(x);
            let (t, x) = self.refuted_order(t, x).unwrap_or((t, x));
            let Some((r, _, l, rr)) = self.relation(t).filter(|f| f.1 == ty) else {
                continue;
            };
            let (l, rr) = self.sides(g, r, l, rr, ops, &mut atoms)?;
            facts.push(((x, t), r == Rel::Eq, l, rr));
        }
        let (ga, gb) = self.sides(g, rel, a, b, ops, &mut atoms)?;
        // The rows a certificate may use, with their terms: each atom is
        // never negative, each equation holds both ways, each order `x <= y`
        // gives `y - x`, and each of those differences tightened.
        let mut rows = Vec::new();
        let mut terms = Vec::new();
        for i in 0..atoms.len() {
            let mut ts = vec![0; i + 1];
            ts[i] = 1;
            rows.push(omega::Row { ts, c: 0 });
            let n = self.lit(i as u64);
            let var = self.cnst("Vyrn.Lin.var", &[]);
            terms.push(self.s.store().app(var, n));
        }
        let mut diffs = Vec::new();
        for (_, eq, l, r) in &facts {
            if *eq {
                diffs.push((l, r));
            }
            diffs.push((r, l));
        }
        let tight = self.cnst("Vyrn.Lin.tight", &[]);
        for (x, y) in diffs {
            let row = x.1.minus(&y.1).ok_or_else(|| overflow(self))?;
            let diff = self.cnst("Vyrn.diff", &[]);
            let term = self.s.store().apps(diff, &[x.0, y.0]);
            if let Some(t) = omega::tighten(&row) {
                rows.push(t);
                terms.push(self.s.store().app(tight, term));
            }
            rows.push(row);
            terms.push(term);
        }
        // An equation needs both `b - a >= 0` and `a - b >= 0`; an order the first.
        let goals = match rel {
            Rel::Eq => vec![(&gb, &ga), (&ga, &gb)],
            Rel::Le | Rel::Lt => vec![(&gb, &ga)],
        };
        let mut certs = Vec::new();
        for (x, y) in goals {
            // The goal `x - y >= 0` fails only where `y - x - 1 >= 0` holds.
            let negated = y.1.minus(&x.1).and_then(|r| {
                let c = r.c.checked_sub(1)?;
                Some(omega::Row { c, ..r })
            });
            let negated = negated.ok_or_else(|| overflow(self))?;
            let mut all = rows.clone();
            all.push(negated);
            // A multiplier of 0 on the negated goal: the premises contradict.
            let Some(why) = omega::refute(&all) else {
                return Err(self.fail(g, "`omega` finds no linear proof"));
            };
            let mu = self
                .s
                .store()
                .nat_lit(why[rows.len()].unsigned_abs().into());
            let uses: Vec<(i128, ExprId)> = (why.iter().zip(&terms))
                .filter(|(k, _)| **k > 0)
                .map(|(k, t)| (*k, *t))
                .collect();
            certs.push((mu, self.cert(&uses)));
        }
        let lin_expr = self.cnst("Nat.Internal.Linear.Expr", &[]);
        let pair = self.pair_ty(lin_expr, lin_expr);
        let mut lists = Vec::new();
        let mut holds = Vec::new();
        for eq in [true, false] {
            let of_kind: Vec<_> = facts.iter().filter(|f| f.1 == eq).collect();
            let items: Vec<ExprId> = (of_kind.iter())
                .map(|(_, _, l, r)| self.pair(lin_expr, lin_expr, l.0, r.0))
                .collect();
            lists.push(self.list(pair, &items));
            let proofs: Vec<(ExprId, ExprId)> = of_kind.iter().map(|f| f.0).collect();
            holds.push(self.holds(&proofs));
        }
        let ctx = self.context(ty, &atoms, of_nat);
        let refl = self.is_true();
        let mut args = vec![ctx, lists[0], lists[1], ga.0, gb.0];
        args.extend(certs.iter().map(|c| c.0));
        args.extend(certs.iter().map(|c| c.1));
        args.extend([refl, holds[0], holds[1]]);
        let head = match rel {
            Rel::Eq => omega_eq,
            Rel::Le | Rel::Lt => omega_le,
        };
        let proof = self.s.store().apps(head, &args);
        let found = self.s.infer(proof);
        let Ok(found) = found else {
            return Err(self.fail(g, "the kernel refuses the certificate `omega` found"));
        };
        let same = self.s.is_def_eq(found, g.target);
        match self.kernel(g, same)? {
            true => self.close(h, proof),
            false => Err(self.fail(g, "`omega` reads the goal other than the kernel does")),
        }
    }

    /// The sides of `a rel b` read linearly; `a < b` as `a + 1 <= b`.
    fn sides(
        &mut self,
        g: &Goal,
        rel: Rel,
        a: ExprId,
        b: ExprId,
        ops: [ExprId; 3],
        atoms: &mut Vec<ExprId>,
    ) -> Res<((ExprId, Sum), (ExprId, Sum))> {
        let mut a = self.linear(g, a, ops, atoms)?;
        if rel == Rel::Lt {
            a = self.succ(g, a)?;
        }
        Ok((a, self.linear(g, b, ops, atoms)?))
    }

    /// `x + 1` as a linear expression and its sum.
    fn succ(&mut self, g: &Goal, (t, sum): (ExprId, Sum)) -> Res<(ExprId, Sum)> {
        let one = self.lit(1);
        let one = self.lin("num", &[one]);
        let sum = sum.plus(&Sum::constant(1));
        let sum = sum.ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
        Ok((self.lin("add", &[t, one]), sum))
    }

    /// `e` as a `Nat.Internal.Linear.Expr` over `atoms`, and the same sum as
    /// a row: a product needs a literal factor, and anything else is an atom.
    fn linear(
        &mut self,
        g: &Goal,
        e: ExprId,
        ops @ [add, mul, of_nat]: [ExprId; 3],
        atoms: &mut Vec<ExprId>,
    ) -> Res<(ExprId, Sum)> {
        let (head, args) = self.s.store().spine(e);
        let lit = |s: &mut Self, x: ExprId| -> Option<u64> {
            let (h, a) = s.s.store().spine(x);
            match (h == of_nat, &a[..]) {
                (true, &[n]) => match s.s.store().node(n) {
                    Expr::Nat(i) => match s.s.store().nat_value(i).to_u64_digits()[..] {
                        [] => Some(0),
                        [d] => Some(d),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }
        };
        if let (true, &[x, y]) = (head == add, &args[..]) {
            let (x, y) = (
                self.linear(g, x, ops, atoms)?,
                self.linear(g, y, ops, atoms)?,
            );
            let t = self.lin("add", &[x.0, y.0]);
            let sum =
                x.1.plus(&y.1)
                    .ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
            return Ok((t, sum));
        }
        if let (true, &[x, y]) = (head == mul, &args[..]) {
            if let Some(k) = lit(self, x) {
                let y = self.linear(g, y, ops, atoms)?;
                let n = self.lit(k);
                let sum =
                    y.1.times(k as i128)
                        .ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
                return Ok((self.lin("mulL", &[n, y.0]), sum));
            }
            if let Some(k) = lit(self, y) {
                let x = self.linear(g, x, ops, atoms)?;
                let n = self.lit(k);
                let sum =
                    x.1.times(k as i128)
                        .ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
                return Ok((self.lin("mulR", &[x.0, n]), sum));
            }
        }
        if let Some(k) = lit(self, e) {
            let n = self.lit(k);
            return Ok((self.lin("num", &[n]), Sum::constant(k as i128)));
        }
        match self.peano(e, add, of_nat) {
            Some(None) => {
                let n = self.lit(0);
                return Ok((self.lin("num", &[n]), Sum::constant(0)));
            }
            Some(Some(x)) => {
                let x = self.linear(g, x, ops, atoms)?;
                return self.succ(g, x);
            }
            None => {}
        }
        let i = match atoms.iter().position(|x| *x == e) {
            Some(i) => i,
            None => {
                atoms.push(e);
                atoms.len() - 1
            }
        };
        let n = self.lit(i as u64);
        Ok((self.lin("var", &[n]), Sum::atom(i)))
    }

    fn lin(&mut self, ctor: &str, args: &[ExprId]) -> ExprId {
        let c = self.cnst(&format!("Nat.Internal.Linear.Expr.{ctor}"), &[]);
        self.s.store().apps(c, args)
    }

    /// `Vyrn.Cert.sum uses`, each use a multiplier and a premise of type
    /// `Vyrn.Lin`. Every multiplier is positive, as [`omega::refute`] answers.
    fn cert(&mut self, uses: &[(i128, ExprId)]) -> ExprId {
        let int = self.cnst(vyrn_logic::INT[0], &[]);
        let lin = self.cnst("Vyrn.Lin", &[]);
        let pair = self.pair_ty(int, lin);
        let of = self.cnst(vyrn_logic::INT[1], &[]);
        let items: Vec<ExprId> = (uses.iter())
            .map(|&(k, t)| {
                let n = self.s.store().nat_lit(k.unsigned_abs().into());
                let k = self.s.store().app(of, n);
                self.pair(int, lin, k, t)
            })
            .collect();
        let list = self.list(pair, &items);
        let sum = self.cnst("Vyrn.Cert.sum", &[]);
        self.s.store().app(sum, list)
    }

    fn pair_ty(&mut self, a: ExprId, b: ExprId) -> ExprId {
        let z = self.s.store().zero();
        let p = self.cnst("Prod", &[z, z]);
        self.s.store().apps(p, &[a, b])
    }

    fn pair(&mut self, a: ExprId, b: ExprId, x: ExprId, y: ExprId) -> ExprId {
        let z = self.s.store().zero();
        let mk = self.cnst("Prod.mk", &[z, z]);
        self.s.store().apps(mk, &[a, b, x, y])
    }

    fn list(&mut self, ty: ExprId, items: &[ExprId]) -> ExprId {
        let z = self.s.store().zero();
        let nil = self.cnst("List.nil", &[z]);
        let cons = self.cnst("List.cons", &[z]);
        let nil = self.s.store().app(nil, ty);
        (items.iter().rev()).fold(nil, |l, x| self.s.store().apps(cons, &[ty, *x, l]))
    }

    /// The conjunction of `proofs`, ending in `True`: the proof of `Holds`
    /// or `HoldsLe` from each fact's.
    fn holds(&mut self, proofs: &[(ExprId, ExprId)]) -> ExprId {
        let tru = self.cnst("True", &[]);
        let intro = self.cnst("True.intro", &[]);
        let and = self.cnst("And", &[]);
        let and_intro = self.cnst("And.intro", &[]);
        let mut prop = tru;
        let mut proof = intro;
        for &(x, p) in proofs.iter().rev() {
            proof = self.s.store().apps(and_intro, &[p, prop, x, proof]);
            prop = self.s.store().apps(and, &[p, prop]);
        }
        proof
    }

    fn decide(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some(inst) = decision(&mut self.s, g.target) else {
            return Err(self.fail(g, "`decide` finds no decision for the proposition"));
        };
        let decide = self.cnst("Decidable.decide", &[]);
        let decide = self.s.store().apps(decide, &[g.target, inst]);
        let value = self.s.whnf(decide);
        let value = self.kernel(g, value)?;
        let truth = ["Bool.true", "Bool.false"].map(|b| self.cnst(b, &[]));
        if value != truth[0] {
            let why = match value == truth[1] {
                true => "the kernel evaluates the proposition to false",
                false => "the kernel cannot evaluate the proposition",
            };
            return Err(self.fail(g, why));
        }
        let of = self.cnst("of_decide_eq_true", &[]);
        let refl = self.is_true();
        let proof = self.s.store().apps(of, &[g.target, inst, refl]);
        self.close(h, proof)
    }

    /// Splits on the proposition `p` by its decision `inst`: `dite` over
    /// the goal, each arm holding `p` or its negation. Each arm's goal takes
    /// the branch of each `ite` on `p`, by `if_pos` or `if_neg`.
    fn split_prop(
        &mut self,
        h: usize,
        g: &Goal,
        p: ExprId,
        cases: &[Case],
        at: usize,
    ) -> Res<Vec<(usize, Goal)>> {
        let ty = self.s.infer(p);
        let ty = self.kernel(g, ty)?;
        let ty = self.s.whnf(ty);
        let ty = self.kernel(g, ty)?;
        let prop = self.s.store().zero();
        if !matches!(self.s.store().node(ty), Expr::Sort(l) if l == prop) {
            return Err(self.fail(g, "`cases` splits a hypothesis or a proposition"));
        }
        let Some(inst) = decision(&mut self.s, p) else {
            return Err(self.fail(g, "`cases` finds no decision for the proposition"));
        };
        if let Some(c) = cases.iter().find(|c| c.ctor != "true" && c.ctor != "false") {
            let why = format!(
                "`{}` is no case of a proposition: its cases are `true` and `false`",
                c.ctor
            );
            return Err(self.fail(g, &why));
        }
        let ites = self.ites(g.target, p, inst);
        let not = self.cnst("Not", &[]);
        let not_p = self.s.store().app(not, p);
        let mut opened = Vec::new();
        let mut arms = Vec::new();
        for (arm, holds, lemma, taken) in [("true", p, "if_pos", 3), ("false", not_p, "if_neg", 4)]
        {
            let Some(i) = cases.iter().position(|c| c.ctor == arm) else {
                return Err(self.fail(g, &format!("no case for `{arm}`")));
            };
            let case = &cases[i];
            let name = match &case.names[..] {
                [] => "_".to_string(),
                [n] => n.clone(),
                _ => {
                    return Err(self.fail(g, &format!("the case `{arm}` names more than it binds")))
                }
            };
            let x = self.s.local(holds);
            let mut target = g.target;
            let mut heads = Vec::new();
            for &(ite, ref args) in &ites {
                let lemma = self.cnst(lemma, &[args.0]);
                let eq = (self.s.store()).apps(lemma, &[p, inst, x, args.1, args.2, args.3]);
                let r = if taken == 3 { args.2 } else { args.3 };
                let (next, head) = self.replace_by(g, target, ite, r, args.1, eq)?;
                heads.push(head);
                target = next;
            }
            let mut hyps = g.hyps.clone();
            hyps.push((name, x));
            let sub = self.hole();
            self.arm(sub, Goal { hyps, target }, cases, i, at)?;
            opened.push(sub);
            arms.push((x, heads));
        }
        let u = self.sort_of(g, g.target)?;
        let dite = self.cnst("dite", &[u]);
        let target = g.target;
        self.fills[h] = Some((
            opened,
            Box::new(move |s, ps| {
                let minors: Vec<ExprId> = (arms.iter().zip(ps))
                    .map(|((x, heads), p)| {
                        let proof =
                            (heads.iter().rev()).fold(*p, |q, head| s.store().app(*head, q));
                        s.bind(false, &[*x], proof)
                    })
                    .collect();
                s.store()
                    .apps(dite, &[target, p, inst, minors[0], minors[1]])
            }),
        ));
        Ok(Vec::new())
    }

    /// Each distinct `@ite.{u} a p inst t e` in `t`, outermost first, with
    /// `(u, a, t, e)`.
    fn ites(
        &mut self,
        t: ExprId,
        p: ExprId,
        inst: ExprId,
    ) -> Vec<(ExprId, (LevelId, ExprId, ExprId, ExprId))> {
        let ite = self.s.store().name("ite");
        let mut out: Vec<(ExprId, (LevelId, ExprId, ExprId, ExprId))> = Vec::new();
        self.s.store().replace(t, &mut |s, y, _| {
            let (head, args) = s.spine(y);
            if let (Some((n, ls)), &[a, q, i, x, e]) = (s.head_const(head), &args[..]) {
                if n == ite && q == p && i == inst && !out.iter().any(|o| o.0 == y) {
                    out.push((y, (s.levels(ls)[0], a, x, e)));
                }
            }
            None
        });
        out
    }

    fn split(
        &mut self,
        h: usize,
        g: &Goal,
        x: &str,
        cases: &[Case],
        with_ih: bool,
        at: usize,
    ) -> Res<Vec<(usize, Goal)>> {
        let Some(&(_, xv)) = g.hyps.iter().rev().find(|(n, _)| n == x) else {
            return Err(self.fail(g, &format!("`{x}` names no hypothesis")));
        };
        let rest: Vec<(String, ExprId)> =
            g.hyps.iter().filter(|(_, v)| *v != xv).cloned().collect();
        for (_, v) in &rest {
            let ty = self.s.local_type(*v);
            if self.mentions(ty, xv) {
                return Err(self.fail(
                    g,
                    &format!("a hypothesis mentions `{x}`; split before introducing it"),
                ));
            }
        }
        let xty = self.s.local_type(xv);
        let xty = self.s.whnf(xty);
        let xty = self.kernel(g, xty)?;
        let st = self.s.store();
        let (ihead, iargs) = st.spine(xty);
        let Some((ind, ils)) = st.head_const(ihead) else {
            return Err(self.fail(g, &format!("`{x}` is of no inductive type")));
        };
        let ilevels = st.levels(ils).to_vec();
        let rec_name = st.name_str(ind, "rec");
        let (rec_params, info) = match self.s.env().get(rec_name).map(|c| (&c.params, &c.kind)) {
            Some((p, Kind::Rec(r))) if r.num_motives == 1 && r.num_indices == 0 => {
                (p.len(), (r.num_params as usize, r.num_minors as usize))
            }
            _ => return Err(self.fail(g, &format!("`{x}`'s type has no recursor a split reads"))),
        };
        let ctors: Vec<Name> = match self.s.env().get(ind).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => ctors.to_vec(),
            _ => return Err(self.fail(g, &format!("`{x}` is of no inductive type"))),
        };
        let (np, nm) = info;
        let mut levels = Vec::new();
        if rec_params > ilevels.len() {
            levels.push(self.sort_of(g, g.target)?);
        }
        levels.extend(ilevels);
        let st = self.s.store();
        let rec = st.cnst(rec_name, &levels);
        let motive = self.s.bind(false, &[xv], g.target);
        let rty = self.s.infer(rec);
        let mut rty = self.kernel(g, rty)?;
        let mut head_args: Vec<ExprId> = iargs[..np].to_vec();
        head_args.push(motive);
        for a in &head_args {
            let Expr::Pi(_, b) = self.s.store().node(rty) else {
                return Err(self.fail(g, "a recursor of an unexpected type"));
            };
            rty = self.s.store().instantiate(b, &[*a]);
        }
        let mut opened = Vec::new();
        let mut binders = Vec::new();
        for i in 0..nm {
            let Expr::Pi(minor, b) = self.s.store().node(rty) else {
                return Err(self.fail(g, "a recursor of an unexpected type"));
            };
            let dummy = self.s.local(minor);
            rty = self.s.store().instantiate(b, &[dummy]);
            let short = self.short(ctors[i]);
            // A constructor's own case, else the case `_` of every other.
            let own = cases.iter().position(|c| c.ctor == short);
            let Some(arm) = own.or_else(|| cases.iter().position(|c| c.ctor == "_")) else {
                return Err(self.fail(g, &format!("no case for `{short}`")));
            };
            let case = &cases[arm];
            let fields = match self.s.env().get(ctors[i]).map(|c| &c.kind) {
                Some(Kind::Ctor { num_fields, .. }) => *num_fields as usize,
                _ => 0,
            };
            let (xs, concl) = self.open_pis(minor, usize::MAX);
            let mut hyps = rest.clone();
            let mut named = case.names.iter();
            for (k, v) in xs.iter().enumerate() {
                let name = match (k < fields || with_ih).then(|| named.next()).flatten() {
                    Some(n) => n.clone(),
                    None => "_".into(),
                };
                hyps.push((name, *v));
            }
            if named.next().is_some() {
                return Err(self.fail(g, &format!("the case `{short}` names more than it binds")));
            }
            let goal = Goal {
                hyps,
                target: self.beta(concl),
            };
            let sub = self.hole();
            self.arm(sub, goal, cases, arm, at)?;
            opened.push(sub);
            binders.push(xs);
        }
        let shorts: Vec<String> = ctors.iter().map(|k| self.short(*k)).collect();
        if let Some(c) = (cases.iter()).find(|c| c.ctor != "_" && !shorts.contains(&c.ctor)) {
            return Err(self.fail(
                g,
                &format!("`{}` is no constructor of `{x}`'s type", c.ctor),
            ));
        }
        self.fills[h] = Some((
            opened,
            Box::new(move |s, ps| {
                let mut args = head_args;
                for (xs, p) in binders.iter().zip(ps) {
                    args.push(s.bind(false, xs, *p));
                }
                args.push(xv);
                s.store().apps(rec, &args)
            }),
        ));
        Ok(Vec::new())
    }

    /// Fills hole `sub` by arm `arm` of the split at `at` over `goal`,
    /// recording the arm where the proof is traced. The arm's tactics follow
    /// the split's and those of the arms written before it.
    fn arm(&mut self, sub: usize, goal: Goal, cases: &[Case], arm: usize, at: usize) -> Res<()> {
        let first = at
            + 1
            + (cases[..arm].iter())
                .flat_map(|c| &c.tactics)
                .map(size)
                .sum::<usize>();
        if self.trace.is_some() {
            let seen = Seen::Arm {
                at,
                arm,
                goal: self.open(&goal),
            };
            self.trace.as_mut().expect("traced").push(seen);
        }
        self.run(vec![(sub, goal)], &cases[arm].tactics, first)
    }

    fn short(&mut self, n: Name) -> String {
        match self.s.store().name_part(n) {
            NamePart::Str(_, s) => s.to_string(),
            _ => String::new(),
        }
    }

    /// `e` with a lambda at its head applied to its arguments.
    fn beta(&mut self, e: ExprId) -> ExprId {
        let st = self.s.store();
        let (mut f, args) = st.spine(e);
        let mut used = 0;
        while let (Expr::Lam(_, b), true) = (st.node(f), used < args.len()) {
            f = b;
            used += 1;
        }
        let f = st.instantiate(f, &args[..used]);
        st.apps(f, &args[used..])
    }
}
