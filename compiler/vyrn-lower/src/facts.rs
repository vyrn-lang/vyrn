//! Linear facts over the names of one core body: the domain the check-elision
//! pass ([`crate::elide`]) proves checks in.
//!
//! A [`Lin`] is an exact integer sum `c + k1*t1 + k2*t2 ..` over [`Term`]s. A
//! fact is a `Lin` known to be `>= 0`; a disequality, a `Lin` known to be
//! `!= 0`. A [`State`] holds both and definitions `term = Lin`; a defined term
//! appears in no fact, disequality or other definition, so [`State::norm`]
//! substitutes once. Every operation on a `Lin` is checked: an overflow
//! answers `None` and proves nothing.
//!
//! [`State::ge0`] answers with a [`Cert`]: the premises it used, each a fact of
//! the state or a length axiom taken a whole number of times, whose sum the
//! goal exceeds by a constant.
//! [`Cert::verify`] has the logic kernel check a proof term over that sum,
//! std/logic/arithmetic's `followsOf`, sharing no code with the search.
//!
//! A traced state ([`Tags`]) also names where each fact comes from, for
//! `vyrn why --proofs` (`elide::proofs`). Every insert takes a [`Src`], so no
//! fact enters untagged; a state whose `tags` are off tags nothing, and no tag
//! changes what a state proves.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::rc::Rc;
use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::FnId;
use vyrn_frontend::core::Name;

/// A value the facts speak about: an integer name, the length of an array or
/// String name (bytes for a String), or the length of a record name's array or
/// String field. A `Col` names its field by the least index among the fields
/// the record's `where` rule states of equal length, so one term is the
/// length of each of them; inside a group of stores into the record's
/// fields, by the field's own index (`elide::Walk::open`). A `Field` is the
/// value of a record name's integer field, by the field's index
/// (`elide::Walk::field`). An `Inner` is the length of the element an index
/// name picks from an array name, or from a record name's array field by the
/// field's own index: `Inner(r, Some(f), i)` is `r.f[i].length`. A `Ghost`
/// is an unknown bound of the elements of the parameter it numbers, above
/// them when `true`: part of no name, so no write forgets it
/// (`elide::element_rows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Term {
    Val(Name),
    Len(Name),
    Col(Name, u32),
    Field(Name, u32),
    Inner(Name, Option<u32>, Name),
    Ghost(u32, bool),
}

impl Term {
    /// The name the term is a part of: an `Inner`'s array root. `None` for
    /// a ghost.
    pub fn name(self) -> Option<Name> {
        match self {
            Term::Val(n)
            | Term::Len(n)
            | Term::Col(n, _)
            | Term::Field(n, _)
            | Term::Inner(n, _, _) => Some(n),
            Term::Ghost(..) => None,
        }
    }

    /// Whether the term changes where `n` does: its name, or an `Inner`'s
    /// index.
    pub fn reads(self, n: Name) -> bool {
        self.name() == Some(n) || matches!(self, Term::Inner(_, _, i) if i == n)
    }

    /// Whether the term is a length: at least zero, at most `LEN_MAX`.
    pub fn is_length(self) -> bool {
        matches!(self, Term::Len(_) | Term::Col(..) | Term::Inner(..))
    }
}

/// `c + sum(k * t)`, terms sorted, no zero coefficient.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lin {
    pub terms: Vec<(Term, i64)>,
    pub c: i64,
}

impl Lin {
    pub fn k(c: i64) -> Lin {
        Lin {
            terms: Vec::new(),
            c,
        }
    }

    pub fn of(t: Term) -> Lin {
        Lin {
            terms: vec![(t, 1)],
            c: 0,
        }
    }

    pub fn is_const(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn coef(&self, t: Term) -> i64 {
        self.terms
            .iter()
            .find(|(x, _)| *x == t)
            .map_or(0, |(_, k)| *k)
    }

    fn mentions_name(&self, n: Name) -> bool {
        self.terms.iter().any(|(t, _)| t.reads(n))
    }

    fn mentions(&self, t: Term) -> bool {
        self.coef(t) != 0
    }

    pub fn add(&self, o: &Lin) -> Option<Lin> {
        self.add_scaled(o, 1)
    }

    /// `self + m * o` without a scaled copy of `o`; `None` on overflow.
    fn add_scaled(&self, o: &Lin, m: i64) -> Option<Lin> {
        let mut out = Lin::k(0);
        self.add_scaled_into(&o.terms, o.c, m, &mut out)?;
        Some(out)
    }

    /// [`Lin::add_scaled`] of the sum `c + b`, written over `out`, reusing
    /// its buffer; `out` is garbage on `None`.
    fn add_scaled_into(&self, b: &[(Term, i64)], c: i64, m: i64, out: &mut Lin) -> Option<()> {
        let a = &self.terms;
        let terms = &mut out.terms;
        terms.clear();
        terms.reserve(a.len() + b.len());
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            let (x, y) = (a[i], (b[j].0, b[j].1.checked_mul(m)?));
            let (t, k) = match x.0.cmp(&y.0) {
                Ordering::Less => {
                    i += 1;
                    x
                }
                Ordering::Greater => {
                    j += 1;
                    y
                }
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                    (x.0, x.1.checked_add(y.1)?)
                }
            };
            if k != 0 {
                terms.push((t, k));
            }
        }
        terms.extend_from_slice(&a[i..]);
        for (t, k) in &b[j..] {
            terms.push((*t, k.checked_mul(m)?));
        }
        out.c = self.c.checked_add(c.checked_mul(m)?)?;
        Some(())
    }

    pub fn scale(&self, m: i64) -> Option<Lin> {
        if m == 0 {
            return Some(Lin::k(0));
        }
        Some(Lin {
            terms: self
                .terms
                .iter()
                .map(|(t, k)| Some((*t, k.checked_mul(m)?)))
                .collect::<Option<_>>()?,
            c: self.c.checked_mul(m)?,
        })
    }

    pub fn sub(&self, o: &Lin) -> Option<Lin> {
        self.add_scaled(o, -1)
    }

    pub fn plus(&self, c: i64) -> Option<Lin> {
        self.add(&Lin::k(c))
    }

    /// `self` with each term `t` replaced by `by(t)`; `None` when a term has
    /// no replacement or the sum overflows.
    pub fn map(&self, by: impl Fn(Term) -> Option<Lin>) -> Option<Lin> {
        let mut out = Lin::k(self.c);
        for (t, k) in &self.terms {
            out = out.add_scaled(&by(*t)?, *k)?;
        }
        Some(out)
    }

    /// `self` with `t` replaced by `by`.
    pub fn subst(&self, t: Term, by: &Lin) -> Option<Lin> {
        let k = self.coef(t);
        if k == 0 {
            return Some(self.clone());
        }
        let rest = Lin {
            terms: self
                .terms
                .iter()
                .copied()
                .filter(|(x, _)| *x != t)
                .collect(),
            c: self.c,
        };
        rest.add_scaled(by, k)
    }
}

/// What a condition states: `l >= 0`, or `l != 0`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Fact {
    Ge(Lin),
    Ne(Lin),
}

impl Fact {
    fn lin(&self) -> &Lin {
        match self {
            Fact::Ge(l) | Fact::Ne(l) => l,
        }
    }

    /// The same statement of `by(l)`.
    pub fn map(&self, by: impl FnOnce(&Lin) -> Option<Lin>) -> Option<Fact> {
        Some(match self {
            Fact::Ge(l) => Fact::Ge(by(l)?),
            Fact::Ne(l) => Fact::Ne(by(l)?),
        })
    }
}

/// Where a fact of a traced walk comes from, and the line of the row that
/// stated it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Src {
    pub kind: Premise,
    pub line: u32,
}

/// The kinds of [`Src`]: the leaves of a proof, then the steps that derive a
/// fact from others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Premise {
    /// The `where` clause of this parameter.
    Clause(Name),
    /// The declared result clause of this callee, at the call.
    Ensures(Option<FnId>),
    /// A branch test or a loop guard, and whether its true side was taken.
    Test(bool),
    /// A check that stays and passed before.
    Passed,
    /// An invariant the loop head inferred.
    Invariant,
    /// The invariant the loop on the source's line declares.
    Declared,
    /// The definition of this name.
    Let(Name),
    /// The range or the refinement rule of this name's type.
    Type(Name),
    /// What a builtin's row states.
    Builtin,
    /// The value a store wrote.
    Store,
    /// A bound of the elements of this array, at an element read.
    Element(Name),
    /// A length axiom: `length >= 0` or `length <= LENGTH_LIMIT`.
    Axiom,
    /// Inferred: a fact every caller proves at entry.
    Entry,
    /// Inferred: the summary of this callee, at the call.
    Summary(Option<FnId>),
    /// Inferred: a record fact every write of the record proved.
    Record(Name),
    /// A fact every live path into the row holds.
    Join,
    /// A sum that eliminated this name.
    Sum(Name),
    /// A bound a disequality raised.
    Raised,
    /// A fact moved by a length change.
    Moved,
    /// The body's proof, which the logic kernel checked
    /// ([`crate::vcgen::covered`]).
    Logic,
    /// A premise the traced walk found no tag for: a defect of the trace.
    Untraced,
}

impl Premise {
    /// Whether only the emitting walk reads it: a change to another body can
    /// take it away.
    pub fn inferred(self) -> bool {
        matches!(
            self,
            Premise::Entry | Premise::Summary(_) | Premise::Record(_)
        )
    }
}

/// One fact of a traced walk: what it states, where it comes from, and the
/// nodes it follows from. A node's parents have smaller ids, so a tree of
/// nodes ends.
#[derive(Debug, Clone)]
pub struct Node {
    pub src: Src,
    pub said: Said,
    pub parents: Vec<u32>,
}

/// What a [`Node`] states.
#[derive(Debug, Clone)]
pub enum Said {
    Ge(Lin),
    Ne(Lin),
    Def(Term, Lin),
    /// A dead state: no path reaches the row.
    Dead,
}

/// The sources of a state's facts in a traced walk; off in every other walk.
/// Every `Tags` equals every other and hashes as nothing, so no tag splits a
/// memo key, a Houdini round or a join, and none decides a verdict.
#[derive(Debug, Clone, Default)]
pub struct Tags(Option<Box<Traced>>);

