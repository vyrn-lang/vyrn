//! The facts of the whole program: the orders its clauses name, each function's clauses and the summaries the walks of all bodies settle on.

use super::*;

/// `opaque`, the atoms `f`'s clauses state, with each result atom that calls
/// a function of `f`'s module, whose body is `return e`, replaced by the
/// atoms `e` states of its arguments. Inside a module a predicate's body is
/// visible, so a member shows `holds(self, k)` by what `holds` reads.
fn unfolded(
    f: &Function,
    opaque: &[(Option<usize>, Stated)],
    program: &Program,
    decls: &dyn Decls,
    orders: &vyrn_frontend::order::Names,
) -> Vec<(Option<usize>, Stated)> {
    let body = |g: &Function| match &g.body {
        vyrn_frontend::ast::Body::Written(b) => match &b.stmts[..] {
            [vyrn_frontend::ast::Stmt::Return { value: Some(e), .. }] => Some(e.clone()),
            _ => None,
        },
        _ => None,
    };
    let unfold = |s: &Stated| -> Option<Vec<Stated>> {
        let Head::Call(h, _) = &s.atom.head else {
            return None;
        };
        let arg = |j: usize| match s.atom.args.get(j.checked_sub(1)?)? {
            Element::Side(side) => side.alone().cloned(),
            _ => None,
        };
        // A role's member, `self.has(k)`, is the one the receiver's impl declares.
        let member = prelude::row_role(h).and_then(|role| {
            let recv = arg(1).filter(|a| a.part.is_none())?;
            let Val::Name(n) = recv.of else { return None };
            let ty = &f.params.get(n.index().checked_sub(1)?)?.ty;
            program.impls.method(role.name(), ty, role.member(0), decls)
        });
        let h = member.as_ref().unwrap_or(h);
        let g = (program.functions.iter()).find(|g| g.name.as_str() == h.as_str())?;
        if g.module != f.module || g.ret != Type::Bool {
            return None;
        }
        let params = (g.params.iter())
            .map(|p| vyrn_frontend::ast::Param {
                clause: None,
                effects: None,
                ..p.clone()
            })
            .collect();
        let synth = Function {
            params,
            ret_clause: Some(body(g)?.into()),
            ..g.clone()
        };
        let atoms = opaques(&synth, decls, orders).ok()?;
        // The body's falsehood is one atom's.
        if s.atom.neg && atoms.len() != 1 {
            return None;
        }
        (atoms.into_iter())
            .map(|(k, a)| match k {
                None => {
                    let atom = a.atom.at(&arg)?;
                    Some(Stated {
                        atom: if s.atom.neg { atom.negated() } else { atom },
                        says: s.says.clone(),
                    })
                }
                Some(_) => None,
            })
            .collect()
    };
    let mut out = Vec::new();
    for (k, s) in opaque {
        match (k, k.is_none().then(|| unfold(s)).flatten()) {
            (None, Some(atoms)) if !atoms.is_empty() => {
                out.extend(atoms.into_iter().map(|a| (None, a)))
            }
            _ => out.push((*k, s.clone())),
        }
    }
    out
}

