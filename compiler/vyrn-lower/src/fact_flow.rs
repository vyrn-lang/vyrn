//! The fact judgment: which arrays are sorted, and by which order, over the
//! core of every body, after the ownership and effect judgments.
//!
//! `core::augment` builds one [`Facts`] once the effect judgment ran, and
//! calls [`Facts::judge`] on each body it built. The judgment writes only
//! refusals. No pass after it reads its state, and the check prover never
//! takes a fact as a premise, so a wrong fact can wrongly accept a program
//! but never moves emitted code.
//!
//! A fact lives on a name: an order predicate `p<O>` of an array, such as
//! `std/order`'s `sorted` and `strict` or one of the program's own. The walk
//! gains and loses facts through the rows. A parameter holds what its clause
//! requires; a move or a store carries the facts of its value; a call's
//! result holds what its callee's result clause guarantees, or a private
//! callee's summary. A builtin's clause may state that its result extends an
//! array by one element, or that it drops an array's last element into the
//! variant it returns ([`Flow`]). The walk reads both by the laws the
//! predicate's module proves ([`crate::laws`]), found by their shape alone:
//! an array of at most one element holds a predicate with a small law; an
//! extension keeps a fact only where an order atom shows the premise of an
//! extend law; a prefix keeps a fact with a prefix law; and an adjacent law
//! orders the element a pop takes against the new last. Any other write drops
//! the facts of the array it writes. Order atoms relate terms, a value, an
//! array's last element or the value a variant holds, and come from
//! `before`'s answers and from those laws. An atom about the last of an
//! array the walk knows empty holds. A loop's head keeps what holds at entry and
//! after every turn (Houdini).
//!
//! A private function's summary is what its body shows of every value it
//! returns: the greatest fixpoint over the call graph from every fact of
//! the orders its walk and its callees' walks meet, lowered by walking each
//! body under its callees' summaries ([`crate::fixpoint::descend`],
//! Houdini). A summary never names a
//! parameter, so a caller assumes no entry fact it did not prove, and an
//! exported function has none: across a module boundary only clauses speak.
//!
//! The same walk carries the opaque atoms of clauses
//! ([`vyrn_frontend::core::check::Opaque`]): a callee's result clause, a
//! parameter's clause at entry, a branch on a call that answers `Bool` and a
//! store `xs[i] = v` state one, and a write of a name it reads drops it. A
//! call, a return, a promised write and a loop head that need one the state
//! does not hold are refused.
//!
//! The walk refuses only where a fact is needed: at a call whose parameter
//! clause requires it, at a return the result clause guarantees it of, and
//! at a write of a binding whose `let` or `modify` parameter clause promises
//! it ([`Body::promises`]): the `let` itself, a store into the binding or a
//! place under it, and a call that modifies it. A binding without a promise loses its facts silently.
//! The sentence names the row that dropped the fact, where one did.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use vyrn_frontend::ast::{
    BinOp, Bound, Capability, EnumVariant, FnId, Function, Program, Type, UnOp,
};
use vyrn_frontend::core::check::{
    carries, frames, guarantees, implications, opaques, requirements, Carry, Ensures, Fact, Flow,
    Frame, Guarantee, Head, Implied, Keyed, Opaque, Operand, Requirement, Side, Stated,
    Term as Element, To, Word,
};
use vyrn_frontend::core::{Arg, Body, Callee, Ctor, Lit, Name, Op, Place, Rhs, St, Test, Val};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::rules::DeclName;

use crate::laws::Laws;

/// The implications a fact may take to reach another ([`Laws::derives`]).
pub(crate) const DEPTH: usize = 3;
use vyrn_frontend::effects::Effects;
use vyrn_frontend::movecheck::Refusal;
use vyrn_frontend::order::{Known, Order};
use vyrn_frontend::prelude;
use vyrn_frontend::rule;
use vyrn_frontend::rules::Rule;
use vyrn_frontend::types::Decls;

use crate::answers::{self, Found};
use crate::effects::Ran;
use crate::factcert::{Given, Step};
use crate::Fns;

/// The fact clauses of one program's functions, its `before` and its
/// private functions' summaries: what the judgment reads at each call and
/// return. The placer builds one before its loop over the built bodies and
/// calls [`Facts::judge`] on each.
pub(crate) struct Facts<'a> {
    program: &'a Program,
    /// Per function with a fact clause or an opaque atom, by its index in
    /// `program.functions`.
    clauses: HashMap<usize, Clauses>,
    /// Per `intrinsic fn` with a fact clause or an opaque atom, by the name
    /// its calls spell, and per built-in type's `atSet` with one, by its
    /// type's key ([`Facts::store`]).
    intrinsic: HashMap<String, Clauses>,
    before: Option<usize>,
    /// The functions an opaque atom of some clause calls, by linked name: a
    /// branch on a call of one learns the atom.
    named: Vec<String>,
    /// Each function a clause calls whose effect row is not [`pure`], with
    /// the row, as the effect judgment found it.
    impure: Vec<(String, Effects)>,
    fns: &'a Fns,
    /// Per summarized function, by its index in `program.functions`, each
    /// instance's type arguments in parameter order and its index in
    /// `summaries`.
    at: HashMap<usize, Vec<(Vec<Bound>, usize)>>,
    /// What each summarized row's result holds.
    summaries: Vec<Vec<Fact>>,
    /// Per function, the type arguments of each instance and what
    /// [`Facts::passed_at`] answers of it.
    passed: HashMap<usize, Vec<(Vec<Bound>, Vec<Carry>)>>,
    /// The atoms a clause carries from an argument, over the argument as name
    /// 0, by the type of the parameter that takes it.
    keyed: Vec<(String, Keyed)>,
    /// Whether a clause or a promise states an opaque atom. Where none does,
    /// no row reads one, so a builtin's flow and a `Some` state none: in
    /// `examples/knucleotide.vyrn` they cost 5% of its placer's allocations.
    opaque: bool,
    /// The logic that checks the walk's steps, made at the first body whose
    /// answer nothing stored.
    cert: std::sync::Mutex<Option<crate::factcert::Certifier>>,
    /// The program's type declarations, made at the first body with a step.
    decls: std::sync::OnceLock<HashMap<String, vyrn_frontend::ast::TypeDecl>>,
    /// The laws the walk reads by shape.
    laws: Laws,
}

/// What a function's clauses state that the judgment reads: the parameters'
/// facts, the result's, and the opaque atoms ([`opaques`]).
#[derive(Default, Clone)]
struct Clauses {
    requires: Vec<Requirement>,
    guarantees: Vec<Guarantee>,
    opaque: Vec<(Option<usize>, Stated)>,
    /// `opaque` as its own body shows it: a result atom that calls a
    /// predicate of the same module, whose body returns one clause, is that
    /// clause ([`unfolded`]). A caller in another module reads `opaque`.
    own: Vec<(Option<usize>, Stated)>,
    implied: Vec<Implied>,
    frames: Vec<Frame>,
    /// What the result clause states of every element of the result
    /// ([`Bounded::each`](vyrn_frontend::core::check::Bounded::each)).
    each: Vec<(Opaque, usize)>,
    /// What the result clause states at each key where an atom of the
    /// arguments holds.
    carries: Vec<Carry>,
}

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
            program.impls.method(role.name(), ty, role.member(0))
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
            ret_clause: Some(body(g)?),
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

/// The summaries a judgment memo kept, by function and type arguments.
pub(crate) type Served = Vec<Row>;
type Row = (FnId, Vec<Bound>, (Vec<Fact>, Vec<Carry>));

