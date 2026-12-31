//! Proofs by tactics: running a script, the citations it names, and the lemmas it may use.

use super::*;

impl<'a> Elab<'a> {
    /// What `seen` saw of `t`, placed at its steps and printed.
    pub(super) fn goals(&self, t: &ast::Theorem, seen: &[Seen]) -> Vec<TacticGoals> {
        let mut steps = Vec::new();
        preorder(
            &t.tactics,
            self.program.spellings.written(t.name.as_str()),
            &mut steps,
        );
        let shown = |gs: &[Open]| gs.iter().map(|g| self.shown(g)).collect::<Vec<_>>();
        (seen.iter())
            .filter_map(|s| match s {
                Seen::Step { at: 0, .. } => None,
                Seen::Step { at, before, after } => {
                    let (step, case) = &steps[at - 1];
                    Some(TacticGoals {
                        case: self.program.spellings.unlinked(case.clone()),
                        from: step.from,
                        to: step.to,
                        before: shown(before),
                        after: after
                            .as_deref()
                            .map_or(After::Fails, |a| After::Goals(shown(a))),
                    })
                }
                Seen::Arm { at, arm, goal } => {
                    let (step, case) = &steps[at - 1];
                    let (ast::Tactic::Induction(_, arms) | ast::Tactic::Cases(_, arms)) =
                        &step.tactic
                    else {
                        unreachable!("an arm's split is an induction or cases")
                    };
                    let a = &arms[*arm];
                    Some(TacticGoals {
                        case: self
                            .program
                            .spellings
                            .unlinked(format!("{case}.{}", a.ctor)),
                        from: a.from,
                        to: a.to,
                        before: vec![self.shown(goal)],
                        after: After::Arm,
                    })
                }
            })
            .collect()
    }

