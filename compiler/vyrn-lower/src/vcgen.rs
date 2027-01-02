//! What a body must show, and the search's certificates: the invariants tried
//! for its loops, its obligations' names, and the refusal that names the goal
//! nothing closed.
//!
//! Nothing here is trusted. `crate::bodyproof` writes the proof that the body
//! ends as it must over std/logic/body-model, and only the logic kernel's check of it
//! counts. A certificate this module gets wrong makes the kernel refuse the
//! proof: it fails to prove, and never proves wrongly.
//!
//! # Goals
//!
//! Each goal is an order of two terms, which the search reads as a [`Poly`]
//! that is at least 0. Its [`Ob`] is the obligation it comes from, whose
//! [`Ob::name`] a `proof` block's `case` spells.
//!
//! # Contracts
//!
//! A loop's model carries the invariant its clause states. Where a body does
//! not close by those, candidates join it: each premise of the body's
//! precondition and each bound a literal store before the loop gives a local.
//! A candidate whose entry or turn goal finds no certificate is dropped, and
//! the rest are tried again, until none is dropped (Houdini). A run never reads
//! a loop's invariant, so a candidate changes no meaning.

use std::borrow::Cow;

use vyrn_frontend::ast::{self, ProofCase};
use vyrn_frontend::core::check::{Atom, Check, Guard, Product, Raises, Site, Verdict, Why};
use vyrn_frontend::core::{rows, Body, St};
use vyrn_prove::omega::{self, Row};

use crate::answers::{self, Found, Share};
use crate::bodyproof::{self, Miss, Part};
use crate::model::{self, Atomic, Calc, Ex, Mode, Poly, Quant, Slots, Stmt, Types, Typing};

/// The obligation a goal comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ob {
    /// A check row of the body, by the rule it raises.
    Check(Raises),
    /// The invariant of the `n`th loop, from 0 in source order, where it
    /// starts (`entry`) or where a turn ends; `cand` names a candidate the
    /// tactic added, `None` the clause's own.
    Inv {
        n: usize,
        entry: bool,
        cand: Option<usize>,
    },
    /// An operation's value within `Int64`.
    Fits,
    /// A run that traps or falls off the body's end.
    Never,
    /// A write `setF` reads by binding the local it writes: the goal under
    /// the binder holds the obligations, each named by its own.
    Set,
    /// A premise the typing gives: a local or an element within its type's
    /// bounds, which a refusal leaves unsaid.
    Typed,
}

impl Ob {
    /// The name a `case` spells for the goal, in the `n`th loop where it
    /// comes from loop `n`'s rows.
    pub fn name(self, loops: &[Option<usize>]) -> String {
        let prefix = |line: usize| {
            let n = loops.iter().position(|l| *l == Some(line)).unwrap_or(0);
            loop_name(n)
        };
        match self {
            Ob::Check(Raises::Result) => "result".into(),
            Ob::Check(Raises::Invariant { line, entry }) => {
                format!("{}.{}", prefix(line), if entry { "entry" } else { "keeps" })
            }
            Ob::Check(Raises::Measure { line, .. }) => format!("{}.ends", prefix(line)),
            Ob::Check(Raises::Clause) => "pre".into(),
            Ob::Check(Raises::Let | Raises::Depends { .. }) => "promise".into(),
            Ob::Check(_) => "index".into(),
            Ob::Inv { n, entry, .. } => {
                format!("{}.{}", loop_name(n), if entry { "entry" } else { "keeps" })
            }
            Ob::Fits => "fits".into(),
            Ob::Never | Ob::Set | Ob::Typed => "result".into(),
        }
    }
}

/// `loop` for the first loop, `loop2` for the second.
fn loop_name(n: usize) -> String {
    match n {
        0 => "loop".into(),
        n => format!("loop{}", n + 1),
    }
}

/// `Ex.poly`.
pub(crate) fn ex_poly(e: &Ex) -> Option<Poly> {
    let at = |i: usize, a: &[Ex]| ex_poly(&a[i]);
    match e {
        Ex::Var(x) => (*x < model::ATOMS).then(|| Poly::var(*x, 1)),
        Ex::Lit(v) => Some(Poly::constant(*v)),
        Ex::Len(a) => Some(Poly::var(model::len_at(*a)?, 1)),
        Ex::Get(a, i) => match **i {
            Ex::Var(x) => Some(Poly::var(model::get_at(*a, x)?, 1)),
            Ex::Lit(j) => Some(Poly::var(model::lit_at(*a, j)?, 1)),
            _ => None,
        },
        Ex::Op(Calc::Add, a) => Some(at(0, a)?.plus(&at(1, a)?, 1)),
        Ex::Op(Calc::Sub, a) => Some(at(0, a)?.plus(&at(1, a)?, -1)),
        Ex::Op(Calc::Neg, a) => Some(at(0, a)?.scale(-1)),
        Ex::Op(Calc::Mul, a) => at(0, a)?.mul(&at(1, a)?),
        Ex::Fit(_, _, a) => ex_poly(a),
        Ex::Rel(k, a, b) => Some(Poly::var(model::rel_at(*k, word_at(a)?, word_at(b)?)?, 1)),
        _ => None,
    }
}

/// `Ex.wordAt`: the atom whose word `e` is, a local or an element at a
/// local or a literal.
fn word_at(e: &Ex) -> Option<usize> {
    match e {
        Ex::Var(x) => (*x < model::ATOMS).then_some(*x),
        Ex::Get(a, i) => match **i {
            Ex::Var(x) => model::get_at(*a, x),
            Ex::Lit(j) => model::lit_at(*a, j),
            _ => None,
        },
        _ => None,
    }
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// One past the greatest value of any integer type, `2^64`.
const WORD: i128 = 1 << 64;

/// The bounds `[lo, hi)` every value of `e` lies in.
fn win(e: &Ex) -> (i128, i128) {
    match e {
        Ex::Op(Calc::Add | Calc::Sub | Calc::Mul | Calc::Neg, _) => (MIN, MAX + 1),
        Ex::Div(a, _) => win(a),
        Ex::Fit(lo, m, _) => {
            let hi = lo + *m as i128;
            match MIN <= *lo && *lo <= 0 && 0 < hi && hi <= WORD {
                true => (*lo, hi),
                false => (MIN, WORD),
            }
        }
        _ => (MIN, WORD),
    }
}

/// `winSub w v`: `w` within `v`.
fn win_sub(w: (i128, i128), v: (i128, i128)) -> bool {
    v.0 <= w.0 && w.1 <= v.1
}

/// `Ex.winT`: the bounds every value of `e` lies in where the locals keep
/// typing `t`.
pub(crate) fn win_t(e: &Ex, t: &Typing) -> (i128, i128) {
    match e {
        Ex::Var(x) => t.slot(*x),
        Ex::Get(a, _) => t.elems(*a),
        Ex::Lit(v) if MIN <= *v && *v <= 0 => (*v, 1),
        Ex::Lit(v) if 0 <= *v && *v < WORD => (0, v + 1),
        Ex::Lit(_) => model::WORD,
        Ex::Op(Calc::Lt | Calc::Le | Calc::Eq | Calc::Ne | Calc::And | Calc::Or | Calc::Not, _) => {
            (0, 2)
        }
        Ex::Rel(..) => (0, 2),
        Ex::Div(a, _) => win_t(a, t),
        e => win(e),
    }
}

/// The first write of `ss` whose value may leave its target's bounds under
/// `t`: a slot (`Ok`) or an array (`Err`); `None` where `Stmt.typed` holds.
fn untyped(ss: &[Stmt], t: &Typing) -> Option<Result<usize, usize>> {
    ss.iter().find_map(|s| match s {
        Stmt::Set(x, e) => (!win_sub(win_t(e, t), t.slot(*x))).then_some(Ok(*x)),
        Stmt::Store(a, _, e) | Stmt::Push(a, e) => {
            (!win_sub(win_t(e, t), t.elems(*a))).then_some(Err(*a))
        }
        Stmt::Ite(_, a, b) => untyped(a, t).or_else(|| untyped(b, t)),
        Stmt::Loop { body, .. } | Stmt::Block(body) => untyped(body, t),
        _ => None,
    })
}

/// The typing of `body`'s types that `ss` keeps: each write that may leave
/// its target's bounds drops the target's, until none does.
fn typing(ss: &[Stmt], body: &Body, slots: &Slots) -> Typing {
    let names: Vec<_> = body.names.iter().map(|n| n.ty.clone()).collect();
    let set = changes(ss);
    let mut t = slots.typing(&names, |x| set.contains(&x));
    let mut any = Vec::new();
    forgotten(ss, &mut any);
    for a in any {
        if t.a.iter().all(|(b, _)| *b != a) {
            t.a.extend(slots.elems(a).map(|w| (a, w)));
        }
    }
    while let Some(w) = untyped(ss, &t) {
        match w {
            Ok(x) => t.v.retain(|(y, _)| *y != x),
            Err(a) => t.a.retain(|(b, _)| *b != a),
        }
    }
    t
}

/// The arrays `ss` leaves with any elements.
fn forgotten(ss: &[Stmt], out: &mut Vec<usize>) {
    for s in ss {
        match s {
            Stmt::Forget(a) => out.push(*a),
            Stmt::Loop { body, .. } | Stmt::Block(body) => forgotten(body, out),
            Stmt::Ite(_, a, b) => {
                forgotten(a, out);
                forgotten(b, out);
            }
            _ => {}
        }
    }
}

fn loops(s: &Stmt) -> usize {
    match s {
        Stmt::Loop { body, .. } => 1 + count(body),
        Stmt::Ite(_, a, b) => count(a) + count(b),
        Stmt::Block(b) => count(b),
        _ => 0,
    }
}

fn count(ss: &[Stmt]) -> usize {
    ss.iter().map(loops).sum()
}

/// A sum of premises: each use a multiplier and the premises, by number,
/// whose product it scales.
pub type PCert = Vec<(i128, Vec<usize>)>;

/// What a tactic's certificate may read, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reach {
    /// `omega`: a linear goal from the linear premises.
    Linear,
    /// `ring`: any goal from every premise, each monomial an atom.
    Ring,
    /// `bounds`: as `ring`, and from each product of two linear premises,
    /// which bounds a product of bounded values.
    Bounds,
}

impl Reach {
    fn of(t: &ast::Tactic) -> Option<Reach> {
        match t {
            ast::Tactic::Omega => Some(Reach::Linear),
            ast::Tactic::Ring => Some(Reach::Ring),
            ast::Tactic::Bounds => Some(Reach::Bounds),
            _ => None,
        }
    }

    /// The word a failed proof's sentence gives the search.
    fn kind(self) -> &'static str {
        match self {
            Reach::Linear => "linear",
            Reach::Ring | Reach::Bounds => "polynomial",
        }
    }
}

/// A certificate for `0 <= g` from `0 <= h` for each `h` of `hs`, each use
/// a premise or a product `reach` admits: `g - sum k * p` is a constant at
/// least 0.
pub fn certificate(hs: &[Poly], g: &Poly, reach: Reach) -> Option<PCert> {
    scaled(hs, g, reach)
        .filter(|(mu, _)| *mu == 1)
        .map(|(_, c)| c)
}

