//! One run of a body, evaluated by the kernel over the same model the
//! proofs are stated in.
//!
//! The model's `World` is a local here, so the kernel evaluates a run up to
//! the first thing the world decides. That is the claim of a `Check` or a
//! `Suppose`: where every value it reads is known, it holds or fails by
//! evaluation, an honest world decides it so, and the run goes on. An overflow
//! is the machine's, by the model's `wrapping`. A run that reads an unknown
//! value, such as a call's result, has no answer.

use super::*;

/// What a run ends with.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    Gave(i128),
    Trapped,
    /// Out of turns, or past a `Suppose` that fails.
    Short,
    /// The run reads a value the model leaves unknown.
    Unknown,
}

/// What the run of `ss` ends with, from the state that holds each `(slot,
/// value)` of `args` and 0 or no element elsewhere, with `fuel` turns for
/// each loop.
pub fn ends(ss: &[Stmt], args: &[(usize, i64)], fuel: u64) -> Ended {
    let ended = started(ss, args, |w, _, run| {
        // Left unknown, the turns stop the evaluation at each, where what the
        // locals hold is evaluated: a run keeps no turn it is past.
        let nat = w.lg.k(vyrn_logic::NAT[0], 0);
        let left = w.local(nat);
        let at = w.lg.store().app(run, left);
        w.replayed(at, Turns::Left(left, fuel)).0
    });
    ended.unwrap_or(Ended::Unknown)
}

/// Whether the kernel accepts the proof that `ss` traps from `args`, in every
/// honest world whose overflows are the machine's, and whatever is asked of
/// the run.
pub fn traps(ss: &[Stmt], args: &[(usize, i64)], fuel: u64) -> bool {
    let proved = started(ss, args, |w, honest, run| {
        let fuel = w.lg.nat(fuel);
        let run = w.lg.store().app(run, fuel);
        let posts = w.lg.k(&format!("{MODEL}.Posts"), 0);
        let q = w.local(posts);
        let ends = w.model("ends", &[run, q]);
        let h = w.local(ends);
        let (Ended::Trapped, Some(p)) = w.replayed(ends, Turns::Proved(honest, h)) else {
            return false;
        };
        let binds = [w.w, honest, q, h];
        let no = w.lg.k(vyrn_logic::FALSE, 0);
        let (ty, proof) = (w.bind(true, &binds, no), w.bind(false, &binds, p));
        w.lg.check(ty, proof).is_ok()
    });
    proved.unwrap_or(false)
}

/// What an evaluation of a run goes by.
enum Turns {
    /// The local that stands for the turns left, and how many they are.
    Left(ExprId, u64),
    /// The world's honesty and a proof of what is evaluated.
    Proved(ExprId, ExprId),
}

/// `f` of the walk, the honesty of its world and the run of `ss` from `args`
/// but for its turns.
fn started<T>(
    ss: &[Stmt],
    args: &[(usize, i64)],
    f: impl FnOnce(&mut Walk, ExprId, ExprId) -> T,
) -> Option<T> {
    let claim = Claim {
        ss,
        pre: &[],
        post: &[],
        r: 0,
        typing: &Typing::default(),
        tags: &[],
        every: false,
        reach: &|_| Reach::Linear,
        most: super::WORK,
        say: &|_| None,
        length: &|_| false,
    };
    walk(&claim, |w, ds| {
        w.w = w.local(w.n.world);
        let honest = w.model("honest", &[w.w]);
        let honest = w.local(honest);
        // The state is given, so nothing is assumed of it.
        let step = w.steps(&ds[2..])?;
        let mut s = State {
            words: Vec::new(),
            arrays: Vec::new(),
            clock: w.lg.nat(0),
        };
        for x in w.slots {
            let v = args.iter().find(|a| a.0 == *x).map_or(0, |a| a.1);
            s.words.push(w.int(i128::from(v)));
        }
        let nil = w.items(w.n.int, &[]);
        let nil = w.seq(nil, Write::Base);
        s.arrays = vec![nil; w.arrays.len()];
        let at = w.state(&s);
        let world = w.model("wrapping", &[w.w]);
        let run = w.model("outcomeOf", &[world, step, at]);
        Some(f(w, honest, run))
    })?
}

