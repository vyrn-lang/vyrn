//! The laws impls and protocols give a proof: what a bound grants, and how a type's arithmetic is found.

use super::*;

impl<'a> Elab<'a> {
    /// Proves `t` and adds it to the logic, or answers its refusal at its
    /// name. Where `traced`, appends the goals at its tactics and arms to
    /// `goals`.
    pub(super) fn judge(
        &mut self,
        t: &ast::Theorem,
        traced: bool,
        goals: &mut Vec<TacticGoals>,
    ) -> Option<Diagnostic> {
        // A proof the protocol gives has its tactics in the protocol's source.
        let traced = traced && t.given_by.is_none();
        let mut seen = Vec::new();
        let proved = self.theorem(t, traced.then_some(&mut seen));
        if traced {
            goals.extend(self.goals(t, &seen));
        }
        let why = match proved.err()? {
            Fail::Elab(why) => why,
            Fail::Open(u) => self.unsolved(u),
        };
        let rule = vyrn_frontend::rule!(TheoremUnproved, name = t.name, why);
        // An impl's proof is written by its own name, `reflexive` of
        // `Point.reflexive`.
        let written = match t.of {
            Some(_) => t.name.rsplit('.').next().unwrap_or_default(),
            None => t.name.as_str(),
        };
        let end = t.col + written.len();
        Some(Diagnostic::refusal(t.line, t.col, "check", rule).at(t.col, end))
    }

