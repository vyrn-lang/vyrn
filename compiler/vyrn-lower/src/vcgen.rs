//! `vcgen`: the tactic that turns the triple of a toy body (`model`) into its
//! named goals, by the weakest precondition std/logic's `Vyrn.wp` computes.
//!
//! Nothing here is trusted. The tactic mirrors `Vyrn.wp` to name each goal
//! and to find its certificate; the proof is `Vyrn.toy_sound` applied to the
//! body's model and the certificates, and only the logic kernel's check of
//! it counts. A goal the mirror names wrongly, or a certificate it gets
//! wrong, makes the kernel refuse the proof: it fails to prove, and never
//! proves wrongly.
//!
//! # Goals
//!
//! Each goal is a list of premises and a conclusion, each a [`Lin`] meaning
//! `0 <= l`, as `Vyrn.F.goals` lists them. Its [`Ob`] is the obligation it
//! comes from, whose [`Ob::name`] a `proof` block's `case` spells.
//!
//! # Invariants
//!
//! A loop's model carries the invariant its clause states, and the tactic
//! adds candidates to it: each premise of the body's precondition and each
//! bound a literal store before the loop gives a local. A candidate whose
//! entry or turn goal finds no certificate is dropped, and the rest are
//! tried again, until none is dropped (Houdini). The candidates are proof
//! annotations only: `Vyrn.Stmt.run` never reads a loop's invariant.

use vyrn_frontend::ast::{self, ProofCase};
use vyrn_frontend::core::check::Raises;
use vyrn_frontend::core::Body;
use vyrn_prove::omega::{self, Row};

use crate::model::{self, Ex, Lin, Logic, Stmt};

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
            Ob::Never => "result".into(),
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

/// A formula of `Vyrn.F`, each atom labelled with its obligation.
#[derive(Clone, Debug)]
enum F {
    Tt,
    Atom(Lin, Ob),
    And(Box<F>, Box<F>),
    Imp(Lin, Box<F>),
    Tru(usize, Box<F>, Box<F>),
}

fn and(a: F, b: F) -> F {
    F::And(Box::new(a), Box::new(b))
}

fn ff(ob: Ob) -> F {
    F::Atom(constant(-1), ob)
}

fn constant(c: i128) -> Lin {
    Lin { c, ts: Vec::new() }
}

/// `Lin.scale`.
fn scale(l: &Lin, k: i128) -> Lin {
    Lin {
        c: k * l.c,
        ts: l.ts.iter().map(|t| k * t).collect(),
    }
}

/// `F.all`.
fn all(ls: &[Lin], ob: impl Fn(usize) -> Ob) -> F {
    (ls.iter().enumerate().rev()).fold(F::Tt, |acc, (i, l)| and(F::Atom(l.clone(), ob(i)), acc))
}

fn imps(ls: &[Lin], q: F) -> F {
    ls.iter()
        .rev()
        .fold(q, |acc, l| F::Imp(l.clone(), Box::new(acc)))
}

/// `Lin.subst`: `l` with local `x` replaced by `e`.
fn subst_lin(l: &Lin, x: usize, e: &Lin) -> Lin {
    let k = l.ts.get(x).copied().unwrap_or(0);
    let mut ts = l.ts.clone();
    if let Some(t) = ts.get_mut(x) {
        *t = 0;
    }
    Lin { c: l.c, ts }.plus(e, k)
}

fn reads(l: &Lin, x: usize) -> bool {
    l.ts.get(x).is_some_and(|k| *k != 0)
}

impl F {
    fn subst(&self, x: usize, e: &Lin) -> Option<F> {
        Some(match self {
            F::Tt => F::Tt,
            F::Atom(l, ob) => F::Atom(subst_lin(l, x, e), *ob),
            F::And(a, b) => and(a.subst(x, e)?, b.subst(x, e)?),
            F::Imp(h, b) => F::Imp(subst_lin(h, x, e), Box::new(b.subst(x, e)?)),
            F::Tru(y, _, _) if *y == x => return None,
            F::Tru(y, a, b) => F::Tru(*y, Box::new(a.subst(x, e)?), Box::new(b.subst(x, e)?)),
        })
    }