impl Walk<'_> {
    /// What the run `at`, or the claim of one `at`, comes to, each thing the
    /// world decides decided as it holds. Given the world's honesty and a
    /// proof of `at`, also a proof of what it comes to.
    fn replayed(&mut self, mut at: ExprId, mut by: Turns) -> (Ended, Option<ExprId>) {
        loop {
            let Some(v) = self.lg.whnf(&self.locals, at) else {
                return (Ended::Unknown, None);
            };
            if let Some(e) = self.ended(v) {
                return (e, None);
            }
            // The end of a trap is the claim `false`, of a short run `true`.
            if let Turns::Proved(_, held) = by {
                match self.judged(v, held) {
                    Some((false, no)) => return (Ended::Trapped, Some(no)),
                    Some((true, _)) => return (Ended::Short, None),
                    None => {}
                }
            }
            let Some((v, asked)) = self.asks(v) else {
                return (Ended::Unknown, None);
            };
            if let Turns::Left(f, n) = &mut by {
                if asked == *f {
                    if *n == 0 {
                        return (Ended::Short, None);
                    }
                    *n -= 1;
                    let f = *f;
                    let v = self.settled(v);
                    let more = self.lg.app(vyrn_logic::NAT[2], 0, &[f]);
                    at = self
                        .lg
                        .store()
                        .replace(v, &mut |_, x, _| (x == f).then_some(more));
                    continue;
                }
            }
            let (_, claim) = self.lg.store().spine(asked);
            let Some(&p) = claim.first() else {
                return (Ended::Unknown, None);
            };
            let h = self.local(p);
            let Some((yes, shown)) = self.judged(p, h) else {
                return (Ended::Unknown, None);
            };
            let to = if yes { self.n.yes } else { self.n.no };
            // `v` as a function of what the world answers. Its types ask by
            // the definition's name, which evaluation leaves in them.
            let decided = self.lg.k(&format!("{MODEL}.decided"), 0);
            let b = self.local(self.n.bool_ty);
            let put = |st: &mut vyrn_logic::Store, x: ExprId, _: u32| {
                let named = || match st.node(x) {
                    Expr::App(f, q) if q == p => {
                        matches!(st.node(f), Expr::App(g, _) if g == decided)
                    }
                    _ => false,
                };
                (x == asked || named()).then_some(b)
            };
            let of = self.lg.store().replace(v, &mut { put });
            let of = self.bind(false, &[b], of);
            at = self.lg.store().apps(of, &[to]);
            if let Turns::Proved(honest, held) = &mut by {
                let said = match yes {
                    true => self.model("decidedAs", &[self.w, p, *honest, shown]),
                    false => {
                        let not = self.bind(false, &[h], shown);
                        self.model("decidedNot", &[self.w, p, *honest, not])
                    }
                };
                *held = self.model("answered", &[asked, to, of, said, *held]);
            }
        }
    }

    /// `v`, each state in it evaluated.
    fn settled(&mut self, v: ExprId) -> ExprId {
        let mut states = Vec::new();
        let mut seen = vyrn_frontend::hash::QuickSet::default();
        self.states(v, &mut seen, &mut states);
        let mut to = QuickMap::default();
        for s in states {
            if let Some(at) = self.plain_state(s) {
                to.insert(s, at);
            }
        }
        (self.lg.store()).replace(v, &mut |_, x, _| to.get(&x).copied())
    }

    /// The outermost terms of `v` that make a state and read no bound name.
    fn states(
        &mut self,
        v: ExprId,
        seen: &mut vyrn_frontend::hash::QuickSet<ExprId>,
        out: &mut Vec<ExprId>,
    ) {
        if !seen.insert(v) {
            return;
        }
        if self.lg.store().bvars(v) == 0 {
            let made = self.ctor(v).and_then(|(n, args)| {
                let arity = match n.strip_prefix(MODEL)? {
                    ".State.mk" | ".setWord" | ".setArray" => 3,
                    ".forgotten" => 4,
                    _ => return None,
                };
                (args.len() == arity).then_some(())
            });
            if made.is_some() {
                out.push(v);
                return;
            }
        }
        match self.lg.store().node(v) {
            Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => {
                self.states(a, seen, out);
                self.states(b, seen, out);
            }
            Expr::Let(a, b, c) => {
                for x in [a, b, c] {
                    self.states(x, seen, out);
                }
            }
            Expr::Proj(_, _, x) => self.states(x, seen, out),
            _ => {}
        }
    }

    /// The state `s`, each number it holds a literal where it evaluates to one.
    fn plain_state(&mut self, s: ExprId) -> Option<ExprId> {
        let v = self.lg.whnf(&self.locals, s)?;
        let (_, args) = self.ctor(v)?;
        let &[words, arrays, clock] = &args[..] else {
            return None;
        };
        let (words, arrays) = (self.literal(words)?, self.literal(arrays)?);
        Some(self.model("State.mk", &[words, arrays, clock]))
    }

    /// The tree, list or number `e`, as [`Walk::plain_state`] has it.
    fn literal(&mut self, e: ExprId) -> Option<ExprId> {
        let v = self.lg.whnf(&self.locals, e)?;
        let Some((name, mut args)) = self.ctor(v) else {
            return Some(v);
        };
        if vyrn_logic::INT[1..].contains(&&*name) {
            return Some(match self.number(v) {
                Some(n) => self.int(n).e,
                None => v,
            });
        }
        let (parts, head) = match name.rsplit_once('.')?.1 {
            "Leaf" | "Fork" | "Cons" | "Nil" => (1, self.lg.store().spine(v).0),
            _ => return Some(v),
        };
        // The first argument is the type of what it holds.
        for x in &mut args[parts..] {
            *x = self.literal(*x)?;
        }
        Some(self.lg.store().apps(head, &args))
    }

    /// What the evaluated outcome or claim of one `v` says, where it is one.
    fn ended(&mut self, v: ExprId) -> Option<Ended> {
        let (name, args) = self.ctor(v)?;
        Some(match name.strip_prefix(MODEL).unwrap_or(&name) {
            ".Outcome.Trap" => Ended::Trapped,
            ".Outcome.Out" => Ended::Short,
            ".Outcome.Done" => {
                let went = self.lg.whnf(&self.locals, args[0])?;
                match self.ctor(went)? {
                    (n, v) if n.ends_with(".Went.Gave") => {
                        self.number(v[0]).map_or(Ended::Unknown, Ended::Gave)
                    }
                    _ => Ended::Unknown,
                }
            }
            _ => return None,
        })
    }

    /// The constant `v` applies, by name, and its arguments.
    fn ctor(&mut self, v: ExprId) -> Option<(String, Vec<ExprId>)> {
        let st = self.lg.store();
        let (head, args) = st.spine(v);
        let (name, _) = st.head_const(head)?;
        Some((st.show_name(name), args))
    }

    /// The integer `e` evaluates to.
    fn number(&mut self, e: ExprId) -> Option<i128> {
        let v = self.lg.whnf(&self.locals, e)?;
        let (name, args) = self.ctor(v)?;
        let n = self.lg.nat_value(&self.locals, *args.first()?)?;
        match &*name {
            n if n == vyrn_logic::INT[1] => Some(0),
            n if n == vyrn_logic::INT[2] => Some(-1),
            _ => None,
        }
        .map(|sign| if sign == 0 { n } else { -1 - n })
    }

    /// `v`, which evaluates no further, with what the world is asked in
    /// sight, and that.
    fn asks(&mut self, v: ExprId) -> Option<(ExprId, ExprId)> {
        let (head, mut args) = self.lg.store().spine(v);
        if args.is_empty() && matches!(self.lg.store().node(v), Expr::FVar(_)) {
            return Some((v, v));
        }
        if let Expr::Proj(of, i, x) = self.lg.store().node(head) {
            if x == self.w {
                // `decides` is the one field a claim is asked of.
                return (i == DECIDES && args.len() == 1).then_some((v, v));
            }
            let x = self.lg.whnf(&self.locals, x)?;
            let (x, asked) = self.asks(x)?;
            let st = self.lg.store();
            let head = st.mk(Expr::Proj(of, i, x));
            return Some((st.apps(head, &args), asked));
        }
        let major = self.lg.major(head)?;
        let m = self.lg.whnf(&self.locals, *args.get(major)?)?;
        let (m, asked) = self.asks(m)?;
        args[major] = m;
        Some((self.lg.store().apps(head, &args), asked))
    }

    /// Whether `p`, a conjunction of equations of closed `Bool`s, holds: with
    /// a proof of it, or with one of `False` from its proof `h`.
    fn judged(&mut self, p: ExprId, h: ExprId) -> Option<(bool, ExprId)> {
        let p = self.lg.whnf(&self.locals, p)?;
        let (name, args) = self.ctor(p)?;
        match (&*name, &args[..]) {
            (vyrn_logic::AND, &[a, b]) => {
                let (l, r) = (self.side(0, h), self.side(1, h));
                let (yes, x) = self.judged(a, l)?;
                if !yes {
                    return Some((false, x));
                }
                let (yes, y) = self.judged(b, r)?;
                Some((yes, if yes { self.pair(a, b, x, y) } else { y }))
            }
            (vyrn_logic::FALSE, _) => Some((false, h)),
            (vyrn_logic::EQ, &[ty, a, b]) if ty == self.n.bool_ty => {
                let [a, b] = [a, b].map(|x| self.lg.whnf(&self.locals, x));
                let (a, b) = (a?, b?);
                let known = |x| x == self.n.yes || x == self.n.no;
                if !known(a) || !known(b) {
                    return None;
                }
                if a == b {
                    return Some((true, self.lg.refl(ty, a)));
                }
                let no = self.lg.k(vyrn_logic::FALSE, 0);
                let by = if a == self.n.yes { "clash" } else { "clashed" };
                Some((false, self.model(by, &[no, h])))
            }
            _ => None,
        }
    }
}

/// The place of `decides` among the fields of `World`.
const DECIDES: u32 = 5;
