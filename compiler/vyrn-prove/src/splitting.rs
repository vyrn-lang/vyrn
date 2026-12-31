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
