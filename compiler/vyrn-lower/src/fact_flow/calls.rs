//! What a call needs, gives and drops, by the clauses of its callee.

use super::*;

impl<'a> Judge<'a> {
    /// A builtin call that binds `t`, an `Option` where `some` is its `Some`
    /// tag, and whose clause states `flows` about its arguments.
    pub(super) fn flows(
        &mut self,
        st: &mut State,
        flows: &[Flow],
        args: &[(Arg, Capability)],
        (t, some): (Name, Option<u64>),
        line: usize,
    ) {
        for f in flows {
            match (*f, some) {
                (Flow::Extend { from, elem }, _) => match (&args[from].0, &args[elem].0) {
                    (Arg::Val(Val::Name(xs)), v) => self.extend(st, *xs, v, t, line),
                    _ => self.writes(st, args, line),
                },
                (Flow::Truncate { arr }, Some(some)) => match args[arr].0.root() {
                    Some(xs) => self.truncate(st, xs, (t, some), line),
                    None => self.writes(st, args, line),
                },
                // Element for element, a sequence is the one it copies.
                (Flow::Same { from } | Flow::Copy { from }, _) => match &args[from].0 {
                    Arg::Val(Val::Name(x)) => {
                        st.copy(*x, t);
                        self.give(Given::Copy { to: t, from: *x });
                    }
                    _ => self.writes(st, args, line),
                },
                (Flow::Empty, _) => {
                    self.writes(st, args, line);
                    st.empty.insert(t);
                    st.single.insert(t);
                    self.give(Given::Nil(t));
                }
                (Flow::Truncate { .. }, None)
                | (
                    Flow::Append { .. }
                    | Flow::Write { .. }
                    | Flow::SwapOut { .. }
                    | Flow::Items { .. },
                    _,
                ) => self.writes(st, args, line),
            }
        }
        // The atoms each flow states of `t` and the arguments; one that
        // names `old(..)` has no name after the call and is not stated.
        if !self.facts.opaque {
            return;
        }
        let by = |j: usize| match j {
            0 => Some(Val::Name(t)),
            j => args.get(j - 1).and_then(|(a, _)| arg_val(a)),
        };
        for o in flows.iter().flat_map(|f| f.atoms(args.len())) {
            if let Some(o) = o.with(&by) {
                st.state(o);
            }
        }
    }

    /// `t` is `xs` followed by `v` ([`Flow::Extend`]): `t` keeps each fact of
    /// `xs` that `xs`'s last and `v` keep, and its last element is `v`.
    fn extend(&mut self, st: &mut State, xs: Name, v: &Arg, t: Name, line: usize) {
        let value = match v {
            Arg::Val(Val::Name(v)) => Some(Term::Val(*v)),
            _ => None,
        };
        let v = match v {
            Arg::Val(Val::Name(v)) => Some(*v),
            _ => None,
        };
        self.give(Given::Extend { t, xs, v });
        let held = self.held(st, xs);
        let mut kept = BTreeSet::new();
        for h in held {
            let needs = self.law(h).extend;
            let ok = match value {
                Some(v) => [false, true]
                    .into_iter()
                    .filter(|s| needs[usize::from(*s)])
                    .any(|strict| {
                        let a = self.atom(Term::Last(xs), v, strict, h.order);
                        st.proves(a)
                    }),
                None => false,
            };
            if ok {
                kept.insert(h);
            }
        }
        let broke = (st.held.get(&xs).into_iter().flatten()).any(|h| !kept.contains(h));
        let one = st.empty.contains(&xs);
        st.atoms
            .retain(|a| a.lo != Term::Last(xs) && a.hi != Term::Last(xs));
        if let Some(v) = value {
            st.rename(v, Term::Last(t));
        }
        let lost = match broke {
            true => Some((Write::Push, line)),
            false => st.lost.get(&xs).copied(),
        };
        if one {
            st.single.insert(t);
        }
        // Only a chain of order atoms reads it, and a walk that met no
        // order states none.
        if !self.orders.is_empty() {
            st.full.insert(t);
        }
        if !kept.is_empty() {
            st.held.insert(t, kept);
        }
        if let Some(l) = lost {
            st.lost.insert(t, l);
        }
        st.kill(xs);
    }

