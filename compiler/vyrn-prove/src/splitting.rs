//! `split`: cases of an `if` or a `match` inside a goal.

use super::*;

impl Prover<'_> {
    /// `items` as a std/logic `List` of `ty`, a type of the universe `z`.
    pub(super) fn list(&mut self, z: LevelId, ty: ExprId, items: &[ExprId]) -> ExprId {
        let [nil, cons] =
            ["Nil", "Cons"].map(|c| self.cnst(&format!("{}.{c}", vyrn_logic::LIST), &[z]));
        let nil = self.s.store().app(nil, ty);
        (items.iter().rev()).fold(nil, |l, x| self.s.store().apps(cons, &[ty, *x, l]))
    }

    pub(super) fn decide(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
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
    pub(super) fn split_prop(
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
    pub(super) fn split(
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

    /// The first call in `t` that unfolds to a recursion on a hypothesis whose
    /// step reads the elements after its own by its answer for them alone: the
    /// call, and the recursor with its arguments. One that carries a value from
    /// turn to turn comes first, as a loop that writes a name does and a
    /// function given by a `match` may not.
    fn looping(&mut self, t: ExprId) -> Option<(ExprId, ExprId, Vec<ExprId>)> {
        let rec = self.s.store().name(&format!("{}.rec", vyrn_logic::LIST));
        let mut calls = Vec::new();
        self.s.store().replace(t, &mut |st, y, _| {
            if matches!(st.node(y), Expr::App(..)) && st.bvars(y) == 0 {
                calls.push(y);
            }
            None
        });
        let mut plain = None;
        for c in calls {
            let (head, args) = self.s.store().spine(c);
            let Expr::Const(f, ls) = self.s.store().node(head) else {
                continue;
            };
            let Some(k) = self.s.env().get(f) else {
                continue;
            };
            let Kind::Def { value, .. } = k.kind else {
                continue;
            };
            let params = k.params.clone();
            let levels = self.s.store().levels(ls).to_vec();
            let value = self.s.store().inst_params(value, &params, &levels);
            let mut r = self.s.store().apps(value, &args);
            loop {
                let (h, xs) = self.s.store().spine(r);
                match self.s.store().node(h) {
                    Expr::Lam(_, b) if !xs.is_empty() => {
                        let b = self.s.store().instantiate(b, &xs[..1]);
                        r = self.s.store().apps(b, &xs[1..]);
                    }
                    Expr::Const(n, _) if n == rec && xs.len() >= 5 => {
                        // A recursion that keeps its elements, as a `match`'s
                        // may, is no loop.
                        let on = matches!(self.s.store().node(xs[4]), Expr::FVar(_));
                        if on && self.runs_on(xs[3]) {
                            if xs.len() > 5 {
                                return Some((c, h, xs));
                            }
                            plain = plain.or(Some((c, h, xs)));
                        }
                        break;
                    }
                    _ => break,
                }
            }
        }
        plain
    }

    /// Whether the step `cons` of a recursion reads the elements after its
    /// own only by what it answers for them.
    fn runs_on(&mut self, cons: ExprId) -> bool {
        let Expr::Lam(_, b) = self.s.store().node(cons) else {
            return false;
        };
        let Expr::Lam(_, b) = self.s.store().node(b) else {
            return false;
        };
        // Its second binder is unread where instantiating it moves nothing.
        let nat = self.s.store().name("_unread");
        let mark = self.s.store().cnst(nat, &[]);
        let at = self.s.store().instantiate(b, &[mark]);
        !self.mentions(at, mark)
    }

    /// The goals [`Tactic::Turns`] opens. With `q(ys, v)` the goal of the
    /// array `ys` whose loop answers `v`, `nil(s)` what follows the loop at
    /// the values `s` of the names it writes, and `kept(ys, s)` for
    /// `q(ys, nil(s))`: every `ys` and `s` with `kept(ys, s)` gives
    /// `q(onto(rest, ys), rec(rest, s))`, by recursion on `rest`.
    pub(super) fn turns(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((call, rec, args)) = self.looping(g.target) else {
            return Err(self.fail(g, "`turns` finds no loop over an array in the goal"));
        };
        let [elem, motive, nil, cons, xs] = args[..5] else {
            unreachable!("looping answers a whole recursor");
        };
        let start = args[5..].to_vec();
        let u = self.type_level(g, elem)?;
        let zero = self.s.store().zero();
        let list = self.s.local_type(xs);
        // The loop's own result type, after the values it starts from.
        let run = match self.s.store().node(motive) {
            Expr::Lam(_, b) if self.s.store().bvars(b) == 0 => b,
            _ => return Err(self.fail(g, "a loop whose result's type is no one type")),
        };
        let hole = {
            let mut t = run;
            for a in &start {
                let Expr::Pi(_, b) = self.s.store().node(t) else {
                    return Err(self.fail(g, "a loop of an unexpected type"));
                };
                t = self.s.store().instantiate(b, &[*a]);
            }
            self.s.local(t)
        };
        let goal = (self.s.store()).replace(g.target, &mut |_, y, _| (y == call).then_some(hole));
        let q = |me: &mut Self, ys: ExprId, v: ExprId| {
            me.s.store().replace(goal, &mut |_, y, _| match y {
                y if y == xs => Some(ys),
                y if y == hole => Some(v),
                _ => None,
            })
        };
        let of = |me: &mut Self, ys: ExprId, e: ExprId| {
            (me.s.store()).replace(e, &mut |_, y, _| (y == xs).then_some(ys))
        };
        let kept = |me: &mut Self, ys: ExprId, s: &[ExprId]| {
            let end = me.s.store().apps(nil, s);
            let end = betas(me.s.store(), end);
            let end = of(me, ys, end);
            q(me, ys, end)
        };
        let state = |me: &mut Self| {
            let mut t = run;
            let mut s = Vec::new();
            for _ in &start {
                let Expr::Pi(d, b) = me.s.store().node(t) else {
                    unreachable!("read above");
                };
                let x = me.s.local(d);
                t = me.s.store().instantiate(b, &[x]);
                s.push(x);
            }
            s
        };
        let [none, cell, onto, append] = [
            format!("{}.Nil", vyrn_logic::LIST),
            format!("{}.Cons", vyrn_logic::LIST),
            format!("{}.onto", vyrn_logic::LOGIC),
            vyrn_logic::APPEND.to_string(),
        ]
        .map(|n| self.cnst(&n, &[u]));
        let none = self.s.store().app(none, elem);
        let next = |me: &mut Self, ys: ExprId, x: ExprId| {
            let one = me.s.store().apps(cell, &[elem, x, none]);
            me.s.store().apps(append, &[elem, ys, one])
        };

        // The goal at no element.
        let first = kept(self, none, &start);
        // The goal of a turn, over any answer `more` of the turns after it.
        let (ys, x, rest, more) = (
            self.s.local(list),
            self.s.local(elem),
            self.s.local(list),
            self.s.local(run),
        );
        let s = state(self);
        let holds = kept(self, ys, &s);
        let holds = self.s.local(holds);
        let after = next(self, ys, x);
        let whole = self.s.store().apps(onto, &[elem, rest, after]);
        let s2 = state(self);
        let keeps = kept(self, after, &s2);
        let on = self.s.store().apps(more, &s2);
        let on = q(self, whole, on);
        let on = self.s.store().pi(keeps, on);
        let on = self.s.bind(true, &s2, on);
        let goes = self.s.local(on);
        let mut body = vec![x, rest, more];
        body.extend(&s);
        let body = self.s.store().apps(cons, &body);
        let body = betas(self.s.store(), body);
        let body = of(self, whole, body);
        let step = q(self, whole, body);
        let mut given = vec![ys, x, rest, more];
        given.extend(&s);
        given.extend([holds, goes]);
        let step = self.s.bind(true, &given, step);
        let subs = [self.hole(), self.hole()];

        // The recursion over the elements left, then the array itself.
        let loop_of = |me: &mut Self, ys: ExprId, rest: ExprId| {
            let (nil, cons) = (of(me, ys, nil), of(me, ys, cons));
            me.s.store().apps(rec, &[elem, motive, nil, cons, rest])
        };
        let turn = self.s.local(step);
        let claim = |me: &mut Self, rest: ExprId| {
            let ys = me.s.local(list);
            let s = state(me);
            let holds = kept(me, ys, &s);
            let whole = me.s.store().apps(onto, &[elem, rest, ys]);
            let run = loop_of(me, whole, rest);
            let run = me.s.store().apps(run, &s);
            let to = q(me, whole, run);
            let to = me.s.store().pi(holds, to);
            me.s.bind(true, &[&[ys][..], &s].concat(), to)
        };
        let over = self.s.local(list);
        let told = claim(self, over);
        let by = self.s.bind(false, &[over], told);
        let base = {
            let ys = self.s.local(list);
            let s = state(self);
            let holds = kept(self, ys, &s);
            let holds = self.s.local(holds);
            self.s
                .bind(false, &[&[ys][..], &s, &[holds]].concat(), holds)
        };
        let step_case = {
            let (x, rest) = (self.s.local(elem), self.s.local(list));
            let ih = claim(self, rest);
            let ih = self.s.local(ih);
            let ys = self.s.local(list);
            let s = state(self);
            let holds = kept(self, ys, &s);
            let holds = self.s.local(holds);
            let after = next(self, ys, x);
            let whole = self.s.store().apps(onto, &[elem, rest, after]);
            let more = loop_of(self, whole, rest);
            let goes = self.s.store().app(ih, after);
            let mut to = vec![ys, x, rest, more];
            to.extend(&s);
            to.extend([holds, goes]);
            let e = self.s.store().apps(turn, &to);
            self.s
                .bind(false, &[&[x, rest, ih, ys][..], &s, &[holds]].concat(), e)
        };
        let ind = self.cnst(&format!("{}.rec", vyrn_logic::LIST), &[zero, u]);
        let begun = self.s.local(first);
        let st = self.s.store();
        let e = st.apps(ind, &[elem, by, base, step_case, xs, none]);
        let e = st.apps(e, &start);
        let e = st.app(e, begun);
        let looped = self.cnst(&format!("{}.looped", vyrn_logic::LOGIC), &[u]);
        let of_all = {
            let ys = self.s.local(list);
            let run = loop_of(self, ys, xs);
            let run = self.s.store().apps(run, &start);
            let t = q(self, ys, run);
            self.s.bind(false, &[ys], t)
        };
        let e = self.s.store().apps(looped, &[elem, xs, of_all, e]);
        self.fills[h] = Some((
            subs.to_vec(),
            Box::new(move |s, ps| {
                (s.store()).replace(e, &mut |_, y, _| match y {
                    y if y == begun => Some(ps[0]),
                    y if y == turn => Some(ps[1]),
                    _ => None,
                })
            }),
        ));
        let goal = |target| Goal {
            hyps: g.hyps.clone(),
            target,
        };
        Ok(vec![(subs[0], goal(first)), (subs[1], goal(step))])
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

    pub(super) fn beta(&mut self, e: ExprId) -> ExprId {
        beta(self.s.store(), e)
    }
}
