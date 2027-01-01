//! Members and intrinsics as functions of the logic.

use super::*;

impl<'a> Elab<'a> {
    /// `T.m`, a tactic's argument: the theorem `T.m` an impl proves, or the
    /// member `m` an impl gives the type `T`, such as `Nat.add`, the
    /// definition `+` on `Nat` reads.
    pub(super) fn member(&mut self, ty: &Expr, m: &str) -> Res<vyrn_prove::Term> {
        let Expr::Var { name: tn, .. } = ty else {
            return Err("a tactic's argument is a name or a type's member".into());
        };
        // `Self` is the type whose impl the theorem is proved for.
        let tn = match &self.me {
            Some(me) if tn == ast::SELF => self.program.spellings.written(me).to_string(),
            _ => tn.clone(),
        };
        let tn = &tn;
        // A type parameter's member or law is a hypothesis of that name.
        if self.bounded.iter().any(|b| b == tn) {
            return Ok(vyrn_prove::Term::Name(format!("{tn}.{m}")));
        }
        if let Some(t) = self.cited(&format!("{}.{m}", self.program.spellings.written(tn))) {
            return t;
        }
        let key = match (self.named(tn), &self.me) {
            (_, Some(me)) if self.program.spellings.written(me) == tn => me.clone(),
            (Some(d), _) => d.name.to_string(),
            _ => tn.clone(),
        };
        let c = (self.member_fn(&key, m)?)
            .ok_or_else(|| format!("no impl gives `{tn}` a member `{m}`"))?
            .c;
        // A tactic names a member to read its body.
        if let Some(why) = (self.linked_member(&key, m)).and_then(|l| self.opaque.get(&l)) {
            return Err(format!("`{tn}.{m}` has no meaning in the logic: {why}"));
        }
        let (n, _) = self
            .env
            .store
            .head_const(c)
            .expect("a function is a constant");
        Ok(vyrn_prove::Term::Const(n))
    }

    /// The function `recv.m(..)` calls: the member `m` an impl gives the
    /// receiver's type.
    pub(super) fn method(&mut self, m: &str, recv: &Expr, scope: &Scope) -> Res<Sig> {
        let key = self.receiver_key(recv, scope)?;
        (self.member_fn(&key, m)?).ok_or_else(|| format!("no impl gives `{key}` a member `{m}`"))
    }

    /// The program's name of the function the impl for the type keyed
    /// `key` gives as its member `m`, where a program impl gives one.
    pub(super) fn linked_member(&self, key: &str, m: &str) -> Option<String> {
        let named = |f: &Function| f.name.ends_with(&format!("${m}")) || f.name == m;
        let block = self.program.impls.iter().find(|b| {
            vyrn_frontend::types::owner_key(&b.ty).as_deref() == Some(key)
                && b.methods.iter().any(named)
        })?;
        block.member(m)
    }

    /// The key of the type of the receiver `recv`, by its own type.
    pub(super) fn receiver_key(&mut self, recv: &Expr, scope: &Scope) -> Res<String> {
        let r = self.expr(recv, None, scope)?;
        self.key_of(r)
    }

    /// The key of the type of the term `r`, by its own type.
    pub(super) fn key_of(&mut self, r: ExprId) -> Res<String> {
        // The receiver's own type names its impl: `Int8`'s, not the `Int`
        // it unfolds to.
        let t = self.type_of(r)?;
        let (tn, _) = (self.env.store.head_const(t)).ok_or("a receiver of no named type")?;
        let key = self.types.get(&tn).ok_or("a receiver of no logic type")?;
        Ok(key.clone())
    }

    /// The member `m` an impl gives the type keyed `key`: the program's
    /// impl's function, or a built-in type's intrinsic, which the logic
    /// reads as its model's member of the same protocol and name where the
    /// model has one, and as a function it knows nothing of otherwise.
    pub(super) fn member_fn(&mut self, key: &str, m: &str) -> Res<Option<Sig>> {
        let sig = self.member_sig(key, m)?;
        // A type's `==` comes with the proofs that it is equality, so a
        // tactic reads one as a claim wherever it meets it.
        if m == Role::Eq.member(0) {
            let of = self.types.iter().find(|(_, k)| *k == key).map(|(n, _)| *n);
            of.into_iter().for_each(|n| self.lawful(n));
        }
        Ok(sig)
    }