    /// `xs` loses its last element, which `t` holds where it is `Some`
    /// ([`Flow::Truncate`]): `xs` keeps each fact a law of prefixes keeps,
    /// and each law of adjacent elements relates its new last and that
    /// element.
    fn truncate(&mut self, st: &mut State, xs: Name, (t, some): (Name, u64), line: usize) {
        st.changed(xs, Write::Call, line);
        self.give(Given::Pop { xs, t });
        let held = self.held(st, xs);
        st.rename(Term::Last(xs), Term::Taken(t));
        let mut kept = BTreeSet::new();
        for h in held {
            let at = self.law(h);
            for strict in [false, true]
                .into_iter()
                .filter(|s| at.adjacent[usize::from(*s)])
            {
                let a = self.atom(Term::Last(xs), Term::Taken(t), strict, h.order);
                self.give(Given::Law {
                    xs,
                    t,
                    held: h,
                    strict,
                });
                st.atoms.insert(a);
            }
            if at.prefix {
                kept.insert(h);
            }
        }
        match kept.is_empty() {
            true => st.held.remove(&xs),
            false => st.held.insert(xs, kept),
        };
        let none = st.empty.contains(&xs);
        st.full.remove(&xs);
        st.untell(xs);
        if st.single.contains(&xs) {
            st.empty.insert(xs);
        }
        st.taken.insert(t, (xs, some, none));
    }

    /// The facts of `xs` an extension or a truncation reads. An array of at most one
    /// element holds every fact, so the walk asks those of the orders it has
    /// met, both ways; a truncation leaves it empty, so its atoms about the new last
    /// hold, and stating them keeps them through a join with a state where
    /// the other array they relate is empty.
    fn held(&mut self, st: &State, xs: Name) -> Vec<Held> {
        let mut held: Vec<Held> = st.held.get(&xs).into_iter().flatten().copied().collect();
        if st.single.contains(&xs) && !st.empty.contains(&xs) {
            for o in 0..self.orders.len() {
                let down = match self.downs.get(&o) {
                    Some(d) => *d,
                    None => {
                        let d = self.id(Order::desc(self.orders[o].clone()));
                        self.downs.insert(o, d);
                        d
                    }
                };
                for order in [o, down] {
                    for word in 0..self.facts.laws.words.len() {
                        let h = Held { word, order };
                        if self.law(h).small && !held.contains(&h) {
                            held.push(h);
                        }
                    }
                }
            }
        }
        held
    }

