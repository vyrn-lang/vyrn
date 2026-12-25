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
            (Expr::Proj(n, i, a), Expr::Proj(m, j, b)) => n == m && i == j && self.go(st, a, b),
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

    fn fill(&self, st: &mut Store, e: ExprId) -> ExprId {
        let value = |y| self.vars.iter().find(|(m, _)| *m == y).and_then(|v| v.1);
        st.replace(e, &mut |s, y, _| {
            if !s.has_fvar(y) {
                return Some(y);
            }
            if let Expr::App(..) = s.node(y) {
                let mut f = y;
                while let Expr::App(g, _) = s.node(f) {
                    f = g;
                }
                let v = value(f).filter(|v| matches!(s.node(*v), Expr::Lam(..)))?;
                let (_, args) = s.spine(y);
                let args: Vec<ExprId> = args.iter().map(|a| self.fill(s, *a)).collect();
                let y = s.apps(v, &args);
                return Some(beta(s, y));
            }
            value(y)
        })
    }

    /// `e` with each assigned metavariable replaced by its value, and each
    /// one a lambda took applied to the arguments it has there.
    pub fn subst(&self, st: &mut Store, e: ExprId) -> ExprId {
        let e = self.fill(st, e);
        let (names, levels): (Vec<Name>, Vec<LevelId>) = (self.levels.iter())
            .filter_map(|(n, v)| Some((*n, (*v)?)))
            .unzip();
        st.inst_params(e, &names, &levels)
    }
}

/// `e` with every lambda applied to an argument it stands before.
fn betas(st: &mut Store, e: ExprId) -> ExprId {
    st.replace(e, &mut |s, y, _| {
        let (f, args) = s.spine(y);
        if args.is_empty() || !matches!(s.node(f), Expr::Lam(..)) {
            return None;
        }
        let y = beta(s, y);
        Some(betas(s, y))
    })
}

