//! The proof that a body ends as it must, over std/logic/body-model's model of one.
//!
//! [`prove`] writes the body's statements as a `Step` of the model, walks them
//! forward from a state whose every word and array is a local of the logic,
//! and builds the proof of `wp`, the condition std/logic/body-model's `runs` shows
//! enough. Each value the walk holds is kept three ways: the logic's term, its
//! shape over atoms, and its polynomial, by which the search finds each
//! certificate. Nothing the search does is trusted: the kernel checks the
//! proof whole.
//!
//! What is trusted is the `Step` itself: that it does what the body does, and
//! that each `Suppose` in it holds of every run.

use std::collections::BTreeMap;
use std::rc::Rc;
use vyrn_frontend::hash::{QuickMap, QuickSet};

use vyrn_frontend::core::check::{Raises, Site};
use vyrn_frontend::prelude::Role;
use vyrn_frontend::prof;
use vyrn_frontend::trap::Rule;
use vyrn_frontend::types::impl_method_name;
use vyrn_logic::{Expr, ExprId, Name, Store};

use crate::model::{self, Atomic, Calc, Ex, Logic, Poly, Quant, Stmt, Typing, LENGTHS};
use crate::vcgen::{self, Ob, Reach};

mod arrays;
mod claims;
mod elements;
mod goals;
mod lower;
mod search;
mod state;
mod terms;
mod walking;

pub use lower::*;
use state::*;
use walking::*;

pub mod run;

/// The model's image: its definitions with their values, its theorems by
/// their statements.
static BODY: &[u8] = include_bytes!("../../vyrn-logic/logic/body.image");

/// Runs `f` over the model. Each proof that runs beside another has a copy of
/// its own, kept for the next, so a process loads as many as run at once.
pub(crate) fn with_logic<T>(f: impl FnOnce(&mut Logic) -> T) -> T {
    static IDLE: std::sync::Mutex<Vec<Logic>> = std::sync::Mutex::new(Vec::new());
    let idle = || {
        IDLE.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let kept = idle().pop();
    let mut logic = kept.unwrap_or_else(|| {
        let _p = vyrn_frontend::prof::phase("logic: load");
        Logic::from_image(BODY).expect("body.image is an image vyrn_logic wrote")
    });
    let out = f(&mut logic);
    idle().push(logic);
    out
}

/// What a value is built of, as `std.logic.arithmetic.Signed` reads it.
#[derive(Debug)]
enum Shape {
    Num(u128),
    Atom(usize),
    Plus(Rc<Shape>, Rc<Shape>),
    Minus(Rc<Shape>, Rc<Shape>),
    Times(Rc<Shape>, Rc<Shape>),
}

/// A word: its term, its shape and its polynomial over the atoms.
#[derive(Clone, Debug)]
struct Val {
    e: ExprId,
    shape: Rc<Shape>,
    /// Shared, as a search copies the facts it reads.
    poly: Rc<Poly>,
}

/// How each value of an array compares with the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// It is at least that one.
    Rises,
    /// It is at most that one.
    Falls,
    /// The relation, an order's `before`, does not put it before that one.
    Level(usize),
}

/// What a quantified fact says of neighbours, the later one read `high` past
/// what the fact binds.
struct Link {
    way: Way,
    high: i128,
    /// Whether that is all the fact says: neighbours in strict order say
    /// more.
    whole: bool,
}

/// A condition a word may be the value of.
#[derive(Clone, Debug)]
enum Cond {
    Less(Val, Val),
    Same(Val, Val),
    Not(Val),
    Rel(usize, Val, Val),
}

/// What an atom is.
#[derive(Clone, Debug)]
enum What {
    /// A word nothing is known of.
    Word,
    /// `flag` of the `Bool` term.
    Flag(ExprId, Cond),
    Count(usize),
    At(usize, Val),
    /// The quotient of the word by a literal from 1 up.
    Quotient(Val, u64),
}

/// An array: its term and the write that made it.
#[derive(Clone, Debug)]
enum Write {
    Base,
    Put(usize, Val, Val),
    Push(usize, Val),
    Pop(usize),
}