#[derive(Debug, Clone, Default)]
struct Traced {
    of: BTreeMap<Lin, u32>,
    ne: BTreeMap<Lin, u32>,
    defs: BTreeMap<Term, u32>,
    dead: Option<u32>,
    arena: Rc<RefCell<Vec<Node>>>,
}

impl PartialEq for Tags {
    fn eq(&self, _: &Tags) -> bool {
        true
    }
}

impl Eq for Tags {}

impl std::hash::Hash for Tags {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

impl Tags {
    /// Tags on, over a fresh arena.
    pub fn traced() -> Tags {
        Tags(Some(Box::default()))
    }

    /// Tags on, over the arena of `t`, with no fact tagged; off where `t` is.
    fn sharing(t: &Tags) -> Tags {
        Tags(t.0.as_ref().map(|t| {
            Box::new(Traced {
                arena: t.arena.clone(),
                ..Traced::default()
            })
        }))
    }

    pub fn on(&self) -> bool {
        self.0.is_some()
    }

    /// The nodes so far.
    pub fn nodes(&self) -> Vec<Node> {
        self.0
            .as_ref()
            .map(|t| t.arena.borrow().clone())
            .unwrap_or_default()
    }

    /// A new node; `None` with tags off, where `parents` is not called.
    fn node(
        &self,
        src: Src,
        said: impl FnOnce() -> Said,
        parents: impl FnOnce() -> Vec<u32>,
    ) -> Option<u32> {
        let t = self.0.as_ref()?;
        let (said, parents) = (said(), parents());
        let mut a = t.arena.borrow_mut();
        a.push(Node { src, said, parents });
        Some(u32::try_from(a.len() - 1).expect("a traced walk has fewer than 2^32 facts"))
    }

    /// One node for a fact each of `tags` states, or the one they share.
    fn merge(&self, src: Src, said: impl FnOnce() -> Said, tags: Vec<u32>) -> Option<u32> {
        match tags.as_slice() {
            [t, rest @ ..] if rest.iter().all(|r| r == t) => Some(*t),
            _ => self.node(src, said, || tags),
        }
    }
}

/// A step a state takes on its own facts: a join, a sum, a raised or moved
/// bound. It names no line; its parents do.
fn step(kind: Premise) -> Src {
    Src { kind, line: 0 }
}

/// Why a goal holds: `goal = sum(k * use) + slack`, `slack >= 0`, each use a
/// fact of the state or a length axiom and each `k >= 1`. A dead state proves
/// every goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cert {
    Dead,
    Sum { uses: Vec<(i64, Lin)>, slack: i64 },
}

impl Cert {
    /// Whether the certificate proves `goal` in `st`: a dead state, or each
    /// use is a premise of `st` and the logic kernel accepts a proof that the
    /// uses give `goal` ([`kernel_accepts`]).
    pub fn verify(&self, st: &State, goal: &Lin) -> bool {
        let Cert::Sum { uses, .. } = self else {
            return st.dead;
        };
        let Some(goal) = st.norm(goal) else {
            return false;
        };
        uses.iter().all(|(_, u)| st.premise(u)) && kernel_accepts(uses, &goal)
    }
}

/// std/logic/arithmetic's theorem `followsOf`, loaded from the image a test wrote from
/// its Vyrn proof, and what the kernel answered for each
/// question. One lock holds both, so each distinct question is checked once
/// whatever the threads' order.
static CERT: std::sync::OnceLock<
    std::sync::Mutex<(crate::model::Logic, QuickMap<Box<[i128]>, bool>)>,
> = std::sync::OnceLock::new();

thread_local! {
    /// The question being asked: the term order and the flat key.
    static ASK: RefCell<(Vec<Term>, Vec<i128>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

/// Whether the logic kernel accepts std/logic/arithmetic's `followsOf` as a proof of
/// `follows(facts, low, high)`: over the integers, `goal >= 0` wherever each
/// of `uses` is. A form is an order `low <= high`, its negative part at most
/// its positive one, and an atom is a term's place in the order of the terms.
/// The kernel answers each question once, because a check takes about 1 ms
/// and the prover repeats questions. The key is the use count, then each
/// use's factor, constant and coefficients, then the goal's constant and
/// coefficients.
fn kernel_accepts(uses: &[(i64, Lin)], goal: &Lin) -> bool {
    ASK.with_borrow_mut(|(slots, key)| {
        slots.clear();
        slots.extend(
            (uses.iter().map(|u| &u.1))
                .chain([goal])
                .flat_map(|l| l.terms.iter().map(|t| t.0)),
        );
        slots.sort();
        slots.dedup();
        let width = slots.len();
        key.clear();
        key.push(uses.len() as i128);
        let dense = |key: &mut Vec<i128>, l: &Lin| {
            key.push(i128::from(l.c));
            let at = key.len();
            key.resize(at + width, 0);
            for (t, k) in &l.terms {
                key[at + slots.binary_search(t).expect("every term has a slot")] = i128::from(*k);
            }
        };
        for (k, u) in uses {
            key.push(i128::from(*k));
            dense(key, u);
        }
        dense(key, goal);
        // What the goal holds past the weighted uses; a negative weight or
        // spare has no certificate.
        let spare = (uses.iter()).try_fold(i128::from(goal.c), |s, (k, u)| {
            s.checked_sub(i128::from(*k).checked_mul(i128::from(u.c))?)
        });
        let Some(spare) = spare.and_then(|s| u128::try_from(s).ok()) else {
            return false;
        };
        if uses.iter().any(|(k, _)| *k < 0) {
            return false;
        }
        let cert = CERT.get_or_init(|| {
            let _p = vyrn_frontend::prof::phase("logic: load");
            let image = include_bytes!("../../vyrn-logic/logic/cert.image");
            let logic = crate::model::Logic::from_image(image)
                .expect("cert.image is an image vyrn_logic::image wrote");
            std::sync::Mutex::new((logic, QuickMap::default()))
        });
        let mut cert = cert
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (lg, decided) = &mut *cert;
        if let Some(hit) = decided.get(&key[..]) {
            return *hit;
        }
        let _p = vyrn_frontend::prof::phase("logic: ask");
        let (uses, goal) = key[1..].split_at(key.len() - width - 2);
        let accepted = lg.scoped(|lg| {
            let mut facts = lg.app("std.logic.arithmetic.Facts.NoFacts", 0, &[]);
            for u in uses.chunks(width + 2).rev() {
                let (low, high) = (side(lg, &u[1..], -1), side(lg, &u[1..], 1));
                facts = lg.app("std.logic.arithmetic.Facts.Fact", 0, &[low, high, facts]);
            }
            let (low, high) = (side(lg, goal, -1), side(lg, goal, 1));
            let nat = lg.nat_ty();
            let mut weights = lg.app("std.logic.List.Nil", 1, &[nat]);
            for u in uses.chunks(width + 2).rev() {
                let k = lg.nat_wide(u[0].unsigned_abs());
                weights = lg.app("std.logic.List.Cons", 1, &[nat, k, weights]);
            }
            let (once, spare) = (lg.nat(1), lg.nat_wide(spare));
            let cert = lg.app("std.logic.arithmetic.Cert.Sum", 0, &[weights, once, spare]);
            let claim = lg.app("std.logic.arithmetic.follows", 0, &[facts, low, high]);
            let yes = lg.refl_true();
            let proof = lg.app(
                "std.logic.arithmetic.followsOf",
                0,
                &[facts, low, high, cert, yes],
            );
            lg.check(claim, proof).is_ok()
        });
        decided.insert(key[..].into(), accepted);
        accepted
    })
}

/// The part of the form `row`, a constant and its coefficients, whose numbers
/// have the sign `sign`, as a `Term` of std/logic/arithmetic.
fn side(lg: &mut crate::model::Logic, row: &[i128], sign: i128) -> vyrn_logic::ExprId {
    let mut out = None;
    for (i, k) in row.iter().enumerate().filter(|(_, k)| k.signum() == sign) {
        let n = lg.nat_wide(k.unsigned_abs());
        let mut t = match i {
            0 => lg.app("std.logic.arithmetic.Term.Num", 0, &[n]),
            _ => {
                let i = lg.nat(i as u64 - 1);
                lg.app("std.logic.arithmetic.Term.Atom", 0, &[i])
            }
        };
        if i > 0 && k.unsigned_abs() != 1 {
            let n = lg.app("std.logic.arithmetic.Term.Num", 0, &[n]);
            t = lg.app("std.logic.arithmetic.Term.Times", 0, &[n, t]);
        }
        out = Some(match out {
            Some(sum) => lg.app("std.logic.arithmetic.Term.Plus", 0, &[sum, t]),
            None => t,
        });
    }
    out.unwrap_or_else(|| {
        let n = lg.nat(0);
        lg.app("std.logic.arithmetic.Term.Num", 0, &[n])
    })
}

/// The largest length of any array or String (obligation O9).
pub const LEN_MAX: i64 = vyrn_frontend::trap::LENGTH_LIMIT as i64 + 1;

/// The bound an exact `Int64` sum must provably stay within: `2^62`, so no
/// premise or goal of the prover itself leaves `i64`.
pub const EXACT: i64 = 1 << 62;

/// The most values a join enumerates for one term ([`State::values`]).
const VALUES: i64 = 16;

/// A field that copies of a [`State`] share until one of them writes it: a
/// copy bumps a count, and the first write copies the field. It has no
/// `DerefMut`, so every write goes through [`Shared::get_mut`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Shared<T> {
    rc: Rc<T>,
}

impl<T: Clone> Shared<T> {
    /// The field to write, copied first if another state shares it.
    pub fn get_mut(&mut self) -> &mut T {
        Rc::make_mut(&mut self.rc)
    }
}

impl<T> From<T> for Shared<T> {
    fn from(t: T) -> Self {
        Shared { rc: Rc::new(t) }
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.rc
    }
}

// The writes below copy a shared field only when they change it.
impl<T: Ord + Clone> Shared<BTreeSet<T>> {
    pub fn insert(&mut self, t: T) {
        if !self.contains(&t) {
            self.get_mut().insert(t);
        }
    }

    pub fn remove(&mut self, t: &T) {
        if self.contains(t) {
            self.get_mut().remove(t);
        }
    }

    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        if !self.iter().all(&keep) {
            self.get_mut().retain(keep);
        }
    }
}