    /// A call to the declared callee `d`, which binds `n`: its requirements
    /// of the arguments, its writes, and its result's guarantees or summary.
    pub(super) fn call(
        &mut self,
        st: &mut State,
        d: Decl<'_>,
        args: &[(Arg, Capability)],
        solved: &[(String, Bound)],
        n: Option<Name>,
        line: usize,
    ) {
        let f = d.f;
        if let (Some(n), true) = (n, self.answers(d)) {
            // A role's impl member states the atom of its row, as a builtin's
            // method does, with no written type argument.
            let row = prelude::member_row(d.name);
            let types = match d.at.filter(|_| row.is_none()) {
                Some(_) => (f.type_params.iter())
                    .map(|p| {
                        solved
                            .iter()
                            .find(|(q, _)| *q == p.name)
                            .map(|(_, t)| t.clone())
                    })
                    .collect::<Option<Vec<_>>>(),
                None => Some(Vec::new()),
            };
            if let Some(types) = types {
                let head = row.unwrap_or(d.name).to_string();
                self.say(st, Head::Call(head, types), args, n);
            }
        }
        if d.at.is_some_and(|(g, _)| Some(g) == self.facts.before) {
            let order = (solved.iter())
                .find(|(p, _)| p == "O")
                .and_then(|(_, t)| t.ty().cloned());
            let o = order.and_then(|t| self.order_of(&t, &[]));
            if let (Some(o), Some(c), [(a, _), (b, _)]) = (o, n, args) {
                if let (Some(Val::Name(a)), Some(Val::Name(b))) = (a.val(), b.val()) {
                    let yes = self.atom(Term::Val(*a), Term::Val(*b), true, o);
                    let no = self.atom(Term::Val(*b), Term::Val(*a), false, o);
                    st.conds.insert(c, [vec![yes], vec![no]]);
                    let (a, b) = (*a, *b);
                    self.give(Given::Before { c, order: o, a, b });
                }
            }
            return;
        }
        // An order predicate's call answers its own fact of the array.
        let word = self.facts.laws.words.iter().position(|w| w == d.name);
        if let (Some(word), Some(c), [(a, _)], [(_, o)]) = (word, n, args, solved) {
            let order = o.ty().and_then(|t| self.order_of(t, &[]));
            if let (Some(order), Some(Val::Name(xs))) = (order, arg_val(a)) {
                let held = Held { word, order };
                st.tells.insert((c, true), BTreeSet::from([(xs, held)]));
                self.give(Given::Answers { c, xs, held });
            }
        }
        let none = Clauses::default();
        let c = self.facts.stated(d).unwrap_or(&none);
        // A clause whose bound the call's types do not meet states nothing
        // of the result: the call keeps only what the parameters need.
        let gated;
        let c = match f.clause_bounds.is_empty() {
            true => c,
            false => match self.facts.unmet(f, &self.receiver_args(f, solved, args)) {
                None => c,
                Some((ty, b)) => {
                    if self.record {
                        let spelled = match d.at {
                            Some(_) => self.body.spelled(d.name).to_string(),
                            // `IndexStore$Map$atSet` reads as `Map.atSet`.
                            None => match d.name.rsplitn(3, '$').collect::<Vec<_>>()[..] {
                                [m, key, _] => format!("{key}.{m}"),
                                _ => prelude::method_surface(d.name).to_string(),
                            },
                        };
                        self.unmet.push((line, spelled, ty, b));
                    }
                    gated = Clauses {
                        requires: c.requires.clone(),
                        opaque: (c.opaque.iter())
                            .filter(|(k, _)| k.is_some())
                            .cloned()
                            .collect(),
                        ..Clauses::default()
                    };
                    &gated
                }
            },
        };
        let (reqs, guars) = (&c.requires[..], &c.guarantees[..]);
        let spelled = match d.at {
            Some(_) => self.body.spelled(d.name),
            None => prelude::method_surface(d.name),
        };
        let callee = format!("the call to `{spelled}`");
        // A `read` argument that is a structural copy of a name the body never
        // writes is that name's value: what the clause says of the copy it
        // says of the source.
        let body = self.body;
        let arg = |j: usize| match args.get(j)? {
            (a, Capability::Read) => match arg_val(a)? {
                Val::Name(n) => Some(Val::Name(copied_from(body, n).unwrap_or(n))),
                v => Some(v),
            },
            (a, _) => arg_val(a),
        };
        // An argument that is a field of a name, `self.items`, is that part
        // of the name: what the clause says of it it says of the field.
        let operand = |j: usize| match args.get(j)? {
            (Arg::Place(Place::Field(r, f)), _) => match &**r {
                Place::Name(m) => Some(Operand {
                    of: Val::Name(*m),
                    part: Some(f.clone()),
                }),
                _ => None,
            },
            _ => Some(Operand::of(arg(j)?)),
        };
        for (k, s) in c.opaque.iter().filter(|(k, _)| k.is_some()) {
            let o = (s.atom.at(&operand)).map(|o| self.typed(&o, solved));
            if !o.as_ref().is_some_and(|o| st.shows(o)) {
                let says = at_call(&s.says, |word| {
                    let named = || f.params.iter().position(|p| p.name.as_str() == word);
                    let j = (*k).filter(|_| word == "value").or_else(named)?;
                    match arg(j)? {
                        Val::Lit(Lit::Int(i)) => Some(i.to_string()),
                        Val::Lit(Lit::Bool(b)) => Some(b.to_string()),
                        Val::Lit(Lit::Str(t)) => Some(format!("{t:?}")),
                        Val::Lit(_) => None,
                        Val::Name(n) => {
                            let i = &body.names[n.index()];
                            let of = i.path.as_ref().unwrap_or(&i.source);
                            (!of.starts_with('@')).then(|| of.clone())
                        }
                    }
                });
                self.unshown(st, o.as_ref(), line, &says, callee.clone());
            }
        }
        for r in reqs {
            let Some(order) = self.order_of(&r.fact.order, solved) else {
                continue;
            };
            let Some(word) = self.facts.word(&r.fact.word) else {
                continue;
            };
            let want = Held { word, order };
            let Some(a) = args.get(r.param).and_then(|(a, _)| a.root()) else {
                continue;
            };
            if !self.holds(st, a, want) {
                let spelled = spelled.to_string();
                self.refuse_need(st, line, &spelled, a, want);
            } else {
                self.need(st, a, want, line);
            }
        }
        let result = |j: usize| match j {
            0 => n.map(Val::Name),
            j => arg(j - 1),
        };
        // A frame keeps what holds at a key, not at what the call makes of it.
        let taken: Vec<Name> = (args.iter())
            .filter(|(_, cap)| *cap != Capability::Read)
            .filter_map(|(a, _)| a.root())
            .collect();
        let kept = self.framed(st, c, &result, solved, &taken);
        let same = self.same_kept(st, c, &result, solved);
        let result_at = |j: usize| match j {
            0 => n.map(|n| Operand::of(Val::Name(n))),
            j => operand(j - 1),
        };
        let mut told = State::default();
        let passed = match d.at {
            Some((g, _)) if !self.facts.passed.is_empty() => {
                let args: Vec<Bound> = (solved.iter())
                    .map(|(_, t)| vyrn_frontend::types::substitute_bound(t, self.subst))
                    .collect();
                self.facts.passed_at(g, &args)
            }
            _ => &[],
        };
        for carry in c.carries.iter().chain(passed) {
            let Some(from) = carry.from.map(&result_at) else {
                continue;
            };
            let from = self.keyed(&from, solved);
            let to = match &carry.to {
                To::Holds(to) => match to.map(&result_at) {
                    Some(to) => Some(self.keyed(&to, solved)),
                    None => continue,
                },
                To::Element => None,
            };
            // What holds of a name holds of the one it is another name of.
            for from in [st.source_of(&from), Some(from)].into_iter().flatten() {
                match (&to, n) {
                    (Some(to), _) => st.follow(&from, to, &taken, &mut told),
                    (None, Some(n)) if !taken.iter().any(|t| from.atom.reads(*t)) => {
                        add(&mut told.covers, [(from, n)]);
                    }
                    (None, _) => {}
                }
            }
        }
        let written = self.wrote(st, args, line);
        st.learn(kept);
        add(&mut st.same, same);
        for (_, s) in c.opaque.iter().filter(|(k, _)| k.is_none()) {
            if let Some(o) = s.atom.at(&result_at) {
                let o = self.typed(&o, solved);
                if let Some((n, x)) = n.and_then(|n| Some((n, same_as(&o, n)?))) {
                    st.copy(x, n);
                    self.give(Given::Copy { to: n, from: x });
                }
                if let Some((m, h)) = self.worded(&o) {
                    st.held.entry(m).or_default().insert(h);
                    self.give(Given::Fact { n: m, held: h });
                }
                st.state(o);
            }
        }
        st.learn(told);
        for (o, key) in &c.each {
            // Of an argument that is another name of `m`, it holds of `m` too.
            let source = |j: usize| match (j, arg(j.wrapping_sub(1))) {
                (1.., Some(Val::Name(n))) => {
                    let m = st.alias.get(&n).copied().unwrap_or(n);
                    Some(Operand::of(Val::Name(m)))
                }
                _ => result_at(j),
            };
            for o in [o.at(&result_at), o.at(&source)].into_iter().flatten() {
                let each = (self.typed(&o, solved), *key);
                if !st.each.contains(&each) {
                    st.each.push(each);
                }
            }
        }
        // The instance takes an unfixed parameter at `Never`; the clause
        // leaves it free.
        let fixed: Vec<(String, Bound)> = (solved.iter())
            .filter(|(p, _)| !f.unfixed(p))
            .cloned()
            .collect();
        for i in &c.implied {
            if let (Some(n), Some((c, _))) = (n, Implied::variant(&i.when)) {
                let each = i.then.iter().filter_map(|s| s.atom.with(&result));
                let atoms: Vec<Opaque> = each.map(|o| self.typed(&o, &fixed)).collect();
                let on = st.variants.entry(n).or_default();
                on.entry(c.to_string()).or_default().extend(atoms);
                continue;
            }
            let side = |ss: &[Stated]| -> Option<Vec<Opaque>> {
                let each = ss
                    .iter()
                    .map(|s| Some(self.typed(&s.atom.with(&result)?, &fixed)));
                each.collect()
            };
            if let (Some(when), Some(then)) = (side(&i.when), side(&i.then)) {
                imply(st, &when, &then);
            }
        }
        // A promise of a written argument is judged once the result clause
        // stated what the call keeps of it.
        written.into_iter().for_each(|r| self.keeps(st, r, line));
        let (Some(n), Some((_, row))) = (n, d.at) else {
            return;
        };
        let at = self.facts.called(row, solved, self.subst);
        let summary = at.map_or(&[][..], |i| &self.told[i][..]);
        for f in guars.iter().map(|Guarantee(f)| f).chain(summary) {
            if let Some(order) = self.order_of(&f.order, solved) {
                let Some(word) = self.facts.word(&f.word) else {
                    continue;
                };
                let h = Held { word, order };
                st.held.entry(n).or_default().insert(h);
                self.give(Given::Fact { n, held: h });
            }
        }
    }