/// A certificate for `0 <= mu * g + mu - 1`, `mu >= 1`, as
/// [`certificate`] finds one for `0 <= g`.
pub(crate) fn scaled<P: std::borrow::Borrow<Poly>>(
    hs: &[P],
    g: &Poly,
    reach: Reach,
) -> Option<(i128, PCert)> {
    let hs: Vec<&Poly> = hs.iter().map(std::borrow::Borrow::borrow).collect();
    // A search asks the same elimination again on each path that reaches
    // the same premises, and each attempt of a body asks them anew.
    thread_local! {
        static SEEN: std::cell::RefCell<Seen> = Default::default();
    }
    SEEN.with_borrow_mut(|s| {
        if s.answers.len() >= 1 << 14 {
            *s = Seen::default();
        }
        let key: Key = (hs.iter().map(|h| s.number(h)).collect(), s.number(g), reach);
        if let Some(r) = s.answers.get(&key) {
            return r.clone();
        }
        let r = eliminated(&hs, &key.0, g, reach);
        s.answers.insert(key, r.clone());
        r
    })
}

/// A question to [`scaled`], by the numbers of its polynomials.
type Key = (Box<[u32]>, u32, Reach);

/// The questions [`scaled`] answered. Most share their premises, so each
/// polynomial is kept once, under its number.
#[derive(Default)]
struct Seen {
    numbers: vyrn_logic::FxMap<Poly, u32>,
    answers: vyrn_logic::FxMap<Key, Option<(i128, PCert)>>,
}

impl Seen {
    fn number(&mut self, p: &Poly) -> u32 {
        if let Some(n) = self.numbers.get(p) {
            return *n;
        }
        let n = self.numbers.len() as u32;
        self.numbers.insert(p.clone(), n);
        n
    }
}

/// [`scaled`], found anew. Two premises are the same where their `numbers` are.
fn eliminated(hs: &[&Poly], numbers: &[u32], g: &Poly, reach: Reach) -> Option<(i128, PCert)> {
    let linear = reach == Reach::Linear;
    if linear && !g.linear() {
        return None;
    }
    // A premise stated twice adds only rows to the elimination.
    let mut met = vyrn_logic::FxSet::default();
    let first: Vec<bool> = numbers.iter().map(|n| met.insert(*n)).collect();
    let mut ps: Vec<(Vec<usize>, Cow<Poly>)> = (hs.iter().enumerate())
        .filter(|(i, h)| first[*i] && (!linear || h.linear()))
        .map(|(i, h)| (vec![i], Cow::Borrowed(*h)))
        .collect();
    if reach == Reach::Bounds {
        // A range's constant near 2^63 squared passes `i128`, and bounds
        // nothing a smaller premise does not.
        let small: Vec<usize> = (0..hs.len())
            .filter(|&i| first[i] && hs[i].linear() && hs[i].c.abs() < 1 << 62)
            .collect();
        // A product helps only where its nonlinear monomials meet those the
        // goal or a premise names, or a product so kept: no other row
        // cancels them, and the n^2 products of n premises are rows every
        // failing search pays for.
        let mut wanted: std::collections::BTreeSet<Vec<usize>> = (hs.iter().copied().chain([g]))
            .flat_map(|p| p.ts.keys())
            .filter(|m| m.len() > 1)
            .cloned()
            .collect();
        // Which premises name each local: a product has the monomial `x * y`
        // only where one factor names `x` and the other `y`, so the rest are
        // never multiplied out.
        let mut naming: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for &i in &small {
            for m in hs[i].ts.keys() {
                naming.entry(m[0]).or_default().push(i);
            }
        }
        let mut taken = std::collections::BTreeSet::new();
        let mut fresh: Vec<Vec<usize>> = wanted.iter().cloned().collect();
        while !fresh.is_empty() {
            let mut pairs = std::collections::BTreeSet::new();
            for m in &fresh {
                let &[x, y] = &m[..] else { continue };
                let (Some(xs), Some(ys)) = (naming.get(&x), naming.get(&y)) else {
                    continue;
                };
                for &i in xs {
                    pairs.extend(ys.iter().map(|&j| (i.min(j), i.max(j))));
                }
            }
            let kept: Vec<((usize, usize), Poly)> = pairs
                .into_iter()
                .filter(|at| !taken.contains(at))
                .filter_map(|(i, j)| Some(((i, j), hs[i].mul(hs[j])?)))
                .filter(|(_, p)| p.ts.keys().any(|m| m.len() > 1 && wanted.contains(m)))
                .collect();
            fresh.clear();
            for ((i, j), p) in kept {
                for m in p.ts.keys().filter(|m| m.len() > 1) {
                    if wanted.insert(m.clone()) {
                        fresh.push(m.clone());
                    }
                }
                taken.insert((i, j));
                ps.push((vec![i, j], Cow::Owned(p)));
            }
        }
    }
    combine(&ps, g)
}

