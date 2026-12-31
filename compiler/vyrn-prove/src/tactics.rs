//! Tactics that open a goal: `intro`, `apply`, `exact` and what closes one by a contradiction.

use super::*;

impl Prover<'_> {
    /// `t` with the arguments it states, and before them its types and what
    /// their bounds give. The arguments fix those, then `want`, the type of
    /// the whole; `None` where one stays open.
    pub(super) fn applied(
        &mut self,
        g: &Goal,
        t: &Term,
        want: Option<ExprId>,
    ) -> Res<Option<ExprId>> {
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
    pub(super) fn ctor_named(&mut self, g: &Goal, name: &str) -> Res<Option<Name>> {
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
    pub(super) fn constant(&mut self, g: &Goal, n: Name) -> Res<(ExprId, Vec<Name>)> {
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

    pub(super) fn intro(
        &mut self,
        h: usize,
        g: &Goal,
        names: &[String],
    ) -> Res<Vec<(usize, Goal)>> {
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
    pub(super) fn open_pis(&mut self, mut ty: ExprId, limit: usize) -> (Vec<ExprId>, ExprId) {
        let mut xs = Vec::new();
        while let (Expr::Pi(d, b), true) = (self.s.store().node(ty), xs.len() < limit) {
            let d = self.beta(d);
            let x = self.s.local(d);
            ty = self.s.store().instantiate(b, &[x]);
            xs.push(x);
        }
        (xs, ty)
    }

    pub(super) fn apply(&mut self, h: usize, g: &Goal, t: &Term) -> Res<Vec<(usize, Goal)>> {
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

    pub(super) fn mentions(&mut self, e: ExprId, x: ExprId) -> bool {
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
    pub(super) fn by_types(&mut self, g: &Goal, mv: &[ExprId], m: &mut Metas) -> Res<()> {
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
    pub(super) fn give(
        &mut self,
        g: &Goal,
        f: ExprId,
        mv: &[ExprId],
        m: &mut Metas,
    ) -> Option<String> {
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
    pub(super) fn member(
        &mut self,
        g: &Goal,
        ty: ExprId,
        protocol: Name,
        member: Name,
    ) -> Option<ExprId> {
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
    pub(super) fn candidates(
        &mut self,
        g: &Goal,
        f: ExprId,
        mv: &[ExprId],
    ) -> Option<(ExprId, Vec<ExprId>)> {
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

    pub(super) fn metas(&mut self, vars: &[ExprId], levels: &[Name]) -> Metas {
        let mut m = Metas::default();
        vars.iter().for_each(|x| m.var(*x));
        levels.iter().for_each(|n| m.level(*n));
        m
    }

    pub(super) fn eq_sides(&mut self, e: ExprId) -> Option<(LevelId, ExprId, ExprId, ExprId)> {
        eq_sides(&mut self.s, e)
    }

    /// `Eq.refl` proving `target` where its sides are definitionally equal.
    pub(super) fn refl(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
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
    pub(super) fn both(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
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
    pub(super) fn absurd(&mut self, g: &Goal, target: ExprId) -> Res<Option<ExprId>> {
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
    pub(super) fn inject(&mut self, g: &Goal, target: ExprId) -> Res<Option<(ExprId, ExprId)>> {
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
    pub(super) fn field_eqs(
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
    pub(super) fn congruence(&mut self, g: &Goal, target: ExprId) -> Res<Option<(ExprId, ExprId)>> {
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
    pub(super) fn sort_of(&mut self, g: &Goal, ty: ExprId) -> Res<LevelId> {
        let s = self.s.infer(ty);
        let s = self.kernel(g, s)?;
        let s = self.s.whnf(s);
        let s = self.kernel(g, s)?;
        match self.s.store().node(s) {
            Expr::Sort(l) => Ok(l),
            _ => Err(self.fail(g, "a type that lives in no universe")),
        }
    }
}
