//! Goals a decision settles, and what a hypothesis over `Bool`s says.

use super::*;

/// std/logic's `if` on a `Bool`: `@choose.{u} T c yes no`.
pub const CHOOSE: &str = "std.logic.choose";

/// std/logic's `&&`, `||`, `==>` and `!` on `Bool`, as a body reads them.
pub const BOTH: &str = "std.logic.both";

pub const ANY: &str = "std.logic.any";

pub const IMPLIES: &str = "std.logic.implies";

pub const FLIP: &str = "std.logic.flip";

/// The member of `Eq` a body's `==` calls.
pub(super) const EQUALS: &str = "eq";

/// std/logic's `==` on `Bool`.
pub const AGREE: &str = "std.logic.agree";

/// A `Bool` that decides a proposition: `to` proves `p ==> b == true`, and
/// `from` its converse.
#[derive(Clone, Copy)]
pub(super) struct Decision {
    pub(super) b: ExprId,
    pub(super) p: ExprId,
    pub(super) to: ExprId,
    pub(super) from: ExprId,
}

/// The names a decision reads.
#[derive(Clone, Copy)]
pub(super) struct Deciding {
    pub(super) choose: Name,
    pub(super) both: Name,
    pub(super) any: Name,
    pub(super) implies: Name,
    pub(super) flip: Name,
    not: Name,
    and: Name,
    or: Name,
    pub(super) on: Name,
    pub(super) off: Name,
}

/// What a proposition `omega` reads states of two values: they are equal,
/// or `a.less(b)` answers `holds`, spelled as an equation or as the negation
/// of the opposite one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rel {
    Eq,
    Less { holds: bool, negated: bool },
}

impl Prover<'_> {
    /// The first `if` in `t` whose condition `simp` decides, replaced by
    /// its branch, or the first such condition a `Bool` holds, replaced by
    /// its value: a condition `a == a`, or one a fact of `simp`'s or a
    /// hypothesis states, is true (`if_pos`, `decide_eq_true`), and one
    /// whose negation one states is false. The next target and the head that proves `t` from it.
    pub(super) fn decided(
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

    pub(super) fn deciding(&mut self) -> Deciding {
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
    pub(super) fn lemma(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        let c = self.cnst(&format!("{}.{name}", vyrn_logic::LOGIC), &[]);
        self.s.store().apps(c, args)
    }

    /// The constant `n`, which takes no type.
    pub(super) fn bit(&mut self, n: Name) -> ExprId {
        self.s.store().cnst(n, &[])
    }

    /// `b == true` or `b == false`, by the constant `n`.
    pub(super) fn answers(&mut self, b: ExprId, n: Name) -> ExprId {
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
    pub(super) fn decision(&mut self, g: &Goal, p: ExprId) -> Option<Decision> {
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
    pub(super) fn reads(&mut self, g: &Goal, b: ExprId) -> Decision {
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
    pub(super) fn claimed(&mut self, g: &Goal, t: ExprId) -> Res<Option<(ExprId, ExprId)>> {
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
    pub(super) fn branch(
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
    pub(super) fn project(&mut self, t: ExprId) -> ExprId {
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
}