impl<'a> Facts<'a> {
    /// The facts of `program`, whose function table is `fns`, once `_after`
    /// shows the effect judgment ran, with the summary of each private
    /// function of `built` that returns an array. `served` is `Some` where a
    /// judgment memo is armed: it holds the summary the memo kept of each
    /// instance it served, by function and type arguments. `None`, with
    /// nothing allocated, for a program that links no `std/sorting`.
    pub(crate) fn of(
        program: &'a Program,
        fns: &'a Fns,
        decls: &dyn Decls,
        _after: Ran,
        impure: Vec<(String, Effects)>,
        built: &[Built<'_>],
        served: Option<Served>,
    ) -> Option<Self> {
        let orders = &program.orders;
        let stated = |f: &Function| {
            let mut each = (f.params.iter().filter_map(|p| p.clause.as_ref())).chain(&f.ret_clause);
            let says = each.any(|e| vyrn_frontend::core::check::opaque_in(e, orders));
            if orders.is_empty() && !says {
                return None;
            }
            if f.params.iter().all(|p| p.clause.is_none()) && f.ret_clause.is_none() {
                return None;
            }
            // A clause the checker refused states nothing.
            let opaque = match says {
                true => opaques(f, decls, orders).unwrap_or_default(),
                false => Vec::new(),
            };
            let c = Clauses {
                requires: requirements(f, decls, orders).unwrap_or_default(),
                guarantees: guarantees(f, decls, orders).unwrap_or_default(),
                own: unfolded(f, &opaque, program, decls, orders),
                opaque,
                implied: match says {
                    true => implications(f, decls, orders).unwrap_or_default(),
                    false => Vec::new(),
                },
                frames: frames(f, decls, orders).unwrap_or_default(),
                each: match says {
                    true => (Ensures::bounded(f, decls, orders).iter())
                        .filter_map(|q| q.each())
                        .collect(),
                    false => Vec::new(),
                },
                carries: match says {
                    true => carries(f, decls, orders),
                    false => Vec::new(),
                },
            };
            let states = !c.opaque.is_empty()
                || !c.carries.is_empty()
                || !c.implied.is_empty()
                || !c.frames.is_empty()
                || !c.each.is_empty();
            (!c.requires.is_empty() || !c.guarantees.is_empty() || states).then_some(c)
        };
        let clauses: QuickMap<usize, Clauses> = (program.functions.iter().enumerate())
            .filter_map(|(i, f)| Some((i, stated(f)?)))
            .collect();
        // A program no link bound has the prelude's intrinsics, which state
        // no clause, so it reads none.
        let mut intrinsic: QuickMap<String, Clauses> = (program.intrinsics.iter().flatten())
            .filter_map(|f| stated(f).map(|c| (f.name.to_string(), c)))
            .collect();
        if orders.is_empty()
            && clauses.is_empty()
            && intrinsic.is_empty()
            && !built.iter().any(|b| states(b.body) || quantifies(b.body))
        {
            return None;
        }
        let before = orders.name(Known::Before);
        let before = (program.functions.iter()).position(|f| Some(f.name.as_str()) == before);
        let mut named = Vec::new();
        for c in clauses.values().chain(intrinsic.values()) {
            c.opaque.iter().for_each(|(_, s)| called(s, &mut named));
            let implied = c.implied.iter().flat_map(|i| i.when.iter().chain(&i.then));
            implied.for_each(|s| called(s, &mut named));
            c.each.iter().for_each(|(o, _)| head(o, &mut named));
            for c in &c.carries {
                head(&c.from.atom, &mut named);
                if let To::Holds(k) = &c.to {
                    head(&k.atom, &mut named);
                }
            }
        }
        built.iter().for_each(|b| heads(b.body, &mut named));
        let promised = |b: &Body| b.promises.iter().any(|(_, p)| !p.opaque.is_empty());
        // Only a clause a built body states or calls puts an atom in a
        // walk: a law the program never calls, such as `std/sorting`'s, is
        // read by [`Laws`] alone.
        let mut reached: QuickSet<usize> = (built.iter())
            .filter_map(|b| Some(b.decl?.index()))
            .collect();
        for b in built {
            each_call_in(b.body, &mut |g, _| {
                if let Some((d, _)) = fns.declaration(program, g) {
                    reached.insert(d.index());
                }
            });
        }
        let states = |c: &Clauses| {
            !c.opaque.is_empty()
                || !c.implied.is_empty()
                || !c.each.is_empty()
                || !c.carries.is_empty()
        };
        let opaque = (clauses.iter()).any(|(i, c)| reached.contains(i) && states(c))
            || intrinsic.values().any(states)
            || built.iter().any(|b| promised(b.body));
        // Only an opaque atom reads what a store states, so a program with
        // none parses no std/types/builtins, and one that calls no member with a
        // clause parses no home.
        if opaque {
            let mut called: QuickSet<&str> = QuickSet::default();
            built.iter().for_each(|b| members_in(b.body, &mut called));
            // A row with a flow is judged by it ([`Judge::flows`]).
            let read = |m: &&prelude::Method| {
                called.contains(m.internal()) && prelude::flows(m.internal()).is_empty()
            };
            for m in prelude::METHODS.iter().filter(read) {
                let f = prelude::method_decl(m.internal()).filter(|f| f.ret_clause.is_some());
                if let Some(c) = f.and_then(stated) {
                    intrinsic.insert(m.internal().to_string(), c);
                }
            }
            for role in [READ, STORE] {
                let of = (prelude::BUILT_IN.iter()).filter(|(p, _)| *p == role.name());
                for (_, key) in of {
                    let f = prelude::built_in_member(role.name(), key, role.member(0));
                    if let Some(c) = f.and_then(stated) {
                        intrinsic.insert(place_name(role, key), c);
                    }
                }
            }
        }
        let mut keyed: Vec<(String, Keyed)> = Vec::new();
        let mut take = |f: &Function, c: &Clauses| {
            let sides = |c: &'_ Carry| match &c.to {
                To::Holds(to) => vec![c.from.clone(), to.clone()],
                To::Element => vec![c.from.clone()],
            };
            for from in c.carries.iter().flat_map(sides) {
                let Some([n]) = from
                    .names()
                    .as_deref()
                    .map(|ns| <[Name; 1]>::try_from(ns).ok())
                    .flatten()
                else {
                    continue;
                };
                let ty = match n.index() {
                    0 => Some(&f.ret),
                    i => f.params.get(i - 1).map(|p| &p.ty),
                };
                let key = ty.and_then(vyrn_frontend::types::home_key);
                let from = from.map(&|_| Some(Operand::of(Val::Name(Name(0)))));
                if let (Some(key), Some(from)) = (key, from) {
                    add(&mut keyed, [(key.to_string(), from)]);
                }
            }
        };
        for (i, c) in &clauses {
            take(&program.functions[*i], c);
        }
        for (name, c) in intrinsic.iter().filter(|(_, c)| !c.carries.is_empty()) {
            let linked = program.intrinsics.iter().flatten();
            let mut of = linked.filter(|f| f.name == *name);
            if let Some(f) = of.next().or_else(|| prelude::method_decl(name)) {
                take(f, c);
            }
        }
        let laws = Laws::of(program, &|i| clauses.get(&i).map(|c| c.implied.clone()));
        let mut facts = Facts {
            laws,
            program,
            clauses,
            intrinsic,
            before,
            named,
            impure,
            fns,
            at: QuickMap::default(),
            summaries: Vec::new(),
            passed: QuickMap::default(),
            keyed,
            opaque,
            cert: Default::default(),
            decls: Default::default(),
        };
        if facts.opaque {
            facts.passes(built, served.as_deref().unwrap_or_default());
        }
        facts.summarize(built, served, decls);
        Some(facts)
    }

