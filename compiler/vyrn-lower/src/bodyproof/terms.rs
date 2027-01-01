//! Terms of the logic: names bound, numbers, atoms, and what a known order gives.

use super::*;

impl<'a> Walk<'a> {
    pub(super) fn local(&mut self, ty: ExprId) -> ExprId {
        self.locals.push(ty);
        let i = self.locals.len() as u32 - 1;
        self.lg.store().mk(Expr::FVar(i))
    }

    /// Notes that the atom `v` is a value of the local `x`, the first such
    /// local Vyrn has a name for.
    pub(super) fn names_word(&mut self, v: &Val, x: usize) {
        let Shape::Atom(i) = *v.shape else {
            return;
        };
        let named = |x: usize| (self.say)(Part::Word(x)).is_some();
        if matches!(self.atoms[i].1, What::Word)
            && !self.word_of.get(&i).is_some_and(|x| named(*x))
            && named(x)
        {
            self.word_of.insert(i, x);
        }
    }

    /// Whether nothing reads the proof: this round dropped a candidate.
    pub(super) fn unread(&self) -> bool {
        !self.lost.is_empty()
    }

    /// `body` as a function of `xs`, or where `pi` as a claim of each.
    pub(super) fn bind(&mut self, pi: bool, xs: &[ExprId], body: ExprId) -> ExprId {
        if !pi && self.unread() {
            return self.n.refl;
        }
        let st = self.lg.store();
        let ids: Vec<u32> = (xs.iter())
            .map(|x| match st.node(*x) {
                Expr::FVar(i) => i,
                _ => unreachable!("a local was expected"),
            })
            .collect();
        let mut out = st.abstract_fvars(body, &ids);
        for i in (0..ids.len()).rev() {
            let ty = st.abstract_fvars(self.locals[ids[i] as usize], &ids[..i]);
            out = match pi {
                true => st.pi(ty, out),
                false => st.lam(ty, out),
            };
        }
        out
    }

    pub(super) fn apps(&mut self, f: ExprId, args: &[ExprId]) -> ExprId {
        self.lg.store().apps(f, args)
    }

    /// std/logic/body-model's `name` applied to `args`.
    pub(super) fn model(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        self.lg.app(&format!("{MODEL}.{name}"), 0, args)
    }

    pub(super) fn num(&mut self, v: u128) -> Val {
        let n = self.lg.nat_wide(v);
        let e = self.lg.app(vyrn_logic::INT[1], 0, &[n]);
        Val {
            e,
            shape: Rc::new(Shape::Num(v)),
            poly: Poly::constant(v as i128).into(),
        }
    }

    /// The integer `v`: a number, or 0 less one.
    pub(super) fn int(&mut self, v: i128) -> Val {
        match u128::try_from(v) {
            Ok(v) => self.num(v),
            Err(_) => {
                let (zero, low) = (self.num(0), self.num(v.unsigned_abs()));
                self.minus(&zero, &low)
            }
        }
    }

    pub(super) fn plus(&mut self, a: &Val, b: &Val) -> Val {
        let e = self.lg.store().apps(self.n.add, &[a.e, b.e]);
        Val {
            e,
            shape: Rc::new(Shape::Plus(a.shape.clone(), b.shape.clone())),
            poly: a.poly.plus(&b.poly, 1).into(),
        }
    }

    pub(super) fn minus(&mut self, a: &Val, b: &Val) -> Val {
        let e = self.lg.store().apps(self.n.sub, &[a.e, b.e]);
        Val {
            e,
            shape: Rc::new(Shape::Minus(a.shape.clone(), b.shape.clone())),
            poly: a.poly.plus(&b.poly, -1).into(),
        }
    }

    pub(super) fn times(&mut self, a: &Val, b: &Val) -> Res<Val> {
        let e = self.lg.store().apps(self.n.mul, &[a.e, b.e]);
        Some(Val {
            e,
            shape: Rc::new(Shape::Times(a.shape.clone(), b.shape.clone())),
            poly: a.poly.mul(&b.poly)?.into(),
        })
    }

    pub(super) fn next(&mut self, a: &Val) -> Val {
        let one = self.num(1);
        self.plus(a, &one)
    }

    pub(super) fn atom(&mut self, e: ExprId, what: What) -> Val {
        let i = match self.atom_of.get(&e) {
            Some(i) => *i,
            None => {
                self.atoms.push((e, what));
                self.atom_of.insert(e, self.atoms.len() - 1);
                self.atoms.len() - 1
            }
        };
        Val {
            e,
            shape: Rc::new(Shape::Atom(i)),
            poly: Poly::var(i, 1).into(),
        }
    }