/// A multiplier `mu >= 1` for `g` and multipliers at least 0 for the
/// products `ps`, each the premises it names and its polynomial, with
/// `mu * g + mu - 1 - sum k * p` a constant at least 0.
fn combine(ps: &[(Vec<usize>, Cow<Poly>)], g: &Poly) -> Option<(i128, PCert)> {
    let closes = |mu: i128, ks: &[i128]| {
        let r = (ks.iter().zip(ps)).fold(g.scale(mu).shift(mu - 1), |r, (k, p)| match *k {
            0 => r,
            k => r.plus(&p.1, -k),
        });
        r.ts.is_empty() && r.c >= 0
    };
    let found = |ks: Vec<i128>| -> PCert {
        (ks.into_iter().zip(ps))
            .filter(|(k, _)| *k > 0)
            .map(|(k, p)| (k, p.0.clone()))
            .collect()
    };
    let none = vec![0; ps.len()];
    if closes(1, &none) {
        return Some((1, found(none)));
    }
    // A refutation the goal takes part in reads only premises linked to
    // its terms through shared terms; the premises alone the caller refutes
    // with a constant goal, which links every premise.
    let mut linked: Vec<bool> = vec![g.ts.is_empty(); ps.len()];
    let mut terms: std::collections::BTreeSet<&Vec<usize>> = g.ts.keys().collect();
    let mut grew = !g.ts.is_empty();
    while grew {
        grew = false;
        for (i, p) in ps.iter().enumerate() {
            if !linked[i] && p.1.ts.keys().any(|m| terms.contains(m)) {
                linked[i] = true;
                terms.extend(p.1.ts.keys());
                grew = true;
            }
        }
    }
    // A column is a term some linked premise or the goal has.
    let cols: std::collections::BTreeMap<&Vec<usize>, usize> = (ps.iter().zip(&linked))
        .filter(|(_, linked)| **linked)
        .flat_map(|(p, _)| p.1.ts.keys())
        .chain(g.ts.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(i, m)| (m, i))
        .collect();
    let row = |p: &Poly, k: i128| -> Option<Row> {
        let mut ts = vec![0; cols.len()];
        for (m, v) in &p.ts {
            ts[cols[m]] = v.checked_mul(k)?;
        }
        Some(Row {
            ts,
            c: p.c.checked_mul(k)?,
        })
    };
    let search = |used: &[usize]| -> Option<(i128, Vec<i128>)> {
        let mut rows = (used.iter().map(|&i| row(&ps[i].1, 1))).collect::<Option<Vec<_>>>()?;
        let mut negated = row(g, -1)?;
        negated.c = negated.c.checked_sub(1)?;
        rows.push(negated);
        // The simplex answers at once where no refutation exists; the
        // elimination stays for the rows whose numbers overflow it.
        let why = match vyrn_prove::farkas::refute(&rows) {
            Some(found) => found?,
            None => omega::refute_fewest(&rows)?,
        };
        // A refutation that skips the negated goal (mu = 0) is one of the
        // premises alone, which `closes` admits only for a constant goal.
        // Where the goal's multiplier `mu` divides no premise's, the
        // certificate closes `mu - 1` past `mu` times the goal, which
        // `scale` reads: an integer goal is then at least 0.
        let mu = match *why.last()? {
            0 => 1,
            mu => mu,
        };
        if mu < 0 {
            return None;
        }
        let d = (why.iter()).fold(mu.unsigned_abs(), |d, k| gcd(d, k.unsigned_abs()));
        let d = i128::try_from(d).ok()?;
        let mut ks = vec![0; ps.len()];
        for (&i, k) in used.iter().zip(&why) {
            ks[i] = k / d;
        }
        closes(mu / d, &ks).then_some((mu / d, ks))
    };
    // The ranges' constants near 2^63 swamp an elimination that needs
    // none of them, so it tries the premises without them first.
    let all: Vec<usize> = (0..ps.len()).filter(|&i| linked[i]).collect();
    let small: Vec<usize> = (all.iter().copied())
        .filter(|&i| ps[i].1.c.abs() < 1 << 62)
        .collect();
    let (mu, ks) = search(&small).or_else(|| match small.len() == all.len() {
        true => None,
        false => search(&all),
    })?;
    Some((mu, found(ks)))
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The run-time checks of `body` its proof covers, where `cases` prove it
/// ([`cases`]): every kept row the model reads as a check, which the proof
/// shows never fails, so the emitter runs none of them.
pub fn covered(body: &Body, types: &Types, cases: &[ProofCase]) -> Vec<Site> {
    if !body.lambdas.is_empty() || self::cases(body, types, cases).is_err() {
        return Vec::new();
    }
    (rows(&body.stmts))
        .filter_map(|(s, _)| match s {
            St::Check(c) if c.runs() && model::reads(&c.guard) => Some(c.site),
            _ => None,
        })
        .collect()
}

/// Marks each kept check of `body` at a site of `covered` proved, and
/// returns each.
pub fn mark(body: &mut Body, covered: &[Site]) -> Vec<Check> {
    fn walk(ss: &mut [St], covered: &[Site], out: &mut Vec<Check>) {
        for s in ss {
            if let St::Check(c) = s {
                if c.runs() && covered.contains(&c.site) {
                    c.verdict = Verdict::Proved;
                    c.why = Why::default();
                    out.push(c.clone());
                }
            }
            for l in s.lists_mut() {
                walk(l, covered, out);
            }
        }
    }
    let mut out = Vec::new();
    if !covered.is_empty() {
        walk(&mut body.stmts, covered, &mut out);
    }
    out
}

/// Whether the logic kernel accepts the proof found for `body`, whose record
/// types `types` declares: it never traps from an entry its parameters'
/// clauses admit.
pub fn closes(body: &Body, types: &Types) -> bool {
    let Ok(slots) = Slots::of(body, types) else {
        return false;
    };
    let Ok(ss) = model::prog(body, &slots) else {
        return false;
    };
    let _p = vyrn_frontend::prof::phase("vcgen");
    matches!(
        prove(
            body,
            &slots,
            (&ss, None),
            &|_| Reach::Bounds,
            Asks::Block,
            bodyproof::WORK
        ),
        Ok(_)
    )
}

/// What [`removed`] has no proof of.
#[derive(Debug, Default)]
pub struct Left {
    /// The removed check rows a proof's search failed on.
    pub failed: Vec<Site>,
    /// Those no search told apart: a part of them alone may still prove.
    pub open: Vec<Site>,
    /// Whether the last proof ended past a cap.
    pub capped: bool,
    /// Whether the model reads the body, so that a proof was searched for.
    pub reads: bool,
}

impl Left {
    /// Whether every row is proved.
    pub fn none(&self) -> bool {
        self.failed.is_empty() && self.open.is_empty()
    }
}

/// The check rows a pass removed from the frame `body`, none of a lambda's,
/// that the logic kernel accepts no proof of, each check a build runs assumed
/// ([`model::removed`]). `part` where the rows are a part of those the pass
/// removed ([`answers::most`]).
///
/// A row one proof leaves out is a check a build runs to that proof, and is
/// asked of the next reading alone, so each proof assumes only checks that
/// come before the first to fail.
pub fn removed(body: &Body, types: &Types, contracts: &model::Contracts, part: bool) -> Left {
    let mut open: Vec<Site> = Vec::new();
    for (s, _) in vyrn_frontend::core::rows(&body.stmts) {
        if let St::Check(c) = s {
            // A proof row is no check a build could run instead.
            let removed = c.verdict == Verdict::Proved && c.rule.runs();
            if removed && !open.contains(&c.site) {
                open.push(c.site);
            }
        }
    }
    let mut left = Left {
        open,
        ..Left::default()
    };
    if left.open.is_empty() {
        return left;
    }
    let Ok(slots) = Slots::of(body, types) else {
        // No part of the rows reads better.
        left.failed = std::mem::take(&mut left.open);
        return left;
    };
    let _p = vyrn_frontend::prof::phase("vcgen");
    let contract = model::Contract {
        contracts,
        shows: contracts,
        types,
        oblige: false,
    };
    let mut body = std::borrow::Cow::Borrowed(body);
    if !part {
        let shown = each_alone(&body, &slots, contract, &left.open);
        left.open.retain(|s| !shown.contains(s));
        if left.open.is_empty() {
            return left;
        }
        if !shown.is_empty() {
            body.to_mut().keep_checks(|c| shown.contains(&c.site));
        }
    }
    let whole = left.open.clone();
    // Most bodies show each operation fits; one that does not tries again
    // with each `Int64` one wrapping, as the wasm does, then with every one
    // wrapping and more tests of where it does not.
    let mut reads = false;
    for mode in [Mode::Assumes, Mode::Wraps, Mode::WrapsAll] {
        if mode == Mode::WrapsAll && left.capped {
            break;
        }
        let Ok(ss) = model::removed(&body, &slots, mode, Some(contract)) else {
            continue;
        };
        reads = true;
        // What an earlier reading left is a part.
        let part =
            part || left.open.len() + left.failed.len() < whole.len() || !left.failed.is_empty();
        let (found, failed) = answered(&body, &slots, &ss, Asks::Removed { part });
        left.capped = matches!(found, Found::Capped(_));
        if matches!(found, Found::Proved(_)) {
            if failed.is_empty() {
                return Left::default();
            }
            body.to_mut().keep_checks(|c| !failed.contains(&c.site));
            left.open.clear();
            left.failed = failed;
        } else if !failed.is_empty() {
            left.open.append(&mut left.failed);
            left.open.retain(|s| !failed.contains(s));
            left.failed = failed;
        }
    }
    // A body the model reads in no mode is past a cap, as few parts of it read.
    left.capped |= !reads;
    left.reads = reads;
    left
}

/// The checks `open` of `body` that hold for reasons of their own: each is
/// asked by itself, cut to the rows it reads ([`model::alone`]), so a counting
/// loop makes one claim in every body.
fn each_alone(body: &Body, slots: &Slots, contract: model::Contract, open: &[Site]) -> Vec<Site> {
    let ss = model::removed(body, slots, Mode::WrapsAll, Some(contract));
    let (Ok(ss), Some(pre)) = (ss, precondition(body, slots, true)) else {
        return Vec::new();
    };
    let mut rows = rows_of(&ss);
    rows.retain(|row| !row.is_empty());
    let alone = |row: &Vec<Site>| {
        let cut = model::alone(&ss, &pre, row, slots.test());
        shows(body, slots, cut, Asks::Alone)
    };
    // A check settled here suggests no invariant to the search for the rest,
    // so the shorter claims count only where they leave nothing to search for.
    if in_pieces(body, slots, (&ss, &pre), &rows, alone) {
        let mut out = open.to_vec();
        out.retain(|s| rows.iter().any(|row| row.contains(s)));
        return out;
    }
    let (yes, no): (Vec<_>, Vec<_>) = rows.into_iter().partition(alone);
    let said = |rows: &[Vec<Site>], s: &Site| rows.iter().any(|row| row.contains(s));
    let mut out = open.to_vec();
    out.retain(|s| said(&yes, s) && !said(&no, s));
    out
}

/// The rows of the checks of `ss`, each once, empty for a check of none.
fn rows_of(ss: &[Stmt]) -> Vec<Vec<Site>> {
    let mut rows = Vec::new();
    unplaced(&mut ss.to_vec(), &mut rows);
    let mut seen = Vec::new();
    for row in rows {
        if !seen.contains(&row) {
            seen.push(row);
        }
    }
    seen
}

/// Whether the goals of each of `rows` hold in the pieces of `ss` they stand in
/// ([`model::pieces`]), or by `whole` where it has none. `ss` is a reading of
/// `body` that lets each operation wrap, under `pre`.
fn in_pieces(
    body: &Body,
    slots: &Slots,
    (ss, pre): (&[Stmt], &[Poly]),
    rows: &[Vec<Site>],
    whole: impl Fn(&Vec<Site>) -> bool,
) -> bool {
    // An array of a run is a value in every state, and an allocation has a
    // ceiling.
    let lists = (0..body.names.len()).filter(|x| slots.list(*x));
    let lengths: Vec<Poly> = (lists.filter_map(model::len_at))
        .map(|at| Poly::var(at, 1))
        .flat_map(|len| [len.clone(), len.scale(-1).shift(model::LENGTHS)])
        .collect();
    rows.iter().all(
        |row| match model::pieces(ss, (pre, &lengths), row, slots.test()) {
            Some(cuts) => (cuts.into_iter()).all(|cut| shows(body, slots, cut, Asks::Piece)),
            None => whole(row),
        },
    )
}

/// Whether a proof within what `asks` may read shows every goal of `ss`, cut
/// from a reading of `body`, under `pre`.
fn shows(body: &Body, slots: &Slots, (ss, pre): (Vec<Stmt>, Vec<Poly>), asks: Asks) -> bool {
    let claim = Claimed {
        body,
        slots,
        ss: &ss,
        pre,
    };
    matches!(claim.answered(asks), (Found::Proved(failed), _) if failed.is_empty())
}

/// A goal of one of a body's frames, with the frame's place among them
/// ([`Body::frames`]): two frames number unlike values alike.
pub type Goal = (usize, Poly);

/// What a body shows of the contracts it owes ([`obliged`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Owed {
    Shown,
    /// Every goal but these, which nothing else rests on.
    But(Vec<Goal>),
    /// A goal of the body's own stays open.
    Open,
    /// The model cannot read the body, or the proof is past a cap. No search
    /// showed these goals until then.
    Capped(Vec<Goal>),
}

impl Owed {
    /// What two frames of one body show together.
    fn and(self, other: Owed) -> Owed {
        match (self, other) {
            (Owed::Shown, one) | (one, Owed::Shown) => one,
            (Owed::But(a), Owed::But(b)) => Owed::But([a, b].concat()),
            (Owed::Capped(a), Owed::Capped(b) | Owed::But(b)) | (Owed::But(a), Owed::Capped(b)) => {
                Owed::Capped([a, b].concat())
            }
            (Owed::Capped(a), Owed::Open) | (Owed::Open, Owed::Capped(a)) => Owed::Capped(a),
            (Owed::Open, _) | (_, Owed::Open) => Owed::Open,
        }
    }
}

/// How the logic kernel's proof that `body` shows those of `shows` it must
/// ([`model::obligations`]) comes out, under what `contracts` gives it, each
/// operation as `mode` reads it; `part` where `shows` is a part of what it owes
/// ([`answers::most`]).
///
/// Each frame shows its own. A lambda's calls and the records it hands on are
/// its own rows, and what it captures is an argument of the row that passes it
/// or an operand of the row that makes it a value.
pub fn obliged(
    body: &Body,
    types: &Types,
    contracts: &model::Contracts,
    shows: &model::Contracts,
    mode: model::Mode,
    part: bool,
) -> Owed {
    let of = |(at, frame): (usize, &Body)| {
        let Ok(slots) = Slots::of(frame, types) else {
            return Owed::Capped(Vec::new());
        };
        let (ss, goals) = match model::obligations(frame, &slots, contracts, shows, types, mode) {
            Ok(Some(owes)) => owes,
            Ok(None) => return Owed::Shown,
            Err(_) => return Owed::Capped(Vec::new()),
        };
        let _p = vyrn_frontend::prof::phase("vcgen");
        // Most hold by the few rows before them: a chain of returns has one
        // claim for each, where the proof of the whole reads every return
        // before it.
        let wraps = Mode::WrapsAll;
        let cut = model::obligations(frame, &slots, contracts, shows, types, wraps);
        if let (Ok(Some((ss, _))), Some(pre)) = (cut, precondition(frame, &slots, true)) {
            // A goal of no row is one nothing shows.
            let rows = rows_of(&ss);
            let placed = rows.iter().all(|row| !row.is_empty());
            if placed && in_pieces(frame, &slots, (&ss, &pre), &rows, |_| false) {
                return Owed::Shown;
            }
        }
        let (found, failed) = answered(frame, &slots, &ss, Asks::Owed { part });
        let open: Vec<Goal> = (failed.iter())
            .map(|s| (at, goals[s.line].clone()))
            .collect();
        match found {
            Found::Proved(_) if open.is_empty() => Owed::Shown,
            Found::Proved(_) => Owed::But(open),
            Found::Open => Owed::Open,
            Found::Capped(_) => Owed::Capped(open),
        }
    };
    let frames = body.frames().into_iter().enumerate();
    frames.map(of).fold(Owed::Shown, Owed::and)
}

/// The goals the frames of `body` have of `shows` ([`model::obligations`]),
/// none where the model cannot read one.
pub fn owes(
    body: &Body,
    types: &Types,
    contracts: &model::Contracts,
    shows: &model::Contracts,
    mode: model::Mode,
) -> Vec<Goal> {
    let of = |(at, frame): (usize, &Body)| {
        let slots = Slots::of(frame, types).ok()?;
        let owes = model::obligations(frame, &slots, contracts, shows, types, mode).ok()?;
        let goals = owes.map(|(_, goals)| goals).unwrap_or_default();
        Some(goals.into_iter().map(move |g| (at, g)))
    };
    let frames = body.frames().into_iter().enumerate();
    let each: Option<Vec<_>> = frames.map(of).collect();
    each.into_iter().flatten().flatten().collect()
}

/// Whether the goals `each` lists are together those of `all`.
pub fn same_goals(all: &[Goal], each: &[Vec<Goal>]) -> bool {
    each.iter().flatten().all(|g| all.contains(g))
        && all.iter().all(|g| each.iter().any(|gs| gs.contains(g)))
}