    /// The index of the word `w` in the laws' words.
    pub(super) fn word(&self, w: &Word) -> Option<usize> {
        self.laws.words.iter().position(|x| *x == w.0)
    }

    /// The summary of `b`, for the judgment memo; empty for a body with
    /// none.
    pub(crate) fn summary(&self, b: &Built<'_>) -> (Vec<Fact>, Vec<Carry>) {
        let Some(d) = b.decl else {
            return Default::default();
        };
        let facts = self.instance(d.index(), &self.args(d, b.subst));
        let facts = facts.map(|i| self.summaries[i].clone()).unwrap_or_default();
        (facts, self.carries(b).to_vec())
    }

    /// [`Facts::passed_at`] of the instance `b`.
    pub(crate) fn carries(&self, b: &Built<'_>) -> &[Carry] {
        let at = |d: FnId| self.passed_at(d.index(), &self.args(d, b.subst));
        b.decl.map_or(&[], at)
    }

    /// The atoms [`Facts::keyed`] has of a value of type `ty`.
    pub(super) fn atoms_of(&self, ty: &Type) -> impl Iterator<Item = &Keyed> {
        let key = vyrn_frontend::types::home_key(ty);
        (self.keyed.iter())
            .filter(move |(k, _)| key.as_deref() == Some(k))
            .map(|(_, k)| k)
    }

    /// What the body of the instance of `program.functions[d]` at `args`
    /// shows its result has at each key where an argument has it, where the
    /// function states no clause of that kind.
    pub(super) fn passed_at(&self, d: usize, args: &[Bound]) -> &[Carry] {
        let rows = self.passed.get(&d).into_iter().flatten();
        let mut of = rows.filter(|(a, _)| a == args);
        of.next().map_or(&[], |(_, cs)| cs)
    }

