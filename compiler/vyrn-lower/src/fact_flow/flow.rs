//! The walk over a body's rows: branches, joins and loops.

use super::*;

impl<'a> Judge<'a> {
    fn join(&self, mut a: State, mut b: State) -> State {
        if a.dead {
            return b;
        }
        if b.dead {
            return a;
        }
        match (a.void, b.void) {
            (true, false) => a.atoms_of(&b),
            (false, true) => b.atoms_of(&a),
            _ => {}
        }
        let mut held: BTreeMap<Name, BTreeSet<Held>> = BTreeMap::new();
        for n in a.held.keys().chain(b.held.keys()) {
            let mine = |x: &State, y: &State| -> Vec<Held> {
                (x.held.get(n).into_iter().flatten())
                    .filter(|h| self.holds(y, *n, **h))
                    .copied()
                    .collect()
            };
            let keep: BTreeSet<Held> = mine(&a, &b).into_iter().chain(mine(&b, &a)).collect();
            if !keep.is_empty() {
                held.insert(*n, keep);
            }
        }
        let atoms = (a.atoms.iter().chain(&b.atoms))
            .filter(|x| a.proves(**x) && b.proves(**x))
            .copied()
            .collect();
        let mut lost = a.lost.clone();
        for (n, l) in &b.lost {
            lost.entry(*n).or_insert(*l);
        }
        let mut out = State {
            dead: false,
            held,
            empty: a.empty.intersection(&b.empty).copied().collect(),
            single: a.single.intersection(&b.single).copied().collect(),
            full: a.full.intersection(&b.full).copied().collect(),
            atoms,
            conds: (a.conds.iter())
                .filter(|(n, c)| b.conds.get(n) == Some(c))
                .map(|(n, c)| (*n, c.clone()))
                .collect(),
            nots: (a.nots.iter())
                .filter(|(n, c)| b.nots.get(n) == Some(c))
                .map(|(n, c)| (*n, *c))
                .collect(),
            tells: BTreeMap::new(),
            bools: (a.bools.iter())
                .filter(|(n, x)| b.bools.get(n) == Some(x))
                .map(|(n, x)| (*n, *x))
                .collect(),
            taken: (a.taken.iter())
                .filter(|(n, x)| b.taken.get(n) == Some(x))
                .map(|(n, x)| (*n, *x))
                .collect(),
            lost,
            opaque: (a.opaque.iter())
                .filter(|o| b.opaque.contains(o))
                .cloned()
                .collect(),
            same: (a.same.iter())
                .filter(|o| b.same.contains(o))
                .cloned()
                .collect(),
            each: (a.each.iter())
                .filter(|o| b.each.contains(o))
                .cloned()
                .collect(),
            alias: (a.alias.iter())
                .filter(|(n, m)| b.alias.get(n) == Some(m))
                .map(|(n, m)| (*n, *m))
                .collect(),
            entry: a.entry.intersection(&b.entry).copied().collect(),
            covers: both(&a.covers, &b.covers),
            seen: both(&a.seen, &b.seen),
            carried: both(&a.carried, &b.carried),
            void: a.void && b.void,
            broken: (a.broken.iter())
                .chain(
                    b.broken
                        .iter()
                        .filter(|(o, _, _)| !a.broken.iter().any(|x| x.0 == *o)),
                )
                .cloned()
                .collect(),
            said: (a.said.iter())
                .filter(|(n, c)| b.said.get(n) == Some(c))
                .map(|(n, c)| (*n, c.clone()))
                .collect(),
            variants: (a.variants.iter())
                .filter(|(n, c)| b.variants.get(n) == Some(c))
                .map(|(n, c)| (*n, c.clone()))
                .collect(),
        };
        self.told(&a, &b, &mut out);
        out
    }