    fn resolve(&self, x: usize, t: &Lin, f: &Lin) -> Option<F> {
        Some(match self {
            F::Tt => F::Tt,
            F::Atom(l, _) if reads(l, x) => return None,
            F::Atom(..) => self.clone(),
            F::And(a, b) => and(a.resolve(x, t, f)?, b.resolve(x, t, f)?),
            F::Imp(h, _) if reads(h, x) => return None,
            F::Imp(h, b) => F::Imp(h.clone(), Box::new(b.resolve(x, t, f)?)),
            F::Tru(y, a, b) if *y == x => and(
                F::Imp(t.clone(), Box::new(a.resolve(x, t, f)?)),
                F::Imp(f.clone(), Box::new(b.resolve(x, t, f)?)),
            ),
            F::Tru(y, a, b) => F::Tru(
                *y,
                Box::new(a.resolve(x, t, f)?),
                Box::new(b.resolve(x, t, f)?),
            ),
        })
    }

    /// `F.goals`: each atom under the premises of the implications above it.
    fn goals(&self, hs: &mut Vec<Lin>, out: &mut Vec<Goal>) -> Option<()> {
        match self {
            F::Tt => {}
            F::Atom(l, ob) => out.push(Goal {
                hyps: hs.clone(),
                goal: l.clone(),
                ob: *ob,
            }),
            F::And(a, b) => {
                a.goals(hs, out)?;
                b.goals(hs, out)?;
            }
            F::Imp(h, b) => {
                hs.insert(0, h.clone());
                let r = b.goals(hs, out);
                hs.remove(0);
                r?;
            }
            F::Tru(..) => return None,
        }
        Some(())
    }
}