    /// Solves [`Facts::passed`] for the private functions of `built`, beside
    /// the rows `served` fixes. Each starts with none and gains what its walk
    /// shows from its callees' rows, so a recursive one rests on no row of
    /// its own that a shorter call did not show.
    fn passes(&mut self, built: &[Built<'_>], served: &[Row]) {
        for (d, args, (_, carries)) in served.iter().filter(|(_, _, (_, cs))| !cs.is_empty()) {
            let rows = self.passed.entry(d.index()).or_default();
            rows.push((args.clone(), carries.clone()));
        }
        let private = |b: &&Built| {
            let Some(d) = b.decl else { return false };
            let f = &self.program.functions[d.index()];
            let own = self.clauses.get(&d.index());
            !f.exported && !f.is_extern && own.is_none_or(|c| c.carries.is_empty())
        };
        let walked: Vec<&Built> = built.iter().filter(private).collect();
        let substs: Vec<QuickMap<String, Bound>> = (walked.iter())
            .map(|b| b.subst.clone().into_iter().collect())
            .collect();
        // The bodies that may pass a key on: they take and answer a value of a
        // type that has an atom.
        let keeps = |b: &Built, n: Name| {
            let ty = &b.body.names[n.index()].ty;
            self.atoms_of(ty).next().is_some()
        };
        let passes = |b: &Built| {
            let mut rows = vyrn_frontend::core::rows(&b.body.stmts);
            b.body.params.iter().any(|p| keeps(b, *p))
                && rows.any(|(s, _)| matches!(s, St::Return { value: Some(Val::Name(r)), .. } if keeps(b, *r)))
        };
        let mut todo: Vec<usize> = (0..walked.len()).filter(|i| passes(walked[*i])).collect();
        // Per declaration, those that call it.
        let mut callers: QuickMap<usize, Vec<usize>> = QuickMap::default();
        for &i in &todo {
            for (s, _) in vyrn_frontend::core::rows(&walked[i].body.stmts) {
                let St::Let(_, Rhs::Call { kind, .. }) = s else {
                    continue;
                };
                let Callee::Fn(g) = kind else { continue };
                if let Some((d, _)) = self.fns.declaration(self.program, *g) {
                    let at = callers.entry(d.index()).or_default();
                    if at.last() != Some(&i) {
                        at.push(i);
                    }
                }
            }
        }
        todo.reverse();
        while let Some(i) = todo.pop() {
            let (b, subst) = (walked[i], &substs[i]);
            let Some(d) = b.decl else { continue };
            let shown = self.passes_of(b, subst);
            let args = self.args(d, b.subst);
            if shown
                .iter()
                .all(|c| self.passed_at(d.index(), &args).contains(c))
            {
                continue;
            }
            let rows = self.passed.entry(d.index()).or_default();
            match rows.iter_mut().find(|(a, _)| *a == args) {
                Some((_, cs)) => add(cs, shown),
                None => rows.push((args, shown)),
            }
            for &c in callers.get(&d.index()).into_iter().flatten() {
                if !todo.contains(&c) {
                    todo.push(c);
                }
            }
        }
    }

    /// What every return of `b` shows its result has at each key where a
    /// parameter had it at the entry, over the names of a result clause.
    fn passes_of(&self, b: &Built<'_>, subst: &QuickMap<String, Bound>) -> Vec<Carry> {
        let mut j = Judge::new(self, b, b.body, &[], &[], subst, &[]);
        j.returned = Some(Vec::new());
        let entry = j.entry();
        j.record = true;
        j.list(entry, &b.body.stmts);
        if j.unnamed {
            return Vec::new();
        }
        let mut returned = (j.returned.take().unwrap_or_default().into_iter())
            .filter(|(st, _)| !st.dead && !st.void)
            .map(|(st, r)| {
                let param = |n: usize| b.body.params.iter().position(|p| p.index() == n);
                let from = |n: usize| Some(Operand::of(Val::Name(Name(param(n)? as u32 + 1))));
                let to = |n: usize| (n == r.index()).then(|| Operand::of(Val::Name(Name(0))));
                (st.carried.iter())
                    .filter_map(|(f, t)| {
                        Some(Carry {
                            from: f.map(&from)?,
                            to: To::Holds(t.map(&to)?),
                            says: "".into(),
                        })
                    })
                    .collect::<Vec<_>>()
            });
        let first = returned.next().unwrap_or_default();
        returned.fold(first, |a, b| both(&a, &b))
    }

    /// The type arguments of the instance of `program.functions[d]` at
    /// `subst`, in parameter order.
    fn args(&self, d: FnId, subst: &BTreeMap<String, Bound>) -> Vec<Bound> {
        let params = &self.program.functions[d.index()].type_params;
        params
            .iter()
            .filter_map(|p| subst.get(&p.name).cloned())
            .collect()
    }

    /// The index in `summaries` of the instance of `program.functions[d]` at
    /// `args`.
    fn instance(&self, d: usize, args: &[Bound]) -> Option<usize> {
        let rows = self.at.get(&d)?;
        rows.iter().find(|(a, _)| a == args).map(|(_, i)| *i)
    }

    /// The index in `summaries` of the instance a call names: row `g`, whose
    /// type arguments are its own or, for a declaration's row, the call's
    /// `solved` under the caller's `subst`.
    pub(super) fn called(
        &self,
        g: FnId,
        solved: &[(String, Bound)],
        subst: &QuickMap<String, Bound>,
    ) -> Option<usize> {
        let (d, of) = self.fns.declaration(self.program, g)?;
        self.at.get(&d.index())?;
        let args = if of.is_empty() { solved } else { of };
        let args: Vec<Bound> = (args.iter())
            .map(|(_, t)| vyrn_frontend::types::substitute_bound(t, subst))
            .collect();
        self.instance(d.index(), &args)
    }

    /// Solves the summaries of the private functions of `built` that return
    /// an array and state no result fact, beside the rows `served` fixes.
    /// Without a memo, only the summaries a judged body reads are solved;
    /// with one, every summary is, because the memo keeps each for a caller
    /// a later analysis builds again.
    /// A body's candidates are the facts of every order its walk and its
    /// callees' walks meet ([`crate::fixpoint::solve`]); each starts holding
    /// all of them, and [`crate::fixpoint::descend`] drops a candidate a
    /// return of the body does not show.
    fn summarize(&mut self, built: &[Built<'_>], served: Option<Served>, decls: &dyn Decls) {
        let every = served.is_some();
        let served = served.unwrap_or_default();
        let summarized = |b: &&Built| {
            let Some(d) = b.decl else { return false };
            let f = &self.program.functions[d.index()];
            !f.exported
                && !f.is_extern
                && (self.clauses.get(&d.index())).is_none_or(|c| c.guarantees.is_empty())
                && (vyrn_frontend::types::resolve(&f.ret, decls).array_of()).is_some()
        };
        let walked: Vec<&Built> = built.iter().filter(summarized).collect();
        if walked.is_empty() && served.is_empty() {
            return;
        }
        let first = walked.len();
        let decls_args: Vec<(FnId, Vec<Bound>)> = (walked.iter())
            .filter_map(|b| Some((b.decl?, self.args(b.decl?, b.subst))))
            .chain(served.iter().map(|(d, args, _)| (*d, args.clone())))
            .collect();
        for (i, (d, args)) in decls_args.into_iter().enumerate() {
            if self.instance(d.index(), &args).is_none() {
                self.at.entry(d.index()).or_default().push((args, i));
            }
        }
        let substs: Vec<QuickMap<String, Bound>> = (walked.iter())
            .map(|b| b.subst.clone().into_iter().collect())
            .collect();
        // Per walked body, the walked bodies its top frame calls.
        let callees: Vec<Vec<usize>> = (walked.iter().zip(&substs))
            .map(|(b, subst)| {
                let mut out = Vec::new();
                each_call(&b.body.stmts, &mut |g, solved| {
                    let at = self.called(g, solved, subst);
                    out.extend(at.filter(|&j| j < first && !out.contains(&j)));
                });
                out
            })
            .collect();
        let mut callers: Vec<Vec<usize>> = vec![Vec::new(); first];
        for (i, cs) in callees.iter().enumerate() {
            cs.iter().for_each(|&j| callers[j].push(i));
        }
        self.summaries = (walked.iter().map(|_| Vec::new()))
            .chain(served.into_iter().map(|(_, _, (fs, _))| fs))
            .collect();
        // Only a summary a body the judgment walks reads is solved, and the
        // summaries that one reads.
        let mut wanted = vec![every; first];
        let mut todo: Vec<usize> = Vec::new();
        for b in built.iter().filter(|b| self.needs(b)) {
            let subst: QuickMap<String, Bound> = b.subst.clone().into_iter().collect();
            each_call_in(b.body, &mut |g, solved| {
                if let Some(j) = self.called(g, solved, &subst).filter(|&j| j < first) {
                    if !std::mem::replace(&mut wanted[j], true) {
                        todo.push(j);
                    }
                }
            });
        }
        while let Some(i) = todo.pop() {
            for &j in &callees[i] {
                if !std::mem::replace(&mut wanted[j], true) {
                    todo.push(j);
                }
            }
        }
        let this = &*self;
        // A body that calls no function with a fact clause and no `before`
        // meets an order only through its callees.
        let (met, shown): (Vec<Met>, Vec<Vec<Fact>>) = (walked.iter().zip(&substs).enumerate())
            .map(|(i, (b, subst))| match wanted[i] && this.calls(b.body) {
                true => {
                    let (met, shown) = this.shows(b, subst, &this.summaries, None);
                    (Met(met), shown)
                }
                false => (Met(Vec::new()), Vec::new()),
            })
            .unzip();
        let candidates = crate::fixpoint::solve(met, &callees);
        // A body whose callees meet no order is solved by its first walk.
        let open = |i: usize| {
            !candidates[i].0.is_empty() && callees[i].iter().any(|&j| !candidates[j].0.is_empty())
        };
        let start = (shown.into_iter().enumerate())
            .map(|(i, shown)| match open(i) {
                true => (candidates[i].0.iter())
                    .flat_map(|o| (0..this.laws.words.len()).map(|w| fact(&this.laws, w, o)))
                    .collect(),
                false => shown,
            })
            .chain(this.summaries[first..].iter().cloned())
            .collect();
        let solved = crate::fixpoint::descend(
            start,
            (0..first).filter(|&i| open(i)),
            |i| walked[i].body.stmts.len(),
            |i, told| (this.shows(walked[i], &substs[i], told, Some(&candidates[i].0))).1,
            |i, out, values| {
                let old = &values[i];
                if old.iter().all(|f| out.contains(f)) {
                    return Vec::new();
                }
                values[i] = (old.iter()).filter(|f| out.contains(f)).cloned().collect();
                callers[i].clone()
            },
        );
        self.summaries = solved;
    }

    /// Walks `b`'s top frame, its callees summarized as `told` says. Answers
    /// the orders the walk met, and each fact over `orders`, or over the
    /// orders it met where `orders` is `None`, that every return shows.
    fn shows(
        &self,
        b: &Built<'_>,
        subst: &QuickMap<String, Bound>,
        told: &[Vec<Fact>],
        orders: Option<&[Order]>,
    ) -> (Vec<Order>, Vec<Fact>) {
        let mut j = Judge::new(self, b, b.body, &[], &[], subst, told);
        j.returned = Some(Vec::new());
        let entry = j.entry();
        j.list(entry.clone(), &b.body.stmts);
        j.record = true;
        j.list(entry, &b.body.stmts);
        let returned = j.returned.take().unwrap_or_default();
        let met = j.orders.clone();
        let mut out = Vec::new();
        for o in orders.unwrap_or(&met) {
            let order = j.id(o.clone());
            for word in 0..self.laws.words.len() {
                let h = Held { word, order };
                let all = |(st, r): &(State, Name)| j.holds(st, *r, h);
                if !returned.is_empty() && returned.iter().all(all) {
                    out.push(fact(&self.laws, word, o));
                }
            }
        }
        (met, out)
    }

    /// Appends the refusals of `top` and of its lambdas to `out`. `top` is
    /// the instance of `program.functions[decl]` at `subst`, or a body no
    /// function declares where `decl` is `None`. Allocates nothing for a body
    /// that calls no function with a fact clause and no `before`, whose own
    /// result clause states no fact, and whose `let`s promise none.
    pub(crate) fn judge(&self, b: &Built<'_>, out: &mut Vec<Refusal>) {
        let (decl, top) = (b.decl, b.body);
        let none = Clauses::default();
        let c = decl.and_then(|d| self.clauses.get(&d.index()));
        let c = c.unwrap_or(&none);
        if !self.needs(b) {
            return;
        }
        // A proved std function is judged where its module is the root, as
        // its proof is ([`crate::core::std_keys`]).
        let proved_std = decl.is_some_and(|d| !self.program.functions[d.index()].proof.is_empty())
            && (top.file.as_deref())
                .is_some_and(|k| crate::core::std_keys(self.program).contains(k));
        if proved_std {
            return;
        }
        let subst: QuickMap<String, Bound> = b.subst.clone().into_iter().collect();
        let first = out.len();
        for (k, body) in top.frames().into_iter().enumerate() {
            // A lambda's parameters and result are no declaration's.
            let (own, said) = match k {
                0 => (&c.guarantees[..], &c.own[..]),
                _ => (&[][..], &[][..]),
            };
            let mut j = Judge::new(self, b, body, own, said, &subst, &self.summaries);
            // A body with a `proof` block has its result clause proved by
            // `vcgen`, which refuses the body where it cannot.
            let proved = decl.is_some_and(|d| !self.program.functions[d.index()].proof.is_empty());
            j.proved = k == 0 && proved;
            j.implied = if k == 0 && !proved { &c.implied } else { &[] };
            j.frames = if k == 0 { &c.frames } else { &[] };
            j.carries = if k == 0 { &c.carries } else { &[] };
            if k == 0 {
                let line = decl.map_or(0, |d| self.program.functions[d.index()].line);
                j.pure(said, line);
            }
            let entry = j.entry();
            j.list(entry.clone(), &body.stmts);
            j.record = true;
            j.certify = !j.orders.is_empty();
            let end = j.list(entry, &body.stmts);
            if !end.dead {
                let line = decl.map_or(0, |d| self.program.functions[d.index()].line);
                j.ends(&end, None, line);
            }
            if j.refused.is_empty() {
                for (line, why) in self.uncertified(&j.steps, &j.orders, body) {
                    j.refused.push((line, rule!(FactUnproved, why)));
                }
            }
            for (line, r) in j.refused {
                let d = Diagnostic::refusal(line, 0, "check", r).in_file(body.file.clone());
                let seen = |o: &Refusal| {
                    let o = &o.diagnostic;
                    o.file == d.file && o.line == d.line && o.message == d.message
                };
                if !out[first..].iter().any(seen) {
                    out.push(Refusal {
                        diagnostic: d,
                        body: top.name.clone(),
                    });
                }
            }
        }
    }

    /// The steps of `body` over `orders` the logic does not accept, each as
    /// its line and why. A claim is proved once ([`answers::ask`]), so the
    /// logic loads only for one that no stored answer proves.
    fn uncertified(
        &self,
        steps: &[Step],
        orders: &[vyrn_frontend::order::Order],
        body: &Body,
    ) -> Vec<(usize, String)> {
        if steps.iter().all(crate::factcert::settled) {
            return Vec::new();
        }
        let decls = (self.decls).get_or_init(|| vyrn_frontend::types::decl_map(self.program));
        let check = || {
            let mut cert = self.cert.lock().unwrap_or_else(|e| e.into_inner());
            let cert = cert.get_or_insert_with(crate::factcert::Certifier::new);
            cert.check(steps, orders, &self.laws, decls)
        };
        let mut failed = None;
        let claim = crate::factcert::claim(steps, orders, &self.laws, decls);
        let found =
            answers::ask(
                &claim,
                answers::Share::Whole,
                body.file.as_deref(),
                |_| match failed.insert(check()).is_empty() {
                    true => Found::Proved(Vec::new()),
                    false => Found::Open,
                },
            );
        match (found, failed) {
            (Found::Proved(_), _) => Vec::new(),
            (_, Some(failed)) => failed,
            // A stored refusal does not say which step.
            (_, None) => check(),
        }
    }

    /// Whether a frame of `top` calls a function with a fact clause or
    /// `before`.
    fn calls(&self, top: &Body) -> bool {
        let mut found = false;
        each_call_in(top, &mut |g, _| {
            found |= (self.fns.declaration(self.program, g)).is_some_and(|(d, _)| {
                self.clauses.contains_key(&d.index()) || Some(d.index()) == self.before
            });
        });
        found
    }

    /// Whether the judgment of `b` may refuse: it calls a function with a
    /// fact clause or `before`, its result clause states a fact, or a `let`
    /// of it promises one. Only such a body reads a summary.
    fn needs(&self, b: &Built<'_>) -> bool {
        let own = b.decl.and_then(|d| self.clauses.get(&d.index()));
        let said = |c: &Clauses| {
            !c.guarantees.is_empty()
                || !c.opaque.is_empty()
                || !c.implied.is_empty()
                || c.frames.iter().any(|fr| fr.every)
                || !c.carries.is_empty()
        };
        own.is_some_and(said) || self.calls(b.body) || states(b.body) || quantifies(b.body)
    }

    /// The callee a call of the builtin row or `intrinsic fn` `name`
    /// reaches, where its declaration states a clause or a clause's atom
    /// calls it; `None` for any other, whose call only writes.
    pub(super) fn intrinsic<'n>(&self, name: &'n str) -> Option<Decl<'n>>
    where
        'a: 'n,
    {
        if !self.intrinsic.contains_key(name) && !self.named.iter().any(|n| n == name) {
            return None;
        }
        let f = (self
            .program
            .intrinsics
            .iter()
            .flatten()
            .find(|f| f.name == name))
        .or_else(|| prelude::method_decl(name))?;
        Some(Decl { f, name, at: None })
    }

    /// The member a read `m[k]` ([`READ`]) or a store `m[k] = v` ([`STORE`])
    /// of a value of type `ty` calls, where its declaration states a clause.
    pub(super) fn place(
        &self,
        role: prelude::Role,
        ty: &Type,
    ) -> Option<(Decl<'_>, Vec<(String, Bound)>)> {
        let key = vyrn_frontend::types::built_in_key(ty)?;
        let (name, _) = self
            .intrinsic
            .get_key_value(place_name(role, key).as_str())?;
        let f = prelude::built_in_member(role.name(), key, role.member(0))?;
        Some((Decl { f, name, at: None }, receiver_bound(f, ty)))
    }

    /// [`vyrn_frontend::proved::unmet`] over the program.
    pub(super) fn unmet(&self, f: &Function, solved: &[(String, Bound)]) -> Option<(Type, String)> {
        let arg_of = |tp: &str| solved.iter().find(|(p, _)| p == tp).map(|(_, b)| b);
        vyrn_frontend::proved::unmet(self.program, f, &arg_of)
    }

    /// The clauses of `d`; `None` where it states none.
    pub(super) fn stated(&self, d: Decl<'_>) -> Option<&Clauses> {
        match d.at {
            Some((g, _)) => self.clauses.get(&g),
            None => self.intrinsic.get(d.name),
        }
    }
}

/// A callee the walk reads: its declaration, the name its calls and a
/// clause's atoms spell, and, for a function of the program, its index in
/// `program.functions` and the row the call names.
#[derive(Clone, Copy)]
pub(super) struct Decl<'f> {
    pub(super) f: &'f Function,
    pub(super) name: &'f str,
    pub(super) at: Option<(usize, FnId)>,
}