impl<K: Ord + Clone, V: Clone> Shared<BTreeMap<K, V>> {
    pub fn insert(&mut self, k: K, v: V) {
        self.get_mut().insert(k, v);
    }

    pub fn remove(&mut self, k: &K) {
        if self.contains_key(k) {
            self.get_mut().remove(k);
        }
    }

    pub fn retain(&mut self, keep: impl Fn(&K, &V) -> bool) {
        if !self.iter().all(|(k, v)| keep(k, v)) {
            self.get_mut().retain(|k, v| keep(k, v));
        }
    }
}

/// A Bool name's conditions: the facts its truth gives and those its
/// falsehood gives. States that copy them share them.
pub type Sides = Shared<(Vec<Fact>, Vec<Fact>)>;

/// An implication a call stated, whose premises no state showed yet: where
/// each of `when` is `>= 0`, `then` holds, as `src` states. A write of a term
/// a premise names drops it whole, since fewer premises would claim more.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wait {
    pub when: Vec<Lin>,
    pub then: Vec<Fact>,
    pub src: Src,
}

impl Wait {
    fn lins(&self) -> impl Iterator<Item = &Lin> {
        self.when.iter().chain(self.then.iter().map(Fact::lin))
    }

    /// The implication with each sum as `by` restates it; `None` where a
    /// premise has no restatement or no conclusion is left.
    fn map(&self, by: impl Fn(&Lin) -> Option<Lin>) -> Option<Wait> {
        let then: Vec<Fact> = self.then.iter().filter_map(|f| f.map(&by)).collect();
        let when = self.when.iter().map(&by).collect::<Option<_>>()?;
        (!then.is_empty()).then_some(Wait {
            when,
            then,
            src: self.src,
        })
    }
}

/// What is known at one point of a body. A copy shares each field until it
/// writes it ([`Shared`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct State {
    /// Each `>= 0`, normalized.
    pub facts: Shared<BTreeSet<Lin>>,
    /// Each `!= 0`, normalized, in the form [`canon`] gives.
    pub ne: Shared<BTreeSet<Lin>>,
    /// `term = Lin`; see the module doc for the invariant.
    pub defs: Shared<BTreeMap<Term, Lin>>,
    /// Per Bool name, the facts its truth gives and those its falsehood gives.
    pub conds: Shared<BTreeMap<Name, Sides>>,
    /// The borrows of a global still equal to it: their lengths are the
    /// global's (`elide::Walk::borrowed`).
    pub fresh: Shared<BTreeSet<Name>>,
    /// Per array name, the templates every element meets: each a `Lin`
    /// `>= 0` with the array's own [`Term::Val`] for the element. A template
    /// is no fact: an empty array meets every template, so two of them could
    /// prove a false length. The walk instantiates one at an element read
    /// (`elide::Walk::element_read`), whose check shows the element exists.
    pub elems: Shared<BTreeMap<Name, BTreeSet<Lin>>>,
    /// The implications that wait for a test to show their premises
    /// (`elide::Walk::settle`).
    pub waits: Shared<Vec<Wait>>,
    pub dead: bool,
    /// Where each fact comes from, in a traced walk.
    pub tags: Tags,
}

thread_local! {
    /// The state every [`State::default`] shares, so a default state allocates
    /// nothing until it is written.
    static EMPTY: State = State {
        facts: Shared::default(),
        ne: Shared::default(),
        defs: Shared::default(),
        conds: Shared::default(),
        fresh: Shared::default(),
        elems: Shared::default(),
        waits: Shared::default(),
        dead: false,
        tags: Tags(None),
    };
}

impl Default for State {
    fn default() -> State {
        EMPTY.with(State::clone)
    }
}

impl State {
    pub fn dead() -> State {
        State {
            dead: true,
            ..State::default()
        }
    }