    /// Adds to `out`, the join of `a` and `b`, what each answer of a Bool
    /// gives. `x && y` binds a name to `y` on one side and to `false` on the
    /// other, so its truth means the first side ran: it gives what held there
    /// and what `y`'s truth gives. `||` is the same of `true` and falsehood.
    fn told(&self, a: &State, b: &State, out: &mut State) {
        let names: BTreeSet<Name> = (a.bools.keys().chain(b.bools.keys()))
            .chain(a.tells.keys().map(|(c, _)| c))
            .filter(|c| !out.bools.contains_key(c))
            .copied()
            .collect();
        for c in names {
            // Where the names of `!` lead, with the answer there.
            let at = |s: &State, mut b: bool| {
                let mut c = c;
                while let Some(of) = s.nots.get(&c) {
                    (c, b) = (*of, !b);
                }
                (c, b)
            };
            let never = |s: &State, v: bool| s.bools.get(&c) == Some(&!v);
            let short = [a, b].iter().any(|s| s.bools.contains_key(&c));
            let mut conds: [Vec<Atom>; 2] = Default::default();
            let mut said: [Vec<Opaque>; 2] = Default::default();
            for v in [true, false] {
                let facts = |s: &State| -> BTreeSet<(Name, Held)> {
                    let held = s
                        .held
                        .iter()
                        .flat_map(|(n, hs)| hs.iter().map(|h| (*n, *h)));
                    let told = s.tells.get(&(c, v)).into_iter();
                    let not = s.tells.get(&at(s, v)).into_iter();
                    held.chain(told.chain(not).flatten().copied()).collect()
                };
                let atoms = |s: &State| -> Vec<Atom> {
                    let (of, v) = at(s, v);
                    let given = s.conds.get(&of).into_iter();
                    let given = given.flat_map(|c| &c[usize::from(!v)]);
                    s.atoms.iter().chain(given).copied().collect()
                };
                let opaque = |s: &State| -> Vec<Opaque> {
                    let (of, v) = at(s, v);
                    let given = s.said.get(&of).into_iter();
                    let given = given.flat_map(|c| &c[usize::from(!v)]);
                    s.opaque.iter().chain(given).cloned().collect()
                };
                let (gives, says, holds) = match (never(a, v), never(b, v)) {
                    (true, true) => continue,
                    (true, false) => (facts(b), atoms(b), opaque(b)),
                    (false, true) => (facts(a), atoms(a), opaque(a)),
                    (false, false) => (
                        facts(a).intersection(&facts(b)).copied().collect(),
                        both(&atoms(a), &atoms(b)),
                        both(&opaque(a), &opaque(b)),
                    ),
                };
                let new = |(n, h): &(Name, Held)| !out.held.get(n).is_some_and(|k| k.contains(h));
                let gives: BTreeSet<_> = gives.into_iter().filter(new).collect();
                if !gives.is_empty() {
                    out.tells.insert((c, v), gives);
                }
                if short {
                    let side = usize::from(!v);
                    for x in says {
                        if !out.atoms.contains(&x) && !conds[side].contains(&x) {
                            conds[side].push(x);
                        }
                    }
                    for o in holds {
                        if !out.opaque.contains(&o) && !said[side].contains(&o) {
                            said[side].push(o);
                        }
                    }
                }
            }
            if conds.iter().any(|s| !s.is_empty()) {
                out.conds.insert(c, conds);
            }
            if said.iter().any(|s| !s.is_empty()) {
                out.said.insert(c, said);
            }
        }
    }

    pub(super) fn list(&mut self, mut st: State, ss: &[St]) -> State {
        for s in ss {
            if st.dead {
                break;
            }
            st = self.stmt(st, s);
        }
        st
    }

    /// What row `s` gives, recorded as a step in the recording walk.
    pub(super) fn give(&mut self, g: Given) {
        if self.certify {
            self.given.push(g);
        }
    }

    pub(super) fn need(&mut self, st: &State, n: Name, want: Held, line: usize) {
        if self.certify {
            let st = st.clone();
            self.steps.push(Step::Need { line, st, n, want });
        }
    }

