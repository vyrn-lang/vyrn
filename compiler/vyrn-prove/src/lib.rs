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
            (Expr::App(f, a), Expr::App(g, b)) => self.go(st, f, g) && self.go(st, a, b),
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
    /// Splits on the local named by each constructor.
    Cases(String, Vec<Case>),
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
}

/// A term a tactic names: a hypothesis or a constant by name, or a term the
/// caller built in the session's store.
pub enum Term {
    Name(String),
    Expr(ExprId),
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

type Builder = Box<dyn FnOnce(&mut Session, &[ExprId]) -> ExprId>;
type Res<T> = Result<T, Unsolved>;

struct Prover<'a> {
    s: Session<'a>,
    /// The builder of each hole and the holes it reads; `None` while open.
    fills: Vec<Option<(Vec<usize>, Builder)>>,
    /// The universe parameters made for the lemmas named so far.
    fresh: u64,
}

/// The closed proof of the closed statement `ty` by `script`.
///
/// # Errors
///
/// The first goal the script leaves open or a tactic fails on. A term the
/// kernel would refuse is no error here: the caller adds the theorem.
pub fn prove(env: &mut Env, ty: ExprId, script: &[Tactic]) -> Res<ExprId> {
    let mut p = Prover {
        s: env.session(),
        fills: Vec::new(),
        fresh: 0,
    };
    let root = p.hole();
    let goal = Goal {
        hyps: Vec::new(),
        target: ty,
    };
    p.run(vec![(root, goal)], script)?;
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

    fn run(&mut self, mut goals: Vec<(usize, Goal)>, script: &[Tactic]) -> Res<()> {
        for t in script {
            if goals.is_empty() {
                return Err(Unsolved {
                    goal: None,
                    reason: "a tactic follows the last closed goal".into(),
                });
            }
            let (h, g) = goals.remove(0);
            let opened = self.step(h, &g, t)?;
            goals.splice(0..0, opened);
        }
        match goals.first() {
            Some((_, g)) => Err(self.fail(g, "no tactic closes the goal")),
            None => Ok(()),
        }
    }

    fn fail(&mut self, g: &Goal, reason: &str) -> Unsolved {
        let hyps = (g.hyps.iter())
            .map(|(n, x)| (n.clone(), *x, self.s.local_type(*x)))
            .collect();
        Unsolved {
            goal: Some(Open {
                hyps,
                target: g.target,
            }),
            reason: reason.into(),
        }
    }

    fn kernel<T>(&mut self, g: &Goal, r: vyrn_logic::Res<T>) -> Res<T> {
        r.map_err(|e| self.fail(g, &e.to_string()))
    }

    /// Fills hole `h` by tactic `t` and answers the holes it opens.
    fn step(&mut self, h: usize, g: &Goal, t: &Tactic) -> Res<Vec<(usize, Goal)>> {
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
            Tactic::Induction(x, cases) => self.split(h, g, x, cases, true),
            Tactic::Cases(x, cases) => self.split(h, g, x, cases, false),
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
            Tactic::Rfl => match self.refl(g, g.target)? {
                Some(p) => self.close(h, p),
                None => Err(self.fail(g, "the two sides differ")),
            },
        }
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
            Some((_, _, a, b)) if a == b || defeq => self.refl(g, target)?,
            _ => None,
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
            Term::Name(n) => n,
        };
        if let Some((_, x)) = g.hyps.iter().rev().find(|(n, _)| n == name) {
            return Ok((*x, Vec::new()));
        }
        let n = self.s.store().name(name);
        let params = match self.s.env().get(n) {
            Some(c) => c.params.len(),
            None => return Err(self.fail(g, &format!("`{name}` names no hypothesis or constant"))),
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
        let ty = self.kernel(g, ty)?;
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

    /// `@Eq.{u} ty a b` as `(u, ty, a, b)`.
    fn eq_sides(&mut self, e: ExprId) -> Option<(LevelId, ExprId, ExprId, ExprId)> {
        let eq = self.s.env().eq();
        let st = self.s.store();
        let (head, args) = st.spine(e);
        let (n, ls) = st.head_const(head)?;
        match (&args[..], st.levels(ls)) {
            (&[ty, a, b], &[u]) if n == eq => Some((u, ty, a, b)),
            _ => None,
        }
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
        let Some(found) = self.find(target, l, &mut m) else {
            return Ok(None);
        };
        if !m.solved() {
            return Err(self.fail(g, "`rw` leaves an argument of the equation unknown"));
        }
        let concl = m.subst(self.s.store(), concl);
        let (_, ty, _, r) = self.eq_sides(concl).expect("an instance of an equation");
        let args: Vec<ExprId> = mv.iter().filter_map(|x| m.get(*x)).collect();
        let e = m.subst(self.s.store(), e);
        let proof = self.s.store().apps(e, &args);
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
        Ok(Some((next, head)))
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
                None => eqs.push(te),
            }
        }
        let mut heads = Vec::new();
        let mut target = g.target;
        let start = target;
        for _ in 0..64 {
            let before = target;
            for &f in &defs {
                target = self.unfold(g, target, f)?;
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
        if target == start && self.refl(g, target)?.is_none() {
            return Err(self.fail(g, "`simp` makes no progress"));
        }
        self.chain(h, g, heads, target, true)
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
        let st = self.s.store();
        let stuck = (st.head_const(r)).is_some_and(|(n, _)| {
            matches!(self.s.env().get(n).map(|k| &k.kind), Some(Kind::Rec(_)))
        });
        if stuck || r == unfolded {
            return Ok(None);
        }
        let st = self.s.store();
        let mut lams = 0;
        let mut body = value;
        while let (Expr::Lam(_, b), true) = (st.node(body), lams < args.len()) {
            body = b;
            lams += 1;
        }
        let (rec, rargs) = st.spine(body);
        let Some((&last, fixed)) = rargs.split_last() else {
            return Ok(Some(r));
        };
        let Expr::BVar(k) = st.node(last) else {
            return Ok(Some(r));
        };
        let j = lams - 1 - k as usize;
        let rhead = st.apps(rec, fixed);
        let rhead = st.instantiate(rhead, &args[..lams]);
        Ok(Some(st.replace(r, &mut |s, y, _| match s.node(y) {
            Expr::App(h, z) if h == rhead => {
                let mut call = args.clone();
                call[j] = z;
                Some(s.apps(head, &call))
            }
            _ => None,
        })))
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
        let k = |s: &mut Session, n: &str| {
            let n = s.store().name(n);
            s.env().get(n).is_some().then(|| s.store().cnst(n, &[]))
        };
        let ops =
            [".ring_eq", ".add", ".mul", ".ofNat"].map(|o| k(&mut self.s, &format!("{tn}{o}")));
        let [Some(eq), Some(add), Some(mul), Some(of_nat)] = ops else {
            let why = format!("`ring` needs `{tn}.ring_eq`, `.add`, `.mul` and `.ofNat`");
            return Err(self.fail(g, &why));
        };
        let mut atoms = Vec::new();
        let ra = self.reflect(g, a, [add, mul, of_nat], &mut atoms)?;
        let rb = self.reflect(g, b, [add, mul, of_nat], &mut atoms)?;
        let zero = self.lit(0);
        let mut ctx = match atoms.last() {
            Some(&x) => x,
            None => self.s.store().app(of_nat, zero),
        };
        let st = self.s.store();
        let z = st.zero();
        let leaf = st.name("Lean.RArray.leaf");
        let leaf = st.cnst(leaf, &[z]);
        let branch = st.name("Lean.RArray.branch");
        let branch = st.cnst(branch, &[z]);
        ctx = st.apps(leaf, &[ty, ctx]);
        for (i, x) in atoms.iter().enumerate().rev().skip(1) {
            let p = st.nat_lit((i as u64 + 1).into());
            let l = st.apps(leaf, &[ty, *x]);
            ctx = st.apps(branch, &[ty, p, l, ctx]);
        }
        let one = st.succ(z);
        let bool_ty = st.name("Bool");
        let bool_ty = st.cnst(bool_ty, &[]);
        let tt = st.name("Bool.true");
        let tt = st.cnst(tt, &[]);
        let refl = st.name("Eq.refl");
        let refl = st.cnst(refl, &[one]);
        let refl = st.apps(refl, &[bool_ty, tt]);
        let proof = st.apps(eq, &[ctx, ra, rb, refl]);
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
        let ctor = (self.s.store().head_const(head)).is_some_and(|(n, _)| {
            matches!(
                self.s.env().get(n).map(|c| &c.kind),
                Some(Kind::Ctor { .. })
            )
        });
        if ctor {
            let (zero, one) = (self.lit(0), self.lit(1));
            let z = self.s.store().app(of_nat, zero);
            if args.is_empty() && self.s.is_def_eq(e, z).unwrap_or(false) {
                return Ok(self.som("num", &[zero]));
            }
            if let [x] = args[..] {
                let o = self.s.store().app(of_nat, one);
                let succ = self.s.store().apps(add, &[x, o]);
                if self.s.is_def_eq(e, succ).unwrap_or(false) {
                    let x = self.reflect(g, x, ops, atoms)?;
                    let o = self.som("num", &[one]);
                    return Ok(self.som("add", &[x, o]));
                }
            }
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

    fn split(
        &mut self,
        h: usize,
        g: &Goal,
        x: &str,
        cases: &[Case],
        with_ih: bool,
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
            let Some(case) = cases.iter().find(|c| c.ctor == short) else {
                return Err(self.fail(g, &format!("no case for `{short}`")));
            };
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
            let target = self.beta(concl);
            let sub = self.hole();
            self.run(vec![(sub, Goal { hyps, target })], &case.tactics)?;
            opened.push(sub);
            binders.push(xs);
        }
        let shorts: Vec<String> = ctors.iter().map(|k| self.short(*k)).collect();
        if let Some(c) = cases.iter().find(|c| !shorts.contains(&c.ctor)) {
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