/// Whether a `let` of `b` or of its lambdas promises a fact or an opaque
/// atom, or a loop's invariant states one.
fn states(b: &Body) -> bool {
    let promised =
        |p: &vyrn_frontend::core::check::Promise| !p.facts.is_empty() || !p.opaque.is_empty();
    b.promises.iter().any(|(_, p)| promised(p)) || held(&b.stmts) || b.lambdas.iter().any(states)
}

/// The functions an opaque atom of a clause of `program` or of `bodies`
/// calls, by linked name; empty, with nothing allocated, where no clause
/// states one.
pub(crate) fn predicates<'b>(
    program: &Program,
    decls: &dyn Decls,
    bodies: impl Iterator<Item = &'b Body>,
) -> Vec<String> {
    let mut out = Vec::new();
    for f in &program.functions {
        let mut each = (f.params.iter().filter_map(|p| p.clause.as_ref())).chain(&f.ret_clause);
        if each.any(|e| vyrn_frontend::core::check::opaque_in(e, &program.orders)) {
            let atoms = opaques(f, decls, &program.orders).unwrap_or_default();
            atoms.iter().for_each(|(_, s)| called(s, &mut out));
        }
    }
    bodies.for_each(|b| heads(b, &mut out));
    out
}

/// What a predicate may do: allocate, trap and run without a bound. A clause reads its value,
/// which nothing else may change or observe.
pub(crate) fn pure(e: Effects) -> bool {
    use vyrn_frontend::effects::Effect;
    let may = [Effect::Alloc, Effect::Trap, Effect::Unbounded];
    e.minus(may.into_iter().fold(Effects::PURE, Effects::with))
        .is_pure()
}