    pub(super) fn member_sig(&mut self, key: &str, m: &str) -> Res<Option<Sig>> {
        if let Some(linked) = self.linked_member(key, m) {
            let f = (self.function(&linked))
                .ok_or_else(|| format!("`{key}.{m}` has no meaning in the logic"))?;
            return self.func(f).map(Some);
        }
        let program = self.program;
        let sig = (program.protocols.iter())
            .chain(vyrn_frontend::prelude::protocols(&program.protocols))
            .filter(|p| vyrn_frontend::prelude::BUILT_IN.contains(&(p.name.as_str(), key)))
            .find_map(|p| Some((p, p.methods.iter().find(|s| s.name == m)?)));
        let Some((p, sig)) = sig else {
            return Ok(None);
        };
        self.intrinsic(&p.assoc, sig, key, m).map(Some)
    }

    /// A copy of `x`, whose own type gives no `copy`: `x`, where no part of a
    /// value of the type may have an `impl Copy` either. Such an impl answers
    /// what its body says, and one of a type parameter's type is not known, so
    /// any other copy is an opaque function of `x`.
    pub(super) fn copied(&mut self, x: ExprId) -> Res<ExprId> {
        let t = self.type_of(x)?;
        if self.copies_to_itself(t) {
            return Ok(x);
        }
        let level = self.universe(t)?;
        let st = &mut self.env.store;
        let n = st.name(&format!("{}.copied", vyrn_logic::BUILTINS));
        if self.env.get(n).is_none() {
            let st = &mut self.env.store;
            let u = st.name("u");
            let of = st.param(u);
            let of = st.succ(of);
            let sort = st.sort(of);
            let a = self.local(sort);
            let v = self.local(a);
            let decl = Decl::Opaque {
                name: n,
                params: vec![u],
                ty: self.s().bind(true, &[a, v], a),
                value: self.s().bind(false, &[a, v], v),
            };
            (self.env.add(decl)).map_err(|e| format!("the logic kernel refuses a copy: {e:?}"))?;
        }
        let st = &mut self.env.store;
        let c = st.cnst(n, &[level]);
        Ok(st.apps(c, &[t, x]))
    }

    /// Whether no value of the logic's type `t` holds a part with an
    /// `impl Copy`, or one whose type is not known here.
    fn copies_to_itself(&self, t: ExprId) -> bool {
        let (head, args) = self.env.store.spine(t);
        let key = (self.env.store.head_const(head)).and_then(|(n, _)| self.types.get(&n));
        key.is_some_and(|k| self.parts_copy_to_themselves(k))
            && args.iter().all(|a| self.copies_to_itself(*a))
    }

    /// [`Elab::copies_to_itself`] of the type keyed `key`, its type parameters
    /// left to the arguments.
    fn parts_copy_to_themselves(&self, key: &str) -> bool {
        let mut seen = vec![key.to_string()];
        let mut at = 0;
        while at < seen.len() {
            if seen[..at].contains(&seen[at]) {
                at += 1;
                continue;
            }
            if (self.linked_member(&seen[at], Role::Copy.member(0))).is_some() {
                return false;
            }
            let d = self.named(&seen[at]);
            at += 1;
            let Some(d) = d else {
                // The first key names a type the logic holds.
                if at == 1 {
                    continue;
                }
                return false;
            };
            let mut plain = true;
            vyrn_frontend::types::walk_type(&d.base, &mut |t| match t {
                Type::Param(p) | Type::Named(p) if d.type_params.iter().any(|q| *q.name == **p) => {
                }
                t if t.is_string() => {}
                Type::Named(n) | Type::App(ast::Head::Decl(n), _) => seen.push(n.to_string()),
                // A union's case is a type declared apart, held by its shape.
                Type::Enum(vs) => {
                    let of = vs.iter().filter(|v| self.named(&v.name).is_some());
                    seen.extend(of.map(|v| v.name.to_string()));
                }
                Type::Record(_) | Type::Union(_) | Type::Unit => {}
                Type::App(ast::Head::Intrinsic(ast::Intrinsic::Array), _) => {}
                t => plain &= t.is_scalar(),
            });
            if !plain {
                return false;
            }
        }
        true
    }