/// `Ex.lin`.
fn ex_lin(e: &Ex) -> Option<Lin> {
    Some(match e {
        Ex::Var(x) => Lin::var(*x, 1),
        Ex::Lit(v) => constant(*v),
        Ex::Op("Vyrn.Ex.add", a) => ex_lin(&a[0])?.plus(&ex_lin(&a[1])?, 1),
        Ex::Op("Vyrn.Ex.sub", a) => ex_lin(&a[0])?.plus(&ex_lin(&a[1])?, -1),
        Ex::Op("Vyrn.Ex.neg", a) => scale(&ex_lin(&a[0])?, -1),
        Ex::Op("Vyrn.Ex.mul", a) => match (&a[0], &a[1]) {
            (Ex::Lit(v), b) => scale(&ex_lin(b)?, *v),
            (a, Ex::Lit(v)) => scale(&ex_lin(a)?, *v),
            _ => return None,
        },
        _ => return None,
    })
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// `range`: `l` within `Int64`.
fn range(l: &Lin) -> F {
    and(
        F::Atom(l.plus(&constant(-MIN), 1), Ob::Fits),
        F::Atom(scale(l, -1).plus(&constant(MAX), 1), Ob::Fits),
    )
}

/// `Ex.fits`.
fn fits(e: &Ex) -> F {
    match e {
        Ex::Var(_) => F::Tt,
        Ex::Lit(v) => range(&constant(*v)),
        Ex::Op(op @ ("Vyrn.Ex.add" | "Vyrn.Ex.sub" | "Vyrn.Ex.mul" | "Vyrn.Ex.neg"), a) => {
            let inner = match &a[..] {
                [x] => fits(x),
                [x, y] => and(fits(x), fits(y)),
                _ => return ff(Ob::Fits),
            };
            let own = match ex_lin(&Ex::Op(op, a.clone())) {
                Some(l) => range(&l),
                None => ff(Ob::Fits),
            };
            and(inner, own)
        }
        _ => ff(Ob::Fits),
    }
}

/// `setF`.
fn set_f(x: usize, e: &Ex, q: &F) -> Option<F> {
    if let Some(l) = ex_lin(e) {
        return Some(and(fits(e), q.subst(x, &l)?));
    }
    let Ex::Op(op @ ("Vyrn.Ex.lt" | "Vyrn.Ex.le"), a) = e else {
        return None;
    };
    let (la, lb) = (ex_lin(&a[0])?, ex_lin(&a[1])?);
    let (t, f) = match *op {
        "Vyrn.Ex.lt" => (lb.plus(&la, -1).shift(-1), la.plus(&lb, -1)),
        _ => (lb.plus(&la, -1), la.plus(&lb, -1).shift(-1)),
    };
    Some(and(and(fits(&a[0]), fits(&a[1])), q.resolve(x, &t, &f)?))
}

#[derive(Clone)]
struct Post {
    next: F,
    brk: F,
    cont: F,
    ret: F,
}

/// The tactic's state over one body: its loops' invariants and where each
/// entry came from.
struct Vc {
    /// The returned value's slot.
    r: usize,
    /// For each loop in source order, the origin of each entry of its
    /// invariant: `None` for the clause's own, `Some(j)` for candidate `j`.
    tags: Vec<Vec<Option<usize>>>,
}

impl Vc {
    /// `wp` over the statements `ss`, whose first loop is loop `base`.
    fn wp_list(&self, ss: &[Stmt], base: usize, q: &Post) -> Option<(F, Vec<F>)> {
        let mut starts = Vec::with_capacity(ss.len());
        let mut at = base;
        for s in ss {
            starts.push(at);
            at += loops(s);
        }
        let mut next = q.next.clone();
        let mut os: Vec<F> = Vec::new();
        for (s, start) in ss.iter().zip(starts).rev() {
            let post = Post { next, ..q.clone() };
            let (qa, oa) = self.wp(s, start, &post)?;
            next = qa;
            os.splice(0..0, oa);
        }
        Some((next, os))
    }

    fn wp(&self, s: &Stmt, base: usize, q: &Post) -> Option<(F, Vec<F>)> {
        Some(match s {
            Stmt::Set(x, e) => (set_f(*x, e, &q.next)?, Vec::new()),
            Stmt::Ite(Ex::Var(x), a, b) => {
                let (qa, mut oa) = self.wp_list(a, base, q)?;
                let (qb, ob) = self.wp_list(b, base + count(a), q)?;
                oa.extend(ob);
                (F::Tru(*x, Box::new(qa), Box::new(qb)), oa)
            }
            Stmt::Ite(..) => return None,
            Stmt::Loop { inv, body, .. } => {
                let tags = &self.tags[base];
                let at = |entry: bool| {
                    move |i: usize| Ob::Inv {
                        n: base,
                        entry,
                        cand: tags[i],
                    }
                };
                let inner = Post {
                    next: all(inv, at(false)),
                    brk: q.next.clone(),
                    cont: all(inv, at(false)),
                    ret: q.ret.clone(),
                };
                let (qb, ob) = self.wp_list(body, base + 1, &inner)?;
                let mut os = vec![imps(inv, qb)];
                os.extend(ob);
                (all(inv, at(true)), os)
            }
            Stmt::Block(body) => self.wp_list(body, base, q)?,
            Stmt::Brk => (q.brk.clone(), Vec::new()),
            Stmt::Cont => (q.cont.clone(), Vec::new()),
            Stmt::Ret(e) => (and(fits(e), q.ret.subst(self.r, &ex_lin(e)?)?), Vec::new()),
            Stmt::Check(c, rule) => (
                and(all(c, |_| Ob::Check(*rule)), q.next.clone()),
                Vec::new(),
            ),
            Stmt::Trap => (ff(Ob::Never), Vec::new()),
        })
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

/// One goal: `0 <= goal` wherever `0 <= h` for each premise `h`.
#[derive(Clone, Debug)]
pub struct Goal {
    pub hyps: Vec<Lin>,
    pub goal: Lin,
    pub ob: Ob,
}

/// A certificate for `0 <= g` from `0 <= h` for each `h` of `hs`: a
/// multiplier per premise, each at least 0, with `g - sum k * h` a constant
/// at least 0, as `Vyrn.Cert.check` decides it.
pub fn certificate(hs: &[Lin], g: &Lin) -> Option<Vec<i128>> {
    let width = (hs.iter().map(|h| h.ts.len()))
        .chain([g.ts.len()])
        .max()
        .unwrap_or(0);
    let row = |l: &Lin, k: i128| -> Option<Row> {
        let mut ts = vec![0; width];
        for (t, v) in ts.iter_mut().zip(&l.ts) {
            *t = v.checked_mul(k)?;
        }
        Some(Row {
            ts,
            c: l.c.checked_mul(k)?,
        })
    };
    let residual = |ks: &[i128]| -> Option<Lin> {
        let mut r = g.clone();
        for (k, h) in ks.iter().zip(hs) {
            if *k != 0 {
                r = r.plus(h, -k);
            }
        }
        Some(r)
    };
    let closes =
        |ks: &[i128]| residual(ks).is_some_and(|r| r.ts.iter().all(|t| *t == 0) && r.c >= 0);
    let none = vec![0; hs.len()];
    if closes(&none) {
        return Some(none);
    }
    // The ranges' constants near 2^63 swamp an elimination that needs
    // none of them, so it tries the premises without them first.
    let small = |h: &Lin| h.c.abs() < 1 << 62;
    let search = |keep: &dyn Fn(&Lin) -> bool| -> Option<Vec<i128>> {
        let used: Vec<usize> = (0..hs.len()).filter(|&i| keep(&hs[i])).collect();
        let mut rows = (used.iter().map(|&i| row(&hs[i], 1))).collect::<Option<Vec<_>>>()?;
        let mut negated = row(g, -1)?;
        negated.c = negated.c.checked_sub(1)?;
        rows.push(negated);
        let why = omega::refute(&rows)?;
        let mu = *why.last()?;
        if mu <= 0 || why.iter().any(|k| k % mu != 0) {
            return None;
        }
        let mut ks = vec![0; hs.len()];
        for (&i, k) in used.iter().zip(&why) {
            ks[i] = k / mu;
        }
        closes(&ks).then_some(ks)
    };
    search(&small).or_else(|| search(&|_| true))
}

/// Whether the logic kernel accepts the proof [`prove`] finds for `body`.
pub fn closes(body: &Body) -> bool {
    if model::prog(body).is_err() {
        return false;
    }
    let _p = vyrn_frontend::prof::phase("vcgen");
    matches!(with_logic(|lg| prove(lg, body)), Some(Ok(())))
}

/// std/logic's export of `Vyrn.toy_sound` and `Vyrn.Toy.refute`, as the
/// image of it the kernel checked. Loaded only for a body `vcgen` reads.
static TOY: &[u8] = include_bytes!("../../vyrn-logic/logic/toy.image");

/// Runs `f` over std/logic's export, loaded once per process.
fn with_logic<T>(f: impl FnOnce(&mut Logic) -> T) -> T {
    static LOGIC: std::sync::OnceLock<std::sync::Mutex<Logic>> = std::sync::OnceLock::new();
    let logic = LOGIC.get_or_init(|| {
        let logic = Logic::from_image(TOY).expect("toy.image is an image vyrn_logic::image wrote");
        std::sync::Mutex::new(logic)
    });
    f(&mut logic
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// What [`prove`] answers: each goal with its certificate, or the first goal
/// none closes.
pub type Proved = Result<(), Goal>;

/// Proves that `body` never traps from an entry its parameters' clauses
/// admit, through the logic kernel: the goals `vcgen` names, each closed by
/// a certificate, and `Vyrn.toy_sound` checked over the model. `Err` holds
/// the first goal no certificate closes; `None` where the body is outside
/// the toy fragment or the kernel refuses the proof.
pub fn prove(lg: &mut Logic, body: &Body) -> Option<Proved> {
    let ss = model::prog(body).ok()?;
    let close = |g: &Goal, _: &str| certificate(&g.hyps, &g.goal).ok_or(());
    match prove_by(lg, body, ss, &close)? {
        Ok(()) => Some(Ok(())),
        Err((g, ())) => Some(Err(g)),
    }
}

/// [`prove`] with each goal closed by `close`, given the goal and its name.
fn prove_by<E>(
    lg: &mut Logic,
    body: &Body,
    ss: Vec<Stmt>,
    close: &dyn Fn(&Goal, &str) -> Result<Vec<i128>, E>,
) -> Option<Result<(), (Goal, E)>> {
    let pre = precondition(body)?;
    let r = body.names.len();
    let mut cands: Vec<Vec<Lin>> = Vec::new();
    candidates(&ss, &pre, &mut Vec::new(), &mut cands);
    let (goals, ss) = loop {
        let mut annotated = ss.clone();
        annotate(&mut annotated, &cands, &mut 0);
        let vc = Vc {
            r,
            tags: tags_of(&ss, &cands),
        };
        let goals = goals(&vc, &annotated, &pre)?;
        let mut dropped = false;
        for g in &goals {
            if let Ob::Inv {
                n, cand: Some(j), ..
            } = g.ob
            {
                if certificate(&g.hyps, &g.goal).is_none() && !cands[n][j].ts.is_empty() {
                    cands[n][j] = constant(0);
                    dropped = true;
                }
            }
        }
        if !dropped {
            break (goals, annotated);
        }
    };
    let loops = lines(&ss);
    let mut certs = Vec::with_capacity(goals.len());
    for g in &goals {
        match close(g, &g.ob.name(&loops)) {
            Ok(ks) => certs.push(ks),
            Err(e) => return Some(Err((g.clone(), e))),
        }
    }
    lg.scoped(|lg| {
        let p = model::term(lg, &ss);
        let pre_t = lg.lins(&pre);
        let post = lg.k("Vyrn.F.tt", 0);
        let int = lg.k("Int", 0);
        let lin = lg.k("Vyrn.Lin", 0);
        let pair = lg.app("Prod", 2, &[int, lin]);
        let certs: Vec<_> = (goals.iter().zip(&certs))
            .map(|(g, ks)| {
                let uses: Vec<_> = (ks.iter().zip(&g.hyps))
                    .filter(|(k, _)| **k > 0)
                    .map(|(k, h)| {
                        let (k, h) = (lg.int(*k), lg.lin(h));
                        lg.app("Prod.mk", 2, &[int, lin, k, h])
                    })
                    .collect();
                let uses = lg.list(pair, &uses);
                lg.app("Vyrn.Cert.sum", 0, &[uses])
            })
            .collect();
        let cert = lg.k("Vyrn.Cert", 0);
        let certs = lg.list(cert, &certs);
        let rn = lg.nat(r as u64);
        let yes = lg.refl_true();
        let proof = lg.app("Vyrn.toy_sound", 0, &[rn, p, pre_t, post, certs, yes]);
        let ty = lg.triple(r, p, pre_t, post);
        lg.check(ty, proof).ok().map(|()| Ok(()))
    })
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

/// Proves `body` as [`prove`] does, each goal closed by the tactics of the
/// `case` its name names and the rest by `omega`, and the logic kernel
/// checking the whole. `Err` holds why it is not proved, for the refusal.
pub fn cases(body: &Body, cases: &[ProofCase]) -> Result<(), String> {
    let ss = model::prog(body).map_err(|why| format!("`vcgen` reads no body with {why}"))?;
    let named = |n: &str| (cases.iter()).find(|c| c.name == n);
    let all: Vec<String> = {
        let pre = precondition(body).ok_or("`vcgen` reads no clause outside the toy fragment")?;
        let vc = Vc {
            r: body.names.len(),
            tags: tags_of(&ss, &vec![Vec::new(); count(&ss)]),
        };
        let gs = goals(&vc, &ss, &pre).ok_or("`vcgen` reads no condition but a comparison")?;
        let loops = lines(&ss);
        let mut names: Vec<String> = Vec::new();
        for g in &gs {
            let n = g.ob.name(&loops);
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    };
    if let Some(c) = cases.iter().find(|c| !all.contains(&c.name)) {
        return Err(format!(
            "no obligation is named `{}`; the body's are {}",
            c.name,
            all.iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let close = |g: &Goal, name: &str| -> Result<Vec<i128>, String> {
        let tactics = named(name).map_or(&[ast::Tactic::Omega][..], |c| &c.tactics[..]);
        for t in tactics {
            if *t != ast::Tactic::Omega {
                return Err(format!(
                    "`{name}` is a linear goal, which only `omega` closes"
                ));
            }
        }
        certificate(&g.hyps, &g.goal).ok_or_else(|| {
            format!(
                "`omega` finds no linear proof of `{name}`, at the goal `{}`",
                said(g, body)
            )
        })
    };
    let out = with_logic(|lg| prove_by(lg, body, ss, &close));
    match out {
        Some(Ok(())) => Ok(()),
        Some(Err((_, why))) => Err(why),
        None => Err("the logic kernel refuses the proof `vcgen` built".into()),
    }
}

/// `g` in Vyrn: its premises, then `|-` and its conclusion, each `l >= 0`
/// over the body's names.
fn said(g: &Goal, body: &Body) -> String {
    let lin = |l: &Lin| {
        let mut out = String::new();
        for (x, k) in l.ts.iter().enumerate().filter(|(_, k)| **k != 0) {
            let name = match body.names.get(x) {
                Some(_) => body
                    .spoken(vyrn_frontend::core::Name(x as u32))
                    .into_owned(),
                None => "value".to_string(),
            };
            let sign = match (out.is_empty(), *k < 0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            match k.abs() {
                1 => out += &format!("{sign}{name}"),
                a => out += &format!("{sign}{a} * {name}"),
            }
        }
        match (out.is_empty(), l.c) {
            (true, c) => format!("{c} >= 0"),
            (false, 0) => format!("{out} >= 0"),
            (false, c) if c < 0 => format!("{out} >= {}", -c),
            (false, c) => format!("{out} + {c} >= 0"),
        }
    };
    let hyps: Vec<String> = g.hyps.iter().map(lin).collect();
    format!("{} |- {}", hyps.join(", "), lin(&g.goal))
}

/// The goals of `ss` from `pre`, in `Vyrn.goalsAll`'s order; `None` where a
/// statement is outside what `Vyrn.wp` covers.
fn goals(vc: &Vc, ss: &[Stmt], pre: &[Lin]) -> Option<Vec<Goal>> {
    let q = Post {
        next: ff(Ob::Never),
        brk: ff(Ob::Never),
        cont: ff(Ob::Never),
        ret: F::Tt,
    };
    let (q, os) = vc.wp_list(ss, 0, &q)?;
    let mut out = Vec::new();
    for f in std::iter::once(imps(pre, q)).chain(os) {
        f.goals(&mut Vec::new(), &mut out)?;
    }
    Some(out)
}

/// What every entry of `body` holds: its parameters' clauses.
fn precondition(body: &Body) -> Option<Vec<Lin>> {
    let promised = (body.promises.iter())
        .filter(|(n, _)| body.params.contains(n))
        .flat_map(|(_, p)| &p.atoms);
    let lins = (body.assumes.iter().chain(promised))
        .map(model::atom_lins)
        .collect::<Option<Vec<_>>>()?;
    Some(lins.concat())
}

/// Each loop's candidates, in source order: the precondition, and the bound
/// each literal store before the loop in its list gives a local.
fn candidates(
    ss: &[Stmt],
    pre: &[Lin],
    before: &mut Vec<(usize, i128)>,
    cands: &mut Vec<Vec<Lin>>,
) {
    for s in ss {
        match s {
            Stmt::Set(x, Ex::Lit(c)) => before.push((*x, *c)),
            Stmt::Set(x, _) => before.retain(|(y, _)| y != x),
            Stmt::Loop { body, .. } => {
                let mut c: Vec<Lin> = pre.to_vec();
                for (x, v) in before.iter() {
                    c.push(Lin::var(*x, 1).shift(-v));
                    c.push(Lin::var(*x, -1).shift(*v));
                }
                cands.push(c);
                candidates(body, pre, &mut Vec::new(), cands);
                let written = writes(body);
                before.retain(|(y, _)| !written.contains(y));
            }
            Stmt::Ite(_, a, b) => {
                candidates(a, pre, &mut before.clone(), cands);
                candidates(b, pre, &mut before.clone(), cands);
                let mut written = writes(a);
                written.extend(writes(b));
                before.retain(|(y, _)| !written.contains(y));
            }
            Stmt::Block(b) => candidates(b, pre, before, cands),
            _ => {}
        }
    }
}

fn writes(ss: &[Stmt]) -> Vec<usize> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Set(x, _) => out.push(*x),
            Stmt::Loop { body, .. } | Stmt::Block(body) => out.extend(writes(body)),
            Stmt::Ite(_, a, b) => {
                out.extend(writes(a));
                out.extend(writes(b));
            }
            _ => {}
        }
    }
    out
}

/// Appends each loop's live candidates to its invariant.
fn annotate(ss: &mut [Stmt], cands: &[Vec<Lin>], n: &mut usize) {
    for s in ss {
        match s {
            Stmt::Loop { inv, body, .. } => {
                inv.extend(cands[*n].iter().filter(|l| !l.ts.is_empty()).cloned());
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
/// annotated invariant.
fn tags_of(ss: &[Stmt], cands: &[Vec<Lin>]) -> Vec<Vec<Option<usize>>> {
    let mut own = Vec::new();
    fn walk(ss: &[Stmt], own: &mut Vec<usize>) {
        for s in ss {
            match s {
                Stmt::Loop { inv, body, .. } => {
                    own.push(inv.len());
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
    (own.iter().zip(cands))
        .map(|(k, c)| {
            let live = (c.iter().enumerate()).filter(|(_, l)| !l.ts.is_empty());
            std::iter::repeat_n(None, *k)
                .chain(live.map(|(j, _)| Some(j)))
                .collect()
        })
        .collect()
}

/// How a run of statements ends, as `Vyrn.Stmt.run` decides it: where
/// control goes, a trap (at a check of the rule it names, `None` for a trap
/// row), or out of fuel.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Next,
    Brk,
    Cont,
    Ret(i64),
    Trap(Option<Raises>),
    Out,
}

fn eval(e: &Ex, env: &[i64]) -> i64 {
    let at = |i: usize, a: &[Ex]| eval(&a[i], env);
    let truth = |v: i64| v != 0;
    match e {
        Ex::Var(x) => env[*x],
        Ex::Lit(v) => *v as i64,
        Ex::Op(op, a) => match *op {
            "Vyrn.Ex.add" => at(0, a).wrapping_add(at(1, a)),
            "Vyrn.Ex.sub" => at(0, a).wrapping_sub(at(1, a)),
            "Vyrn.Ex.mul" => at(0, a).wrapping_mul(at(1, a)),
            "Vyrn.Ex.neg" => at(0, a).wrapping_neg(),
            "Vyrn.Ex.lt" => i64::from(at(0, a) < at(1, a)),
            "Vyrn.Ex.le" => i64::from(at(0, a) <= at(1, a)),
            "Vyrn.Ex.eq" => i64::from(at(0, a) == at(1, a)),
            "Vyrn.Ex.ne" => i64::from(at(0, a) != at(1, a)),
            "Vyrn.Ex.and" => i64::from(truth(at(0, a)) && truth(at(1, a))),
            "Vyrn.Ex.or" => i64::from(truth(at(0, a)) || truth(at(1, a))),
            _ => i64::from(!truth(at(0, a))),
        },
    }
}

fn holds(ls: &[Lin], env: &[i64]) -> bool {
    ls.iter().all(|l| {
        let dot: i128 = (l.ts.iter().enumerate())
            .map(|(i, k)| k * i128::from(env[i]))
            .sum();
        l.c + dot >= 0
    })
}

/// The run of `ss` from `env` with `fuel` turns, as `Vyrn.Stmt.run` takes
/// them; a check of a rule `skip` names passes.
fn run(ss: &[Stmt], env: &mut Vec<i64>, fuel: u64, skip: Option<Raises>) -> End {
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
            Stmt::Check(c, rule) => match holds(c, env) || skip == Some(*rule) {
                true => End::Next,
                false => End::Trap(Some(*rule)),
            },
            Stmt::Trap => End::Trap(None),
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

/// A call that breaks a body's result clause: its arguments by slot, the
/// value it returns past the failed check, and the check's line.
#[derive(Debug)]
pub struct Refuted {
    pub args: Vec<(usize, i64)>,
    pub value: i64,
    pub line: usize,
}

/// A call of `body` from arguments its parameters' clauses admit whose
/// return breaks the result clause, found by running sampled arguments and
/// confirmed by the logic kernel's check of `Vyrn.Toy.refute`; `None` where
/// no sample breaks it, or the body is outside the toy fragment.
pub fn refute(body: &Body) -> Option<Refuted> {
    let ss = model::prog(body).ok()?;
    let pre = precondition(body)?;
    let params: Vec<usize> = body.params.iter().map(|n| n.index()).collect();
    let choices: Vec<Vec<i64>> = (params.iter())
        .map(|&x| match body.names[x].ty {
            vyrn_frontend::ast::Type::Bool => vec![0, 1],
            _ => values(x, &pre),
        })
        .collect();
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
        let mut env = vec![0; body.names.len()];
        for (x, v) in &args {
            env[*x] = *v;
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
        return confirm(&ss, &pre, body.names.len(), &args).then_some(Refuted {
            args,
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
fn values(x: usize, pre: &[Lin]) -> Vec<i64> {
    let mut out = vec![0, 1, 2, 3, -1, 10];
    for l in pre {
        let alone = (l.ts.iter().enumerate()).all(|(i, k)| i == x || *k == 0);
        let Some(&k) = l.ts.get(x).filter(|k| **k != 0 && alone) else {
            continue;
        };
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

/// Whether the logic kernel accepts `Vyrn.Toy.refute` for the run of `ss`
/// from `args`.
fn confirm(ss: &[Stmt], pre: &[Lin], r: usize, args: &[(usize, i64)]) -> bool {
    with_logic(|lg| {
        lg.scoped(|lg| {
            let p = model::term(lg, ss);
            let pre = lg.lins(pre);
            let post = lg.k("Vyrn.F.tt", 0);
            let s = lg.state(args);
            let f = lg.nat(FUEL);
            let t = lg.k("Vyrn.Trap.check", 0);
            let (ctl, env) = (lg.k("Vyrn.Ctl", 0), lg.k("Vyrn.Env", 0));
            let pair = lg.app("Prod", 2, &[ctl, env]);
            let trap = lg.app("Vyrn.Outcome.trap", 0, &[pair, t]);
            let outcome = lg.app("Vyrn.Outcome", 0, &[pair]);
            let hrun = lg.refl(outcome, trap);
            let yes = lg.refl_true();
            let rn = lg.nat(r as u64);
            let proof = lg.app(
                "Vyrn.Toy.refute",
                0,
                &[rn, p, pre, post, s, f, t, hrun, yes],
            );
            let triple = lg.triple(r, p, pre, post);
            let not = lg.app("Not", 0, &[triple]);
            lg.check(not, proof).is_ok()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(c: i128, ts: &[i128]) -> Lin {
        Lin { c, ts: ts.to_vec() }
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
        let ks = certificate(&hs, &g).expect("a certificate");
        assert_eq!(ks[0], 1);
    }
}
