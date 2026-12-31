//! Expressions as terms and propositions of the logic.

use super::*;

use vyrn_frontend::core::check::Flow;

impl<'a> Elab<'a> {
    /// Whether `ty` is `Prop`, the sort of claims, however its level is
    /// written.
    pub(super) fn is_prop(&mut self, ty: ExprId) -> bool {
        let zero = self.env.store.zero();
        match self.env.store.node(ty) {
            vyrn_logic::Expr::Sort(l) => self.env.store.level_eq(l, zero),
            _ => false,
        }
    }

    /// std/logic's function of the kernel name `name`, private to it.
    pub(super) fn logic_fn(&self, name: &str) -> Res<&'a Function> {
        let own = |f: &&Function| self.linked_name(f) == name;
        let f = self.program.functions.iter().find(own);
        f.ok_or_else(|| format!("the logic needs `{name}`"))
    }

    /// std/logic's `name`, a function of `Bool`s, applied to `args`.
    pub(super) fn on_bools(&mut self, name: &str, args: &[ExprId]) -> Res<ExprId> {
        let n = self.env.store.name(name);
        if self.env.get(n).is_none() {
            let f = self.logic_fn(name)?;
            self.func(f)?;
        }
        let f = self.env.store.cnst(n, &[]);
        Ok(self.env.store.apps(f, args))
    }

    pub(super) fn boolean(&mut self) -> ExprId {
        let b = self.env.store.name(vyrn_logic::BOOL);
        self.env.store.cnst(b, &[])
    }

    fn bit(&mut self, b: bool) -> ExprId {
        let n = if b { vyrn_logic::ON } else { vyrn_logic::OFF };
        let n = self.env.store.name(n);
        self.env.store.cnst(n, &[])
    }

    /// `e` as a proposition: a `Bool` value `b` is `b == true`.
    pub(super) fn prop(&mut self, e: &Expr, scope: &Scope) -> Res<ExprId> {
        let prop = self.env.store.sort(self.env.store.zero());
        // A call or a local has its own type, a `Bool` one included.
        let want = match e {
            Expr::Call { .. } | Expr::Var { .. } => None,
            _ => Some(prop),
        };
        let p = self.expr(e, want, scope)?;
        let t = self.type_of(p)?;
        let boolean = self.env.store.name(vyrn_logic::BOOL);
        if self.env.store.head_const(t).map(|h| h.0) != Some(boolean) {
            return Ok(p);
        }
        Ok(self.is_bool(p, true))
    }

    /// The `Bool` `v` as the proposition that it is `holds`.
    pub(super) fn is_bool(&mut self, v: ExprId, holds: bool) -> ExprId {
        let eq = self.env.eq();
        let st = &mut self.env.store;
        let zero = st.zero();
        let eq = st.cnst(eq, &[zero]);
        let [ty, b] = [
            vyrn_logic::BOOL,
            if holds {
                vyrn_logic::ON
            } else {
                vyrn_logic::OFF
            },
        ]
        .map(|n| {
            let n = st.name(n);
            st.cnst(n, &[])
        });
        st.apps(eq, &[ty, v, b])
    }

    /// `x.less(y)`, by the `Ord` impl of `x`'s type.
    fn less(&mut self, x: ExprId, y: ExprId, scope: &Scope) -> Res<ExprId> {
        if !self.granted.is_empty() {
            let t = self.type_of(x)?;
            if let Some(f) = self.granted(t, Role::Ord.member(0)) {
                return Ok(self.env.store.apps(f, &[x, y]));
            }
        }
        let key = self.key_of(x)?;
        let less = Role::Ord.member(0);
        let linked = vyrn_frontend::types::impl_method_name(Role::Ord.name(), &key, less);
        if let Some(r) = scope.rec.filter(|r| r.name == linked) {
            return self.ih(r, &[x, y], scope);
        }
        let sig = (self.member_fn(&key, less)?).ok_or_else(|| {
            let ty = self.program.spellings.written(&key);
            format!("no `{}` impl of `{ty}` is in scope", Role::Ord.name())
        })?;
        Ok(self.env.store.apps(sig.c, &[x, y]))
    }

    /// The level `u` of `Sort u`, the type of `ty`.
    pub(super) fn sort_level(&mut self, ty: ExprId) -> Res<vyrn_logic::LevelId> {
        let mut s = self.s();
        let sort = s.infer(ty).map_err(|e| format!("{e:?}"))?;
        let sort = s.whnf(sort).map_err(|e| format!("{e:?}"))?;
        match self.env.store.node(sort) {
            vyrn_logic::Expr::Sort(l) => Ok(l),
            _ => Err("a type whose type is no sort".into()),
        }
    }

    /// `e` as a term of type `want` where it is known.
    pub(super) fn expr(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<ExprId> {
        let relation = matches!(
            e,
            Expr::Binary { .. }
                | Expr::Unary {
                    op: ast::UnOp::Not,
                    ..
                }
        );
        let boolean = self.env.store.name(vyrn_logic::BOOL);
        match want {
            Some(w) if relation && self.env.store.head_const(w).map(|h| h.0) == Some(boolean) => {
                self.truth(e, scope)
            }
            _ => self.written(e, want, scope),
        }
    }

    /// `e` as a `Bool`, as a body and a condition read it: `==` is its type's
    /// `eq`, `<` its `less`, and a connective std/logic's function of it.
    pub(super) fn truth(&mut self, e: &Expr, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Unary {
                op: ast::UnOp::Not,
                expr,
                ..
            } => {
                let b = self.truth(expr, scope)?;
                self.negate(b)
            }
            Expr::Binary { op, lhs, rhs, .. } if connective(*op).is_some() => {
                let (l, r) = (self.truth(lhs, scope)?, self.truth(rhs, scope)?);
                let f = match op {
                    BinOp::And => vyrn_prove::BOTH,
                    BinOp::Or => vyrn_prove::ANY,
                    _ => vyrn_prove::IMPLIES,
                };
                self.on_bools(f, &[l, r])
            }
            Expr::Binary {
                op: op @ (BinOp::Eq | BinOp::NotEq),
                lhs,
                rhs,
                ..
            } => {
                let (l, r) = self.operands(*op, lhs, rhs, None, scope)?;
                let same = self.same(l, r, scope).map_err(|why| {
                    let shown = vyrn_frontend::core::check::spelled(e);
                    format!("`{shown}` has no decision in the logic: {why}")
                })?;
                match op {
                    BinOp::Eq => Ok(same),
                    _ => self.negate(same),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } if order(*op).is_some() => {
                let (l, r) = self.operands(*op, lhs, rhs, None, scope)?;
                let (swap, holds) = order(*op).expect("an operator of the table");
                let (x, y) = if swap { (r, l) } else { (l, r) };
                let less = self.less(x, y, scope)?;
                match holds {
                    true => Ok(less),
                    false => self.negate(less),
                }
            }
            _ => {
                let boolean = self.boolean();
                let v = self.written(e, Some(boolean), scope)?;
                if self.type_of(v)? == boolean {
                    return Ok(v);
                }
                let shown = vyrn_frontend::core::check::spelled(e);
                Err(format!("`{shown}` has no decision in the logic"))
            }
        }
    }

    /// `!b`.
    fn negate(&mut self, b: ExprId) -> Res<ExprId> {
        self.on_bools(vyrn_prove::FLIP, &[b])
    }

    /// `l == r` as a `Bool`: the `eq` of the operands' type, by its model's
    /// where the type is one of numbers.
    fn same(&mut self, l: ExprId, r: ExprId, scope: &Scope) -> Res<ExprId> {
        let (on, off) = (self.bit(true), self.bit(false));
        for (x, y) in [(l, r), (r, l)] {
            if y == on {
                return Ok(x);
            }
            if y == off {
                return self.negate(x);
            }
        }
        let member = Role::Eq.member(0);
        let own = self.type_of(l)?;
        // `a == b` in the body of its own type's `eq` is the recursion.
        if let (Some(rec), Ok(key)) = (scope.rec, self.key_of(l)) {
            let linked = vyrn_frontend::types::impl_method_name(Role::Eq.name(), &key, member);
            if linked == rec.name {
                return self.ih(rec, &[l, r], scope);
            }
        }
        let model = self.s().whnf(own).map_err(|e| format!("{e:?}"))?;
        let f = match self.member_of(model, member) {
            Ok(f) => f,
            Err(_) => self.member_of(own, member)?,
        };
        Ok(self.env.store.apps(f, &[l, r]))
    }

    /// The operands of `lhs op rhs`: a literal takes the other's type.
    fn operands(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<(ExprId, ExprId)> {
        let truth = matches!(op, BinOp::Eq | BinOp::NotEq);
        if matches!(lhs, Expr::Int(..)) {
            let r = self.expr(rhs, want, scope)?;
            let t = self.type_of(r)?;
            return Ok((self.expr(lhs, Some(t), scope)?, r));
        }
        if truth && matches!(rhs, Expr::Bool(..)) {
            // Against a `Bool` literal, the other side is a `Bool`:
            // `(x || y) == true` is what `x || y` answers.
            let b = self.boolean();
            let l = self.expr(lhs, Some(b), scope)?;
            return Ok((l, self.expr(rhs, Some(b), scope)?));
        }
        let relation = truth || order(op).is_some();
        let l = self.expr(lhs, want.filter(|_| !relation), scope)?;
        let t = self.type_of(l)?;
        Ok((l, self.expr(rhs, Some(t), scope)?))
    }

    fn written(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Int(n, _) => {
                let t = want.ok_or("a literal needs a type the context gives")?;
                let lit = self.env.store.nat_lit((*n as u64).into());
                // A type defined as `Int`, as each run-time integer is,
                // takes the literal as `Int`'s natural number.
                let model = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
                if let Some(f) = self.granted(model, Role::FromNat.member(0)) {
                    return Ok(self.env.store.app(f, lit));
                }
                let own = self.narrowed(t);
                let own = own.and_then(|k| vyrn_frontend::types::numeric_conv_target(&k));
                let fits = match own {
                    Some(Type::Int) => Some((64, true)),
                    Some(Type::IntN { bits, signed }) => Some((bits, signed)),
                    _ => None,
                };
                if let Some((bits, signed)) = fits {
                    let v = vyrn_frontend::checker::literal_value(*n);
                    if let Some(no) = vyrn_frontend::checker::misfit("integer", v, bits, signed) {
                        return Err(no.render());
                    }
                }
                let int = self.env.store.name(vyrn_logic::INT[0]);
                let of = match self.env.store.head_const(model) {
                    Some((h, _)) if h == int => {
                        let of = self.env.store.name(vyrn_logic::INT[1]);
                        self.env.store.cnst(of, &[])
                    }
                    Some((h, _)) => {
                        let key = (self.types.get(&h).cloned())
                            .ok_or("a literal at a type of no literals")?;
                        (self.member_fn(&key, Role::FromNat.member(0))?)
                            .ok_or_else(|| format!("no impl gives `{key}` a literal"))?
                            .c
                    }
                    None => return Err("a literal at no named type".into()),
                };
                Ok(self.env.store.app(of, lit))
            }
            Expr::Bool(b, _) => {
                let b = self
                    .env
                    .store
                    .name(if *b { vyrn_logic::ON } else { vyrn_logic::OFF });
                Ok(self.env.store.cnst(b, &[]))
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch: Some(other),
                ..
            } => {
                let x = self.expr(then_branch, want, scope)?;
                let t = self.type_of(x)?;
                let y = self.expr(other, Some(t), scope)?;
                self.ite(cond, x, y, t, scope)
            }
            Expr::Var { name, .. } => {
                if let Some((_, x)) = scope.locals.iter().rev().find(|(n, _)| n == name) {
                    return Ok(*x);
                }
                self.call(name, &[], want, scope)
            }
            // `Length.none()`: the member the type's impl gives.
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Method,
                ..
            } if self.owner(args, scope).is_some() => {
                let of = self.owner(args, scope).expect("just found");
                self.member_named(of, name, &args[1..], scope)
            }
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Method,
                ..
            } => {
                // A call of the member being elaborated, on a field of its
                // matched parameter, is that field's induction hypothesis.
                if let Some(r) = scope.rec.filter(|r| r.name.ends_with(&format!("${name}"))) {
                    let key = self.receiver_key(&args[0], scope)?;
                    if self.linked_member(&key, name).as_deref() == Some(r.name.as_str()) {
                        let xs = (args.iter())
                            .map(|a| self.expr(a, None, scope))
                            .collect::<Res<Vec<_>>>()?;
                        return self.ih(r, &xs, scope);
                    }
                }
                if !self.granted.is_empty() {
                    let recv = self.expr(&args[0], None, scope)?;
                    let t = self.type_of(recv)?;
                    if let Some(f) = self.granted(t, name) {
                        let mut xs = vec![recv];
                        for a in &args[1..] {
                            xs.push(self.expr(a, Some(t), scope)?);
                        }
                        return Ok(self.env.store.apps(f, &xs));
                    }
                }
                // A built-in member, which no impl of the receiver's type gives.
                let flows = vyrn_frontend::prelude::flows(name);
                let member = vyrn_frontend::prelude::method_surface(name);
                if !flows.is_empty() {
                    let recv = self.expr(&args[0], want, scope)?;
                    let key = self.key_of(recv).ok();
                    let own = key.and_then(|k| self.linked_member(&k, member)).is_some();
                    // A push answers its receiver with the value after its elements.
                    if !own && flows.contains(&Flow::Extend { from: 0, elem: 1 }) {
                        return self.push(recv, &args[1], scope);
                    }
                    if !own && flows.contains(&Flow::Same { from: 0 }) {
                        return self.copied(recv);
                    }
                }
                let sig = self.method(member, &args[0], scope)?;
                self.instance(member, sig.c, sig.types, args, want, scope)
            }
            // `T.fromNat(n)`: the member `T`'s bound gives.
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Static(of),
                ..
            } => self.member_named(of, name, args, scope),
            Expr::Call { name, args, .. } => self.call(name, args, want, scope),
            Expr::Binary { op, lhs, rhs, .. } if connective(*op).is_some() => {
                let l = self.prop(lhs, scope)?;
                let r = self.prop(rhs, scope)?;
                Ok(match connective(*op).expect("a connective") {
                    "" => self.env.store.pi(l, r),
                    c => {
                        let c = self.env.store.name(c);
                        let c = self.env.store.cnst(c, &[]);
                        self.env.store.apps(c, &[l, r])
                    }
                })
            }
            Expr::Unary {
                op: ast::UnOp::Not,
                expr,
                ..
            } => {
                // A `Bool` operand is `b == true`, as a condition reads one.
                let p = self.prop(expr, scope)?;
                Ok(self.not(p))
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (l, r) = self.operands(*op, lhs, rhs, want, scope)?;
                match op {
                    BinOp::Eq | BinOp::NotEq => {
                        // `==` compares values, which are the model's.
                        let own = self.type_of(l)?;
                        let t = self.s().whnf(own).map_err(|e| format!("{e:?}"))?;
                        for t in [own, t] {
                            if let Some((n, _)) = self.env.store.head_const(t) {
                                self.lawful(n);
                            }
                        }
                        let level = self.universe(t)?;
                        let eq = self.env.eq();
                        let eq = self.env.store.cnst(eq, &[level]);
                        let eq = self.env.store.apps(eq, &[t, l, r]);
                        Ok(match op {
                            BinOp::Eq => eq,
                            _ => self.not(eq),
                        })
                    }
                    op if order(*op).is_some() => {
                        let (swap, holds) = order(*op).expect("an operator of the table");
                        let (x, y) = if swap { (r, l) } else { (l, r) };
                        let less = self.less(x, y, scope)?;
                        Ok(self.is_bool(less, holds))
                    }
                    op if op_member(*op).is_some() => {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        let t = self.type_of(l)?;
                        if let Some(f) = self.granted(t, member) {
                            return Ok(self.env.store.apps(f, &[l, r]));
                        }
                        // A literal is a term of the model, so the built-in
                        // type is the one either operand or the context has.
                        let of = [Some(t), Some(self.type_of(r)?), want];
                        let of = of.into_iter().flatten().find_map(|t| self.narrowed(t));
                        if let Some(key) = of {
                            let sig = (self.member_fn(&key, member)?).ok_or_else(|| {
                                format!("no `{role}` impl of `{key}` is in scope")
                            })?;
                            return Ok(self.env.store.apps(sig.c, &[l, r]));
                        }
                        let (tn, _) = self
                            .env
                            .store
                            .head_const(t)
                            .ok_or("an operand of a type whose bounds give no such operator")?;
                        let key = self.types.get(&tn).ok_or("an operand of no logic type")?;
                        let linked = vyrn_frontend::types::impl_method_name(role, key, member);
                        let recurses = scope.rec.is_some_and(|r| r.name == linked);
                        if !recurses && self.function(&linked).is_none() {
                            let ty = self.program.spellings.written(key);
                            return Err(format!("no `{role}` impl of `{ty}` is in scope"));
                        }
                        self.apply(&linked, &[l, r], scope)
                    }
                    _ => Err(format!(
                        "the operator {op:?} has no meaning in the logic yet"
                    )),
                }
            }
            Expr::StructLit { name, fields, .. } => {
                let d = self
                    .decls()
                    .find(|d| d.name == *name)
                    .ok_or_else(|| format!("`{name}` names no declared type"))?;
                let Type::Record(fs) = &d.base else {
                    return Err(format!("`{name}` is no record"));
                };
                // A union's case stores no field whose type has one value.
                let case = self.with_variant(name).is_some();
                let stored = |f: &&ast::Field| {
                    !(case && vyrn_frontend::types::one_value(&f.ty, &self.program.type_decls))
                };
                let args = (fs.iter().filter(stored))
                    .map(|f| {
                        let v = fields.iter().find(|(n, _)| *n == f.name);
                        v.map(|(_, e)| e.clone())
                            .ok_or_else(|| format!("`{name}` needs its field `{}`", f.name))
                    })
                    .collect::<Res<Vec<_>>>()?;
                let (head, types) = self.ctor(name)?;
                self.instance(name, head, types, &args, want, scope)
            }
            Expr::Forall { var, ty, body, .. } => {
                let t = self.ty(ty, scope)?;
                let x = self.local(t);
                let mut inner = scope.clone();
                inner.locals.push((var.clone(), x));
                let p = self.prop(body, &inner)?;
                Ok(self.s().bind(true, &[x], p))
            }
            Expr::Lambda {
                params,
                body: ast::LambdaBody::Expr(body),
                ..
            } => {
                let mut t = want.ok_or("a lambda needs a function type the context gives")?;
                let mut inner = scope.clone();
                let mut xs = Vec::new();
                for p in params {
                    let (d, b) = self.pi(t, "a lambda")?;
                    let x = self.local(d);
                    t = self.env.store.instantiate(b, &[x]);
                    inner.locals.push((p.name.clone(), x));
                    xs.push(x);
                }
                let v = self.expr(body, Some(t), &inner)?;
                Ok(self.s().bind(false, &xs, v))
            }
            Expr::ArrayLit { elems, .. } => {
                let known = want.map(|t| self.elem(t)).transpose()?;
                let mut of = known.map(|k| k.0);
                let mut vs = Vec::new();
                for e in elems {
                    let v = self.expr(e, of, scope)?;
                    of = of.or(Some(self.type_of(v)?));
                    vs.push(v);
                }
                let elem = of.ok_or("an empty array needs a type the context gives")?;
                let u = self.universe(elem)?;
                Ok(self.listed(elem, u, &vs))
            }
            // The logic has no ownership: a moved value is the value.
            Expr::Consume { place, .. } => self.expr(place, want, scope),
            Expr::Field { expr, field, .. } => {
                let x = self.expr(expr, None, scope)?;
                let t = self.type_of(x)?;
                let (ind, _) = (self.env.store.head_const(t)).ok_or("a field of no named type")?;
                let key = self.types.get(&ind).ok_or("a field of no logic type")?;
                let d =
                    (self.named(key)).ok_or_else(|| format!("`{key}` names no declared type"))?;
                let Type::Record(fs) = &d.base else {
                    return Err(format!("`{key}` has no field `{field}`"));
                };
                let i = (fs.iter().position(|f| f.name == *field))
                    .ok_or_else(|| format!("`{key}` has no field `{field}`"))?;
                Ok(self.env.store.mk(vyrn_logic::Expr::Proj(ind, i as u32, x)))
            }
            _ => Err("this expression has no meaning in the logic yet".into()),
        }
    }

    /// `name(args)`: the induction hypothesis of the recursion being
    /// elaborated, a logic function, or a constructor of a logic type.
    fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<ExprId> {
        if let Some(r) = scope.rec.filter(|r| r.name == name) {
            // A lambda takes its type from the parameter it is passed for.
            let own = |p: &String| scope.locals.iter().rev().find(|(n, _)| n == p);
            let xs = (args.iter().enumerate())
                .map(|(i, a)| {
                    let own = r.params.get(i).and_then(own).map(|p| p.1);
                    let want = match (a, own) {
                        (Expr::Lambda { .. }, Some(x)) => Some(self.type_of(x)?),
                        _ => None,
                    };
                    self.expr(a, want, scope)
                })
                .collect::<Res<Vec<_>>>()?;
            return self.ih(r, &xs, scope);
        }
        // A function a parameter holds, applied to each argument in turn.
        if let Some(&(_, mut f)) = scope.locals.iter().rev().find(|(n, _)| n == name) {
            for a in args {
                let ft = self.type_of(f)?;
                let (d, _) = self.pi(ft, name)?;
                let x = self.expr(a, Some(d), scope)?;
                f = self.env.store.app(f, x);
            }
            return Ok(f);
        }
        let (head, types) = match self.function(name) {
            Some(f) => {
                let sig = self.func(f)?;
                (sig.c, sig.types)
            }
            None => self.ctor(name)?,
        };
        self.instance(name, head, types, args, want, scope)
    }

    /// The function being elaborated applied to `xs`: called on a field
    /// with its fixed parameters unchanged, it is the field's induction
    /// hypothesis applied to the generalized arguments.
    fn ih(&mut self, r: &Rec, xs: &[ExprId], scope: &Scope) -> Res<ExprId> {
        let own = |i: usize| {
            (scope.locals.iter().rev())
                .find(|(n, _)| *n == r.params[i])
                .map(|p| p.1)
        };
        let fixed = xs.len() == r.params.len()
            && (0..xs.len()).all(|i| i == r.on || r.general.contains(&i) || own(i) == Some(xs[i]));
        match (fixed, r.ihs.iter().find(|(x, _)| xs.get(r.on) == Some(x))) {
            (true, Some(&(_, ih))) => {
                let ys: Vec<ExprId> = r.general.iter().map(|&i| xs[i]).collect();
                Ok(self.env.store.apps(ih, &ys))
            }
            _ => Err(format!(
                "`{}` recurses on no field of its matched parameter",
                r.name
            )),
        }
    }

    /// The logic function `name`, which has no type parameter, applied to
    /// `xs`.
    fn apply(&mut self, name: &str, xs: &[ExprId], scope: &Scope) -> Res<ExprId> {
        if let Some(r) = scope.rec.filter(|r| r.name == name) {
            return self.ih(r, xs, scope);
        }
        let f = self
            .function(name)
            .ok_or_else(|| format!("`{name}` names no function"))?;
        match self.func(f)? {
            Sig { c, types: 0 } => Ok(self.env.store.apps(c, xs)),
            _ => Err(format!(
                "`{name}` has type parameters, which an operator does not infer"
            )),
        }
    }

    fn not(&mut self, p: ExprId) -> ExprId {
        let not = self.env.store.name(vyrn_logic::NOT);
        let not = self.env.store.cnst(not, &[]);
        self.env.store.app(not, p)
    }
}