/// What a claim asks of a body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// That no goal of its `proof` block fails.
    Block,
    /// That no check a pass removed fails: every one, or `part` of them.
    Removed { part: bool },
    /// That it shows the contracts it owes: every one, or `part` of them.
    Owed { part: bool },
    /// That one check holds of a reading cut to it.
    Alone,
    /// That a goal holds of the piece it stands in.
    Piece,
}

/// A claim: that `ss`, a reading of `body`, shows its goals under `pre`.
struct Claimed<'a> {
    body: &'a Body,
    slots: &'a Slots,
    ss: &'a [Stmt],
    pre: Vec<Poly>,
}

/// How `ss`, a reading of the whole of `body`, comes out ([`answers::ask`]),
/// and the check rows of `body` it leaves out.
fn answered(body: &Body, slots: &Slots, ss: &[Stmt], asks: Asks) -> (Found, Vec<Site>) {
    match precondition(body, slots, true) {
        Some(pre) => Claimed {
            body,
            slots,
            ss,
            pre,
        }
        .answered(asks),
        None => (Found::Capped(Vec::new()), Vec::new()),
    }
}

impl Claimed<'_> {
    /// How the claim comes out, and the check rows it leaves out.
    fn answered(&self, asks: Asks) -> (Found, Vec<Site>) {
        let Claimed {
            body,
            slots,
            ss,
            pre,
        } = self;
        let (mut said, mut rows) = (ss.to_vec(), Vec::new());
        unplaced(&mut said, &mut rows);
        let typing = typing(ss, body, slots);
        // Which locals hold a length guides the search, so it is a part of what
        // the answer rests on.
        let lengths: Vec<usize> = (0..body.names.len()).filter(|x| slots.length(*x)).collect();
        let claim = claim_of(&said, pre, slots.r, &typing, &lengths);
        let share = match asks {
            Asks::Removed { part: true } => Share::Checks,
            Asks::Owed { part: true } => Share::Contracts,
            Asks::Alone => Share::Alone,
            Asks::Piece => Share::Piece,
            _ => Share::Whole,
        };
        let found = answers::ask(&claim, share, body.file.as_deref(), |most| {
            // The walk knows a statement by its first row.
            let nth = |failed: Vec<Site>| {
                let of = |row: &Vec<Site>| row.first().is_some_and(|s| failed.contains(s));
                let at = (rows.iter().enumerate()).filter(|(_, row)| of(row));
                at.filter_map(|(n, _)| u32::try_from(n).ok()).collect()
            };
            match prove(body, slots, (ss, Some(pre)), &|_| Reach::Bounds, asks, most) {
                Ok(failed) => Found::Proved(nth(failed)),
                Err(Short { capped, failed, .. }) if capped => Found::Capped(nth(failed)),
                Err(_) => Found::Open,
            }
        });
        let mut failed: Vec<Site> = Vec::new();
        if let Found::Proved(ns) | Found::Capped(ns) = &found {
            for row in ns.iter().filter_map(|n| rows.get(*n as usize)).flatten() {
                if !failed.contains(row) {
                    failed.push(*row);
                }
            }
        }
        (found, failed)
    }
}

/// The claim that `ss` shows its goals under `pre`, `r` being its result,
/// as [`answers::ask`] keys it: each slot by its rank among those the claim
/// names, so what a claim names nothing of, a type argument's fields, leaves
/// it the same. A typing or a length of a slot it does not name bounds
/// nothing it says.
fn claim_of(ss: &[Stmt], pre: &[Poly], r: usize, typing: &Typing, lengths: &[usize]) -> String {
    let of = |f: &dyn Fn(usize) -> usize| {
        Some((model::moved(ss, f)?, model::polys_moved(pre, f)?, f(r)))
    };
    let named = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let all = of(&|x| {
        named.borrow_mut().insert(x);
        x
    });
    let named: Vec<usize> = named.into_inner().into_iter().collect();
    let rank = |x: usize| named.binary_search(&x).ok();
    // The rank of a slot is at most the slot, so no atom outgrows `usize`.
    let said = all.and_then(|_| of(&|x| rank(x).unwrap_or(x)));
    let wins = |ws: &[(usize, (i128, i128))]| -> Vec<_> {
        ws.iter()
            .filter_map(|(x, w)| Some((rank(*x)?, *w)))
            .collect()
    };
    let long: Vec<_> = lengths.iter().filter_map(|x| rank(*x)).collect();
    let orders = (&typing.o, &typing.t, &typing.d);
    let typed = (wins(&typing.v), wins(&typing.a), orders);
    match said {
        Some(said) => format!("{:?}", (said, typed, long)),
        None => format!("{:?}", (ss, pre, r, typing, lengths)),
    }
}

/// Takes what only a refusal reads out of `ss`, the row of each check and the
/// line of each loop, and hands the rows out in source order.
fn unplaced(ss: &mut [Stmt], rows: &mut Vec<Vec<Site>>) {
    for s in ss {
        match s {
            Stmt::Check(_, _, row) => rows.push(std::mem::take(row)),
            Stmt::Loop { body, line, .. } => {
                *line = None;
                unplaced(body, rows);
            }
            Stmt::Block(b) => unplaced(b, rows),
            Stmt::Ite(_, a, b) => {
                unplaced(a, rows);
                unplaced(b, rows);
            }
            _ => {}
        }
    }
}

/// Why [`prove`] has no proof.
struct Short {
    /// The first goal nothing closes.
    goal: Option<Miss>,
    /// Whether it stopped early: the model cannot read the body, the proof is
    /// past a cap, or the kernel refuses it.
    capped: bool,
    /// The check rows a search failed on until then.
    failed: Vec<Site>,
}

/// Whether the kernel accepts the proof of `ss`, each loop's invariant first
/// grown by the candidates that hold, for what `asks` says, and each goal's
/// certificate within what `reach` gives its obligation.
/// Outside a `proof` block a row no search shows leaves the goals, and the
/// answer names each: every other goal holds without it.
fn prove(
    body: &Body,
    slots: &Slots,
    (ss, pre): (&[Stmt], Option<&[Poly]>),
    reach: &dyn Fn(Ob) -> Reach,
    asks: Asks,
    most: usize,
) -> Result<Vec<Site>, Short> {
    let whole = asks != Asks::Block;
    let mut failed: Vec<Site> = Vec::new();
    let capped = |goal, failed| Short {
        goal,
        capped: true,
        failed,
    };
    let mut ss = std::borrow::Cow::Borrowed(ss);
    // A block's claim starts from what its body assumes.
    let own = pre.is_none().then(|| precondition(body, slots, whole));
    let pre = own.map_or_else(|| pre.map(<[Poly]>::to_vec), |own| own);
    let pre = pre.ok_or(capped(None, Vec::new()))?;
    let post = match whole {
        true => Vec::new(),
        false => model::post(body, slots).map_err(|_| capped(None, Vec::new()))?,
    };
    let mut cands: Vec<Vec<Poly>> = Vec::new();
    let (before, known) = (&mut Vec::new(), &mut Vec::new());
    let mut elems = Vec::new();
    if whole {
        assumed_of_each(&ss, &mut elems);
    }
    candidates(&ss, &pre, &elems, whole, before, known, None, &mut cands);
    // Most invariants a body needs are its own: guesses are tried only where
    // it does not close without them, as each is a goal on every path.
    let none = vec![Vec::new(); cands.len()];
    let mut every = Vec::new();
    if whole {
        element_heads(&ss, &mut every);
    }
    every.resize(cands.len(), Vec::new());
    let no_every = vec![Vec::new(); cands.len()];
    let mut guessing =
        cands.iter().all(|c| c.is_empty()) && every.iter().all(|c: &Vec<Quant>| c.is_empty());
    // What stays open with no guess, which a round past a cap does not name.
    let mut first = None;
    loop {
        let tried = match guessing {
            true => (&cands[..], &every[..]),
            false => (&none[..], &no_every[..]),
        };
        let prove = |c: &bodyproof::Claim| {
            bodyproof::prove(&bodyproof::Claim {
                every: whole && guessing,
                ..*c
            })
        };
        let answer = claimed(body, slots, &ss, (&pre, &post), tried, most, reach, prove);
        let (open, short) = match answer.unwrap_or(bodyproof::Answer::Unread(Vec::new())) {
            bodyproof::Answer::Proved => return Ok(failed),
            bodyproof::Answer::Open(open) => (open, false),
            bodyproof::Answer::Unread(open) => (open, true),
            bodyproof::Answer::Refused(_) => return Err(capped(None, failed)),
        };
        if !guessing {
            guessing = true;
            first = open.into_iter().next();
            continue;
        }
        let mut goal = None;
        let known = failed.len();
        for miss in open {
            match (miss.ob, miss.row) {
                (
                    Ob::Inv {
                        n, cand: Some(j), ..
                    },
                    _,
                ) => match j.checked_sub(cands[n].len()) {
                    None => cands[n][j] = Poly::constant(0),
                    Some(i) => every[n][i].body.clear(),
                },
                (Ob::Check(rule), Some(row)) if whole && rule.runs() => failed.push(row),
                _ => goal = goal.or(Some(miss)),
            }
        }
        // With every row out of the goals, no more of the proof says anything.
        if whole && failed.len() > known && every_row(&ss, &failed) {
            return Ok(failed);
        }
        if short {
            return Err(capped(first.or(goal), failed));
        }
        if goal.is_some() {
            return Err(Short {
                goal,
                capped: false,
                failed,
            });
        }
        if failed.len() > known {
            pass(ss.to_mut(), &failed[known..], asks);
        }
    }
}

/// Whether each check of `ss` that is of a row is of one of `rows`.
fn every_row(ss: &[Stmt], rows: &[Site]) -> bool {
    ss.iter().all(|s| match s {
        Stmt::Check(_, _, row) => row.first().is_none_or(|s| rows.contains(s)),
        Stmt::Loop { body, .. } | Stmt::Block(body) => every_row(body, rows),
        Stmt::Ite(_, a, b) => every_row(a, rows) && every_row(b, rows),
        _ => true,
    })
}

/// Takes each check of `ss` whose first row is one of `rows` out of the
/// goals: a build runs the one of a removed check, and a contract no body
/// shows says nothing.
fn pass(ss: &mut [Stmt], rows: &[Site], asks: Asks) {
    for s in ss {
        match s {
            Stmt::Check(ps, _, row) if row.first().is_some_and(|s| rows.contains(s)) => {
                let mut ps = std::mem::take(ps);
                if matches!(asks, Asks::Owed { .. }) {
                    ps.clear();
                }
                *s = Stmt::Assume(ps, Vec::new());
            }
            Stmt::Loop { body, .. } | Stmt::Block(body) => pass(body, rows, asks),
            Stmt::Ite(_, a, b) => {
                pass(a, rows, asks);
                pass(b, rows, asks);
            }
            _ => {}
        }
    }
}

/// `f` of the claim that `ss`, each loop's invariant grown by `cands`, facts
/// and quantifiers, ends as `body`'s result clause asks.
fn claimed<T>(
    body: &Body,
    slots: &Slots,
    ss: &[Stmt],
    (pre, post): (&[Poly], &[Quant]),
    cands: Guesses,
    most: usize,
    reach: &dyn Fn(Ob) -> Reach,
    f: impl FnOnce(&bodyproof::Claim) -> T,
) -> Option<T> {
    let mut annotated = ss.to_vec();
    annotate(&mut annotated, cands, &mut 0);
    Some(f(&bodyproof::Claim {
        ss: &annotated,
        pre,
        post,
        r: slots.r,
        typing: &typing(&annotated, body, slots),
        tags: &tags_of(ss, cands),
        reach,
        most,
        every: false,
        say: &|part| said(part, body, slots),
        length: &|x| slots.length(x),
    }))
}

