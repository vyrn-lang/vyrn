//! A goal as the source would write it.

use super::*;

/// What a term's locals are called where it is shown.
#[derive(Clone)]
struct Shown {
    locals: Vec<(ExprId, String)>,
    /// The locals that are types.
    types: Vec<ExprId>,
    /// The names of the binders around the term, the innermost last.
    bound: Vec<String>,
}

impl Shown {
    /// A name nothing here has, and these names under a binder of it.
    fn under(&self) -> (String, Shown) {
        let taken = |n: &String| self.bound.contains(n) || self.locals.iter().any(|(_, m)| m == n);
        let letters = || "xyzuvw".chars();
        let mut names = letters()
            .map(String::from)
            .chain((1..).flat_map(|i| letters().map(move |c| format!("{c}{i}"))));
        let var = names.find(|n| !taken(n)).expect("the names have no end");
        let mut inner = self.clone();
        inner.bound.push(var.clone());
        (var, inner)
    }
}

/// Calls `f` with each name `steps` bind: an `intro`'s and an arm's.
pub(super) fn binds(steps: &[ast::TacticAt], f: &mut dyn FnMut(&str)) {
    for s in steps {
        match &s.tactic {
            ast::Tactic::Intro(names) => names.iter().for_each(|n| f(n)),
            ast::Tactic::Induction(_, arms) | ast::Tactic::Cases(_, arms) => {
                for a in arms {
                    a.names.iter().for_each(|n| f(n));
                    binds(&a.tactics, f);
                }
            }
            _ => {}
        }
    }
}