    fn joined(&mut self, ins: Vec<State>, out: &State, line: usize) {
        if self.certify {
            let out = out.clone();
            self.steps.push(Step::Join { line, ins, out });
        }
    }

    fn stmt(&mut self, st: State, s: &St) -> State {
        let line = match s {
            St::Let(n, _) => self.body.names[n.index()].line,
            St::Do { line, .. } | St::Store { line, .. } => *line,
            _ => return self.control(st, s),
        };
        let writes = || crate::factcert::writes(s);
        if let St::Let(n, rhs @ Rhs::Make(Ctor::Map, parts)) = s {
            return self.map_literal(st, *n, rhs, parts, line);
        }
        self.step(st, line, writes, |w, st| w.control(st, s))
    }

    /// `f` from `st`, recorded as one step that writes the names `writes`
    /// answers in the recording walk.
    fn step(
        &mut self,
        st: State,
        line: usize,
        writes: impl FnOnce() -> Vec<Name>,
        f: impl FnOnce(&mut Self, State) -> State,
    ) -> State {
        if !self.certify {
            return f(self, st);
        }
        let pre = st.clone();
        let outer = std::mem::take(&mut self.given);
        let post = f(self, st);
        let given = std::mem::replace(&mut self.given, outer);
        self.steps.push(Step::Row {
            line,
            pre,
            writes: writes(),
            given,
            post: post.clone(),
        });
        post
    }

    /// `let n = [k: v, ..]`, `parts` its keys and values in turn: an empty
    /// value of its type and a store `n[k] = v` for each, in order.
    fn map_literal(&mut self, st: State, n: Name, rhs: &Rhs, parts: &[Val], line: usize) -> State {
        let mut st = self.step(
            st,
            line,
            || vec![n],
            |w, mut st| {
                w.rhs(&mut st, Some(n), rhs, line);
                st
            },
        );
        let facts = self.facts;
        let store = match facts.opaque {
            true => facts.place(STORE, &self.body.names[n.index()].ty),
            false => None,
        };
        if let Some((d, solved)) = store {
            for k in parts.iter().step_by(2) {
                let args = [
                    (Arg::Val(Val::Name(n)), Capability::Modify),
                    (Arg::Val(k.clone()), Capability::Read),
                ];
                let store = |w: &mut Self, mut st: State| {
                    w.call(&mut st, d, &args, &solved, None, line);
                    st
                };
                st = self.step(st, line, || vec![n], store);
            }
        }
        self.keeps(&mut st, n, line);
        st
    }