    pub(super) fn theorem(
        &mut self,
        t: &ast::Theorem,
        trace: Option<&mut Vec<Seen>>,
    ) -> Result<(), Fail> {
        self.found()?;
        let mut scope = Scope::default();
        let Opened {
            levels,
            mut xs,
            mut names,
            given,
        } = self.open_types(&t.type_params, &t.type_bounds, true, &mut scope)?;
        // A theorem an impl proves names the impl's type `Self`, over the
        // impl's type parameters.
        if let Some(of) = &t.of {
            let me = self.ty(of, &scope)?;
            scope.types.push((ast::SELF.to_string(), me));
        }
        self.me = (t.of.as_ref())
            .and_then(|of| vyrn_frontend::types::type_key(of).map(|k| k.to_string()));
        for p in &t.params {
            let ty = self.ty(&p.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
        }
        let claim = self.prop(&t.claim, &scope)?;
        let ty = self.s().bind(true, &xs, claim);
        if t.is_intrinsic {
            let decl = Decl::Axiom {
                name: self.theorem_name(t),
                params: levels,
                ty,
            };
            return (self.env.add(decl))
                .map_err(|e| Fail::Elab(format!("the logic kernel takes no such axiom: {e:?}")));
        }
        if let Some(of) = self.over_many(ty)? {
            return Err(Fail::Elab(format!(
                "a premise or a rule that quantifies over `{of}`, or equates functions of it, ranges over every value of its model, more than a run holds: quantify over a type of the logic, or over a type parameter"
            )));
        }
        names.extend(t.params.iter().map(|p| p.name.as_str().to_string()));
        let mut script = vec![vyrn_prove::Tactic::Intro(names)];
        let bounded = match t.type_bounds.is_empty() {
            true => Vec::new(),
            false => t.type_params.iter().map(|p| p.name.clone()).collect(),
        };
        let outer = std::mem::replace(&mut self.bounded, bounded);
        let cites = std::mem::replace(
            &mut self.within,
            t.given_by.as_ref().unwrap_or(&t.module).clone(),
        );
        let mut shadows = Vec::new();
        let mut bind = |n: &str| {
            if self.in_scope(n).is_some() || self.function(n).is_some() {
                shadows.push(n.to_string());
            }
        };
        t.params.iter().for_each(|p| bind(p.name.as_str()));
        binds(&t.tactics, &mut bind);
        let shadowed = std::mem::replace(&mut self.shadows, shadows);
        let steps: Res<Vec<_>> = (t.tactics.iter())
            .map(|step| self.tactic(&step.tactic, &scope))
            .collect();
        (self.bounded, self.within, self.shadows) = (outer, cites, shadowed);
        script.extend(steps?);
        self.stated.clone_from(&t.type_bounds);
        let value = vyrn_prove::prove(&mut self.env, ty, &script, &self.dicts, trace)
            .map_err(Fail::Open)?;
        let name = self.theorem_name(t);
        if !given.is_empty() {
            self.dicts.takes.insert(name, given);
        }
        let decl = Decl::Theorem {
            name,
            params: levels,
            ty,
            value,
        };
        (self.env.add(decl))
            .map_err(|e| Fail::Elab(format!("the logic kernel refuses the proof: {e:?}")))
    }

    /// A type a premise of the statement `ty` quantifies over that holds only
    /// some of its model's values, where there is one. A claim proved of all
    /// the model's values holds of a run's, but a premise that asks for all
    /// of them asks more than a run does: `(forall x: UInt8, x < 256) ==> p`
    /// would prove every `p`.
    fn over_many(&mut self, ty: ExprId) -> Res<Option<String>> {
        let names: Vec<Name> = self.types.keys().copied().collect();
        let narrowed = |e: &mut Self, n: Name| {
            let c = e.env.store.cnst(n, &[]);
            e.narrowed(c).is_some()
        };
        match names.into_iter().any(|n| narrowed(self, n)) {
            true => {
                self.ruling.clear();
                self.waited.clear();
                self.met.clear();
                self.over_many_in(ty, false)
            }
            false => Ok(None),
        }
    }

    /// [`Elab::over_many`] of the proposition `p`, a premise if `premise`.
    fn over_many_in(&mut self, p: ExprId, premise: bool) -> Res<Option<String>> {
        let node = self.env.store.node(p);
        if let vyrn_logic::Expr::Pi(d, b) = node {
            let of_props = self.is_claim(d)?;
            let found = match of_props {
                true => self.over_many_in(d, !premise)?,
                false if premise => self.held_part(d),
                false => None,
            };
            if found.is_some() {
                return Ok(found);
            }
            let x = self.local(d);
            let b = self.env.store.instantiate(b, &[x]);
            return self.over_many_in(b, premise);
        }
        let (head, args) = self.env.store.spine(p);
        let of = self.env.store.head_const(head).map(|h| h.0);
        let of = of.map(|n| self.env.store.show_name(n));
        match of.as_deref() {
            Some(vyrn_logic::NOT) => return self.over_many_in(args[0], !premise),
            Some(vyrn_logic::AND | vyrn_logic::OR) => {
                let l = self.over_many_in(args[0], premise)?;
                return match l {
                    Some(l) => Ok(Some(l)),
                    None => self.over_many_in(args[1], premise),
                };
            }
            _ => {}
        }
        if self.env.store.head_const(head).map(|h| h.0) == Some(self.env.eq()) {
            return self.over_many_equal(p, &args, premise);
        }
        let q = self.s().whnf(p).map_err(|e| format!("{e:?}"))?;
        if q != p {
            return self.over_many_in(q, premise);
        }
        if let Some(found) = self.over_rules(p, &args)? {
            return Ok(Some(found));
        }
        self.over_waiting(p)
    }

    /// [`Elab::over_many`] of the claims within `p`, which waits for an
    /// argument: a branch, an arm, a step of a recursion, an argument.
    /// Nothing tells the side of one, so each is a premise and a conclusion.
    fn over_waiting(&mut self, p: ExprId) -> Res<Option<String>> {
        if !self.waited.insert(p) {
            return Ok(None);
        }
        if self.quantifies(p, &mut Vec::new())? {
            let found = self.held_part(p);
            if found.is_some() {
                return Ok(found);
            }
        }
        let args = self.env.store.spine(p).1;
        self.over_claims(args)
    }

    /// [`Elab::over_many`] of each claim within the terms `todo`, as a
    /// premise and as a conclusion.
    fn over_claims(&mut self, mut todo: Vec<ExprId>) -> Res<Option<String>> {
        while let Some(e) = todo.pop() {
            if !self.met.insert(e) {
                continue;
            }
            match self.env.store.node(e) {
                vyrn_logic::Expr::Lam(d, b) => {
                    let x = self.local(d);
                    todo.push(self.env.store.instantiate(b, &[x]));
                    continue;
                }
                vyrn_logic::Expr::Let(_, v, b) => {
                    todo.push(self.env.store.instantiate(b, &[v]));
                    continue;
                }
                vyrn_logic::Expr::Proj(_, _, v) => todo.push(v),
                vyrn_logic::Expr::Sort(_) | vyrn_logic::Expr::Nat(_) | vyrn_logic::Expr::Str(_) => {
                    continue
                }
                _ => {}
            }
            // A claim, or a function that gives one.
            let (mut claim, mut ty) = (e, self.s().infer(e).map_err(|e| format!("{e:?}"))?);
            loop {
                ty = self.s().whnf(ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) else {
                    break;
                };
                let x = self.local(d);
                claim = self.env.store.app(claim, x);
                ty = self.env.store.instantiate(b, &[x]);
            }
            if self.is_prop(ty) {
                for premise in [true, false] {
                    let found = self.over_many_in(claim, premise)?;
                    if found.is_some() {
                        return Ok(found);
                    }
                }
                continue;
            }
            let (head, args) = self.env.store.spine(e);
            if let Some((n, ls)) = self.env.store.head_const(head) {
                if let Some(c) = self.env.get(n) {
                    if let Kind::Def { value, .. } = c.kind {
                        let own = c.params.to_vec();
                        let ls = self.env.store.levels(ls).to_vec();
                        let mut value = self.env.store.inst_params(value, &own, &ls);
                        let mut given = args.iter();
                        while let vyrn_logic::Expr::Lam(_, b) = self.env.store.node(value) {
                            let Some(&a) = given.next() else { break };
                            value = self.env.store.instantiate(b, &[a]);
                        }
                        todo.push(value);
                    }
                }
            }
            todo.extend(args);
        }
        Ok(None)
    }

    /// [`Elab::over_many`] of `p`, a proposition by its rules at `args`,
    /// whichever side it is on. A rule holds of more values in the model than
    /// in a run where it takes one of a type that holds only some of them, so
    /// `Big(x: UInt8) where x > 255 ==> Big()` would prove `Big()`. Only a
    /// value its conclusion is about is the claim's own.
    fn over_rules(&mut self, p: ExprId, args: &[ExprId]) -> Res<Option<String>> {
        let of = self.env.store.head_const(p);
        let kind = of.and_then(|(n, _)| self.env.get(n)).map(|c| &c.kind);
        let (
            Some((_, ls)),
            Some(Kind::Inductive {
                ctors, num_params, ..
            }),
        ) = (of, kind)
        else {
            return Ok(None);
        };
        let (ctors, params) = (ctors.to_vec(), &args[..*num_params as usize]);
        let (head, _) = self.env.store.spine(p);
        let me = self.env.store.apps(head, params);
        if self.ruling.contains(&me) {
            return Ok(None);
        }
        // Rules that reach ever larger propositions have no last one.
        if self.ruling.len() > COMPARED {
            return Ok(self.held_part(p));
        }
        self.ruling.push(me);
        let ls = self.env.store.levels(ls).to_vec();
        for k in ctors {
            let c = self.env.get(k).expect("a constructor of the logic");
            let (own, ty) = (c.params.to_vec(), c.ty);
            let mut ty = self.env.store.inst_params(ty, &own, &ls);
            let mut given = params.iter().copied();
            let mut takes = Vec::new();
            while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) {
                let x = match given.next() {
                    Some(a) => a,
                    None => {
                        takes.push(self.local(d));
                        takes[takes.len() - 1]
                    }
                };
                ty = self.env.store.instantiate(b, &[x]);
            }
            let (_, about) = self.env.store.spine(ty);
            for x in takes {
                let d = self.s().local_type(x);
                let found = match self.is_claim(d)? {
                    true => match self.over_many_in(d, true)? {
                        None => self.over_many_in(d, false)?,
                        found => found,
                    },
                    false if about.contains(&x) => None,
                    false => self.held_part(d),
                };
                if found.is_some() {
                    return Ok(found);
                }
            }
        }
        Ok(None)
    }