impl<'a> Elab<'a> {
    /// A built-in type that holds only some of its model's values and that
    /// `e` names, itself or within a type it names or a local's type.
    pub(super) fn held_part(&mut self, e: ExprId) -> Option<String> {
        let (mut todo, mut seen) = (vec![e], Vec::new());
        while let Some(e) = todo.pop() {
            let mut names = Vec::new();
            let mut locals = Vec::new();
            (self.env.store).replace(e, &mut |st, y, _| {
                match st.node(y) {
                    vyrn_logic::Expr::Const(n, _) => names.push(n),
                    vyrn_logic::Expr::FVar(_) => locals.push(y),
                    _ => {}
                }
                None
            });
            for x in locals {
                let t = self.s().local_type(x);
                if !seen.contains(&t) {
                    seen.push(t);
                    todo.push(t);
                }
            }
            for n in names {
                let c = self.env.store.cnst(n, &[]);
                if seen.contains(&c) {
                    continue;
                }
                seen.push(c);
                if let Some(key) = self.narrowed(c) {
                    return Some(key);
                }
                match self.env.get(n).map(|c| &c.kind) {
                    Some(Kind::Def { value, .. }) => todo.push(*value),
                    Some(Kind::Inductive { ctors, .. }) => {
                        let ctors = ctors.to_vec();
                        let tys = ctors.iter().filter_map(|&k| self.env.get(k));
                        todo.extend(tys.map(|c| c.ty));
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// `u` in Vyrn: the reason, then its goal.
    pub(super) fn unsolved(&self, mut u: vyrn_prove::Unsolved) -> String {
        if let (Some(g), Some((n, at, got))) = (&u.goal, u.unfit) {
            let names = self.names(g);
            let [at, got] = [at, got].map(|t| self.spelled(t, &names));
            u.reason = format!("argument {n} is `{got}`, and the term takes `{at}`");
        }
        match u.goal {
            Some(g) => format!("{}, at the goal `{}`", u.reason, self.shown(&g)),
            None => u.reason,
        }
    }

    /// `g` in Vyrn: each hypothesis and the target, each local by its name. A
    /// type parameter shows its bounds in place of what they give, which are
    /// the hypotheses with a `.` in their names.
    pub(super) fn shown(&self, g: &Open) -> ShownGoal {
        let names = self.names(g);
        ShownGoal {
            hyps: (g.hyps.iter())
                .filter(|(n, ..)| !n.contains('.'))
                .map(|(n, _, ty)| match self.stated.get(n).map(|bs| &bs[..]) {
                    None | Some([]) => format!("{n}: {}", self.spelled(*ty, &names)),
                    Some(bs) => {
                        let written = |b: &ast::Bounded| {
                            let protocol = self.program.spellings.written(&b.protocol);
                            let fixes = b.fixes.clone();
                            let protocol = protocol.to_string();
                            ast::Bounded { protocol, fixes }.to_string()
                        };
                        let bs: Vec<String> = bs.iter().map(written).collect();
                        format!("{n}: {}", bs.join(" + "))
                    }
                })
                .collect(),
            target: self.spelled(g.target, &names),
        }
    }

    fn spelled(&self, e: ExprId, names: &Shown) -> String {
        vyrn_frontend::core::check::spelled(&self.unelab(e, names))
    }

    /// What a goal's hypotheses name.
    fn names(&self, g: &Open) -> Shown {
        let st = &self.env.store;
        let sort =
            |ty: ExprId| matches!(st.node(ty), vyrn_logic::Expr::Sort(l) if !st.level_is_zero(l));
        let types = g.hyps.iter().filter(|(.., ty)| sort(*ty));
        Shown {
            locals: g.hyps.iter().map(|(n, x, _)| (*x, n.clone())).collect(),
            types: types.map(|(_, x, _)| *x).collect(),
            bound: Vec::new(),
        }
    }

    /// Whether `e` is a type of values, and no claim.
    fn is_type(&self, e: ExprId, names: &Shown) -> bool {
        let st = &self.env.store;
        let answer = |mut e: ExprId| {
            while let vyrn_logic::Expr::Pi(_, b) = st.node(e) {
                e = b;
            }
            e
        };
        let e = answer(e);
        if let vyrn_logic::Expr::Sort(_) = st.node(e) {
            return true;
        }
        let (head, _) = st.spine(e);
        let of = st.head_const(head).and_then(|(n, _)| self.env.get(n));
        match of.map(|c| st.node(answer(c.ty))) {
            Some(vyrn_logic::Expr::Sort(l)) => !st.level_is_zero(l),
            _ => names.types.contains(&head),
        }
    }

    /// `x.member(xs)` in Vyrn.
    fn member_call(&self, x: ExprId, member: &str, xs: &[ExprId], names: &Shown) -> Expr {
        let mut on = self.spelled(x, names);
        if on.contains(' ') {
            on = format!("({on})");
        }
        let rest: Vec<String> = xs.iter().map(|x| self.spelled(*x, names)).collect();
        Expr::var(format!("{on}.{member}({})", rest.join(", ")), 0)
    }

    /// The Vyrn expression the elaborator maps to `e`, where `names` names
    /// each local: the inverse of [`Elab::expr`]. A term no Vyrn expression
    /// maps to is spelled as the kernel prints it.
    fn unelab(&self, e: ExprId, names: &Shown) -> Expr {
        let st = &self.env.store;
        let local = |x: ExprId| {
            names
                .locals
                .iter()
                .find(|(l, _)| *l == x)
                .map(|(_, n)| n.clone())
        };
        let named = |x: ExprId| match st.node(x) {
            vyrn_logic::Expr::BVar(i) => names.bound.iter().rev().nth(i as usize).cloned(),
            _ => local(x),
        };
        if let Some(n) = named(e) {
            return Expr::var(n, 0);
        }
        // The kernel's print, each local by its name.
        let kernel = |x: ExprId| st.show_named(x, &local);
        match st.node(e) {
            vyrn_logic::Expr::Nat(i) => return Expr::var(st.nat_value(i).to_string(), 0),
            vyrn_logic::Expr::Sort(_) => return Expr::var("Type", 0),
            vyrn_logic::Expr::Const(n, _) => match st.show_name(n).as_str() {
                vyrn_logic::BOOL => return Expr::var("Bool", 0),
                vyrn_logic::ON => return Expr::var("true", 0),
                vyrn_logic::OFF => return Expr::var("false", 0),
                _ => {}
            },
            vyrn_logic::Expr::Proj(ind, i, x) => {
                if let Some(Type::Record(fs)) = self.declared_of(ind).map(|d| &d.base) {
                    return Expr::Field {
                        expr: Box::new(self.unelab(x, names)),
                        field: fs[i as usize].name.clone(),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
            }
            _ => {}
        }
        let binary = |op, l, r| Expr::Binary {
            op,
            lhs: Box::new(l),
            rhs: Box::new(r),
            line: 0,
            id: ast::Id::NEW,
        };
        match st.node(e) {
            vyrn_logic::Expr::Pi(d, b) => {
                let (var, inner) = names.under();
                let (of, body) = (self.unelab(d, names), self.unelab(b, &inner));
                if st.mentions_bvar(b, 0) {
                    return Expr::Forall {
                        var,
                        ty: Type::Named(vyrn_frontend::core::check::spelled(&of).into()),
                        body: Box::new(body),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
                if !self.is_type(b, names) {
                    return binary(BinOp::Implies, of, body);
                }
                let [of, to] = [of, body].map(|e| vyrn_frontend::core::check::spelled(&e));
                return Expr::var(format!("fn({of}) -> {to}"), 0);
            }
            vyrn_logic::Expr::Lam(_, b) => {
                let (var, inner) = names.under();
                return Expr::var(format!("{var} -> {}", self.spelled(b, &inner)), 0);
            }
            _ => {}
        }
        let (head, args) = st.spine(e);
        // A member of a type parameter: its operator, or a method of its
        // first argument.
        let member = named(head);
        if let (Some((tp, m)), [x, xs @ ..]) = (
            member.as_deref().and_then(|n| n.rsplit_once('.')),
            &args[..],
        ) {
            let unbound = |p: &&ast::ProtocolDecl| {
                (p.methods.iter()).any(|s| s.name == m && s.recv.is_none())
            };
            if self.granting(&self.stated, tp).iter().any(unbound) {
                let of = ast::CallForm::Static(tp.to_string());
                let args = args.iter().map(|a| self.unelab(*a, names)).collect();
                return match (st.node(*x), m == Role::FromNat.member(0)) {
                    (vyrn_logic::Expr::Nat(_), true) => self.unelab(*x, names),
                    _ => Expr::Call {
                        name: m.to_string(),
                        args,
                        form: of,
                        given: ast::Given::InOrder,
                        mark: ast::Mark::Plain,
                        type_args: Vec::new(),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                };
            }
            let op = OPS
                .into_iter()
                .find(|op| op_member(*op).is_some_and(|(_, o)| o == m));
            return match (op, xs) {
                (Some(op), [y]) => binary(op, self.unelab(*x, names), self.unelab(*y, names)),
                _ => self.member_call(*x, m, xs, names),
            };
        }
        let Some((n, _)) = st.head_const(head) else {
            return match named(head) {
                Some(f) => {
                    let args = args.iter().map(|a| self.unelab(*a, names)).collect();
                    Expr::call(f, args, 0)
                }
                None => Expr::var(format!("({})", kernel(e)), 0),
            };
        };
        let shown_name = st.show_name(n);
        if let [p] = &args[..] {
            if shown_name == vyrn_logic::NOT {
                return match self.unelab(*p, names) {
                    Expr::Binary {
                        op: BinOp::Eq,
                        lhs,
                        rhs,
                        ..
                    } => binary(BinOp::NotEq, *lhs, *rhs),
                    p => Expr::Unary {
                        op: ast::UnOp::Not,
                        expr: Box::new(p),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                };
            }
        }
        if let Some(e) = self.boolean_shown(&shown_name, &args, names) {
            return e;
        }
        if let [a, b] = &args[..] {
            if let Some(op) = CONNECTIVES
                .into_iter()
                .find(|op| connective(*op) == Some(&shown_name))
            {
                let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
                return binary(op, a, b);
            }
        }
        if let (true, [_, a, b]) = (n == self.env.eq(), &args[..]) {
            let l = self.unelab(*a, names);
            // An equation of `less` is the order operator it elaborates.
            let truth = st.head_const(*b).map(|h| st.show_name(h.0));
            return match (l, truth.as_deref()) {
                (
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    },
                    Some(vyrn_logic::ON),
                ) => binary(BinOp::Lt, *lhs, *rhs),
                (
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    },
                    Some(vyrn_logic::OFF),
                ) => binary(BinOp::LtEq, *rhs, *lhs),
                (l, _) => binary(BinOp::Eq, l, self.unelab(*b, names)),
            };
        }
        let written = |linked: &str| self.program.spellings.written(linked).to_string();
        let (prefix, last) = match st.name_part(n) {
            vyrn_logic::NamePart::Str(p, s) => (*p, s.to_string()),
            _ => return Expr::var(format!("({})", kernel(e)), 0),
        };
        let shown = |args: &[ExprId]| -> Vec<Expr> {
            args.iter().map(|a| self.unelab(*a, names)).collect()
        };
        if let Some(ty) = self.types.get(&n) {
            let args: Vec<String> = shown(&args)
                .iter()
                .map(vyrn_frontend::core::check::spelled)
                .collect();
            return match args.is_empty() {
                true => Expr::var(written(ty), 0),
                false => Expr::var(format!("{}<{}>", written(ty), args.join(", ")), 0),
            };
        }
        let spelled = if let (Some(_), true, [x]) = (
            self.types.get(&prefix),
            last == Role::FromNat.member(0),
            &args[..],
        ) {
            if let vyrn_logic::Expr::Nat(i) = st.node(*x) {
                return Expr::var(st.nat_value(i).to_string(), 0);
            }
            None
        } else if let (true, Some(&Kind::Ctor { num_params, .. })) = (
            self.types.contains_key(&prefix),
            self.env.get(n).map(|c| &c.kind),
        ) {
            let variant = (self.variants(prefix).ok())
                .and_then(|vs| vs.into_iter().find(|v| v.0 == n))
                .map_or(last, |v| v.1);
            let d = self.declared_of(prefix);
            if let (Some(d), Type::Record(fs)) = (d, d.map(|d| &d.base).unwrap_or(&Type::Unit)) {
                let vals = shown(&args[(num_params as usize).min(args.len())..]);
                if vals.len() == fs.len() {
                    return Expr::StructLit {
                        alias: None,
                        name: written(&d.name),
                        fields: fs.iter().map(|f| f.name.clone()).zip(vals).collect(),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
            }
            Some((variant, num_params as usize))
        } else {
            let linked = (self.fns.iter())
                .find(|(_, sig)| st.head_const(sig.c).map(|h| h.0) == Some(n))
                .map(|(l, sig)| (l.clone(), sig.types));
            match linked {
                Some((l, types)) => {
                    let op = OPS.into_iter().find(|op| {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        (self.types.values()).any(|key| {
                            l == vyrn_frontend::types::impl_method_name(role, key, member)
                        })
                    });
                    if let (Some(op), [a, b]) = (op, &args[..]) {
                        let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
                        return binary(op, a, b);
                    }
                    // An impl's member is a method of its first argument.
                    if let (Some((_, rest)), [x, xs @ ..]) = (l.split_once('$'), &args[types..]) {
                        if let Some((_, member)) = rest.rsplit_once('$') {
                            let literal = member == Role::FromNat.member(0);
                            if let (true, vyrn_logic::Expr::Nat(i)) = (literal, st.node(*x)) {
                                return Expr::var(st.nat_value(i).to_string(), 0);
                            }
                            return self.member_call(*x, member, xs, names);
                        }
                    }
                    // What its bounds take comes after its types.
                    let given = self.dicts.takes.get(&n).map_or(0, Vec::len);
                    Some((written(&l), types + given))
                }
                None => None,
            }
        };
        let Some((name, types)) = spelled.filter(|(_, types)| *types <= args.len()) else {
            return Expr::var(format!("({})", kernel(e)), 0);
        };
        match args.len() == types {
            true => Expr::var(name, 0),
            false => Expr::call(name, shown(&args[types..]), 0),
        }
    }

    /// A call of one of std/logic's functions of a `Bool` in Vyrn: an `if`,
    /// or the connective it is.
    fn boolean_shown(&self, f: &str, args: &[ExprId], names: &Shown) -> Option<Expr> {
        let st = &self.env.store;
        let binary = |op, lhs, rhs| Expr::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            line: 0,
            id: ast::Id::NEW,
        };
        let shown = |x: ExprId| self.unelab(x, names);
        // A `Bool` that a type's `==` answers is written with it.
        let cond = |x: ExprId| {
            let (h, args) = st.spine(x);
            let member = format!(".{}", Role::Eq.member(0));
            let own = match st.head_const(h) {
                Some((n, _)) => st.show_name(n).ends_with(&member),
                None => (names.locals.iter()).any(|(y, n)| *y == h && n.ends_with(&member)),
            };
            match (own, &args[..]) {
                (true, [a, b]) => binary(BinOp::Eq, shown(*a), shown(*b)),
                _ => shown(x),
            }
        };
        let op = match (f, args) {
            (vyrn_prove::CHOOSE, [_, c, a, b]) => {
                let [c, a, b] = [cond(*c), shown(*a), shown(*b)]
                    .map(|e| vyrn_frontend::core::check::spelled(&e));
                return Some(Expr::var(format!("(if {c} {{ {a} }} else {{ {b} }})"), 0));
            }
            (vyrn_prove::FLIP, [c]) => {
                return Some(match cond(*c) {
                    // `a <= b` is no `b < a`.
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    } => binary(BinOp::LtEq, *rhs, *lhs),
                    c => Expr::Unary {
                        op: ast::UnOp::Not,
                        expr: Box::new(c),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                });
            }
            (vyrn_prove::BOTH, _) => BinOp::And,
            (vyrn_prove::ANY, _) => BinOp::Or,
            (vyrn_prove::IMPLIES, _) => BinOp::Implies,
            _ => return None,
        };
        match args {
            [a, b] => Some(binary(op, cond(*a), cond(*b))),
            _ => None,
        }
    }
}
