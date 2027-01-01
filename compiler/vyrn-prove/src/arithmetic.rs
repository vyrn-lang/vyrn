//! `ring` and `omega` over any type with std/logic/arithmetic's laws.

use super::*;

impl Prover<'_> {
    pub(super) fn ring(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((_, ty, a, b)) = self.eq_sides(g.target) else {
            return Err(self.fail(g, "`ring` needs an equation"));
        };
        let ops = self.ops(g, ty, "ring")?;
        let mut atoms = Vec::new();
        let ra = self.reflect(g, a, ops, &mut atoms)?;
        let rb = self.reflect(g, b, ops, &mut atoms)?;
        let ctx = self.list(ops.level, ty, &atoms);
        let refl = self.is_true();
        let (theorem, [ra, rb]) = match self.crossed(&ra, &rb) {
            None => ("ringOf", [ra.up, rb.up]),
            Some((sides, _)) => ("differenceOf", sides),
        };
        let proof = self.about(g, theorem, ops, &[ctx, ra, rb, refl])?;
        if self.s.infer(proof).is_err() {
            return Err(self.fail(g, "the two sides have different normal forms"));
        }
        self.closes(h, g, proof, "ring")
    }

    /// Closes `g` by `proof`, which the tactic `by` built from its own
    /// reading of the goal.
    fn closes(&mut self, h: usize, g: &Goal, proof: ExprId, by: &str) -> Res<Vec<(usize, Goal)>> {
        let found = self.s.infer(proof);
        let found = self.kernel(g, found)?;
        let same = self.s.is_def_eq(found, g.target);
        match self.kernel(g, same)? {
            true => self.close(h, proof),
            false => {
                let why = format!("`{by}` reads the goal other than the kernel does");
                Err(self.fail(g, &why))
            }
        }
    }

    /// The arithmetic of `ty` the tactic `by` reads, where `ty` proves the
    /// laws it needs: std/logic/arithmetic's `Semiring` or `Ordered`.
    fn ops(&mut self, g: &Goal, ty: ExprId, by: &str) -> Res<Ops> {
        let mut op = |p: &str, m: &str| {
            let (p, m) = (self.s.store().name(p), self.s.store().name(m));
            self.member(g, ty, p, m)
        };
        let found = (op("Add", "add"), op("Mul", "mul"), op("FromNat", "fromNat"));
        let (protocol, law) = match by {
            "ring" => ("std.logic.arithmetic.Semiring", "sumSwap"),
            _ => ("std.logic.arithmetic.Ordered", "reach"),
        };
        let proved = op(protocol, law);
        let sub = op("Sub", "sub").filter(|_| op("std.logic.arithmetic.Ring", "undo").is_some());
        let sort = self.s.infer(ty).ok();
        let level = sort.and_then(|t| match self.s.store().node(t) {
            Expr::Sort(l) => match self.s.store().level_node(l) {
                Level::Succ(l) => Some(l),
                _ => None,
            },
            _ => None,
        });
        let ((Some(add), Some(mul), Some(literal)), Some(_), Some(level)) = (found, proved, level)
        else {
            let param = self.s.store().head_const(ty).is_none();
            let ty = self.type_name(g, ty);
            let protocol = protocol.rsplit('.').next().unwrap_or(protocol);
            let why = match param {
                true => {
                    format!("`{by}` needs the bound `{ty}: {protocol}`, std/logic/arithmetic's")
                }
                false => format!(
                    "`{by}` needs an impl of std/logic/arithmetic's `{protocol}` for `{ty}`"
                ),
            };
            return Err(self.fail(g, &why));
        };
        Ok(Ops {
            ty,
            level,
            add,
            mul,
            sub,
            literal,
        })
    }

    /// The written name of the type `ty`, a type parameter's included.
    fn type_name(&mut self, g: &Goal, ty: ExprId) -> String {
        let st = self.s.store();
        let shown = match st.head_const(ty) {
            Some((n, _)) => st.show_name(n),
            None => match g.hyps.iter().find(|(_, x)| *x == ty) {
                Some((n, _)) => n.to_string(),
                None => st.show(ty),
            },
        };
        shown.rsplit('.').next().unwrap_or(&shown).to_string()
    }

    /// std/logic/arithmetic's `name`, a theorem about any type with the laws, at the
    /// type of `ops`, applied to `args`.
    fn about(&mut self, g: &Goal, name: &str, ops: Ops, args: &[ExprId]) -> Res<ExprId> {
        let n = format!("{}.{name}", vyrn_logic::ARITH);
        let n = self.s.store().name(&n);
        let dicts = self.dicts;
        let takes = dicts.takes.get(&n).map_or(&[][..], |ts| ts);
        let c = self.s.store().cnst(n, &[ops.level]);
        let mut out = self.s.store().app(c, ops.ty);
        for at in 1..=takes.last().map_or(0, |t| t.at) {
            let taken = takes.iter().find(|t| t.at == at);
            let x = taken.and_then(|t| self.member(g, ops.ty, t.protocol, t.member));
            let Some(x) = x else {
                let ty = self.type_name(g, ops.ty);
                let law = taken.map_or(String::new(), |t| self.s.store().show_name(t.member));
                let why = match vyrn_logic::LAWS.contains(&&*law) || law == EQUALS {
                    true => {
                        format!("`{ty}` needs an impl of std/logic/lawful-equality's `LawfulEq`")
                    }
                    false => format!("`{ty}` has no proved `{law}` to use here"),
                };
                return Err(self.fail(g, &why));
            };
            out = self.s.store().app(out, x);
        }
        Ok(self.s.store().apps(out, args))
    }

    /// std/logic/arithmetic's `name` applied to `args`.
    fn arith(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        let c = self.cnst(&format!("{}.{name}", vyrn_logic::ARITH), &[]);
        self.s.store().apps(c, args)
    }

    /// `Eq.refl b`, the proof a reflection theorem's check takes where `b`
    /// is `true`.
    pub(super) fn is_true(&mut self) -> ExprId {
        let st = self.s.store();
        let zero = st.zero();
        let tt = self.cnst(ON, &[]);
        let bool_ty = self.cnst(BOOL, &[]);
        let refl = self.cnst(REFL, &[zero]);
        self.s.store().apps(refl, &[bool_ty, tt])
    }

    pub(super) fn cnst(&mut self, name: &str, levels: &[LevelId]) -> ExprId {
        let st = self.s.store();
        let n = st.name(name);
        st.cnst(n, levels)
    }

    fn lit(&mut self, n: u128) -> ExprId {
        self.s.store().nat_lit(n.into())
    }

    /// The constructor `ctor` of std/logic/arithmetic's `Term`.
    fn part(&mut self, ctor: &str, args: &[ExprId]) -> ExprId {
        self.arith(&format!("Term.{ctor}"), args)
    }

    fn number(&mut self, n: u128) -> ExprId {
        let n = self.lit(n);
        self.part("Num", &[n])
    }

    /// The `Term` of `e`'s place among `atoms`, where it joins them, and the
    /// place.
    fn atom(&mut self, e: ExprId, atoms: &mut Vec<ExprId>) -> (ExprId, usize) {
        let i = match atoms.iter().position(|a| *a == e) {
            Some(i) => i,
            None => {
                atoms.push(e);
                atoms.len() - 1
            }
        };
        let n = self.lit(i as u128);
        (self.part("Atom", &[n]), i)
    }

    /// The number `e` is, where it is one of `ops`' type: written, or what
    /// the type makes of one, as `Int`'s constructor `OfNat` does.
    fn numeral(&mut self, e: ExprId, ops: Ops) -> Option<ExprId> {
        if matches!(self.s.store().node(e), Expr::Nat(_)) {
            return Some(e);
        }
        let (head, args) = self.s.store().spine(e);
        let &[n] = &args[..] else {
            return None;
        };
        if !matches!(self.s.store().node(n), Expr::Nat(_)) {
            return None;
        }
        if head == ops.literal {
            return Some(n);
        }
        let (c, _) = self.s.store().head_const(head)?;
        let made = matches!(
            self.s.env().get(c).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        );
        let number = self.s.store().app(ops.literal, n);
        (made && self.s.is_def_eq(e, number).unwrap_or(false)).then_some(n)
    }

    /// `s` as a `std.logic.arithmetic.Signed`, and the `Term` it takes away.
    fn signed(&mut self, s: &Shape) -> (ExprId, ExprId) {
        s.minus.unwrap_or_else(|| {
            let whole = self.arith("Signed.Whole", &[s.up]);
            (whole, self.number(0))
        })
    }

    /// Where `a` or `b` has a difference, both as `Signed`, and the two sums
    /// `std.logic.arithmetic.cross` moves a relation of them to.
    fn crossed(&mut self, a: &Shape, b: &Shape) -> Option<([ExprId; 2], [ExprId; 2])> {
        a.minus.or(b.minus)?;
        let ((sa, da), (sb, db)) = (self.signed(a), self.signed(b));
        let low = self.part("Plus", &[a.up, db]);
        let high = self.part("Plus", &[b.up, da]);
        Some(([sa, sb], [low, high]))
    }

    /// `e`, the operation `op` of `x` and `y`, as `std.logic.arithmetic.part` splits it.
    fn joins(&mut self, op: Op, e: ExprId, [x, y]: [Shape; 2], ops: Ops) -> Shape {
        let plain = x.minus.or(y.minus).is_none();
        let (ctor, signed) = match op {
            Op::Plus => ("Plus", "Signed.Total"),
            Op::Times => ("Times", "Signed.Product"),
            Op::Minus => ("Plus", "Signed.Minus"),
        };
        if plain && op != Op::Minus {
            let up = self.joined(ctor, e, [x.up, y.up], ops);
            return Shape { up, minus: None };
        }
        let ((sx, dx), (sy, dy)) = (self.signed(&x), self.signed(&y));
        let (up, down) = match op {
            Op::Plus => ([x.up, y.up], [dx, dy]),
            Op::Minus => ([x.up, dy], [dx, y.up]),
            Op::Times => {
                let mut times = |a, b| self.part("Times", &[a, b]);
                let up = [times(x.up, y.up), times(dx, dy)];
                (up, [times(x.up, dy), times(dx, y.up)])
            }
        };
        let (up, down) = (self.part("Plus", &up), self.part("Plus", &down));
        let signed = self.arith(signed, &[sx, sy]);
        Shape {
            up,
            minus: Some((signed, down)),
        }
    }

    /// The operation an application of `head` is.
    fn operation(ops: Ops, head: ExprId) -> Option<Op> {
        match head {
            h if h == ops.add => Some(Op::Plus),
            h if h == ops.mul => Some(Op::Times),
            h if Some(h) == ops.sub => Some(Op::Minus),
            _ => None,
        }
    }

    /// The `Term` of `e`, `ctor` of `sides`: one number where both are, and
    /// `e` computes to it. The kernel then compares two literals at once; with
    /// a local in the term's atoms it would add them one unit at a time.
    fn joined(&mut self, ctor: &str, e: ExprId, sides: [ExprId; 2], ops: Ops) -> ExprId {
        let num = self.arith("Term.Num", &[]);
        let value = |s: &mut Self, t: ExprId| {
            let st = s.s.store();
            let (head, args) = st.spine(t);
            match (head == num, args.first().map(|n| st.node(*n))) {
                (true, Some(Expr::Nat(i))) => Some(st.nat_value(i).clone()),
                _ => None,
            }
        };
        if let [Some(x), Some(y)] = sides.map(|t| value(self, t)) {
            let n = if ctor == "Plus" { x + y } else { x * y };
            let n = self.s.store().nat_lit(n);
            let number = self.s.store().app(ops.literal, n);
            if self.s.is_def_eq(number, e).unwrap_or(false) {
                return self.part("Num", &[n]);
            }
        }
        self.part(ctor, &sides)
    }

    /// `e` as a `std.logic.arithmetic.Term` over `atoms`. A constructor application
    /// that is definitionally `x + 1` or `0` reads as that.
    fn reflect(&mut self, g: &Goal, e: ExprId, ops: Ops, atoms: &mut Vec<ExprId>) -> Res<Shape> {
        let whole = |up| Shape { up, minus: None };
        let (head, args) = self.s.store().spine(e);
        if let (&[x, y], Some(op)) = (&args[..], Self::operation(ops, head)) {
            let x = self.reflect(g, x, ops, atoms)?;
            let y = self.reflect(g, y, ops, atoms)?;
            return Ok(self.joins(op, e, [x, y], ops));
        }
        if let Some(n) = self.numeral(e, ops) {
            return Ok(whole(self.part("Num", &[n])));
        }
        match self.peano(e, ops) {
            Some(None) => Ok(whole(self.number(0))),
            Some(Some(x)) => {
                let x = self.reflect(g, x, ops, atoms)?;
                let one = whole(self.number(1));
                Ok(self.joins(Op::Plus, e, [x, one], ops))
            }
            None => Ok(whole(self.atom(e, atoms).0)),
        }
    }

    /// `e` read as a numeral: `Some(None)` for a constructor application
    /// that is definitionally `0`, `Some(Some(x))` for one that is
    /// definitionally `x + 1`.
    fn peano(&mut self, e: ExprId, ops: Ops) -> Option<Option<ExprId>> {
        let [zero, one] = [0, 1].map(|n| {
            let n = self.lit(n);
            self.s.store().app(ops.literal, n)
        });
        let (head, args) = self.s.store().spine(e);
        let (n, _) = self.s.store().head_const(head)?;
        if !matches!(
            self.s.env().get(n).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        ) {
            return None;
        }
        if args.is_empty() && self.s.is_def_eq(e, zero).unwrap_or(false) {
            return Some(None);
        }
        let &[x] = &args[..] else {
            return None;
        };
        if self.s.infer(x).ok()? != ops.ty {
            return None;
        }
        let succ = self.s.store().apps(ops.add, &[x, one]);
        self.s
            .is_def_eq(e, succ)
            .unwrap_or(false)
            .then_some(Some(x))
    }

    /// `p` as a relation of two values of one type: an equation, or one of a
    /// type's `less`, each order's spelling, or the negation of one.
    fn relation(&mut self, g: &Goal, p: ExprId) -> Option<(Rel, ExprId, ExprId, ExprId)> {
        let not = self.s.store().name(NOT);
        let (negated, eq) = match applied::<1>(self.s.store(), p, not) {
            Some([q]) => (true, q),
            None => (false, p),
        };
        let (_, ty, l, r) = self.eq_sides(eq)?;
        let truth = [ON, OFF].map(|b| self.cnst(b, &[]));
        let st = self.s.store();
        let (head, args) = st.spine(l);
        if let (&[a, b], Some(i)) = (&args[..], truth.iter().position(|t| *t == r)) {
            let [ord, less] = ["Ord", "less"].map(|n| self.s.store().name(n));
            let of = self.s.infer(a).ok()?;
            if self.member(g, of, ord, less) == Some(head) {
                let holds = (i == 0) != negated;
                return Some((Rel::Less { holds, negated }, of, a, b));
            }
        }
        (!negated).then_some((Rel::Eq, ty, l, r))
    }

    pub(super) fn omega(&mut self, h: usize, g: &Goal) -> Res<Vec<(usize, Goal)>> {
        let Some((rel, ty, a, b)) = self.relation(g, g.target) else {
            return Err(self.fail(g, "`omega` needs an equation or an order"));
        };
        let ops = self.ops(g, ty, "omega")?;
        let mut atoms = Vec::new();
        // Each hypothesis that relates two values of `ty`, as orders `low <=
        // high`: the two sides and the proof of `less(high, low) == false`.
        let mut facts: Vec<(Side, Side, ExprId)> = Vec::new();
        for &(_, x) in &g.hyps {
            let t = self.s.local_type(x);
            let Some((r, _, l, rr)) = self.relation(g, t).filter(|f| f.1 == ty) else {
                continue;
            };
            let sl = self.linear(g, l, ops, &mut atoms)?;
            let sr = self.linear(g, rr, ops, &mut atoms)?;
            match r {
                Rel::Eq => {
                    let up = self.about(g, "atMostOf", ops, &[l, rr, x])?;
                    let down = self.about(g, "atLeastOf", ops, &[l, rr, x])?;
                    facts.push((sl.clone(), sr.clone(), up));
                    facts.push((sr, sl, down));
                }
                Rel::Less { holds, negated } => {
                    let v = self.less(t);
                    let x = match (negated, holds) {
                        (false, _) => x,
                        (true, true) => self.arith("trueOf", &[v, x]),
                        (true, false) => self.arith("falseOf", &[v, x]),
                    };
                    // `a < b` reads as `a + 1 <= b`.
                    facts.push(match holds {
                        true => {
                            let x = self.about(g, "nextOf", ops, &[l, rr, x])?;
                            (self.succ(g, sl)?, sr, x)
                        }
                        false => (sr, sl, x),
                    });
                }
            }
        }
        let sa = self.linear(g, a, ops, &mut atoms)?;
        let sb = self.linear(g, b, ops, &mut atoms)?;
        // A type with nothing below zero has that of each atom.
        let natural = ["std.logic.arithmetic.Natural", "floor"].map(|n| self.s.store().name(n));
        if let Some(floor) = self.member(g, ty, natural[0], natural[1]) {
            for (i, a) in atoms.iter().enumerate() {
                let i_lit = self.lit(i as u128);
                let whole = |up| Shape { up, minus: None };
                let atom = (whole(self.part("Atom", &[i_lit])), Sum::atom(i));
                let zero = (whole(self.number(0)), Sum::constant(0));
                facts.push((zero, atom, self.s.store().app(floor, *a)));
            }
        }
        let order =
            |s: &mut Self, low: &Side, high: &Side| s.order(g, ops, &atoms, &facts, low, high);
        let proof = match rel {
            Rel::Eq => {
                let up = order(self, &sa, &sb)?;
                let down = order(self, &sb, &sa)?;
                self.about(g, "meetOf", ops, &[a, b, up, down])?
            }
            Rel::Less { holds, negated } => {
                let p = match holds {
                    true => {
                        let next = self.succ(g, sa)?;
                        let p = order(self, &next, &sb)?;
                        self.about(g, "beforeOf", ops, &[a, b, p])?
                    }
                    false => order(self, &sb, &sa)?,
                };
                let v = self.less(g.target);
                match (negated, holds) {
                    (false, _) => p,
                    (true, true) => self.arith("notFalseOf", &[v, p]),
                    (true, false) => self.arith("notTrueOf", &[v, p]),
                }
            }
        };
        self.closes(h, g, proof, "omega")
    }

    /// The `less` an order, or its negation, is an equation of.
    fn less(&mut self, p: ExprId) -> ExprId {
        let not = self.s.store().name(NOT);
        let eq = match applied::<1>(self.s.store(), p, not) {
            Some([q]) => q,
            None => p,
        };
        self.eq_sides(eq).map_or(p, |(_, _, l, _)| l)
    }

    /// The proof that `low` is at most `high` over `atoms`, from `facts`, by
    /// std/logic/arithmetic's `orderOf` and the certificate the search finds.
    fn order(
        &mut self,
        g: &Goal,
        ops: Ops,
        atoms: &[ExprId],
        facts: &[(Side, Side, ExprId)],
        low: &Side,
        high: &Side,
    ) -> Res<ExprId> {
        let past = "`omega` meets a coefficient past 2^127";
        // The rows a certificate adds up: each fact's difference, and each
        // difference tightened.
        let mut rows: Vec<omega::Row> = Vec::new();
        for (l, h, _) in facts {
            rows.push(h.1.minus(&l.1).ok_or_else(|| self.fail(g, past))?);
        }
        let mut cuts = Vec::new();
        for i in 0..facts.len() {
            if let Some((t, d)) = omega::tighten(&rows[i]) {
                cuts.push((i, t.clone(), d));
                rows.push(t);
            }
        }
        // `low <= high` fails only where `low - high - 1 >= 0` holds. A
        // multiplier of 0 on it: the facts contradict each other.
        let negated = (low.1.minus(&high.1)).and_then(|r| {
            let c = r.c.checked_sub(1)?;
            Some(omega::Row { c, ..r })
        });
        rows.push(negated.ok_or_else(|| self.fail(g, past))?);
        let Some(why) = omega::refute(&rows) else {
            return Err(self.fail(g, "`omega` finds no linear proof"));
        };
        // The sum is a negative constant: the two sides of the weighted
        // facts differ by one more than `spare`.
        let sum = (rows.iter().zip(&why))
            .try_fold(0i128, |c, (r, k)| c.checked_add(r.c.checked_mul(*k)?))
            .ok_or_else(|| self.fail(g, past))?;
        // Each cut a certificate uses joins the facts at their front, and a
        // fact neither the sum nor a cut uses is left out.
        let used: Vec<_> = (cuts.iter())
            .zip(&why[facts.len()..])
            .filter(|(_, k)| **k > 0)
            .collect();
        let kept: Vec<usize> = (0..facts.len())
            .filter(|i| why[*i] > 0 || used.iter().any(|((j, ..), _)| j == i))
            .collect();
        let mut weights: Vec<i128> = used.iter().rev().map(|(_, k)| **k).collect();
        weights.extend(kept.iter().map(|i| why[*i]));
        let weights = self.weights(&weights);
        let times = self.lit(why[rows.len() - 1].unsigned_abs());
        let spare = self.lit((-1 - sum).unsigned_abs());
        let mut cert = self.arith("Cert.Sum", &[weights, times, spare]);
        for (n, ((i, t, d), _)) in used.iter().enumerate().rev() {
            // The fact `i`, past the `n` cuts before this one.
            let at = kept.iter().position(|k| k == i).unwrap_or(0);
            let mut only = vec![0; n + at + 1];
            only[n + at] = 1;
            let only = self.weights(&only);
            let rest = rows[*i].c - d * t.c;
            let (d, rest) = (self.lit(d.unsigned_abs()), self.lit(rest.unsigned_abs()));
            let (l, h) = (self.sum(t, -1), self.sum(t, 1));
            let none = self.lit(0);
            cert = self.arith("Cert.Cut", &[only, d, rest, l, h, none, cert]);
        }
        let mut list = self.arith("Facts.NoFacts", &[]);
        let zero = self.s.store().zero();
        let eq = self.cnst(EQ, &[zero]);
        let and = self.cnst(AND, &[]);
        let and_intro = self.cnst(AND_INTRO, &[]);
        let [boolean, tt] = [BOOL, ON].map(|n| self.cnst(n, &[]));
        // The conjunction of the facts, ending in `true == true`.
        let mut proof = self.is_true();
        let mut prop = self.s.store().apps(eq, &[boolean, tt, tt]);
        let ctx = self.list(ops.level, ops.ty, atoms);
        for (l, h, x) in kept.iter().rev().map(|i| &facts[*i]) {
            let (x, [l, h]) = match self.crossed(&l.0, &h.0) {
                None => (*x, [l.0.up, h.0.up]),
                Some(([a, b], sums)) => (self.about(g, "raisedOf", ops, &[ctx, a, b, *x])?, sums),
            };
            list = self.arith("Facts.Fact", &[l, h, list]);
            let p = self.s.infer(x);
            let p = self.kernel(g, p)?;
            proof = self.s.store().apps(and_intro, &[p, prop, x, proof]);
            prop = self.s.store().apps(and, &[p, prop]);
        }
        let refl = self.is_true();
        let crossed = self.crossed(&low.0, &high.0);
        let [l, h] = crossed.map_or([low.0.up, high.0.up], |c| c.1);
        let args = [ctx, l, h, cert, list, refl, proof];
        let mut proof = self.about(g, "orderOf", ops, &args)?;
        if let Some(([a, b], _)) = crossed {
            proof = self.about(g, "loweredOf", ops, &[ctx, a, b, proof])?;
        }
        match self.s.infer(proof) {
            Ok(_) => Ok(proof),
            Err(_) => Err(self.fail(g, "the kernel refuses the certificate `omega` found")),
        }
    }

    /// The part of `r` whose numbers have the sign `sign`, as a `Term`.
    fn sum(&mut self, r: &omega::Row, sign: i128) -> ExprId {
        let of = |k: i128| (k.signum() == sign).then(|| k.unsigned_abs());
        let mut out = self.number(of(r.c).unwrap_or(0));
        for (i, k) in r.ts.iter().enumerate() {
            if let Some(k) = of(*k) {
                let (k, i) = (self.number(k), self.lit(i as u128));
                let x = self.part("Atom", &[i]);
                let x = self.part("Times", &[k, x]);
                out = self.part("Plus", &[out, x]);
            }
        }
        out
    }

    /// `ks` as a `List` of `Nat`.
    fn weights(&mut self, ks: &[i128]) -> ExprId {
        let ks: Vec<ExprId> = ks.iter().map(|k| self.lit(k.unsigned_abs())).collect();
        let nat = self.cnst(vyrn_logic::NAT[0], &[]);
        let zero = self.s.store().zero();
        self.list(zero, nat, &ks)
    }

    /// `x + 1`.
    fn succ(&mut self, g: &Goal, (x, sum): Side) -> Res<Side> {
        let sum = sum.plus(&Sum::constant(1));
        let sum = sum.ok_or_else(|| self.fail(g, "`omega` meets a coefficient past 2^127"))?;
        let one = self.number(1);
        let up = self.part("Plus", &[x.up, one]);
        let minus = x.minus.map(|(s, d)| {
            let (one, none) = (self.arith("Signed.Whole", &[one]), self.number(0));
            let signed = self.arith("Signed.Total", &[s, one]);
            (signed, self.part("Plus", &[d, none]))
        });
        Ok((Shape { up, minus }, sum))
    }

    /// `e` read linearly over `atoms`: a product needs a literal factor, and
    /// anything else is an atom.
    fn linear(&mut self, g: &Goal, e: ExprId, ops: Ops, atoms: &mut Vec<ExprId>) -> Res<Side> {
        let past = "`omega` meets a coefficient past 2^127";
        let whole = |up| Shape { up, minus: None };
        let (head, args) = self.s.store().spine(e);
        let small = |s: &mut Self, x: ExprId| -> Option<(ExprId, i128)> {
            let n = s.numeral(x, ops)?;
            let Expr::Nat(i) = s.s.store().node(n) else {
                return None;
            };
            match s.s.store().nat_value(i).to_u64_digits()[..] {
                [] => Some((n, 0)),
                [d] => Some((n, d.into())),
                _ => None,
            }
        };
        match (&args[..], Self::operation(ops, head)) {
            (&[x, y], Some(op @ (Op::Plus | Op::Minus))) => {
                let x = self.linear(g, x, ops, atoms)?;
                let y = self.linear(g, y, ops, atoms)?;
                let sum = match op {
                    Op::Minus => x.1.minus(&y.1).map(Sum),
                    _ => x.1.plus(&y.1),
                };
                let sum = sum.ok_or_else(|| self.fail(g, past))?;
                return Ok((self.joins(op, e, [x.0, y.0], ops), sum));
            }
            (&[x, y], Some(Op::Times)) => {
                for (k, x, left) in [(x, y, true), (y, x, false)] {
                    let Some((n, k)) = small(self, k) else {
                        continue;
                    };
                    let x = self.linear(g, x, ops, atoms)?;
                    let n = whole(self.part("Num", &[n]));
                    let sum = x.1.times(k).ok_or_else(|| self.fail(g, past))?;
                    let sides = if left { [n, x.0] } else { [x.0, n] };
                    return Ok((self.joins(Op::Times, e, sides, ops), sum));
                }
            }
            _ => {}
        }
        if let Some((n, k)) = small(self, e) {
            return Ok((whole(self.part("Num", &[n])), Sum::constant(k)));
        }
        match self.peano(e, ops) {
            Some(None) => Ok((whole(self.number(0)), Sum::constant(0))),
            Some(Some(x)) => {
                let x = self.linear(g, x, ops, atoms)?;
                self.succ(g, x)
            }
            None => {
                let (t, i) = self.atom(e, atoms);
                Ok((whole(t), Sum::atom(i)))
            }
        }
    }
}