    /// `l` with each defined term replaced by its definition; `None` on
    /// overflow. A sum is sorted with no zero coefficient, so one that names
    /// no defined term is its own normal form and comes back borrowed.
    pub fn norm<'l>(&self, l: &'l Lin) -> Option<Cow<'l, Lin>> {
        debug_assert!(l.terms.windows(2).all(|w| w[0].0 < w[1].0));
        debug_assert!(l.terms.iter().all(|(_, k)| *k != 0));
        if !l.terms.iter().any(|(t, _)| self.defs.contains_key(t)) {
            return Some(Cow::Borrowed(l));
        }
        // Every scaled term in the order a left fold of `add` meets it, so a
        // stable sort and a fold per term overflow exactly where `add` does.
        let mut parts = Vec::with_capacity(l.terms.len());
        let mut c = l.c;
        for (t, k) in &l.terms {
            match self.defs.get(t) {
                Some(d) => {
                    for (u, j) in &d.terms {
                        parts.push((*u, j.checked_mul(*k)?));
                    }
                    c = c.checked_add(d.c.checked_mul(*k)?)?;
                }
                None => parts.push((*t, *k)),
            }
        }
        parts.sort_by_key(|(t, _)| *t);
        let mut terms: Vec<(Term, i64)> = Vec::with_capacity(parts.len());
        for (t, k) in parts {
            match terms.last_mut() {
                Some((u, j)) if *u == t => *j = j.checked_add(k)?,
                _ => terms.push((t, k)),
            }
        }
        terms.retain(|(_, k)| *k != 0);
        Some(Cow::Owned(Lin { terms, c }))
    }

    /// Adds `l >= 0`, which `src` states. A fact that does not normalize is
    /// dropped: it would prove nothing.
    pub fn assume(&mut self, l: &Lin, src: Src) {
        let tag = self.leaf(src, || Said::Ge(l.clone()), l);
        self.put(l, tag);
    }

    /// A leaf node for a fact over `l`, whose parents are the definitions its
    /// normal form substitutes.
    fn leaf(&self, src: Src, said: impl FnOnce() -> Said, l: &Lin) -> Option<u32> {
        self.tags.node(src, said, || self.def_tags(l))
    }

    /// The tags of the definitions `l`'s normal form substitutes.
    fn def_tags(&self, l: &Lin) -> Vec<u32> {
        let Some(t) = &self.tags.0 else {
            return Vec::new();
        };
        (l.terms.iter())
            .filter(|(x, _)| self.defs.contains_key(x))
            .filter_map(|(x, _)| t.defs.get(x).copied())
            .collect()
    }

    /// Adds `l >= 0` with the tag `tag`.
    fn put(&mut self, l: &Lin, tag: Option<u32>) {
        match self.norm(l) {
            Some(n) if n.is_const() => {
                if n.c < 0 {
                    self.die(tag);
                }
            }
            Some(n) => {
                let new = !self.facts.contains(&*n);
                if let (Some(t), Some(tag)) = (self.tags.0.as_mut(), tag) {
                    // A stated source replaces an inferred one of the same
                    // fact, so a proof names the clause before the summary.
                    let inferred = |id: u32| t.arena.borrow()[id as usize].src.kind.inferred();
                    let keep = |old: u32| !(inferred(old) && !inferred(tag));
                    if new || !t.of.get(&*n).is_some_and(|old| keep(*old)) {
                        t.of.insert(n.clone().into_owned(), tag);
                    }
                }
                if new {
                    self.facts.insert(n.into_owned());
                }
            }
            None => {}
        }
    }

    /// Makes the state dead, keeping its arena and the tag of the fact that
    /// killed it.
    fn die(&mut self, tag: Option<u32>) {
        let tags = Tags::sharing(&self.tags);
        *self = State::dead();
        self.tags = tags;
        if let Some(t) = self.tags.0.as_mut() {
            t.dead = tag;
        }
    }

    /// Adds `f`, which `src` states.
    pub fn add(&mut self, f: &Fact, src: Src) {
        match f {
            Fact::Ge(l) => self.assume(l, src),
            Fact::Ne(l) => self.differ(l, src),
        }
    }

    /// Adds `l != 0`, which `src` states, then raises the bounds it touches
    /// ([`State::tighten`]).
    pub fn differ(&mut self, l: &Lin, src: Src) {
        let tag = self.leaf(src, || Said::Ne(l.clone()), l);
        match self.norm(l).map(Cow::into_owned).and_then(canon) {
            Some(n) if n.is_const() => {
                if n.c == 0 {
                    self.die(tag);
                }
            }
            Some(n) => {
                if let (Some(t), Some(tag)) = (self.tags.0.as_mut(), tag) {
                    t.ne.entry(n.clone()).or_insert(tag);
                }
                self.ne.insert(n);
                self.tighten();
            }
            None => {}
        }
    }

    /// Whether the state holds `l != 0` without a bound: `l` is a nonzero
    /// constant or a disequality.
    pub fn differs(&self, l: &Lin) -> bool {
        match self.norm(l).map(Cow::into_owned).and_then(canon) {
            Some(n) if n.is_const() => n.c != 0,
            Some(n) => self.ne.contains(&n),
            None => false,
        }
    }

    /// For each disequality `d != 0` and each sign `e` of `d`, raises
    /// `e >= 0` to `e - 1 >= 0`. A round adds such a bound or stops, and a
    /// pair of disequality and sign adds at most one, since `e - 1 >= 0` then
    /// holds. So two rounds per disequality bound the loop.
    fn tighten(&mut self) {
        for _ in 0..=2 * self.ne.len() {
            let p = self.prover();
            let raised: Vec<(Lin, Option<u32>)> = (self.ne.iter())
                .flat_map(|d| [Some(d.clone()), d.scale(-1)].map(|e| e.map(|e| (d, e))))
                .flatten()
                .filter_map(|(d, e)| {
                    let up = e.plus(-1)?;
                    if !p.proves(&e) || p.proves(&up) {
                        return None;
                    }
                    let tag = self.tags.node(
                        step(Premise::Raised),
                        || Said::Ge(up.clone()),
                        || {
                            let ne = self.tags.0.as_ref().and_then(|t| t.ne.get(d).copied());
                            self.because(&e).into_iter().chain(ne).collect()
                        },
                    );
                    Some((up, tag))
                })
                .collect();
            if raised.is_empty() {
                return;
            }
            raised.iter().for_each(|(l, tag)| self.put(l, *tag));
        }
    }

    /// Adds `a = b`, which `src` states, as two facts.
    pub fn assume_eq(&mut self, a: &Lin, b: &Lin, src: Src) {
        if let (Some(x), Some(y)) = (a.sub(b), b.sub(a)) {
            self.assume(&x, src);
            self.assume(&y, src);
        }
    }

    /// Defines the fresh term `t` as `v`, which `src` states. `t` must hold no
    /// definition and appear in no fact: the caller has [`State::kill`]ed it.
    pub fn define(&mut self, t: Term, v: &Lin, src: Src) {
        let tag = self.leaf(src, || Said::Def(t, v.clone()), v);
        if let Some(n) = self.norm(v).filter(|n| n.coef(t) == 0) {
            if let (Some(x), Some(tag)) = (self.tags.0.as_mut(), tag) {
                x.defs.insert(t, tag);
            }
            self.defs.insert(t, n.into_owned());
        }
    }

    /// The tag of the premise `u` of a certificate of this state: a fact's
    /// tag, or a leaf for a length axiom; `Untraced` for neither.
    fn premise_tag(&self, u: &Lin) -> Option<u32> {
        let t = self.tags.0.as_ref()?;
        if let Some(tag) = t.of.get(u) {
            return Some(*tag);
        }
        let kind = match self.facts.contains(u) {
            false if axioms(u.terms.iter().map(|(t, _)| *t)).contains(u) => Premise::Axiom,
            _ => Premise::Untraced,
        };
        self.tags.node(step(kind), || Said::Ge(u.clone()), Vec::new)
    }

    /// The tags `cert` reads in this state to prove `goal`: its premises and
    /// the definitions the goal's normal form substitutes. Empty with tags off.
    pub fn uses(&self, cert: &Cert, goal: &Lin) -> Vec<u32> {
        let Some(t) = &self.tags.0 else {
            return Vec::new();
        };
        let mut out = self.def_tags(goal);
        match cert {
            Cert::Dead => out.extend(t.dead.or_else(|| {
                self.tags
                    .node(step(Premise::Untraced), || Said::Dead, Vec::new)
            })),
            Cert::Sum { uses, .. } => {
                out.extend(uses.iter().filter_map(|(_, u)| self.premise_tag(u)));
            }
        }
        out
    }

    /// The tags a proof of `goal` reads in this state; empty with tags off or
    /// where the search finds none.
    fn because(&self, goal: &Lin) -> Vec<u32> {
        if !self.tags.on() {
            return Vec::new();
        }
        let p = self.prover();
        match p.ge0(goal).or_else(|| p.ge0_deep(goal)) {
            Some(cert) => self.uses(&cert, goal),
            None => Vec::new(),
        }
    }

    /// The tag of `l >= 0` in this state: its own, or a node over what proves
    /// it.
    fn tag_of(&self, l: &Lin) -> Option<u32> {
        let t = self.tags.0.as_ref()?;
        let n = self.norm(l)?;
        if let Some(tag) = t.of.get(&*n) {
            return Some(*tag);
        }
        let parents = self.because(l);
        self.tags
            .merge(step(Premise::Join), || Said::Ge(n.into_owned()), parents)
    }

    /// Whether `u` is a premise of this state: a fact, or a length axiom.
    fn premise(&self, u: &Lin) -> bool {
        self.facts.contains(u) || axioms(u.terms.iter().map(|(t, _)| *t)).contains(u)
    }

    /// Whether a fact or a definition names `t`.
    pub fn names(&self, t: Term) -> bool {
        self.facts.iter().any(|f| f.mentions(t))
            || (self.defs.iter()).any(|(d, v)| *d == t || v.mentions(t))
    }

    /// The terms of `n` the state names: in a fact, a disequality, a
    /// definition or a condition's side.
    pub fn terms_of(&self, n: Name) -> Vec<Term> {
        self.terms(|t| t.name() == Some(n))
    }

    /// The terms the state names that satisfy `keep`.
    fn terms(&self, keep: impl Fn(Term) -> bool) -> Vec<Term> {
        let mut out: Vec<Term> = Vec::new();
        let mut note = |t: Term| {
            if keep(t) && !out.contains(&t) {
                out.push(t);
            }
        };
        let lins = (self.facts.iter().chain(self.ne.iter()))
            .chain(self.defs.values())
            .chain((self.conds.values()).flat_map(|s| s.0.iter().chain(&s.1).map(Fact::lin)))
            .chain(self.elems.values().flatten())
            .chain(self.waits.iter().flat_map(Wait::lins));
        for l in lins {
            l.terms.iter().for_each(|(t, _)| note(*t));
        }
        self.defs.keys().for_each(|d| note(*d));
        out
    }

    /// Forgets the length of every element array ([`Term::Inner`]). A row
    /// that may write an element may replace or resize one, and a borrow of
    /// the array it writes through reads the same elements.
    pub fn forget_inner(&mut self) {
        for t in self.terms(|t| matches!(t, Term::Inner(..))) {
            self.forget(t);
        }
    }

    /// Forgets everything about `n`, its lengths and its fields. A definition
    /// `d = s*x + rest` with `s` one or minus one first restates every fact
    /// about `x` through `d`, so nothing known is lost to an exact rename.
    pub fn kill(&mut self, n: Name) {
        let cols: BTreeSet<Term> = (self.defs.iter())
            .flat_map(|(d, v)| std::iter::once(*d).chain(v.terms.iter().map(|(t, _)| *t)))
            .filter(|t| {
                matches!(t, Term::Col(..) | Term::Field(..) | Term::Inner(..)) && t.reads(n)
            })
            .collect();
        for t in [Term::Val(n), Term::Len(n)].into_iter().chain(cols) {
            self.defs.remove(&t);
            self.restate(t);
        }
        self.conds.remove(&n);
        self.fresh.remove(&n);
        self.unbound(|t| t.mentions_name(n));
        self.drop_lins(|l| l.mentions_name(n));
        self.unsay(|l| l.mentions_name(n));
    }

    /// Drops each condition's facts that `stale` holds of: a side states the
    /// rest of what it stated, which still follows from its truth.
    /// An implication with a stale premise goes whole ([`Wait`]).
    fn unsay(&mut self, stale: impl Fn(&Lin) -> bool) {
        self.rewait(&stale, |l| (!stale(l)).then(|| l.clone()));
        let said = |(a, b): &(Vec<Fact>, Vec<Fact>)| a.iter().chain(b).any(|f| stale(f.lin()));
        if !self.conds.values().any(|s| said(s)) {
            return;
        }
        for s in self.conds.get_mut().values_mut().filter(|s| said(s)) {
            let (a, b) = s.get_mut();
            a.retain(|f| !stale(f.lin()));
            b.retain(|f| !stale(f.lin()));
        }
    }

    /// Restates by `by` each waiting implication with a sum `of` holds of.
    fn rewait(&mut self, of: impl Fn(&Lin) -> bool, by: impl Fn(&Lin) -> Option<Lin>) {
        let named = |w: &Wait| w.lins().any(&of);
        if self.waits.iter().any(named) {
            let waits = self.waits.get_mut();
            *waits = (std::mem::take(waits).into_iter())
                .filter_map(|w| if named(&w) { w.map(&by) } else { Some(w) })
                .collect();
        }
    }

    /// Drops each fact, disequality and definition whose sum `stale` holds
    /// of.
    fn drop_lins(&mut self, stale: impl Fn(&Lin) -> bool) {
        self.facts.retain(|f| !stale(f));
        self.ne.retain(|d| !stale(d));
        self.defs.retain(|_, v| !stale(v));
    }

    /// Forgets `n` as [`State::kill`] does, keeping what the facts state
    /// without it. A definition through `n` with coefficient one or minus one
    /// restates them; otherwise each pair of facts with opposite signs on `n`
    /// sums to a fact without it (Fourier-Motzkin). A fact of a condition's
    /// true side sums the same way with each fact of the state, keeping a sum
    /// over a length, so `a && b` keeps the index bound `b`'s truth states
    /// through a name `b` bound. The false side keeps no sum; no check needed
    /// one.
    pub fn eliminate(&mut self, n: Name) {
        let mut sums: BTreeMap<Lin, Option<u32>> = BTreeMap::new();
        let mut said: Vec<(Name, Lin)> = Vec::new();
        for t in [Term::Val(n), Term::Len(n)] {
            let alias = self.defs.values().any(|v| matches!(v.coef(t), 1 | -1));
            if alias || self.defs.contains_key(&t) {
                continue;
            }
            let tags = self.tags.0.as_ref();
            let fact_tag = |f: &Lin| tags.and_then(|x| x.of.get(f).copied());
            let def_tag = |d: &Term| tags.and_then(|x| x.defs.get(d).copied());
            let through: Vec<(Lin, Option<u32>)> = (self.facts.iter())
                .filter(|f| f.mentions(t))
                .map(|f| (f.clone(), fact_tag(f)))
                .chain(
                    (self.defs.iter())
                        .filter(|(_, v)| v.mentions(t))
                        .flat_map(|(d, v)| {
                            [Lin::of(*d).sub(v), v.sub(&Lin::of(*d))]
                                .map(|l| l.map(|l| (l, def_tag(d))))
                        })
                        .flatten(),
                )
                .collect();
            for (p, tp) in through.iter().filter(|(p, _)| p.coef(t) > 0) {
                for (q, tq) in through.iter().filter(|(q, _)| q.coef(t) < 0) {
                    let (a, b) = (p.coef(t), q.coef(t).checked_neg());
                    let sum = b.and_then(|b| p.scale(b)?.add(&q.scale(a)?));
                    if let Some(s) = sum {
                        let tag = self.tags.node(
                            step(Premise::Sum(n)),
                            || Said::Ge(s.clone()),
                            || tp.iter().chain(tq).copied().collect(),
                        );
                        sums.entry(s).or_insert(tag);
                    }
                }
            }
            // A fact over a length, or a side that cannot hold.
            let kept =
                |l: &Lin| (l.terms.iter()).any(|(t, _)| t.is_length()) || (l.is_const() && l.c < 0);
            let mentioned = |s: &Sides| s.0.iter().any(|f| f.lin().mentions(t));
            if !self.conds.values().any(mentioned) {
                continue;
            }
            for (c, s) in self.conds.iter() {
                for f in &s.0 {
                    let Fact::Ge(l) = f else { continue };
                    let k = l.coef(t);
                    if k == 0 {
                        continue;
                    }
                    for (p, _) in through
                        .iter()
                        .filter(|(p, _)| p.coef(t).signum() == -k.signum())
                    {
                        let (a, b) = (k.checked_abs(), p.coef(t).checked_abs());
                        let sum = a.zip(b).and_then(|(a, b)| l.scale(b)?.add(&p.scale(a)?));
                        if let Some(l) = sum.filter(kept) {
                            said.push((*c, l));
                        }
                    }
                }
            }
        }
        self.kill(n);
        for (s, tag) in sums.iter().filter(|(s, _)| !s.mentions_name(n)) {
            self.put(s, *tag);
        }
        for (c, l) in said.into_iter().filter(|(_, l)| !l.mentions_name(n)) {
            if let Some(s) = self.conds.get_mut().get_mut(&c) {
                s.get_mut().0.push(Fact::Ge(l));
            }
        }
    }

    /// Forgets everything about the one term `t`, restating what a definition
    /// through it knows as [`State::kill`] does.
    pub fn forget(&mut self, t: Term) {
        self.unbound(|l| l.mentions(t));
        self.defs.remove(&t);
        self.restate(t);
        self.drop_lins(|l| l.mentions(t));
        self.unsay(|l| l.mentions(t));
    }

    /// Moves the length `t` by an unknown amount in `lo..=hi`, a `None` end
    /// unbounded. A fact with `k * t` holds of the new length once
    /// `-min(k*lo, k*hi)` is added, so one whose `k` meets an unbounded end
    /// goes; a definition of or through the length becomes its two facts
    /// first.
    pub fn shift(&mut self, t: Term, lo: Option<i64>, hi: Option<i64>) {
        let (through, defs): (BTreeMap<_, _>, _) = (std::mem::take(self.defs.get_mut()))
            .into_iter()
            .partition(|(d, v)| *d == t || v.coef(t) != 0);
        *self.defs.get_mut() = defs;
        let mut facts = std::mem::take(self.facts.get_mut());
        // In a traced walk, the tag of each fact and of each definition's two
        // facts; empty, and allocated never, with tags off.
        let mut tagged: BTreeMap<Lin, u32> = BTreeMap::new();
        if let Some(t) = &self.tags.0 {
            tagged.extend(
                facts
                    .iter()
                    .filter_map(|f| Some((f.clone(), *t.of.get(f)?))),
            );
        }
        for (d, v) in through {
            let tag = self.tags.0.as_ref().and_then(|t| t.defs.get(&d).copied());
            for l in [Lin::of(d).sub(&v), v.sub(&Lin::of(d))]
                .into_iter()
                .flatten()
            {
                tagged.extend(tag.map(|tag| (l.clone(), tag)));
                facts.insert(l);
            }
        }
        self.ne.retain(|d| !d.mentions(t));
        self.unsay(|l| l.mentions(t));
        let moved = |f: &Lin| {
            let k = f.coef(t);
            let least = match (lo, hi) {
                _ if k == 0 => Some(0),
                (Some(lo), Some(hi)) => {
                    (k.checked_mul(lo).zip(k.checked_mul(hi))).map(|(a, b)| a.min(b))
                }
                (Some(lo), None) if k >= 0 => k.checked_mul(lo),
                (None, Some(hi)) if k <= 0 => k.checked_mul(hi),
                _ => None,
            }?;
            f.plus(least.checked_neg()?)
        };
        for f in facts {
            let tag = tagged.get(&f).copied();
            if let Some(m) = moved(&f) {
                let tag = match m == f {
                    true => tag,
                    false => self.tags.node(
                        step(Premise::Moved),
                        || Said::Ge(m.clone()),
                        || tag.into_iter().collect(),
                    ),
                };
                self.put(&m, tag);
            }
        }
        if !self.elems.is_empty() {
            for ts in self.elems.get_mut().values_mut() {
                *ts = ts.iter().filter_map(moved).collect();
            }
        }
    }

    /// Drops each element template `stale` holds of.
    fn unbound(&mut self, stale: impl Fn(&Lin) -> bool) {
        if !self.elems.values().flatten().any(&stale) {
            return;
        }
        let elems = self.elems.get_mut();
        for ts in elems.values_mut() {
            ts.retain(|t| !stale(t));
        }
        elems.retain(|_, ts| !ts.is_empty());
    }

    fn restate(&mut self, x: Term) {
        let Some((d, by)) = self.defs.iter().find_map(|(d, v)| {
            let s = v.coef(x);
            if s != 1 && s != -1 {
                return None;
            }
            // x = s*d - s*(v - s*x)
            let rest = v.sub(&Lin::of(x).scale(s)?)?;
            Some((*d, Lin::of(*d).sub(&rest)?.scale(s)?))
        }) else {
            return;
        };
        self.defs.remove(&d);
        // A sum that does not name `x` is its own substitution.
        let sub = |l: &Lin| l.subst(x, &by);
        let moved = |l: Lin| if l.mentions(x) { sub(&l) } else { Some(l) };
        // A length's axioms outlive the length: they bound the renamed value.
        let kept: Vec<Lin> = axioms([x].into_iter())
            .into_iter()
            .filter_map(moved)
            .collect();
        if self.tags.on() {
            let stated = |l: &Lin| {
                let said = || Said::Ge(l.clone());
                Some((
                    l.clone(),
                    self.tags.node(step(Premise::Axiom), said, Vec::new)?,
                ))
            };
            let mut of: BTreeMap<Lin, u32> = kept.iter().filter_map(stated).collect();
            if let Some(t) = self.tags.0.as_mut() {
                of.extend(
                    (std::mem::take(&mut t.of).into_iter())
                        .filter_map(|(l, tag)| Some((moved(l)?, tag))),
                );
                t.of = of;
            }
        }
        let facts = self.facts.get_mut();
        *facts = (std::mem::take(facts).into_iter())
            .filter_map(moved)
            .chain(kept)
            .collect();
        if self.ne.iter().any(|d| d.mentions(x)) {
            let ne = self.ne.get_mut();
            *ne = (std::mem::take(ne).into_iter())
                .filter_map(|d| moved(d).and_then(canon))
                .filter(|d| !d.is_const())
                .collect();
        }
        if self.defs.values().any(|v| v.mentions(x)) {
            for v in self.defs.get_mut().values_mut().filter(|v| v.mentions(x)) {
                if let Some(n) = sub(v) {
                    *v = n;
                }
            }
        }
        let named =
            |(a, b): &(Vec<Fact>, Vec<Fact>)| a.iter().chain(b).any(|f| f.lin().mentions(x));
        if self.conds.values().any(|s| named(s)) {
            for s in self.conds.get_mut().values_mut().filter(|s| named(s)) {
                let (a, b) = s.get_mut();
                for f in (a.iter_mut().chain(b.iter_mut())).filter(|f| f.lin().mentions(x)) {
                    if let Some(n) = f.map(sub) {
                        *f = n;
                    }
                }
            }
        }
        self.rewait(
            |l| l.mentions(x),
            |l| {
                if l.mentions(x) {
                    sub(l)
                } else {
                    Some(l.clone())
                }
            },
        );
        if self.elems.values().flatten().any(|t| t.mentions(x)) {
            for ts in self.elems.get_mut().values_mut() {
                if ts.iter().any(|t| t.mentions(x)) {
                    *ts = ts.iter().filter_map(sub).collect();
                }
            }
        }
    }

    /// Answers whether `goal >= 0` holds with at most two premises, or with
    /// one premise and a length axiom for each length the rest names.
    pub fn ge0(&self, goal: &Lin) -> Option<Cert> {
        self.prover().ge0(goal)
    }

    /// The state's premises indexed once, for many queries.
    pub fn prover(&self) -> Prover<'_> {
        // The facts are in order of their terms, then their constants.
        let mut best: Vec<&Lin> = Vec::new();
        for p in self.facts.iter() {
            if best.last().is_none_or(|b| b.terms != p.terms) {
                best.push(p);
            }
        }
        let mut lengths: Vec<Term> = (best.iter().flat_map(|f| &f.terms))
            .map(|(t, _)| *t)
            .filter(|t| t.is_length())
            .collect();
        lengths.sort_unstable();
        lengths.dedup();
        Prover {
            st: self,
            lengths,
            best,
        }
    }

    /// The facts and disequalities every live state of `sts` proves, the
    /// definitions they all share, and per Bool name the facts each side gives
    /// on every path ([`State::when`]). A live state that is the only one is
    /// the join, taken out of `sts`.
    pub fn join(sts: &mut [State]) -> State {
        if sts.iter().filter(|s| !s.dead).count() < 2 {
            return (sts.iter_mut().find(|s| !s.dead)).map_or_else(State::dead, std::mem::take);
        }
        let live: Vec<&State> = sts.iter().filter(|s| !s.dead).collect();
        let mut out = State::common(&live);
        // A name some branch does not condition loses its conditions: that
        // branch would prove a side's facts from its state alone.
        let names: Vec<Name> = (live[0].conds.keys())
            .filter(|n| live.iter().all(|s| s.conds.contains_key(n)))
            .copied()
            .collect();
        if names.is_empty() {
            return out;
        }
        let known = out.prover();
        // Sides every live state shares are the join's: `when` answers
        // each side as given.
        let conds: Vec<_> = (names.into_iter())
            .map(|n| {
                let first = &live[0].conds[&n];
                if live.iter().all(|s| s.conds[&n] == *first) {
                    return (n, first.clone());
                }
                let t = State::when(&live, n, &known, |c| &c.0);
                let f = State::when(&live, n, &known, |c| &c.1);
                (n, Sides::from((t, f)))
            })
            .collect();
        for (n, side) in conds
            .into_iter()
            .filter(|(_, s)| !s.0.is_empty() || !s.1.is_empty())
        {
            out.conds.insert(n, side);
        }
        out
    }

    /// The facts, disequalities and definitions of [`State::join`], without
    /// conditions.
    fn common(live: &[&State]) -> State {
        let Some(first) = live.first() else {
            return State::dead();
        };
        let mut out = State {
            tags: Tags::sharing(&first.tags),
            ..State::default()
        };
        let join = step(Premise::Join);
        for n in (first.fresh.iter()).filter(|n| live.iter().all(|s| s.fresh.contains(n))) {
            out.fresh.insert(*n);
        }
        let all = |w: &&Wait| live.iter().all(|s| s.waits.contains(w));
        if first.waits.iter().any(|w| all(&w)) {
            out.waits = Shared::from(first.waits.iter().filter(all).cloned().collect::<Vec<_>>());
        }
        for (n, ts) in first.elems.iter() {
            let all: BTreeSet<Lin> = (ts.iter())
                .filter(|t| {
                    live.iter()
                        .all(|s| s.elems.get(n).is_some_and(|x| x.contains(t)))
                })
                .cloned()
                .collect();
            if !all.is_empty() {
                out.elems.insert(*n, all);
            }
        }
        if live.iter().all(|s| s.defs == first.defs) {
            out.defs = first.defs.clone();
        } else {
            for (t, v) in first.defs.iter() {
                if live.iter().all(|s| s.defs.get(t) == Some(v)) {
                    out.defs.insert(*t, v.clone());
                }
            }
        }
        if out.tags.on() {
            for (t, v) in out.defs.iter() {
                let tags = (live.iter())
                    .filter_map(|s| s.tags.0.as_ref()?.defs.get(t).copied())
                    .collect();
                if let Some(tag) = out.tags.merge(join, || Said::Def(*t, v.clone()), tags) {
                    out.tags.0.as_mut().expect("tags on").defs.insert(*t, tag);
                }
            }
        }
        // Live states with equal facts, disequalities and definitions join
        // to them: each fact proves itself, names no defined term and is no
        // constant, which `assume` would drop.
        let same = |s: &&State| s.facts == first.facts && s.ne == first.ne && s.defs == first.defs;
        if live.iter().all(same) && !first.facts.iter().any(Lin::is_const) {
            debug_assert!((first.facts.iter().chain(first.ne.iter()))
                .all(|l| matches!(first.norm(l), Some(Cow::Borrowed(_)))));
            out.facts = first.facts.clone();
            out.ne = first.ne.clone();
            if out.tags.on() {
                for f in first.facts.iter() {
                    let tags = live.iter().filter_map(|s| s.tag_of(f)).collect();
                    let tag = out.tags.merge(join, || Said::Ge(f.clone()), tags);
                    out.tags
                        .0
                        .as_mut()
                        .expect("tags on")
                        .of
                        .extend(tag.map(|t| (f.clone(), t)));
                }
            }
            return out;
        }
        let mut cands: BTreeSet<Cow<Lin>> = BTreeSet::new();
        for s in live {
            cands.extend(s.facts.iter().map(Cow::Borrowed));
            cands.extend(s.unshared(&out).map(Cow::Owned));
        }
        let provers: Vec<Prover> = live.iter().map(|s| s.prover()).collect();
        for c in cands {
            if provers.iter().all(|p| p.proves(&c)) {
                let tag = out.tags.on().then(|| {
                    let tags = live.iter().filter_map(|s| s.tag_of(&c)).collect();
                    out.tags
                        .merge(join, || Said::Ge(c.clone().into_owned()), tags)
                });
                out.put(&c, tag.flatten());
            }
        }
        let ne: BTreeSet<&Lin> = live.iter().flat_map(|s| s.ne.iter()).collect();
        for d in ne {
            if provers.iter().all(|p| p.differs(d)) {
                if let Some(d) = out.norm(d).map(Cow::into_owned).and_then(canon) {
                    out.ne.insert(d);
                }
            }
        }
        // A term some state defines as a constant takes one of the values
        // the states allow; a value between them no state allows is a
        // disequality: `w = 0` joined with `w = 2` keeps `w != 1`.
        let consts: BTreeSet<Term> = (live.iter().flat_map(|s| s.defs.iter()))
            .filter(|(t, v)| v.is_const() && !out.defs.contains_key(t))
            .map(|(t, _)| *t)
            .collect();
        for t in consts {
            let mut all = BTreeSet::new();
            if !live.iter().all(|s| s.values(t, &mut all).is_some()) {
                // Too many values to list: the least and greatest bound any
                // state shows, `k = 0` joined with `k = -e`, `e >= -1074`.
                let v = Lin::of(t);
                let neg = Lin {
                    terms: vec![(t, -1)],
                    c: 0,
                };
                let bounds = |p: &Prover| Some((p.least(&v)?, p.least(&neg)?));
                if let Some(b) = provers.iter().map(bounds).collect::<Option<Vec<_>>>() {
                    let lo = b.iter().map(|(l, _)| *l).min();
                    let hi = b.iter().map(|(_, h)| *h).min();
                    let at = |l: &Lin, m: Option<i64>| l.plus(m?.checked_neg()?);
                    at(&v, lo)
                        .iter()
                        .chain(&at(&neg, hi))
                        .for_each(|f| out.assume(f, join));
                }
                continue;
            }
            let (Some(&lo), Some(&hi)) = (all.first(), all.last()) else {
                continue;
            };
            // Constants far apart leave no gap worth a disequality, and
            // `k = 1` joined with `k = 2000000000` would list two billion.
            if hi.checked_sub(lo).is_none_or(|d| d >= VALUES) {
                continue;
            }
            for v in (lo..hi).filter(|v| !all.contains(v)) {
                if let Some(d) = Lin::of(t).plus(-v).and_then(canon) {
                    out.ne.insert(d);
                }
            }
        }
        out
    }

    /// Adds to `into` the values `t` may take: its constant, or the integers
    /// its bounds `t - lo >= 0` and `hi - t >= 0` leave less its
    /// disequalities. `None` when they are not known or more than [`VALUES`].
    fn values(&self, t: Term, into: &mut BTreeSet<i64>) -> Option<()> {
        if let Some(d) = self.defs.get(&t) {
            return d.is_const().then(|| {
                into.insert(d.c);
            });
        }
        let bound = |k: i64| self.facts.iter().filter(move |f| f.terms == [(t, k)]);
        let lo = bound(1).filter_map(|f| f.c.checked_neg()).max()?;
        let hi = bound(-1).map(|f| f.c).min()?;
        if hi.checked_sub(lo)? >= VALUES {
            return None;
        }
        let gone = |v: i64| {
            !self.ne.is_empty()
                && (Lin::of(t).plus(-v).and_then(canon)).is_some_and(|d| self.ne.contains(&d))
        };
        into.extend((lo..=hi).filter(|v| !gone(*v)));
        Some(())
    }

    /// Each definition of `self` that `out` lacks, as its two facts.
    pub fn unshared<'a>(&'a self, out: &'a State) -> impl Iterator<Item = Lin> + 'a {
        (self.defs.iter())
            .filter(|(t, v)| out.defs.get(t) != Some(v))
            .flat_map(|(t, v)| [Lin::of(*t).sub(v), v.sub(&Lin::of(*t))])
            .flatten()
    }

    /// One side of `n`'s conditions after a join of `live` into the state
    /// `known` indexes: what every live state proves with that side assumed,
    /// less what one premise of `known` states ([`Prover::states`]). A state
    /// the side makes dead proves every fact.
    fn when(
        live: &[&State],
        n: Name,
        known: &Prover,
        side: impl Fn(&(Vec<Fact>, Vec<Fact>)) -> &Vec<Fact>,
    ) -> Vec<Fact> {
        let given: Vec<&Vec<Fact>> = live.iter().map(|s| side(&s.conds[&n])).collect();
        if given.iter().all(|g| *g == given[0]) {
            return given[0].clone();
        }
        let mut under: Vec<State> = (live.iter().zip(&given))
            .map(|(s, g)| {
                let mut s = State {
                    facts: s.facts.clone(),
                    ne: s.ne.clone(),
                    defs: s.defs.clone(),
                    ..State::default()
                };
                g.iter().for_each(|f| s.add(f, step(Premise::Join)));
                s
            })
            .filter(|s| !s.dead)
            .collect();
        let j = match under.len() {
            1 => under.swap_remove(0),
            _ => State::common(&under.iter().collect::<Vec<_>>()),
        };
        if j.dead {
            return vec![Fact::Ge(Lin::k(-1))];
        }
        (j.facts.iter().cloned())
            .chain(j.unshared(known.st))
            .filter(|c| !known.states(c))
            .map(Fact::Ge)
            .chain((j.ne.iter().filter(|d| !known.differs(d))).map(|d| Fact::Ne(d.clone())))
            .collect()
    }
}

