//! Where a body fails to show a fact its clauses promise, and the sentence that says so.

use super::*;

impl<'a> Judge<'a> {
    /// Refuses a return on `line` of `r`, or of nothing, or the end of a
    /// body that falls off it, where the state does not show an opaque atom
    /// of the body's result clause.
    pub(super) fn ends(&mut self, st: &State, r: Option<Name>, line: usize) {
        let (opaque, body, proved) = (self.opaque, self.body, self.proved);
        let at = |j: usize| match j {
            0 => r.map(Val::Name),
            j => body.params.get(j - 1).map(|n| Val::Name(*n)),
        };
        let gated = self.gated;
        for fr in self.frames.iter().filter(|fr| fr.every && !gated) {
            let o = (fr.atom.with(&at)).map(|o| self.typed(&o, &[]));
            let Some(o) = o else { continue };
            if st.dead || st.same.contains(&(o.clone(), fr.key)) || !self.record {
                continue;
            }
            let state = match &o.args[fr.key] {
                Element::Side(s) => match s.alone() {
                    Some(Operand {
                        of: Val::Name(n), ..
                    }) => body.spoken(*n).to_string(),
                    _ => continue,
                },
                _ => continue,
            };
            let name = body.spelled(self.name).to_string();
            self.refused.push((line, rule!(FrameUnkept, name, state)));
        }
        for c in self.carries.iter().filter(|_| !gated && self.record) {
            let at = |j: usize| at(j).map(Operand::of);
            let To::Holds(to) = &c.to else { continue };
            let (Some(from), Some(to)) = (c.from.map(&at), to.map(&at)) else {
                continue;
            };
            let pair = (self.keyed(&from, &[]), self.keyed(&to, &[]));
            if !(st.dead || st.void || st.carried.contains(&pair)) {
                let name = body.spelled(self.name).to_string();
                let says = c.says.to_string();
                self.refused.push((line, rule!(CarryUnshown, name, says)));
            }
        }
        for (_, s) in (opaque.iter()).filter(|(k, _)| k.is_none() && !gated && !proved) {
            let o = (s.atom.with(&at)).map(|o| self.typed(&o, &[]));
            if let Some((n, want)) = o.as_ref().and_then(|o| self.worded(o)) {
                if self.holds(st, n, want) {
                    if self.record {
                        self.need(st, n, want, line);
                    }
                    continue;
                }
            }
            if !o.as_ref().is_some_and(|o| st.shows(o)) {
                let name = body.spelled(self.name);
                let need = format!("the result clause of `{name}`");
                self.unshown(st, o.as_ref(), line, &s.says, need);
            }
        }
        // An implication holds where each atom of `then` is shown, or is an
        // atom of `when`, which holds wherever the implication is read. A
        // literal `Some(..)` or `None` holds one under the other variant.
        let made = r.and_then(|r| literal(body, r, self.facts.program));
        for i in self.implied.iter().filter(|_| !gated) {
            if let (Some((c, _)), Some(m)) = (Implied::variant(&i.when), made) {
                if c != m {
                    continue;
                }
            }
            let at = |s: &Stated| Some(self.typed(&s.atom.with(&at)?, &[]));
            let when: Vec<Option<Opaque>> = i.when.iter().map(at).collect();
            // Under `value == C(y)` or `value == N`, the facts the variant
            // of `r` holds show `then` too.
            let mut on = None;
            if let (Some((c, _)), Some(r)) = (Implied::variant(&i.when), r) {
                if let Some(atoms) = st.variants.get(&r).and_then(|v| v.get(c)) {
                    let mut here = st.clone();
                    here.holds(atoms);
                    on = Some(here);
                }
            }
            let st = on.as_ref().unwrap_or(st);
            let shown = |s: &Stated| at(s).is_some_and(|o| st.shows(&o) || when.contains(&Some(o)));
            if !i.then.iter().all(shown) {
                let name = body.spelled(self.name);
                self.unshown(
                    st,
                    None,
                    line,
                    &i.says,
                    format!("the result clause of `{name}`"),
                );
            }
        }
    }

    /// Refuses, on `line`, each function that an opaque atom of `opaque` or
    /// of the body's promises and loop invariants calls and that may do more
    /// than allocate and trap.
    pub(super) fn pure(&mut self, opaque: &[(Option<usize>, Stated)], line: usize) {
        let mut named = Vec::new();
        opaque.iter().for_each(|(_, s)| called(s, &mut named));
        heads(self.body, &mut named);
        for n in named {
            let row = self.facts.impure.iter().find(|(m, _)| *m == n);
            if let Some((_, effects)) = row {
                let name = self.body.spelled(&n).to_string();
                let effects = effects.to_string();
                self.refused
                    .push((line, rule!(OpaqueImpure, name, effects)));
            }
        }
    }