/// Each loop's clause line in source order, `None` for a loop with no clause.
fn lines(ss: &[Stmt]) -> Vec<Option<usize>> {
    let mut out = Vec::new();
    fn walk(ss: &[Stmt], out: &mut Vec<Option<usize>>) {
        for s in ss {
            match s {
                Stmt::Loop { body, line, .. } => {
                    out.push(*line);
                    walk(body, out);
                }
                Stmt::Ite(_, a, b) => {
                    walk(a, out);
                    walk(b, out);
                }
                Stmt::Block(b) => walk(b, out),
                _ => {}
            }
        }
    }
    walk(ss, &mut out);
    out
}

/// The tactics of a goal no case names. `bounds` reads every certificate
/// `omega` reads, so `omega` runs first only because it is faster.
const DEFAULT: &[ast::Tactic] = &[ast::Tactic::Omega, ast::Tactic::Bounds];

/// Why a `proof` block does not hold: the reason, and the line of the body
/// it is about, where one is.
#[derive(Debug)]
pub struct Unproved {
    pub why: String,
    pub line: Option<usize>,
}

impl From<String> for Unproved {
    fn from(why: String) -> Unproved {
        Unproved { why, line: None }
    }
}

impl From<&str> for Unproved {
    fn from(why: &str) -> Unproved {
        why.to_string().into()
    }
}

/// Proves `body` as [`closes`] does, each goal closed by the tactics of the
/// `case` its name names, the rest by [`DEFAULT`], and the logic kernel
/// checking the whole. `Err` holds why it is not proved, for the refusal.
pub fn cases(body: &Body, types: &Types, cases: &[ProofCase]) -> Result<(), Unproved> {
    let unfit = |why| format!("`vcgen` reads no body with {why}");
    let slots = Slots::of(body, types).map_err(unfit)?;
    let ss = model::prog(body, &slots).map_err(unfit)?;
    let pre = precondition(body, &slots, false)
        .ok_or("`vcgen` reads no clause outside what the model holds")?;
    let post =
        model::post(body, &slots).map_err(|why| format!("`vcgen` reads no clause with {why}"))?;
    let loops = lines(&ss);
    let tactics = |name: &str| {
        (cases.iter().find(|c| c.name == name))
            .map(|c| &c.tactics[..])
            .filter(|t| !t.is_empty())
            .unwrap_or(DEFAULT)
    };
    let none = vec![Vec::new(); count(&ss)];
    let no_every = vec![Vec::new(); none.len()];
    let least = |_| Reach::Linear;
    let met = claimed(
        body,
        &slots,
        &ss,
        (&pre, &post),
        (&none, &no_every),
        bodyproof::WORK,
        &least,
        bodyproof::obligations,
    )
    .flatten()
    .ok_or("`vcgen` reads no condition but a comparison")?;
    let mut names: Vec<String> = Vec::new();
    for n in met.iter().map(|ob| ob.name(&loops)) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    if let Some(c) = cases.iter().find(|c| !names.contains(&c.name)) {
        let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        return Err(format!(
            "no obligation is named `{}`; the body's are {}",
            c.name,
            names.join(", ")
        )
        .into());
    }
    for name in &names {
        if tactics(name).iter().any(|t| Reach::of(t).is_none()) {
            return Err(format!(
                "`{name}` is a goal of arithmetic, which `omega`, `ring` and `bounds` close"
            )
            .into());
        }
    }
    // Each tactic reads every certificate a lesser one does.
    let most =
        |name: &str| (tactics(name).iter().filter_map(Reach::of).max()).unwrap_or(Reach::Linear);
    let reach = |ob: Ob| most(&ob.name(&loops));
    match prove(
        body,
        &slots,
        (&ss, None),
        &reach,
        Asks::Block,
        bodyproof::WORK,
    ) {
        Ok(_) => Ok(()),
        Err(Short {
            goal: Some(miss), ..
        }) => {
            let name = miss.ob.name(&loops);
            let words: Vec<&str> = tactics(&name).iter().map(ast::Tactic::word).collect();
            let (line, says) = failed_at(body, &slots, &miss, &loops);
            let at: Vec<String> = (miss.breaks.iter())
                .map(|(x, v)| format!("`{x}` is {v}"))
                .collect();
            let breaks = match &at[..] {
                [] => String::new(),
                [one] => format!(", which is false where {one}"),
                [most @ .., last] => {
                    format!(", which is false where {} and {last}", most.join(", "))
                }
            };
            Err(Unproved {
                why: format!(
                    "{says}`{}` finds no {} proof of `{name}`, at the goal `{}`{breaks}",
                    words.join("; "),
                    most(&name).kind(),
                    miss.goal,
                ),
                line,
            })
        }
        Err(_) => Err("the proof is past what the logic kernel is given".into()),
    }
}

/// The line of the row that `miss` is of, and the sentence, ended by a
/// colon, that says which part of its clause does not hold there; empty
/// where the row states no clause.
fn failed_at(
    body: &Body,
    slots: &Slots,
    miss: &Miss,
    loops: &[Option<usize>],
) -> (Option<usize>, String) {
    let name = |n: vyrn_frontend::core::Name| body.spoken(n).into_owned();
    // A comparison is a fact or more of the row, and so is a product.
    let nth = |atoms: &[Atom], products: &[Product]| {
        let atoms = atoms.iter().map(|a| model::atom_polys(a, slots));
        let products = products.iter().map(|p| model::product_polys(p, slots));
        let mut left = miss.nth;
        atoms.chain(products).position(|ps| {
            let n = ps.map_or(0, |ps| ps.len());
            let here = left < n;
            left = left.saturating_sub(n);
            here
        })
    };
    let said = |i: usize, atoms: &[Atom], products: &[Product]| match atoms.get(i) {
        Some(a) => a.said(&name),
        None => products[i - atoms.len()].said(&name),
    };
    let kept = |part: &str, entry: bool| match entry {
        true => format!("`{part}` does not hold where the loop starts: "),
        false => format!("a turn of the loop does not keep `{part}`: "),
    };
    match miss.ob {
        Ob::Check(rule) => {
            let Some(site) = miss.row else {
                return (None, String::new());
            };
            let line = Some(site.line);
            let row = rows(&body.stmts).find_map(|(s, _)| match s {
                St::Check(c) if c.site == site => Some(&c.guard),
                _ => None,
            });
            let Some(Guard::Clause {
                atoms, products, ..
            }) = row
            else {
                return (line, String::new());
            };
            let Some(i) = nth(atoms, products) else {
                return (line, String::new());
            };
            let says = match rule {
                Raises::Result => {
                    let of = |k: usize| body.params.get(k).map_or(String::new(), |p| name(*p));
                    let part = body.ensures.as_ref().and_then(|e| e.conjunct(i, &of));
                    let part = part.unwrap_or_else(|| said(i, atoms, products));
                    format!("the return does not show `{part}`: ")
                }
                Raises::Clause => {
                    format!("the call does not show `{}`: ", said(i, atoms, products))
                }
                Raises::Invariant { entry, .. } => kept(&said(i, atoms, products), entry),
                _ => format!("`{}` does not hold: ", said(i, atoms, products)),
            };
            (line, says)
        }
        Ob::Inv { n, entry, .. } => {
            let line = loops.get(n).copied().flatten();
            let inv = rows(&body.stmts).find_map(|(s, _)| match s {
                St::Loop {
                    invariant: Some(i), ..
                } if Some(i.line) == line => Some(i),
                _ => None,
            });
            let part =
                inv.and_then(|v| Some(said(nth(&v.atoms, &v.products)?, &v.atoms, &v.products)));
            (line, part.map(|p| kept(&p, entry)).unwrap_or_default())
        }
        Ob::Fits | Ob::Never | Ob::Set | Ob::Typed => (None, String::new()),
    }
}

/// `part` of `body` in Vyrn, `None` for a value Vyrn has no name for.
fn said(part: Part, body: &Body, slots: &Slots) -> Option<String> {
    let r = slots.r;
    let spoken = |x: usize| (body.spoken(vyrn_frontend::core::Name(x as u32))).into_owned();
    let local = |x: usize| {
        Some(match (body.names.get(x), slots.owner(x)) {
            (Some(_), _) => spoken(x),
            (None, Some((n, f))) if n == r => format!("value.{f}"),
            (None, Some((n, f))) => match slots.length_part(x) {
                Some(l) => format!("{}.{f}.{l}", spoken(n)),
                None => format!("{}.{f}", spoken(n)),
            },
            (None, None) if x == r => "value".to_string(),
            (None, None) if x == r + 1 => "k".to_string(),
            (None, None) if x < r => slots.clause_name(x)?.to_string(),
            (None, None) => return None,
        })
    };
    let ty = |x: usize| body.names.get(x).map(|n| &n.ty);
    let string = |x: usize| ty(x).is_some_and(|t| t.is_string());
    Some(match part {
        // The slot of a name of an array holds the length of the element of
        // an array of arrays it took.
        Part::Word(x) if string(x) => format!("{}.byteLength", local(x)?),
        Part::Word(x) if ty(x).is_some_and(|t| t.array_of().is_some()) => {
            format!("{}.length", local(x)?)
        }
        Part::Word(x) => local(x)?,
        // The elements beside a field's slot, which holds the length.
        Part::Count(a) if slots.length_part(a).is_some() => local(a)?,
        Part::Count(a) => match slots.list_owner(a) {
            Some((n, f)) if n != a => format!("{}.{f}.length", spoken(n)),
            _ if string(a) => format!("{}.byteLength", local(a)?),
            _ => format!("{}.length", local(a)?),
        },
        // An element of an array of arrays is the length of the inner one.
        Part::At(a, at) if slots.nested(a).is_some() => {
            let inner = ty(a).and_then(|t| t.array_of());
            let part = match inner.is_some_and(|t| t.is_string()) {
                true => vyrn_frontend::prelude::BYTE_LENGTH,
                false => vyrn_frontend::prelude::LENGTH,
            };
            format!("{}[{at}].{part}", local(a)?)
        }
        Part::At(a, at) if slots.length_part(a).is_some() => {
            let (n, f) = slots.owner(a)?;
            format!("{}.{f}[{at}]", spoken(n))
        }
        // Of a field's array, the field of the record there.
        Part::At(a, at) => match slots.list_owner(a) {
            Some((n, f)) => format!("{}[{at}].{f}", spoken(n)),
            None => format!("{}[{at}]", local(a)?),
        },
    })
}