/// A state's facts and length axioms, with the strongest premise per term map
/// (the least constant).
pub struct Prover<'a> {
    st: &'a State,
    /// The lengths the facts name, sorted. The premises are `best`, then the
    /// axioms of these.
    lengths: Vec<Term>,
    /// For each term list, the fact with the least constant, in order of the
    /// terms. It proves what each other fact of its list does.
    best: Vec<&'a Lin>,
}

/// A premise of a search: a fact of the state, or a length axiom held
/// inline ([`axiom`]).
#[derive(Clone, Copy)]
enum Prem<'a> {
    Fact(&'a Lin),
    Axiom([(Term, i64); 1], i64),
}

impl Prem<'_> {
    fn terms(&self) -> &[(Term, i64)] {
        match self {
            Prem::Fact(l) => &l.terms,
            Prem::Axiom(t, _) => t,
        }
    }

    fn c(&self) -> i64 {
        match self {
            Prem::Fact(l) => l.c,
            Prem::Axiom(_, c) => *c,
        }
    }

    fn lin(&self) -> Lin {
        Lin {
            terms: self.terms().to_vec(),
            c: self.c(),
        }
    }
}

/// The axiom of the length `t` with coefficient `k`, one or minus one:
/// `t >= 0`, or `LEN_MAX - t >= 0`.
fn axiom(t: Term, k: i64) -> Prem<'static> {
    Prem::Axiom([(t, k)], if k < 0 { LEN_MAX } else { 0 })
}