    /// Refuses the row on `line`, where `need` needs the opaque atom `says`,
    /// `o` over the body's names, and `st` does not show it. Where a write
    /// on another line dropped `o` ([`State::broken`]), the refusal sits at
    /// that write.
    pub(super) fn unshown(
        &mut self,
        st: &State,
        o: Option<&Opaque>,
        line: usize,
        says: &str,
        need: String,
    ) {
        if !self.record {
            return;
        }
        let broke = o.and_then(|o| st.broken.iter().find(|(b, _, at)| b == o && *at != line));
        let (at, rule) = match broke {
            Some((_, w, at)) => (
                *at,
                rule!(OpaqueBroken, write = w.word(), clause = says, need, line),
            ),
            None => match self.unmet.iter().rev().find(|(at, ..)| *at <= line) {
                Some((at, callee, ty, b)) => (
                    line,
                    rule!(
                        OpaqueUnmet,
                        clause = says,
                        need,
                        callee,
                        at = *at,
                        ty = ty.to_string(),
                        b
                    ),
                ),
                None => (line, rule!(OpaqueUnshown, clause = says, need)),
            },
        };
        self.refused.push((at, rule));
    }

    /// The type of the place `p`, a name or a field below one.
    pub(super) fn place_ty(&self, p: &Place) -> Option<Type> {
        let (at, f) = match p {
            Place::Name(n) => return Some(self.body.names[n.index()].ty.clone()),
            Place::Field(at, f) => (at, f),
            _ => return None,
        };
        let decls = vyrn_frontend::types::decl_map(self.facts.program);
        let of = self.place_ty(at)?;
        let fields = vyrn_frontend::types::record_fields(&of, &decls)?;
        let t = &fields.iter().find(|x| x.name == *f)?.ty;
        Some(vyrn_frontend::types::resolve(t, &decls))
    }

    /// Whether the callee `d` answers `Bool`, so a branch on a call of it
    /// learns an opaque atom.
    pub(super) fn answers(&self, d: Decl<'_>) -> bool {
        let name = prelude::member_row(d.name).unwrap_or(d.name);
        self.facts.named.iter().any(|n| n == name)
            && matches!(d.f.ret, Type::Bool)
            && d.f.params.iter().all(|p| p.capability == Capability::Read)
    }

    /// `n = head(args)`, a call that answers `Bool`: `n`'s truth states the
    /// atom of the call, and its falsehood the atom negated.
    pub(super) fn say(&mut self, st: &mut State, head: Head, args: &[(Arg, Capability)], n: Name) {
        let terms = (args.iter())
            .map(|(a, _)| Some(Element::Side(one(arg_val(a)?))))
            .collect::<Option<Vec<_>>>();
        let Some(args) = terms else { return };
        let o = Opaque {
            neg: false,
            head,
            args,
        };
        let o = self.typed(&o, &[]);
        st.said.insert(n, [vec![o.clone()], vec![o.negated()]]);
    }

    /// Refuses a call to `callee` whose argument `a` does not hold `want`.
    pub(super) fn refuse_need(
        &mut self,
        st: &State,
        line: usize,
        callee: &str,
        a: Name,
        want: Held,
    ) {
        if !self.record {
            return;
        }
        let arg = self.spoken(a);
        let (word, order) = self.said(want);
        let other = (st.held.get(&a).into_iter().flatten()).find(|h| h.word == want.word);
        let rule = match (st.lost.get(&a), other) {
            (Some((w, at)), _) => {
                rule!(
                    FactBroken,
                    callee,
                    arg,
                    word = DeclName(word),
                    order,
                    write = w.word(),
                    at = *at
                )
            }
            (None, Some(h)) => {
                let held = Type::Order(Box::new(self.orders[h.order].clone()));
                rule!(
                    FactOtherOrder,
                    callee,
                    arg,
                    word = DeclName(word),
                    order,
                    held
                )
            }
            (None, None) => rule!(FactMissing, callee, arg, word = DeclName(word), order),
        };
        self.refused.push((line, rule));
    }

    /// The fact `h` as a sentence says it: its word and its order.
    pub(super) fn said(&self, h: Held) -> (&str, Type) {
        let word = self.facts.laws.words[h.word].as_str();
        (word, Type::Order(Box::new(self.orders[h.order].clone())))
    }

    /// `n` as the reader wrote it, quoted, or the line of a temporary.
    fn spoken(&self, n: Name) -> String {
        let s = self.body.spoken(n);
        match self.body.names[n.index()].source.starts_with('@') {
            true => s.into_owned(),
            false => format!("`{s}`"),
        }
    }
}
