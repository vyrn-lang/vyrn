//! Logic functions: a body by recursion on a parameter, and the rules that show it.

use super::*;

impl<'a> Elab<'a> {
    /// Declares what every claim and tactic reads where std/logic is the
    /// root: `Bool`, equality and the connectives. Every other program has
    /// them of the image std/logic was proved into.
    pub(super) fn found(&mut self) -> Res<()> {
        let equal = self.env.eq();
        if self.founded || self.env.get(equal).is_some() {
            return Ok(());
        }
        self.founded = true;
        let st = &mut self.env.store;
        let one = st.succ(st.zero());
        let ty = st.sort(one);
        let [name, off, on] =
            [vyrn_logic::BOOL, vyrn_logic::OFF, vyrn_logic::ON].map(|n| st.name(n));
        let boolean = st.cnst(name, &[]);
        let ctors = vec![(off, boolean), (on, boolean)];
        let decl = Decl::Inductive(vyrn_logic::Inductive {
            params: Vec::new(),
            num_params: 0,
            types: vec![vyrn_logic::IndType { name, ty, ctors }],
        });
        (self.env.add(decl)).map_err(|e| format!("the logic kernel refuses `Bool`: {e:?}"))?;
        for name in [
            vyrn_logic::EQ,
            vyrn_logic::AND,
            vyrn_logic::OR,
            vyrn_logic::TRUE,
            vyrn_logic::FALSE,
            vyrn_logic::NOT,
        ] {
            let f = self.logic_fn(name)?;
            self.func(f)?;
        }
        Ok(())
    }