    /// The atoms the frames of a callee whose clauses are `c` keep across its
    /// writes: each held atom of a frame's function over the same arguments
    /// but the key, where its key is a literal other than the call's, or the
    /// callee's result clause states it at the call's key. Both cases of
    /// `j == k` then give it after the call. The call writes the names `taken`,
    /// so nothing holds at a key one of them names. What holds of each element of
    /// an array, or at each key of another atom, is kept so where the callee
    /// keeps every key or states the atom at its own.
    fn framed(
        &self,
        st: &State,
        c: &Clauses,
        result: &dyn Fn(usize) -> Option<Val>,
        solved: &[(String, Bound)],
        taken: &[Name],
    ) -> State {
        let stated: Vec<Opaque> = (c.opaque.iter().filter(|(k, _)| k.is_none()))
            .filter_map(|(_, s)| Some(self.typed(&s.atom.with(result)?, solved)))
            .collect();
        let mut kept = State::default();
        for fr in &c.frames {
            let Some(t) = fr.atom.with(result).map(|t| self.typed(&t, solved)) else {
                continue;
            };
            // Whether the frame keeps `o` at its key, whatever the key is but
            // where `apart`.
            let keeps = |o: &Opaque, apart: &dyn Fn() -> bool| {
                if o.head != t.head
                    || o.args.len() != t.args.len()
                    || taken.iter().any(|n| o.args[fr.key].reads(*n))
                {
                    return false;
                }
                let mut at_k = o.clone();
                at_k.args[fr.key] = t.args[fr.key].clone();
                // std/logic/array-model's `everyKeep`, `frameKeep`, or the callee's clause.
                at_k.args == t.args && (fr.every || apart() || stated.contains(&at_k))
            };
            for o in &st.opaque {
                if keeps(o, &|| distinct(self.body, &o.args[fr.key], &t.args[fr.key])) {
                    kept.opaque.push(o.clone());
                }
            }
            let all = |o: &Opaque, key: usize| key == fr.key && keeps(o, &|| false);
            let held = |of: &[(Opaque, usize)]| -> Vec<(Opaque, usize)> {
                of.iter().filter(|(o, k)| all(o, *k)).cloned().collect()
            };
            add(&mut kept.each, held(&st.each));
            add(&mut kept.seen, held(&st.seen));
            let to = |k: &Keyed| all(&k.atom, k.key);
            let carried = st.carried.iter().filter(|(_, k)| to(k)).cloned();
            add(&mut kept.carried, carried);
        }
        kept
    }