    pub(super) fn seq(&mut self, e: ExprId, write: Write) -> usize {
        if let Some(i) = self.seqs.iter().position(|s| s.0 == e) {
            return i;
        }
        self.seqs.push((e, write));
        self.seqs.len() - 1
    }

    pub(super) fn read(&mut self, a: usize, i: &Val) -> Val {
        let e = self.lg.store().apps(self.n.at, &[self.seqs[a].0, i.e]);
        self.atom(e, What::At(a, i.clone()))
    }

    pub(super) fn count(&mut self, a: usize) -> Val {
        let e = self.lg.store().apps(self.n.count, &[self.seqs[a].0]);
        self.atom(e, What::Count(a))
    }

    fn flag(&mut self, p: ExprId, c: Cond) -> Val {
        let e = self.lg.store().apps(self.n.flag, &[p]);
        self.atom(e, What::Flag(p, c))
    }

    pub(super) fn slot(&self, x: usize) -> Res<usize> {
        self.slots.binary_search(&x).ok()
    }

    pub(super) fn array(&self, a: usize) -> Res<usize> {
        self.arrays.binary_search(&a).ok()
    }

    // The propositions, each with the proofs that make and read it.

    /// `a <= b`: `less(b, a) == false`.
    pub(super) fn le(&mut self, a: ExprId, b: ExprId) -> ExprId {
        let less = self.apps(self.n.less, &[b, a]);
        self.apps(self.n.eq, &[self.n.bool_ty, less, self.n.no])
    }

    pub(super) fn both(&mut self, p: ExprId, q: ExprId) -> ExprId {
        self.apps(self.n.and, &[p, q])
    }

    pub(super) fn pair(&mut self, p: ExprId, q: ExprId, x: ExprId, y: ExprId) -> ExprId {
        self.apps(self.n.and_intro, &[p, q, x, y])
    }

    pub(super) fn side(&mut self, i: u32, h: ExprId) -> ExprId {
        let and = self.n.and_name;
        self.lg.store().mk(Expr::Proj(and, i, h))
    }

    pub(super) fn knows(&mut self, proof: ExprId, a: &Val, b: &Val) {
        // What a fact says already, and an order of two numbers that holds,
        // add only rows to each search.
        let says = b.poly.plus(&a.poly, -1);
        let old = |f: &(ExprId, Fact)| match &f.1 {
            Fact::Le(.., d) => **d == says,
            _ => false,
        };
        if says.ts.is_empty() && says.c >= 0 || self.facts.iter().any(old) {
            return;
        }
        self.facts
            .push((proof, Fact::Le(a.clone(), b.clone(), Rc::new(says))));
    }

    /// Both orders of a proof of `a <= b && b <= a`.
    pub(super) fn knows_same(&mut self, proof: ExprId, a: &Val, b: &Val) {
        let (l, r) = (self.side(0, proof), self.side(1, proof));
        self.knows(l, a, b);
        self.knows(r, b, a);
    }

    // The statements as the model's terms.