    /// The constant of the logic function `f`, elaborated once.
    pub(super) fn func(&mut self, f: &Function) -> Res<Sig> {
        self.found()?;
        if let Some(sig) = self.fns.get(f.name.as_str()) {
            return Ok(*sig);
        }
        let shown = f.name.as_str();
        if self.open.iter().any(|n| n == shown) {
            return Err(format!(
                "`{shown}` calls itself outside a `match` on a parameter that is its whole body"
            ));
        }
        if let Some(p) = (f.params.iter()).find(|p| p.capability == ast::Capability::Modify) {
            return Err(format!(
                "`{shown}` changes its argument `{}`, and a call in the logic only answers a value",
                p.name
            ));
        }
        let stmts = f.body.written().map(|b| &b.stmts[..]).unwrap_or_default();
        let mut scope = Scope::default();
        let Opened {
            levels,
            mut xs,
            given,
            ..
        } = self.open_types(&f.type_params, &f.type_bounds, false, &mut scope)?;
        for p in &f.params {
            let ty = self.ty(&p.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
        }
        let ret = self.ty(&f.ret, &scope)?;
        if let Some(rules) = &f.rules {
            let heads = xs.len() - f.params.len();
            return self.ruled(f, rules, stmts, (levels, xs, heads), given, &scope);
        }
        self.open.push(shown.to_string());
        let value = match stmts {
            [Stmt::Return {
                value: Some(Expr::Match {
                    scrutinee, arms, ..
                }),
                ..
            }] => self.matched(f, scrutinee, arms, ret, &scope, true, &Next::End),
            _ => self.block(f, stmts, &Next::End, ret, &scope),
        };
        self.open.pop();
        // A body the logic has no meaning for makes the function opaque, as
        // a built-in's intrinsic is: a proof may rewrite its calls, never
        // read through one. A recursive call outside its `match` stays an
        // error, as does a result type with no value.
        let (value, opaque) = match value {
            Ok(v) => (v, false),
            Err(why) if why.contains("calls itself") => return Err(why),
            Err(why) => {
                if let Some(varies) = self.varies(shown) {
                    return Err(varies);
                }
                let w = self.inhabitant(ret, 4).ok_or_else(|| why.clone())?;
                self.opaque.insert(shown.to_string(), why);
                (w, true)
            }
        };
        let mut s = self.s();
        let value = s.bind(false, &xs, value);
        let ty = s.bind(true, &xs, ret);
        let name = self.linked_name(f);
        let st = &mut self.env.store;
        let n = st.name(&name);
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let c = st.cnst(n, &ls);
        match self.env.get(n) {
            // The export defines it: the Vyrn body must be that definition.
            Some(_) => {
                let mut s = self.s();
                let known = s.infer(c).map_err(|e| format!("{e:?}"))?;
                if !s.is_def_eq(known, ty).unwrap_or(false)
                    || !s.is_def_eq(c, value).unwrap_or(false)
                {
                    return Err(format!("`{shown}` is not the logic's `{name}`"));
                }
            }
            None => {
                let decl = match opaque {
                    true => Decl::Opaque {
                        name: n,
                        params: levels,
                        ty,
                        value,
                    },
                    false => Decl::Def {
                        name: n,
                        params: levels,
                        ty,
                        value,
                        hint: self.env.regular(value),
                    },
                };
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{shown}`: {e:?}"))?;
            }
        }
        let sig = Sig {
            c,
            types: f.type_params.len(),
        };
        if !given.is_empty() {
            self.dicts.takes.insert(n, given);
        }
        self.fns.insert(f.name.as_str().to_string(), sig);
        Ok(sig)
    }

    /// Why two calls of `name` with the same arguments may answer differently, so
    /// that it is no function of the logic.
    fn varies(&mut self, name: &str) -> Option<String> {
        let (path, reason) = self.fence.as_mut()?.search(name)?;
        let speech = self.program.spellings.speech(None);
        let at = |n: &&str| speech.name(n);
        let called: Vec<String> = path.iter().skip(1).map(at).collect();
        let by = match called.is_empty() {
            true => String::new(),
            false => format!(" calls `{}`, which", called.join("` -> `")),
        };
        Some(format!(
            "`{}`{by} {reason}, so two calls of it may answer differently",
            at(&name)
        ))
    }

    /// The proposition `f`, given by its rules: an inductive family of
    /// proofs with a constructor for each rule. Its first `heads` of `xs` are
    /// its parameters, the types it is over; its own arguments are indices,
    /// which each rule's claim fixes.
    fn ruled(
        &mut self,
        f: &Function,
        rules: &[ast::PropRule],
        claims: &[Stmt],
        (levels, xs, heads): (Vec<Name>, Vec<ExprId>, usize),
        given: Vec<vyrn_prove::Given>,
        scope: &Scope,
    ) -> Res<Sig> {
        let shown = f.name.as_str().to_string();
        let name = self.linked_name(f);
        let n = self.env.store.name(&name);
        let prop = self.env.store.sort(self.env.store.zero());
        let ty = self.s().bind(true, &xs, prop);
        let types = f.type_params.len();
        // While its rules are read the proposition is a local, which the
        // constant then replaces.
        let open = self.local(ty);
        self.fns.insert(shown.clone(), Sig { c: open, types });
        self.reading.push((open, shown.clone()));
        let read: Res<Vec<ExprId>> = (claims.iter())
            .map(|s| match s {
                Stmt::Return {
                    value: Some(claim), ..
                } => self.prop(claim, scope),
                _ => Err("a rule with no claim".into()),
            })
            .collect();
        self.fns.remove(&shown);
        self.reading.pop();
        let read = read?;
        for (other, name) in self.reading.clone() {
            let mut named = false;
            for &claim in &read {
                (self.env.store).replace(claim, &mut |_, y, _| {
                    named |= y == other;
                    None
                });
            }
            if named {
                return Err(format!(
                    "the rules of `{shown}` and of `{name}` name each other"
                ));
            }
        }
        let held = heads + self.held_by_rules(open, (&xs, heads), &f.params, &read)?;
        let st = &mut self.env.store;
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let c = st.cnst(n, &ls);
        let mut ctors = Vec::new();
        for (rule, claim) in rules.iter().zip(read) {
            let st = &mut self.env.store;
            let claim = st.replace(claim, &mut |_, y, _| (y == open).then_some(c));
            let claim = self.s().bind(true, &xs[..held], claim);
            ctors.push((self.env.store.name_str(n, &rule.name), claim));
        }
        if let Some(held) = self.env.get(n) {
            // The image declares it: the rules here must be its own.
            let held = match &held.kind {
                Kind::Inductive { ctors, .. } => ctors.to_vec(),
                _ => Vec::new(),
            };
            let mut same = held.len() == ctors.len();
            for (&k, &(own, claim)) in held.iter().zip(&ctors) {
                let known = self.env.get(k).expect("a constructor of the logic");
                let (params, ty) = (known.params.to_vec(), known.ty);
                let ty = self.env.store.inst_params(ty, &params, &ls);
                same &= k == own
                    && params.len() == ls.len()
                    && self.s().is_def_eq(ty, claim).unwrap_or(false);
            }
            if !same {
                return Err(format!("`{shown}` is not the logic's `{name}`"));
            }
        } else {
            let decl = Decl::Inductive(vyrn_logic::Inductive {
                params: levels,
                num_params: held as u32,
                types: vec![vyrn_logic::IndType { name: n, ty, ctors }],
            });
            (self.env.add(decl)).map_err(|e| match e {
                vyrn_logic::KernelError::NotPositive { ctor, .. } => format!(
                    "its rule `{}` has a premise that takes a proof of `{shown}`, \
                     and a rule may only be given one",
                    ctor.rsplit('.').next().unwrap_or_default()
                ),
                e => format!("the logic kernel refuses `{shown}`: {e:?}"),
            })?;
        }
        if !given.is_empty() {
            self.dicts.takes.insert(n, given);
        }
        let sig = Sig { c, types };
        self.fns.insert(shown, sig);
        Ok(sig)
    }

    /// `f`'s kernel name: a std/logic impl member's is its type's, then the
    /// member, and any other std/logic function's is its logic name; any
    /// other function's is its linked name.
    pub(super) fn linked_name(&self, f: &Function) -> String {
        let name = f.name.as_str();
        match (name.split_once('$'), name.rsplit_once('$')) {
            _ if !self.program.logic_only(&f.module) => {
                format!(
                    "{}.{}",
                    self.module_path(&f.module),
                    self.program.spellings.written(name)
                )
            }
            (Some((_, rest)), Some((_, member))) => {
                let ty = &rest[..rest.len() - member.len() - 1];
                format!("{}.{member}", self.logic_name(ty))
            }
            _ => self.logic_name(name),
        }
    }

    /// The value `e` of a statement or an arm of `f`, of type `ret`: a
    /// `match` splits on a local without recursing ([`Self::matched`]);
    /// anything else is an expression.
    fn body(&mut self, f: &Function, e: &Expr, ret: ExprId, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Match {
                scrutinee, arms, ..
            } => self.matched(f, scrutinee, arms, ret, scope, false, &Next::End),
            // A `Prop` function's value is a claim, a `Bool` one included.
            _ if self.is_prop(ret) => self.prop(e, scope),
            _ => self.expr(e, Some(ret), scope),
        }
    }

    /// `match x { arms }` of type `ret`, `x` a local: the recursor of its
    /// type. If `recursive`, the `match` is `f`'s whole body, `x` is one of
    /// its parameters, and the recursor is `f`'s structural recursion as
    /// Lean's equation compiler builds it: each parameter some recursive
    /// call changes is generalized in the motive, and a call on a field of
    /// `x` is that field's induction hypothesis applied to the changed
    /// arguments.
    fn matched(
        &mut self,
        f: &Function,
        scrutinee: &Expr,
        arms: &[ast::MatchArm],
        ret: ExprId,
        scope: &Scope,
        recursive: bool,
        next: &Next,
    ) -> Res<ExprId> {
        let Expr::Var { name: x, .. } = scrutinee else {
            return Err("a `match` in the logic is on a local".into());
        };
        let major = (scope.locals.iter().rev())
            .find(|(n, _)| n == x)
            .map(|p| p.1)
            .ok_or_else(|| format!("`{x}` is no local of `{}`", f.name.as_str()))?;
        let names: Vec<String> = (f.params.iter())
            .map(|p| p.name.as_str().to_string())
            .collect();
        let on = (names.iter().position(|p| p == x)).filter(|_| recursive);
        let mut changed = vec![false; names.len()];
        for e in arms.iter().filter_map(|a| a.body.as_expr()) {
            ast::each_expr_in(e, &mut |e| {
                match e {
                    Expr::Call {
                        name, args, form, ..
                    } if name == f.name.as_str()
                        || (*form == ast::CallForm::Method
                            && f.name.ends_with(&format!("${name}"))) =>
                    {
                        for (i, (a, p)) in args.iter().zip(&names).enumerate() {
                            changed[i] |= !matches!(a, Expr::Var { name, .. } if name == p);
                        }
                    }
                    // An operator is its member, whose operands it may swap.
                    Expr::Binary { op, .. }
                        if vyrn_frontend::prelude::operator(ast::Sign::Bin(*op))
                            .is_some_and(|o| f.name.ends_with(&format!("${}", o.member))) =>
                    {
                        changed.fill(true);
                    }
                    _ => {}
                }
                true
            });
        }
        let general: Vec<usize> = match on {
            Some(on) => (0..names.len())
                .filter(|&i| i != on && changed[i])
                .collect(),
            None => Vec::new(),
        };
        let gen: Vec<ExprId> = general.iter().map(|&i| scope.locals[i].1).collect();
        let ind_ty = self.s().local_type(major);
        let (head, params) = self.env.store.spine(ind_ty);
        let (ind, ils) =
            (self.env.store.head_const(head)).expect("a parameter's type is a constant");
        let Some(Kind::Inductive { .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Err(format!("`{x}`'s type is no inductive"));
        };
        let ctors = match self.types.contains_key(&ind) {
            true => self.variants(ind)?,
            false => self.own_ctors(ind),
        };
        // A `Bool`'s literals are its constructors; no other type's are.
        if let Some(l) = (arms.iter()).find_map(|a| match &a.pattern {
            ast::Pattern::Literals(ls, _) => {
                (ls.iter()).find(|l| l.ends().any(|l| !l.is_of(&Type::Bool)))
            }
            _ => None,
        }) {
            return Err(format!("the logic matches constructors, and `{l}` is none"));
        }
        let ils = self.env.store.levels(ils).to_vec();
        let target = self.s().bind(true, &gen, ret);
        let level = self.sort_level(target)?;
        let rec = self.env.store.name_str(ind, "rec");
        let rec = self.env.store.cnst(rec, &[&[level][..], &ils].concat());
        let motive = self.env.store.lam(ind_ty, target);
        let mut minors = Vec::new();
        let decl = self.types.get(&ind).and_then(|key| self.named(key));
        let record = decl.is_some_and(|d| matches!(d.base, Type::Record(_)));
        for (k, short) in ctors {
            // The arm of the constructor, else the arm of every other.
            let arm = (arms.iter())
                .find(|a| match &a.pattern {
                    // The one arm of a `match` on a record names the record.
                    ast::Pattern::Variant(v, ..) => record || *v == short,
                    ast::Pattern::Literals(ls, _) => ls.iter().any(|l| l.to_string() == short),
                    _ => false,
                })
                .or_else(|| {
                    (arms.iter())
                        .find(|a| matches!(a.pattern, ast::Pattern::Wild(_) | ast::Pattern::Other))
                })
                .ok_or_else(|| format!("no arm matches `{short}`"))?;
            let binders = match &arm.pattern {
                ast::Pattern::Variant(_, binders, _) => &binders[..],
                _ => &[],
            };
            // The constructor's fields after the type's parameters, then an
            // induction hypothesis for each field of the matched type.
            let ctor = self.env.store.cnst(k, &ils);
            let mut ctor_ty = self.s().infer(ctor).map_err(|e| format!("{e:?}"))?;
            for p in &params {
                let ctor_whnf = self.s().whnf(ctor_ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(_, body) = self.env.store.node(ctor_whnf) else {
                    return Err(format!("`{short}` takes fewer parameters than its type"));
                };
                ctor_ty = self.env.store.instantiate(body, &[*p]);
            }
            let r: Rec;
            let mut fields = Vec::new();
            let mut inner = scope.clone();
            // Each field of the constructor; the arm names those it binds.
            loop {
                let ctor_whnf = self.s().whnf(ctor_ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, body) = self.env.store.node(ctor_whnf) else {
                    break;
                };
                let x = self.local(d);
                ctor_ty = self.env.store.instantiate(body, &[x]);
                if let Some(b) = binders.get(fields.len()) {
                    inner.locals.push((b.name.clone(), x));
                }
                fields.push(x);
            }
            if record && fields.len() > binders.len() {
                return Err("the logic matches no record with a field of one value".into());
            }
            if fields.len() < binders.len() {
                return Err(format!("`{short}` has fewer fields than the arm binds"));
            }
            for (b, of) in &arm.alias {
                let of = (inner.locals.iter().rev()).find(|(n, _)| n == of);
                let x = of.expect("an alias names a payload").1;
                inner.locals.push((b.name.clone(), x));
            }
            // In the arm the matched local is its pattern, as Lean's match
            // generalizes its discriminant: a minor premise that read the
            // local itself would differ at each step of the recursion.
            let pattern = self.env.store.apps(ctor, &params);
            let pattern = self.env.store.apps(pattern, &fields);
            inner.locals.push((x.clone(), pattern));
            let mut ihs = Vec::new();
            for &x in &fields {
                let t = self.s().local_type(x);
                if self.env.store.head_const(t).map(|h| h.0) == Some(ind) {
                    let ih_ty = self.env.store.app(motive, x);
                    let ih_ty = self.s().whnf_core(ih_ty).map_err(|e| format!("{e:?}"))?;
                    let ih = self.local(ih_ty);
                    ihs.push((x, ih));
                }
            }
            let mut ys = Vec::new();
            for &i in &general {
                let t = self.s().local_type(scope.locals[i].1);
                let y = self.local(t);
                inner.locals.push((names[i].clone(), y));
                ys.push(y);
            }
            if let Some(on) = on {
                r = Rec {
                    name: f.name.as_str().to_string(),
                    params: names.clone(),
                    on,
                    general: general.clone(),
                    ihs: ihs.clone(),
                };
                inner.rec = Some(&r);
            }
            let v = match &arm.body {
                ast::ArmBody::Expr(e) if matches!(next, Next::End) => {
                    self.body(f, e, ret, &inner)?
                }
                ast::ArmBody::Expr(e) => {
                    let s = Stmt::Expr(e.clone(), Default::default());
                    self.block(f, &[s], next, ret, &inner)?
                }
                ast::ArmBody::Block(b) => self.block(f, &b.stmts, next, ret, &inner)?,
            };
            let bound: Vec<ExprId> = (fields.iter().copied())
                .chain(ihs.iter().map(|p| p.1))
                .chain(ys)
                .collect();
            minors.push(self.s().bind(false, &bound, v));
        }
        let mut args = params;
        args.push(motive);
        args.extend(minors);
        args.push(major);
        args.extend(gen);
        Ok(self.env.store.apps(rec, &args))
    }

    /// The value of `f`'s statements `stmts`, of type `ret`, where `next`
    /// runs after them: `return e` ends it, `let` puts its value in place of
    /// its name in the statements after it, a write of a `let mut` name puts
    /// its new value there, `if` is std/logic's `choose` with what follows in
    /// each branch, and `for` is [`Self::turns`].
    fn block(
        &mut self,
        f: &Function,
        stmts: &[Stmt],
        next: &Next,
        ret: ExprId,
        scope: &Scope,
    ) -> Res<ExprId> {
        let Some((s, rest)) = stmts.split_first() else {
            return self.after(f, next, ret, scope);
        };
        let then = Next::Then {
            stmts: rest,
            within: scope.locals.len(),
            next,
        };
        match s {
            Stmt::Return { value: Some(e), .. } => self.body(f, e, ret, scope),
            Stmt::Expr(
                Expr::Match {
                    scrutinee, arms, ..
                },
                _,
            ) => {
                let next = match (rest, next) {
                    ([], Next::End) => next,
                    _ => &then,
                };
                self.matched(f, scrutinee, arms, ret, scope, false, next)
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                let other = else_block.as_ref().map_or(&[][..], |b| &b.stmts);
                let x = self.block(f, &then_block.stmts, &then, ret, scope)?;
                let y = self.block(f, other, &then, ret, scope)?;
                self.ite(cond, x, y, ret, scope)
            }
            Stmt::Let {
                name, ty, value, ..
            } => {
                // An integer literal with no type written is the checker's
                // default.
                let ty = match (ty, value) {
                    (None, Expr::Int(..)) => Some(&Type::Int),
                    _ => ty.as_ref(),
                };
                let want = ty.map(|t| self.ty(t, scope)).transpose()?;
                let x = self.expr(value, want, scope)?;
                let mut inner = scope.clone();
                // A value whose own type is not the declared one, a literal
                // `Int` of a `let n: Int64`, is the argument of a function of
                // the declared type, so a member call names that type's impl.
                if let Some(w) = want.filter(|w| self.type_of(x).is_ok_and(|t| t != *w)) {
                    let y = self.local(w);
                    inner.locals.push((name.clone(), y));
                    let body = self.block(f, rest, next, ret, &inner)?;
                    let lam = self.s().bind(false, &[y], body);
                    return Ok(self.env.store.app(lam, x));
                }
                inner.locals.push((name.clone(), x));
                self.block(f, rest, next, ret, &inner)
            }
            Stmt::Assign { name, value, .. } => {
                let i = scope.place(name)?;
                let want = self.type_of(scope.locals[i].1)?;
                let x = self.expr(value, Some(want), scope)?;
                let mut inner = scope.clone();
                inner.locals[i].1 = x;
                self.block(f, rest, next, ret, &inner)
            }
            Stmt::ForIn {
                var,
                iter,
                body,
                turns: ast::Turns::Borrow | ast::Turns::Consume,
                ..
            } => self.turns(f, (var, iter, &body.stmts), &then, ret, scope),
            Stmt::Break { .. } | Stmt::Continue { .. } => {
                let mut up = next;
                let (turn, out) = loop {
                    match up {
                        Next::Then { next, .. } => up = next,
                        Next::Turn { out, .. } => break (up, *out),
                        Next::End => return Err("a `break` outside a loop".into()),
                    }
                };
                let to = if matches!(s, Stmt::Break { .. }) { out } else { turn };
                self.after(f, to, ret, scope)
            }
            s => Err(format!(
                "`{}`'s body holds a statement at line {} the logic has no meaning for: it reads `let`, `if`, `return`, `for` over an array and the write of a whole name",
                f.name.as_str(),
                s.line()
            )),
        }
    }

    /// What runs where a block of `f` ends with the names of `scope`: a name
    /// the block bound is gone, and one it wrote holds what it wrote.
    fn after(&mut self, f: &Function, next: &Next, ret: ExprId, scope: &Scope) -> Res<ExprId> {
        match *next {
            Next::End => Err(format!("`{}`'s body ends in no `return`", f.name.as_str())),
            Next::Then {
                stmts,
                within,
                next,
            } => {
                let mut outer = scope.clone();
                outer.locals.truncate(within);
                self.block(f, stmts, next, ret, &outer)
            }
            Next::Turn { ih, state, .. } => {
                let now: Vec<ExprId> = state.iter().map(|&i| scope.locals[i].1).collect();
                Ok(self.env.store.apps(ih, &now))
            }
        }
    }

    /// `for var in iter { body }` with `out` after it: `List`'s recursor over
    /// the elements, which answers for each value of the names the body
    /// writes. At no element it is `out`, and at each it is the body, whose
    /// end and `continue` are the elements after it and whose `break` is
    /// `out`.
    fn turns(
        &mut self,
        f: &Function,
        (var, iter, body): (&str, &Expr, &[Stmt]),
        out: &Next,
        ret: ExprId,
        scope: &Scope,
    ) -> Res<ExprId> {
        let xs = self.expr(iter, None, scope)?;
        let t = self.type_of(xs)?;
        let t = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
        let (head, args) = self.env.store.spine(t);
        let list = self.env.store.name(vyrn_logic::LIST);
        let ls = match self.env.store.head_const(head) {
            Some((n, ls)) if n == list => self.env.store.levels(ls).to_vec(),
            _ => return Err("the logic reads a `for` over an array".into()),
        };
        let mut state = Vec::new();
        written(body, &mut |name| {
            if let Ok(i) = scope.place(name) {
                if !state.contains(&i) {
                    state.push(i);
                }
            }
        });
        state.sort_unstable();
        let mut tys = Vec::new();
        for &i in &state {
            tys.push(self.type_of(scope.locals[i].1)?);
        }
        // Each state name's local in `scope`, and what binds them.
        let opened = |e: &mut Self| {
            let mut inner = scope.clone();
            let ys: Vec<ExprId> = tys.iter().map(|t| e.local(*t)).collect();
            state
                .iter()
                .zip(&ys)
                .for_each(|(&i, y)| inner.locals[i].1 = *y);
            (inner, ys)
        };
        let (inner, ys) = opened(self);
        let target = self.s().bind(true, &ys, ret);
        let done = self.after(f, out, ret, &inner)?;
        let nil = self.s().bind(false, &ys, done);
        let (mut inner, ys) = opened(self);
        let (h, rest, ih) = (self.local(args[0]), self.local(t), self.local(target));
        inner.locals.push((var.to_string(), h));
        let turn = Next::Turn {
            ih,
            state: &state,
            out,
        };
        let step = self.block(f, body, &turn, ret, &inner)?;
        let cons = self
            .s()
            .bind(false, &[&[h, rest, ih][..], &ys].concat(), step);
        let level = self.sort_level(target)?;
        let st = &mut self.env.store;
        let motive = st.lam(t, target);
        let rec = st.name_str(list, "rec");
        let rec = st.cnst(rec, &[&[level][..], &ls].concat());
        let now: Vec<ExprId> = state.iter().map(|&i| scope.locals[i].1).collect();
        let args = [&args[..], &[motive, nil, cons, xs], &now].concat();
        Ok(self.env.store.apps(rec, &args))
    }

    /// The array `xs` with `v` pushed: std/logic's `append` of the list of
    /// `v` alone.
    pub(super) fn push(&mut self, xs: ExprId, v: &Expr, scope: &Scope) -> Res<ExprId> {
        let t = self.type_of(xs)?;
        let (elem, u) = self.elem(t)?;
        let v = self.expr(v, Some(elem), scope)?;
        let one = self.listed(elem, u, &[v]);
        let f = self.logic_fn(vyrn_logic::APPEND)?;
        self.func(f)?;
        let st = &mut self.env.store;
        let append = st.name(vyrn_logic::APPEND);
        let append = st.cnst(append, &[u]);
        Ok(st.apps(append, &[elem, xs, one]))
    }

    /// The type of the elements of the array or list type `t`, and its
    /// universe.
    pub(super) fn elem(&mut self, t: ExprId) -> Res<(ExprId, LevelId)> {
        let t = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
        let (head, args) = self.env.store.spine(t);
        let list = self.env.store.name(vyrn_logic::LIST);
        match (self.env.store.head_const(head), &args[..]) {
            (Some((n, ls)), [a]) if n == list => Ok((*a, self.env.store.levels(ls)[0])),
            _ => Err("an array's member on a value that is none".into()),
        }
    }

    /// The list of `vs`, each of type `elem`.
    pub(super) fn listed(&mut self, elem: ExprId, u: LevelId, vs: &[ExprId]) -> ExprId {
        let st = &mut self.env.store;
        let [nil, cons] = [vyrn_logic::NIL, vyrn_logic::CONS].map(|c| st.name(c));
        let (nil, cons) = (st.cnst(nil, &[u]), st.cnst(cons, &[u]));
        let nil = st.app(nil, elem);
        (vs.iter().rev()).fold(nil, |t, v| st.apps(cons, &[elem, *v, t]))
    }

    /// `if cond { x } else { y }` of type `ty`: std/logic's `choose`, whose
    /// own `if` is `Bool`'s recursor.
    pub(super) fn ite(
        &mut self,
        cond: &Expr,
        x: ExprId,
        y: ExprId,
        ty: ExprId,
        scope: &Scope,
    ) -> Res<ExprId> {
        let c = self.truth(cond, scope)?;
        self.choose(c, x, y, ty)
    }

    fn choose(&mut self, c: ExprId, x: ExprId, y: ExprId, ty: ExprId) -> Res<ExprId> {
        // `==` compares two arrays as the lists they are, so an `if` between
        // two is one between lists.
        let ty = match self.elem(ty) {
            Ok(_) => self.s().whnf(ty).map_err(|e| format!("{e:?}"))?,
            Err(_) => ty,
        };
        let level = self.sort_level(ty)?;
        let choose = self.env.store.name(vyrn_prove::CHOOSE);
        if self.env.get(choose).is_none() {
            let f = self.logic_fn(vyrn_prove::CHOOSE)?;
            if self.open.last().is_some_and(|n| n == f.name.as_str()) {
                let st = &mut self.env.store;
                let (rec, boolean) = (st.name(vyrn_logic::BOOL_REC), st.name(vyrn_logic::BOOL));
                let (rec, boolean) = (st.cnst(rec, &[level]), st.cnst(boolean, &[]));
                let motive = st.lam(boolean, ty);
                return Ok(st.apps(rec, &[motive, y, x, c]));
            }
            self.func(f)?;
        }
        let u = self
            .env
            .store
            .level_below(level)
            .ok_or("an `if` between proofs")?;
        let choose = self.env.store.cnst(choose, &[u]);
        Ok(self.env.store.apps(choose, &[ty, c, x, y]))
    }
}
