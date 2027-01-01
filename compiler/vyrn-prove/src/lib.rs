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
use vyrn_logic::{
    AND, AND_INTRO, BOOL, CONGR, EQ, EQ_MPR, EQ_SYMM, EXTENSIONAL, FALSE, FALSE_REC, NE_SYMM, NOT,
    OFF, ON, OR, REFL, TRUE, TRUE_INTRO,
};

mod arithmetic;
mod deciding;
mod dicts;
mod metas;
mod rewriting;
mod shape;
mod splitting;
mod tactics;

pub use deciding::*;
pub use dicts::*;
pub use metas::*;
pub use shape::*;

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
    /// Reads the goal's first loop over an array by what holds at the head of
    /// each turn: the goal as it would stand if the loop ended there, of the
    /// elements before. Opens that at no element, then that a turn keeps it.
    Turns,
    /// Rewrites with each equation, left to right, once.
    Rw(Vec<Term>),
    /// Unfolds each definition where its recursion reduces and rewrites with
    /// each equation until neither applies, then closes an equation whose
    /// sides are definitionally equal.
    Simp(Vec<Term>),
    /// Closes an equation of sums and products whose sides have one normal
    /// form, by std/logic/arithmetic's `ringOf`.
    Ring,
    /// Closes an equation whose sides are definitionally equal.
    Rfl,
    /// Closes an equation or an order of linear arithmetic that follows from
    /// the equations and orders among the hypotheses, by std/logic/arithmetic's
    /// `orderOf` and a certificate the kernel checks.
    Omega,
    /// Closes a proposition the kernel evaluates to true by the decision
    /// its connectives and each type's lawful `==` give.
    Decide,
}

/// A term a tactic names: a hypothesis or a constant by name, a term the
/// caller built in the session's store, or a closed function of the named
/// hypotheses, applied to them where the tactic runs.
#[derive(Clone)]
pub enum Term {
    Name(String),
    /// A hypothesis by name; where there is none, the refusal.
    Hyp(String, String),
    /// A constant by its kernel name.
    Const(Name),
    Expr(ExprId),
    Open(ExprId, Vec<String>),
    /// A hypothesis by name, else the constructor of that name of the type
    /// wanted, else this one.
    Variant(String, Name),
    /// A hypothesis by name, else this constant: a tactic's own name shadows a
    /// theorem or a function of the same one.
    Local(String, Name),
    /// A term applied to the arguments it states. What comes before them, its
    /// types and what their bounds give, the arguments tell.
    App(Box<Term>, Vec<Term>),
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
    /// The argument a term states that does not fit, counted from 1, the type
    /// the term takes there and the argument's own.
    pub unfit: Option<(usize, ExprId, ExprId)>,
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

type Res<T> = Result<T, Unsolved>;

struct Prover<'a> {
    s: Session<'a>,
    dicts: &'a Dicts,
    /// The builder of each hole and the holes it reads; `None` while open.
    fills: Vec<Option<(Vec<usize>, Builder)>>,
    /// The universe parameters made for the lemmas named so far.
    fresh: u64,
    /// What the proof saw, where the caller traces it.
    trace: Option<&'a mut Vec<Seen>>,
    /// The names [`Prover::deciding`] answers, interned once.
    deciding: Option<Deciding>,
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
    dicts: &Dicts,
    trace: Option<&mut Vec<Seen>>,
) -> Res<ExprId> {
    let mut p = Prover {
        s: env.session(),
        fills: Vec::new(),
        dicts,
        fresh: 0,
        trace,
        deciding: None,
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

/// What `f` takes by its bounds. A term with its first arguments has taken it.
fn taken<'d>(dicts: &'d Dicts, st: &Store, f: ExprId) -> &'d [Given] {
    match st.node(f) {
        Expr::Const(n, _) => dicts.takes.get(&n).map_or(&[], |ts| ts),
        _ => &[],
    }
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
                    unfit: None,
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
            unfit: None,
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
                let Some(e) = self.applied(g, term, Some(g.target))? else {
                    return Err(self.fail(g, "`exact` gives a term of another type"));
                };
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
            Tactic::Cases(Term::Name(x) | Term::Hyp(x, _), cases)
                if g.hyps.iter().any(|(n, _)| n == x) =>
            {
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
            Tactic::Turns => self.turns(h, g),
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
            Term::Name(n) | Term::Hyp(n, _) | Term::Variant(n, _) | Term::Local(n, _) => n,
            Term::Const(n) => return self.constant(g, *n),
            Term::App(..) => {
                return match self.applied(g, t, None)? {
                    Some(e) => Ok((e, Vec::new())),
                    None => Err(self.fail(g, "the arguments a term states do not tell its types")),
                }
            }
        };
        if let Some((_, x)) = g.hyps.iter().rev().find(|(n, _)| n == name) {
            return Ok((*x, Vec::new()));
        }
        if let Term::Hyp(_, why) = t {
            return Err(self.fail(g, why));
        }
        if let Term::Local(_, n) = t {
            return self.constant(g, *n);
        }
        let n = match t {
            Term::Variant(_, n) => *n,
            _ => self.s.store().name(name),
        };
        if matches!(t, Term::Variant(..)) || self.s.env().get(n).is_none() {
            if let Some(c) = self.ctor_named(g, name)? {
                return self.constant(g, c);
            }
        }
        self.constant(g, n)
    }
}