/// What every entry of `body` holds: its parameters' clauses, and where
/// `whole` the rules of their types.
fn precondition(body: &Body, slots: &Slots, whole: bool) -> Option<Vec<Poly>> {
    let promised = (body.promises.iter())
        .filter(|(n, _)| body.params.contains(n))
        .flat_map(|(_, p)| &p.atoms);
    let lins = (body.assumes.iter().chain(promised))
        .map(|a| model::atom_polys(a, slots))
        .collect::<Option<Vec<_>>>()?;
    // A model array is a list, which may be of any length; a Vyrn array is
    // not, so every entry holds each length in `0..=MAX`. A whole body's
    // proof knows the ceiling an allocation has, of an array in a record
    // too; a user's proof does not rest on it, and its refusal lists what it
    // does rest on.
    let most = if whole { model::LENGTHS } else { MAX };
    let lengths = (body.params.iter())
        .filter(|p| slots.list(p.index()))
        .map(|p| {
            let len = Poly::var(model::len_at(p.index())?, 1);
            Some([len.clone(), len.scale(-1).shift(most)])
        });
    let mut lengths = lengths.collect::<Option<Vec<_>>>()?;
    if whole {
        let fields = body.params.iter().flat_map(|p| slots.lengths(p.index()));
        lengths.extend(fields.map(|x| [Poly::var(x, 1), Poly::var(x, -1).shift(most)]));
    }
    let tags = body.params.iter().flat_map(|p| slots.facts(p.index()));
    let mut out = [lins.concat(), lengths.concat(), tags.collect()].concat();
    if whole {
        // A value of a validated type has met the type's rule.
        out.extend(
            body.params
                .iter()
                .flat_map(|p| slots.rule(p.index()))
                .cloned(),
        );
    }
    Some(out)
}

/// Each loop's candidates, in source order: the precondition, and the
/// value each store before the loop in its list gives a local, a literal
/// or an array's length, while neither is written. Where `whole`, also the
/// facts the walk holds at the head and a copy of another local that the
/// loop writes neither side of. `outer` is the enclosing loop's candidates,
/// where `whole`, and `elems` what the body assumes of each element of an
/// array. A proof's invariants state what it needs,
/// and its verdict must not rest on the walk's inferred facts.
fn candidates(
    ss: &[Stmt],
    pre: &[Poly],
    elems: &[Quant],
    whole: bool,
    before: &mut Vec<(usize, Poly)>,
    known: &mut Vec<Poly>,
    outer: Option<&[Poly]>,
    cands: &mut Vec<Vec<Poly>>,
) {
    let forget = |before: &mut Vec<(usize, Poly)>, written: &[usize]| {
        before.retain(|(y, p)| !written.iter().any(|w| w == y || p.reads(*w)));
    };
    // Each test's comparison where it holds and where it fails.
    let mut tests: Vec<(usize, [Vec<Poly>; 2])> = Vec::new();
    for s in ss {
        match s {
            Stmt::Set(x, e) => {
                tests.retain(|(t, f)| t != x && !f.iter().flatten().any(|p| p.reads(*x)));
                if let Some(f) = comparison(e) {
                    tests.push((*x, f));
                }
                forget(before, &[*x]);
                known.retain(|l| !l.reads(*x));
                let p = match e {
                    Ex::Fit(_, _, e) if matches!(**e, Ex::Len(_)) => ex_poly(e),
                    Ex::Lit(c) => Some(Poly::constant(*c)),
                    Ex::Len(a) => model::len_at(*a).map(|l| Poly::var(l, 1)),
                    Ex::Var(y) if whole && *y < model::ATOMS && y != x => Some(Poly::var(*y, 1)),
                    Ex::Op(Calc::Add | Calc::Sub, _) if whole => {
                        ex_poly(e).filter(|p| !p.reads(*x))
                    }
                    _ => None,
                };
                before.extend(p.map(|p| (*x, p)));
            }
            Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a) => {
                let len: Vec<usize> = model::len_at(*a).into_iter().collect();
                forget(before, &len);
                known.retain(|l| !len.iter().any(|w| l.reads(*w)));
            }
            Stmt::Loop {
                inv, body, heads, ..
            } => {
                let written = changes(body);
                let stays = |l: &Poly| !written.iter().any(|w| l.reads(*w));
                let mut c: Vec<Poly> = pre.to_vec();
                let mut pairs: Vec<Poly> = Vec::new();
                if whole {
                    c.extend(heads.iter().cloned());
                    // Two arrays a loop grows or shrinks, or two locals it
                    // writes that held known values before it, may keep in
                    // step: each order of a pair is a candidate.
                    let mut lens: Vec<usize> = (written.iter().copied())
                        .filter(|w| *w >= model::ATOMS || before.iter().any(|(x, _)| x == w))
                        .collect();
                    lens.sort_unstable();
                    lens.dedup();
                    for (i, x) in lens.iter().enumerate() {
                        for y in &lens[i + 1..] {
                            let d = Poly::var(*x, 1).plus(&Poly::var(*y, 1), -1);
                            pairs.extend([d.scale(-1), d]);
                        }
                    }
                    c.extend(pairs.iter().cloned());
                    // A local each turn gives a value lengths bound stays far
                    // from wrapping.
                    let given = (written.iter())
                        .filter(|w| **w < model::ATOMS && before.iter().any(|(x, _)| x == *w));
                    c.extend(
                        given.map(|w| Poly::var(*w, -1).shift(i128::from(crate::facts::EXACT))),
                    );
                    // A local that held a length keeps to at least zero, also
                    // in a loop inside.
                    c.extend(
                        before
                            .iter()
                            .filter(|(x, v)| written.contains(x) && a_length(v))
                            .map(|(x, _)| Poly::var(*x, 1)),
                    );
                    // A turn that a test let in moves what the test compares
                    // by one, so the test's bound holds past it by one less.
                    let moved = |l: &Poly| !l.ts.is_empty() && !stays(l);
                    c.extend(guards(body).into_iter().map(|l| l.shift(1)).filter(moved));
                    // What a call in the turn asks of a value the turn before
                    // left, or one short of it, where the test makes up the
                    // difference.
                    let mut asks = Vec::new();
                    asked(body, &mut asks);
                    let asks = asks.into_iter().filter(moved);
                    c.extend(asks.flat_map(|l| [l.clone(), l.shift(1)]));
                    // A local each turn takes from an array keeps to what
                    // every element of the array does.
                    let given = |x: usize| before.iter().any(|(y, _)| *y == x);
                    c.extend(drawn(body, elems, given));
                    // A fact an earlier loop left over what this loop never
                    // writes holds at every turn of it.
                    c.extend(known.iter().filter(|l| stays(l)).cloned());
                    match outer {
                        // One over what the loop writes may still hold at
                        // each turn, kept by what the turn assumes: Houdini
                        // tries it, outside other loops.
                        None => c.extend(known.iter().filter(|l| !stays(l)).cloned()),
                        // This loop's exit forgets every fact its invariant
                        // does not state, and the enclosing loop shows its
                        // own again past it: each that this loop does not
                        // write is tried here, also where the enclosing
                        // body wrote its names first, as a `for` steps its
                        // index before its body.
                        Some(outer) => {
                            let sign = |l: &Poly| {
                                l.c == 0
                                    && l.ts.len() == 1
                                    && l.ts.iter().all(|(m, k)| m.len() == 1 && *k == 1)
                            };
                            c.extend(outer.iter().filter(|l| stays(l) || sign(l)).cloned())
                        }
                    }
                }
                // A value read from locals is a candidate only where the loop
                // writes none of them. Where it writes the name it was given
                // to, the name may still only grow from it, or only shrink.
                let kept = |(_, v): &&(usize, Poly)| {
                    let copy = v.ts.keys().any(|m| m.iter().any(|y| *y < model::ATOMS));
                    !copy || stays(v)
                };
                // Nor may the name a local took its value from, where the loop
                // writes that one alone: an array only grows past its length.
                let source = |(x, v): &&(usize, Poly)| {
                    let one = v.c == 0 && v.ts.len() == 1 && v.linear();
                    whole && one && !written.contains(x) && !stays(v)
                };
                for (x, v) in before.iter().filter(|p| kept(p) || source(p)) {
                    c.push(Poly::var(*x, 1).plus(v, -1));
                    c.push(Poly::var(*x, -1).plus(v, 1));
                }
                // An entry the loop already keeps is no candidate: the
                // invariant would state it twice.
                let mut seen: vyrn_logic::FxSet<&Poly> = inv.iter().collect();
                let new: Vec<bool> = c.iter().map(|l| seen.insert(l)).collect();
                let mut new = new.into_iter();
                c.retain(|_| new.next() == Some(true));
                // What the loop leaves: the walk's facts at its head, what it
                // kept in step and the test that ends it, which the next
                // loop's turns keep where it writes none of them.
                if whole {
                    known.retain(|l| stays(l));
                    learn(known, heads.iter().cloned().chain(pairs).chain(exit(body)));
                }
                let at = cands.len();
                cands.push(Vec::new());
                let (mut b, mut k) = (Vec::new(), Vec::new());
                let outer = whole.then_some(&c[..]);
                candidates(body, pre, elems, whole, &mut b, &mut k, outer, cands);
                cands[at] = c;
                forget(before, &written);
            }
            Stmt::Ite(test, a, b) => {
                let mut arm = |ss: &[Stmt]| {
                    let (mut b, mut k) = (before.clone(), known.clone());
                    candidates(ss, pre, elems, whole, &mut b, &mut k, outer, cands);
                    (b, k)
                };
                let (yes, no) = (arm(a), arm(b));
                let mut written = changes(a);
                written.extend(changes(b));
                // Past a test one side of which never falls through, the
                // other side's comparison holds, spelled over what the
                // locals it reads were given.
                let past = match (s, whole) {
                    (Stmt::Ite(Ex::Var(u), a, b), true) => (tests.iter())
                        .find(|(t, _)| t == u)
                        .and_then(|(_, [yes, no])| match (diverges(a), diverges(b)) {
                            (true, false) => Some(no.clone()),
                            (false, true) => Some(yes.clone()),
                            _ => None,
                        }),
                    _ => None,
                };
                for mut p in past.into_iter().flatten() {
                    for (x, v) in before.iter().rev() {
                        if p.reads(*x) {
                            p = match p.subst(*x, v) {
                                Some(q) => q,
                                None => break,
                            };
                        }
                    }
                    if !written.iter().any(|w| p.reads(*w)) && !known.contains(&p) {
                        known.push(p);
                    }
                }
                forget(before, &written);
                known.retain(|l| !written.iter().any(|w| l.reads(*w)));
                if let (Ex::Var(t), true) = (test, whole) {
                    // A comparison's local is no part of a fact: `cmpF` reads
                    // a branch on it only where nothing else does.
                    let compared = tests.iter().any(|(x, _)| x == t);
                    if !compared && !written.contains(t) {
                        known.extend(tested(*t, &yes, &no));
                    }
                }
            }
            Stmt::Block(b) => candidates(b, pre, elems, whole, before, known, outer, cands),
            // What a body assumes on its way, a callee's result clause or an
            // entry fact its callers show, is known where it is assumed.
            Stmt::Assume(ps, _) if whole => {
                learn(known, ps.iter().filter(|p| !p.ts.is_empty()).cloned());
            }
            _ => {}
        }
    }
}

/// Adds each of `new` that `known` has not.
fn learn(known: &mut Vec<Poly>, new: impl Iterator<Item = Poly>) {
    let mut new = new.peekable();
    if new.peek().is_none() {
        return;
    }
    let mut has: vyrn_logic::FxSet<Poly> = known.iter().cloned().collect();
    known.extend(new.filter(|p| has.insert(p.clone())));
}