    /// [`Elab::over_many`] of the equality `p` of `args`, its type and its
    /// sides. Two equal claims prove each other, so each side is a premise
    /// and a conclusion. Two functions are equal where they agree on every
    /// value of the model, so their equality quantifies over their domain.
    fn over_many_equal(
        &mut self,
        p: ExprId,
        args: &[ExprId],
        premise: bool,
    ) -> Res<Option<String>> {
        let (over, claims) = self.compares(args[0])?;
        if premise && over.is_some() {
            return Ok(over);
        }
        if !claims {
            // A value a function gives may still turn on a claim it takes.
            return self.over_claims(args[1..].to_vec());
        }
        let of = self.s().whnf(args[0]).map_err(|e| format!("{e:?}"))?;
        if self.is_prop(of) {
            for (side, premise) in [(1, true), (1, false), (2, true), (2, false)] {
                let found = self.over_many_in(args[side], premise)?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            return Ok(None);
        }
        self.over_waiting(p)
    }

    /// What an equality at the type `t` compares, in `t` or in a field of a
    /// value of it: a type a function takes that holds only some of its
    /// model's values, and whether there is a claim.
    fn compares(&mut self, t: ExprId) -> Res<(Option<String>, bool)> {
        let (mut over, mut claims) = (None, false);
        let (mut todo, mut seen) = (vec![t], Vec::new());
        while let Some(t) = todo.pop() {
            let t = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            // A type whose fields hold ever larger ones of its own has no
            // last one to look at.
            if seen.len() > COMPARED {
                return Ok((over.or_else(|| self.held_part(t)), true));
            }
            match self.env.store.node(t) {
                vyrn_logic::Expr::Pi(d, b) => {
                    over = over.or_else(|| self.held_part(d));
                    let x = self.local(d);
                    todo.push(self.env.store.instantiate(b, &[x]));
                }
                vyrn_logic::Expr::Sort(_) => claims |= self.is_prop(t),
                _ => {
                    let (head, args) = self.env.store.spine(t);
                    let of = self.env.store.head_const(head).map(|h| h.0);
                    let of = of.and_then(|n| self.env.get(n)).map(|c| &c.kind);
                    let Some(Kind::Inductive {
                        ctors, num_params, ..
                    }) = of
                    else {
                        continue;
                    };
                    let (ctors, params) = (ctors.to_vec(), *num_params as usize);
                    for k in ctors {
                        let Some(mut c) = self.env.get(k).map(|c| c.ty) else {
                            continue;
                        };
                        let mut given = args.iter().take(params).copied();
                        while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(c) {
                            let x = match given.next() {
                                Some(a) => a,
                                None => {
                                    todo.push(d);
                                    self.local(d)
                                }
                            };
                            c = self.env.store.instantiate(b, &[x]);
                        }
                    }
                }
            }
        }
        Ok((over, claims))
    }

    /// Whether `t` is a proposition.
    fn is_claim(&mut self, t: ExprId) -> Res<bool> {
        let sort = self.sort_level(t)?;
        let zero = self.env.store.zero();
        Ok(self.env.store.level_eq(sort, zero))
    }

    /// Whether `e`, or a definition it names, quantifies over a type.
    fn quantifies(&mut self, e: ExprId, seen: &mut Vec<Name>) -> Res<bool> {
        let (mut found, mut names) = (false, Vec::new());
        let node = |st: &vyrn_logic::Store, e| st.node(e);
        (self.env.store).replace(e, &mut |st, y, _| {
            match node(st, y) {
                vyrn_logic::Expr::Pi(..) => found = true,
                vyrn_logic::Expr::Const(n, _) => names.push(n),
                _ => {}
            }
            None
        });
        for n in names {
            if found || seen.contains(&n) {
                continue;
            }
            seen.push(n);
            if let Some(Kind::Def { value, .. }) = self.env.get(n).map(|c| &c.kind) {
                let value = *value;
                found = self.quantifies(value, seen)?;
            }
        }
        Ok(found)
    }

    fn tactic(&mut self, t: &ast::Tactic, scope: &Scope) -> Res<vyrn_prove::Tactic> {
        use vyrn_prove::Tactic as T;
        Ok(match t {
            ast::Tactic::Intro(xs) => T::Intro(xs.clone()),
            ast::Tactic::Exact(e) => T::Exact(self.term(e, scope)?),
            ast::Tactic::Apply(e) => T::Apply(self.term(e, scope)?),
            ast::Tactic::Rw(es) => {
                T::Rw(es.iter().map(|e| self.term(e, scope)).collect::<Res<_>>()?)
            }
            ast::Tactic::Simp(es) => {
                T::Simp(es.iter().map(|e| self.term(e, scope)).collect::<Res<_>>()?)
            }
            ast::Tactic::Ring => {
                self.arithmetic();
                T::Ring
            }
            ast::Tactic::Rfl => T::Rfl,
            ast::Tactic::Omega => {
                self.arithmetic();
                T::Omega
            }
            ast::Tactic::Decide => T::Decide,
            ast::Tactic::Turns => T::Turns,
            ast::Tactic::Bounds => {
                return Err("`bounds` closes the goals of a body's `proof` block".into())
            }
            ast::Tactic::Induction(x, arms) => {
                T::Induction(x.clone(), self.split_arms(x, arms, scope)?)
            }
            ast::Tactic::Cases(Expr::Var { name, .. }, arms) => T::Cases(
                vyrn_prove::Term::Name(name.clone()),
                self.split_arms(name, arms, scope)?,
            ),
            ast::Tactic::Cases(e, arms) => {
                T::Cases(self.open(e, false, None, scope)?, self.arms(arms, scope)?)
            }
        })
    }

    /// The arms of a split on the local `x`: each arm's tactics read the
    /// names its constructor binds, at the types of the constructor's fields.
    /// A split on no local of an inductive type binds none.
    fn split_arms(
        &mut self,
        x: &str,
        arms: &[ast::TacticArm],
        scope: &Scope,
    ) -> Res<Vec<vyrn_prove::Case>> {
        // Only a `cases` proposition and an argument a term states read an
        // arm's names (`Elab::open`).
        fn splits(ts: &[ast::TacticAt]) -> bool {
            let states = |e: &Expr| matches!(e, Expr::Call { .. });
            ts.iter().any(|t| match &t.tactic {
                ast::Tactic::Cases(..) => true,
                ast::Tactic::Exact(e) | ast::Tactic::Apply(e) => states(e),
                ast::Tactic::Rw(es) | ast::Tactic::Simp(es) => es.iter().any(states),
                ast::Tactic::Induction(_, arms) => arms.iter().any(|a| splits(&a.tactics)),
                _ => false,
            })
        }
        if !arms.iter().any(|a| splits(&a.tactics)) {
            return self.arms(arms, scope);
        }
        let Some(&(_, local)) = scope.locals.iter().rev().find(|(n, _)| n == x) else {
            return self.arms(arms, scope);
        };
        let t = self.type_of(local)?;
        let Some((ind, ls)) = self.env.store.head_const(t) else {
            return self.arms(arms, scope);
        };
        let Some(Kind::Inductive { num_params, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return self.arms(arms, scope);
        };
        let num_params = *num_params as usize;
        let (_, targs) = self.env.store.spine(t);
        // A type no Vyrn source declares, such as `Bool`, binds no names.
        let Ok(variants) = self.variants(ind) else {
            return self.arms(arms, scope);
        };
        let mut out = Vec::new();
        for a in arms {
            let mut inner = scope.clone();
            if let Some(&(ctor, _)) = variants.iter().find(|(_, v)| *v == a.ctor) {
                let c = self.env.get(ctor).ok_or("a constructor the logic lost")?;
                let (own, cty) = (c.params.to_vec(), c.ty);
                let levels = self.env.store.levels(ls).to_vec();
                let mut ty = self.env.store.inst_params(cty, &own, &levels);
                let mut fields = Vec::new();
                for i in 0.. {
                    let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) else {
                        break;
                    };
                    let arg = match i < num_params {
                        true => *targs.get(i).ok_or("a type applied to too few arguments")?,
                        false => {
                            let f = self.local(d);
                            fields.push(f);
                            f
                        }
                    };
                    ty = self.env.store.instantiate(b, &[arg]);
                }
                for (n, f) in a.names.iter().zip(fields) {
                    inner.locals.push((n.clone(), f));
                }
            }
            out.extend(self.arms(std::slice::from_ref(a), &inner)?);
        }
        Ok(out)
    }

    fn arms(&mut self, arms: &[ast::TacticArm], scope: &Scope) -> Res<Vec<vyrn_prove::Case>> {
        (arms.iter())
            .map(|a| {
                Ok(vyrn_prove::Case {
                    ctor: self.case_name(&a.ctor),
                    names: a.names.clone(),
                    tactics: a
                        .tactics
                        .iter()
                        .map(|s| self.tactic(&s.tactic, scope))
                        .collect::<Res<_>>()?,
                })
            })
            .collect()
    }

    /// The proposition `e`, or if `value` its value, of the type `want` where
    /// that is known, as a closed function of the theorem's parameters
    /// and arm-bound fields it reads, which the prover applies to the
    /// hypotheses of their names. A proof an arm binds has no type here.
    fn open(
        &mut self,
        e: &Expr,
        value: bool,
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<vyrn_prove::Term> {
        let mut free = Vec::new();
        walk(e, &mut |e| match e {
            Expr::Var { name, .. } | Expr::Call { name, .. } => free.push(name.clone()),
            _ => {}
        });
        let params = scope.types.iter().chain(&scope.locals);
        let known = |n: &String| params.clone().any(|(p, _)| p == n);
        if let Some(n) = free.iter().find(|n| !known(n) && !self.names_logic(n)) {
            return Err(format!(
                "a tactic's expression reads the theorem's parameters and the names a constructor's arm binds, and `{n}` is neither"
            ));
        }
        let p = match value {
            false => self.prop(e, scope)?,
            true => self.expr(e, want, scope)?,
        };
        let (mut xs, mut names) = (Vec::new(), Vec::new());
        // What each type parameter's bounds give comes after the types.
        let given = scope.types.iter().flat_map(|(n, x)| {
            let of = self.granted.get(x).into_iter().flatten();
            of.map(move |(m, y)| (format!("{n}.{m}"), *y))
        });
        let types = scope.types.iter().cloned().chain(given);
        let read: Vec<(String, ExprId)> = types.chain(scope.locals.iter().cloned()).collect();
        for (n, x) in &read {
            let mut found = false;
            self.env.store.replace(p, &mut |s, y, _| {
                found |= y == *x;
                (found || !s.has_fvar(y)).then_some(y)
            });
            if found {
                xs.push(*x);
                names.push(n.clone());
            }
        }
        let f = self.s().bind(false, &xs, p);
        Ok(vyrn_prove::Term::Open(f, names))
    }

    /// Whether `n` names a logic function, a theorem or a constructor.
    fn names_logic(&self, n: &str) -> bool {
        self.function(n).is_some() || self.in_scope(n).is_some() || self.with_variant(n).is_some()
    }

    /// A tactic's argument: a hypothesis by its name, or a logic function,
    /// which the tactic unfolds or applies by its constant.
    /// Applied to arguments, `f(x, h)`, it is that term at them, each a name,
    /// such a term or a value.
    fn term(&mut self, e: &Expr, scope: &Scope) -> Res<vyrn_prove::Term> {
        if let Expr::Call {
            name, args, form, ..
        } = e
        {
            let method = *form == ast::CallForm::Method;
            let (head, args) = match &args[..] {
                [of, args @ ..] if method => (self.member(of, name)?, args),
                _ => (self.named_term(name)?, &args[..]),
            };
            let wants = self.stated_types(name, scope);
            let args = (args.iter().enumerate())
                .map(|(i, a)| self.argument(a, wants.get(i).copied().flatten(), scope))
                .collect::<Res<_>>()?;
            return Ok(vyrn_prove::Term::App(Box::new(head), args));
        }
        if let Expr::Field { expr, field, .. } = e {
            return self.member(expr, field);
        }
        let Expr::Var { name, .. } = e else {
            return Err("a tactic's argument is a name, or one applied to arguments".into());
        };
        self.named_term(name)
    }

    /// An argument a tactic's term states: a term of its own where it is a
    /// name or calls one the prover reads, else the value of `e`.
    fn argument(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<vyrn_prove::Term> {
        let of_type = |e: &Expr| match e {
            Expr::Var { name, .. } => !scope.locals.iter().any(|(n, _)| n == name),
            _ => false,
        };
        match e {
            Expr::Var { .. } => self.term(e, scope),
            Expr::Call { form, .. } if *form != ast::CallForm::Method => self.term(e, scope),
            Expr::Call { args, name, .. } if args.first().is_some_and(of_type) => {
                let Some(Expr::Var { name: of, .. }) = args.first() else {
                    unreachable!("a type is a name")
                };
                let of = self.program.spellings.written(of);
                match self.in_scope(&format!("{of}.{name}")).is_some() {
                    true => self.term(e, scope),
                    false => self.value(e, want, scope),
                }
            }
            _ => self.value(e, want, scope),
        }
    }

    /// The value `e` a term states. Where no type is known for it, why it has
    /// no meaning waits: the term may take no such argument.
    fn value(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<vyrn_prove::Term> {
        match self.open(e, true, want, scope) {
            Err(why) if want.is_none() => {
                let e = vyrn_frontend::core::check::spelled(e);
                Ok(vyrn_prove::Term::Hyp(e, why))
            }
            v => v,
        }
    }

    /// The type of each parameter of the theorem or function `name` that
    /// names no type parameter, which a number written for it has.
    fn stated_types(&mut self, name: &str, scope: &Scope) -> Vec<Option<ExprId>> {
        let of = match (self.in_scope(name), self.function(name)) {
            (Some(t), _) => (&t.type_params, &t.params),
            (None, Some(f)) => (&f.type_params, &f.params),
            (None, None) => return Vec::new(),
        };
        if !of.0.is_empty() {
            return Vec::new();
        }
        of.1.iter().map(|p| self.ty(&p.ty, scope).ok()).collect()
    }

    /// The constant `n`, or the hypothesis `name` where a tactic bound one.
    fn constant(&self, name: &str, n: Name) -> vyrn_prove::Term {
        match self.shadows.iter().any(|s| s == name) {
            true => vyrn_prove::Term::Local(name.into(), n),
            false => vyrn_prove::Term::Const(n),
        }
    }

    fn named_term(&mut self, name: &str) -> Res<vyrn_prove::Term> {
        if let Some(t) = self.cited(name) {
            return Ok(match t? {
                vyrn_prove::Term::Const(n) => self.constant(name, n),
                t => t,
            });
        }
        match self.function(name) {
            Some(f) => {
                let c = self.func(f)?.c;
                // A tactic names a function to read its body.
                if let Some(why) = self.opaque.get(f.name.as_str()) {
                    return Err(why.clone());
                }
                let (n, _) = self
                    .env
                    .store
                    .head_const(c)
                    .expect("a function is a constant");
                Ok(self.constant(name, n))
            }
            None if self.with_variant(name).is_some() => Ok(match self.ctor(name) {
                Ok((c, _)) => {
                    let (n, _) = (self.env.store.head_const(c)).expect("a constructor");
                    vyrn_prove::Term::Variant(name.into(), n)
                }
                Err(_) => vyrn_prove::Term::Name(name.into()),
            }),
            None => Ok(match self.elsewhere(name) {
                Some(why) => vyrn_prove::Term::Hyp(name.into(), why),
                None => vyrn_prove::Term::Name(name.into()),
            }),
        }
    }

    /// The theorem `written` names where the module at hand cites it: what an
    /// import binds, then the module's own. `T.law` is the law an impl proves
    /// for `T`, which every module that names `T` may cite.
    fn in_scope(&self, written: &str) -> Option<&'a ast::Theorem> {
        let p = self.program;
        let bound = (p.theorem_imports.iter())
            .find(|i| i.into == self.within && i.local == written)
            .map(|i| (&i.from, i.name.as_str()));
        let (from, name) = bound.unwrap_or((&self.within, written));
        let law = bound.is_none() && written.contains('.');
        let same = |t: &&ast::Theorem| p.spellings.written(t.name.as_str()) == name;
        let mut all = p.theorems.iter().chain(&p.lemmas).filter(same);
        all.find(|t| law || t.module == *from)
    }

    /// Why `written` is no theorem here, where it is another module's.
    fn elsewhere(&self, written: &str) -> Option<String> {
        let p = self.program;
        let t = (p.lemmas.iter()).find(|t| t.name.as_str() == written)?;
        let key = t.module.as_deref()?;
        let from = vyrn_frontend::loader::import_specifier("", key, self.std.as_deref());
        let (name, what) = (written, "theorem");
        let rule = match t.exported {
            true => vyrn_frontend::rule!(NotImported, what, name, def_module = from),
            false => vyrn_frontend::rule!(NotExported, name, target = from),
        };
        Some(rule.render())
    }

    /// The theorem a tactic cites by its written name, `None` where none
    /// has it. The root's are proved in order, so a later one has no
    /// constant yet, and the prover's refusal names it as written. An
    /// imported module's is proved where it is first cited.
    pub(super) fn cited(&mut self, written: &str) -> Option<Res<vyrn_prove::Term>> {
        let t = self.in_scope(written)?;
        if t.module.is_none() {
            let n = self.theorem_name(t);
            self.taken(t, n);
            return Some(Ok(match self.env.get(n) {
                Some(_) => vyrn_prove::Term::Const(n),
                None => vyrn_prove::Term::Name(t.name.as_str().to_string()),
            }));
        }
        let n = self.theorem_name(t);
        self.taken(t, n);
        if self.env.get(n).is_none() {
            // The cited theorem's `Self` is its own impl's; the citing one's
            // comes back after it.
            let me = self.me.take();
            let proved = self.theorem(t, None);
            self.me = me;
            let why = match proved {
                Ok(()) => None,
                Err(Fail::Elab(why)) => Some(why),
                Err(Fail::Open(u)) => Some(self.unsolved(u)),
            };
            if let Some(why) = why {
                return Some(Err(format!(
                    "the theorem `{written}` it cites is not proved: {why}"
                )));
            }
        }
        Some(Ok(vyrn_prove::Term::Const(n)))
    }

    /// Readies the theorem `t`, named `n`, for a tactic that cites it: what
    /// its bounds take, which the prover's image does not record, and what
    /// each type has to give them.
    fn taken(&mut self, t: &'a ast::Theorem, n: Name) {
        if t.type_bounds.is_empty() || self.env.get(n).is_none() && !self.is_lemma(t) {
            return;
        }
        if !self.dicts.takes.contains_key(&n) {
            let o = self.open_types(&t.type_params, &t.type_bounds, true, &mut Scope::default());
            match o {
                Ok(o) if !o.given.is_empty() => drop(self.dicts.takes.insert(n, o.given)),
                _ => return,
            }
        }
        for tp in &t.type_params {
            let mut ps = self.granting(&t.type_bounds, &tp.name);
            let all = ps.len();
            ps.retain(|p| {
                p.name != Role::Eq.name() && self.protocol_path(p) != vyrn_logic::LAWFUL_EQ
            });
            // `==` is given for the types the theorem at hand names.
            if ps.len() < all {
                let named: Vec<Name> = self.types.keys().copied().collect();
                named.into_iter().for_each(|n| self.lawful(n));
            }
            self.provide(&ps);
        }
    }

    /// Whether `t` is an imported module's theorem.
    fn is_lemma(&self, t: &ast::Theorem) -> bool {
        self.program.lemmas.iter().any(|l| std::ptr::eq(l, t))
    }
}