    pub(super) fn ex(&mut self, e: &Ex) -> Res<ExprId> {
        let within = |w: &mut Self, lo: i128, hi: i128, a: ExprId| {
            let (down, hi) = (w.int(-lo), w.int(hi));
            w.model("Ex.Fit", &[down.e, hi.e, a])
        };
        Some(match e {
            Ex::Var(x) => {
                let x = self.slot(*x)?;
                let x = self.path(x, self.slots.len());
                self.model("Ex.Var", &[x])
            }
            Ex::Lit(v) => self.lit(*v),
            Ex::Len(a) => {
                let a = self.array_path(*a)?;
                self.model("Ex.Len", &[a])
            }
            Ex::Get(a, i) => {
                let (a, i) = (self.array_path(*a)?, self.ex(i)?);
                self.model("Ex.Get", &[a, i])
            }
            Ex::Fit(lo, m, a) => {
                let a = self.ex(a)?;
                within(self, *lo, lo + *m as i128 - 1, a)
            }
            Ex::Rel(k, a, b) => {
                let (k, a, b) = (self.lg.nat(*k as u64), self.ex(a)?, self.ex(b)?);
                self.model("Ex.Rel", &[k, a, b])
            }
            Ex::Div(a, d) => {
                let (a, less) = (self.ex(a)?, self.lg.nat(d.checked_sub(1)?));
                self.model("Ex.Divided", &[a, less])
            }
            Ex::Call(..) => return None,
            Ex::Op(op, args) => {
                let args: Vec<ExprId> = args.iter().map(|a| self.ex(a)).collect::<Res<_>>()?;
                let not = |w: &mut Self, a: ExprId| w.model("Ex.Not", &[a]);
                let one = self.lit(1);
                let zero = self.lit(0);
                let word = (model::INT64.0, i64::MAX as i128);
                match (*op, &args[..]) {
                    (Calc::Add, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Sub, &[a, b]) => {
                        let e = self.model("Ex.Taken", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Neg, &[a]) => {
                        let e = self.model("Ex.Taken", &[zero, a]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Mul, &[a, b]) => {
                        let e = self.model("Ex.Scaled", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Lt, &[a, b]) => self.model("Ex.Less", &[a, b]),
                    (Calc::Le, &[a, b]) => {
                        let e = self.model("Ex.Less", &[b, a]);
                        not(self, e)
                    }
                    (Calc::Eq, &[a, b]) => self.model("Ex.Same", &[a, b]),
                    (Calc::Ne, &[a, b]) => {
                        let e = self.model("Ex.Same", &[a, b]);
                        not(self, e)
                    }
                    (Calc::Not, &[a]) => not(self, a),
                    (Calc::And, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        self.model("Ex.Less", &[one, e])
                    }
                    (Calc::Or, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        self.model("Ex.Less", &[zero, e])
                    }
                    _ => return None,
                }
            }
        })
    }

    fn lit(&mut self, v: i128) -> ExprId {
        let v = self.int(v);
        self.model("Ex.Lit", &[v.e])
    }

    /// `exact` of `e` at `s`.
    pub(super) fn value(&mut self, e: &Ex, s: &State) -> Res<Val> {
        Some(match e {
            Ex::Var(x) => s.words[self.slot(*x)?].clone(),
            Ex::Lit(v) => self.int(*v),
            Ex::Len(a) => self.count(s.arrays[self.array(*a)?]),
            Ex::Get(a, i) => {
                let i = self.value(i, s)?;
                self.read(s.arrays[self.array(*a)?], &i)
            }
            Ex::Fit(_, _, a) => self.value(a, s)?,
            Ex::Rel(k, a, b) => {
                let (a, b) = (self.value(a, s)?, self.value(b, s)?);
                self.related(*k, &a, &b)
            }
            Ex::Div(a, d) => {
                let v = self.value(a, s)?;
                let less = self.lg.nat(d.checked_sub(1)?);
                let e = self.model("quotient", &[v.e, less]);
                self.atom(e, What::Quotient(v, *d))
            }
            Ex::Call(..) => return None,
            Ex::Op(op, args) => {
                let args: Vec<Val> = args.iter().map(|a| self.value(a, s)).collect::<Res<_>>()?;
                match (*op, &args[..]) {
                    (Calc::Add, [a, b]) => self.plus(a, b),
                    (Calc::Sub, [a, b]) => self.minus(a, b),
                    (Calc::Neg, [a]) => {
                        let zero = self.num(0);
                        self.minus(&zero, a)
                    }
                    (Calc::Mul, [a, b]) => self.times(a, b)?,
                    (Calc::Lt, [a, b]) => self.before(a, b),
                    (Calc::Le, [a, b]) => {
                        let c = self.before(b, a);
                        self.not(&c)
                    }
                    (Calc::Eq, [a, b]) => self.same(a, b),
                    (Calc::Ne, [a, b]) => {
                        let c = self.same(a, b);
                        self.not(&c)
                    }
                    (Calc::Not, [a]) => self.not(a),
                    (Calc::And, [a, b]) => {
                        let (one, sum) = (self.num(1), self.plus(a, b));
                        self.before(&one, &sum)
                    }
                    (Calc::Or, [a, b]) => {
                        let (zero, sum) = (self.num(0), self.plus(a, b));
                        self.before(&zero, &sum)
                    }
                    _ => return None,
                }
            }
        })
    }

    fn before(&mut self, a: &Val, b: &Val) -> Val {
        let p = self.apps(self.n.less, &[a.e, b.e]);
        self.flag(p, Cond::Less(a.clone(), b.clone()))
    }

    fn same(&mut self, a: &Val, b: &Val) -> Val {
        let p = self.apps(self.n.same, &[a.e, b.e]);
        self.flag(p, Cond::Same(a.clone(), b.clone()))
    }

    fn not(&mut self, a: &Val) -> Val {
        let truth = self.model("truth", &[a.e]);
        let p = self.lg.app(vyrn_prove::FLIP, 0, &[truth]);
        self.flag(p, Cond::Not(a.clone()))
    }

    /// The world's relations.
    pub(super) fn relations(&mut self) -> ExprId {
        let world = self.lg.store().name(&format!("{MODEL}.World"));
        self.lg.store().mk(Expr::Proj(world, 0, self.w))
    }

    pub(super) fn related(&mut self, k: usize, a: &Val, b: &Val) -> Val {
        let (rel, r) = (self.relations(), self.lg.nat(k as u64));
        let p = self.model("related", &[rel, r, a.e, b.e]);
        self.flag(p, Cond::Rel(k, a.clone(), b.clone()))
    }
}