/// `e` with a lambda at its head applied to its arguments.
fn beta(st: &mut Store, e: ExprId) -> ExprId {
    let (mut f, args) = st.spine(e);
    let mut used = 0;
    while let (Expr::Lam(_, b), true) = (st.node(f), used < args.len()) {
        f = b;
        used += 1;
    }
    let f = st.instantiate(f, &args[..used]);
    st.apps(f, &args[used..])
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
    /// Closes an equation of sums and products whose sides have one normal
    /// form, by std/arith's `ringOf`.
    Ring,
    /// Closes an equation whose sides are definitionally equal.
    Rfl,
    /// Closes an equation or an order of linear arithmetic that follows from
    /// the equations and orders among the hypotheses, by std/arith's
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

/// A linear sum over atoms: a coefficient per atom and a constant.
#[derive(Clone)]
struct Sum(omega::Row);

/// How a split reads the indices of the type it splits on.
struct Family {
    /// The locals that are indices, each a rule's own in its case.
    open: Vec<ExprId>,
    /// The hypotheses that read one.
    moved: Vec<(String, ExprId)>,
    /// For each index that is no local of its own, that it equals itself.
    fixed: Vec<ExprId>,
    motive: ExprId,
}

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

/// Whether two written values of one constructor differ in a field, at any
/// depth. Read without allocating or reducing: two closed values not
/// written as constructors' may differ. A literal is read one successor at
/// a time, so two past `NEAR` are not told apart here.
fn apart(env: &vyrn_logic::Env, a: ExprId, b: ExprId) -> bool {
    const NEAR: u64 = 64;
    let st = &env.store;
    if a == b {
        return false;
    }
    if let (Expr::Nat(i), Expr::Nat(j)) = (st.node(a), st.node(b)) {
        return st.nat_value(i).min(st.nat_value(j)) <= &NEAR.into();
    }
    match (written_ctor(env, a), written_ctor(env, b)) {
        (Some(c), Some(d)) if c != d => return true,
        (Some(_), Some(_)) => {}
        _ => return !st.has_fvar(a) && !st.has_fvar(b),
    }
    let (mut a, mut b) = (a, b);
    while let (Expr::App(f, x), Expr::App(g, y)) = (st.node(a), st.node(b)) {
        if apart(env, x, y) {
            return true;
        }
        (a, b) = (f, g);
    }
    false
}

/// Whether two written values may be of different constructors.
fn may_differ(a: Written, b: Written) -> bool {
    match (a, b) {
        (Written::Ctor(c), Written::Ctor(d)) => c != d,
        (Written::Lit(x), Written::Lit(y)) => x != y,
        _ => true,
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

/// std/logic's `if` on a `Bool`: `@choose.{u} T c yes no`.
pub const CHOOSE: &str = "std.logic.choose";

/// std/logic's `&&`, `||`, `==>` and `!` on `Bool`, as a body reads them.
pub const BOTH: &str = "std.logic.both";
pub const ANY: &str = "std.logic.any";
pub const IMPLIES: &str = "std.logic.implies";
pub const FLIP: &str = "std.logic.flip";

/// The member of `Eq` a body's `==` calls.
const EQUALS: &str = "eq";

/// std/logic's `==` on `Bool`.
pub const AGREE: &str = "std.logic.agree";

/// A `Bool` that decides a proposition: `to` proves `p ==> b == true`, and
/// `from` its converse.
#[derive(Clone, Copy)]
struct Decision {
    b: ExprId,
    p: ExprId,
    to: ExprId,
    from: ExprId,
}

/// The names a decision reads.
#[derive(Clone, Copy)]
struct Deciding {
    choose: Name,
    both: Name,
    any: Name,
    implies: Name,
    flip: Name,
    not: Name,
    and: Name,
    or: Name,
    on: Name,
    off: Name,
}

/// What a proposition `omega` reads states of two values: they are equal,
/// or `a.less(b)` answers `holds`, spelled as an equation or as the negation
/// of the opposite one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rel {
    Eq,
    Less { holds: bool, negated: bool },
}

/// A type's arithmetic: its `+`, `*` and numbers, each by the type's own
/// impl or its bound, and its universe.
#[derive(Clone, Copy)]
struct Ops {
    ty: ExprId,
    level: LevelId,
    add: ExprId,
    mul: ExprId,
    /// Its `-`, where it proves std/arith's `Ring`.
    sub: Option<ExprId>,
    literal: ExprId,
}

/// An operation of a type `ring` and `omega` read.
#[derive(Clone, Copy, PartialEq)]
enum Op {
    Plus,
    Minus,
    Times,
}

/// A value over the atoms: the `std.arith.Term` it is, or where it has a
/// difference the `Term` it adds, its `std.arith.Signed` and the `Term` it
/// takes away.
#[derive(Clone, Copy)]
struct Shape {
    up: ExprId,
    minus: Option<(ExprId, ExprId)>,
}

/// A side of an equation or an order, and the same sum as a row.
type Side = (Shape, Sum);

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

/// A parameter a constant takes by the bound of its type parameter `of`: the
/// `at`th of its parameters is that type's `member`, a member of the protocol
/// at the kernel path `protocol` or the proof of its theorem.
#[derive(Clone)]
pub struct Given {
    pub at: usize,
    pub of: usize,
    pub protocol: Name,
    pub member: Name,
}

/// What each constant takes by its bounds, and the constant each type has
/// for each protocol's member and theorem.
#[derive(Default)]
pub struct Dicts {
    pub takes: std::collections::HashMap<Name, Vec<Given>>,
    pub have: std::collections::HashMap<(Name, Name, Name), Name>,
    /// The types whose entries [`Dicts::read`] added, once it added the lists.
    read: Option<Vec<Name>>,
}

/// std/arith's theorems that `ring` and `omega` apply by name.
pub const APPLIED: [&str; 14] = [
    "ringOf",
    "differenceOf",
    "orderOf",
    "raisedOf",
    "loweredOf",
    "atMostOf",
    "atLeastOf",
    "nextOf",
    "beforeOf",
    "meetOf",
    "trueOf",
    "falseOf",
    "notTrueOf",
    "notFalseOf",
];

impl Dicts {
    /// What `ring` and `omega` read of these entries, which [`Dicts::read`]
    /// reads back: `takes` for each entry of a list, closed by `by` and the
    /// theorems that share it, then `type` and a `has` for each member and law
    /// that type gives.
    pub fn text(&self, st: &Store) -> String {
        let mut types = std::collections::BTreeMap::<_, Vec<String>>::new();
        for ((ty, p, m), n) in &self.have {
            let [ty, p, m, n] = [ty, p, m, n].map(|n| st.show_name(*n));
            let has = types.entry(ty).or_default();
            has.push(format!("has {p} {m} {n}\n"));
        }
        let mut lists: std::collections::BTreeMap<_, Vec<String>> = Default::default();
        for (n, gs) in &self.takes {
            let n = st.show_name(*n);
            let name = n.strip_prefix(vyrn_logic::ARITH);
            if !name.is_some_and(|m| APPLIED.contains(&m.trim_start_matches('.'))) {
                continue;
            }
            let mut list = String::new();
            for g in gs {
                let (p, m) = (st.show_name(g.protocol), st.show_name(g.member));
                list.push_str(&format!("takes {} {} {p} {m}\n", g.at, g.of));
            }
            lists.entry(list).or_default().push(n);
        }
        let mut out = String::new();
        for (list, mut names) in lists {
            names.sort();
            out.push_str(&format!("{list}by {}\n", names.join(" ")));
        }
        for (ty, mut has) in types {
            has.sort();
            out.push_str(&format!("type {ty}\n{}", has.concat()));
        }
        out
    }

    /// Adds the entries `text` holds that no earlier call added, those of a
    /// type only where `named` says a theorem names it: a program pays for no
    /// type it does not use. `None` where a line is none.
    pub fn read(&mut self, text: &str, st: &mut Store, named: impl Fn(Name) -> bool) -> Option<()> {
        let listed = self.read.is_some();
        let mut read = self.read.take().unwrap_or_default();
        let mut list: Vec<Given> = Vec::new();
        let mut of = None;
        for line in text.lines() {
            let mut ws = line.split(' ');
            let mut word = || ws.next();
            match word()? {
                "takes" | "by" if listed => {}
                "takes" => list.push(Given {
                    at: word()?.parse().ok()?,
                    of: word()?.parse().ok()?,
                    protocol: st.name(word()?),
                    member: st.name(word()?),
                }),
                "by" => {
                    for n in ws {
                        self.takes.insert(st.name(n), list.clone());
                    }
                    list.clear();
                }
                "type" => {
                    let ty = st.name(word()?);
                    of = Some(ty).filter(|ty| named(*ty) && !read.contains(ty));
                    read.extend(of);
                }
                "has" => {
                    let Some(ty) = of else { continue };
                    let key = (ty, st.name(word()?), st.name(word()?));
                    let n = st.name(word()?);
                    self.have.insert(key, n);
                }
                _ => return None,
            }
        }
        self.read = Some(read);
        Some(())
    }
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

    /// `t` with the arguments it states, and before them its types and what
    /// their bounds give. The arguments fix those, then `want`, the type of
    /// the whole; `None` where one stays open.
    fn applied(&mut self, g: &Goal, t: &Term, want: Option<ExprId>) -> Res<Option<ExprId>> {
        let (head, args) = match t {
            Term::App(f, args) => (&**f, &args[..]),
            _ => (t, &[][..]),
        };
        let (f, levels) = match head {
            Term::App(..) => match self.applied(g, head, None)? {
                Some(f) => (f, Vec::new()),
                None => return Ok(None),
            },
            // A constructor's name is read at the type wanted.
            _ => match want.filter(|w| *w != g.target) {
                Some(target) => {
                    let hyps = g.hyps.clone();
                    self.term(&Goal { hyps, target }, head)?
                }
                None => self.term(g, head)?,
            },
        };
        // Only a constant takes types before what it states.
        if args.is_empty() && !matches!(self.s.store().node(f), Expr::Const(..)) {
            return Ok(Some(f));
        }
        let ty = self.s.infer(f);
        let ty = self.kernel(g, ty)?;
        let (mut mv, mut concl) = self.open_pis(ty, usize::MAX);
        // A constructor's parameters are its type's, which its fields tell.
        let mut lead = match self.s.store().node(f) {
            Expr::Const(n, _) => match self.s.env().get(n).map(|c| &c.kind) {
                Some(Kind::Ctor { num_params, .. }) => *num_params as usize,
                _ => 0,
            },
            _ => 0,
        };
        while let Some(&x) = mv.get(lead) {
            let sort = self.s.local_type(x);
            let sort = self.s.whnf(sort);
            let sort = self.kernel(g, sort)?;
            let a_type = match self.s.store().node(sort) {
                Expr::Sort(l) => !self.s.store().level_is_zero(l),
                _ => false,
            };
            if !a_type
                && !taken(self.dicts, self.s.store(), f)
                    .iter()
                    .any(|t| t.at == lead)
            {
                break;
            }
            lead += 1;
        }
        if lead == 0 && args.is_empty() && levels.is_empty() {
            return Ok(Some(f));
        }
        // A claim a definition names takes what it stands for takes:
        // `h: a != b` a proof of `a == b`.
        while mv.len() < lead + args.len() {
            let t = self.s.whnf(concl);
            let t = self.kernel(g, t)?;
            let (more, t) = self.open_pis(t, usize::MAX);
            if more.is_empty() {
                let (takes, given) = (mv.len() - lead, args.len());
                let of = match head {
                    Term::Name(n) | Term::Hyp(n, _) | Term::Variant(n, _) | Term::Local(n, _) => {
                        format!("`{n}`")
                    }
                    Term::Const(n) => {
                        let n = self.s.store().show_name(*n);
                        format!("`{}`", n.rsplit('.').next().unwrap_or(&n))
                    }
                    _ => "the term".to_string(),
                };
                let s = if takes == 1 { "" } else { "s" };
                let why = format!("{of} takes {takes} argument{s} and is given {given}");
                return Err(self.fail(g, &why));
            }
            mv.extend(more);
            concl = t;
        }
        let k = lead + args.len();
        let rest = self.s.bind(true, &mv[k..], concl);
        mv.truncate(k);
        let mut m = self.metas(&mv, &levels);
        let mut whole = want;
        loop {
            let mut moved = false;
            for (i, a) in args.iter().enumerate() {
                let x = mv[lead + i];
                if m.get(x).is_some() {
                    continue;
                }
                let at = self.s.local_type(x);
                let at = m.subst(self.s.store(), at);
                let known = !mv.iter().any(|y| self.mentions(at, *y));
                let Some(v) = self.applied(g, a, known.then_some(at))? else {
                    continue;
                };
                let got = self.s.infer(v);
                let got = self.kernel(g, got)?;
                if !m.matches(self.s.store(), at, got) {
                    let same = known && {
                        let same = self.s.is_def_eq(at, got);
                        self.kernel(g, same)?
                    };
                    if !same {
                        let [at, got] = [at, got].map(|t| self.settle(t));
                        return Err(self.unfit(g, i + 1, at, got));
                    }
                }
                m.matches(self.s.store(), x, v);
                moved = true;
            }
            self.by_types(g, &mv, &mut m)?;
            if let Some(why) = self.give(g, f, &mv, &mut m) {
                return Err(self.fail(g, &why));
            }
            if m.solved() {
                let xs: Vec<ExprId> = mv.iter().filter_map(|x| m.get(*x)).collect();
                let f = m.subst(self.s.store(), f);
                return Ok(Some(self.s.store().apps(f, &xs)));
            }
            if moved {
                continue;
            }
            // The arguments tell no more, so the type of the whole does.
            let Some(want) = whole.take() else {
                return Ok(None);
            };
            m.matches(self.s.store(), rest, want);
        }
    }

    /// The refusal of the `n`th argument a term states, whose type is `got`
    /// where the term takes `at`.
    fn unfit(&mut self, g: &Goal, n: usize, at: ExprId, got: ExprId) -> Unsolved {
        let mut u = self.fail(g, "an argument a term states is of another type");
        u.unfit = Some((n, at, got));
        u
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
        let g = &Goal {
            hyps: g.hyps.clone(),
            target: betas(self.s.store(), g.target),
        };
        let (e, levels) = self.term(g, t)?;
        let ty = self.s.infer(e);
        let ty = self.kernel(g, ty)?;
        let (all, _) = self.open_pis(ty, usize::MAX);
        let mut tries: Vec<_> = (0..=all.len()).rev().map(|k| (ty, k)).collect();
        // A claim a definition names applies as what it stands for:
        // `h: a != b` as `a == b ==> False`.
        let (xs, concl) = self.open_pis(ty, usize::MAX);
        let t = self.s.whnf(concl);
        let t = self.kernel(g, t)?;
        let ty = self.s.bind(true, &xs, t);
        let (more, _) = self.open_pis(ty, usize::MAX);
        tries.extend((xs.len() + 1..=more.len()).rev().map(|k| (ty, k)));
        for (ty, k) in tries {
            let (mv, concl) = self.open_pis(ty, k);
            let mut m = self.metas(&mv, &levels);
            if !m.matches(self.s.store(), concl, g.target)
                && !self.pattern(&mut m, &mv, concl, g.target)
            {
                continue;
            }
            let concl = m.subst(self.s.store(), concl);
            let ok = self.s.is_def_eq(concl, g.target);
            if !self.kernel(g, ok)? {
                continue;
            }
            self.give(g, e, &mv, &mut m);
            if mv.iter().any(|x| m.get(*x).is_none()) {
                self.by_types(g, &mv, &mut m)?;
            }
            if let Some(why) = self.give(g, e, &mv, &mut m) {
                return Err(self.fail(g, &why));
            }
            // A premise that names an argument the conclusion leaves unknown
            // fixes it by the hypothesis it matches: `apply extendedSnoc`
            // with `h: extended(d, t, xs, v)`. What a bound gives is no such
            // premise: another law of its shape would fix the wrong member.
            let dicts = self.dicts;
            let takes = taken(dicts, self.s.store(), e);
            // The claims come first: `xs: List<T>` alone would take `T` from
            // the first list among the hypotheses.
            let order = [true, false]
                .into_iter()
                .flat_map(|c| (0..mv.len()).map(move |i| (c, i)));
            for (claims, i) in order {
                let x = mv[i];
                let given = takes.iter().any(|t| t.at == i);
                if given || m.get(x).is_some() {
                    continue;
                }
                let stated = self.s.local_type(x);
                let want = m.subst(self.s.store(), stated);
                if !mv
                    .iter()
                    .any(|y| m.get(*y).is_none() && *y != x && self.mentions(want, *y))
                {
                    continue;
                }
                let sort = self.sort_of(g, stated)?;
                if self.s.store().level_is_zero(sort) != claims {
                    continue;
                }
                for &(_, hx) in &g.hyps {
                    let t = self.s.infer(hx);
                    let t = self.kernel(g, t)?;
                    let mut tried = m.clone();
                    if !tried.matches(self.s.store(), want, t) {
                        continue;
                    }
                    if !takes.is_empty() {
                        self.by_types(g, &mv, &mut tried)?;
                        // A type without the impl a bound asks is no match.
                        if self.give(g, e, &mv, &mut tried).is_some() {
                            continue;
                        }
                    }
                    m = tried;
                    break;
                }
            }
            // An argument the conclusion leaves unknown is the hypothesis of
            // its type.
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
                            // A type found now gives its members, before one
                            // of them is taken for another of its type.
                            if let Some(why) = self.give(g, e, &mv, &mut m) {
                                return Err(self.fail(g, &why));
                            }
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

    /// Whether `concl` is a function of `mv` with no value yet, applied to
    /// distinct locals: it is then `t` read as a function of them, the one
    /// answer there is (Miller's patterns), and `m` takes it. So an induction
    /// hypothesis over every claim `p`, `p(r)`, closes a goal that names `r`.
    fn pattern(&mut self, m: &mut Metas, mv: &[ExprId], concl: ExprId, t: ExprId) -> bool {
        let (f, args) = self.s.store().spine(concl);
        let local = |s: &Store, x| matches!(s.node(x), Expr::FVar(_)) && !mv.contains(&x);
        let distinct = (args.iter().enumerate())
            .all(|(i, x)| local(self.s.store(), *x) && !args[..i].contains(x));
        if args.is_empty() || !distinct || !mv.contains(&f) || m.get(f).is_some() {
            return false;
        }
        let v = self.s.bind(false, &args, t);
        m.matches(self.s.store(), f, v)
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

    /// Fills what the types of the known arguments of `mv` name: a value for
    /// `r: fn(V, V) -> Bool` fixes `V` by its type, and `V` its universe.
    fn by_types(&mut self, g: &Goal, mv: &[ExprId], m: &mut Metas) -> Res<()> {
        for _ in 0..2 {
            for &y in mv {
                let Some(v) = m.get(y) else {
                    continue;
                };
                let want = self.s.local_type(y);
                let want = m.subst(self.s.store(), want);
                let got = self.s.infer(v);
                let got = self.kernel(g, got)?;
                let mut tried = m.clone();
                if tried.matches(self.s.store(), want, got) {
                    *m = tried;
                }
            }
        }
        Ok(())
    }

    /// Fills the parameters `f` takes by its bounds, of `mv`, its opened
    /// parameters, where `m` knows their types: a type's own constant, or the
    /// hypothesis a type parameter's bound gave. Answers why the first one no
    /// impl gives stays open.
    fn give(&mut self, g: &Goal, f: ExprId, mv: &[ExprId], m: &mut Metas) -> Option<String> {
        let mut missing = None;
        let dicts = self.dicts;
        for t in taken(dicts, self.s.store(), f) {
            let (Some(&x), Some(ty)) = (mv.get(t.at), mv.get(t.of).and_then(|x| m.get(*x))) else {
                continue;
            };
            if m.get(x).is_some() {
                continue;
            }
            let v = self.member(g, ty, t.protocol, t.member);
            match self.s.store().head_const(ty) {
                Some((tn, _)) => {
                    if v.is_none() && missing.is_none() {
                        let ty = self.s.store().show_name(tn);
                        let ty = ty.rsplit('.').next().unwrap_or(&ty);
                        let st = self.s.store();
                        let (of, m) = (st.show_name(t.protocol), st.show_name(t.member));
                        let of = of.rsplit('.').next().unwrap_or(&of);
                        missing = Some(format!(
                            "no impl gives `{ty}` the `{of}.{m}` a bound of the theorem needs"
                        ));
                    }
                }
                None => {}
            }
            if let Some(v) = v {
                m.matches(self.s.store(), x, v);
            }
        }
        missing
    }

    /// `ty`'s `member` of `protocol`, or its proof of that theorem: a type's
    /// own constant, or the hypothesis a type parameter's bound gave.
    fn member(&mut self, g: &Goal, ty: ExprId, protocol: Name, member: Name) -> Option<ExprId> {
        let dicts = self.dicts;
        match self.s.store().head_const(ty) {
            Some((tn, _)) => (dicts.have)
                .get(&(tn, protocol, member))
                .copied()
                .or_else(|| self.of_bool(tn, member))
                .map(|n| self.s.store().cnst(n, &[])),
            None => (g.hyps.iter().find(|(_, h)| *h == ty)).and_then(|(n, _)| {
                let member = self.s.store().show_name(member);
                let own = format!("{n}.{member}");
                g.hyps.iter().find(|(h, _)| *h == own).map(|(_, h)| *h)
            }),
        }
    }

    /// `Bool`'s `==` and its laws, std/logic's, where `ty` is `Bool`.
    fn of_bool(&mut self, ty: Name, member: Name) -> Option<Name> {
        let st = self.s.store();
        if ty != st.name(BOOL) {
            return None;
        }
        let [reflexive, sound] = vyrn_logic::LAWS;
        let n = match st.show_name(member) {
            m if m == EQUALS => AGREE.to_string(),
            m if m == reflexive => format!("{AGREE}Reflexive"),
            m if m == sound => format!("{AGREE}Sound"),
            _ => return None,
        };
        let n = st.name(&n);
        self.s.env().get(n).is_some().then_some(n)
    }

    /// The parameter of `mv` whose bound `f` takes members of, and the types
    /// that have them; `None` where `f` takes none.
    fn candidates(&mut self, g: &Goal, f: ExprId, mv: &[ExprId]) -> Option<(ExprId, Vec<ExprId>)> {
        let dicts = self.dicts;
        let takes = taken(dicts, self.s.store(), f);
        let first = takes.first()?;
        let mine: Vec<&Given> = takes.iter().filter(|t| t.of == first.of).collect();
        let mut types: Vec<ExprId> = Vec::new();
        let hyps: Vec<ExprId> = g.hyps.iter().map(|(_, x)| *x).collect();
        for x in hyps {
            let has = |me: &mut Self, t: &Given| me.member(g, x, t.protocol, t.member).is_some();
            if self.s.store().head_const(x).is_none() && mine.iter().all(|t| has(self, t)) {
                types.push(x);
            }
        }
        let mut names: Vec<Name> = (dicts.have.keys())
            .filter(|(_, p, m)| *p == first.protocol && *m == first.member)
            .map(|(t, _, _)| *t)
            .filter(|t| {
                let has = |g: &&Given| dicts.have.contains_key(&(*t, g.protocol, g.member));
                mine.iter().all(has)
            })
            .collect();
        names.sort_by_key(|n| self.s.store().show_name(*n));
        types.extend(names.iter().map(|n| self.s.store().cnst(*n, &[])));
        Some((*mv.get(first.of)?, types))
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
        let r = st.name(REFL);
        let r = st.cnst(r, &[u]);
        Ok(Some(st.apps(r, &[ty, a])))
    }

    /// A proof of `p && q` where reflexivity closes each side, or each
    /// side's own conjunction: a value equals itself, field by field.
    fn both(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
        let and = self.s.store().name(AND);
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
        let intro = self.cnst(AND_INTRO, &[]);
        Ok(Some(self.s.store().apps(intro, &[p, q, hp, hq])))
    }

    /// A proof of `a == b ==> p` where `a` and `b` are values of different
    /// constructors: no value is both, so the premise refutes itself. The
    /// proof carries `True` along the premise through the function that is
    /// `True` at `a`'s constructor and `p` at every other.
    fn absurd(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
        // `a != b` is `Not (a == b)`, the implication to `False`.
        let not = self.s.store().name(NOT);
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
        let not = self.s.store().name(NOT);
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
                let rec = self.cnst(FALSE_REC, &[zero]);
                let f = self.cnst(FALSE, &[]);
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
                let rec = self.cnst(FALSE_REC, &[zero]);
                let f = self.cnst(FALSE, &[]);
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
                    (Some(c), Some(d)) => may_differ(c, d) || apart(env, a, b),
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
        let not = st.name(NOT);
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
        let rec = self.cnst(FALSE_REC, &[zero]);
        let f = self.cnst(FALSE, &[]);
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
            // Values of one constructor differ where a field does.
            let a = self.s.whnf(a);
            let a = self.kernel(g, a)?;
            let b = self.s.whnf(b);
            let b = self.kernel(g, b)?;
            if !apart(self.s.env(), a, b) {
                return Ok(None);
            }
            let eq = self.s.env().eq();
            let st = self.s.store();
            let eq = st.cnst(eq, &[u]);
            let dom = st.apps(eq, &[ty, a, b]);
            for (t, e) in self.field_eqs(g, dom, h)?.into_iter().flatten() {
                if let Some(proof) = self.refuted(g, t, e, p)? {
                    return Ok(Some(proof));
                }
            }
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
        let truth = self.cnst(TRUE, &[]);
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
        let symm = st.name(EQ_SYMM);
        let symm = st.cnst(symm, &[u]);
        let back = st.apps(symm, &[ty, a, b, h]);
        let congr = st.name(CONGR);
        let congr = st.cnst(congr, &[u, zero]);
        let congr = st.apps(congr, &[ty, prop, b, a, d, back]);
        let intro = st.name(TRUE_INTRO);
        let intro = st.cnst(intro, &[]);
        let mpr = st.name(EQ_MPR);
        let mpr = st.cnst(mpr, &[]);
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
            let sort = self.sort_of(g, fty)?;
            let v = self.type_level(g, fty)?;
            let st = self.s.store();
            let mut levels = ils.clone();
            levels.insert(0, sort);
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
            let congr = st.name(CONGR);
            let congr = st.cnst(congr, &[u, v]);
            let proof = st.apps(congr, &[ty, fty, a, b, read, h]);
            let eq = self.s.env().eq();
            let st = self.s.store();
            let eq = st.cnst(eq, &[v]);
            let stated = st.apps(eq, &[fty, ai, bi]);
            // The proof's own type reads the field through `read`; `Eq.mpr`
            // by reflexivity states it as `ai == bi`, which it reduces to.
            let zero = st.zero();
            let prop = st.sort(zero);
            let read_ty = self.s.infer(proof);
            let read_ty = self.kernel(g, read_ty)?;
            let st = self.s.store();
            let refl = st.name(REFL);
            let refl = st.cnst(refl, &[zero]);
            let refl = st.apps(refl, &[prop, stated]);
            let mpr = st.name(EQ_MPR);
            let mpr = st.cnst(mpr, &[]);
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
        let v = self.type_level(g, fty)?;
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
        let congr = st.name(CONGR);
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

    /// The level `u` of the type `ty : Type u`, which `Equal` takes.
    fn type_level(&mut self, g: &Goal, ty: ExprId) -> Res<LevelId> {
        let l = self.sort_of(g, ty)?;
        let u = self.s.store().level_below(l);
        u.ok_or_else(|| self.fail(g, "an equation between two proofs"))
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
        // An equation under a bound names its operators by the bound, so the
        // type comes first: each that satisfies the bound, in turn.
        let found = match self.candidates(g, e, &mv) {
            Some((of, types)) => {
                let mut hit = None;
                for ty in types {
                    let mut tried = m.clone();
                    if !tried.matches(self.s.store(), of, ty) {
                        continue;
                    }
                    self.give(g, e, &mv, &mut tried);
                    if let Some(found) = self.find(target, l, &mut tried) {
                        m = tried;
                        hit = Some(found);
                        break;
                    }
                }
                hit
            }
            None => self.find(target, l, &mut m),
        };
        let Some(found) = found else {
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
            self.by_types(g, &mv, &mut m)?;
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
        let u = self.type_level(g, ty)?;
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
        let zero = st.zero();
        let prop = st.sort(zero);
        let congr = st.name(CONGR);
        let congr = st.cnst(congr, &[u, zero]);
        let congr = st.apps(congr, &[ty, prop, found, r, motive, proof]);
        let mpr = st.name(EQ_MPR);
        let mpr = st.cnst(mpr, &[]);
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
                    let and = self.s.store().name(AND);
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
        let mut heads = Vec::new();
        let mut target = g.target;
        let start = target;
        for _ in 0..64 {
            let before = target;
            for &f in &defs {
                target = self.unfold(g, target, f)?;
            }
            target = self.project(target);
            target = self.settle(target);
            while let Some((next, head)) = self.decided(g, target, &facts)? {
                heads.push(head);
                target = next;
            }
            target = self.settle(target);
            // A definition's `Bool` result may decide a claim.
            while let Some((next, head)) = match defs.is_empty() {
                true => None,
                false => self.claimed(g, target)?,
            } {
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
    /// its branch, or the first such condition a `Bool` holds, replaced by
    /// its value: a condition `a == a`, or one a fact of `simp`'s or a
    /// hypothesis states, is true (`if_pos`, `decide_eq_true`), and one
    /// whose negation one states is false. The next target and the head that proves `t` from it.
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

    fn deciding(&mut self) -> Deciding {
        *self.deciding.get_or_insert_with(|| {
            let st = self.s.store();
            let names = [CHOOSE, BOTH, ANY, IMPLIES, FLIP];
            let [choose, both, any, implies, flip] = names.map(|n| st.name(n));
            let names = [NOT, AND, OR, ON, OFF];
            let [not, and, or, on, off] = names.map(|n| st.name(n));
            Deciding {
                choose,
                both,
                any,
                implies,
                flip,
                not,
                and,
                or,
                on,
                off,
            }
        })
    }

    /// std/logic's theorem `name`, which takes no type, applied to `args`.
    fn lemma(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        let c = self.cnst(&format!("{}.{name}", vyrn_logic::LOGIC), &[]);
        self.s.store().apps(c, args)
    }

    /// The constant `n`, which takes no type.
    fn bit(&mut self, n: Name) -> ExprId {
        self.s.store().cnst(n, &[])
    }

    /// `b == true` or `b == false`, by the constant `n`.
    fn answers(&mut self, b: ExprId, n: Name) -> ExprId {
        let eq = self.s.env().eq();
        let (bit, boolean) = (self.bit(n), self.cnst(BOOL, &[]));
        let st = self.s.store();
        let zero = st.zero();
        let eq = st.cnst(eq, &[zero]);
        st.apps(eq, &[boolean, b, bit])
    }

    /// The claim `b == true`, which `b` decides as it is.
    fn plain(&mut self, b: ExprId) -> Decision {
        let on = self.deciding().on;
        let p = self.answers(b, on);
        let st = self.s.store();
        let h = st.bvar(0);
        let same = st.lam(p, h);
        Decision {
            b,
            p,
            to: same,
            from: same,
        }
    }

    /// The claim `b == false`, which `!b` decides.
    fn failing(&mut self, b: ExprId) -> Decision {
        let k = self.deciding();
        let flip = self.bit(k.flip);
        Decision {
            b: self.s.store().app(flip, b),
            p: self.answers(b, k.off),
            to: self.lemma("falseTo", &[b]),
            from: self.lemma("falseFrom", &[b]),
        }
    }

    /// `T.eq(a, b)`, `a == b` for the type `ty` whose laws the program
    /// proves, and what makes one the decision of the other.
    fn equation(&mut self, g: &Goal, ty: ExprId, a: ExprId, b: ExprId) -> Option<Decision> {
        let st = self.s.store();
        let (eq, member) = (st.name("Eq"), st.name(EQUALS));
        let of = st.name(vyrn_logic::LAWFUL_EQ);
        let laws = vyrn_logic::LAWS.map(|l| st.name(l));
        let f = self.member(g, ty, eq, member)?;
        let reflexive = self.member(g, ty, of, laws[0])?;
        let sound = self.member(g, ty, of, laws[1])?;
        // A claim's equation is of the type the model has.
        let model = self.s.whnf(ty).ok()?;
        let below = self.type_level(g, model).ok()?;
        let eq = self.s.env().eq();
        let to = self.cnst(&format!("{}.equalTo", vyrn_logic::LOGIC), &[below]);
        let st = self.s.store();
        let eq = st.cnst(eq, &[below]);
        let refl = st.app(reflexive, b);
        Some(Decision {
            b: st.apps(f, &[a, b]),
            p: st.apps(eq, &[model, a, b]),
            to: st.apps(to, &[model, f, a, b, refl]),
            from: st.apps(sound, &[a, b]),
        })
    }

    /// The decision of the proposition `p`: an equation's by its type's
    /// `==`, a connective's by its operands', and a `Bool`'s by itself.
    /// `decide` evaluates it, and `cases` splits on it.
    fn decision(&mut self, g: &Goal, p: ExprId) -> Option<Decision> {
        let k = self.deciding();
        if let Some((_, ty, a, b)) = self.eq_sides(p) {
            for (bit, holds) in [(k.on, true), (k.off, false)] {
                if self.bit(bit) == b {
                    return match holds {
                        true => Some(self.plain(a)),
                        false => Some(self.failing(a)),
                    };
                }
            }
            let known = self.equation(g, ty, a, b);
            return known.or_else(|| {
                let own = self.s.infer(a).ok()?;
                self.equation(g, own, a, b)
            });
        }
        let st = self.s.store();
        if let Some([q]) = applied::<1>(st, p, k.not) {
            let d = self.decision(g, q)?;
            return Some(self.opposite(d));
        }
        for (head, or) in [(k.and, false), (k.or, true)] {
            if let Some([q, r]) = applied::<2>(self.s.store(), p, head) {
                let (q, r) = (self.decision(g, q)?, self.decision(g, r)?);
                return Some(self.either_or_both(q, r, or));
            }
        }
        match self.s.store().node(p) {
            Expr::Pi(q, r) if self.s.store().bvars(r) == 0 => {
                let (q, r) = (self.decision(g, q)?, self.decision(g, r)?);
                Some(self.implied(q, r))
            }
            _ => None,
        }
    }

    /// `!d` as the decision of the claim that `d`'s fails.
    fn opposite(&mut self, d: Decision) -> Decision {
        let k = self.deciding();
        let (flip, not) = (self.bit(k.flip), self.bit(k.not));
        Decision {
            b: self.s.store().app(flip, d.b),
            p: self.s.store().app(not, d.p),
            to: self.lemma("notTo", &[d.b, d.p, d.from]),
            from: self.lemma("notFrom", &[d.b, d.p, d.to]),
        }
    }

    /// The decision of `q || r` where `or`, else of `q && r`.
    fn either_or_both(&mut self, q: Decision, r: Decision, or: bool) -> Decision {
        let k = self.deciding();
        let (f, by, head) = match or {
            true => (k.any, ["orTo", "orFrom"], k.or),
            false => (k.both, ["andTo", "andFrom"], k.and),
        };
        let (f, head) = (self.bit(f), self.bit(head));
        Decision {
            b: self.s.store().apps(f, &[q.b, r.b]),
            p: self.s.store().apps(head, &[q.p, r.p]),
            to: self.lemma(by[0], &[q.b, r.b, q.p, r.p, q.to, r.to]),
            from: self.lemma(by[1], &[q.b, r.b, q.p, r.p, q.from, r.from]),
        }
    }

    /// The decision of `q ==> r`.
    fn implied(&mut self, q: Decision, r: Decision) -> Decision {
        let implies = self.deciding().implies;
        let implies = self.bit(implies);
        Decision {
            b: self.s.store().apps(implies, &[q.b, r.b]),
            p: self.s.store().pi(q.p, r.p),
            to: self.lemma("impliesTo", &[q.b, r.b, q.p, r.p, q.from, r.to]),
            from: self.lemma("impliesFrom", &[q.b, r.b, q.p, r.p, q.to, r.from]),
        }
    }

    /// Whether the `Bool` `b` is a connective of others.
    fn connects(&mut self, b: ExprId) -> bool {
        let k = self.deciding();
        let st = self.s.store();
        applied::<1>(st, b, k.flip).is_some()
            || [k.both, k.any, k.implies]
                .into_iter()
                .any(|f| applied::<2>(st, b, f).is_some())
    }

    /// The claim the `Bool` `b` decides, read back from how it is built:
    /// `T.eq(a, b)` is `a == b`, a connective its operands' claims joined,
    /// and a `Bool` of no such shape its own `b == true`.
    fn reads(&mut self, g: &Goal, b: ExprId) -> Decision {
        let k = self.deciding();
        if let Some([c]) = applied::<1>(self.s.store(), b, k.flip) {
            // `a <= b` is `b.less(a) == false`, and `!c` is `!c`.
            if self.orders(g, c) {
                return self.failing(c);
            }
            let d = self.reads(g, c);
            return self.opposite(d);
        }
        for f in [k.both, k.any, k.implies] {
            if let Some([x, y]) = applied::<2>(self.s.store(), b, f) {
                let (q, r) = (self.reads(g, x), self.reads(g, y));
                return match f == k.implies {
                    true => self.implied(q, r),
                    false => self.either_or_both(q, r, f == k.any),
                };
            }
        }
        self.compared(g, b).unwrap_or_else(|| self.plain(b))
    }

    /// Whether `b` is a call of a type's `<`, by the member's name.
    fn orders(&mut self, g: &Goal, b: ExprId) -> bool {
        let st = self.s.store();
        let (f, args) = st.spine(b);
        if args.len() != 2 {
            return false;
        }
        let name = match st.head_const(f) {
            Some((n, _)) => st.show_name(n),
            None => match g.hyps.iter().find(|(_, x)| *x == f) {
                Some((n, _)) => n.clone(),
                None => return false,
            },
        };
        name.ends_with(".less")
    }

    /// [`Prover::equation`] where `b` is a call of a type's `==`.
    fn compared(&mut self, g: &Goal, b: ExprId) -> Option<Decision> {
        let st = self.s.store();
        let Expr::App(f, y) = st.node(b) else {
            return None;
        };
        let Expr::App(f, x) = st.node(f) else {
            return None;
        };
        if !matches!(st.node(f), Expr::Const(..) | Expr::FVar(_)) {
            return None;
        }
        let ty = self.s.infer(f).ok()?;
        let Expr::Pi(ty, _) = self.s.store().node(ty) else {
            return None;
        };
        // Only a type's `==` takes two of a type and is its member.
        let st = self.s.store();
        let (eq, member) = (st.name("Eq"), st.name(EQUALS));
        if self.member(g, ty, eq, member) != Some(f) {
            return None;
        }
        self.equation(g, ty, x, y)
    }

    /// What the claim the `Bool` `c` decides is, by reflexivity or by a
    /// proof of it or of its negation among `hyps`, and the proof that `c`
    /// is that.
    fn value(
        &mut self,
        g: &Goal,
        c: ExprId,
        hyps: &[(ExprId, ExprId)],
    ) -> Res<Option<(bool, ExprId)>> {
        let k = self.deciding();
        let d = self.reads(g, c);
        let holds = |me: &mut Self, h: ExprId| {
            let to = me.s.store().app(d.to, h);
            Some((true, me.beta(to)))
        };
        let stated = |p: ExprId| hyps.iter().find(|(_, ty)| *ty == p).map(|(x, _)| *x);
        let sides = self.eq_sides(d.p);
        if let Some((u, ty, a, b)) = sides {
            if a == b {
                let r = self.cnst(REFL, &[u]);
                let r = self.s.store().apps(r, &[ty, a]);
                return Ok(holds(self, r));
            }
        }
        if let Some(x) = stated(d.p) {
            return Ok(holds(self, x));
        }
        // An atom's `c == false` is its negation, and `c != false` it.
        if d.to == d.from {
            let off = self.answers(c, k.off);
            if let Some(x) = stated(off) {
                return Ok(Some((false, x)));
            }
        }
        let not = self.cnst(NOT, &[]);
        let fails = self.s.store().app(not, d.p);
        if let Some(x) = stated(fails) {
            return Ok(Some((false, self.lemma("offOf", &[c, d.p, d.from, x]))));
        }
        // An equation's hypothesis may state it either way round.
        let Some((u, ty, a, b)) = sides else {
            return Ok(None);
        };
        let eq = self.s.env().eq();
        let st = self.s.store();
        let eq = st.cnst(eq, &[u]);
        let turned = st.apps(eq, &[ty, b, a]);
        let unturned = st.app(not, turned);
        if let Some(x) = stated(turned) {
            let symm = self.cnst(EQ_SYMM, &[u]);
            let x = self.s.store().apps(symm, &[ty, b, a, x]);
            return Ok(holds(self, x));
        }
        Ok(stated(unturned).map(|x| {
            let symm = self.cnst(NE_SYMM, &[u]);
            let x = self.s.store().apps(symm, &[ty, b, a, x]);
            (false, self.lemma("offOf", &[c, d.p, d.from, x]))
        }))
    }

    /// The first `b == true` in `t` whose `b` decides another claim,
    /// replaced by that claim: `a.eq(b) == true` is `a == b`.
    fn claimed(&mut self, g: &Goal, t: ExprId) -> Res<Option<(ExprId, ExprId)>> {
        let on = self.deciding().on;
        let on = self.bit(on);
        let mut todo = std::mem::take(&mut self.walk);
        todo.clear();
        todo.push(t);
        let mut found = None;
        while let Some(e) = todo.pop() {
            let env = self.s.env();
            let st = &env.store;
            if st.bvars(e) == 0 {
                if let Some((b, _)) = eq_parts(st, env.eq(), e).filter(|(_, r)| *r == on) {
                    let d = self.reads(g, b);
                    if d.to != d.from {
                        found = Some((e, d));
                        break;
                    }
                }
            }
            match self.s.store().node(e) {
                Expr::App(a, b) | Expr::Pi(a, b) => todo.extend([b, a]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        self.walk = todo;
        let Some((e, d)) = found else {
            return Ok(None);
        };
        let same = self.cnst(EXTENSIONAL, &[]);
        let st = self.s.store();
        let same = st.apps(same, &[e, d.p, d.from, d.to]);
        let zero = st.zero();
        let prop = st.sort(zero);
        self.replace_by(g, t, e, d.p, prop, same).map(Some)
    }

    /// [`Prover::decided`] over the stack `todo`, which holds `t`.
    fn decide_first(
        &mut self,
        g: &Goal,
        t: ExprId,
        facts: &[(ExprId, ExprId)],
        todo: &mut Vec<ExprId>,
    ) -> Res<Option<(ExprId, ExprId)>> {
        // The hypotheses' types, read once the first `Bool` is found.
        let mut hyps: Vec<(ExprId, ExprId)> = Vec::new();
        let mut read = false;
        let k = self.deciding();
        let boolean = self.cnst(BOOL, &[]);
        while let Some(e) = todo.pop() {
            let st = self.s.store();
            if st.bvars(e) > 0 {
                continue;
            }
            // An `if`, or a `Bool` that decides a claim of another form.
            let branches = applied::<4>(st, e, k.choose);
            let decides = branches.is_none() && (self.connects(e) || self.compared(g, e).is_some());
            if (branches.is_some() || decides) && !read {
                read = true;
                hyps.extend_from_slice(facts);
                for (_, x) in &g.hyps {
                    let ty = self.s.infer(*x);
                    hyps.push((*x, self.kernel(g, ty)?));
                }
            }
            if let Some([alpha, c, yes, no]) = branches {
                if let Some((holds, why)) = self.value(g, c, &hyps)? {
                    let (branch, by) = self.branch(g, [alpha, c, yes, no], holds, why)?;
                    return self.replace_by(g, t, e, branch, alpha, by).map(Some);
                }
            }
            if decides {
                if let Some((holds, why)) = self.value(g, e, &hyps)? {
                    let bit = self.bit(if holds { k.on } else { k.off });
                    return self.replace_by(g, t, e, bit, boolean, why).map(Some);
                }
            }
            match self.s.store().node(e) {
                Expr::App(a, b) | Expr::Pi(a, b) => todo.extend([b, a]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        Ok(None)
    }

    /// The branch `if c { yes } else { no }` of type `alpha` is where `c` is
    /// `holds`, by `why`, and the proof that it is.
    fn branch(
        &mut self,
        g: &Goal,
        [alpha, c, yes, no]: [ExprId; 4],
        holds: bool,
        why: ExprId,
    ) -> Res<(ExprId, ExprId)> {
        let u = self.type_level(g, alpha)?;
        let (rule, branch) = if holds {
            ("ifTrue", yes)
        } else {
            ("ifFalse", no)
        };
        let rule = self.cnst(&format!("{}.{rule}", vyrn_logic::LOGIC), &[u]);
        let by = self.s.store().apps(rule, &[alpha, c, yes, no, why]);
        Ok((branch, by))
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

    /// `t` with each `if` on `true` or `false`, or on a comparison of two
    /// constructors that take nothing, replaced by its branch, and each
    /// connective whose first operand is `true` or `false` by what that
    /// leaves: the kernel computes them.
    fn settle(&mut self, t: ExprId) -> ExprId {
        let k = self.deciding();
        let (on, off) = (self.bit(k.on), self.bit(k.off));
        let mut found: Vec<(ExprId, ExprId, [ExprId; 2])> = Vec::new();
        let mut todo = std::mem::take(&mut self.walk);
        todo.clear();
        todo.push(t);
        let env = self.s.env();
        while let Some(e) = todo.pop() {
            let st = &env.store;
            let chosen = match applied::<4>(st, e, k.choose) {
                Some([_, c, yes, no]) => Some((c, [yes, no])),
                None => {
                    let joined = [(k.both, false), (k.any, true), (k.implies, false)];
                    let joined = joined.into_iter().find_map(|(f, any)| {
                        let [c, x] = applied::<2>(st, e, f)?;
                        let rest = if f == k.both { off } else { on };
                        Some((c, if any { [on, x] } else { [x, rest] }))
                    });
                    joined.or_else(|| Some((applied::<1>(st, e, k.flip)?[0], [off, on])))
                }
            };
            if let Some((c, branches)) = chosen {
                let bare = |x: &ExprId| match st.node(*x) {
                    Expr::Const(n, _) => {
                        matches!(env.get(n).map(|c| &c.kind), Some(Kind::Ctor { .. }))
                    }
                    _ => false,
                };
                let (_, args) = st.spine(c);
                if bare(&c) || args.len() == 2 && args.iter().all(bare) {
                    found.push((e, c, branches));
                    continue;
                }
            }
            match st.node(e) {
                Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => todo.extend([a, b]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        self.walk = todo;
        if found.is_empty() {
            return t;
        }
        let mut map = Vec::new();
        for (e, c, [yes, no]) in found {
            let Ok(v) = self.s.whnf(c) else { continue };
            if v == on || v == off {
                map.push((e, if v == on { yes } else { no }));
            }
        }
        (self.s.store()).replace(t, &mut |_, y, _| {
            map.iter().find(|(e, _)| *e == y).map(|(_, r)| *r)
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
    /// arguments; never a partial application inside a fuller one. An `f`
    /// that takes nothing is its own application.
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
            Expr::Const(n, _) if n == f => {
                let kind = self.s.env().get(f).map(|k| &k.kind);
                let value = match kind {
                    Some(Kind::Def { value, .. }) => Some(*value),
                    _ => None,
                };
                if value.is_some_and(|v| !matches!(self.s.store().node(v), Expr::Lam(..))) {
                    out.push(t);
                }
                Vec::new()
            }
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
        let moved = r != unfolded || args.is_empty();
        Ok((!stuck && moved && r != c).then_some(r))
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
        let ops = self.ops(g, ty, "ring")?;
        let mut atoms = Vec::new();
        let ra = self.reflect(g, a, ops, &mut atoms)?;
        let rb = self.reflect(g, b, ops, &mut atoms)?;
        let ctx = self.list(ops.level, ty, &atoms);
        let refl = self.is_true();
        let (theorem, [ra, rb]) = match self.crossed(&ra, &rb) {
            None => ("ringOf", [ra.up, rb.up]),
            Some((sides, _)) => ("differenceOf", sides),
        };
        let proof = self.about(g, theorem, ops, &[ctx, ra, rb, refl])?;
        if self.s.infer(proof).is_err() {
            return Err(self.fail(g, "the two sides have different normal forms"));
        }
        self.closes(h, g, proof, "ring")
    }

    /// Closes `g` by `proof`, which the tactic `by` built from its own
    /// reading of the goal.
    fn closes(&mut self, h: usize, g: &Goal, proof: ExprId, by: &str) -> Res<Vec<(usize, Goal)>> {
        let found = self.s.infer(proof);
        let found = self.kernel(g, found)?;
        let same = self.s.is_def_eq(found, g.target);
        match self.kernel(g, same)? {
            true => self.close(h, proof),
            false => {
                let why = format!("`{by}` reads the goal other than the kernel does");
                Err(self.fail(g, &why))
            }
        }
    }

    /// The arithmetic of `ty` the tactic `by` reads, where `ty` proves the
    /// laws it needs: std/arith's `Semiring` or `Ordered`.
    fn ops(&mut self, g: &Goal, ty: ExprId, by: &str) -> Res<Ops> {
        let mut op = |p: &str, m: &str| {
            let (p, m) = (self.s.store().name(p), self.s.store().name(m));
            self.member(g, ty, p, m)
        };
        let found = (op("Add", "add"), op("Mul", "mul"), op("FromNat", "fromNat"));
        let (protocol, law) = match by {
            "ring" => ("std.arith.Semiring", "sumSwap"),
            _ => ("std.arith.Ordered", "reach"),
        };
        let proved = op(protocol, law);
        let sub = op("Sub", "sub").filter(|_| op("std.arith.Ring", "undo").is_some());
        let sort = self.s.infer(ty).ok();
        let level = sort.and_then(|t| match self.s.store().node(t) {
            Expr::Sort(l) => match self.s.store().level_node(l) {
                Level::Succ(l) => Some(l),
                _ => None,
            },
            _ => None,
        });
        let ((Some(add), Some(mul), Some(literal)), Some(_), Some(level)) = (found, proved, level)
        else {
            let param = self.s.store().head_const(ty).is_none();
            let ty = self.type_name(g, ty);
            let protocol = protocol.rsplit('.').next().unwrap_or(protocol);
            let why = match param {
                true => format!("`{by}` needs the bound `{ty}: {protocol}`, std/arith's"),
                false => format!("`{by}` needs an impl of std/arith's `{protocol}` for `{ty}`"),
            };
            return Err(self.fail(g, &why));
        };
        Ok(Ops {
            ty,
            level,
            add,
            mul,
            sub,
            literal,
        })
    }

    /// The written name of the type `ty`, a type parameter's included.
    fn type_name(&mut self, g: &Goal, ty: ExprId) -> String {
        let st = self.s.store();
        let shown = match st.head_const(ty) {
            Some((n, _)) => st.show_name(n),
            None => match g.hyps.iter().find(|(_, x)| *x == ty) {
                Some((n, _)) => n.to_string(),
                None => st.show(ty),
            },
        };
        shown.rsplit('.').next().unwrap_or(&shown).to_string()
    }

    /// std/arith's `name`, a theorem about any type with the laws, at the
    /// type of `ops`, applied to `args`.
    fn about(&mut self, g: &Goal, name: &str, ops: Ops, args: &[ExprId]) -> Res<ExprId> {
        let n = format!("{}.{name}", vyrn_logic::ARITH);
        let n = self.s.store().name(&n);
        let dicts = self.dicts;
        let takes = dicts.takes.get(&n).map_or(&[][..], |ts| ts);
        let c = self.s.store().cnst(n, &[ops.level]);
        let mut out = self.s.store().app(c, ops.ty);
        for at in 1..=takes.last().map_or(0, |t| t.at) {
            let taken = takes.iter().find(|t| t.at == at);
            let x = taken.and_then(|t| self.member(g, ops.ty, t.protocol, t.member));
            let Some(x) = x else {
                let ty = self.type_name(g, ops.ty);
                let law = taken.map_or(String::new(), |t| self.s.store().show_name(t.member));
                let why = match vyrn_logic::LAWS.contains(&&*law) || law == EQUALS {
                    true => format!("`{ty}` needs an impl of std/lawful's `LawfulEq`"),
                    false => format!("`{ty}` has no proved `{law}` to use here"),
                };
                return Err(self.fail(g, &why));
            };
            out = self.s.store().app(out, x);
        }
        Ok(self.s.store().apps(out, args))
    }

    /// std/arith's `name` applied to `args`.
    fn arith(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        let c = self.cnst(&format!("{}.{name}", vyrn_logic::ARITH), &[]);
        self.s.store().apps(c, args)
    }

    /// `Eq.refl b`, the proof a reflection theorem's check takes where `b`
    /// is `true`.
    fn is_true(&mut self) -> ExprId {
        let st = self.s.store();
        let zero = st.zero();
        let tt = self.cnst(ON, &[]);
        let bool_ty = self.cnst(BOOL, &[]);
        let refl = self.cnst(REFL, &[zero]);
        self.s.store().apps(refl, &[bool_ty, tt])
    }

    fn cnst(&mut self, name: &str, levels: &[LevelId]) -> ExprId {
        let st = self.s.store();
        let n = st.name(name);
        st.cnst(n, levels)
    }

    fn lit(&mut self, n: u128) -> ExprId {
        self.s.store().nat_lit(n.into())
    }

    /// The constructor `ctor` of std/arith's `Term`.
    fn part(&mut self, ctor: &str, args: &[ExprId]) -> ExprId {
        self.arith(&format!("Term.{ctor}"), args)
    }

    fn number(&mut self, n: u128) -> ExprId {
        let n = self.lit(n);
        self.part("Num", &[n])
    }

    /// The `Term` of `e`'s place among `atoms`, where it joins them, and the
    /// place.
    fn atom(&mut self, e: ExprId, atoms: &mut Vec<ExprId>) -> (ExprId, usize) {
        let i = match atoms.iter().position(|a| *a == e) {
            Some(i) => i,
            None => {
                atoms.push(e);
                atoms.len() - 1
            }
        };
        let n = self.lit(i as u128);
        (self.part("Atom", &[n]), i)
    }

    /// The number `e` is, where it is one of `ops`' type: written, or what
    /// the type makes of one, as `Int`'s constructor `OfNat` does.
    fn numeral(&mut self, e: ExprId, ops: Ops) -> Option<ExprId> {
        if matches!(self.s.store().node(e), Expr::Nat(_)) {
            return Some(e);
        }
        let (head, args) = self.s.store().spine(e);
        let &[n] = &args[..] else {
            return None;
        };
        if !matches!(self.s.store().node(n), Expr::Nat(_)) {
            return None;
        }
        if head == ops.literal {
            return Some(n);
        }
        let (c, _) = self.s.store().head_const(head)?;
        let made = matches!(
            self.s.env().get(c).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        );
        let number = self.s.store().app(ops.literal, n);
        (made && self.s.is_def_eq(e, number).unwrap_or(false)).then_some(n)
    }

    /// `s` as a `std.arith.Signed`, and the `Term` it takes away.
    fn signed(&mut self, s: &Shape) -> (ExprId, ExprId) {
        s.minus.unwrap_or_else(|| {
            let whole = self.arith("Signed.Whole", &[s.up]);
            (whole, self.number(0))
        })
    }

    /// Where `a` or `b` has a difference, both as `Signed`, and the two sums
    /// `std.arith.cross` moves a relation of them to.
    fn crossed(&mut self, a: &Shape, b: &Shape) -> Option<([ExprId; 2], [ExprId; 2])> {
        a.minus.or(b.minus)?;
        let ((sa, da), (sb, db)) = (self.signed(a), self.signed(b));
        let low = self.part("Plus", &[a.up, db]);
        let high = self.part("Plus", &[b.up, da]);
        Some(([sa, sb], [low, high]))
    }

    /// `e`, the operation `op` of `x` and `y`, as `std.arith.part` splits it.
    fn joins(&mut self, op: Op, e: ExprId, [x, y]: [Shape; 2], ops: Ops) -> Shape {
        let plain = x.minus.or(y.minus).is_none();
        let (ctor, signed) = match op {
            Op::Plus => ("Plus", "Signed.Total"),
            Op::Times => ("Times", "Signed.Product"),
            Op::Minus => ("Plus", "Signed.Minus"),
        };
        if plain && op != Op::Minus {
            let up = self.joined(ctor, e, [x.up, y.up], ops);
            return Shape { up, minus: None };
        }
        let ((sx, dx), (sy, dy)) = (self.signed(&x), self.signed(&y));
        let (up, down) = match op {
            Op::Plus => ([x.up, y.up], [dx, dy]),
            Op::Minus => ([x.up, dy], [dx, y.up]),
            Op::Times => {
                let mut times = |a, b| self.part("Times", &[a, b]);
                let up = [times(x.up, y.up), times(dx, dy)];
                (up, [times(x.up, dy), times(dx, y.up)])
            }
        };
        let (up, down) = (self.part("Plus", &up), self.part("Plus", &down));
        let signed = self.arith(signed, &[sx, sy]);
        Shape {
            up,
            minus: Some((signed, down)),
        }
    }

    /// The operation an application of `head` is.
    fn operation(ops: Ops, head: ExprId) -> Option<Op> {
        match head {
            h if h == ops.add => Some(Op::Plus),
            h if h == ops.mul => Some(Op::Times),
            h if Some(h) == ops.sub => Some(Op::Minus),
            _ => None,
        }
    }

    /// The `Term` of `e`, `ctor` of `sides`: one number where both are, and
    /// `e` computes to it. The kernel then compares two literals at once; with
    /// a local in the term's atoms it would add them one unit at a time.
    fn joined(&mut self, ctor: &str, e: ExprId, sides: [ExprId; 2], ops: Ops) -> ExprId {
        let num = self.arith("Term.Num", &[]);
        let value = |s: &mut Self, t: ExprId| {
            let st = s.s.store();
            let (head, args) = st.spine(t);
            match (head == num, args.first().map(|n| st.node(*n))) {
                (true, Some(Expr::Nat(i))) => Some(st.nat_value(i).clone()),
                _ => None,
            }
        };
        if let [Some(x), Some(y)] = sides.map(|t| value(self, t)) {
            let n = if ctor == "Plus" { x + y } else { x * y };
            let n = self.s.store().nat_lit(n);
            let number = self.s.store().app(ops.literal, n);
            if self.s.is_def_eq(number, e).unwrap_or(false) {
                return self.part("Num", &[n]);
            }
        }
        self.part(ctor, &sides)
    }

    /// `e` as a `std.arith.Term` over `atoms`. A constructor application
    /// that is definitionally `x + 1` or `0` reads as that.
    fn reflect(&mut self, g: &Goal, e: ExprId, ops: Ops, atoms: &mut Vec<ExprId>) -> Res<Shape> {
        let whole = |up| Shape { up, minus: None };
        let (head, args) = self.s.store().spine(e);
        if let (&[x, y], Some(op)) = (&args[..], Self::operation(ops, head)) {
            let x = self.reflect(g, x, ops, atoms)?;
            let y = self.reflect(g, y, ops, atoms)?;
            return Ok(self.joins(op, e, [x, y], ops));
        }
        if let Some(n) = self.numeral(e, ops) {
            return Ok(whole(self.part("Num", &[n])));
        }
        match self.peano(e, ops) {
            Some(None) => Ok(whole(self.number(0))),
            Some(Some(x)) => {
                let x = self.reflect(g, x, ops, atoms)?;
                let one = whole(self.number(1));
                Ok(self.joins(Op::Plus, e, [x, one], ops))
            }
            None => Ok(whole(self.atom(e, atoms).0)),
        }
    }

    /// `e` read as a numeral: `Some(None)` for a constructor application
    /// that is definitionally `0`, `Some(Some(x))` for one that is
    /// definitionally `x + 1`.
    fn peano(&mut self, e: ExprId, ops: Ops) -> Option<Option<ExprId>> {
        let [zero, one] = [0, 1].map(|n| {
            let n = self.lit(n);
            self.s.store().app(ops.literal, n)
        });
        let (head, args) = self.s.store().spine(e);
        let (n, _) = self.s.store().head_const(head)?;
        if !matches!(
            self.s.env().get(n).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        ) {
            return None;
        }
        if args.is_empty() && self.s.is_def_eq(e, zero).unwrap_or(false) {
            return Some(None);
        }
        let &[x] = &args[..] else {
            return None;
        };
        if self.s.infer(x).ok()? != ops.ty {
            return None;
        }
        let succ = self.s.store().apps(ops.add, &[x, one]);
        self.s
            .is_def_eq(e, succ)
            .unwrap_or(false)
            .then_some(Some(x))
    }

    /// `p` as a relation of two values of one type: an equation, or one of a
    /// type's `less`, each order's spelling, or the negation of one.
    fn relation(&mut self, g: &Goal, p: ExprId) -> Option<(Rel, ExprId, ExprId, ExprId)> {
        let not = self.s.store().name(NOT);
        let (negated, eq) = match applied::<1>(self.s.store(), p, not) {
            Some([q]) => (true, q),
            None => (false, p),
        };
        let (_, ty, l, r) = self.eq_sides(eq)?;
        let truth = [ON, OFF].map(|b| self.cnst(b, &[]));
        let st = self.s.store();
        let (head, args) = st.spine(l);
        if let (&[a, b], Some(i)) = (&args[..], truth.iter().position(|t| *t == r)) {
            let [ord, less] = ["Ord", "less"].map(|n| self.s.store().name(n));
            let of = self.s.infer(a).ok()?;
            if self.member(g, of, ord, less) == Some(head) {
                let holds = (i == 0) != negated;
                return Some((Rel::Less { holds, negated }, of, a, b));
            }
        }
        (!negated).then_some((Rel::Eq, ty, l, r))
    }

    fn omega(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((rel, ty, a, b)) = self.relation(g, g.target) else {
            return Err(self.fail(g, "`omega` needs an equation or an order"));
        };
        let ops = self.ops(g, ty, "omega")?;
        let mut atoms = Vec::new();
        // Each hypothesis that relates two values of `ty`, as orders `low <=
        // high`: the two sides and the proof of `less(high, low) == false`.
        let mut facts: Vec<(Side, Side, ExprId)> = Vec::new();
        for &(_, x) in &g.hyps {
            let t = self.s.local_type(x);
            let Some((r, _, l, rr)) = self.relation(g, t).filter(|f| f.1 == ty) else {
                continue;
            };
            let sl = self.linear(g, l, ops, &mut atoms)?;
            let sr = self.linear(g, rr, ops, &mut atoms)?;
            match r {
                Rel::Eq => {
                    let up = self.about(g, "atMostOf", ops, &[l, rr, x])?;
                    let down = self.about(g, "atLeastOf", ops, &[l, rr, x])?;
                    facts.push((sl.clone(), sr.clone(), up));
                    facts.push((sr, sl, down));
                }
                Rel::Less { holds, negated } => {
                    let v = self.less(t);
                    let x = match (negated, holds) {
                        (false, _) => x,
                        (true, true) => self.arith("trueOf", &[v, x]),
                        (true, false) => self.arith("falseOf", &[v, x]),
                    };
                    // `a < b` reads as `a + 1 <= b`.
                    facts.push(match holds {
                        true => {
                            let x = self.about(g, "nextOf", ops, &[l, rr, x])?;
                            (self.succ(g, sl)?, sr, x)
                        }
                        false => (sr, sl, x),
                    });
                }
            }
        }
        let sa = self.linear(g, a, ops, &mut atoms)?;
        let sb = self.linear(g, b, ops, &mut atoms)?;
        // A type with nothing below zero has that of each atom.
        let natural = ["std.arith.Natural", "floor"].map(|n| self.s.store().name(n));
        if let Some(floor) = self.member(g, ty, natural[0], natural[1]) {
            for (i, a) in atoms.iter().enumerate() {
                let i_lit = self.lit(i as u128);
                let whole = |up| Shape { up, minus: None };
                let atom = (whole(self.part("Atom", &[i_lit])), Sum::atom(i));
                let zero = (whole(self.number(0)), Sum::constant(0));
                facts.push((zero, atom, self.s.store().app(floor, *a)));
            }
        }
        let order =
            |s: &mut Self, low: &Side, high: &Side| s.order(g, ops, &atoms, &facts, low, high);
        let proof = match rel {
            Rel::Eq => {
                let up = order(self, &sa, &sb)?;
                let down = order(self, &sb, &sa)?;
                self.about(g, "meetOf", ops, &[a, b, up, down])?
            }
            Rel::Less { holds, negated } => {
                let p = match holds {
                    true => {
                        let next = self.succ(g, sa)?;
                        let p = order(self, &next, &sb)?;
                        self.about(g, "beforeOf", ops, &[a, b, p])?
                    }
                    false => order(self, &sb, &sa)?,
                };
                let v = self.less(g.target);
                match (negated, holds) {
                    (false, _) => p,
                    (true, true) => self.arith("notFalseOf", &[v, p]),
                    (true, false) => self.arith("notTrueOf", &[v, p]),
                }
            }
        };
        self.closes(h, g, proof, "omega")
    }

    /// The `less` an order, or its negation, is an equation of.
    fn less(&mut self, p: ExprId) -> ExprId {
        let not = self.s.store().name(NOT);
        let eq = match applied::<1>(self.s.store(), p, not) {
            Some([q]) => q,
            None => p,
        };
        self.eq_sides(eq).map_or(p, |(_, _, l, _)| l)
    }

    /// The proof that `low` is at most `high` over `atoms`, from `facts`, by
    /// std/arith's `orderOf` and the certificate the search finds.
    fn order(
        &mut self,
        g: &Goal,
        ops: Ops,
        atoms: &[ExprId],
        facts: &[(Side, Side, ExprId)],
        low: &Side,
        high: &Side,
    ) -> Res<ExprId> {
        let past = "`omega` meets a coefficient past 2^127";
        // The rows a certificate adds up: each fact's difference, and each
        // difference tightened.
        let mut rows: Vec<omega::Row> = Vec::new();
        for (l, h, _) in facts {
            rows.push(h.1.minus(&l.1).ok_or_else(|| self.fail(g, past))?);
        }
        let mut cuts = Vec::new();
        for i in 0..facts.len() {
            if let Some((t, d)) = omega::tighten(&rows[i]) {
                cuts.push((i, t.clone(), d));
                rows.push(t);
            }
        }
        // `low <= high` fails only where `low - high - 1 >= 0` holds. A
        // multiplier of 0 on it: the facts contradict each other.
        let negated = (low.1.minus(&high.1)).and_then(|r| {
            let c = r.c.checked_sub(1)?;
            Some(omega::Row { c, ..r })
        });
        rows.push(negated.ok_or_else(|| self.fail(g, past))?);
        let Some(why) = omega::refute(&rows) else {
            return Err(self.fail(g, "`omega` finds no linear proof"));
        };
        // The sum is a negative constant: the two sides of the weighted
        // facts differ by one more than `spare`.
        let sum = (rows.iter().zip(&why))
            .try_fold(0i128, |c, (r, k)| c.checked_add(r.c.checked_mul(*k)?))
            .ok_or_else(|| self.fail(g, past))?;
        // Each cut a certificate uses joins the facts at their front, and a
        // fact neither the sum nor a cut uses is left out.
        let used: Vec<_> = (cuts.iter())
            .zip(&why[facts.len()..])
            .filter(|(_, k)| **k > 0)
            .collect();
        let kept: Vec<usize> = (0..facts.len())
            .filter(|i| why[*i] > 0 || used.iter().any(|((j, ..), _)| j == i))
            .collect();
        let mut weights: Vec<i128> = used.iter().rev().map(|(_, k)| **k).collect();
        weights.extend(kept.iter().map(|i| why[*i]));
        let weights = self.weights(&weights);
        let times = self.lit(why[rows.len() - 1].unsigned_abs());
        let spare = self.lit((-1 - sum).unsigned_abs());
        let mut cert = self.arith("Cert.Sum", &[weights, times, spare]);
        for (n, ((i, t, d), _)) in used.iter().enumerate().rev() {
            // The fact `i`, past the `n` cuts before this one.
            let at = kept.iter().position(|k| k == i).unwrap_or(0);
            let mut only = vec![0; n + at + 1];
            only[n + at] = 1;
            let only = self.weights(&only);
            let rest = rows[*i].c - d * t.c;
            let (d, rest) = (self.lit(d.unsigned_abs()), self.lit(rest.unsigned_abs()));
            let (l, h) = (self.sum(t, -1), self.sum(t, 1));
            let none = self.lit(0);
            cert = self.arith("Cert.Cut", &[only, d, rest, l, h, none, cert]);
        }
        let mut list = self.arith("Facts.NoFacts", &[]);
        let zero = self.s.store().zero();
        let eq = self.cnst(EQ, &[zero]);
        let and = self.cnst(AND, &[]);
        let and_intro = self.cnst(AND_INTRO, &[]);
        let [boolean, tt] = [BOOL, ON].map(|n| self.cnst(n, &[]));
        // The conjunction of the facts, ending in `true == true`.
        let mut proof = self.is_true();
        let mut prop = self.s.store().apps(eq, &[boolean, tt, tt]);
        let ctx = self.list(ops.level, ops.ty, atoms);
        for (l, h, x) in kept.iter().rev().map(|i| &facts[*i]) {
            let (x, [l, h]) = match self.crossed(&l.0, &h.0) {
                None => (*x, [l.0.up, h.0.up]),
                Some(([a, b], sums)) => (self.about(g, "raisedOf", ops, &[ctx, a, b, *x])?, sums),
            };
            list = self.arith("Facts.Fact", &[l, h, list]);
            let p = self.s.infer(x);
            let p = self.kernel(g, p)?;
            proof = self.s.store().apps(and_intro, &[p, prop, x, proof]);
            prop = self.s.store().apps(and, &[p, prop]);
        }
        let refl = self.is_true();
        let crossed = self.crossed(&low.0, &high.0);
        let [l, h] = crossed.map_or([low.0.up, high.0.up], |c| c.1);
        let args = [ctx, l, h, cert, list, refl, proof];
        let mut proof = self.about(g, "orderOf", ops, &args)?;
        if let Some(([a, b], _)) = crossed {
            proof = self.about(g, "loweredOf", ops, &[ctx, a, b, proof])?;
        }
        match self.s.infer(proof) {
            Ok(_) => Ok(proof),
            Err(_) => Err(self.fail(g, "the kernel refuses the certificate `omega` found")),
        }
    }

    /// The part of `r` whose numbers have the sign `sign`, as a `Term`.
    fn sum(&mut self, r: &omega::Row, sign: i128) -> ExprId {
        let of = |k: i128| (k.signum() == sign).then(|| k.unsigned_abs());
        let mut out = self.number(of(r.c).unwrap_or(0));
        for (i, k) in r.ts.iter().enumerate() {
            if let Some(k) = of(*k) {
                let (k, i) = (self.number(k), self.lit(i as u128));
                let x = self.part("Atom", &[i]);
                let x = self.part("Times", &[k, x]);
                out = self.part("Plus", &[out, x]);
            }
        }
        out
    }

    /// `ks` as a `List` of `Nat`.
    fn weights(&mut self, ks: &[i128]) -> ExprId {
        let ks: Vec<ExprId> = ks.iter().map(|k| self.lit(k.unsigned_abs())).collect();
        let nat = self.cnst(vyrn_logic::NAT[0], &[]);
        let zero = self.s.store().zero();
        self.list(zero, nat, &ks)
    }

    /// `x + 1`.
    fn succ(&mut self, g: &Goal, (x, sum): Side) -> Res<Side> {
        let sum = sum.plus(&Sum::constant(1));
        let sum = sum.ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
        let one = self.number(1);
        let up = self.part("Plus", &[x.up, one]);
        let minus = x.minus.map(|(s, d)| {
            let (one, none) = (self.arith("Signed.Whole", &[one]), self.number(0));
            let signed = self.arith("Signed.Total", &[s, one]);
            (signed, self.part("Plus", &[d, none]))
        });
        Ok((Shape { up, minus }, sum))
    }

    /// `e` read linearly over `atoms`: a product needs a literal factor, and
    /// anything else is an atom.
    fn linear(&mut self, g: &Goal, e: ExprId, ops: Ops, atoms: &mut Vec<ExprId>) -> Res<Side> {
        let past = "`omega` meets a coefficient past 2^127";
        let whole = |up| Shape { up, minus: None };
        let (head, args) = self.s.store().spine(e);
        let small = |s: &mut Self, x: ExprId| -> Option<(ExprId, i128)> {
            let n = s.numeral(x, ops)?;
            let Expr::Nat(i) = s.s.store().node(n) else {
                return None;
            };
            match s.s.store().nat_value(i).to_u64_digits()[..] {
                [] => Some((n, 0)),
                [d] => Some((n, d.into())),
                _ => None,
            }
        };
        match (&args[..], Self::operation(ops, head)) {
            (&[x, y], Some(op @ (Op::Plus | Op::Minus))) => {
                let x = self.linear(g, x, ops, atoms)?;
                let y = self.linear(g, y, ops, atoms)?;
                let sum = match op {
                    Op::Minus => x.1.minus(&y.1).map(Sum),
                    _ => x.1.plus(&y.1),
                };
                let sum = sum.ok_or_else(|| self.fail(g, past))?;
                return Ok((self.joins(op, e, [x.0, y.0], ops), sum));
            }
            (&[x, y], Some(Op::Times)) => {
                for (k, x, left) in [(x, y, true), (y, x, false)] {
                    let Some((n, k)) = small(self, k) else {
                        continue;
                    };
                    let x = self.linear(g, x, ops, atoms)?;
                    let n = whole(self.part("Num", &[n]));
                    let sum = x.1.times(k).ok_or_else(|| self.fail(g, past))?;
                    let sides = if left { [n, x.0] } else { [x.0, n] };
                    return Ok((self.joins(Op::Times, e, sides, ops), sum));
                }
            }
            _ => {}
        }
        if let Some((n, k)) = small(self, e) {
            return Ok((whole(self.part("Num", &[n])), Sum::constant(k)));
        }
        match self.peano(e, ops) {
            Some(None) => Ok((whole(self.number(0)), Sum::constant(0))),
            Some(Some(x)) => {
                let x = self.linear(g, x, ops, atoms)?;
                self.succ(g, x)
            }
            None => {
                let (t, i) = self.atom(e, atoms);
                Ok((whole(t), Sum::atom(i)))
            }
        }
    }

    /// `items` as a std/logic `List` of `ty`, a type of the universe `z`.
    fn list(&mut self, z: LevelId, ty: ExprId, items: &[ExprId]) -> ExprId {
        let [nil, cons] =
            ["Nil", "Cons"].map(|c| self.cnst(&format!("{}.{c}", vyrn_logic::LIST), &[z]));
        let nil = self.s.store().app(nil, ty);
        (items.iter().rev()).fold(nil, |l, x| self.s.store().apps(cons, &[ty, *x, l]))
    }

    fn decide(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some(d) = self.decision(g, g.target) else {
            return Err(self.fail(g, "`decide` finds no decision for the proposition"));
        };
        let value = self.s.whnf(d.b);
        let value = self.kernel(g, value)?;
        let truth = [ON, OFF].map(|b| self.cnst(b, &[]));
        if value != truth[0] {
            let why = match value == truth[1] {
                true => "the kernel evaluates the proposition to false",
                false => "the kernel cannot evaluate the proposition",
            };
            return Err(self.fail(g, why));
        }
        let refl = self.is_true();
        let proof = self.s.store().app(d.from, refl);
        self.close(h, proof)
    }

    /// Splits on the proposition `p` by the `Bool` that decides it, each arm
    /// holding `p` or its negation. Each arm's goal takes the branch of each
    /// `if` on it.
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
        let Some(d) = self.decision(g, p) else {
            return Err(self.fail(g, "`cases` finds no decision for the proposition"));
        };
        if let Some(c) = cases.iter().find(|c| c.ctor != "true" && c.ctor != "false") {
            let why = format!(
                "`{}` is no case of a proposition: its cases are `true` and `false`",
                c.ctor
            );
            return Err(self.fail(g, &why));
        }
        let ites = self.ites(g, g.target, d);
        let not = self.cnst(NOT, &[]);
        let not_p = self.s.store().app(not, p);
        let mut opened = Vec::new();
        let mut arms = Vec::new();
        for (arm, holds) in [("true", p), ("false", not_p)] {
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
            for &(ite, args, c) in &ites {
                let why = match arm == "true" {
                    true => self.s.store().app(c.to, x),
                    false => self.lemma("offOf", &[c.b, c.p, c.from, x]),
                };
                let (r, eq) = self.branch(g, args, arm == "true", why)?;
                let (next, head) = self.replace_by(g, target, ite, r, args[0], eq)?;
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
        // Each arm reads its claim from what the `Bool` answers there.
        let k = self.deciding();
        let mut minors = Vec::new();
        for ((x, heads), bit) in arms.into_iter().zip([k.on, k.off]) {
            let at = self.answers(d.b, bit);
            let e = self.s.local(at);
            let claim = match bit == k.on {
                true => self.s.store().app(d.from, e),
                false => self.lemma("noneOf", &[d.b, d.p, d.to, e]),
            };
            minors.push((x, heads, e, claim));
        }
        let either = self.lemma("either", &[d.b, g.target]);
        self.fills[h] = Some((
            opened,
            Box::new(move |s, ps| {
                let arms: Vec<ExprId> = (minors.iter().zip(ps))
                    .map(|((x, heads, e, claim), p)| {
                        let proof =
                            (heads.iter().rev()).fold(*p, |q, head| s.store().app(*head, q));
                        let arm = s.bind(false, &[*x], proof);
                        let arm = s.store().app(arm, *claim);
                        s.bind(false, &[*e], arm)
                    })
                    .collect();
                s.store().apps(either, &arms)
            }),
        ));
        Ok(Vec::new())
    }

    /// Each distinct `if` in `t` whose condition decides `by`'s claim,
    /// outermost first, with its arguments and that decision.
    fn ites(&mut self, g: &Goal, t: ExprId, by: Decision) -> Vec<(ExprId, [ExprId; 4], Decision)> {
        let choose = self.deciding().choose;
        let mut found: Vec<(ExprId, [ExprId; 4])> = Vec::new();
        self.s.store().replace(t, &mut |s, y, _| {
            if s.bvars(y) == 0 {
                if let Some(args) = applied::<4>(s, y, choose) {
                    if !found.iter().any(|o| o.0 == y) {
                        found.push((y, args));
                    }
                }
            }
            None
        });
        (found.into_iter())
            .map(|(y, args)| match args[1] == by.b {
                true => (y, args, by),
                false => (y, args, self.reads(g, args[1])),
            })
            .filter(|(_, _, d)| d.p == by.p)
            .collect()
    }

    /// Splits the goal on the hypothesis `x` by the recursor of its type.
    ///
    /// Where that type is a family, as a proposition by its rules is, each
    /// index that is a local of its own becomes the rule's in each case, and
    /// a hypothesis that reads one is stated of the rule's too. Any other
    /// index is an equation the case holds: `Reach(a, Zero)` gives the rule
    /// `Next` the hypothesis `Succ(n) == Zero`.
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
            Some((p, Kind::Rec(r))) if r.num_motives == 1 => {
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
        levels.extend(&ilevels);
        let st = self.s.store();
        let rec = st.cnst(rec_name, &levels);
        let family = self.family(g, &iargs[..np], &iargs[np..], &rest, (xv, ind, &ilevels))?;
        let rest: Vec<(String, ExprId)> = (rest.into_iter())
            .filter(|h| !family.moved.contains(h) && !family.open.contains(&h.1))
            .collect();
        let motive = family.motive;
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
            let (mut xs, concl) = self.open_pis(minor, usize::MAX);
            let mut hyps = rest.clone();
            let mut named = case.names.iter();
            for (k, v) in xs.iter().enumerate() {
                let name = match (k < fields || with_ih).then(|| named.next()).flatten() {
                    Some(n) => n.clone(),
                    None => "_".into(),
                };
                hyps.push((name, *v));
            }
            // What the family's motive takes: the hypotheses that read an
            // index, then the equations of the others.
            let concl = self.beta(concl);
            let (more, concl) = self.open_pis(concl, family.moved.len() + family.fixed.len());
            for (k, v) in more.iter().enumerate() {
                let name = match family.moved.get(k) {
                    Some((n, _)) => n.clone(),
                    None => named.next().cloned().unwrap_or_else(|| "_".into()),
                };
                hyps.push((name, *v));
            }
            xs.extend(more);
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
        let indices = iargs[np..].to_vec();
        self.fills[h] = Some((
            opened,
            Box::new(move |s, ps| {
                let mut args = head_args;
                for (xs, p) in binders.iter().zip(ps) {
                    args.push(s.bind(false, xs, *p));
                }
                args.extend(indices);
                args.push(xv);
                args.extend(family.moved.iter().map(|h| h.1));
                args.extend(family.fixed);
                s.store().apps(rec, &args)
            }),
        ));
        Ok(Vec::new())
    }

    /// How a split of the goal `g` on `x`, a proof or a value of the type
    /// `ind` at `ps` and `is`, reads the indices `is`.
    fn family(
        &mut self,
        g: &Goal,
        ps: &[ExprId],
        is: &[ExprId],
        rest: &[(String, ExprId)],
        (x, ind, levels): (ExprId, Name, &[LevelId]),
    ) -> Res<Family> {
        let mut open: Vec<ExprId> = Vec::new();
        for (k, &i) in is.iter().enumerate() {
            let own = matches!(self.s.store().node(i), Expr::FVar(_))
                && !ps.iter().any(|&p| self.mentions(p, i))
                && !(is.iter().enumerate()).any(|(j, &o)| j != k && o != i && self.mentions(o, i));
            if own && !open.contains(&i) {
                open.push(i);
            }
        }
        // A hypothesis that reads an open index, or one that does.
        let mut moved: Vec<(String, ExprId)> = Vec::new();
        for (n, v) in rest.iter().filter(|h| !open.contains(&h.1)) {
            let ty = self.s.local_type(*v);
            let reads = (open.iter().copied())
                .chain(moved.iter().map(|m| m.1))
                .any(|o| self.mentions(ty, o));
            if reads {
                moved.push((n.clone(), *v));
            }
        }
        let st = self.s.store();
        let ty = st.cnst(ind, levels);
        let ty = st.apps(ty, ps);
        let fam = self.s.infer(ty);
        let mut fam = self.kernel(g, fam)?;
        let (mut js, mut eqs, mut fixed) = (Vec::new(), Vec::new(), Vec::new());
        let mut taken: Vec<ExprId> = Vec::new();
        for &i in is {
            let Expr::Pi(d, b) = self.s.store().node(fam) else {
                return Err(self.fail(g, "a family of an unexpected type"));
            };
            let own = open.contains(&i) && !taken.contains(&i);
            let j = match own {
                true => i,
                false => self.s.local(d),
            };
            if own {
                taken.push(i);
            } else {
                let u = self.type_level(g, d)?;
                let eq = self.s.env().eq();
                let refl = self.cnst(REFL, &[u]);
                let st = self.s.store();
                let eq = st.cnst(eq, &[u]);
                let same = st.apps(eq, &[d, j, i]);
                fixed.push(st.apps(refl, &[d, i]));
                eqs.push(self.s.local(same));
            }
            js.push(j);
            fam = self.s.store().instantiate(b, &[j]);
        }
        let at = self.s.store().apps(ty, &js);
        let proof = self.s.local(at);
        let target = (self.s.store()).replace(g.target, &mut |_, y, _| (y == x).then_some(proof));
        let moves: Vec<ExprId> = moved.iter().map(|m| m.1).collect();
        let over = self.s.bind(true, &eqs, target);
        let over = self.s.bind(true, &moves, over);
        js.push(proof);
        let motive = self.s.bind(false, &js, over);
        Ok(Family {
            open,
            moved,
            fixed,
            motive,
        })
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

    fn beta(&mut self, e: ExprId) -> ExprId {
        beta(self.s.store(), e)
    }
}