/// Adds the function the atom `s` calls to `out`, once.
pub(super) fn called(s: &Stated, out: &mut Vec<String>) {
    head(&s.atom, out);
}

/// [`called`] of the atom itself.
pub(super) fn head(o: &Opaque, out: &mut Vec<String>) {
    if let Head::Call(n, _) = &o.head {
        if !out.contains(n) {
            out.push(n.clone());
        }
    }
}

/// Adds to `out` the functions the opaque atoms of `b`'s promises and loop
/// invariants call, and its lambdas'.
pub(super) fn heads(b: &Body, out: &mut Vec<String>) {
    fn loops(ss: &[St], out: &mut Vec<String>) {
        for s in ss {
            if let St::Loop {
                invariant: Some(i), ..
            } = s
            {
                i.opaque.iter().for_each(|o| called(o, out));
            }
            s.lists().for_each(|l| loops(l, out));
        }
    }
    (b.promises.iter()).for_each(|(_, p)| p.opaque.iter().for_each(|o| called(o, out)));
    loops(&b.stmts, out);
    quantified(b, out);
    b.lambdas.iter().for_each(|l| heads(l, out));
}

/// Whether a quantifier of `b` calls a function.
fn quantifies(b: &Body) -> bool {
    let mut q = Vec::new();
    quantified(b, &mut q);
    !q.is_empty()
}