    /// The every-key frames of `st` a call keeps over the argument it
    /// writes: where the callee keeps every key of it too, or keeps each key
    /// but the one it writes, at which the atom held before and its result
    /// clause states it after (std/logic/array-model's `frameSame`, then `sameTrans`).
    fn same_kept(
        &self,
        st: &State,
        c: &Clauses,
        result: &dyn Fn(usize) -> Option<Val>,
        solved: &[(String, Bound)],
    ) -> Vec<(Opaque, usize)> {
        let stated: Vec<Opaque> = (c.opaque.iter().filter(|(k, _)| k.is_none()))
            .filter_map(|(_, s)| Some(self.typed(&s.atom.with(result)?, solved)))
            .collect();
        let mut kept = Vec::new();
        for (o, key) in &st.same {
            for fr in c.frames.iter().filter(|fr| fr.key == *key) {
                let Some(t) = fr.atom.with(result).map(|t| self.typed(&t, solved)) else {
                    continue;
                };
                let mut at = o.clone();
                at.args[*key] = t.args[*key].clone();
                if t.head != o.head || at.args != t.args {
                    continue;
                }
                let both = |neg: bool| {
                    let x = Opaque { neg, ..at.clone() };
                    st.opaque.contains(&x) && stated.contains(&x)
                };
                // std/logic/array-model's `sameTrans` after the callee's frame, or after
                // `frame_same` of it.
                if fr.every || both(false) || both(true) {
                    kept.push((o.clone(), *key));
                }
            }
        }
        kept
    }