    fn control(&mut self, mut st: State, s: &St) -> State {
        match s {
            St::Let(n, rhs) => {
                let line = self.body.names[n.index()].line;
                self.rhs(&mut st, Some(*n), rhs, line);
                self.keeps(&mut st, *n, line);
                st
            }
            St::Do { rhs, line, .. } => {
                self.rhs(&mut st, None, rhs, *line);
                st
            }
            St::Store {
                place, value, line, ..
            } => {
                match place {
                    Place::Name(x) => {
                        let had = st.held.get(x).is_some_and(|h| !h.is_empty());
                        st.kill(*x);
                        if let Val::Name(t) = value {
                            st.copy(*t, *x);
                            self.give(Given::Copy { to: *x, from: *t });
                        }
                        if let Val::Lit(Lit::Bool(b)) = value {
                            st.bools.insert(*x, *b);
                            self.give(Given::Bool { n: *x, b: *b });
                        }
                        if had && !st.held.contains_key(x) {
                            st.lost.insert(*x, (Write::Store, *line));
                        }
                        self.keeps(&mut st, *x, *line);
                    }
                    p => {
                        if let Some(r) = p.root() {
                            // A store into a map, or into a map a field holds,
                            // calls the map's `atSet`.
                            let stored = match p {
                                Place::Key(m, k) => (self.place_ty(m))
                                    .and_then(|t| self.facts.place(STORE, &t))
                                    .map(|(d, solved)| (d, solved, Arg::Place((**m).clone()), k)),
                                _ => None,
                            };
                            if let Some((d, solved, m, k)) = stored {
                                let args = [
                                    (m, Capability::Modify),
                                    (Arg::Val(k.clone()), Capability::Read),
                                ];
                                self.call(&mut st, d, &args, &solved, None, *line);
                                return st;
                            }
                            st.lose(r, Write::Store, *line);
                            if let Place::Elem(xs, i) = p {
                                if let Place::Name(xs) = &**xs {
                                    st.state(element(*xs, i, value));
                                }
                            }
                            self.keeps(&mut st, r, *line);
                        }
                    }
                }
                st
            }
            St::If {
                cond: Val::Lit(Lit::Bool(b)),
                then,
                els,
                ..
            } => self.list(st, if *b { then } else { els }),
            St::If {
                cond, then, els, ..
            } => {
                // The name whose answer the branch reads, and the answer on
                // its `then` side.
                let on = match cond {
                    Val::Name(c) => {
                        let (mut c, mut b) = (*c, true);
                        while let Some(of) = st.nots.get(&c) {
                            (c, b) = (*of, !b);
                        }
                        Some((c, b))
                    }
                    Val::Lit(_) => None,
                };
                let mut sides = [st.clone(), st];
                if let Some((c, then_is)) = on {
                    let pre = self.certify.then(|| sides[0].clone());
                    let conds = sides[0].conds.get(&c).cloned().unwrap_or_default();
                    let said = sides[0].said.get(&c).cloned().unwrap_or_default();
                    let answers = [then_is, !then_is];
                    let told = answers.map(|b| sides[0].tells.get(&(c, b)).cloned());
                    for ((post, b), told) in sides.iter_mut().zip(answers).zip(told) {
                        post.atoms.extend(&conds[usize::from(!b)]);
                        for o in &said[usize::from(!b)] {
                            post.state(o.clone());
                        }
                        for (xs, h) in told.into_iter().flatten() {
                            post.held.entry(xs).or_default().insert(h);
                        }
                    }
                    if let Some(pre) = pre {
                        for (post, b) in sides.iter().zip(answers) {
                            self.steps.push(Step::Row {
                                line: 0,
                                pre: pre.clone(),
                                writes: Vec::new(),
                                given: vec![Given::Branch { c, b }],
                                post: post.clone(),
                            });
                        }
                    }
                }
                let [t, f] = sides;
                let t = self.list(t, then);
                let f = self.list(f, els);
                let ends = self.certify.then(|| vec![t.clone(), f.clone()]);
                let out = self.join(t, f);
                if let Some(ends) = ends {
                    self.joined(ends, &out, 0);
                }
                out
            }
            St::Switch { on, arms, .. } => {
                let taken = match on {
                    Val::Name(t) => {
                        (st.taken.get(t).copied()).map(|(xs, some, none)| (*t, xs, some, none))
                    }
                    Val::Lit(_) => None,
                };
                let held = match on {
                    Val::Name(t) => st.variants.get(t).cloned(),
                    Val::Lit(_) => None,
                };
                let mut out = State::dead();
                let mut ends = Vec::new();
                for (i, a) in arms.iter().enumerate() {
                    let mut here = st.clone();
                    let mut given = Vec::new();
                    // The rows that bind the binders out of the scrutinee
                    // carry nothing a fact reads.
                    let head = a.reads(on).len();
                    // Whether the arm runs on `Some`, whose tag is `some`;
                    // `None` where the walk cannot tell.
                    let present = |some: u64| {
                        let tried = |tag: bool| {
                            (arms[..i].iter())
                                .any(|e| matches!(e.test, Test::Tag(x) if (x == some) == tag))
                        };
                        match a.test {
                            Test::Tag(x) => Some(x == some),
                            Test::Else if tried(true) => Some(false),
                            Test::Else if tried(false) => Some(true),
                            Test::Else | Test::Holds(_) => None,
                        }
                    };
                    if let (Some(atoms), Val::Name(t)) = (&held, on) {
                        let vs = variants(&self.body.names[t.index()].ty, self.facts.program);
                        let c = vs.as_deref().and_then(|vs| arm_variant(arms, i, vs));
                        if let Some(atoms) = c.and_then(|c| atoms.get(c)) {
                            let bound: Vec<Opaque> =
                                atoms.iter().map(|o| unpaid(o, *t, &a.binds)).collect();
                            here.holds(&bound);
                            here.void |= bound.iter().any(|o| {
                                let not = Opaque {
                                    neg: !o.neg,
                                    ..o.clone()
                                };
                                here.opaque.contains(&not)
                            });
                        }
                    }
                    if let Some((t, xs, some, none)) = taken {
                        match (present(some), a.binds.as_slice()) {
                            (Some(true), [b]) if none => {
                                if self.certify {
                                    given.push(Given::Arm { t, bind: Some(*b) });
                                }
                                here = State::dead()
                            }
                            (Some(true), _) if none => here = State::dead(),
                            (Some(true), [b]) => {
                                if self.certify {
                                    given.push(Given::Arm { t, bind: Some(*b) });
                                }
                                here.rename(Term::Taken(t), Term::Val(*b))
                            }
                            (Some(false), _) => {
                                if self.certify {
                                    given.push(Given::ArmNone { t });
                                }
                                here.empty.insert(xs);
                                here.single.insert(xs);
                            }
                            _ => {}
                        }
                        here.atoms
                            .retain(|x| x.lo != Term::Taken(t) && x.hi != Term::Taken(t));
                    }
                    if self.certify {
                        self.steps.push(Step::Row {
                            line: 0,
                            pre: st.clone(),
                            writes: a.binds.clone(),
                            given,
                            post: here.clone(),
                        });
                    }
                    let end = self.list(here, &a.body[head..]);
                    if self.certify {
                        ends.push(end.clone());
                    }
                    out = self.join(out, end);
                }
                self.joined(ends, &out, 0);
                out
            }
            St::Loop {
                body, invariant, ..
            } => self.lp(st, body, invariant.as_deref()),
            St::Block { body, .. } => self.list(st, body),
            St::Break { .. } => {
                if let Some((_, breaks)) = self.loops.last_mut() {
                    breaks.push(st);
                }
                State::dead()
            }
            St::Continue { .. } => {
                if let Some((conts, _)) = self.loops.last_mut() {
                    conts.push(st);
                }
                State::dead()
            }
            St::Return { value, line, .. } => {
                let r = match value {
                    Some(Val::Name(r)) => Some(*r),
                    _ => None,
                };
                self.ends(&st, r, *line);
                match r {
                    Some(r) => self.returns(&st, r, *line),
                    None => self.unnamed |= !st.dead,
                }
                State::dead()
            }
            St::Trap => State::dead(),
            St::Drop(..) | St::Row { .. } | St::Check(_) => st,
        }
    }