/// Adds to `out` each function a quantifier of `b`'s result clause or loop
/// invariants calls, and each callee whose clause it assumes, once: `vcgen` reads each as a relation its calls
/// compute, so it may do no more than a predicate.
fn quantified(b: &Body, out: &mut Vec<String>) {
    use vyrn_frontend::core::check::{Arm, Bounded};
    fn arm(t: &Arm, out: &mut Vec<String>) {
        match t {
            Arm::Call(n, _, xs) => {
                if !out.contains(n) {
                    out.push(n.clone());
                }
                xs.iter().for_each(|x| arm(x, out));
            }
            Arm::At(_, i) => i.iter().for_each(|(_, t)| arm(t, out)),
            Arm::Bound | Arm::Of(_) => {}
        }
    }
    let each = |q: &Bounded, out: &mut Vec<String>| {
        for (l, _, r) in &q.atoms {
            l.iter().chain(r).for_each(|(_, t)| arm(t, out));
        }
    };
    b.post.iter().for_each(|q| each(q, out));
    for (s, _) in vyrn_frontend::core::rows(&b.stmts) {
        if let St::Loop {
            invariant: Some(i), ..
        } = s
        {
            i.bounded.iter().for_each(|q| each(q, out));
        }
        // A call whose callee's clause `vcgen` assumes reads it as a value
        // of its arguments alone.
        if let St::Let(
            _,
            Rhs::Call {
                callee,
                kind: Callee::Fn(g),
                ..
            },
        ) = s
        {
            if b.called.iter().any(|(h, _)| h == g) && !out.contains(callee) {
                out.push(callee.clone());
            }
        }
    }
}

