//! A body's statements and claims, written as terms of std/logic/body-model.

use super::*;

/// The statements `ss` as the model's, each word and array they name added to
/// `slots` and `arrays`.
struct Lower<'a> {
    t: &'a Typing,
    slots: std::collections::BTreeSet<usize>,
    arrays: std::collections::BTreeSet<usize>,
    /// How many loops are lowered.
    loops: usize,
}

impl Lower<'_> {
    fn ex(&mut self, e: &Ex) {
        match e {
            Ex::Var(x) => drop(self.slots.insert(*x)),
            Ex::Lit(_) => {}
            Ex::Len(a) => drop(self.arrays.insert(*a)),
            Ex::Get(a, i) => {
                self.arrays.insert(*a);
                self.ex(i);
            }
            Ex::Div(a, _) | Ex::Fit(_, _, a) => self.ex(a),
            Ex::Rel(_, a, b) => {
                self.ex(a);
                self.ex(b);
            }
            Ex::Call(_, ars, xs) => {
                self.arrays.extend(ars);
                self.slots.extend(xs);
            }
            Ex::Op(_, args) => args.iter().for_each(|a| self.ex(a)),
        }
    }

    fn atom(&mut self, c: usize, own: &[usize]) {
        if let Some((_, x, y)) = model::rel_parts(c) {
            self.atom(x, own);
            return self.atom(y, own);
        }
        let mut local = |x: usize| {
            if !own.contains(&x) {
                self.slots.insert(x);
            }
        };
        match model::atomic(c) {
            Atomic::Local(x) => local(x),
            Atomic::Read { a, r, j } => {
                if r == 1 {
                    local(j);
                }
                self.arrays.insert(a);
            }
        }
    }

    fn poly(&mut self, p: &Poly, own: &[usize]) {
        for c in p.ts.keys().flatten() {
            self.atom(*c, own);
        }
    }

    fn claim(&mut self, ls: &[Poly], qs: &[Quant], own: &[usize]) {
        for p in ls {
            self.poly(p, own);
        }
        for q in qs {
            let mut own = own.to_vec();
            for p in q.guard.iter().chain([&q.lo, &q.hi]) {
                self.poly(p, &own);
            }
            own.push(q.k);
            for (j, lo) in &q.inner {
                self.poly(lo, &own);
                own.push(*j);
            }
            for p in &q.body {
                self.poly(p, &own);
            }
        }
    }

    fn list(&mut self, ss: &[Stmt], out: &mut Vec<Do>) -> Res<()> {
        ss.iter().try_for_each(|s| self.stmt(s, out))
    }

    fn stmt(&mut self, s: &Stmt, out: &mut Vec<Do>) -> Res<()> {
        match s {
            Stmt::Set(x, e) => self.set(*x, e, out)?,
            Stmt::Ite(c, a, b) => {
                self.ex(c);
                let (mut l, mut r) = (Vec::new(), Vec::new());
                self.list(a, &mut l)?;
                self.list(b, &mut r)?;
                out.push(Do::Ite(c.clone(), l, r));
            }
            Stmt::Loop {
                inv, quants, body, ..
            } => {
                self.claim(inv, quants, &[]);
                let n = self.loops;
                self.loops += 1;
                let mut inner = Vec::new();
                self.list(body, &mut inner)?;
                let (mut words, mut arrays) = (Vec::new(), Vec::new());
                writes(&inner, &mut words, &mut arrays);
                words.sort_unstable();
                words.dedup();
                arrays.sort_unstable();
                arrays.dedup();
                inner.insert(0, self.typed(&words, &arrays));
                out.push(Do::Loop {
                    n,
                    inv: inv.clone(),
                    quants: quants.clone(),
                    words,
                    arrays,
                    body: inner,
                });
            }
            Stmt::Block(ss) => self.list(ss, out)?,
            Stmt::Brk => out.push(Do::Break),
            Stmt::Cont => out.push(Do::Continue),
            Stmt::Ret(e) => {
                self.ex(e);
                out.push(Do::Ret(e.clone()));
            }
            Stmt::Check(ls, rule, row) => {
                self.claim(ls, &[], &[]);
                out.push(Do::Check(
                    ls.clone(),
                    Ob::Check(*rule),
                    row.first().copied(),
                ));
            }
            Stmt::Store(a, i, e) => {
                let j = vcgen::ex_poly(i)?;
                let len = Poly::var(model::len_at(*a)?, 1);
                let bounds = vec![j.clone(), len.plus(&j, -1).shift(-1)];
                self.claim(&bounds, &[], &[]);
                self.ex(i);
                self.ex(e);
                let ob = Ob::Check(Raises::Row(Rule::ArrayIndex));
                out.push(Do::Check(bounds, ob, None));
                out.push(Do::Put(*a, i.clone(), e.clone()));
            }
            Stmt::Push(a, e) => {
                let len = Poly::var(model::len_at(*a)?, 1);
                self.arrays.insert(*a);
                self.ex(e);
                // An array of the greatest length runs out of memory.
                let room = len.scale(-1).shift(i128::from(i64::MAX) - 1);
                out.push(Do::Suppose(vec![room], Vec::new()));
                out.push(Do::Push(*a, e.clone()));
            }
            Stmt::Pop(a) => {
                self.arrays.insert(*a);
                out.push(Do::DropLast(*a));
            }
            Stmt::Forget(a) => {
                self.arrays.insert(*a);
                out.push(Do::Forget(Vec::new(), vec![*a]));
                out.push(self.typed(&[], &[*a]));
            }
            Stmt::Trap => out.push(Do::Check(vec![Poly::constant(-1)], Ob::Never, None)),
            Stmt::Assume(ls, qs) => {
                self.claim(ls, qs, &[]);
                out.push(Do::Suppose(ls.clone(), qs.clone()));
            }
        }
        Some(())
    }

    fn set(&mut self, x: usize, e: &Ex, out: &mut Vec<Do>) -> Res<()> {
        self.slots.insert(x);
        self.ex(e);
        let any = |out: &mut Vec<Do>| {
            let w = vcgen::win_t(e, self.t);
            let own = self.t.slot(x);
            let w = (w.0.max(own.0), w.1.min(own.1));
            // Words that turn unknown one after the other do so in one step:
            // the kernel goes through the whole state for each step.
            if let [.., Do::Forget(xs, _), Do::Typed(ws, _)] = &mut out[..] {
                if ws.iter().map(|w| w.0).eq(xs.iter().copied()) && !xs.contains(&x) {
                    xs.push(x);
                    ws.push((x, w));
                    return;
                }
            }
            out.push(Do::Forget(vec![x], Vec::new()));
            out.push(Do::Typed(vec![(x, w)], Vec::new()));
        };
        match e {
            Ex::Call(..) => any(out),
            e if plain(e) => out.push(Do::Set(x, e.clone())),
            _ => any(out),
        }
        Some(())
    }

    fn typed(&self, xs: &[usize], ars: &[usize]) -> Do {
        Do::Typed(
            xs.iter().map(|x| (*x, self.t.slot(*x))).collect(),
            ars.iter().map(|a| (*a, self.t.elems(*a))).collect(),
        )
    }
}