    /// The loop over `body` from `st`: the head is the greatest state that
    /// holds at entry and after every turn, and the exit joins the breaks.
    fn lp(
        &mut self,
        st: State,
        body: &[St],
        inv: Option<&vyrn_frontend::core::check::Invariant>,
    ) -> State {
        let (record, certify) = (self.record, self.certify);
        (self.record, self.certify) = (false, false);
        let mut head = st.clone();
        let mut settled = false;
        // A walk of an array that has every key of an atom as an element: what
        // each turn shows of its element holds of every element after it.
        let walk = (!st.covers.is_empty())
            .then(|| walk_of(self.body, body))
            .flatten()
            .filter(|w| st.covers.iter().any(|(_, xs)| *xs == w.xs));
        if let Some(w) = &walk {
            head.seen.retain(|(o, key)| !w.of(o, *key));
            let back = self.turn(head.clone(), body).0;
            add(&mut head.seen, w.shown(&back));
        }
        for _ in 0..ROUNDS {
            let mut back = self.turn(head.clone(), body).0;
            if let (Some(w), false) = (&walk, back.dead || back.void) {
                let State { seen, opaque, .. } = &mut back;
                seen.retain(|(o, key)| !w.of(o, *key) || opaque.contains(&w.at(o, *key)));
            }
            let next = self.join(head.clone(), back);
            if next == head {
                settled = true;
                break;
            }
            head = next;
        }
        if !settled {
            head = State {
                lost: st.lost.clone(),
                ..State::default()
            };
        }
        (self.record, self.certify) = (record, certify);
        // The head is the greatest state that holds at entry and after every
        // turn, so an invariant holds where the head shows it.
        for s in inv.map_or(&[][..], |i| &i.opaque[..]) {
            let o = self.typed(&s.atom, &[]);
            // A `proof` block shows each rule of a loop of its body.
            if self.proved {
                head.state(o);
                continue;
            }
            if !head.shows(&o) {
                let at = inv.map_or(0, |i| i.line);
                let need = format!("the invariant of the loop on line {at}");
                self.unshown(&head, Some(&o), at, &s.says, need);
            }
        }
        let at = self.certify.then(|| head.clone());
        let (back, breaks) = self.turn(head, body);
        if let Some(head) = at {
            self.joined(vec![st, back], &head, 0);
        }
        let kept = self.certify.then(|| breaks.clone()).unwrap_or_default();
        let mut exit = breaks
            .into_iter()
            .fold(State::dead(), |a, b| self.join(a, b));
        if let Some(w) = walk {
            exit.walked(&w);
        }
        self.joined(kept, &exit, 0);
        exit
    }

