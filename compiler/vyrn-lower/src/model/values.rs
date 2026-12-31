//! Integers by their windows: wrapping, conversions, comparisons and lengths a read gives.

use super::*;

impl Arrays<'_> {
    /// The rule of the validated integer type `t` over name `n`, where its
    /// comparisons are the whole of it.
    pub(super) fn scalar(&self, n: Name, t: &str) -> Option<Vec<Poly>> {
        let decl = self.contract?.types.get(t)?;
        let (atoms, true) = vyrn_frontend::core::check::scalar_rule(decl)? else {
            return None;
        };
        let polys = atoms.iter().map(|a| {
            let a = a.with(&|_| Some(Val::Name(n)))?;
            atom_polys(&a, self.slots)
        });
        Some(polys.collect::<Option<Vec<_>>>()?.concat())
    }

    /// What the validated integer type of the name `s` binds states of it,
    /// where `s` receives the value from a call or a place. A value the body
    /// computes has a check of its own, which the model reads as one.
    pub(super) fn ruled(&self, s: &St) -> Option<Stmt> {
        let St::Let(n, Rhs::Call { .. } | Rhs::Read(_)) = s else {
            return None;
        };
        let ps = self.slots.rule(n.index());
        (self.mode != Mode::Shows && !ps.is_empty()).then(|| Stmt::Assume(ps.to_vec(), Vec::new()))
    }

    /// The set of integer `n` to a remainder by a positive literal, what a
    /// whole number of them leaves of the dividend, to a mask by a literal
    /// at least zero, a value from zero to the mask, or to a shift right by a
    /// literal, the whole number of its powers of two in a value at least
    /// zero. A mask one below a power of two leaves such a value's remainder.
    /// `None` for any other `rhs`.
    pub(super) fn masked(&self, n: Name, rhs: &Rhs) -> Option<Stmt> {
        let Rhs::Prim(Op::Bin(op), args, _) = rhs else {
            return None;
        };
        let ty = &self.body.names[n.index()].ty;
        let (lo, hi) = bounds(ty).filter(|_| *ty != Type::Bool)?;
        // A literal is read at the operation's width.
        let inside = |c: i64| i128::from(c) < hi;
        match (op, &args[..]) {
            (BinOp::Rem, [Val::Name(a), Val::Lit(Lit::Int(d))])
                if self.mode == Mode::WrapsAll && *d >= 1 && inside(*d) =>
            {
                let (a, d) = (Ex::Var(a.index()), *d as i128);
                let whole = Ex::Op(
                    Calc::Mul,
                    vec![Ex::Lit(d), Ex::Div(Box::new(a.clone()), d as u64)],
                );
                let left = Ex::Op(Calc::Sub, vec![a.clone(), whole]);
                // The model computes in `Int64`.
                let within = [(a, Ex::Lit(MAX))];
                let within = &within[..usize::from(hi - 1 > MAX)];
                let every = (if lo < 0 { 1 - d } else { 0 }, d - 1);
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &left,
                    within,
                    every,
                )))
            }
            (BinOp::Shr, [Val::Name(a), Val::Lit(Lit::Int(k))])
                if self.mode == Mode::WrapsAll && (0..63).contains(k) && inside(1 << k) =>
            {
                let a = Ex::Var(a.index());
                let whole = Ex::Div(Box::new(a.clone()), 1 << k);
                let within = [(Ex::Lit(0), a.clone()), (a, Ex::Lit(MAX))];
                let within = &within[..1 + usize::from(hi - 1 > MAX)];
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &whole,
                    within,
                    (lo, hi - 1),
                )))
            }
            (
                BinOp::BitAnd,
                [Val::Name(a), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(a)],
            ) if self.mode == Mode::WrapsAll
                && *c >= 1
                && inside(*c)
                && (*c as u64 + 1).is_power_of_two()
                && *c < i64::MAX =>
            {
                let (a, d) = (Ex::Var(a.index()), *c as i128 + 1);
                let whole = Ex::Op(
                    Calc::Mul,
                    vec![Ex::Lit(d), Ex::Div(Box::new(a.clone()), d as u64)],
                );
                let left = Ex::Op(Calc::Sub, vec![a.clone(), whole]);
                let within = [(Ex::Lit(0), a.clone()), (a, Ex::Lit(MAX))];
                let within = &within[..1 + usize::from(hi - 1 > MAX)];
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &left,
                    within,
                    (0, d - 1),
                )))
            }
            (
                BinOp::BitAnd,
                [Val::Name(_), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(_)],
            ) if self.mode != Mode::Shows && *c >= 0 && inside(*c) => {
                Some(Stmt::Set(n.index(), any(Some((0, *c as i128 + 1)))))
            }
            (BinOp::Rem | BinOp::Shr | BinOp::BitAnd, [Val::Name(a), Val::Name(b)])
                if self.mode == Mode::WrapsAll =>
            {
                Some(self.by_signs(*op, n.index(), a.index(), b.index(), (lo, hi)))
            }
            _ => None,
        }
    }

    /// The set of local `x` to the remainder, the shift right or the mask of
    /// local `a` by local `b`: any value, and what the signs of the two bound
    /// it by. A value at least zero bounds each from above, and leaves none
    /// below zero; so does a mask at least zero. A divisor above zero bounds a
    /// remainder. A shift by at least a literal `c` the body compares its count
    /// with is at most a `2^c`th.
    fn by_signs(&self, op: BinOp, x: usize, a: usize, b: usize, every: (i128, i128)) -> Stmt {
        let var = |y| Poly::var(y, 1);
        let over = |hi: Poly| hi.plus(&var(x), -1);
        let assume = |ps: Vec<Poly>| vec![Stmt::Assume(ps, Vec::new())];
        // `then` where local `y` is at least `c`.
        let from = |y: usize, c: i128, then: Vec<Stmt>| match c == 0 && self.natural[y] {
            true => Stmt::Block(then),
            false => self.by_test(
                Ex::Op(Calc::Le, vec![Ex::Lit(c), Ex::Var(y)]),
                then,
                Vec::new(),
            ),
        };
        let mut out = vec![Stmt::Set(x, any(Some(every)))];
        let low = vec![var(x), over(var(a))];
        match op {
            BinOp::Rem => {
                let below = over(var(b)).shift(-1);
                let above = var(x).plus(&var(b), 1).shift(-1);
                out.push(from(b, 1, assume(vec![below, above])));
            }
            BinOp::BitAnd => {
                out.push(from(b, 0, assume(vec![var(x), over(var(b))])));
            }
            _ => {}
        }
        if op == BinOp::Shr {
            for c in self.compared(b) {
                let part = over(var(a)).plus(&var(x), 1 - (1 << c));
                let part = from(b, c, assume(vec![part]));
                out.push(from(a, 0, vec![part]));
            }
        }
        out.push(from(a, 0, assume(low)));
        Stmt::Block(out)
    }

    /// The literals of `1..=62` the body compares local `y` with, at most two.
    fn compared(&self, y: usize) -> Vec<i128> {
        let mut out = Vec::new();
        crate::elide::each_row(&self.body.stmts, &mut |s| {
            let St::Let(_, Rhs::Prim(Op::Bin(op), args, _)) = s else {
                return;
            };
            let ([Val::Name(n), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(n)]) =
                &args[..]
            else {
                return;
            };
            let orders = matches!(op, BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq);
            let c = i128::from(*c);
            if orders && n.index() == y && (1..=62).contains(&c) && !out.contains(&c) {
                out.push(c);
            }
        });
        out.truncate(2);
        out
    }

    /// The set of local `x` to `e` where each `a <= b` of `within` holds, and
    /// to any value of `lo..=hi` elsewhere.
    pub(super) fn exact_where(
        &self,
        x: usize,
        e: &Ex,
        within: &[(Ex, Ex)],
        (lo, hi): (i128, i128),
    ) -> Vec<Stmt> {
        let Some(((a, b), rest)) = within.split_first() else {
            return vec![Stmt::Set(x, e.clone())];
        };
        let test = self.spare();
        vec![
            Stmt::Set(test, Ex::Op(Calc::Le, vec![a.clone(), b.clone()])),
            Stmt::Ite(
                Ex::Var(test),
                self.exact_where(x, e, rest, (lo, hi)),
                vec![Stmt::Set(x, any(Some((lo, hi + 1))))],
            ),
        ]
    }

    /// The set of local `x` to `e`, the sum of `a` and `b` where `add` and
    /// their difference elsewhere, by the sign of `b`: each room it is tested
    /// against lies in `Int64` itself.
    pub(super) fn summed(
        &self,
        x: usize,
        e: &Ex,
        add: bool,
        a: &Ex,
        b: &Ex,
        every: (i128, i128),
    ) -> Stmt {
        let (lo, hi) = (every.0, every.1.min(MAX));
        let room = |op, end| match end {
            0 if op == Calc::Add => b.clone(),
            _ => Ex::Op(op, vec![Ex::Lit(end), b.clone()]),
        };
        // For `b >= 0` a sum may pass `hi` and a difference `lo`.
        let most = |room| (a.clone(), room);
        let least = |room| (room, a.clone());
        let (up, down) = match add {
            true => (vec![most(room(Calc::Sub, hi))], least(room(Calc::Sub, lo))),
            false => {
                let mut up = vec![least(room(Calc::Add, lo))];
                up.extend((hi < every.1).then(|| most(Ex::Lit(hi))));
                (up, most(room(Calc::Add, hi)))
            }
        };
        let test = self.spare();
        Stmt::Block(vec![
            Stmt::Set(test, Ex::Op(Calc::Le, vec![Ex::Lit(0), b.clone()])),
            Stmt::Ite(
                Ex::Var(test),
                self.exact_where(x, e, &up, every),
                self.exact_where(x, e, &[down], every),
            ),
        ])
    }

    /// The slot of the array `p` names.
    pub(super) fn of(&self, p: &Place) -> Result<usize, Unfit> {
        match p {
            Place::Name(n) if self.view(*n).is_some() => {
                Err("an element of an array of arrays read whole")
            }
            Place::Name(n) if self.slots.list(n.index()) => Ok(self.root[n.index()]),
            _ => Err("a read of a place other than an array name"),
        }
    }

    /// A clause's `polys` with the length of each name that holds one in its
    /// slot ([`Arrays::views`]) read there. An error where the clause reads
    /// such a name otherwise: no slot holds its elements, and its own slot
    /// is no value of it.
    pub(super) fn view_lengths(&self, polys: Vec<Poly>) -> Result<Vec<Poly>, Unfit> {
        const PAST: Unfit = "a clause of an element of an array of arrays";
        let view = |a: usize| self.views.get(a).is_some_and(Option::is_some);
        let slot = |c: usize| match atomic(c) {
            Atomic::Read { a, .. } if view(a) && len_at(a) == Some(c) => a,
            _ => c,
        };
        let past = |c: usize| match atomic(c) {
            Atomic::Local(x) => view(x),
            Atomic::Read { a, .. } => view(a) && len_at(a) != Some(c),
        };
        let read = |p: Poly| {
            let whole = p.ts.keys().flatten().any(|c| match rel_parts(*c) {
                Some((_, x, y)) => past(x) || past(y),
                None => past(*c),
            });
            match whole {
                true => Err(PAST),
                false => p.rename(slot).ok_or(PAST),
            }
        };
        polys.into_iter().map(read).collect()
    }

    /// The type of the elements of the inner array name `n` holds, if it
    /// holds one.
    pub(super) fn view(&self, n: Name) -> Option<&Type> {
        self.views.get(n.index())?.as_ref()
    }

    /// The array of lengths of the array of arrays `p` names.
    pub(super) fn nested_of(&self, p: &Place) -> Option<usize> {
        let a = self.of(p).ok()?;
        self.slots.nested(a).is_some().then_some(a)
    }

    /// The length of inner array `p`, an element of an array of arrays: one
    /// a name holds, or one at an index.
    pub(super) fn inner_len(&self, p: &Place) -> Option<Ex> {
        match p {
            Place::Name(n) => self.view(*n).map(|_| Ex::Var(n.index())),
            Place::Elem(q, i) => {
                let a = self.nested_of(q)?;
                Some(Ex::Get(a, Box::new(self.index(self.val(i).ok()?))))
            }
            Place::Field(q, f) => self.field_list(q, f).map(|(x, _)| Ex::Var(x)),
            _ => None,
        }
    }

    /// The slot of field `f` of the record `p` names, a string or an array,
    /// which holds its length, and the type of its elements.
    pub(super) fn field_list(&self, p: &Place, f: &str) -> Option<(usize, &Type)> {
        let (r, prefix) = path(p)?;
        let name = format!("{prefix}{f}");
        let (x, g) = self.slots.fields(r.index()).find(|(_, g)| g.name == name)?;
        (bounds(&g.ty).is_none()).then_some(())?;
        Some((x, self.slots.list_elem(&g.ty)?))
    }

    /// The type of the elements of inner array `p`.
    pub(super) fn inner_elem(&self, p: &Place) -> Option<&Type> {
        match p {
            Place::Name(n) => self.view(*n),
            Place::Elem(q, _) => self.slots.nested(self.nested_of(q)?),
            Place::Field(q, f) => self.field_list(q, f).map(|(_, t)| t),
            _ => None,
        }
    }

    /// The facts the walk holds at the head of the loop at `site`
    /// ([`Body::heads`]), each where the model reads every term.
    /// The value of an array is each of its elements, at [`Slots::bound`].
    pub(super) fn heads(&self, site: NodeId) -> Vec<Poly> {
        let mut out = Vec::new();
        for (_, terms) in self.body.heads.iter().filter(|(at, _)| *at == site) {
            let mut fact = Some(Poly::constant(0));
            for t in terms {
                // The walk names an array by the name it reads it under,
                // the model by the array it borrows; a name that holds an
                // element of an array of arrays holds its length itself.
                let term = |k: i64, n: Name, len: bool| {
                    let root = self.root[n.index()];
                    if !len && self.slots.words(root) {
                        let at = get_at(self.elems_of(&Place::Name(n))?, self.slots.bound())?;
                        return Some(Poly::var(at, i128::from(k)));
                    }
                    let part = (len && self.view(n).is_none()).then(|| prelude::LENGTH.to_string());
                    let of = Val::Name(Name(root as u32));
                    operand_poly(k, &Operand { of, part }, self.slots, None)
                };
                match *t {
                    HeadTerm::Val(k, n) => {
                        fact = fact.zip(term(k, n, false)).map(|(f, p)| f.plus(&p, 1))
                    }
                    HeadTerm::Len(k, n) => {
                        fact = fact.zip(term(k, n, true)).map(|(f, p)| f.plus(&p, 1))
                    }
                    HeadTerm::Ge(c) => {
                        out.extend(fact.map(|f| f.shift(i128::from(c))));
                        fact = Some(Poly::constant(0));
                    }
                }
            }
        }
        out
    }

    /// The length a push or a store of array name `v` puts in an array of
    /// lengths.
    pub(super) fn length_of(&self, v: Name) -> Result<Ex, Unfit> {
        match self.view(v) {
            Some(_) => Ok(Ex::Var(v.index())),
            None if self.slots.list(v.index()) => Ok(Ex::Len(self.root[v.index()])),
            None => Err("an element of an array of arrays other than an array"),
        }
    }

    /// [`Arrays::length_of`] `v` as a slot takes it. An array's own length
    /// has no window the typing reads, so a slot it is set to would lose the
    /// typing's `0..=MAX`, and so would each slot that one is set to: where
    /// the rows bound the length, the value states the window.
    pub(super) fn bounded(&self, v: Name) -> Result<Ex, Unfit> {
        Ok(match self.length_of(v)? {
            Ex::Len(a) if self.sized.contains(&a) => {
                Ex::Fit(0, MAX as u128 + 1, Box::new(Ex::Len(a)))
            }
            len => len,
        })
    }

    /// The pop of the array `p` names: of each of its arrays.
    pub(super) fn pop(&self, p: &Place) -> Result<Stmt, Unfit> {
        let a = self.of(p)?;
        let lists = self.slots.lists(a).into_iter();
        Ok(Stmt::Block(lists.map(|(l, _)| Stmt::Pop(l)).collect()))
    }

    /// The array, the place and, for a store, the value of a builtin that
    /// answers the element it takes out of an array: it stores another there
    /// ([`Flow::Write`]) or moves the last one there ([`Flow::SwapOut`]).
    pub(super) fn displaces<'b>(
        &self,
        callee: &str,
        args: &'b [Passed],
    ) -> Option<(Cow<'b, Place>, &'b Val, Option<&'b Val>)> {
        let value = |k: usize| match &args.get(k)?.0 {
            Arg::Val(v) => Some(v),
            Arg::Place(_) => None,
        };
        let place = |k: usize| match &args.get(k)?.0 {
            Arg::Place(p) => Some(Cow::Borrowed(p)),
            Arg::Val(Val::Name(n)) => Some(Cow::Owned(Place::Name(*n))),
            Arg::Val(Val::Lit(_)) => None,
        };
        prelude::flows(callee).iter().find_map(|f| match *f {
            Flow::Write { arr, at, elem } => Some((place(arr)?, value(at)?, Some(value(elem)?))),
            Flow::SwapOut { arr, at } => Some((place(arr)?, value(at)?, None)),
            _ => None,
        })
    }

    /// Name `n` as element `i` of the array `p` names, where `v` then lies, or
    /// the last element, which its place loses.
    pub(super) fn displaced(
        &mut self,
        n: Name,
        p: &Place,
        i: &Val,
        v: Option<&Val>,
    ) -> Result<Stmt, Unfit> {
        const PAST: Unfit = "an element taken out that is more than a word";
        let a = self.of(p)?;
        // Of an array whose elements no slot holds, only the length moves.
        let elem = Place::Elem(Box::new(p.clone()), i.clone());
        if self.unheld(&elem) && !self.slots.elem_word(a) {
            let any = self.havoc(n, true).ok_or(PAST)?;
            let pop = v.is_none().then_some(Stmt::Pop(a));
            return Ok(Stmt::Block(std::iter::once(any).chain(pop).collect()));
        }
        let i = self.index(self.val(i)?);
        let at = Box::new(i.clone());
        let last = |l| Ex::Get(l, Box::new(Ex::Op(Calc::Sub, vec![Ex::Len(l), Ex::Lit(1)])));
        let parts: Vec<(usize, usize, Ex)> = match v {
            _ if self.whole(n) => {
                let takes = self.by_field(p, n)?.into_iter();
                let gives = match v {
                    Some(Val::Name(r)) => self.by_field(p, *r)?,
                    Some(_) => return Err(PAST),
                    None => Vec::new(),
                };
                (takes.enumerate())
                    .map(|(k, (l, x))| {
                        (
                            l,
                            x,
                            gives.get(k).map_or_else(|| last(l), |(_, y)| Ex::Var(*y)),
                        )
                    })
                    .collect()
            }
            // An array of arrays holds the length of each.
            _ if self.slots.list(n.index()) && self.slots.nested(a).is_some() => {
                let put = match v {
                    Some(Val::Name(m)) => self.bounded(*m)?,
                    Some(_) => return Err(PAST),
                    None => last(a),
                };
                self.views[n.index()] = self.slots.nested(a).cloned();
                vec![(a, n.index(), put)]
            }
            _ if !self.slots.array(a) || self.slots.list(n.index()) => return Err(PAST),
            Some(v) => {
                let w = match p {
                    Place::Name(m) => self.slots.elem_window(m.index()),
                    _ => None,
                };
                vec![(a, n.index(), val(v, self.slots, w)?)]
            }
            None => vec![(a, n.index(), last(a))],
        };
        let mut out = Vec::new();
        for (l, x, put) in parts {
            out.push(Stmt::Set(x, Ex::Get(l, at.clone())));
            out.push(Stmt::Store(l, i.clone(), put));
            out.extend(v.is_none().then_some(Stmt::Pop(l)));
        }
        Ok(Stmt::Block(out))
    }

    /// The array of field `f` of the elements of the array of records `p`
    /// names.
    pub(super) fn list_of(&self, p: &Place, f: &str) -> Result<usize, Unfit> {
        let a = self.of(p)?;
        (self.slots.list_of(a, f)).ok_or("a field of an element other than a record's")
    }

    /// Each array of the array of records `p` names, with the slot of the
    /// same field of record name `r`.
    pub(super) fn by_field(&self, p: &Place, r: Name) -> Result<Vec<(usize, usize)>, Unfit> {
        let a = self.of(p)?;
        if !self.slots.records(a) {
            return Err("a record in an array other than of records");
        }
        let lists = self.slots.lists(a).into_iter();
        lists
            .map(|(l, f)| {
                let f = f.ok_or("an array of records with a word")?;
                let x = self.slots.field(r.index(), &f.name);
                Ok((l, x.ok_or("a record of a type other than its array's")?))
            })
            .collect()
    }
}
