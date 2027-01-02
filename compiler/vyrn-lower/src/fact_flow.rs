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
//! `std/sorting`'s `sorted` and `strict` or one of the program's own. The walk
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
use std::collections::{BTreeMap, BTreeSet};
use vyrn_frontend::hash::{QuickMap, QuickSet};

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

mod calls;
mod flow;
mod program;
mod refusals;
mod rows;
mod state;

pub(crate) use program::*;
pub(crate) use rows::*;
pub(crate) use state::*;

/// The fact clauses of one program's functions, its `before` and its
/// private functions' summaries: what the judgment reads at each call and
/// return. The placer builds one before its loop over the built bodies and
/// calls [`Facts::judge`] on each.
pub(crate) struct Facts<'a> {
    program: &'a Program,
    /// Per function with a fact clause or an opaque atom, by its index in
    /// `program.functions`.
    clauses: QuickMap<usize, Clauses>,
    /// Per `intrinsic fn` with a fact clause or an opaque atom, by the name
    /// its calls spell, and per built-in type's `atSet` with one, by its
    /// type's key ([`Facts::store`]).
    intrinsic: QuickMap<String, Clauses>,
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
    at: QuickMap<usize, Vec<(Vec<Bound>, usize)>>,
    /// What each summarized row's result holds.
    summaries: Vec<Vec<Fact>>,
    /// Per function, the type arguments of each instance and what
    /// [`Facts::passed_at`] answers of it.
    passed: QuickMap<usize, Vec<(Vec<Bound>, Vec<Carry>)>>,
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
    decls: std::sync::OnceLock<QuickMap<String, vyrn_frontend::ast::TypeDecl>>,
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
    subst: &'a QuickMap<String, Bound>,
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
    derived: std::cell::RefCell<QuickMap<(Held, Held), bool>>,
    /// Per fact, the laws of its word that hold at its order ([`At`]).
    laws_at: std::cell::RefCell<QuickMap<Held, At>>,
    /// Per order, by index into `orders`, the index of its reverse.
    downs: QuickMap<usize, usize>,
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
        subst: &'a QuickMap<String, Bound>,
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
            downs: QuickMap::default(),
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
        let call: QuickMap<String, Bound> = solved.iter().cloned().collect();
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
        let call: QuickMap<String, Bound> = solved.iter().cloned().collect();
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
}