/// Whether a loop of `ss`, at any depth, states an opaque invariant.
pub(super) fn held(ss: &[St]) -> bool {
    ss.iter().any(|s| {
        matches!(s, St::Loop { invariant: Some(i), .. } if !i.opaque.is_empty())
            || s.lists().any(|l| held(l))
    })
}

/// The orders a body and its callees meet: a summary's candidates.
struct Met(Vec<Order>);

impl crate::fixpoint::Lattice for Met {
    fn join(&mut self, other: &Met) -> bool {
        let before = self.0.len();
        for o in &other.0 {
            if !self.0.contains(o) {
                self.0.push(o.clone());
            }
        }
        self.0.len() > before
    }
}

/// The word `w` of `laws` at `o`, as a clause states it.
pub(super) fn fact(laws: &Laws, w: usize, o: &Order) -> Fact {
    Fact {
        word: Word(laws.words[w].clone()),
        order: Type::Order(Box::new(o.clone())),
    }
}

/// Adds the callee of each call in `b` of no function of the program.
fn members_in<'b>(b: &'b Body, out: &mut QuickSet<&'b str>) {
    for (s, _) in vyrn_frontend::core::rows(&b.stmts) {
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            continue;
        };
        if let Rhs::Call { callee, kind, .. } = rhs {
            if !matches!(kind, Callee::Fn(_)) {
                out.insert(callee);
            }
        }
    }
    b.lambdas.iter().for_each(|l| members_in(l, out));
}

/// [`each_call`] over every frame of `b`.
fn each_call_in(b: &Body, f: &mut impl FnMut(FnId, &[(String, Bound)])) {
    each_call(&b.stmts, f);
    b.lambdas.iter().for_each(|l| each_call_in(l, f));
}

/// Calls `f` on the row and the solved type arguments of each function a
/// row of `ss` calls, a row under one included.
fn each_call(ss: &[St], f: &mut impl FnMut(FnId, &[(String, Bound)])) {
    for s in ss {
        if let St::Let(
            _,
            Rhs::Call {
                kind: Callee::Fn(g),
                solved,
                ..
            },
        )
        | St::Do {
            rhs:
                Rhs::Call {
                    kind: Callee::Fn(g),
                    solved,
                    ..
                },
            ..
        } = s
        {
            f(*g, solved);
        }
        s.lists().for_each(|l| each_call(l, f));
    }
}