/// What a proof of the walk's context states.
#[derive(Clone, Debug)]
enum Fact {
    /// The first at most the second, and their difference.
    Le(Val, Val, Rc<Poly>),
    /// `a != b`.
    Apart(Val, Val),
    /// An array each value of which, from the first bound below the second,
    /// is at least the one before it, or at most where it falls.
    Steps(usize, Way, Val, Val),
    /// A quantified claim, over the state it was made at.
    Every(Rc<Quant>, Rc<State>, Option<Val>),
    /// Each element of the array is within `[lo, hi)`.
    Elems(usize, (i128, i128)),
}

/// What a refusal spells of a body: a local, the length of an array, or the
/// element of one at an index.
pub enum Part {
    Word(usize),
    Count(usize),
    At(usize, String),
}

#[derive(Clone)]
enum Next<'a> {
    /// The statements after, under what follows them.
    List(&'a [Do], Rc<Posts<'a>>),
    /// The invariant of the loop of that number.
    Holds(usize, &'a [Poly], &'a [Quant]),
    /// Nothing gets here: a body's end, or a jump out of no loop.
    Never,
}

/// The constants the walk writes on every step.
struct Names {
    int: ExprId,
    list_int: ExprId,
    bool_ty: ExprId,
    yes: ExprId,
    no: ExprId,
    eq: ExprId,
    and: ExprId,
    and_name: Name,
    and_intro: ExprId,
    /// `true == true` and its proof.
    truth: ExprId,
    refl: ExprId,
    less: ExprId,
    same: ExprId,
    add: ExprId,
    sub: ExprId,
    mul: ExprId,
    at: ExprId,
    count: ExprId,
    flag: ExprId,
    world: ExprId,
    state: ExprId,
}

/// What the relations of every world a proof is of keep.
#[derive(Clone, Copy, PartialEq)]
enum Law {
    /// The relation holds one way at most.
    OneWay(usize),
    /// What the relation does not put before chains.
    Level(usize),
    /// The first is the second, then the third among the pairs that ties.
    InTurn(usize, usize, usize),
    /// The first is the second with its operands turned round.
    Turned(usize, usize),
}

struct Walk<'a> {
    lg: &'a mut Logic,
    n: Names,
    w: ExprId,
    typing_of: &'a Typing,
    /// Each law with its proof, a premise of the whole statement.
    laws: Vec<(Law, ExprId)>,
    /// The result's slot.
    r: usize,
    post: &'a [Quant],
    slots: &'a [usize],
    arrays: &'a [usize],
    atoms: Vec<(ExprId, What)>,
    atom_of: QuickMap<ExprId, usize>,
    seqs: Vec<(ExprId, Write)>,
    facts: Vec<(ExprId, Fact)>,
    /// The fact that states each order, by its difference.
    order_of: vyrn_logic::FxMap<Rc<Poly>, usize>,
    /// How many facts, from the first, are known to agree.
    quiet: usize,
    /// What the facts already say of an atom, and each quantified fact read
    /// at a value.
    said: Said,
    /// The type of each local.
    locals: Vec<ExprId>,
    /// Each list of statements as a `Step`.
    steps: QuickMap<(*const Do, usize), ExprId>,
    /// The obligation the walk shows now, the check row it is of and which of
    /// the row's facts, or of the loop's invariant's.
    ob: Ob,
    row: Option<Site>,
    nth: usize,
    /// The candidate each entry of each loop's invariant is, `None` for the
    /// clause's own.
    tags: &'a [Vec<Option<usize>>],
    /// What a certificate for an obligation may read.
    reach: &'a dyn Fn(Ob) -> Reach,
    /// The goals no certificate closed. Past one the walk goes on with a proof
    /// the kernel never sees.
    failed: Vec<Miss>,
    /// Each obligation the walk met.
    met: Vec<Ob>,
    /// Whether the walk only names its goals: it searches for no proof.
    naming: bool,
    /// How the body spells a name's part.
    say: &'a dyn Fn(Part) -> Option<String>,
    /// Whether a local holds a length.
    length: &'a dyn Fn(usize) -> bool,
    /// The local each atom is a value of.
    word_of: QuickMap<usize, usize>,
    /// How many atoms and arrays there are where the body starts.
    entry: (usize, usize),
    /// The atoms a refusal spells.
    spells: std::cell::RefCell<std::collections::BTreeSet<usize>>,
    /// The spelling of each atom a refusal must tell from another.
    apart: QuickMap<usize, String>,
    /// The array each term is a value of.
    array_of: QuickMap<usize, usize>,
    /// The proofs a type's bounds are read from, which a refusal leaves out.
    typing: QuickSet<ExprId>,
    /// The candidates among them, each by its loop.
    lost: std::collections::BTreeSet<(usize, usize)>,
    /// Whether the goal is a guessed bound of each element of an array. Most
    /// are wrong, and one that holds is linear: no product of facts shows it.
    guess: bool,
    /// How many facts its searches have read.
    work: usize,
    /// How many they may.
    most: usize,
    /// [`Claim::every`].
    every: bool,
    /// The splits left to the leaf's search.
    tries: usize,
    /// What the cases the search is in suppose.
    supposed: Vec<ExprId>,
    /// The goals this leaf's search failed to show without another split,
    /// each with what its cases supposed, sorted: two cases one inside the
    /// other suppose the same in either order.
    dead: QuickSet<(ExprId, ExprId, Vec<ExprId>)>,
}

