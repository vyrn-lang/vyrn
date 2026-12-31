//! `rewrite`, `simp` and `unfold`.

use super::*;

impl Prover<'_> {
    /// The level `u` of the type `ty : Type u`, which `Equal` takes.
    pub(super) fn type_level(&mut self, g: &Goal, ty: ExprId) -> Res<LevelId> {
        let l = self.sort_of(g, ty)?;
        let u = self.s.store().level_below(l);
        u.ok_or_else(|| self.fail(g, "an equation between two proofs"))
    }

    /// Rewrites the first instance of the equation `e`'s left side in
    /// `target`, and every copy of that instance: the next target, and the
    /// head that proves `target` from a proof of it. `None` where no
    /// instance occurs.
    pub(super) fn rewrite(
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
    pub(super) fn replace_by(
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

    pub(super) fn simp(&mut self, h: usize, g: &Goal, items: &[Term]) -> Res<Vec<(usize, Goal)>> {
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

    /// `t` with each `if` on `true` or `false`, or on a comparison of two
    /// constructors that take nothing, replaced by its branch, and each
    /// connective whose first operand is `true` or `false` by what that
    /// leaves: the kernel computes them.
    pub(super) fn settle(&mut self, t: ExprId) -> ExprId {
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
}