/// Whether the model has an expression for `e`.
pub(super) fn plain(e: &Ex) -> bool {
    match e {
        Ex::Var(_) | Ex::Lit(_) | Ex::Len(_) => true,
        Ex::Get(_, i) => plain(i),
        Ex::Div(a, _) | Ex::Fit(_, _, a) => plain(a),
        Ex::Rel(_, a, b) => plain(a) && plain(b),
        Ex::Call(..) => false,
        Ex::Op(_, args) => args.iter().all(plain),
    }
}

fn writes(ds: &[Do], xs: &mut Vec<usize>, ars: &mut Vec<usize>) {
    for d in ds {
        match d {
            Do::Set(x, _) => xs.push(*x),
            Do::Put(a, ..) | Do::Push(a, _) | Do::DropLast(a) => ars.push(*a),
            Do::Forget(ys, brs) => {
                xs.extend(ys);
                ars.extend(brs);
            }
            Do::Ite(_, a, b) => {
                writes(a, xs, ars);
                writes(b, xs, ars);
            }
            Do::Loop { body, .. } => writes(body, xs, ars),
            _ => {}
        }
    }
}

/// A goal no search closed.
#[derive(Clone, Debug)]
pub struct Miss {
    pub ob: Ob,
    /// The check row it is of, where one states it.
    pub row: Option<Site>,
    /// Which fact of the row, or of the loop's invariant, it is.
    pub nth: usize,
    /// The goal under what the walk knows there, in Vyrn.
    pub goal: String,
    /// Values of the names it reads that keep what the walk knows and break
    /// it, where a small search finds them.
    pub breaks: Vec<(String, i128)>,
}