    /// What a call does to its `modify` and `consume` arguments: drops their
    /// facts, and forgets a consumed name.
    pub(super) fn writes(&mut self, st: &mut State, args: &[(Arg, Capability)], line: usize) {
        let written = self.wrote(st, args, line);
        written.into_iter().for_each(|r| self.keeps(st, r, line));
    }

    /// [`Judge::writes`] without judging the promises of the names it
    /// modifies, which it answers.
    fn wrote(&mut self, st: &mut State, args: &[(Arg, Capability)], line: usize) -> Vec<Name> {
        let mut written = Vec::new();
        for (a, cap) in args {
            let Some(r) = a.root() else { continue };
            match cap {
                Capability::Read => {}
                Capability::Modify => {
                    st.lose(r, Write::Call, line);
                    written.push(r);
                }
                Capability::Consume => st.kill(r),
            }
        }
        written
    }

    /// Checks the body's result clause at a return of `r`, and keeps the
    /// state where a summary is solved.
    pub(super) fn returns(&mut self, st: &State, r: Name, line: usize) {
        if let (true, Some(rs)) = (self.record, &mut self.returned) {
            rs.push((st.clone(), r));
        }
        let proved = self.proved;
        for Guarantee(f) in self.own.iter().filter(|_| !proved) {
            let Some(order) = self.order_of(&f.order, &[]) else {
                continue;
            };
            let Some(word) = self.facts.word(&f.word) else {
                continue;
            };
            let want = Held { word, order };
            if !self.record {
                continue;
            }
            if self.holds(st, r, want) {
                self.need(st, r, want, line);
                continue;
            }
            let name = self.body.spelled(self.name).to_string();
            let (word, order) = self.said(want);
            let rule = match st.lost.get(&r) {
                Some((w, at)) => {
                    rule!(
                        ResultFactBroken,
                        name,
                        word = DeclName(word),
                        order,
                        write = w.word(),
                        at = *at
                    )
                }
                None => rule!(ResultFactMissing, name, word = DeclName(word), order),
            };
            self.refused.push((line, rule));
        }
    }