/// Whether `p` is the length of an array.
fn a_length(p: &Poly) -> bool {
    let len = |c: &usize| matches!(model::atomic(*c), Atomic::Read { a, .. } if model::len_at(a) == Some(*c));
    p.c == 0
        && p.ts
            .iter()
            .all(|(m, k)| *k == 1 && m.len() == 1 && m.iter().all(len))
        && p.ts.len() == 1
}

/// Appends what `ss` assumes of each element of an array, without a premise.
fn assumed_of_each(ss: &[Stmt], out: &mut Vec<Quant>) {
    for s in ss {
        match s {
            Stmt::Assume(_, qs) => {
                let plain = |q: &&Quant| !q.any && q.inner.is_empty() && q.guard.is_empty();
                for q in qs.iter().filter(plain) {
                    if !out.contains(q) {
                        out.push(q.clone());
                    }
                }
            }
            Stmt::Loop { body, .. } | Stmt::Block(body) => assumed_of_each(body, out),
            Stmt::Ite(_, a, b) => {
                assumed_of_each(a, out);
                assumed_of_each(b, out);
            }
            _ => {}
        }
    }
}

/// What `elems` says of each element of an array, of each local among
/// `given` that loop body `ss` sets to an element of that array, itself or
/// through other locals.
fn drawn(ss: &[Stmt], elems: &[Quant], given: impl Fn(usize) -> bool) -> Vec<Poly> {
    fn sets<'a>(ss: &'a [Stmt], out: &mut Vec<(usize, &'a Ex)>) {
        for s in ss {
            match s {
                Stmt::Set(x, e) => out.push((*x, e)),
                Stmt::Loop { body, .. } | Stmt::Block(body) => sets(body, out),
                Stmt::Ite(_, a, b) => {
                    sets(a, out);
                    sets(b, out);
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if elems.is_empty() {
        return out;
    }
    let mut rows = Vec::new();
    sets(ss, &mut rows);
    // Each `(x, a)` where `x` may hold an element of array `a`.
    let mut from: Vec<(usize, usize)> = Vec::new();
    loop {
        let known = from.len();
        for (x, e) in &rows {
            let of: Vec<usize> = match e {
                Ex::Get(a, _) => vec![*a],
                Ex::Var(y) => from.iter().filter(|(z, _)| z == y).map(|f| f.1).collect(),
                _ => continue,
            };
            for a in of {
                if !from.contains(&(*x, a)) {
                    from.push((*x, a));
                }
            }
        }
        if from.len() == known {
            break;
        }
    }
    for q in elems {
        for p in &q.body {
            let mut at = p.ts.keys().flatten().filter(|c| match model::atomic(**c) {
                Atomic::Local(x) => x == q.k,
                Atomic::Read { j, .. } => j == q.k,
            });
            let (Some(c), None) = (at.next(), at.next()) else {
                continue;
            };
            let Atomic::Read { a, r: 1, .. } = model::atomic(*c) else {
                continue;
            };
            for (x, _) in from.iter().filter(|(x, b)| *b == a && given(*x)) {
                out.extend(p.subst(*c, &Poly::var(*x, 1)));
            }
        }
    }
    out
}

/// The facts comparison `e` gives where it holds and where it fails; an
/// inequality gives none where it holds, as no conjunction states it.
fn comparison(e: &Ex) -> Option<[Vec<Poly>; 2]> {
    let Ex::Op(op, a) = e else {
        return None;
    };
    let (la, lb) = (ex_poly(a.first()?)?, ex_poly(a.get(1)?)?);
    let lt = |x: &Poly, y: &Poly| y.plus(x, -1).shift(-1);
    let le = |x: &Poly, y: &Poly| y.plus(x, -1);
    match *op {
        Calc::Lt => Some([vec![lt(&la, &lb)], vec![le(&lb, &la)]]),
        Calc::Le => Some([vec![le(&la, &lb)], vec![lt(&lb, &la)]]),
        Calc::Eq => Some([vec![le(&la, &lb), le(&lb, &la)], Vec::new()]),
        Calc::Ne => Some([Vec::new(), vec![le(&la, &lb), le(&lb, &la)]]),
        _ => None,
    }
}

/// Whether `ss` never falls through: it ends in a return, a jump, a trap or
/// an assumption no run passes.
fn diverges(ss: &[Stmt]) -> bool {
    match ss.last() {
        Some(Stmt::Ret(_) | Stmt::Brk | Stmt::Cont | Stmt::Trap) => true,
        Some(Stmt::Assume(ps, _)) => ps.iter().any(|p| p.ts.is_empty() && p.c < 0),
        Some(Stmt::Block(b)) => diverges(b),
        Some(Stmt::Ite(_, a, b)) => diverges(a) && diverges(b),
        _ => false,
    }
}

/// The least values the arms of a branch on `t`, a Bool, leave a local both
/// give one: `x >= c` where `t` holds is `x >= c * t` past the branch, as
/// long as `x` is at least zero where it does not, with the window of `t`
/// that reads it back. Each arm is the values
/// [`candidates`] knows at its end and the facts.
fn tested(
    t: usize,
    (yes, facts): &(Vec<(usize, Poly)>, Vec<Poly>),
    (no, _): &(Vec<(usize, Poly)>, Vec<Poly>),
) -> Vec<Poly> {
    let given = yes.iter().filter(|(x, _)| no.iter().any(|(y, _)| x == y));
    let mut out: Vec<Poly> = given
        .flat_map(|(x, v)| {
            facts.iter().filter_map(move |l| {
                let least = l.c < 0 && l.ts == v.ts && v.c == 0;
                least.then(|| Poly::var(*x, 1).plus(&Poly::var(t, 1), l.c))
            })
        })
        .collect();
    if !out.is_empty() {
        out.extend([Poly::var(t, 1), Poly::var(t, -1).shift(1)]);
    }
    out
}

/// The linear goals the calls of a loop's turn `ss` state, outside its inner
/// loops.
fn asked(ss: &[Stmt], out: &mut Vec<Poly>) {
    for s in ss {
        match s {
            Stmt::Check(ps, Raises::Where, _) => {
                out.extend(ps.iter().filter(|p| p.linear()).cloned());
            }
            Stmt::Block(b) => asked(b, out),
            Stmt::Ite(_, a, b) => {
                asked(a, out);
                asked(b, out);
            }
            _ => {}
        }
    }
}

/// The comparisons a turn of loop body `body` passes before its first way
/// out, each where it holds.
fn guards(body: &[Stmt]) -> Vec<Poly> {
    fn walk(ss: &[Stmt], out: &mut Vec<Poly>) -> bool {
        ss.iter().any(|s| match s {
            Stmt::Set(_, e) => {
                out.extend(comparison(e).into_iter().flat_map(|[yes, _]| yes));
                false
            }
            Stmt::Block(b) => walk(b, out),
            Stmt::Ite(_, a, b) => {
                let (a, b) = (walk(a, out), walk(b, out));
                a || b
            }
            Stmt::Loop { .. } | Stmt::Brk | Stmt::Ret(_) => true,
            _ => false,
        })
    }
    let mut out = Vec::new();
    walk(body, &mut out);
    out
}

/// Where loop body `body` opens with a test that breaks out where it fails,
/// past the lengths it reads, the comparison that holds once it does.
fn exit(body: &[Stmt]) -> Option<Poly> {
    let length = |s: &&Stmt| matches!(s, Stmt::Assume(..) | Stmt::Set(_, Ex::Len(_)));
    let past = body.iter().take_while(length).count();
    let (read, rest) = body.split_at(past);
    let [Stmt::Set(t, Ex::Op(op @ (Calc::Lt | Calc::Le), a)), Stmt::Ite(Ex::Var(u), yes, no), ..] =
        rest
    else {
        return None;
    };
    if t != u || !yes.is_empty() || !matches!(no[..], [Stmt::Brk]) {
        return None;
    }
    // A name that holds a length is that length past the loop.
    let side = |e: &Ex| {
        read.iter().try_fold(ex_poly(e)?, |p, s| match s {
            Stmt::Set(x, e) => p.subst(*x, &ex_poly(e)?),
            _ => Some(p),
        })
    };
    let (la, lb) = (side(&a[0])?, side(&a[1])?);
    match *op {
        Calc::Lt => Some(la.plus(&lb, -1)),
        Calc::Le => Some(la.plus(&lb, -1).shift(-1)),
        _ => None,
    }
}

/// The locals and the lengths `ss` may write.
fn changes(ss: &[Stmt]) -> Vec<usize> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Set(x, _) => out.push(*x),
            Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a) => out.extend(model::len_at(*a)),
            Stmt::Loop { body, .. } | Stmt::Block(body) => out.extend(changes(body)),
            Stmt::Ite(_, a, b) => {
                out.extend(changes(a));
                out.extend(changes(b));
            }
            _ => {}
        }
    }
    out
}

/// Each loop's candidate facts and quantifiers, in source order. A dropped
/// one is empty.
type Guesses<'a> = (&'a [Vec<Poly>], &'a [Vec<Quant>]);

/// What the walk holds at each loop's head, in source order, of each element
/// of an array the loop writes or states over what it writes: any other
/// holds past the head with no invariant.
fn element_heads(ss: &[Stmt], out: &mut Vec<Vec<Quant>>) {
    fn stores(ss: &[Stmt], a: usize) -> bool {
        ss.iter().any(|s| match s {
            Stmt::Store(b, ..) => *b == a,
            Stmt::Loop { body, .. } | Stmt::Block(body) => stores(body, a),
            Stmt::Ite(_, x, y) => stores(x, a) || stores(y, a),
            _ => false,
        })
    }
    for s in ss {
        match s {
            Stmt::Loop { body, elems, .. } => {
                let written = changes(body);
                let moves = |q: &&Quant| {
                    let reads = |p: &Poly| written.iter().any(|w| p.reads(*w));
                    let stored = |c: &usize| match model::atomic(*c) {
                        Atomic::Read { a, .. } => stores(body, a),
                        Atomic::Local(_) => false,
                    };
                    reads(&q.hi) || q.body.iter().any(reads) || q.hi.ts.keys().flatten().any(stored)
                };
                out.push(elems.iter().filter(moves).cloned().collect());
                element_heads(body, out);
            }
            Stmt::Ite(_, a, b) => {
                element_heads(a, out);
                element_heads(b, out);
            }
            Stmt::Block(b) => element_heads(b, out),
            _ => {}
        }
    }
}

/// Appends each loop's live candidates to its invariant.
fn annotate(ss: &mut [Stmt], cands: Guesses, n: &mut usize) {
    for s in ss {
        match s {
            Stmt::Loop {
                inv, quants, body, ..
            } => {
                quants.extend(cands.1[*n].iter().filter(|q| !q.body.is_empty()).cloned());
                inv.extend(cands.0[*n].iter().filter(|l| !l.ts.is_empty()).cloned());
                *n += 1;
                annotate(body, cands, n);
            }
            Stmt::Ite(_, a, b) => {
                annotate(a, cands, n);
                annotate(b, cands, n);
            }
            Stmt::Block(b) => annotate(b, cands, n),
            _ => {}
        }
    }
}