/// How [`prove`] answers.
#[derive(Debug)]
pub enum Answer {
    Proved,
    /// The model has no step for a statement, or the body has more goals
    /// than a proof may: the goals no search closed until then.
    Unread(Vec<Miss>),
    /// The goals no search closed.
    Open(Vec<Miss>),
    /// The kernel refuses the proof.
    Refused(String),
}

/// What [`prove`] shows of a body.
pub struct Claim<'a> {
    pub ss: &'a [Stmt],
    /// What holds where the body starts.
    pub pre: &'a [Poly],
    /// What holds of the result, in slot `r`.
    pub post: &'a [Quant],
    pub r: usize,
    pub typing: &'a Typing,
    /// The candidate each entry of each loop's invariant is.
    pub tags: &'a [Vec<Option<usize>>],
    /// The most its searches may read, at most [`WORK`].
    pub most: usize,
    /// Whether the walk goes past a check row it cannot show, as past a
    /// candidate, so that one walk names each.
    pub every: bool,
    /// What a certificate for an obligation may read.
    pub reach: &'a dyn Fn(Ob) -> Reach,
    /// How a refusal spells the body's names.
    pub say: &'a dyn Fn(Part) -> Option<String>,
    /// Whether a local holds a length.
    pub length: &'a dyn Fn(usize) -> bool,
}

/// What a build's profile calls the walks: its count is what their searches
/// read of [`WORK`], the same on every machine.
const FACTS_READ: &str = "vcgen: facts read";

/// Whether the kernel accepts the proof the walk writes of `c`.
pub fn prove(c: &Claim) -> Answer {
    let walked = walk(c, |w, ds| {
        let whole = prof::steps(FACTS_READ, || (w.whole(ds), w.work));
        // A round that ends early still tells which goals failed.
        if w.work <= w.most && !w.failed.is_empty() {
            return Answer::Open(std::mem::take(&mut w.failed));
        }
        match whole.map(|(ty, proof)| w.lg.check(ty, proof)) {
            Some(Ok(())) => Answer::Proved,
            Some(Err(why)) => Answer::Refused(why),
            None => Answer::Unread(std::mem::take(&mut w.failed)),
        }
    });
    walked.unwrap_or(Answer::Unread(Vec::new()))
}

/// The obligations of `c`, in the order a walk meets them; `None` where the
/// model has no step for a statement.
pub fn obligations(c: &Claim) -> Option<Vec<Ob>> {
    walk(c, |w, ds| {
        w.naming = true;
        w.whole(ds).map(|_| std::mem::take(&mut w.met))
    })?
}

/// Runs `f` over the statements of `c` as the model has them.
pub(super) fn walk<T>(c: &Claim, f: impl FnOnce(&mut Walk, &[Do]) -> T) -> Option<T> {
    let mut low = Lower {
        t: c.typing,
        slots: Default::default(),
        arrays: Default::default(),
        loops: 0,
    };
    low.claim(c.pre, &[], &[]);
    low.claim(&[], c.post, &[c.r]);
    let mut body = Vec::new();
    low.list(c.ss, &mut body)?;
    let slots: Vec<usize> = low.slots.iter().copied().collect();
    let arrays: Vec<usize> = low.arrays.iter().copied().collect();
    let mut ds = vec![
        low.typed(&slots, &arrays),
        Do::Suppose(c.pre.to_vec(), Vec::new()),
    ];
    ds.append(&mut body);
    Some(with_logic(|lg| {
        lg.scoped(|lg| f(&mut Walk::new(lg, c, &slots, &arrays), &ds))
    }))
}