    /// One turn of a loop from `head`: the state at the back edge, and the
    /// states its breaks leave.
    fn turn(&mut self, head: State, body: &[St]) -> (State, Vec<State>) {
        self.loops.push((Vec::new(), Vec::new()));
        let end = self.list(head, body);
        let (conts, breaks) = self.loops.pop().expect("pushed above");
        let ins: Vec<State> = match self.certify {
            true => std::iter::once(end.clone())
                .chain(conts.iter().cloned())
                .collect(),
            false => Vec::new(),
        };
        let back = conts.into_iter().fold(end, |a, b| self.join(a, b));
        self.joined(ins, &back, 0);
        (back, breaks)
    }

    fn rhs(&mut self, st: &mut State, n: Option<Name>, rhs: &Rhs, line: usize) {
        if let Some(n) = n {
            st.kill(n);
        }
        match rhs {
            Rhs::Make(Ctor::Array, parts) if parts.is_empty() => {
                if let Some(n) = n {
                    st.empty.insert(n);
                    st.single.insert(n);
                    self.give(Given::Nil(n));
                }
            }
            Rhs::Val(Val::Name(m)) | Rhs::Read(Place::Name(m)) | Rhs::Take(Place::Name(m)) => {
                if let Some(n) = n {
                    st.copy(*m, n);
                    let source = st.alias.get(m).copied().unwrap_or(*m);
                    st.alias.insert(n, source);
                    self.give(Given::Copy { to: n, from: *m });
                }
            }
            // `v = m[k]` calls the member that reads a key.
            Rhs::Read(Place::Key(m, k)) => {
                let (Some(n), Place::Name(m)) = (n, &**m) else {
                    return;
                };
                let facts = self.facts;
                let read = match facts.opaque {
                    true => facts.place(READ, &self.body.names[m.index()].ty),
                    false => None,
                };
                if let Some((d, solved)) = read {
                    let args = [
                        (Arg::Val(Val::Name(*m)), Capability::Read),
                        (Arg::Val(k.clone()), Capability::Read),
                    ];
                    self.call(st, d, &args, &solved, Some(n), line);
                }
            }
            // `k = xs[i]`: what holds of every element of `xs` holds of `k`.
            Rhs::Read(Place::Elem(xs, _)) | Rhs::Take(Place::Elem(xs, _)) => {
                let (Some(n), Place::Name(xs)) = (n, &**xs) else {
                    return;
                };
                let all = one(Val::Name(*xs));
                let more: Vec<Opaque> = (st.each.iter())
                    .filter(|(o, key)| o.args.get(*key) == Some(&Element::Side(all.clone())))
                    .map(|(o, key)| {
                        let mut o = o.clone();
                        o.args[*key] = Element::Side(one(Val::Name(n)));
                        o
                    })
                    .collect();
                more.into_iter().for_each(|o| st.state(o));
            }
            Rhs::Prim(Op::Un(UnOp::Not), vs, _) => {
                if let (Some(n), [Val::Name(c)]) = (n, vs.as_slice()) {
                    st.nots.insert(n, *c);
                    self.give(Given::Not { n, of: *c });
                }
            }
            // `n = 3` after `m[3] = v`: what an atom says of the literal it
            // says of `n`.
            Rhs::Val(lit @ Val::Lit(_)) => {
                if let Some(n) = n {
                    if let Val::Lit(Lit::Bool(b)) = lit {
                        st.bools.insert(n, *b);
                        self.give(Given::Bool { n, b: *b });
                    }
                    let lit = Element::Side(one(lit.clone()));
                    let named = Element::Side(one(Val::Name(n)));
                    let more: Vec<Opaque> = (st.opaque.iter())
                        .filter(|o| o.args.contains(&lit))
                        .map(|o| Opaque {
                            args: (o.args.iter())
                                .map(|a| if *a == lit { named.clone() } else { a.clone() })
                                .collect(),
                            ..o.clone()
                        })
                        .collect();
                    more.into_iter().for_each(|o| st.state(o));
                }
            }
            Rhs::Call {
                callee,
                args,
                kind,
                solved,
                ..
            } => match (kind, callee.as_str(), args.as_slice(), n) {
                (Callee::Fn(g), _, _, _) => {
                    match self.facts.fns.declaration(self.facts.program, *g) {
                        // An instance's row holds its type arguments; a call
                        // into a generic body, which no instance judges, its own.
                        Some((d, of)) => {
                            let f = &self.facts.program.functions[d.index()];
                            let at = Some((d.index(), *g));
                            let decl = Decl {
                                f,
                                name: &f.name,
                                at,
                            };
                            let solved = if of.is_empty() { solved } else { of };
                            self.call(st, decl, args, solved, n, line)
                        }
                        None => self.writes(st, args, line),
                    }
                }
                (Callee::Builtin | Callee::Reserved, name, _, Some(t))
                    if !prelude::flows(name).is_empty() =>
                {
                    self.flows(
                        st,
                        prelude::flows(name),
                        args,
                        (t, some_tag(rhs, self.facts.program)),
                        line,
                    )
                }
                (Callee::Builtin | Callee::Reserved, name, _, _) => {
                    match self.facts.intrinsic(name) {
                        Some(decl) => self.call(st, decl, args, solved, n, line),
                        None => self.writes(st, args, line),
                    }
                }
                // `t = C(v)`: what holds of `v` holds of the value `t` holds.
                (Callee::Ctor, _, _, Some(t)) => {
                    let made = variant_of(rhs, self.facts.program).filter(|_| self.facts.opaque);
                    for (k, (a, _)) in made.map_or(&[][..], |(_, held)| held).iter().enumerate() {
                        let Arg::Val(Val::Name(v)) = a else { continue };
                        let of_v: Vec<Opaque> = (st.opaque.iter())
                            .filter(|o| o.reads(*v))
                            .filter_map(|o| paid(o, *v, t, k))
                            .collect();
                        of_v.into_iter().for_each(|o| st.state(o));
                    }
                    self.writes(st, args, line)
                }
                _ => self.writes(st, args, line),
            },
            _ => {}
        }
    }
}