    /// The built-in type `key`'s intrinsic member `m`, of the protocol's
    /// signature `sig`: its model's member `m` where the model's type has
    /// one and the answer is no built-in type's value, so `Int64`'s `eq` is
    /// `Int`'s, else a constant of its type the logic knows nothing of.
    fn intrinsic(
        &mut self,
        assoc: &[(String, Option<Type>)],
        sig: &ast::MethodSig,
        key: &str,
        m: &str,
    ) -> Res<Sig> {
        let linked = format!("{}.{key}.{m}", vyrn_logic::BUILTINS);
        if let Some(sig) = self.fns.get(&linked) {
            return Ok(*sig);
        }
        let me = (vyrn_frontend::types::numeric_conv_target(key))
            .or_else(|| {
                Some(Type::string()).filter(|t| vyrn_frontend::types::built_in_key(t) == Some(key))
            })
            .ok_or_else(|| format!("`{key}` is no built-in type"))?;
        let scope = Scope::default();
        let mut xs = Vec::new();
        let recv = sig.recv.as_ref().map(|_| me.clone());
        // A built-in impl binds each associated type to the type itself:
        // `Int64`'s `Eq` compares with `Int64`.
        let own = |t: &Type| {
            let mut t = vyrn_frontend::types::with_self(t.clone(), &me);
            vyrn_frontend::types::walk_type_mut(&mut t, &mut |x| {
                if matches!(x, Type::Param(n) | Type::Named(n) if assoc.iter().any(|(a, _)| *a == **n))
                {
                    *x = me.clone();
                }
            });
            t
        };
        for t in recv.iter().chain(&sig.params) {
            let t = own(t);
            let ty = self.ty(&t, &scope)?;
            xs.push(self.local(ty));
        }
        let ret = self.ty(&own(&sig.ret), &scope)?;
        let ty = self.s().bind(true, &xs, ret);
        let st = &mut self.env.store;
        let n = st.name(&linked);
        let c = st.cnst(n, &[]);
        if self.env.get(n).is_none() {
            // A built-in type holds only some of its model's values: a sum
            // of `Int`s can leave `UInt8`, whose own sum wraps. So the
            // model's member speaks for one that answers `Bool`, never for
            // one that answers a built-in type.
            let value = match self.narrowed(ret) {
                Some(_) => None,
                None => self.modeled(key, m, &xs)?,
            };
            let decl = match value {
                Some(value) => Decl::Def {
                    name: n,
                    params: Vec::new(),
                    ty,
                    value,
                    hint: self.env.regular(value),
                },
                // No axiom: an opaque function of a value of its result
                // type, which no proof sees through.
                None => {
                    let w = (self.inhabitant(ret, 4)).ok_or_else(|| {
                        format!("`{key}.{m}` answers a type with no value in the logic")
                    })?;
                    Decl::Opaque {
                        name: n,
                        params: Vec::new(),
                        ty,
                        value: self.s().bind(false, &xs, w),
                    }
                }
            };
            // Its model's own laws may have read it since.
            if self.env.get(n).is_none() {
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{key}.{m}`: {e:?}"))?;
            }
        }
        let sig = Sig { c, types: 0 };
        self.fns.insert(linked, sig);
        Ok(sig)
    }

    /// A value of the logic type `ty`: its first constructor whose fields
    /// all have one, within `depth` constructors deep.
    pub(super) fn inhabitant(&mut self, ty: ExprId, depth: u32) -> Option<ExprId> {
        let ty = self.s().whnf(ty).ok()?;
        let (head, args) = self.env.store.spine(ty);
        let (ind, ls) = self.env.store.head_const(head)?;
        let Some(Kind::Inductive {
            num_params, ctors, ..
        }) = self.env.get(ind).map(|c| &c.kind)
        else {
            return None;
        };
        let (num_params, ctors) = (*num_params as usize, ctors.to_vec());
        let ls = self.env.store.levels(ls).to_vec();
        'ctor: for k in ctors {
            let c = self.env.get(k)?;
            let (own, cty) = (c.params.to_vec(), c.ty);
            let st = &mut self.env.store;
            let mut t = st.inst_params(cty, &own, &ls);
            let mut v = st.cnst(k, &ls);
            for a in args.iter().take(num_params) {
                let vyrn_logic::Expr::Pi(_, b) = self.env.store.node(t) else {
                    continue 'ctor;
                };
                let st = &mut self.env.store;
                t = st.instantiate(b, &[*a]);
                v = st.app(v, *a);
            }
            while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(t) {
                let field = match depth {
                    0 => None,
                    _ => self.inhabitant(d, depth - 1),
                };
                let Some(f) = field else {
                    continue 'ctor;
                };
                let st = &mut self.env.store;
                t = st.instantiate(b, &[f]);
                v = st.app(v, f);
            }
            return Some(v);
        }
        None
    }

    /// The built-in type `key`'s member `m` over the locals `xs` of its
    /// signature, as its model's member: `a.eq(b)` on the model's values,
    /// where the model has an `m`.
    fn modeled(&mut self, key: &str, m: &str, xs: &[ExprId]) -> Res<Option<ExprId>> {
        let Some(k) = self.model_of(key)? else {
            return Ok(None);
        };
        if k == key || self.member_fn(&k, m)?.is_none() {
            return Ok(None);
        }
        let n = self
            .env
            .store
            .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
        let Some(Kind::Def { value: model, .. }) = self.env.get(n).map(|c| &c.kind) else {
            return Ok(None);
        };
        let (model, me) = (*model, self.env.store.cnst(n, &[]));
        let mut scope = Scope::default();
        let mut ys = Vec::new();
        for (i, &x) in xs.iter().enumerate() {
            let t = self.s().local_type(x);
            let t = (self.env.store).replace(t, &mut |_, y, _| (y == me).then_some(model));
            let y = self.local(t);
            scope.locals.push((format!("{i}"), y));
            ys.push(y);
        }
        let args: Vec<Expr> = (0..xs.len())
            .map(|i| Expr::var(format!("{i}"), 0))
            .collect();
        let mut call = Expr::call(m, args, 0);
        if let Expr::Call { form, .. } = &mut call {
            *form = ast::CallForm::Method;
        }
        let v = self.expr(&call, None, &scope)?;
        Ok(Some(self.s().bind(false, &ys, v)))
    }

    /// The program key of the model of the built-in type `key`, the type
    /// its definition in the logic unfolds to.
    fn model_of(&mut self, key: &str) -> Res<Option<String>> {
        let n = self
            .env
            .store
            .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
        let value = match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Def { value, .. }) => *value,
            _ => return Ok(None),
        };
        let head = self.env.store.head_const(value).map(|h| h.0);
        Ok(head.and_then(|h| self.types.get(&h).cloned()))
    }

    /// `head` applied to `args`, its first `types` parameters inferred: its
    /// universe parameters and those arguments are metavariables, matched
    /// against each argument's type and then against `want`.
    pub(super) fn instance(
        &mut self,
        name: &str,
        head: ExprId,
        types: usize,
        args: &[Expr],
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<ExprId> {
        let kernel = |e: vyrn_logic::KernelError| format!("{e:?}");
        let mut m = Metas::default();
        // A proposition whose rules are being read is a local yet.
        let n = self.env.store.head_const(head).map(|h| h.0);
        let own = (n.and_then(|n| self.env.get(n)))
            .map(|c| c.params.to_vec())
            .unwrap_or_default();
        let st = &mut self.env.store;
        let root = st.name("_v");
        let fresh: Vec<Name> = (0..own.len() as u64)
            .map(|i| st.name_num(root, self.fresh + i))
            .collect();
        self.fresh += own.len() as u64;
        let levels: Vec<LevelId> = fresh.iter().map(|u| st.param(*u)).collect();
        fresh.iter().for_each(|u| m.level(*u));
        let head = st.inst_params(head, &own, &levels);
        let mut ty = self.s().infer(head).map_err(kernel)?;
        let mut vars = Vec::new();
        for _ in 0..types {
            let (d, b) = self.pi(ty, name)?;
            let x = self.local(d);
            m.var(x);
            vars.push(x);
            ty = self.env.store.instantiate(b, &[x]);
        }
        // The members its bounds take, filled once the types are known.
        let given = n.and_then(|n| self.dicts.takes.get(&n)).cloned();
        let given = given.unwrap_or_default();
        for _ in &given {
            let (d, b) = self.pi(ty, name)?;
            let x = self.local(d);
            ty = self.env.store.instantiate(b, &[x]);
        }
        // Each argument's domain, a hole standing for each earlier argument:
        // a lambda is elaborated last, once the others fix its types.
        let mut holes = Vec::new();
        let mut doms = Vec::new();
        for _ in args {
            let (d, b) = self.pi(ty, name)?;
            let hole = self.local(d);
            doms.push(d);
            holes.push(hole);
            ty = self.env.store.instantiate(b, &[hole]);
        }
        let lambda = |a: &Expr| matches!(a, Expr::Lambda { .. });
        let order = (0..args.len())
            .filter(|&i| !lambda(&args[i]))
            .chain((0..args.len()).filter(|&i| lambda(&args[i])));
        let mut xs: Vec<Option<ExprId>> = vec![None; args.len()];
        for i in order {
            let filled: Vec<(ExprId, ExprId)> = (holes.iter().zip(&xs))
                .filter_map(|(&h, x)| Some((h, (*x)?)))
                .collect();
            let d = (self.env.store).replace(doms[i], &mut |_, y, _| {
                filled.iter().find(|(h, _)| *h == y).map(|p| p.1)
            });
            let solved = m.solved();
            let known = m.subst(&mut self.env.store, d);
            let want = (solved || lambda(&args[i])).then_some(known);
            let x = self.expr(&args[i], want, scope)?;
            let mut xt = self.type_of(x)?;
            // An array given for a list is the list it is defined as.
            let head = |st: &vyrn_logic::Store, t| st.head_const(t).map(|h| h.0);
            if !solved && head(&self.env.store, xt) != head(&self.env.store, d) {
                xt = self.s().whnf(xt).map_err(kernel)?;
            }
            if !m.matches(&self.env.store, d, xt)
                && !(solved && self.s().is_def_eq(known, xt).map_err(kernel)?)
            {
                return Err(format!("an argument of `{name}` has another type"));
            }
            // A type argument's universe is the one its value's type is in.
            for &v in &vars {
                if let Some(val) = m.get(v) {
                    let u = self.universe(val)?;
                    let st = &mut self.env.store;
                    let up = st.succ(u);
                    let at = st.sort(up);
                    let vt = self.s().local_type(v);
                    m.matches(&self.env.store, vt, at);
                }
            }
            xs[i] = Some(x);
        }
        let xs: Vec<ExprId> = xs.into_iter().map(|x| x.expect("each argument")).collect();
        let filled: Vec<(ExprId, ExprId)> = holes.iter().copied().zip(xs.iter().copied()).collect();
        ty = (self.env.store).replace(ty, &mut |_, y, _| {
            filled.iter().find(|(h, _)| *h == y).map(|p| p.1)
        });
        if let Some(mut w) = want {
            // As an argument: a list wanted as an array is the array's own.
            let head = |t| self.env.store.head_const(t).map(|h| h.0);
            if head(w) != head(ty) {
                w = self.s().whnf(w).map_err(kernel)?;
            }
            m.matches(&self.env.store, ty, w);
        }
        if !m.solved() {
            return Err(format!("the type arguments of `{name}` are not known here"));
        }
        let head = m.subst(&mut self.env.store, head);
        let targs: Vec<ExprId> = vars.iter().filter_map(|v| m.get(*v)).collect();
        let mut out = self.env.store.apps(head, &targs);
        for g in given {
            let m = self.env.store.show_name(g.member);
            let x = self.member_of(targs[g.of], &m)?;
            out = self.env.store.app(out, x);
        }
        Ok(self.env.store.apps(out, &xs))
    }

    /// The declared type a member call's first argument names, where no local
    /// has that name.
    pub(super) fn owner<'e>(&self, args: &'e [Expr], scope: &Scope) -> Option<&'e str> {
        let Some(Expr::Var { name, .. }) = args.first() else {
            return None;
        };
        let local = scope.locals.iter().any(|(n, _)| n == name);
        (!local && self.decls().any(|d| d.name == *name)).then_some(name)
    }

    /// The member `name`, which takes no receiver, of the type or type
    /// parameter `of`, applied to `args`.
    pub(super) fn member_named(
        &mut self,
        of: &str,
        name: &str,
        args: &[Expr],
        scope: &Scope,
    ) -> Res<ExprId> {
        let param = scope.types.iter().rev().find(|(n, _)| n == of).map(|t| t.1);
        let ty = match param {
            Some(t) => t,
            None => self.ty(&Type::Named(of.into()), scope)?,
        };
        let mut f = self.member_of(ty, name)?;
        for a in args {
            let ft = self.type_of(f)?;
            let (d, _) = self.pi(ft, name)?;
            let x = self.expr(a, Some(d), scope)?;
            f = self.env.store.app(f, x);
        }
        Ok(f)
    }

    /// The member `m` of the type `ty`, by its bound or its impl.
    pub(super) fn member_of(&mut self, ty: ExprId, m: &str) -> Res<ExprId> {
        if let Some(x) = self.granted(ty, m) {
            return Ok(x);
        }
        if ty == self.boolean() && m == Role::Eq.member(0) {
            return self.on_bools(vyrn_prove::AGREE, &[]);
        }
        let key = (self.env.store.head_const(ty)).and_then(|(n, _)| self.types.get(&n).cloned());
        let key = key.ok_or_else(|| format!("a type with no member `{m}`"))?;
        match self.member_fn(&key, m)? {
            Some(Sig { c, types: 0 }) => Ok(c),
            _ => Err(format!("no impl gives `{key}` a member `{m}`")),
        }
    }
}