type Res<T> = Option<T>;

/// What a leaf's search has already added, in order, so that a scope can
/// forget what it added itself.
#[derive(Default)]
struct Said {
    order: Vec<(usize, usize)>,
    set: vyrn_logic::FxSet<(usize, usize)>,
}

/// Atoms, each once, in the order met.
#[derive(Default)]
struct Seen {
    met: Vec<usize>,
    has: Vec<bool>,
}

impl Seen {
    fn has(&self, x: usize) -> bool {
        self.has.get(x).is_some_and(|h| *h)
    }

    fn add(&mut self, x: usize) {
        if self.has.len() <= x {
            self.has.resize(x + 1, false);
        }
        if !std::mem::replace(&mut self.has[x], true) {
            self.met.push(x);
        }
    }
}

impl Said {
    fn contains(&self, x: &(usize, usize)) -> bool {
        self.set.contains(x)
    }

    fn push(&mut self, x: (usize, usize)) {
        if self.set.insert(x) {
            self.order.push(x);
        }
    }

    fn len(&self) -> usize {
        self.order.len()
    }

    fn truncate(&mut self, n: usize) {
        for x in self.order.drain(n..) {
            self.set.remove(&x);
        }
    }
}

/// How many conditions a leaf may split on, one inside another.
const SPLITS: usize = 3;

/// How many splits a leaf's whole search tries.
const TRIES: usize = 200;

/// The most facts the searches of one walk read, counted once for each
/// search, and [`STEP`] for each step it takes: a body past it is left to the
/// fact walk.
pub const WORK: usize = 1 << 20;

/// What one step of a path costs of [`WORK`].
const STEP: usize = 16;

/// Marks a fact whose claim is read, in place of an atom.
const OPENED: usize = usize::MAX;

/// Marks what an atom itself says, in place of a fact.
const ATOM: usize = usize::MAX;
/// The first of `said` for three values an order compares: below every
/// `ATOM - i`.
const BETWEEN: usize = usize::MAX / 2;

/// How a refusal spells a value with no name in Vyrn.
const ANY: &str = "any value";

/// The most names [`Walk::breaks`] gives values to, and the most values it
/// tries.
const WITNESS: usize = 6;
const TRIED: usize = 20_000;

const MODEL: &str = "std.logic.body-model";

/// `Int`'s operation of the protocol of `role`, which `module` gives it.
fn on_int(lg: &mut Logic, module: &str, role: Role) -> ExprId {
    let (_, int) = (vyrn_logic::INT[0].rsplit_once('.')).expect("a path in a module");
    let member = impl_method_name(role.name(), int, role.member(0));
    lg.k(&format!("{module}.{member}"), 0)
}