/// For each loop of the unannotated `ss`, the origin of each entry of its
/// annotated invariant, its quantifiers past its facts: a candidate by its
/// place in the loop's facts, then in its quantifiers.
fn tags_of(ss: &[Stmt], cands: Guesses) -> Vec<Vec<Option<usize>>> {
    let mut own = Vec::new();
    fn walk(ss: &[Stmt], own: &mut Vec<(usize, usize)>) {
        for s in ss {
            match s {
                Stmt::Loop {
                    inv, quants, body, ..
                } => {
                    own.push((inv.len(), quants.len()));
                    walk(body, own);
                }
                Stmt::Ite(_, a, b) => {
                    walk(a, own);
                    walk(b, own);
                }
                Stmt::Block(b) => walk(b, own),
                _ => {}
            }
        }
    }
    walk(ss, &mut own);
    (own.iter().zip(cands.0).zip(cands.1))
        .map(|(((k, m), c), q)| {
            let facts = (c.iter().enumerate()).filter(|(_, l)| !l.ts.is_empty());
            let every = (q.iter().enumerate()).filter(|(_, q)| !q.body.is_empty());
            std::iter::repeat_n(None, *k)
                .chain(facts.map(|(j, _)| Some(j)))
                .chain(std::iter::repeat_n(None, *m))
                .chain(every.map(|(j, _)| Some(c.len() + j)))
                .collect()
        })
        .collect()
}

/// How a sampled run of statements ends, as std/logic/body-model's `outcomeOf` has it: where
/// control goes, a trap (at a check of the rule it names, `None` for a trap
/// row), or out of fuel.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Next,
    Brk,
    Cont,
    Ret(i128),
    Trap(Option<Raises>),
    Out,
}

/// The value of `e` at the locals `env` with every array empty: an operation
/// wraps into `Int64` and a `Fit` into its window, as the machine does.
fn eval(e: &Ex, env: &[i128]) -> i128 {
    let at = |i: usize, a: &[Ex]| eval(&a[i], env);
    let wrap = |v: i64| i128::from(v);
    let truth = |v: i128| v != 0;
    match e {
        Ex::Var(x) => env[*x],
        Ex::Lit(v) => *v,
        Ex::Len(_) | Ex::Get(..) | Ex::Rel(..) | Ex::Call(..) => 0,
        Ex::Div(a, d) => eval(a, env) / i128::from(*d),
        Ex::Fit(lo, m, a) => {
            let m = *m as i128;
            (eval(a, env) - lo).rem_euclid(m) + lo
        }
        Ex::Op(op, a) => match *op {
            Calc::Add => wrap((at(0, a) as i64).wrapping_add(at(1, a) as i64)),
            Calc::Sub => wrap((at(0, a) as i64).wrapping_sub(at(1, a) as i64)),
            Calc::Mul => wrap((at(0, a) as i64).wrapping_mul(at(1, a) as i64)),
            Calc::Neg => wrap((at(0, a) as i64).wrapping_neg()),
            Calc::Lt => i128::from(at(0, a) < at(1, a)),
            Calc::Le => i128::from(at(0, a) <= at(1, a)),
            Calc::Eq => i128::from(at(0, a) == at(1, a)),
            Calc::Ne => i128::from(at(0, a) != at(1, a)),
            Calc::And => i128::from(truth(at(0, a)) && truth(at(1, a))),
            Calc::Or => i128::from(truth(at(0, a)) || truth(at(1, a))),
            _ => i128::from(!truth(at(0, a))),
        },
    }
}

fn holds(ls: &[Poly], env: &[i128]) -> bool {
    ls.iter().all(|l| l.eval(env).is_some_and(|v| v >= 0))
}

/// The run of `ss` from `env` with `fuel` turns for each loop; a check of a rule `skip` names passes.
fn run(ss: &[Stmt], env: &mut Vec<i128>, fuel: u64, skip: Option<Raises>) -> End {
    for s in ss {
        let end = match s {
            Stmt::Set(x, e) => {
                env[*x] = eval(e, env);
                End::Next
            }
            Stmt::Ite(c, a, b) => match eval(c, env) != 0 {
                true => run(a, env, fuel, skip),
                false => run(b, env, fuel, skip),
            },
            Stmt::Loop { body, .. } => {
                let mut f = fuel;
                loop {
                    let Some(g) = f.checked_sub(1) else {
                        break End::Out;
                    };
                    f = g;
                    match run(body, env, f, skip) {
                        End::Brk => break End::Next,
                        End::Next | End::Cont => {}
                        other => break other,
                    }
                }
            }
            Stmt::Block(b) => run(b, env, fuel, skip),
            Stmt::Brk => End::Brk,
            Stmt::Cont => End::Cont,
            Stmt::Ret(e) => End::Ret(eval(e, env)),
            Stmt::Check(c, rule, _) => match holds(c, env) || skip == Some(*rule) {
                true => End::Next,
                false => End::Trap(Some(*rule)),
            },
            Stmt::Trap => End::Trap(None),
            // The sampled run holds every array empty; a write leaves that state.
            Stmt::Store(..) | Stmt::Push(..) => End::Out,
            Stmt::Pop(_) => End::Next,
            // A sampled run reads no callee's value.
            Stmt::Assume(..) | Stmt::Forget(_) => End::Out,
        };
        if end != End::Next {
            return end;
        }
    }
    End::Next
}

/// The turns a sampled run may take.
const FUEL: u64 = 200;

/// The most argument lists [`refute`] tries.
const SAMPLES: usize = 256;

/// A call that breaks a body's result clause: its arguments as Vyrn spells
/// them, the value it returns past the failed check, and the check's line.
#[derive(Debug)]
pub struct Refuted {
    pub args: Vec<String>,
    pub value: i128,
    pub line: usize,
}

/// A call of `body` from arguments its parameters' clauses admit whose
/// return breaks the result clause, found by running sampled arguments and
/// confirmed by the logic kernel over the model ([`bodyproof::run::traps`]); `None` where
/// no sample breaks it, or the model does not read the body.
pub fn refute(body: &Body, types: &Types) -> Option<Refuted> {
    let slots = Slots::of(body, types).ok()?;
    let ss = model::prog(body, &slots).ok()?;
    let pre = precondition(body, &slots, false)?;
    let (params, choices): (Vec<usize>, Vec<Vec<i64>>) = (body.params.iter())
        .flat_map(|p| slots.choices(p.index(), &body.names[p.index()].ty, &|y| values(y, &pre)))
        .unzip();
    let total = choices.iter().map(Vec::len).product::<usize>();
    for n in 0..total.min(SAMPLES) {
        let mut code = n;
        let args: Vec<(usize, i64)> = (params.iter().zip(&choices))
            .map(|(&x, c)| {
                let v = c[code % c.len()];
                code /= c.len();
                (x, v)
            })
            .collect();
        let mut env = vec![0; slots.bound()];
        for (x, v) in &args {
            env[*x] = i128::from(*v);
        }
        if !holds(&pre, &env) {
            continue;
        }
        let start = env.clone();
        if run(&ss, &mut env, FUEL, None) != End::Trap(Some(Raises::Result)) {
            continue;
        }
        let mut past = start;
        let End::Ret(value) = run(&ss, &mut past, FUEL, Some(Raises::Result)) else {
            continue;
        };
        let line = failed(&body.stmts)?;
        let at = |x: usize| args.iter().find(|a| a.0 == x).map_or(0, |a| a.1);
        let shown = (body.params.iter())
            .map(|p| slots.spell(p.index(), &body.names[p.index()].ty, &at))
            .collect();
        return bodyproof::run::traps(&ss, &args, FUEL).then_some(Refuted {
            args: shown,
            value,
            line,
        });
    }
    None
}

/// The line of the first result check of `ss`.
fn failed(ss: &[vyrn_frontend::core::St]) -> Option<usize> {
    vyrn_frontend::core::rows(ss).find_map(|(s, _)| match s {
        vyrn_frontend::core::St::Check(c) if c.rule == Raises::Result => Some(c.site.line),
        _ => None,
    })
}

/// The sampled values of local `x`: small ones, and each bound a premise of
/// `pre` that reads `x` alone states, with its neighbours.
fn values(x: usize, pre: &[Poly]) -> Vec<i64> {
    let mut out = vec![0, 1, 2, 3, -1, 10];
    for l in pre {
        let Some((m, &k)) = l.ts.iter().next().filter(|_| l.ts.len() == 1) else {
            continue;
        };
        if m[..] != [x] {
            continue;
        }
        let edge = -l.c / k;
        for v in [edge - 1, edge, edge + 1] {
            if let Ok(v) = i64::try_from(v) {
                out.push(v);
            }
        }
    }
    let mut seen = Vec::new();
    out.retain(|v| {
        !seen.contains(v) && {
            seen.push(*v);
            true
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(c: i128, ts: &[i128]) -> Poly {
        (ts.iter().enumerate()).fold(Poly::constant(c), |p, (x, k)| p.plus(&Poly::var(x, *k), 1))
    }

    #[test]
    fn a_bound_from_the_guard_and_a_clause_closes_a_sum() {
        let hs = [
            lin(-1, &[1, 0, -1]),
            lin(0, &[0, 0, 1]),
            lin(0, &[0, 1]),
            lin(999, &[-1]),
            lin(0, &[1]),
            lin(0, &[1, 0, -1]),
            lin(MAX, &[0, 0, -2]),
            lin(-MIN, &[0, 0, 2]),
            lin(0, &[0, 1, -2]),
            lin(0, &[0, -1, 2]),
        ];
        let g = lin(MAX - 1, &[0, 0, -1, 0, 0]);
        let ks = certificate(&hs, &g, Reach::Linear).expect("a certificate");
        assert_eq!(ks[0], (1, vec![0]));
    }

    /// `s == i * i` gives `s + 2 * i + 1 == (i + 1) * (i + 1)` by normal
    /// form, which `ring` reads and `omega` does not.
    #[test]
    fn ring_closes_a_square_from_its_premise_and_omega_does_not() {
        let (s, i) = (Poly::var(0, 1), Poly::var(1, 1));
        let sq = i.mul(&i).expect("small");
        let next = i.clone().shift(1);
        let g = s
            .plus(&i, 2)
            .shift(1)
            .plus(&next.mul(&next).expect("small"), -1);
        let hs = [s.plus(&sq, -1), sq.plus(&s, -1)];
        assert_eq!(certificate(&hs, &g, Reach::Ring), Some(vec![(1, vec![0])]));
        assert_eq!(certificate(&hs, &g, Reach::Linear), None);
    }

    #[test]
    fn bounds_keeps_a_sum_of_odd_numbers_within_int64() {
        let (s, i, n) = (Poly::var(0, 1), Poly::var(1, 1), Poly::var(2, 1));
        let sq = i.mul(&i).expect("small");
        let max = Poly::constant(i64::MAX.into());
        let hs = [
            n.plus(&i, -1).shift(-1),
            i.clone(),
            s.clone(),
            n.scale(-1).shift(999),
            n.clone(),
            sq.plus(&s, -1),
            s.plus(&sq, -1),
            n.plus(&i, -1),
            i.clone(),
        ];
        let g = max.plus(&s, -1).plus(&i, -2);
        assert!(certificate(&hs, &g, Reach::Bounds).is_some());
    }
}