/// The axiom whose terms are `terms`, when they are one length `has` holds
/// with coefficient one or minus one.
fn axiom_on(terms: &[(Term, i64)], has: impl Fn(Term) -> bool) -> Option<Prem<'static>> {
    match *terms {
        [(t, k)] if t.is_length() && matches!(k, 1 | -1) && has(t) => Some(axiom(t, k)),
        _ => None,
    }
}

impl<'a> Prover<'a> {
    /// Whether the state proves `l != 0`: it holds it ([`State::differs`]),
    /// or a bound keeps `l` above or below zero.
    pub fn differs(&self, l: &Lin) -> bool {
        let off = |e: Option<Lin>| (e.and_then(|e| e.plus(-1))).is_some_and(|e| self.proves(&e));
        self.st.differs(l) || off(Some(l.clone())) || off(l.scale(-1))
    }

    /// The premises of a search for `g`: the facts, the axioms of their
    /// lengths, then those of `g`'s own lengths, which may appear in no fact.
    fn premises<'g>(&'g self, g: &'g Lin) -> impl Iterator<Item = Prem<'a>> + 'g {
        let axioms = |t: &Term| [axiom(*t, 1), axiom(*t, -1)];
        (self.best.iter().map(|p| Prem::Fact(p)))
            .chain(self.lengths.iter().flat_map(axioms))
            .chain(
                (g.terms.iter().map(|(t, _)| t))
                    .filter(|t| t.is_length())
                    .flat_map(axioms),
            )
    }

    /// [`Prover::ge0`] with one premise more: a premise that names the
    /// goal's first term, then the rest by `ge0`. Some premise of a sum names
    /// each of the goal's terms, so no chain of three is missed for that
    /// choice. The walk asks it only of a check's goal and of a shrink's
    /// receiver being non-empty: asked at every join and loop head too, it
    /// cost `elide: summaries` 7.6 times its allocations.
    pub fn ge0_deep(&self, goal: &Lin) -> Option<Cert> {
        if let Some(c) = self.ge0(goal) {
            return Some(c);
        }
        let g = self.st.norm(goal)?;
        let (first, _) = *g.terms.first()?;
        let named = self
            .premises(&g)
            .filter(|p| p.terms().iter().any(|(t, _)| *t == first));
        for p in named {
            let mut d = Lin::k(0);
            if g.add_scaled_into(p.terms(), p.c(), -1, &mut d).is_none() {
                continue;
            }
            if let Some(Cert::Sum { uses, slack }) = self.ge0(&d) {
                let uses = std::iter::once((1, p.lin())).chain(uses).collect();
                return Some(Cert::Sum { uses, slack });
            }
        }
        None
    }

    /// The least value of `l` the state proves, when it is above `-EXACT`:
    /// the slack of `l + EXACT >= 0`, checked again as a goal of its own.
    pub fn least(&self, l: &Lin) -> Option<i64> {
        let Cert::Sum { slack, .. } = self.ge0(&l.plus(EXACT)?)? else {
            return None;
        };
        let m = slack.checked_sub(EXACT)?;
        let g = l.plus(m.checked_neg()?)?;
        self.ge0(&g)
            .is_some_and(|c| c.verify(self.st, &g))
            .then_some(m)
    }

    /// [`State::ge0`], over the index.
    pub fn ge0(&self, goal: &Lin) -> Option<Cert> {
        if self.st.dead {
            return Some(Cert::Dead);
        }
        let sum = |uses: &[(i64, Prem)], slack| {
            let uses: Vec<_> = uses.iter().map(|(k, p)| (*k, p.lin())).collect();
            (uses, slack)
        };
        let (by, (mut uses, mut slack)) = self.prove(goal, sum)?;
        // The divided goal's sum, `by` times, with what the floor dropped.
        if by > 1 {
            for (k, _) in &mut uses {
                *k = k.checked_mul(by)?;
            }
            let dropped = self.st.norm(goal)?.c.rem_euclid(by);
            slack = slack.checked_mul(by)?.checked_add(dropped)?;
        }
        Some(Cert::Sum { uses, slack })
    }

    /// Whether [`Prover::ge0`] proves `goal`, without its certificate.
    pub fn proves(&self, goal: &Lin) -> bool {
        self.st.dead || self.prove(goal, |_, _| ()).is_some()
    }

    /// Whether one premise proves `goal`. A fact only a chain proves is
    /// still a premise a longer goal may need, because the search chains at
    /// most two.
    pub fn states(&self, goal: &Lin) -> bool {
        self.st.dead
            || (self.st.norm(goal)).is_some_and(|g| {
                (g.is_const() && g.c >= 0) || self.one(&g, &g.terms, g.c).is_some()
            })
    }

    /// The search of [`Prover::ge0`]: `done` of the premises and the slack it
    /// found, with the factor it divided the goal by, one when none. A goal
    /// whose coefficients share a factor is also asked divided by it:
    /// `2k - 1 >= 0` as `k - 1 >= 0`.
    fn prove<R>(
        &self,
        goal: &Lin,
        done: impl Fn(&[(i64, Prem<'a>)], i64) -> R,
    ) -> Option<(i64, R)> {
        if let Some(r) = self.search(goal, &done) {
            return Some((1, r));
        }
        let g = self.st.norm(goal)?;
        let by = (g.terms.iter()).fold(0, |d, (_, k)| gcd(d, k.unsigned_abs()));
        let by = i64::try_from(by).ok().filter(|b| *b > 1)?;
        let terms = g.terms.iter().map(|&(t, k)| (t, k / by)).collect();
        let divided = Lin {
            terms,
            c: g.c.div_euclid(by),
        };
        Some((by, self.search(&divided, &done)?))
    }

    /// The premise of a search for `g` whose terms are `terms` with the
    /// least constant, when that constant is at most `c`: a fact, or the
    /// axiom of a length a fact or `g` names. The first on a tie.
    fn one(&self, g: &Lin, terms: &[(Term, i64)], c: i64) -> Option<Prem<'a>> {
        let at = (self.best).binary_search_by(|p| p.terms.as_slice().cmp(terms));
        let fact = at.ok().map(|i| Prem::Fact(self.best[i]));
        let indexed = axiom_on(terms, |t| self.lengths.binary_search(&t).is_ok());
        let indexed = fact
            .into_iter()
            .chain(indexed)
            .reduce(|m, p| if p.c() < m.c() { p } else { m });
        indexed
            .into_iter()
            .chain(axiom_on(terms, |t| g.coef(t) != 0))
            .find(|p| p.c() <= c)
    }

    /// Proves `goal >= 0` from at most two premises, or from one premise and
    /// a length axiom for each length the rest names, and answers `done` of
    /// the premises, each taken a whole number of times, and the slack.
    fn search<R>(&self, goal: &Lin, done: impl Fn(&[(i64, Prem<'a>)], i64) -> R) -> Option<R> {
        let g = self.st.norm(goal)?;
        if g.is_const() {
            return (g.c >= 0).then(|| done(&[], g.c));
        }
        let one = |terms: &[(Term, i64)], c: i64| self.one(&g, terms, c);
        if let Some(p) = one(&g.terms, g.c) {
            return Some(done(&[(1, p)], g.c - p.c()));
        }
        let length = |(t, k): &(Term, i64)| t.is_length() && matches!(k, 1 | -1);
        let mut d = Lin::k(0);
        for p in self.premises(&g) {
            if g.add_scaled_into(p.terms(), p.c(), -1, &mut d).is_none() {
                continue;
            }
            if let Some(q) = one(&d.terms, d.c) {
                return Some(done(&[(1, p), (1, q)], d.c - q.c()));
            }
            // A rest whose coefficients share a factor takes one premise that many times:
            // `off + 4t` from `off >= 0` and four times `t >= 0`, and `3w - 3x - 3` from
            // three times `x < w`. No such rest is one over lengths alone, below.
            let by = (d.terms.iter()).fold(0, |by, (_, k)| gcd(by, k.unsigned_abs()));
            if let Some(by) = i64::try_from(by).ok().filter(|b| *b > 1) {
                d.terms.iter_mut().for_each(|(_, k)| *k /= by);
                let q = one(&d.terms, d.c.div_euclid(by));
                let slack = q.and_then(|q| d.c.checked_sub(q.c().checked_mul(by)?));
                if let (Some(q), Some(slack)) = (q, slack) {
                    return Some(done(&[(1, p), (by, q)], slack));
                }
                continue;
            }
            // A rest over lengths alone, each with coefficient one or minus
            // one, takes one axiom per length: `i <= a - b` gives
            // `i <= LEN_MAX`.
            if !d.terms.iter().all(length) {
                continue;
            }
            let rest = d.terms.iter().map(|&(t, k)| axiom(t, k));
            let slack = rest.clone().try_fold(d.c, |c, a| c.checked_sub(a.c()));
            if let Some(slack) = slack.filter(|s| *s >= 0) {
                let uses: Vec<_> = std::iter::once(p).chain(rest).map(|u| (1, u)).collect();
                return Some(done(&uses, slack));
            }
        }
        None
    }
}

/// What `q = a / k` states besides `0 <= q <= a`, for `a >= 0` and a literal
/// `k >= 2`: `k*q <= a`, `a - k*q <= k - 1`, and `q <= a - 1` where
/// `positive` says `a >= 1`. Truncated division is floor division for
/// `a >= 0`, and `k*q` is at most `a`, so no sum wraps.
pub fn divided(a: &Lin, q: &Lin, k: i64, positive: bool) -> Vec<Lin> {
    if k < 2 {
        return Vec::new();
    }
    let rest = q.scale(k).and_then(|kq| a.sub(&kq));
    let top = rest.as_ref().and_then(|r| r.scale(-1)?.plus(k - 1));
    let below = (a.plus(-1).filter(|_| positive)).and_then(|b| b.sub(q));
    [rest, top, below].into_iter().flatten().collect()
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// `l` or `-l`, whichever has a positive first coefficient: the one form a
/// state stores `l != 0` in.
fn canon(l: Lin) -> Option<Lin> {
    match l.terms.first() {
        Some((_, k)) if *k < 0 => l.scale(-1),
        _ => Some(l),
    }
}

/// `len >= 0` and `LEN_MAX - len >= 0` for every length among `terms`.
fn axioms(terms: impl Iterator<Item = Term>) -> Vec<Lin> {
    (terms.filter(|t| t.is_length()))
        .flat_map(|t| [axiom(t, 1), axiom(t, -1)])
        .map(|p| p.lin())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Src = Src {
        kind: Premise::Passed,
        line: 0,
    };

    fn v(n: u32) -> Lin {
        Lin::of(Term::Val(Name(n)))
    }

    /// Every fact of [`divided`] holds of `a / k` for `k` in 2 to 32 and `a`
    /// in 0 to 4,999 and the 64 values below `2^62`.
    #[test]
    fn the_division_facts_hold_by_brute_force() {
        let at = |l: &Lin, a: i64, q: i64| {
            (l.terms.iter()).fold(i128::from(l.c), |s, &(t, k)| {
                s + i128::from(k) * i128::from(if t == Term::Val(Name(0)) { a } else { q })
            })
        };
        for k in 2..=32 {
            for a in (0..5000).chain((0..64).map(|j| (1i64 << 62) - j)) {
                let facts = divided(&v(0), &v(1), k, a >= 1);
                assert_eq!(facts.len(), 2 + usize::from(a >= 1));
                for f in &facts {
                    assert!(at(f, a, a / k) >= 0, "{f:?} fails at a = {a}, k = {k}");
                }
            }
        }
    }

    #[test]
    fn a_sum_that_overflows_is_no_form() {
        assert_eq!(Lin::k(i64::MAX).plus(1), None);
        assert_eq!(v(0).scale(i64::MIN).and_then(|l| l.scale(-1)), None);
    }

    #[test]
    fn a_goal_follows_from_two_facts_and_the_certificate_checks() {
        let mut st = State::default();
        // i >= 0, len(b) - i - 1 >= 0
        st.assume(&v(0), T);
        let len = Lin::of(Term::Len(Name(1)));
        st.assume(&len.sub(&v(0)).unwrap().plus(-1).unwrap(), T);
        let goal = Lin::k(1 << 40).sub(&v(0)).unwrap();
        let cert = st.ge0(&goal).expect("i < len <= LEN_MAX");
        assert!(cert.verify(&st, &goal));
        assert!(st.ge0(&v(0).plus(-1).unwrap()).is_none());
    }

    #[test]
    fn a_fact_over_two_lengths_bounds_its_value_by_their_axioms() {
        let mut st = State::default();
        // len(a) - len(b) - i >= 0
        let (a, b) = (Lin::of(Term::Len(Name(1))), Lin::of(Term::Len(Name(2))));
        st.assume(&a.sub(&b).and_then(|d| d.sub(&v(0))).unwrap(), T);
        let goal = Lin::k(LEN_MAX).sub(&v(0)).unwrap();
        let cert = st.ge0(&goal).expect("i <= len(a) <= LEN_MAX");
        assert!(cert.verify(&st, &goal));
        assert!(st.ge0(&goal.plus(-1).unwrap()).is_none());
    }

    #[test]
    fn the_logic_kernel_refuses_a_sum_that_leaves_a_term_or_a_negative_constant() {
        let mut st = State::default();
        st.assume(&v(0), T);
        let cert = Cert::Sum {
            uses: vec![(1, v(0))],
            slack: 0,
        };
        assert!(cert.verify(&st, &v(0).plus(5).unwrap()));
        assert!(!cert.verify(&st, &v(0).plus(-1).unwrap()));
        assert!(!cert.verify(&st, &v(0).scale(2).unwrap()));
    }

    #[test]
    fn a_divided_goal_is_the_sum_with_what_the_floor_dropped() {
        let mut st = State::default();
        let [a, b] = [0, 1].map(|n| v(n).plus(-1).unwrap());
        st.assume(&a, T);
        st.assume(&b, T);
        // 3x + 3y - 5 >= 0 divided by 3 is x + y - 2 >= 0, the constant
        // floored.
        let sum = v(0).scale(3).and_then(|g| g.sub(&v(1).scale(-3)?));
        let goal = sum.and_then(|g| g.plus(-5)).unwrap();
        let cert = st.ge0(&goal).unwrap();
        let sum = Cert::Sum {
            uses: vec![(3, a), (3, b)],
            slack: 1,
        };
        assert_eq!(cert, sum);
        assert!(cert.verify(&st, &goal));
        // 3x + 3y - 7 >= 0 floors to x + y - 3 >= 0, which the two do not give.
        let less = goal.plus(-2).unwrap();
        assert!(st.ge0(&less).is_none());
        assert!(!cert.verify(&st, &less));
    }

    #[test]
    fn a_certificate_with_a_premise_the_state_lacks_fails() {
        let st = State::default();
        let cert = Cert::Sum {
            uses: vec![(1, v(0))],
            slack: 0,
        };
        assert!(!cert.verify(&st, &v(0)));
    }

    #[test]
    fn a_kill_restates_through_an_exact_definition() {
        let mut st = State::default();
        st.assume(&v(0), T);
        st.define(Term::Val(Name(1)), &v(0).plus(1).unwrap(), T);
        st.kill(Name(0));
        assert!(st.ge0(&v(1).plus(-1).unwrap()).is_some());
    }

    #[test]
    fn a_kill_forgets_a_defined_field_length() {
        let mut st = State::default();
        let col = Term::Col(Name(0), 1);
        st.define(col, &Lin::k(3), T);
        st.kill(Name(0));
        assert!(st.ge0(&Lin::of(col).plus(-3).unwrap()).is_none());
    }

    #[test]
    fn a_kill_of_a_length_keeps_its_axioms_on_the_rename() {
        let mut st = State::default();
        st.define(Term::Val(Name(0)), &Lin::of(Term::Len(Name(1))), T);
        st.kill(Name(1));
        assert!(st.ge0(&v(0)).is_some());
    }

    #[test]
    fn a_shrink_by_at_most_one_keeps_the_old_length_as_a_bound() {
        let mut st = State::default();
        let len = Lin::of(Term::Len(Name(1)));
        st.define(Term::Val(Name(0)), &len, T);
        st.shift(Term::Len(Name(1)), Some(-1), Some(0));
        assert!(st.ge0(&v(0).sub(&len).unwrap()).is_some());
        assert!(st.ge0(&len.sub(&v(0)).unwrap().plus(1).unwrap()).is_some());
        assert!(st.ge0(&len.sub(&v(0)).unwrap()).is_none());
    }

    #[test]
    fn an_elimination_keeps_the_sum_of_opposite_bounds() {
        let mut st = State::default();
        // j - w >= 0 and w >= 0 give j >= 0 once w is gone.
        st.assume(&v(0).sub(&v(1)).unwrap(), T);
        st.assume(&v(1), T);
        st.eliminate(Name(1));
        assert!(st.facts.iter().all(|f| !f.mentions_name(Name(1))));
        assert!(st.ge0(&v(0)).is_some());
    }

    #[test]
    fn an_elimination_keeps_a_conditions_sum_with_the_state() {
        let mut st = State::default();
        // Where c is true, len(a) - w - 1 >= 0; with w >= 0, len(a) - 1 >= 0
        // once w is gone.
        let len = Lin::of(Term::Len(Name(0)));
        st.assume(&v(1), T);
        let side = vec![Fact::Ge(len.sub(&v(1)).unwrap().plus(-1).unwrap())];
        st.conds.insert(Name(2), Sides::from((side, Vec::new())));
        st.eliminate(Name(1));
        assert_eq!(st.conds[&Name(2)].0, [Fact::Ge(len.plus(-1).unwrap())]);
    }

    #[test]
    fn a_join_keeps_only_what_every_branch_proves() {
        let (mut a, mut b) = (State::default(), State::default());
        a.assume(&v(0).plus(-2).unwrap(), T);
        b.assume(&v(0).plus(-1).unwrap(), T);
        let j = State::join(&mut [a, b]);
        assert!(j.ge0(&v(0).plus(-1).unwrap()).is_some());
        assert!(j.ge0(&v(0).plus(-2).unwrap()).is_none());
    }

    #[test]
    fn a_join_of_constants_keeps_the_values_between_out() {
        let at = |c: i64| {
            let mut s = State::default();
            s.define(Term::Val(Name(0)), &Lin::k(c), T);
            s
        };
        let inner = State::join(&mut [at(0), at(4)]);
        let mut j = State::join(&mut [at(2), at(3), inner]);
        assert!(j.ge0(&Lin::k(4).sub(&v(0)).unwrap()).is_some());
        j.differ(&v(0), T);
        assert!(j.ge0(&v(0).plus(-2).unwrap()).is_some());
        assert!(j.ge0(&v(0).plus(-3).unwrap()).is_none());
    }

    /// A callee's facts join the caller's state as premises, so the order in
    /// which summaries settle must not decide a proof: a fact added to a
    /// state never loses a goal it proved.
    #[test]
    fn more_facts_never_lose_a_proof() {
        let len = |n: u32| Lin::of(Term::Len(Name(n)));
        let facts = [
            v(0),
            v(1).plus(-1).unwrap(),
            len(2).sub(&v(0)).unwrap().plus(-1).unwrap(),
            v(0).sub(&v(1)).unwrap(),
            len(2).sub(&v(1)).unwrap(),
            Lin::k(5).sub(&v(1)).unwrap(),
        ];
        let goals = [
            v(0),
            v(1),
            len(2).sub(&v(0)).unwrap(),
            len(2).sub(&v(1)).unwrap().plus(-1).unwrap(),
            Lin::k(LEN_MAX).sub(&v(0)).unwrap(),
            Lin::k(4).sub(&v(1)).unwrap(),
            v(0).sub(&v(1)).unwrap().plus(1).unwrap(),
        ];
        // Every subset of the facts, against every superset of it.
        for small in 0u32..1 << facts.len() {
            let mut st = State::default();
            (0..facts.len())
                .filter(|i| small & 1 << i != 0)
                .for_each(|i| st.assume(&facts[i], T));
            for big in (0u32..1 << facts.len()).filter(|b| b & small == small) {
                let mut more = st.clone();
                (0..facts.len())
                    .filter(|i| big & 1 << i != 0)
                    .for_each(|i| more.assume(&facts[i], T));
                for g in &goals {
                    if st.ge0(g).is_some() {
                        let cert = more
                            .ge0(g)
                            .expect("a superset of the facts proves the goal");
                        assert!(cert.verify(&more, g));
                    }
                }
            }
        }
    }
}