impl<'a> Walk<'a> {
    fn new(lg: &'a mut Logic, c: &Claim<'a>, slots: &'a [usize], arrays: &'a [usize]) -> Walk<'a> {
        let int = lg.k(vyrn_logic::INT[0], 0);
        let (yes, no) = (lg.bool(true), lg.bool(false));
        let bool_ty = lg.k(vyrn_logic::BOOL, 0);
        let st = lg.store();
        let eq = st.name(vyrn_logic::EQ);
        let zero = st.zero();
        let eq = st.cnst(eq, &[zero]);
        let truth = st.apps(eq, &[bool_ty, yes, yes]);
        let n = Names {
            int,
            list_int: lg.app(vyrn_logic::LIST, 1, &[int]),
            bool_ty,
            yes,
            no,
            eq,
            and: lg.k(vyrn_logic::AND, 0),
            and_name: lg.store().name(vyrn_logic::AND),
            and_intro: lg.k(vyrn_logic::AND_INTRO, 0),
            truth,
            refl: lg.refl_true(),
            less: on_int(lg, vyrn_logic::ARITH, Role::Ord),
            same: on_int(lg, vyrn_logic::LAWFUL, Role::Eq),
            add: on_int(lg, vyrn_logic::ARITH, Role::Add),
            sub: on_int(lg, vyrn_logic::ARITH, Role::Sub),
            mul: on_int(lg, vyrn_logic::ARITH, Role::Mul),
            at: lg.k(&format!("{MODEL}.at"), 0),
            count: lg.k(&format!("{MODEL}.count"), 0),
            flag: lg.k(&format!("{MODEL}.flag"), 0),
            state: lg.k(&format!("{MODEL}.State"), 0),
            world: lg.k(&format!("{MODEL}.World"), 0),
        };
        Walk {
            w: n.world,
            typing_of: c.typing,
            laws: Vec::new(),
            lg,
            n,
            r: c.r,
            post: c.post,
            ob: Ob::Never,
            row: None,
            nth: 0,
            tags: c.tags,
            reach: c.reach,
            lost: Default::default(),
            guess: false,
            work: 0,
            most: c.most,
            every: c.every,
            slots,
            arrays,
            atoms: Vec::new(),
            atom_of: QuickMap::default(),
            seqs: Vec::new(),
            facts: Vec::new(),
            order_of: Default::default(),
            quiet: 0,
            said: Said::default(),
            locals: Vec::new(),
            steps: QuickMap::default(),
            failed: Vec::new(),
            met: Vec::new(),
            naming: false,
            say: c.say,
            length: c.length,
            word_of: QuickMap::default(),
            entry: (0, 0),
            spells: Default::default(),
            apart: QuickMap::default(),
            array_of: QuickMap::default(),
            typing: QuickSet::default(),
            tries: 0,
            supposed: Vec::new(),
            dead: QuickSet::default(),
        }
    }

    /// The laws of the body's relations, each with the local that proves it.
    fn laws_given(&mut self) -> Vec<(Law, ExprId)> {
        let t = self.typing_of;
        let one_way = t.o.iter().map(|k| Law::OneWay(*k));
        let in_turn = t.t.iter().map(|(t, (a, b))| Law::InTurn(*t, *a, *b));
        let level = t.o.iter().map(|k| Law::Level(*k));
        let turned = t.d.iter().map(|(t, a)| Law::Turned(*t, *a));
        let laws: Vec<Law> = (one_way.chain(in_turn).chain(level))
            .chain(turned)
            .collect();
        (laws.into_iter())
            .map(|law| {
                let rel = self.relations();
                let (name, ks) = match law {
                    Law::OneWay(k) => ("oneWay", vec![k]),
                    Law::Level(k) => ("level", vec![k]),
                    Law::InTurn(t, a, b) => ("inTurn", vec![t, a, b]),
                    Law::Turned(t, a) => ("reverseOf", vec![t, a]),
                };
                let ks = ks.into_iter().map(|k| self.lg.nat(k as u64));
                let args: Vec<ExprId> = std::iter::once(rel).chain(ks).collect();
                let p = self.model(name, &args);
                (law, self.local(p))
            })
            .collect()
    }

    /// The statement and the proof for the whole body: in every honest world
    /// whose relations keep the body's laws, from every state, a run of any
    /// length ends as `post` asks.
    fn whole(&mut self, ds: &[Do]) -> Res<(ExprId, ExprId)> {
        self.w = self.local(self.n.world);
        let honest = self.model("honest", &[self.w]);
        let honest = self.local(honest);
        self.laws = self.laws_given();
        let step = self.steps(ds)?;
        // What a return owes, and what nothing else may do.
        let v = self.local(self.n.int);
        let v_val = self.atom(v, What::Word);
        let (t, any) = self.any_state();
        let gave = self.claim(&[], self.post, &any, Some(&v_val))?;
        let gave = self.bind(false, &[v, t], gave);
        let (one, zero) = (self.num(1), self.num(0));
        let never = self.le(one.e, zero.e);
        let never = self.lg.store().lam(self.n.state, never);
        let end = || (never, Next::Never);
        let q = self.posts(end(), end(), end(), gave);
        let all: (Vec<usize>, Vec<usize>) = (self.slots.to_vec(), self.arrays.to_vec());
        let nat = self.lg.k(vyrn_logic::NAT[0], 0);
        let none = State {
            words: vec![zero.clone(); all.0.len()],
            arrays: vec![0; all.1.len()],
            clock: nat,
        };
        let (s, locals) = self.forget(&all.0, &all.1, &none)?;
        self.entry = (self.atoms.len(), self.seqs.len());
        let fuel = self.local(nat);
        let wp = self.walk(ds, &s, &q)?;
        let at = self.state(&s);
        let run = self.model("outcomeOf", &[self.w, step, at, fuel]);
        // A body that owes nothing of its result shows it never traps.
        let (ends, proof) = match self.post.is_empty() {
            true => (
                self.model("untrapped", &[run]),
                self.model("trapFree", &[self.w, step, q.e, at, fuel, honest, wp]),
            ),
            false => (
                self.model("ends", &[run, q.e]),
                self.model("runs", &[self.w, step, honest, q.e, at, fuel, wp]),
            ),
        };
        let laws: Vec<ExprId> = self.laws.iter().map(|(_, h)| *h).collect();
        let binds = [&[self.w, honest], &laws[..], &locals[..], &[fuel]].concat();
        Some((
            self.bind(true, &binds, ends),
            self.bind(false, &binds, proof),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `let x = 7`, `return x`, which ends with no more than 8, and one that
    /// checks it is no more and so never traps: the kernel takes the proof for
    /// that statement alone. With 9 for the 7 in the statement, in the proof
    /// or in both, it refuses.
    #[test]
    fn a_tampered_proof_of_a_body_is_refused() {
        let most = || vec![Poly::var(1, -1).shift(8)];
        let row = Raises::Row(Rule::ArrayIndex);
        let set = Stmt::Set(0, Ex::Lit(7));
        let ret = Stmt::Ret(Ex::Var(0));
        let ends = [set.clone(), ret.clone()];
        let checks = [
            set,
            Stmt::Check(vec![Poly::var(0, -1).shift(8)], row, Vec::new()),
            ret,
        ];
        refuses_tampering(&ends, &[Quant::plain(most(), Vec::new())]);
        refuses_tampering(&checks, &[]);
    }

    fn refuses_tampering(ss: &[Stmt], post: &[Quant]) {
        let claim = Claim {
            ss,
            pre: &[],
            post,
            r: 1,
            typing: &Typing::default(),
            tags: &[],
            reach: &|_| Reach::Linear,
            most: WORK,
            every: false,
            say: &|_| None,
            length: &|_| false,
        };
        let checks = walk(&claim, |w, ds| {
            let (ty, proof) = w.whole(ds).expect("a proof");
            let mut nine = |e: ExprId| {
                let st = w.lg.store();
                st.replace(e, &mut |st, x, _| match st.node(x) {
                    Expr::Nat(i) if *st.nat_value(i) == 7u32.into() => {
                        Some(st.nat_lit(9u32.into()))
                    }
                    _ => None,
                })
            };
            let (ty9, proof9) = (nine(ty), nine(proof));
            assert!(ty9 != ty && proof9 != proof);
            [(ty, proof), (ty9, proof), (ty, proof9), (ty9, proof9)]
                .map(|(ty, proof)| w.lg.check(ty, proof).is_ok())
        });
        assert_eq!(checks, Some([true, false, false, false]));
    }
}