    /// Refuses the write on `line` of `n` where it may break a fact the `let`
    /// of `n` promises, and then holds the fact, so a later write is judged
    /// on its own.
    pub(super) fn keeps(&mut self, st: &mut State, n: Name, line: usize) {
        let body = self.body;
        for (_, p) in body.promises.iter().filter(|(m, _)| *m == n) {
            for s in &p.opaque {
                let o = self.typed(&s.atom, &[]);
                if !st.shows(&o) {
                    let name = body.spoken(n);
                    let need = format!("the promise of `{name}` on line {}", p.line);
                    self.unshown(st, Some(&o), line, &s.says, need);
                }
                st.state(o);
            }
            for f in &p.facts {
                let Some(order) = self.order_of(&f.order, &[]) else {
                    continue;
                };
                let Some(word) = self.facts.word(&f.word) else {
                    continue;
                };
                let want = Held { word, order };
                if self.holds(st, n, want) {
                    self.need(st, n, want, line);
                    continue;
                }
                let lost = st.lost.remove(&n);
                st.held.entry(n).or_default().insert(want);
                if !self.record {
                    continue;
                }
                let (name, word) = (body.spoken(n).into_owned(), f.word.0.clone());
                let order = Type::Order(Box::new(self.orders[order].clone()));
                let rule = match lost {
                    Some((w, at)) if body.params.contains(&n) => {
                        let (write, line) = (w.word(), p.line);
                        rule!(
                            ClauseBroken,
                            write,
                            at,
                            name,
                            line,
                            word = DeclName(&word),
                            order
                        )
                    }
                    Some((w, at)) => {
                        let ty = body.names[n.index()].ty.clone();
                        let (write, line) = (w.word(), p.line);
                        rule!(
                            PromiseBroken,
                            write,
                            at,
                            name,
                            line,
                            word = DeclName(&word),
                            order,
                            ty
                        )
                    }
                    None => rule!(PromiseMissing, name, word, order),
                };
                self.refused.push((line, rule));
            }
        }
    }

    /// The type arguments of a call of `f`: `solved`, and where it binds no
    /// parameter of the impl a member comes from, the receiver's type
    /// arguments, which bind the impl's parameters, the last of `f`'s.
    fn receiver_args(
        &self,
        f: &Function,
        solved: &[(String, Bound)],
        args: &[(Arg, Capability)],
    ) -> Vec<(String, Bound)> {
        let mut out = solved.to_vec();
        let recv = match args.first() {
            Some((Arg::Val(Val::Name(n)), _)) => self.place_ty(&Place::Name(*n)),
            Some((Arg::Place(p), _)) => self.place_ty(p),
            _ => None,
        };
        if let Some(Type::App(_, targs)) = &recv {
            let at = f.type_params.len().saturating_sub(targs.len());
            for (p, a) in f.type_params[at..].iter().zip(targs) {
                if let (false, Some(t)) = (out.iter().any(|(q, _)| *q == p.name), a.ty()) {
                    out.push((p.name.clone(), Bound::Type(t.clone())));
                }
            }
        }
        out
    }
}

/// The clause `says` with each name that `arg` gives a text replaced by it: a clause of a
/// parameter as the call that owes it reads.
fn at_call(says: &str, arg: impl Fn(&str) -> Option<String>) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut out, mut rest, mut quoted) = (String::new(), says, false);
    while let Some(c) = rest.chars().next() {
        let len = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (piece, after) = rest.split_at(if len == 0 { c.len_utf8() } else { len });
        quoted ^= piece == "\"";
        let whole = quoted || out.ends_with('.') || after.starts_with('(');
        match arg(piece).filter(|_| !whole) {
            Some(text) => out.push_str(&text),
            None => out.push_str(piece),
        }
        rest = after;
    }
    out
}