/// One body the placer built: the instance of `program.functions[decl]` at
/// `subst`, or a body no function declares where `decl` is `None`.
pub(crate) struct Built<'b> {
    pub(crate) decl: Option<FnId>,
    pub(crate) subst: &'b BTreeMap<String, Bound>,
    pub(crate) body: &'b Body,
}

impl<'a> Facts<'a> {
    /// The facts of `program`, whose function table is `fns`, once `_after`
    /// shows the effect judgment ran, with the summary of each private
    /// function of `built` that returns an array. `served` is `Some` where a
    /// judgment memo is armed: it holds the summary the memo kept of each
    /// instance it served, by function and type arguments. `None`, with
    /// nothing allocated, for a program that links no `std/order`.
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
        let clauses: HashMap<usize, Clauses> = (program.functions.iter().enumerate())
            .filter_map(|(i, f)| Some((i, stated(f)?)))
            .collect();
        // A program no link bound has the prelude's intrinsics, which state
        // no clause, so it reads none.
        let mut intrinsic: HashMap<String, Clauses> = (program.intrinsics.iter().flatten())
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
        // walk: a law the program never calls, such as `std/order`'s, is
        // read by [`Laws`] alone.
        let mut reached: HashSet<usize> = (built.iter())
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
        // none parses no std/builtins, and one that calls no member with a
        // clause parses no home.
        if opaque {
            let mut called: HashSet<&str> = HashSet::new();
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
            at: HashMap::new(),
            summaries: Vec::new(),
            passed: HashMap::new(),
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
    fn word(&self, w: &Word) -> Option<usize> {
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
    fn atoms_of(&self, ty: &Type) -> impl Iterator<Item = &Keyed> {
        let key = vyrn_frontend::types::home_key(ty);
        (self.keyed.iter())
            .filter(move |(k, _)| key.as_deref() == Some(k))
            .map(|(_, k)| k)
    }

    /// What the body of the instance of `program.functions[d]` at `args`
    /// shows its result has at each key where an argument has it, where the
    /// function states no clause of that kind.
    fn passed_at(&self, d: usize, args: &[Bound]) -> &[Carry] {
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
        let substs: Vec<HashMap<String, Bound>> = (walked.iter())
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
        let mut callers: HashMap<usize, Vec<usize>> = HashMap::new();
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
    fn passes_of(&self, b: &Built<'_>, subst: &HashMap<String, Bound>) -> Vec<Carry> {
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
    fn called(
        &self,
        g: FnId,
        solved: &[(String, Bound)],
        subst: &HashMap<String, Bound>,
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
        let substs: Vec<HashMap<String, Bound>> = (walked.iter())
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
            let subst: HashMap<String, Bound> = b.subst.clone().into_iter().collect();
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
        subst: &HashMap<String, Bound>,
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
        let subst: HashMap<String, Bound> = b.subst.clone().into_iter().collect();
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
    fn intrinsic<'n>(&self, name: &'n str) -> Option<Decl<'n>>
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
    fn place(&self, role: prelude::Role, ty: &Type) -> Option<(Decl<'_>, Vec<(String, Bound)>)> {
        let key = vyrn_frontend::types::built_in_key(ty)?;
        let (name, _) = self
            .intrinsic
            .get_key_value(place_name(role, key).as_str())?;
        let f = prelude::built_in_member(role.name(), key, role.member(0))?;
        Some((Decl { f, name, at: None }, receiver_bound(f, ty)))
    }

    /// [`vyrn_frontend::proved::unmet`] over the program.
    fn unmet(&self, f: &Function, solved: &[(String, Bound)]) -> Option<(Type, String)> {
        let arg_of = |tp: &str| solved.iter().find(|(p, _)| p == tp).map(|(_, b)| b);
        vyrn_frontend::proved::unmet(self.program, f, &arg_of)
    }

    /// The clauses of `d`; `None` where it states none.
    fn stated(&self, d: Decl<'_>) -> Option<&Clauses> {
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
struct Decl<'f> {
    f: &'f Function,
    name: &'f str,
    at: Option<(usize, FnId)>,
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
fn called(s: &Stated, out: &mut Vec<String>) {
    head(&s.atom, out);
}

/// [`called`] of the atom itself.
fn head(o: &Opaque, out: &mut Vec<String>) {
    if let Head::Call(n, _) = &o.head {
        if !out.contains(n) {
            out.push(n.clone());
        }
    }
}

/// Adds to `out` the functions the opaque atoms of `b`'s promises and loop
/// invariants call, and its lambdas'.
fn heads(b: &Body, out: &mut Vec<String>) {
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
fn held(ss: &[St]) -> bool {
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
fn fact(laws: &Laws, w: usize, o: &Order) -> Fact {
    Fact {
        word: Word(laws.words[w].clone()),
        order: Type::Order(Box::new(o.clone())),
    }
}

/// Adds the callee of each call in `b` of no function of the program.
fn members_in<'b>(b: &'b Body, out: &mut HashSet<&'b str>) {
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

/// A term of an order atom: a value's name, the last element of an array
/// name, or the element an `Option` a [`Flow::Truncate`] bound holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Term {
    Val(Name),
    Last(Name),
    Taken(Name),
}

impl Term {
    pub(crate) fn names(self, n: Name) -> bool {
        self.names_any(&|m| m == n)
    }

    /// Whether the term's name is one `f` picks.
    pub(crate) fn names_any(self, f: &dyn Fn(Name) -> bool) -> bool {
        match self {
            Term::Val(m) | Term::Last(m) | Term::Taken(m) => f(m),
        }
    }
}

/// `lo <= hi`, or `lo < hi` where `strict`, under the canonical order
/// `order` ([`Judge::atom`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Atom {
    pub(crate) lo: Term,
    pub(crate) hi: Term,
    pub(crate) strict: bool,
    pub(crate) order: usize,
}

/// A fact an array holds: the order predicate [`Laws::words`] holds at
/// `word`, at the order `order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Held {
    pub(crate) word: usize,
    pub(crate) order: usize,
}

/// The kind of row that dropped a fact, for a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Push,
    Store,
    Call,
}

impl Write {
    fn word(self) -> &'static str {
        match self {
            Write::Push => "push",
            Write::Store => "store",
            Write::Call => "call",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct State {
    pub(crate) dead: bool,
    pub(crate) held: BTreeMap<Name, BTreeSet<Held>>,
    /// Arrays known empty: each atom about the last element of one holds.
    pub(crate) empty: BTreeSet<Name>,
    /// Arrays known to hold at most one element, a superset of `empty`: each
    /// holds every fact.
    pub(crate) single: BTreeSet<Name>,
    /// Arrays known nonempty: a chain of atoms passes through the last
    /// element of one, never of an array that may be empty.
    pub(crate) full: BTreeSet<Name>,
    pub(crate) atoms: BTreeSet<Atom>,
    /// Per Bool name, the atoms its truth and its falsehood give.
    pub(crate) conds: BTreeMap<Name, [Vec<Atom>; 2]>,
    /// Per Bool name and answer, the facts of arrays that answer gives: of the
    /// call of an order predicate its truth, and of a test joined by `&&` or
    /// `||` what each part says ([`Walk::told`]).
    pub(crate) tells: BTreeMap<(Name, bool), BTreeSet<(Name, Held)>>,
    /// Per Bool name bound to `!c`, the name `c`: a branch on one is a branch
    /// on the other with its sides exchanged.
    pub(crate) nots: BTreeMap<Name, Name>,
    /// The Bool names bound to a literal, which the short side of `&&` or
    /// `||` binds.
    pub(crate) bools: BTreeMap<Name, bool>,
    /// Per `Option` name a [`Flow::Truncate`] bound, the array it shortened,
    /// the tag of `Some`, and whether the array was known empty, so `Some`
    /// is dead.
    pub(crate) taken: BTreeMap<Name, (Name, u64, bool)>,
    /// Per array, the row that last dropped one of its facts, and its line.
    lost: BTreeMap<Name, (Write, usize)>,
    /// The opaque atoms that hold, over the body's names.
    opaque: Vec<Opaque>,
    /// Each frame of the body's own result clause that keeps every key
    /// (`forall j: K, f(s, j) == f(old(s), j)`) and still holds here: its
    /// atom over the body's names, and the position of the key.
    same: Vec<(Opaque, usize)>,
    /// What holds of every element of an array: the atom with the array where
    /// an element goes, and that argument's position. A read of an element
    /// states the atom of the element.
    each: Vec<(Opaque, usize)>,
    /// The name each name is another name of (`let n = m`, as a `for` over
    /// `m` binds), while neither is written.
    alias: BTreeMap<Name, Name>,
    /// The parameters that hold their value of the entry.
    entry: BTreeSet<Name>,
    /// Each array that has every key of an atom as an element: `forall j,
    /// atom(j) ==> any(i in 0..xs.length, xs[i] == j)`.
    covers: Vec<(Keyed, Name)>,
    /// What holds of every element of an array a loop over it has read
    /// before the turn, as [`State::each`] states it of every element.
    seen: Vec<(Opaque, usize)>,
    /// What holds at each key where an atom of the parameters' values at the
    /// entry holds: `forall j, from(j) ==> to(j)`.
    carried: Vec<(Keyed, Keyed)>,
    /// Whether an opaque atom that holds here is false, so the row never
    /// runs: a join takes the opaque atoms of the other side alone.
    void: bool,
    /// Each opaque atom a write dropped and nothing stated again, with the
    /// row and its line: a use that needs it is refused there.
    broken: Vec<(Opaque, Write, usize)>,
    /// Per Bool name a call of a declared function bound, the opaque atoms
    /// its truth and its falsehood give.
    said: BTreeMap<Name, [Vec<Opaque>; 2]>,
    /// Per name a call of a declared function bound to an enum, the opaque
    /// atoms its clause states on each variant (`value == C(y) ==> q`), by
    /// the variant's name, which the arm that binds the variant holds.
    variants: BTreeMap<Name, BTreeMap<String, Vec<Opaque>>>,
}

impl State {
    fn dead() -> State {
        State {
            dead: true,
            ..State::default()
        }
    }

    /// Forgets everything about `n`, which the row rebinds.
    fn kill(&mut self, n: Name) {
        self.held.remove(&n);
        self.empty.remove(&n);
        self.single.remove(&n);
        self.full.remove(&n);
        self.atoms.retain(|a| !a.lo.names(n) && !a.hi.names(n));
        self.conds.remove(&n);
        let about = |c: &[Atom]| c.iter().any(|a| a.lo.names(n) || a.hi.names(n));
        self.conds.retain(|_, [yes, no]| !about(yes) && !about(no));
        self.tells.retain(|(c, _), _| *c != n);
        self.untell(n);
        self.nots.retain(|c, of| *c != n && *of != n);
        self.bools.remove(&n);
        self.taken.retain(|t, (xs, _, _)| *t != n && *xs != n);
        self.lost.remove(&n);
        self.forget(n);
        self.broken.retain(|(o, _, _)| !o.reads(n));
        self.said.remove(&n);
        self.variants.remove(&n);
    }

    /// Drops what an answer gives of the array `n`.
    fn untell(&mut self, n: Name) {
        self.tells.retain(|_, facts| {
            facts.retain(|(xs, _)| *xs != n);
            !facts.is_empty()
        });
    }

    /// Drops every opaque atom that reads `n`.
    fn forget(&mut self, n: Name) {
        self.opaque.retain(|o| !o.reads(n));
        self.same.retain(|(o, _)| !o.reads(n));
        self.each.retain(|(o, _)| !o.reads(n));
        self.alias.retain(|a, b| *a != n && *b != n);
        self.entry.remove(&n);
        self.covers.retain(|(k, xs)| !k.atom.reads(n) && *xs != n);
        self.seen.retain(|(o, _)| !o.reads(n));
        self.carried.retain(|(_, to)| !to.atom.reads(n));
        let about = |c: &[Opaque]| c.iter().any(|o| o.reads(n));
        self.said.retain(|_, sides| {
            sides.iter_mut().for_each(|s| s.retain(|o| !o.reads(n)));
            sides.iter().any(|s| !s.is_empty())
        });
        self.variants
            .retain(|_, on| on.values().all(|atoms| !about(atoms)));
    }

    /// States each atom of `atoms`, which hold on one variant: an atom
    /// `xs.length == 0` also leaves `xs` empty.
    fn holds(&mut self, atoms: &[Opaque]) {
        for o in atoms {
            if let Some(xs) = emptied(o) {
                self.empty.insert(xs);
                self.single.insert(xs);
            }
            self.state(o.clone());
        }
    }

    /// Whether the opaque atom `o` holds: it is stated, or the state is dead.
    fn shows(&self, o: &Opaque) -> bool {
        self.dead || self.void || self.opaque.contains(o)
    }

    /// States the opaque atom `o`.
    fn state(&mut self, o: Opaque) {
        self.broken.retain(|(b, _, _)| *b != o);
        if !self.opaque.contains(&o) {
            self.opaque.push(o);
        }
    }

    /// `from` with each name replaced by the one it is another name of.
    fn source_of(&self, from: &Keyed) -> Option<Keyed> {
        from.map(&|k| {
            let n = Name(k as u32);
            let n = self.alias.get(&n).copied().unwrap_or(n);
            Some(Operand::of(Val::Name(n)))
        })
        .filter(|k| k != from)
    }

    /// Adds to `out` what follows from `forall j, from(j) ==> to(j)`: `to` at
    /// each key where the state holds `from`, but for a key or an array one
    /// of `taken` names, and at each key a parameter had at the entry.
    fn follow(&self, from: &Keyed, to: &Keyed, taken: &[Name], out: &mut State) {
        let moved = |j: &Element| taken.iter().any(|n| j.reads(*n));
        for j in self.opaque.iter().filter_map(|o| from.key_of(o)) {
            if !moved(j) {
                add(&mut out.opaque, [to.at(j)]);
            }
        }
        // The array stands where the element goes, so `to` has it at its own
        // key.
        for (o, _) in self.each.iter().filter(|(_, key)| *key == from.key) {
            if let Some(xs) = from.key_of(o).filter(|xs| !moved(xs)) {
                add(&mut out.each, [(to.at(xs), to.key)]);
            }
        }
        let names = from.names().unwrap_or_default();
        if !names.is_empty() && names.iter().all(|n| self.entry.contains(n)) {
            add(&mut out.carried, [(from.clone(), to.clone())]);
        }
        for (first, _) in self.carried.iter().filter(|(_, k)| k == from) {
            add(&mut out.carried, [(first.clone(), to.clone())]);
        }
    }

    /// After the walk `w`, which read every element of its array: what each
    /// turn showed of its element holds of every element, so at each key of
    /// an atom that has its keys there.
    fn walked(&mut self, w: &Walk) {
        let (of, seen): (Vec<_>, Vec<_>) =
            (std::mem::take(&mut self.seen).into_iter()).partition(|(o, key)| w.of(o, *key));
        self.seen = seen;
        let mut out = State::default();
        for (from, _) in self.covers.iter().filter(|(_, xs)| *xs == w.xs) {
            for (o, key) in &of {
                self.follow(from, &Keyed::of(o, *key), &[], &mut out);
            }
        }
        add(&mut self.each, of);
        self.learn(out);
    }

    /// Adds the opaque atoms and what holds at each key of `o`.
    fn learn(&mut self, o: State) {
        o.opaque.into_iter().for_each(|o| self.state(o));
        add(&mut self.each, o.each);
        add(&mut self.seen, o.seen);
        add(&mut self.covers, o.covers);
        add(&mut self.carried, o.carried);
    }

    /// Takes the opaque atoms of `o`, a state of a row that runs, for its own
    /// of a row that never does.
    fn atoms_of(&mut self, o: &State) {
        self.opaque = o.opaque.clone();
        self.same = o.same.clone();
        self.each = o.each.clone();
        self.alias = o.alias.clone();
        self.entry = o.entry.clone();
        self.covers = o.covers.clone();
        self.seen = o.seen.clone();
        self.carried = o.carried.clone();
        self.broken = o.broken.clone();
        self.said = o.said.clone();
        self.variants = o.variants.clone();
        self.void = false;
    }

    /// Forgets everything about `n`, which the row on `line` gives another
    /// value or a part of one, recording the facts and the opaque atoms it
    /// drops.
    fn lose(&mut self, n: Name, write: Write, line: usize) {
        let held = self.held.get(&n).is_some_and(|h| !h.is_empty()) || self.single.contains(&n);
        let lost = match held {
            true => Some((write, line)),
            false => self.lost.get(&n).copied(),
        };
        self.changed(n, write, line);
        let broken = std::mem::take(&mut self.broken);
        self.kill(n);
        self.broken = broken;
        self.lost.extend(lost.map(|l| (n, l)));
    }

    /// Drops each opaque atom that reads `n`, which the row on `line` writes.
    fn changed(&mut self, n: Name, write: Write, line: usize) {
        let gone: Vec<Opaque> = self.opaque.iter().filter(|o| o.reads(n)).cloned().collect();
        self.forget(n);
        self.broken
            .extend(gone.into_iter().map(|o| (o, write, line)));
    }

    /// `to`, a fresh name, takes what the state knows of `from`.
    fn copy(&mut self, from: Name, to: Name) {
        if let Some(h) = self.held.get(&from).cloned() {
            self.held.insert(to, h);
        }
        if self.empty.contains(&from) {
            self.empty.insert(to);
        }
        if self.single.contains(&from) {
            self.single.insert(to);
        }
        if self.full.contains(&from) {
            self.full.insert(to);
        }
        if let Some(l) = self.lost.get(&from).copied() {
            self.lost.insert(to, l);
        }
        if let Some(c) = self.conds.get(&from).cloned() {
            self.conds.insert(to, c);
        }
        for b in [true, false] {
            if let Some(t) = self.tells.get(&(from, b)).cloned() {
                self.tells.insert((to, b), t);
            }
        }
        if let Some(b) = self.bools.get(&from).copied() {
            self.bools.insert(to, b);
        }
        if let Some(c) = self.nots.get(&from).copied() {
            self.nots.insert(to, c);
        }
        let swap = |t: Term| match t {
            Term::Val(m) if m == from => Term::Val(to),
            Term::Last(m) if m == from => Term::Last(to),
            t => t,
        };
        let more: Vec<Atom> = (self.atoms.iter())
            .filter(|a| a.lo.names(from) || a.hi.names(from))
            .map(|a| Atom {
                lo: swap(a.lo),
                hi: swap(a.hi),
                ..*a
            })
            .collect();
        self.atoms.extend(more);
        let by = |k: usize| {
            Some(Val::Name(if k == from.index() {
                to
            } else {
                Name(k as u32)
            }))
        };
        let more: Vec<Opaque> = (self.opaque.iter())
            .filter(|o| o.reads(from))
            .filter_map(|o| o.with(&by))
            .collect();
        more.into_iter().for_each(|o| self.state(o));
        let more: Vec<(Opaque, usize)> = (self.each.iter())
            .filter(|(o, _)| o.reads(from))
            .filter_map(|(o, key)| Some((o.with(&by)?, *key)))
            .collect();
        self.each.extend(more);
        let more: Vec<(Keyed, Name)> = (self.covers.iter())
            .filter(|(_, xs)| *xs == from)
            .map(|(k, _)| (k.clone(), to))
            .collect();
        self.covers.extend(more);
        let by = |k: usize| by(k).map(Operand::of);
        let more: Vec<(Keyed, Keyed)> = (self.carried.iter())
            .filter(|(_, k)| k.atom.reads(from))
            .filter_map(|(f, k)| Some((f.clone(), k.map(&by)?)))
            .collect();
        self.carried.extend(more);
        if let Some(c) = self.said.get(&from).cloned() {
            self.said.insert(to, c);
        }
    }

    /// Every atom about `from` made about `to`.
    fn rename(&mut self, from: Term, to: Term) {
        let swap = |t: Term| if t == from { to } else { t };
        self.atoms = (self.atoms.iter())
            .map(|a| Atom {
                lo: swap(a.lo),
                hi: swap(a.hi),
                ..*a
            })
            .collect();
    }

    /// Whether the atom holds: it is stated, chains from stated atoms, or is
    /// about the last element of an array the state knows empty.
    fn proves(&self, a: Atom) -> bool {
        let vacuous = |t: Term| matches!(t, Term::Last(m) if self.empty.contains(&m));
        if self.dead || vacuous(a.lo) || vacuous(a.hi) || (a.lo == a.hi && !a.strict) {
            return true;
        }
        // A chain from `lo` to `hi`, strict where one step is.
        let mut seen: BTreeSet<(Term, bool)> = BTreeSet::new();
        let mut todo = vec![(a.lo, false)];
        while let Some((t, strict)) = todo.pop() {
            if t == a.hi && (strict || !a.strict) {
                return true;
            }
            // A guard that may fail makes its atoms vacuous: no chain
            // passes through the last of an array that may be empty, or
            // through what a pop may not have taken.
            let through = match t {
                Term::Val(_) => true,
                Term::Last(m) => self.full.contains(&m),
                Term::Taken(_) => false,
            };
            if (t != a.lo && !through) || !seen.insert((t, strict)) {
                continue;
            }
            for x in self
                .atoms
                .iter()
                .filter(|x| x.order == a.order && x.lo == t)
            {
                todo.push((x.hi, strict || x.strict));
            }
        }
        false
    }
}

/// One walk over one body.
struct Judge<'a> {
    body: &'a Body,
    facts: &'a Facts<'a>,
    /// The declaration's linked name, which a sentence names.
    name: &'a str,
    /// What the body's own result clause guarantees.
    own: &'a [Guarantee],
    /// The opaque atoms of the body's own clauses ([`opaques`]).
    opaque: &'a [(Option<usize>, Stated)],
    /// Whether a `proof` block shows the body's own result clause and the
    /// rules of its loops.
    proved: bool,
    /// The implications of the body's own result clause.
    implied: &'a [Implied],
    /// The frames of the body's own result clause.
    frames: &'a [Frame],
    /// What the body's own result clause states at each key.
    carries: &'a [Carry],
    /// The instance's type arguments, by parameter name.
    subst: &'a HashMap<String, Bound>,
    /// The orders the walk met, by index; an atom's are canonical.
    orders: Vec<Order>,
    /// Whether the walk records refusals: the last walk does.
    record: bool,
    /// Whether the walk records its steps for [`crate::factcert`]: the last
    /// walk of a body that met an order does.
    certify: bool,
    /// Per enclosing loop, the states its `continue`s and `break`s leave.
    loops: Vec<(Vec<State>, Vec<State>)>,
    refused: Vec<(usize, Rule)>,
    /// Each call whose clause's bound its types did not meet: its line, the
    /// callee as spelled, the type and the protocol. A clause it would have
    /// stated is named in a refusal that needs it.
    unmet: Vec<(usize, String, Type, String)>,
    /// Whether the instance's types do not meet the bound of the function's
    /// own result clause, which then states nothing and is not checked.
    gated: bool,
    /// The summaries the walk reads, as [`Facts::summaries`] indexes them.
    told: &'a [Vec<Fact>],
    /// Where a summary is solved, the state and the name at each return the
    /// recording walk meets.
    returned: Option<Vec<(State, Name)>>,
    /// Whether a return hands back no name, of which the walk says nothing.
    unnamed: bool,
    /// The recording walk's obligations, which [`crate::factcert`] checks.
    steps: Vec<Step>,
    /// What the row being walked gives, in the recording walk.
    given: Vec<Given>,
    /// Per fact held and fact wanted, as a word and an index into
    /// `orders`, whether a chain of laws derives the one from the other
    /// ([`Laws::derives`]): a join asks the same pairs at each row.
    derived: std::cell::RefCell<HashMap<(Held, Held), bool>>,
    /// Per fact, the laws of its word that hold at its order ([`At`]).
    laws_at: std::cell::RefCell<HashMap<Held, At>>,
    /// Per order, by index into `orders`, the index of its reverse.
    downs: HashMap<usize, usize>,
}

/// The laws of a word that hold at one order: small, prefix, and the
/// extend and adjacent laws, by whether their order atom is strict (`[false,
/// true]`).
#[derive(Debug, Clone, Copy, Default)]
struct At {
    small: bool,
    prefix: bool,
    extend: [bool; 2],
    adjacent: [bool; 2],
}

/// Which of `false` and `true` `strict` holds.
fn stricts(strict: Vec<bool>) -> [bool; 2] {
    [strict.contains(&false), strict.contains(&true)]
}

/// Rounds a loop head may take before it keeps nothing; each round only
/// drops what a turn breaks, so the corpus's loops settle in two or three.
const ROUNDS: usize = 32;

impl<'a> Judge<'a> {
    /// The walk over `body`, a frame of `b`, whose result clause guarantees
    /// `own`.
    fn new(
        facts: &'a Facts<'a>,
        b: &'a Built<'a>,
        body: &'a Body,
        own: &'a [Guarantee],
        opaque: &'a [(Option<usize>, Stated)],
        subst: &'a HashMap<String, Bound>,
        told: &'a [Vec<Fact>],
    ) -> Self {
        let program = facts.program;
        let gated = b.decl.is_some_and(|d| {
            let f = &program.functions[d.index()];
            !f.clause_bounds.is_empty()
                && vyrn_frontend::proved::unmet(program, f, &|tp| subst.get(tp)).is_some()
        });
        Judge {
            gated,
            body,
            facts,
            name: (b.decl).map_or(&b.body.name, |d| &program.functions[d.index()].name),
            own,
            opaque,
            implied: &[],
            frames: &[],
            carries: &[],
            subst,
            orders: Vec::new(),
            record: false,
            certify: false,
            loops: Vec::new(),
            proved: false,
            refused: Vec::new(),
            unmet: Vec::new(),
            told,
            returned: None,
            unnamed: false,
            steps: Vec::new(),
            given: Vec::new(),
            derived: Default::default(),
            laws_at: Default::default(),
            downs: HashMap::new(),
        }
    }

    /// The laws of `h`'s word at its order, once per fact.
    fn law(&self, h: Held) -> At {
        *self.laws_at.borrow_mut().entry(h).or_insert_with(|| {
            let (laws, o) = (&self.facts.laws, &self.orders[h.order]);
            At {
                small: laws.small(h.word, o),
                prefix: laws.prefix(h.word, o),
                extend: stricts(laws.extend(h.word, o)),
                adjacent: stricts(laws.adjacent(h.word, o)),
            }
        })
    }

    fn id(&mut self, o: Order) -> usize {
        match self.orders.iter().position(|x| *x == o) {
            Some(i) => i,
            None => {
                self.orders.push(o);
                self.orders.len() - 1
            }
        }
    }

    /// The state at entry: each parameter holds its promise, which every
    /// call proved.
    fn entry(&mut self) -> State {
        // The orders the result clause names, met before any row.
        for Guarantee(f) in self.own {
            self.order_of(&f.order, &[]);
        }
        let mut st = State::default();
        let body = self.body;
        // A frame that keeps every key holds at entry: nothing wrote yet.
        let at = |j: usize| match j {
            0 => None,
            j => body.params.get(j - 1).map(|n| Val::Name(*n)),
        };
        st.entry = body.params.iter().copied().collect();
        // An atom of a parameter holds at each key where it holds.
        for c in self.carries {
            let from = c.from.map(&|j| at(j).map(Operand::of));
            if let Some(k) = from.map(|k| self.keyed(&k, &[])) {
                add(&mut st.carried, [(k.clone(), k)]);
            }
        }
        // A summary may hand on what its parameter holds.
        for p in body.params.iter().filter(|_| self.returned.is_some()) {
            for k in self.facts.atoms_of(&body.names[p.index()].ty) {
                let k = k.map(&|_| Some(Operand::of(Val::Name(*p))));
                if let Some(k) = k {
                    add(&mut st.carried, [(k.clone(), k)]);
                }
            }
        }
        for fr in self.frames.iter().filter(|fr| fr.every) {
            if let Some(o) = fr.atom.with(&at) {
                st.same.push((self.typed(&o, &[]), fr.key));
            }
        }
        for (n, p) in body
            .promises
            .iter()
            .filter(|(n, _)| body.params.contains(n))
        {
            for f in &p.facts {
                let Some(order) = self.order_of(&f.order, &[]) else {
                    continue;
                };
                let Some(word) = self.facts.word(&f.word) else {
                    continue;
                };
                st.held.entry(*n).or_default().insert(Held { word, order });
            }
            for s in &p.opaque {
                let o = self.typed(&s.atom, &[]);
                st.state(o);
            }
        }
        st
    }

    /// `o` with its type arguments under the call's `solved` and the
    /// instance's.
    fn typed(&self, o: &Opaque, solved: &[(String, Bound)]) -> Opaque {
        let call: HashMap<String, Bound> = solved.iter().cloned().collect();
        o.typed(&|t| {
            let t = vyrn_frontend::types::substitute_bound(t, &call);
            vyrn_frontend::types::substitute_bound(&t, self.subst)
        })
    }

    /// [`Judge::typed`] of an atom at any key.
    fn keyed(&self, k: &Keyed, solved: &[(String, Bound)]) -> Keyed {
        Keyed {
            atom: self.typed(&k.atom, solved),
            key: k.key,
        }
    }

    /// `lo <= hi` (`lo < hi` where `strict`) under `o`, in `o`'s canonical
    /// direction.
    fn atom(&mut self, lo: Term, hi: Term, strict: bool, o: usize) -> Atom {
        let (c, flipped) = self.orders[o].canonical();
        let order = self.id(c);
        let (lo, hi) = if flipped { (hi, lo) } else { (lo, hi) };
        Atom {
            lo,
            hi,
            strict,
            order,
        }
    }

    /// The order `t` names under the instance's and the call's type
    /// arguments; `None` where it names none.
    fn order_of(&mut self, t: &Type, solved: &[(String, Bound)]) -> Option<usize> {
        let call: HashMap<String, Bound> = solved.iter().cloned().collect();
        let t = vyrn_frontend::types::substitute(t, &call);
        match vyrn_frontend::types::substitute(&t, self.subst) {
            Type::Order(o) => Some(self.id(*o)),
            _ => None,
        }
    }

    /// The name and the fact of it that `o` states, where `o` calls a word
    /// with laws on a name alone.
    fn worded(&mut self, o: &Opaque) -> Option<(Name, Held)> {
        let (Head::Call(word, args), [Element::Side(s)]) = (&o.head, &o.args[..]) else {
            return None;
        };
        let word = self.facts.laws.words.iter().position(|w| w == word)?;
        let ([order], false) = (&args[..], o.neg) else {
            return None;
        };
        let Operand {
            of: Val::Name(n),
            part: None,
        } = s.alone()?
        else {
            return None;
        };
        let order = self.order_of(order.ty()?, &[])?;
        Some((*n, Held { word, order }))
    }

    /// Whether `n` holds `want`: by a law of small arrays where `n` has at
    /// most one element, or by the laws that one fact implies another
    /// ([`Laws::derives`]).
    fn holds(&self, st: &State, n: Name, want: Held) -> bool {
        let laws = &self.facts.laws;
        let w = &self.orders[want.order];
        if st.dead || (st.single.contains(&n) && self.law(want).small) {
            return true;
        }
        (st.held.get(&n).into_iter().flatten()).any(|h| {
            *h == want || {
                let mut derived = self.derived.borrow_mut();
                *derived.entry((*h, want)).or_insert_with(|| {
                    let o = &self.orders[h.order];
                    laws.derives(h.word, o, want.word, w, DEPTH)
                })
            }
        })
    }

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

    fn list(&mut self, mut st: State, ss: &[St]) -> State {
        for s in ss {
            if st.dead {
                break;
            }
            st = self.stmt(st, s);
        }
        st
    }

    /// What row `s` gives, recorded as a step in the recording walk.
    fn give(&mut self, g: Given) {
        if self.certify {
            self.given.push(g);
        }
    }

    fn need(&mut self, st: &State, n: Name, want: Held, line: usize) {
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

    /// A builtin call that binds `t`, an `Option` where `some` is its `Some`
    /// tag, and whose clause states `flows` about its arguments.
    fn flows(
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
                | (Flow::Append { .. } | Flow::Write { .. } | Flow::SwapOut { .. }, _) => {
                    self.writes(st, args, line)
                }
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
    fn call(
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
        for (_, s) in c.opaque.iter().filter(|(k, _)| k.is_some()) {
            let o = (s.atom.at(&operand)).map(|o| self.typed(&o, solved));
            if !o.as_ref().is_some_and(|o| st.shows(o)) {
                self.unshown(st, o.as_ref(), line, &s.says, callee.clone());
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
                // std/seqmodel's `everyKeep`, `frameKeep`, or the callee's clause.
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
    /// clause states it after (std/seqmodel's `frameSame`, then `sameTrans`).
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
                // std/seqmodel's `sameTrans` after the callee's frame, or after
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
    fn writes(&mut self, st: &mut State, args: &[(Arg, Capability)], line: usize) {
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
    fn returns(&mut self, st: &State, r: Name, line: usize) {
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
    fn keeps(&mut self, st: &mut State, n: Name, line: usize) {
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

    /// Refuses a return on `line` of `r`, or of nothing, or the end of a
    /// body that falls off it, where the state does not show an opaque atom
    /// of the body's result clause.
    fn ends(&mut self, st: &State, r: Option<Name>, line: usize) {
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
    fn pure(&mut self, opaque: &[(Option<usize>, Stated)], line: usize) {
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
    fn unshown(&mut self, st: &State, o: Option<&Opaque>, line: usize, says: &str, need: String) {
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
    fn place_ty(&self, p: &Place) -> Option<Type> {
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

    /// Whether the callee `d` answers `Bool`, so a branch on a call of it
    /// learns an opaque atom.
    fn answers(&self, d: Decl<'_>) -> bool {
        let name = prelude::member_row(d.name).unwrap_or(d.name);
        self.facts.named.iter().any(|n| n == name)
            && matches!(d.f.ret, Type::Bool)
            && d.f.params.iter().all(|p| p.capability == Capability::Read)
    }

    /// `n = head(args)`, a call that answers `Bool`: `n`'s truth states the
    /// atom of the call, and its falsehood the atom negated.
    fn say(&mut self, st: &mut State, head: Head, args: &[(Arg, Capability)], n: Name) {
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
    fn refuse_need(&mut self, st: &State, line: usize, callee: &str, a: Name, want: Held) {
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
    fn said(&self, h: Held) -> (&str, Type) {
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

/// States each atom of `then` under every binding of the free type
/// parameters with which each atom of `when` holds in `st`. A free
/// parameter is a [`Type::Param`] left as a whole type argument of a call
/// once the call's and the instance's arguments are in: it ranges over the
/// arguments of the atoms `st` holds that match the rest of the atom.
fn imply(st: &mut State, when: &[Opaque], then: &[Opaque]) {
    let mut bindings: Vec<HashMap<String, Bound>> = vec![HashMap::new()];
    for w in when {
        let mut next = Vec::new();
        for b in &bindings {
            let w = bound(w, b);
            if st.shows(&w) {
                next.push(b.clone());
                continue;
            }
            for s in &st.opaque {
                let mut more = b.clone();
                if matches(&w, s, &mut more) {
                    next.push(more);
                }
            }
        }
        bindings = next;
    }
    for b in &bindings {
        then.iter().for_each(|t| st.state(bound(t, b)));
    }
}

/// `o` with each free type parameter `b` binds replaced.
fn bound(o: &Opaque, b: &HashMap<String, Bound>) -> Opaque {
    match b.is_empty() {
        true => o.clone(),
        false => o.typed(&|t| match t {
            Bound::Type(Type::Param(p)) => b.get(p.as_str()).cloned().unwrap_or_else(|| t.clone()),
            t => t.clone(),
        }),
    }
}

/// Whether `w` is `s` once each free type parameter of `w`, a whole type
/// argument of its call, is bound in `b` to `s`'s argument there.
fn matches(w: &Opaque, s: &Opaque, b: &mut HashMap<String, Bound>) -> bool {
    let (Head::Call(n, ts), Head::Call(m, us)) = (&w.head, &s.head) else {
        return false;
    };
    if n != m || w.neg != s.neg || w.args != s.args || ts.len() != us.len() {
        return false;
    }
    ts.iter().zip(us).all(|(t, u)| match t {
        Bound::Type(Type::Param(p)) => match b.get(p.as_str()) {
            Some(x) => x == u,
            None => {
                b.insert(p.to_string(), u.clone());
                true
            }
        },
        t => t == u,
    })
}

/// The role whose member a store `m[k] = v` calls.
const STORE: prelude::Role = prelude::Role::IndexStore;
const READ: prelude::Role = prelude::Role::Index;

/// The name [`Facts::intrinsic`] keeps the clauses of the member of `role` of
/// the built-in type `key` by.
fn place_name(role: prelude::Role, key: &str) -> String {
    vyrn_frontend::types::impl_method_name(role.name(), key, role.member(0))
}

/// The type parameters of the impl member `f` that the receiver type `ty`'s
/// type arguments bind.
fn receiver_bound(f: &Function, ty: &Type) -> Vec<(String, Bound)> {
    match ty {
        Type::App(_, args) => (f.type_params.iter().zip(args))
            .filter_map(|(p, a)| Some((p.name.clone(), Bound::Type(a.ty()?.clone()))))
            .collect(),
        _ => Vec::new(),
    }
}

/// Where a store `m[k] = v` into a value of type `ty` calls an `atSet`
/// whose clause holds only under a bound the type's arguments do not meet:
/// the callee as spelled (`Map.atSet`), the type and the protocol no impl
/// gives it.
pub(crate) fn store_unmet(program: &Program, ty: &Type) -> Option<(String, Type, String)> {
    let key = vyrn_frontend::types::built_in_key(ty)?;
    let f = prelude::built_in_member(STORE.name(), key, STORE.member(0))?;
    if f.clause_bounds.is_empty() {
        return None;
    }
    let solved = receiver_bound(f, ty);
    let arg_of = |tp: &str| solved.iter().find(|(p, _)| p == tp).map(|(_, b)| b);
    let (t, b) = vyrn_frontend::proved::unmet(program, f, &arg_of)?;
    Some((format!("{key}.{}", STORE.member(0)), t, b))
}

/// The value an argument passes, where it is a name or a literal.
fn arg_val(a: &Arg) -> Option<Val> {
    match a {
        Arg::Val(v) => Some(v.clone()),
        Arg::Place(Place::Name(n)) => Some(Val::Name(*n)),
        Arg::Place(_) => None,
    }
}

/// The variant the one `let` of `r` in `body` makes, `C(..)` or `N`, where
/// no row stores into `r`.
fn literal<'b>(body: &'b Body, r: Name, program: &Program) -> Option<&'b str> {
    variant_of(let_of(body, r)?, program).map(|(c, _)| c)
}

/// The name `n` is a structural copy of (`let n = @copy(read m)`), where the
/// body writes neither: the two hold one value.
fn copied_from(body: &Body, n: Name) -> Option<Name> {
    let Rhs::Call {
        kind: Callee::Reserved,
        callee,
        args,
        ..
    } = let_of(body, n)?
    else {
        return None;
    };
    let [(a, Capability::Read)] = args.as_slice() else {
        return None;
    };
    let (true, Some(Val::Name(m))) = (callee == crate::core::COPY, arg_val(a)) else {
        return None;
    };
    (!written(body, n) && !written(body, m)).then_some(m)
}

/// Whether a row of `body` stores into `n` or a part of it, or a call may
/// change it.
fn written(body: &Body, n: Name) -> bool {
    let stored = vyrn_frontend::core::rows(&body.stmts)
        .any(|(s, _)| matches!(s, St::Store { place, .. } if place.root() == Some(n)));
    stored || crate::kernel::modifies(&body.stmts, crate::kernel::Root::N(n), "", &body.names)
}

/// What the `let` of `r` in `body` binds, where no row stores into `r`.
fn let_of(body: &Body, r: Name) -> Option<&Rhs> {
    let mut made = None;
    for (s, _) in vyrn_frontend::core::rows(&body.stmts) {
        match s {
            St::Let(n, rhs) if *n == r => made = Some(rhs),
            St::Store {
                place: Place::Name(n),
                ..
            } if *n == r => return None,
            _ => {}
        }
    }
    made
}

/// The literal `v` is: itself, or the literal of the name it names, through
/// `let k = 3` and `let j = k`. Each step reads a `let`, so the walk ends
/// within as many steps as the body has names.
fn constant(body: &Body, v: &Val) -> Option<Lit> {
    let mut v = v.clone();
    for _ in 0..=body.names.len() {
        match v {
            Val::Lit(l) => return Some(l),
            Val::Name(n) => match let_of(body, n)? {
                Rhs::Val(next) => v = next.clone(),
                Rhs::Read(Place::Name(m)) => v = Val::Name(*m),
                _ => return None,
            },
        }
    }
    None
}

/// What `rhs` makes where it is a variant of an enum: the variant's name,
/// and the arguments it holds.
fn variant_of<'r>(rhs: &'r Rhs, program: &Program) -> Option<(&'r str, &'r [(Arg, Capability)])> {
    let Rhs::Call {
        kind: Callee::Ctor,
        callee,
        args,
        ret: Some(ty),
        ..
    } = rhs
    else {
        return None;
    };
    let vs = variants(ty, program)?;
    let v = vs.iter().find(|v| v.name == *callee)?;
    (v.payload.len() == args.len()).then_some((callee.as_str(), args.as_slice()))
}

/// The variant of `vs` that arm `i` of `arms` runs on: the one its tag
/// names, or, for a `_`, the one variant no arm before it names. `None`
/// where the walk cannot tell.
fn arm_variant<'v>(
    arms: &[vyrn_frontend::core::Arm],
    i: usize,
    vs: &'v [EnumVariant],
) -> Option<&'v str> {
    let tag = match arms[i].test {
        Test::Tag(x) => x,
        Test::Else => {
            let tried =
                |t: u64| (arms[..i].iter()).any(|e| matches!(e.test, Test::Tag(x) if x == t));
            let mut left = (0..vs.len() as u64).filter(|t| !tried(*t));
            match (left.next(), left.next()) {
                (Some(t), None) => t,
                _ => return None,
            }
        }
        Test::Holds(_) => return None,
    };
    Some(vs.get(usize::try_from(tag).ok()?)?.name.as_str())
}

/// `o` with each side that is `v` alone read as the value `t` holds at
/// position `k` ([`Element::Payload`]), where `t` is the variant that holds
/// `v` there; `None` where `o` reads `v` otherwise.
fn paid(o: &Opaque, v: Name, t: Name, k: usize) -> Option<Opaque> {
    let alone = |s: &Side| {
        s.alone()
            .is_some_and(|o| o.of == Val::Name(v) && o.part.is_none())
    };
    let payload = Element::Payload(
        Operand {
            of: Val::Name(t),
            part: None,
        },
        k,
    );
    let args = (o.args.iter())
        .map(|a| match a {
            Element::Side(s) if alone(s) => Some(payload.clone()),
            a => (!a.reads(v)).then(|| a.clone()),
        })
        .collect::<Option<_>>()?;
    Some(Opaque { args, ..o.clone() })
}

/// `o` with each value the variant `t` holds at a position an arm binds
/// read as that arm's binder there.
fn unpaid(o: &Opaque, t: Name, binds: &[Name]) -> Opaque {
    let args = (o.args.iter())
        .map(|e| match e {
            Element::Payload(of, i) if of.of == Val::Name(t) && of.part.is_none() => {
                match binds.get(*i) {
                    Some(b) => Element::Side(one(Val::Name(*b))),
                    None => e.clone(),
                }
            }
            e => e.clone(),
        })
        .collect();
    Opaque { args, ..o.clone() }
}

/// `x`, where `o` is `n == x` or `x == n` of two whole names
/// ([`Flow::Same`]).
fn same_as(o: &Opaque, n: Name) -> Option<Name> {
    let whole = |t: &Element| match t {
        Element::Side(s) => match s.alone()? {
            Operand {
                of: Val::Name(m),
                part: None,
            } => Some(*m),
            _ => None,
        },
        _ => None,
    };
    let (Head::Compare(BinOp::Eq), false, [l, r]) = (&o.head, o.neg, &o.args[..]) else {
        return None;
    };
    match (whole(l)?, whole(r)?) {
        (l, x) | (x, l) if l == n && x != n => Some(x),
        _ => None,
    }
}

/// The side that is `v` alone.
fn one(v: Val) -> Side {
    Side {
        first: (1, Operand { of: v, part: None }),
        rest: Vec::new(),
    }
}

/// A `for` over the array `xs` that ends only after its last element, `x`
/// each turn's.
struct Walk {
    xs: Name,
    x: Name,
}

impl Walk {
    /// Whether `o` is an atom of each element of the array.
    fn of(&self, o: &Opaque, key: usize) -> bool {
        o.args[key] == Element::Side(one(Val::Name(self.xs)))
    }

    /// The atom `o` of each element at this turn's.
    fn at(&self, o: &Opaque, key: usize) -> Opaque {
        let mut o = o.clone();
        o.args[key] = Element::Side(one(Val::Name(self.x)));
        o
    }

    /// The atoms `st` holds of this turn's element, as atoms of each element.
    fn shown(&self, st: &State) -> Vec<(Opaque, usize)> {
        let (x, xs) = (one(Val::Name(self.x)), one(Val::Name(self.xs)));
        let mut out = Vec::new();
        for o in &st.opaque {
            for key in (0..o.args.len()).filter(|&i| o.args[i] == Element::Side(x.clone())) {
                let mut o = o.clone();
                o.args[key] = Element::Side(xs.clone());
                if !o.reads(self.x) {
                    out.push((o, key));
                }
            }
        }
        out
    }
}

/// The walk of the loop over `rows`, the rows a `for` over an array builds: a
/// counter below the length read before the loop, or else the loop's one
/// `break`, the element at the counter, and the counter's step.
fn walk_of(body: &Body, rows: &[St]) -> Option<Walk> {
    let [St::Let(c, Rhs::Prim(Op::Bin(BinOp::Lt), ends, _)), St::If {
        cond: Val::Name(on),
        then,
        els,
        ..
    }, St::Block { body: turn, .. }] = rows
    else {
        return None;
    };
    let [Val::Name(i), Val::Name(n)] = &ends[..] else {
        return None;
    };
    // The counter is a name only the lowering of a `for` binds, right before
    // the loop and at zero.
    let temp = |n: Name| body.names[n.index()].is_temp();
    let stops = matches!(els.last(), Some(St::Break { .. }));
    if c != on || !then.is_empty() || !stops || !temp(*i) || !temp(*n) || breaks(rows) != 1 {
        return None;
    }
    let (x, xs) = turn.iter().find_map(|s| match s {
        St::Let(
            x,
            Rhs::Read(Place::Elem(xs, Val::Name(at))) | Rhs::Take(Place::Elem(xs, Val::Name(at))),
        ) if at == i => match &**xs {
            Place::Name(xs) => Some((*x, *xs)),
            _ => None,
        },
        _ => None,
    })?;
    let length = matches!(let_of(body, *n)?, Rhs::Read(Place::Field(of, part))
        if part == prelude::LENGTH && **of == Place::Name(xs));
    (length && !written(body, x)).then_some(Walk { xs, x })
}

/// How many `break`s leave the loop over `rows`.
fn breaks(rows: &[St]) -> usize {
    let of = |s: &St| match s {
        St::Break { .. } => 1,
        St::Loop { .. } => 0,
        s => s.lists().map(|l| breaks(l)).sum(),
    };
    rows.iter().map(of).sum()
}

/// The entries of `a` that `b` holds too.
fn both<T: Clone + PartialEq>(a: &[T], b: &[T]) -> Vec<T> {
    a.iter().filter(|x| b.contains(x)).cloned().collect()
}

/// Adds each of `more` to `into`, once.
fn add<T: PartialEq>(into: &mut Vec<T>, more: impl IntoIterator<Item = T>) {
    for x in more {
        if !into.contains(&x) {
            into.push(x);
        }
    }
}

/// `xs[i] == v`, which a store of `v` into `xs[i]` states.
fn element(xs: Name, i: &Val, v: &Val) -> Opaque {
    let xs = Operand {
        of: Val::Name(xs),
        part: None,
    };
    Opaque {
        neg: false,
        head: Head::Compare(BinOp::Eq),
        args: vec![
            Element::At(xs, one(i.clone())),
            Element::Side(one(v.clone())),
        ],
    }
}

/// The tag of `Some` in the `Option` a pop row answers: its one variant
/// with a payload.
/// The array `o` leaves empty: `o` is `xs.length == 0`.
fn emptied(o: &Opaque) -> Option<Name> {
    let (Head::Compare(BinOp::Eq), [Element::Side(l), Element::Side(r)], false) =
        (&o.head, &o.args[..], o.neg)
    else {
        return None;
    };
    let length = |s: &Side| match s.alone()? {
        Operand {
            of: Val::Name(xs),
            part: Some(p),
        } if p == vyrn_frontend::prelude::LENGTH => Some(*xs),
        _ => None,
    };
    let zero = |s: &Side| {
        matches!(
            s.alone(),
            Some(Operand {
                of: Val::Lit(Lit::Int(0)),
                part: None
            })
        )
    };
    match (length(l), length(r)) {
        (Some(xs), _) if zero(r) => Some(xs),
        (_, Some(xs)) if zero(l) => Some(xs),
        _ => None,
    }
}

/// The tag of the one variant that holds a value of the enum `rhs` makes,
/// where it makes one.
fn some_tag(rhs: &Rhs, program: &Program) -> Option<u64> {
    let Rhs::Call { ret: Some(ty), .. } = rhs else {
        return None;
    };
    let vs = variants(ty, program)?;
    let mut full = (0..).zip(vs.iter()).filter(|(_, v)| !v.payload.is_empty());
    match (full.next(), full.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    }
}

/// The variants of `ty`, an enum, the name of one the program declares, or a
/// union of records, whose members are its variants.
fn variants<'t>(ty: &'t Type, program: &'t Program) -> Option<Cow<'t, [EnumVariant]>> {
    let union = |t: &Type| match vyrn_frontend::types::resolve(t, &program.type_decls) {
        Type::Enum(vs) => Some(Cow::Owned(vs)),
        _ => None,
    };
    match ty {
        Type::Enum(vs) => Some(Cow::Borrowed(vs)),
        Type::Union(_) => union(ty),
        Type::Named(n) | Type::App(vyrn_frontend::ast::Head::Decl(n), _) => {
            match &program.type_decls.iter().find(|d| d.name == *n)?.base {
                Type::Enum(vs) if matches!(ty, Type::Named(_)) => Some(Cow::Borrowed(vs)),
                Type::Union(_) => union(ty),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `a` and `b` are two different literals in `body`, a name read as
/// the literal its `let` binds ([`constant`]).
fn distinct(body: &Body, a: &Element, b: &Element) -> bool {
    let lit = |e: &Element| match e {
        Element::Side(s) => constant(body, &s.alone().filter(|o| o.part.is_none())?.of),
        _ => None,
    };
    matches!((lit(a), lit(b)), (Some(x), Some(y)) if x != y)
}