    pub(super) fn s(&mut self) -> Session<'_> {
        self.env.session_in(&self.lctx)
    }

    pub(super) fn local(&mut self, ty: ExprId) -> ExprId {
        let x = self.s().local(ty);
        self.lctx.push(ty);
        x
    }

    /// The protocols the type parameter `tp`'s bounds grant, each after the
    /// ones it requires. A bound that fixes an associated type grants none: a
    /// law reads each one as the type itself ([`Scope::of`]).
    pub(super) fn granting(&self, bounds: &ast::Bounds, tp: &str) -> Vec<&'a ast::ProtocolDecl> {
        fn go<'a>(e: &Elab<'a>, name: &str, out: &mut Vec<&'a ast::ProtocolDecl>, fuel: usize) {
            let program = e.program;
            let found = (program.protocols.iter())
                .chain(vyrn_frontend::prelude::protocols(&program.protocols))
                .find(|p| p.name == name);
            let (Some(p), Some(fuel)) = (found, fuel.checked_sub(1)) else {
                return;
            };
            if out.iter().any(|q| q.name == p.name) {
                return;
            }
            p.requires.iter().for_each(|r| go(e, r, out, fuel));
            out.push(p);
        }
        let mut out = Vec::new();
        let bounds = bounds.get(tp).into_iter().flatten();
        for b in bounds.filter(|b| b.fixes.is_empty()) {
            go(
                self,
                &b.protocol,
                &mut out,
                self.program.protocols.len() + 64,
            );
        }
        out
    }

    /// The type of the member `sig` of `p` on the type `me`, whose associated
    /// types are `me` itself.
    fn member_type(
        &mut self,
        p: &ast::ProtocolDecl,
        sig: &ast::MethodSig,
        me: ExprId,
    ) -> Res<ExprId> {
        if !sig.type_params.is_empty() {
            return Err(format!("`{}` takes type parameters", sig.name));
        }
        let scope = Scope::of(p, me);
        let mut xs = Vec::new();
        if sig.recv.is_some() {
            xs.push(self.local(me));
        }
        for t in &sig.params {
            let t = self.ty(t, &scope)?;
            xs.push(self.local(t));
        }
        let ret = self.ty(&sig.ret, &scope)?;
        Ok(self.s().bind(true, &xs, ret))
    }

    /// The theorem `t` of the protocol `p`, stated of the type `me`.
    fn law(&mut self, p: &ast::ProtocolDecl, t: &ast::Theorem, me: ExprId) -> Res<ExprId> {
        let mut scope = Scope::of(p, me);
        let mut xs = Vec::new();
        for q in &t.params {
            let ty = self.ty(&q.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((q.name.as_str().to_string(), x));
            xs.push(x);
        }
        let claim = self.prop(&t.claim, &scope)?;
        Ok(self.s().bind(true, &xs, claim))
    }

    /// A universe parameter and a local of type `Type u` for each of `tps`,
    /// into `scope`. After the types, a local for each member the bounds
    /// grant, `T.add`, and, if `laws`, one for each theorem they state,
    /// `T.comm`. A bound that grants `Eq` states `LawfulEq`'s two as well: a
    /// claim `a == b` is equality itself, so a theorem over `T: Eq` is one
    /// over the types whose `==` decides it. A caller passes its own type's.
    /// A member or a theorem with no meaning in the logic is left out.
    pub(super) fn open_types(
        &mut self,
        tps: &[ast::TypeParam],
        bounds: &ast::Bounds,
        laws: bool,
        scope: &mut Scope,
    ) -> Res<Opened> {
        let mut o = Opened::default();
        for tp in tps {
            let st = &mut self.env.store;
            let u = st.name(&format!("u_{}", tp.name));
            let l = st.param(u);
            let l = st.succ(l);
            let sort = st.sort(l);
            let x = self.local(sort);
            scope.types.push((tp.name.clone(), x));
            o.levels.push(u);
            o.xs.push(x);
            // Only a theorem's goals name them.
            if laws {
                o.names.push(tp.name.clone());
            }
        }
        if bounds.is_empty() {
            return Ok(o);
        }
        for laws in [false, true].into_iter().filter(|l| laws || !l) {
            for (of, tp) in tps.iter().enumerate() {
                let x = o.xs[of];
                let ps = self.granting(bounds, &tp.name);
                if laws {
                    self.lawful_bound(&ps, &tp.name, of, x, &mut o)?;
                }
                for p in ps {
                    let what: Vec<(&str, Res<ExprId>)> = match laws {
                        false => (p.methods.iter())
                            .map(|m| (m.name.as_str(), self.member_type(p, m, x)))
                            .collect(),
                        true => (p.theorems.iter())
                            .map(|t| {
                                let n = self.program.spellings.written(t.name.as_str());
                                (n, self.law(p, t, x))
                            })
                            .collect(),
                    };
                    for (m, ty) in what {
                        let Ok(ty) = ty else { continue };
                        let y = self.local(ty);
                        self.granted.entry(x).or_default().push((m.to_string(), y));
                        let path = self.protocol_path(p);
                        o.given.push(vyrn_prove::Given {
                            at: o.xs.len(),
                            of,
                            protocol: self.env.store.name(&path),
                            member: self.env.store.name(m),
                        });
                        o.names.push(format!("{}.{m}", tp.name));
                        o.xs.push(y);
                    }
                }
            }
        }
        Ok(o)
    }

    /// Adds to `o` what [`Elab::open_types`] states of `T: Eq`'s `==` on the
    /// type parameter `x`, its `of`th, where the bounds grant `Eq` and none
    /// of them states it itself.
    fn lawful_bound(
        &mut self,
        ps: &[&ast::ProtocolDecl],
        tp: &str,
        of: usize,
        x: ExprId,
        o: &mut Opened,
    ) -> Res<()> {
        let stated = |p: &&&ast::ProtocolDecl| self.protocol_path(p) == vyrn_logic::LAWFUL_EQ;
        let Some(f) = self.granted(x, Role::Eq.member(0)) else {
            return Ok(());
        };
        if !ps.iter().any(|p| p.name == Role::Eq.name()) || ps.iter().any(|p| stated(&p)) {
            return Ok(());
        }
        let (a, b) = (self.local(x), self.local(x));
        let same = self.env.store.apps(f, &[a, a]);
        let same = self.is_bool(same, true);
        let reflexive = self.s().bind(true, &[a], same);
        let level = self.universe(x)?;
        let eq = self.env.eq();
        let st = &mut self.env.store;
        let eq = st.cnst(eq, &[level]);
        let equal = st.apps(eq, &[x, a, b]);
        let found = st.apps(f, &[a, b]);
        let found = self.is_bool(found, true);
        let sound = self.env.store.pi(found, equal);
        let sound = self.s().bind(true, &[a, b], sound);
        for (m, ty) in vyrn_logic::LAWS.into_iter().zip([reflexive, sound]) {
            let y = self.local(ty);
            self.granted.entry(x).or_default().push((m.into(), y));
            o.given.push(vyrn_prove::Given {
                at: o.xs.len(),
                of,
                protocol: self.env.store.name(vyrn_logic::LAWFUL_EQ),
                member: self.env.store.name(m),
            });
            o.names.push(format!("{tp}.{m}"));
            o.xs.push(y);
        }
        Ok(())
    }

    /// The member `m` a type parameter's bound gives `ty`, where `ty` is one.
    pub(super) fn granted(&self, ty: ExprId, m: &str) -> Option<ExprId> {
        let given = self.granted.get(&ty)?;
        (given.iter().rev().find(|g| g.0 == m)).map(|g| g.1)
    }

    /// The kernel path of the protocol `p`: its module's and its written name,
    /// or its name alone for one every program has.
    pub(super) fn protocol_path(&self, p: &ast::ProtocolDecl) -> String {
        let name = self.program.spellings.written(&p.name);
        match self.program.protocols.iter().any(|q| std::ptr::eq(p, q)) {
            true => format!("{}.{name}", self.module_path(&p.module)),
            false => name.to_string(),
        }
    }

    /// Readies `ring` and `omega`: what std/logic/arithmetic's theorems take, and what
    /// each type that implements its protocols gives them, the program's own
    /// where it imports std/logic/arithmetic.
    pub(super) fn arithmetic(&mut self) {
        let arith = vyrn_logic::ARITH;
        let own = &*self.root == arith;
        if self.counted < self.types.len() && !own {
            self.counted = self.types.len();
            let named = |ty| self.types.contains_key(&ty);
            (self.dicts.read(LAWS, &mut self.env.store, named))
                .expect("prove.laws holds what vyrn_prove::Dicts wrote");
        }
        // std/logic/arithmetic's own proofs use the tactics once it has proved what they
        // apply.
        for name in vyrn_prove::APPLIED.iter().filter(|_| own) {
            self.cited(name);
        }
        let program = self.program;
        for p in &program.protocols {
            let path = self.protocol_path(p);
            if path.strip_prefix(arith).is_some_and(|n| n.starts_with('.')) {
                let mut bounds = ast::Bounds::default();
                bounds.insert("T".to_string(), vec![ast::Bounded::plain(p.name.as_str())]);
                let ps = self.granting(&bounds, "T");
                self.provide(&ps);
            }
        }
    }

    /// Gives the prover each type that implements a protocol of `ps`
    /// what a theorem under them takes: its members and its proofs of the
    /// protocol's theorems. A type that proves one of them now is left out.
    pub(super) fn provide(&mut self, ps: &[&'a ast::ProtocolDecl]) {
        let program = self.program;
        for b in program.impls.iter() {
            if !ps.iter().any(|p| p.name == b.protocol) || !b.type_params.is_empty() {
                continue;
            }
            let at = std::ptr::from_ref(b);
            let Some(key) = vyrn_frontend::types::owner_key(&b.ty).map(|k| k.to_string()) else {
                continue;
            };
            if self.provided.contains(&at) {
                continue;
            }
            // While its own laws are proved, an impl gives none of them.
            self.provided.push(at);
            let mut whole = true;
            let Ok(ty) = self.ty(&b.ty, &Scope::default()) else {
                continue;
            };
            let Some((tn, _)) = self.env.store.head_const(ty) else {
                continue;
            };
            let p = ps
                .iter()
                .find(|p| p.name == b.protocol)
                .expect("found above");
            let path = self.protocol_path(p);
            let path = self.env.store.name(&path);
            for m in &p.methods {
                if let Ok(Some(sig)) = self.member_fn(&key, &m.name) {
                    let (n, _) = self.env.store.head_const(sig.c).expect("a constant");
                    let m = self.env.store.name(&m.name);
                    self.dicts.have.insert((tn, path, m), n);
                }
            }
            let ty = program.spellings.written(&key).to_string();
            let me = self.me.take();
            for law in &p.theorems {
                let law = program.spellings.written(law.name.as_str());
                if let Some(Ok(vyrn_prove::Term::Const(n))) = self.cited(&format!("{ty}.{law}")) {
                    let law = self.env.store.name(law);
                    self.dicts.have.insert((tn, path, law), n);
                } else {
                    whole = false;
                }
            }
            self.me = me;
            if !whole {
                self.provided.retain(|p| *p != at);
            }
        }
    }

    /// Gives the prover the type `tn`'s `==` and its proofs that it is
    /// equality ([`vyrn_logic::LAWFUL_EQ`]), where the program proves them. A
    /// law not proved yet, as while the impl proves it, is given once it is.
    pub(super) fn lawful(&mut self, tn: Name) {
        let st = &mut self.env.store;
        let of = st.name(vyrn_logic::LAWFUL_EQ);
        let laws = vyrn_logic::LAWS.map(|l| st.name(l));
        if self.dicts.have.contains_key(&(tn, of, laws[1])) || self.deciding.contains(&tn) {
            return;
        }
        let Some(key) = self.types.get(&tn).cloned() else {
            return;
        };
        let program = self.program;
        let lawful = (program.protocols.iter())
            .find(|p| self.protocol_path(p) == vyrn_logic::LAWFUL_EQ)
            .map(|p| &p.name);
        let proves = |b: &ast::ImplBlock| {
            Some(&b.protocol) == lawful
                && vyrn_frontend::types::owner_key(&b.ty).as_deref() == Some(key.as_str())
        };
        if !program.impls.iter().any(proves) {
            // The prover's image holds the proofs of the types it names.
            let ring = self
                .env
                .store
                .name(&format!("{}.ringOf", vyrn_logic::ARITH));
            if self.env.get(ring).is_some() {
                (self.dicts.read(LAWS, &mut self.env.store, |ty| ty == tn))
                    .expect("prove.laws holds what vyrn_prove::Dicts wrote");
            }
            return;
        }
        self.deciding.push(tn);
        let me = self.me.take();
        let found = vyrn_logic::LAWS.map(|l| {
            let ty = self.program.spellings.written(&key).to_string();
            match self.cited(&format!("{ty}.{l}")) {
                Some(Ok(vyrn_prove::Term::Const(n))) => Some(n),
                _ => None,
            }
        });
        self.me = me;
        self.deciding.retain(|d| *d != tn);
        let member = Role::Eq.member(0);
        let (Ok(Some(eq)), [Some(refl), Some(sound)]) = (self.member_sig(&key, member), found)
        else {
            return;
        };
        let (eq, _) = self.env.store.head_const(eq.c).expect("a constant");
        let st = &mut self.env.store;
        let (eq_of, member) = (st.name(Role::Eq.name()), st.name(member));
        let have = &mut self.dicts.have;
        have.insert((tn, eq_of, member), eq);
        have.insert((tn, of, laws[0]), refl);
        have.insert((tn, of, laws[1]), sound);
    }

    /// How many of the parameters past `heads` the rules of the proposition
    /// `open` hold fixed: those up to the last one a claim names. Every claim passes
    /// each on as it is, or the rules give no family over them. The rest are
    /// indices, which each rule sets.
    pub(super) fn held_by_rules(
        &mut self,
        open: ExprId,
        (xs, heads): (&[ExprId], usize),
        written: &[ast::Param],
        claims: &[ExprId],
    ) -> Res<usize> {
        let (mut held, params) = (0, &xs[heads..]);
        for &claim in claims {
            self.env.store.replace(claim, &mut |_, y, _| {
                if let Some(i) = params.iter().position(|&x| x == y) {
                    held = held.max(i + 1);
                }
                None
            });
        }
        let mut moved = None;
        for &claim in claims {
            self.env.store.replace(claim, &mut |st, y, _| {
                let (f, args) = st.spine(y);
                if f == open && args.len() == xs.len() {
                    let mut own = args[heads..].iter().zip(params).take(held);
                    moved = moved.or(own.position(|(a, x)| a != x));
                }
                None
            });
        }
        match moved {
            None => Ok(held),
            Some(i) => Err(format!(
                "a rule names its parameter `{}`, so each rule passes `{}` on as it is",
                written[held - 1].name,
                written[i].name
            )),
        }
    }
}
