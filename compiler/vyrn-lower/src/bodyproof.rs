//! The proof that a body ends as it must, over std/bodymodel's model of one.
//!
//! [`prove`] writes the body's statements as a `Step` of the model, walks them
//! forward from a state whose every word and array is a local of the logic,
//! and builds the proof of `wp`, the condition std/bodymodel's `runs` shows
//! enough. Each value the walk holds is kept three ways: the logic's term, its
//! shape over atoms, and its polynomial, by which the search finds each
//! certificate. Nothing the search does is trusted: the kernel checks the
//! proof whole.
//!
//! What is trusted is the `Step` itself: that it does what the body does, and
//! that each `Suppose` in it holds of every run.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use vyrn_frontend::core::check::{Raises, Site};
use vyrn_frontend::prelude::Role;
use vyrn_frontend::prof;
use vyrn_frontend::trap::Rule;
use vyrn_frontend::types::impl_method_name;
use vyrn_logic::{Expr, ExprId, Name, Store};

use crate::model::{self, Atomic, Calc, Ex, Logic, Poly, Quant, Stmt, Typing, LENGTHS};
use crate::vcgen::{self, Ob, Reach};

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

/// What a value is built of, as `std.arith.Signed` reads it.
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

/// The words and arrays of a point of the walk.
#[derive(Clone, Debug)]
struct State {
    words: Vec<Val>,
    arrays: Vec<usize>,
    clock: ExprId,
}

impl State {
    /// Whether both hold the same words and arrays.
    fn same(&self, other: &State) -> bool {
        self.arrays == other.arrays
            && (self.words.iter())
                .map(|v| v.e)
                .eq(other.words.iter().map(|v| v.e))
    }
}

/// A statement as the model has it: every one is one `Step`.
#[derive(Debug)]
enum Do {
    Set(usize, Ex),
    Put(usize, Ex, Ex),
    Push(usize, Ex),
    DropLast(usize),
    /// The words and arrays hold any value.
    Forget(Vec<usize>, Vec<usize>),
    Suppose(Vec<Poly>, Vec<Quant>),
    /// The words and the elements of the arrays keep the bounds of their
    /// types, `[lo, hi)`.
    Typed(Vec<Window>, Vec<Window>),
    Check(Vec<Poly>, Ob, Option<Site>),
    Ite(Ex, Vec<Do>, Vec<Do>),
    Loop {
        /// Which loop of the body it is, from 0 in source order.
        n: usize,
        inv: Vec<Poly>,
        quants: Vec<Quant>,
        words: Vec<usize>,
        arrays: Vec<usize>,
        body: Vec<Do>,
    },
    Break,
    Continue,
    Ret(Ex),
}

/// A word or an array, and the bounds it or its elements keep.
type Window = (usize, (i128, i128));

/// What each way of leaving a statement owes: the logic's term, and how the
/// walk proves it.
#[derive(Clone)]
struct Posts<'a> {
    e: ExprId,
    next: (ExprId, Next<'a>),
    broke: (ExprId, Next<'a>),
    again: (ExprId, Next<'a>),
    gave: ExprId,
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
    atom_of: HashMap<ExprId, usize>,
    seqs: Vec<(ExprId, Write)>,
    facts: Vec<(ExprId, Fact)>,
    /// How many facts, from the first, are known to agree.
    quiet: usize,
    /// What the facts already say of an atom, and each quantified fact read
    /// at a value.
    said: Said,
    /// The type of each local.
    locals: Vec<ExprId>,
    /// Each list of statements as a `Step`.
    steps: HashMap<(*const Do, usize), ExprId>,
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
    word_of: HashMap<usize, usize>,
    /// How many atoms and arrays there are where the body starts.
    entry: (usize, usize),
    /// The atoms a refusal spells.
    spells: std::cell::RefCell<std::collections::BTreeSet<usize>>,
    /// The spelling of each atom a refusal must tell from another.
    apart: HashMap<usize, String>,
    /// The array each term is a value of.
    array_of: HashMap<usize, usize>,
    /// The proofs a type's bounds are read from, which a refusal leaves out.
    typing: HashSet<ExprId>,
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
    dead: HashSet<(ExprId, ExprId, Vec<ExprId>)>,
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

const MODEL: &str = "std.bodymodel";

impl<'a> Walk<'a> {
    fn local(&mut self, ty: ExprId) -> ExprId {
        self.locals.push(ty);
        let i = self.locals.len() as u32 - 1;
        self.lg.store().mk(Expr::FVar(i))
    }

    /// Notes that the atom `v` is a value of the local `x`, the first such
    /// local Vyrn has a name for.
    fn names_word(&mut self, v: &Val, x: usize) {
        let Shape::Atom(i) = *v.shape else {
            return;
        };
        let named = |x: usize| (self.say)(Part::Word(x)).is_some();
        if matches!(self.atoms[i].1, What::Word)
            && !self.word_of.get(&i).is_some_and(|x| named(*x))
            && named(x)
        {
            self.word_of.insert(i, x);
        }
    }

    /// Whether nothing reads the proof: this round dropped a candidate.
    fn unread(&self) -> bool {
        !self.lost.is_empty()
    }

    /// `body` as a function of `xs`, or where `pi` as a claim of each.
    fn bind(&mut self, pi: bool, xs: &[ExprId], body: ExprId) -> ExprId {
        if !pi && self.unread() {
            return self.n.refl;
        }
        let st = self.lg.store();
        let ids: Vec<u32> = (xs.iter())
            .map(|x| match st.node(*x) {
                Expr::FVar(i) => i,
                _ => unreachable!("a local was expected"),
            })
            .collect();
        let mut out = st.abstract_fvars(body, &ids);
        for i in (0..ids.len()).rev() {
            let ty = st.abstract_fvars(self.locals[ids[i] as usize], &ids[..i]);
            out = match pi {
                true => st.pi(ty, out),
                false => st.lam(ty, out),
            };
        }
        out
    }

    fn apps(&mut self, f: ExprId, args: &[ExprId]) -> ExprId {
        self.lg.store().apps(f, args)
    }

    /// std/bodymodel's `name` applied to `args`.
    fn model(&mut self, name: &str, args: &[ExprId]) -> ExprId {
        self.lg.app(&format!("{MODEL}.{name}"), 0, args)
    }

    fn num(&mut self, v: u128) -> Val {
        let n = self.lg.nat_wide(v);
        let e = self.lg.app(vyrn_logic::INT[1], 0, &[n]);
        Val {
            e,
            shape: Rc::new(Shape::Num(v)),
            poly: Poly::constant(v as i128).into(),
        }
    }

    /// The integer `v`: a number, or 0 less one.
    fn int(&mut self, v: i128) -> Val {
        match u128::try_from(v) {
            Ok(v) => self.num(v),
            Err(_) => {
                let (zero, low) = (self.num(0), self.num(v.unsigned_abs()));
                self.minus(&zero, &low)
            }
        }
    }

    fn plus(&mut self, a: &Val, b: &Val) -> Val {
        let e = self.lg.store().apps(self.n.add, &[a.e, b.e]);
        Val {
            e,
            shape: Rc::new(Shape::Plus(a.shape.clone(), b.shape.clone())),
            poly: a.poly.plus(&b.poly, 1).into(),
        }
    }

    fn minus(&mut self, a: &Val, b: &Val) -> Val {
        let e = self.lg.store().apps(self.n.sub, &[a.e, b.e]);
        Val {
            e,
            shape: Rc::new(Shape::Minus(a.shape.clone(), b.shape.clone())),
            poly: a.poly.plus(&b.poly, -1).into(),
        }
    }

    fn times(&mut self, a: &Val, b: &Val) -> Res<Val> {
        let e = self.lg.store().apps(self.n.mul, &[a.e, b.e]);
        Some(Val {
            e,
            shape: Rc::new(Shape::Times(a.shape.clone(), b.shape.clone())),
            poly: a.poly.mul(&b.poly)?.into(),
        })
    }

    fn next(&mut self, a: &Val) -> Val {
        let one = self.num(1);
        self.plus(a, &one)
    }

    fn atom(&mut self, e: ExprId, what: What) -> Val {
        let i = match self.atom_of.get(&e) {
            Some(i) => *i,
            None => {
                self.atoms.push((e, what));
                self.atom_of.insert(e, self.atoms.len() - 1);
                self.atoms.len() - 1
            }
        };
        Val {
            e,
            shape: Rc::new(Shape::Atom(i)),
            poly: Poly::var(i, 1).into(),
        }
    }

    fn seq(&mut self, e: ExprId, write: Write) -> usize {
        if let Some(i) = self.seqs.iter().position(|s| s.0 == e) {
            return i;
        }
        self.seqs.push((e, write));
        self.seqs.len() - 1
    }

    fn read(&mut self, a: usize, i: &Val) -> Val {
        let e = self.lg.store().apps(self.n.at, &[self.seqs[a].0, i.e]);
        self.atom(e, What::At(a, i.clone()))
    }

    fn count(&mut self, a: usize) -> Val {
        let e = self.lg.store().apps(self.n.count, &[self.seqs[a].0]);
        self.atom(e, What::Count(a))
    }

    fn flag(&mut self, p: ExprId, c: Cond) -> Val {
        let e = self.lg.store().apps(self.n.flag, &[p]);
        self.atom(e, What::Flag(p, c))
    }

    fn slot(&self, x: usize) -> Res<usize> {
        self.slots.binary_search(&x).ok()
    }

    fn array(&self, a: usize) -> Res<usize> {
        self.arrays.binary_search(&a).ok()
    }

    // The propositions, each with the proofs that make and read it.

    /// `a <= b`: `less(b, a) == false`.
    fn le(&mut self, a: ExprId, b: ExprId) -> ExprId {
        let less = self.apps(self.n.less, &[b, a]);
        self.apps(self.n.eq, &[self.n.bool_ty, less, self.n.no])
    }

    fn both(&mut self, p: ExprId, q: ExprId) -> ExprId {
        self.apps(self.n.and, &[p, q])
    }

    fn pair(&mut self, p: ExprId, q: ExprId, x: ExprId, y: ExprId) -> ExprId {
        self.apps(self.n.and_intro, &[p, q, x, y])
    }

    fn side(&mut self, i: u32, h: ExprId) -> ExprId {
        let and = self.n.and_name;
        self.lg.store().mk(Expr::Proj(and, i, h))
    }

    fn knows(&mut self, proof: ExprId, a: &Val, b: &Val) {
        // What a fact says already, and an order of two numbers that holds,
        // add only rows to each search.
        let says = b.poly.plus(&a.poly, -1);
        let old = |f: &(ExprId, Fact)| match &f.1 {
            Fact::Le(.., d) => **d == says,
            _ => false,
        };
        if says.ts.is_empty() && says.c >= 0 || self.facts.iter().any(old) {
            return;
        }
        self.facts
            .push((proof, Fact::Le(a.clone(), b.clone(), Rc::new(says))));
    }

    /// Both orders of a proof of `a <= b && b <= a`.
    fn knows_same(&mut self, proof: ExprId, a: &Val, b: &Val) {
        let (l, r) = (self.side(0, proof), self.side(1, proof));
        self.knows(l, a, b);
        self.knows(r, b, a);
    }

    // The statements as the model's terms.

    fn ex(&mut self, e: &Ex) -> Res<ExprId> {
        let within = |w: &mut Self, lo: i128, hi: i128, a: ExprId| {
            let (down, hi) = (w.int(-lo), w.int(hi));
            w.model("Ex.Fit", &[down.e, hi.e, a])
        };
        Some(match e {
            Ex::Var(x) => {
                let x = self.slot(*x)?;
                let x = self.path(x, self.slots.len());
                self.model("Ex.Var", &[x])
            }
            Ex::Lit(v) => self.lit(*v),
            Ex::Len(a) => {
                let a = self.array_path(*a)?;
                self.model("Ex.Len", &[a])
            }
            Ex::Get(a, i) => {
                let (a, i) = (self.array_path(*a)?, self.ex(i)?);
                self.model("Ex.Get", &[a, i])
            }
            Ex::Fit(lo, m, a) => {
                let a = self.ex(a)?;
                within(self, *lo, lo + *m as i128 - 1, a)
            }
            Ex::Rel(k, a, b) => {
                let (k, a, b) = (self.lg.nat(*k as u64), self.ex(a)?, self.ex(b)?);
                self.model("Ex.Rel", &[k, a, b])
            }
            Ex::Div(a, d) => {
                let (a, less) = (self.ex(a)?, self.lg.nat(d.checked_sub(1)?));
                self.model("Ex.Divided", &[a, less])
            }
            Ex::Call(..) => return None,
            Ex::Op(op, args) => {
                let args: Vec<ExprId> = args.iter().map(|a| self.ex(a)).collect::<Res<_>>()?;
                let not = |w: &mut Self, a: ExprId| w.model("Ex.Not", &[a]);
                let one = self.lit(1);
                let zero = self.lit(0);
                let word = (model::INT64.0, i64::MAX as i128);
                match (*op, &args[..]) {
                    (Calc::Add, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Sub, &[a, b]) => {
                        let e = self.model("Ex.Taken", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Neg, &[a]) => {
                        let e = self.model("Ex.Taken", &[zero, a]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Mul, &[a, b]) => {
                        let e = self.model("Ex.Scaled", &[a, b]);
                        within(self, word.0, word.1, e)
                    }
                    (Calc::Lt, &[a, b]) => self.model("Ex.Less", &[a, b]),
                    (Calc::Le, &[a, b]) => {
                        let e = self.model("Ex.Less", &[b, a]);
                        not(self, e)
                    }
                    (Calc::Eq, &[a, b]) => self.model("Ex.Same", &[a, b]),
                    (Calc::Ne, &[a, b]) => {
                        let e = self.model("Ex.Same", &[a, b]);
                        not(self, e)
                    }
                    (Calc::Not, &[a]) => not(self, a),
                    (Calc::And, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        self.model("Ex.Less", &[one, e])
                    }
                    (Calc::Or, &[a, b]) => {
                        let e = self.model("Ex.Added", &[a, b]);
                        self.model("Ex.Less", &[zero, e])
                    }
                    _ => return None,
                }
            }
        })
    }

    fn lit(&mut self, v: i128) -> ExprId {
        let v = self.int(v);
        self.model("Ex.Lit", &[v.e])
    }

    /// `exact` of `e` at `s`.
    fn value(&mut self, e: &Ex, s: &State) -> Res<Val> {
        Some(match e {
            Ex::Var(x) => s.words[self.slot(*x)?].clone(),
            Ex::Lit(v) => self.int(*v),
            Ex::Len(a) => self.count(s.arrays[self.array(*a)?]),
            Ex::Get(a, i) => {
                let i = self.value(i, s)?;
                self.read(s.arrays[self.array(*a)?], &i)
            }
            Ex::Fit(_, _, a) => self.value(a, s)?,
            Ex::Rel(k, a, b) => {
                let (a, b) = (self.value(a, s)?, self.value(b, s)?);
                self.related(*k, &a, &b)
            }
            Ex::Div(a, d) => {
                let v = self.value(a, s)?;
                let less = self.lg.nat(d.checked_sub(1)?);
                let e = self.model("quotient", &[v.e, less]);
                self.atom(e, What::Quotient(v, *d))
            }
            Ex::Call(..) => return None,
            Ex::Op(op, args) => {
                let args: Vec<Val> = args.iter().map(|a| self.value(a, s)).collect::<Res<_>>()?;
                match (*op, &args[..]) {
                    (Calc::Add, [a, b]) => self.plus(a, b),
                    (Calc::Sub, [a, b]) => self.minus(a, b),
                    (Calc::Neg, [a]) => {
                        let zero = self.num(0);
                        self.minus(&zero, a)
                    }
                    (Calc::Mul, [a, b]) => self.times(a, b)?,
                    (Calc::Lt, [a, b]) => self.before(a, b),
                    (Calc::Le, [a, b]) => {
                        let c = self.before(b, a);
                        self.not(&c)
                    }
                    (Calc::Eq, [a, b]) => self.same(a, b),
                    (Calc::Ne, [a, b]) => {
                        let c = self.same(a, b);
                        self.not(&c)
                    }
                    (Calc::Not, [a]) => self.not(a),
                    (Calc::And, [a, b]) => {
                        let (one, sum) = (self.num(1), self.plus(a, b));
                        self.before(&one, &sum)
                    }
                    (Calc::Or, [a, b]) => {
                        let (zero, sum) = (self.num(0), self.plus(a, b));
                        self.before(&zero, &sum)
                    }
                    _ => return None,
                }
            }
        })
    }

    fn before(&mut self, a: &Val, b: &Val) -> Val {
        let p = self.apps(self.n.less, &[a.e, b.e]);
        self.flag(p, Cond::Less(a.clone(), b.clone()))
    }

    fn same(&mut self, a: &Val, b: &Val) -> Val {
        let p = self.apps(self.n.same, &[a.e, b.e]);
        self.flag(p, Cond::Same(a.clone(), b.clone()))
    }

    fn not(&mut self, a: &Val) -> Val {
        let truth = self.model("truth", &[a.e]);
        let p = self.lg.app(vyrn_prove::FLIP, 0, &[truth]);
        self.flag(p, Cond::Not(a.clone()))
    }

    /// The world's relations.
    fn relations(&mut self) -> ExprId {
        let world = self.lg.store().name(&format!("{MODEL}.World"));
        self.lg.store().mk(Expr::Proj(world, 0, self.w))
    }

    fn related(&mut self, k: usize, a: &Val, b: &Val) -> Val {
        let (rel, r) = (self.relations(), self.lg.nat(k as u64));
        let p = self.model("related", &[rel, r, a.e, b.e]);
        self.flag(p, Cond::Rel(k, a.clone(), b.clone()))
    }

    // Claims: propositions of a state, written once over a local state and
    // read at each state the walk reaches.

    /// The value of atom `c` of a claim at `s`, where `binds` are the values
    /// of its bound locals.
    fn claim_atom(&mut self, c: usize, s: &State, binds: &[(usize, Val)]) -> Res<Val> {
        if let Some((k, x, y)) = model::rel_parts(c) {
            let (x, y) = (self.claim_atom(x, s, binds)?, self.claim_atom(y, s, binds)?);
            return Some(self.related(k, &x, &y));
        }
        let local = |w: &mut Self, x: usize| -> Res<Val> {
            match binds.iter().rev().find(|b| b.0 == x) {
                Some((_, v)) => Some(v.clone()),
                None => Some(s.words[w.slot(x)?].clone()),
            }
        };
        match model::atomic(c) {
            Atomic::Local(x) => local(self, x),
            Atomic::Read { a, r, j } => {
                let a = s.arrays[self.array(a)?];
                Some(match r {
                    0 => self.count(a),
                    1 => {
                        let j = local(self, j)?;
                        self.read(a, &j)
                    }
                    _ => {
                        let j = self.num(j as u128);
                        self.read(a, &j)
                    }
                })
            }
        }
    }

    /// `0 <= p` of a claim, as what it takes away at most what it adds.
    fn sides(&mut self, p: &Poly, s: &State, binds: &[(usize, Val)]) -> Res<(Val, Val)> {
        let mut out = [None, None];
        let mut add = |w: &mut Self, k: i128, v: Option<Val>| {
            let at = usize::from(k > 0);
            let k = k.unsigned_abs();
            let term = match v {
                None => w.num(k),
                Some(v) if k == 1 => v,
                Some(v) => {
                    let k = w.num(k);
                    w.times(&k, &v)?
                }
            };
            out[at] = Some(match out[at].take() {
                None => term,
                Some(sum) => w.plus(&sum, &term),
            });
            Some(())
        };
        for (m, k) in &p.ts {
            let mut v: Option<Val> = None;
            for c in m {
                let x = self.claim_atom(*c, s, binds)?;
                v = Some(match v {
                    None => x,
                    Some(v) => self.times(&v, &x)?,
                });
            }
            add(self, *k, v)?;
        }
        if p.c != 0 {
            add(self, p.c, None)?;
        }
        let [low, high] = out;
        let low = low.unwrap_or_else(|| self.num(0));
        let high = high.unwrap_or_else(|| self.num(0));
        Some((low, high))
    }

    /// The conjunction of `ps` ending in `rest`.
    fn conj(&mut self, ps: &[ExprId], rest: ExprId) -> ExprId {
        ps.iter().rev().fold(rest, |r, p| self.both(*p, r))
    }

    fn polys(&mut self, ls: &[Poly], s: &State, b: &[(usize, Val)]) -> Res<Vec<ExprId>> {
        (ls.iter())
            .map(|p| {
                let (l, h) = self.sides(p, s, b)?;
                Some(self.le(l.e, h.e))
            })
            .collect()
    }

    /// The value of polynomial `p` of a claim, bound for a bound's sake.
    fn bound(&mut self, p: &Poly, s: &State, binds: &[(usize, Val)]) -> Res<Val> {
        let (low, high) = self.sides(p, s, binds)?;
        Some(match *low.poly == Poly::constant(0) {
            true => high,
            false => self.minus(&high, &low),
        })
    }

    /// The body of `q` at `s`, its own locals and `binds` given.
    fn body(&mut self, q: &Quant, s: &State, binds: &[(usize, Val)]) -> Res<ExprId> {
        let mut binds = binds.to_vec();
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        let ps = self.polys(&q.body, s, &binds)?;
        Some(self.conj(&ps, self.n.truth))
    }

    fn quant(&mut self, q: &Quant, s: &State, given: Option<&Val>) -> Res<ExprId> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut out = match q.k == Quant::NONE {
            true => self.body(q, s, &binds)?,
            false => {
                let (lo, hi) = (self.bound(&q.lo, s, &binds)?, self.bound(&q.hi, s, &binds)?);
                let k = self.local(self.n.int);
                let k_val = self.atom(k, What::Word);
                let after = self.next(&k_val);
                let (from, to) = (self.le(lo.e, k), self.le(after.e, hi.e));
                let mut inner = binds.clone();
                inner.push((q.k, k_val));
                let mut body = self.body(q, s, &inner)?;
                // `any` is that not every value fails the body.
                let absurd = self.absurd();
                if q.any {
                    body = self.lg.store().pi(body, absurd);
                }
                let body = self.lg.store().pi(to, body);
                let body = self.lg.store().pi(from, body);
                let every = self.bind(true, &[k], body);
                match q.any {
                    true => self.lg.store().pi(every, absurd),
                    false => every,
                }
            }
        };
        for g in self.polys(&q.guard, s, &binds)?.into_iter().rev() {
            out = self.lg.store().pi(g, out);
        }
        Some(out)
    }

    /// `1 <= 0`.
    fn absurd(&mut self) -> ExprId {
        let (one, zero) = (self.num(1), self.num(0));
        self.le(one.e, zero.e)
    }

    /// The claim of `ls` and `qs` at `s`.
    fn claim(&mut self, ls: &[Poly], qs: &[Quant], s: &State, given: Option<&Val>) -> Res<ExprId> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut ps = self.polys(ls, s, &binds)?;
        for q in qs {
            ps.push(self.quant(q, s, given)?);
        }
        Some(self.conj(&ps, self.n.truth))
    }

    /// The claim as a function of a state.
    fn claim_of(&mut self, ls: &[Poly], qs: &[Quant]) -> Res<ExprId> {
        let (t, s) = self.any_state();
        let p = self.claim(ls, qs, &s, None)?;
        Some(self.bind(false, &[t], p))
    }

    /// A local state, each word and array of it read by its place.
    fn any_state(&mut self) -> (ExprId, State) {
        let t = self.local(self.n.state);
        let state = self.lg.store().name(&format!("{MODEL}.State"));
        let [words, arrays, clock] = [0, 1, 2].map(|i| self.lg.store().mk(Expr::Proj(state, i, t)));
        let zero = self.num(0);
        let words = (0..self.slots.len())
            .map(|k| {
                let k = self.path(k, self.slots.len());
                let pick = format!("{MODEL}.pick");
                let e = (self.lg).app(&pick, 1, &[self.n.int, words, k, zero.e]);
                self.atom(e, What::Word)
            })
            .collect();
        let arrays = (0..self.arrays.len())
            .map(|k| {
                let k = self.path(k, self.arrays.len());
                let e = self.model("arrayAt", &[arrays, k]);
                self.seq(e, Write::Base)
            })
            .collect();
        let s = State {
            words,
            arrays,
            clock,
        };
        (t, s)
    }

    fn state(&mut self, s: &State) -> ExprId {
        if self.unread() {
            return self.n.refl;
        }
        let words: Vec<ExprId> = s.words.iter().map(|v| v.e).collect();
        let zero = self.num(0);
        let words = self.tree(self.n.int, &words, zero.e);
        let arrays: Vec<ExprId> = s.arrays.iter().map(|a| self.seqs[*a].0).collect();
        let nil = self.items(self.n.int, &[]);
        let arrays = self.tree(self.n.list_int, &arrays, nil);
        self.model("State.mk", &[words, arrays, s.clock])
    }

    /// The tree whose leaves are `xs`, half on each side of a fork, or the
    /// one leaf `none`.
    fn tree(&mut self, ty: ExprId, xs: &[ExprId], none: ExprId) -> ExprId {
        fn grow(st: &mut Store, leaf: ExprId, fork: ExprId, xs: &[ExprId]) -> ExprId {
            if let [x] = xs {
                return st.app(leaf, *x);
            }
            let (l, r) = xs.split_at(xs.len() / 2);
            let (l, r) = (grow(st, leaf, fork, l), grow(st, leaf, fork, r));
            let low = st.app(fork, l);
            st.app(low, r)
        }
        let [leaf, fork] =
            ["Leaf", "Fork"].map(|c| self.lg.app(&format!("{MODEL}.Tree.{c}"), 1, &[ty]));
        let xs = if xs.is_empty() { &[none] } else { xs };
        grow(self.lg.store(), leaf, fork, xs)
    }

    /// The place of leaf `i` in the tree of `n` leaves.
    fn path(&mut self, i: usize, n: usize) -> ExprId {
        let half = n / 2;
        if n < 2 {
            return self.model("Path.Here", &[]);
        }
        let (name, i, n) = match i < half {
            true => ("Path.Low", i, half),
            false => ("Path.High", i - half, n - half),
        };
        let rest = self.path(i, n);
        self.model(name, &[rest])
    }

    fn array_path(&mut self, a: usize) -> Res<ExprId> {
        let a = self.array(a)?;
        Some(self.path(a, self.arrays.len()))
    }

    fn items(&mut self, ty: ExprId, xs: &[ExprId]) -> ExprId {
        let nil = self.lg.app("std.logic.List.Nil", 1, &[ty]);
        (xs.iter().rev()).fold(nil, |l, x| {
            self.lg.app("std.logic.List.Cons", 1, &[ty, *x, l])
        })
    }

    // The steps.

    /// The marks of the leaves of `all` that `of` names.
    fn marks(&mut self, of: &[usize], all: &[usize]) -> ExprId {
        if !all.iter().any(|x| of.contains(x)) {
            return self.model("Marks.Unmarked", &[]);
        }
        if all.len() == 1 {
            return self.model("Marks.Marked", &[]);
        }
        let (l, r) = all.split_at(all.len() / 2);
        let (l, r) = (self.marks(of, l), self.marks(of, r));
        self.model("Marks.Halves", &[l, r])
    }

    /// That the marks of `of` hold those of `some`, and its proof.
    fn within(&mut self, some: &[usize], of: &[usize], all: &[usize]) -> Res<(ExprId, ExprId)> {
        let none = !all.iter().any(|x| some.contains(x));
        if none || all.len() == 1 && of.contains(&all[0]) {
            return Some((self.n.truth, self.n.refl));
        }
        if all.len() == 1 {
            return None;
        }
        let (l, r) = all.split_at(all.len() / 2);
        let (l, r) = (self.within(some, of, l)?, self.within(some, of, r)?);
        Some((self.both(l.0, r.0), self.pair(l.0, r.0, l.1, r.1)))
    }

    fn typed(&mut self, xs: &[Window], arrays: &[Window], s: &State) -> Res<ExprId> {
        let mut ps = Vec::new();
        for (x, (lo, hi)) in xs {
            let v = s.words[self.slot(*x)?].clone();
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            ps.push(self.le(lo.e, v.e));
            ps.push(self.le(v.e, hi.e));
        }
        for (a, (lo, hi)) in arrays {
            let a = s.arrays[self.array(*a)?];
            let k = self.local(self.n.int);
            let v = self.apps(self.n.at, &[self.seqs[a].0, k]);
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            let (from, to) = (self.le(lo.e, v), self.le(v, hi.e));
            let p = self.both(from, to);
            ps.push(self.bind(true, &[k], p));
        }
        Some(self.conj(&ps, self.n.truth))
    }

    /// The `Step` of the statements `ds`.
    fn steps(&mut self, ds: &[Do]) -> Res<ExprId> {
        let key = (ds.as_ptr(), ds.len());
        if let Some(e) = self.steps.get(&key).filter(|_| !ds.is_empty()) {
            return Some(*e);
        }
        let Some((d, rest)) = ds.split_first() else {
            return Some(self.model("Step.Skip", &[]));
        };
        let d = self.step(d)?;
        let rest = self.steps(rest)?;
        let e = self.model("Step.Seq", &[d, rest]);
        self.steps.insert(key, e);
        Some(e)
    }

    fn step(&mut self, d: &Do) -> Res<ExprId> {
        let edit = |w: &mut Self, a: usize, how: ExprId| {
            let a = w.array_path(a)?;
            Some(w.model("Step.Edit", &[a, how]))
        };
        Some(match d {
            Do::Set(x, e) => {
                let x = self.slot(*x)?;
                let (x, e) = (self.path(x, self.slots.len()), self.ex(e)?);
                self.model("Step.Set", &[x, e])
            }
            Do::Put(a, i, e) => {
                let (i, e) = (self.ex(i)?, self.ex(e)?);
                let how = self.model("How.Put", &[i, e]);
                edit(self, *a, how)?
            }
            Do::Push(a, e) => {
                let e = self.ex(e)?;
                let how = self.model("How.Push", &[e]);
                edit(self, *a, how)?
            }
            Do::DropLast(a) => {
                let how = self.model("How.DropLast", &[]);
                edit(self, *a, how)?
            }
            Do::Forget(xs, ars) => {
                let (xs, ars) = (self.marks(xs, self.slots), self.marks(ars, self.arrays));
                self.model("Step.Forget", &[xs, ars])
            }
            Do::Suppose(ls, qs) => {
                let c = self.claim_of(ls, qs)?;
                self.model("Step.Suppose", &[c])
            }
            Do::Typed(xs, ars) => {
                let (t, s) = self.any_state();
                let p = self.typed(xs, ars, &s)?;
                let c = self.bind(false, &[t], p);
                self.model("Step.Suppose", &[c])
            }
            Do::Check(ls, ..) => {
                let c = self.claim_of(ls, &[])?;
                self.model("Step.Check", &[c])
            }
            Do::Ite(c, a, b) => {
                let (c, a, b) = (self.ex(c)?, self.steps(a)?, self.steps(b)?);
                self.model("Step.Ite", &[c, a, b])
            }
            Do::Loop {
                n: _,
                inv,
                quants,
                words,
                arrays,
                body,
            } => {
                let (xs, ars) = (
                    self.marks(words, self.slots),
                    self.marks(arrays, self.arrays),
                );
                let (inv, body) = (self.claim_of(inv, quants)?, self.steps(body)?);
                self.model("Step.Loop", &[xs, ars, inv, body])
            }
            Do::Break => self.model("Step.Break", &[]),
            Do::Continue => self.model("Step.Continue", &[]),
            Do::Ret(e) => {
                let e = self.ex(e)?;
                self.model("Step.Ret", &[e])
            }
        })
    }

    // The walk: each function answers a proof.

    fn posts<'b>(
        &mut self,
        next: (ExprId, Next<'b>),
        broke: (ExprId, Next<'b>),
        again: (ExprId, Next<'b>),
        gave: ExprId,
    ) -> Rc<Posts<'b>> {
        let e = self.model("Posts.mk", &[next.0, broke.0, again.0, gave]);
        Rc::new(Posts {
            e,
            next,
            broke,
            again,
            gave,
        })
    }

    /// `wp(w, step, q, at)`, unfolded once: the recursor applied, which is
    /// how the kernel spells `wp` of a statement's parts, so the two are one
    /// term and never compared by reading the rest of the program.
    fn wp(&mut self, step: ExprId, q: ExprId, at: ExprId) -> ExprId {
        if self.unread() {
            return self.n.refl;
        }
        let mut e = self.lg.value(&format!("{MODEL}.wp"));
        for x in [self.w, step, q, at] {
            let Expr::Lam(_, body) = self.lg.store().node(e) else {
                e = self.lg.store().app(e, x);
                continue;
            };
            e = self.lg.store().instantiate(body, &[x]);
        }
        e
    }

    /// Field `i` of the postconditions `q`.
    fn part(&mut self, i: u32, q: ExprId) -> ExprId {
        let posts = self.lg.store().name(&format!("{MODEL}.Posts"));
        self.lg.store().mk(Expr::Proj(posts, i, q))
    }

    /// `wp` of `ds` under `q` as a function of the state.
    fn after<'b>(&mut self, ds: &'b [Do], q: &Rc<Posts<'b>>) -> Res<(ExprId, Next<'b>)> {
        let step = self.steps(ds)?;
        let t = self.lg.store().bvar(0);
        let wp = self.wp(step, q.e, t);
        let next = self.lg.store().lam(self.n.state, wp);
        Some((next, Next::List(ds, q.clone())))
    }

    fn arrive<'b>(&mut self, next: &Next<'b>, s: &State) -> Res<ExprId> {
        match next {
            Next::List(ds, q) => self.walk(ds, s, q),
            Next::Holds(n, ls, qs) => Some(self.holds(*n, false, ls, qs, s)?.1),
            Next::Never => {
                self.ob = Ob::Never;
                let (one, zero) = (self.num(1), self.num(0));
                self.close(&one, &zero)
            }
        }
    }

    /// `owes(next, s)`.
    fn owes(&mut self, next: ExprId, s: &State) -> ExprId {
        let s = self.state(s);
        self.model("owes", &[next, s])
    }

    /// Runs `f` with the facts it adds dropped after.
    fn scoped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let (facts, said) = (self.facts.len(), self.said.len());
        let out = f(self);
        self.facts.truncate(facts);
        self.quiet = self.quiet.min(facts);
        self.said.truncate(said);
        out
    }

    /// A proof of `h ==> ..`, by `f` given the local proof of `h`.
    fn given<T: FnOnce(&mut Self, ExprId) -> Res<ExprId>>(
        &mut self,
        p: ExprId,
        f: T,
    ) -> Res<ExprId> {
        let h = self.local(p);
        let body = self.scoped(|w| f(w, h))?;
        Some(self.bind(false, &[h], body))
    }

    /// The proof that `wp` of `ds` under `q` holds at `s`.
    fn walk<'b>(&mut self, ds: &'b [Do], s: &State, q: &Rc<Posts<'b>>) -> Res<ExprId> {
        let Some((d, rest)) = ds.split_first() else {
            return self.arrive(&q.next.1, s);
        };
        // A path costs the search nothing, and a body may have a great many.
        self.work += STEP;
        if self.work > self.most {
            return None;
        }
        let next = self.after(rest, q)?;
        match d {
            Do::Set(x, e) => {
                let v = self.value(e, s)?;
                self.names_word(&v, *x);
                let (fits, fit) = self.fits(e, s)?;
                let mut to = s.clone();
                to.words[self.slot(*x)?] = v;
                self.goes(fits, fit, &next, &to)
            }
            Do::Put(a, i, e) => {
                let (iv, v) = (self.value(i, s)?, self.value(e, s)?);
                let ((ip, ix), (ep, ex)) = (self.fits(i, s)?, self.fits(e, s)?);
                let (fits, fit) = (self.both(ip, ep), self.pair(ip, ep, ix, ex));
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = self.model("putAt", &[self.seqs[old].0, iv.e, v.e]);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Put(old, iv, v));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(fits, fit, &next, &to)
            }
            Do::Push(a, e) => {
                let v = self.value(e, s)?;
                let (fits, fit) = self.fits(e, s)?;
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = [self.n.int, self.seqs[old].0, v.e];
                let new = self.lg.app("std.seqmodel.snoc", 1, &new);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Push(old, v));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(fits, fit, &next, &to)
            }
            Do::DropLast(a) => {
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = self.model("dropLast", &[self.seqs[old].0]);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Pop(old));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(self.n.truth, self.n.refl, &next, &to)
            }
            Do::Forget(xs, ars) => {
                let (to, locals) = self.forget(xs, ars, s)?;
                let p = self.arrive(&next.1, &to)?;
                Some(self.bind(false, &locals, p))
            }
            Do::Suppose(ls, qs) => {
                let c = self.claim(ls, qs, s, None)?;
                self.given(c, |w, h| {
                    w.reads(h, ls, qs, s, None)?;
                    w.arrive(&next.1, s)
                })
            }
            Do::Typed(xs, ars) => {
                let c = self.typed(xs, ars, s)?;
                self.given(c, |w, h| {
                    w.reads_typed(h, xs, ars, s)?;
                    w.arrive(&next.1, s)
                })
            }
            Do::Check(ls, ob, row) => {
                (self.ob, self.row) = (*ob, *row);
                let (c, shown) = self.shows(ls, &[], s, None)?;
                let owes = self.owes(next.0, s);
                let then = self.given(c, |w, h| {
                    w.reads(h, ls, &[], s, None)?;
                    w.arrive(&next.1, s)
                })?;
                let imp = self.lg.store().pi(c, owes);
                Some(self.pair(c, imp, shown, then))
            }
            Do::Ite(c, a, b) => {
                let (fits, fit) = self.fits(c, s)?;
                let v = self.value(c, s)?;
                // The record `wp` of a sequence unfolds to, field by field, so
                // the kernel compares one term with itself.
                let [broke, again, gave] = [1, 2, 3].map(|i| self.part(i, q.e));
                let (broke, again) = ((broke, q.broke.1.clone()), (again, q.again.1.clone()));
                let q = self.posts(next, broke, again, gave);
                let at = self.state(s);
                let arm = |w: &mut Self, ds: &'b [Do], yes: bool| {
                    let is = if yes { w.n.yes } else { w.n.no };
                    let holds = w.model("holding", &[v.e, is]);
                    let step = w.steps(ds)?;
                    let wp = w.wp(step, q.e, at);
                    let p = w.given(holds, |w, h| {
                        w.reads_cond(h, &v, yes);
                        // No run comes to an arm whose condition the facts
                        // rule out, so nothing past it is walked.
                        match w.never(wp) {
                            Some(p) => Some(p),
                            None => w.walk(ds, s, &q),
                        }
                    })?;
                    Some((w.lg.store().pi(holds, wp), p))
                };
                let (ap, ax) = arm(self, a, true)?;
                let (bp, bx) = arm(self, b, false)?;
                let left = self.both(fits, ap);
                let lx = self.pair(fits, ap, fit, ax);
                Some(self.pair(left, bp, lx, bx))
            }
            Do::Loop {
                n,
                inv,
                quants,
                words,
                arrays,
                body,
            } => {
                let (ip, ix) = self.holds(*n, true, inv, quants, s)?;
                let covers = self.covers(words, arrays, body)?;
                let holds = (self.claim_of(inv, quants)?, Next::Holds(*n, inv, quants));
                let step = self.steps(body)?;
                let ends = [next.0].map(|n| {
                    let [broke, again, gave] = [1, 2, 3].map(|i| self.part(i, q.e));
                    self.model("Posts.mk", &[n, broke, again, gave])
                });
                let e = self.model("turnPosts", &[holds.0, ends[0]]);
                let part = |w: &mut Self, i: u32| w.part(i, e);
                let q = Rc::new(Posts {
                    e,
                    next: (part(self, 0), holds.1.clone()),
                    broke: (part(self, 1), next.1),
                    again: (part(self, 2), holds.1),
                    gave: part(self, 3),
                });
                // `every` from the state's local on: `inv(t) ==> wp(..)`.
                let (t, any) = self.any_state();
                let claim = self.claim(inv, quants, &any, None)?;
                let wp = self.wp(step, q.e, t);
                let turn = self.lg.store().pi(claim, wp);
                let turn = self.bind(false, &[t], turn);
                let (xs, ars) = (
                    self.marks(words, self.slots),
                    self.marks(arrays, self.arrays),
                );
                let at = self.state(s);
                let every = self.model("everyState", &[xs, ars, at, turn]);
                let (to, locals) = self.forget(words, arrays, s)?;
                let c = self.claim(inv, quants, &to, None)?;
                let p = self.given(c, |w, h| {
                    w.reads(h, inv, quants, &to, None)?;
                    w.walk(body, &to, &q)
                })?;
                let p = self.bind(false, &locals, p);
                let left = self.both(ip, covers.0);
                let lx = self.pair(ip, covers.0, ix, covers.1);
                Some(self.pair(left, every, lx, p))
            }
            Do::Break => self.arrive(&q.broke.1, s),
            Do::Continue => self.arrive(&q.again.1, s),
            Do::Ret(e) => {
                let v = self.value(e, s)?;
                let (fits, fit) = self.fits(e, s)?;
                let at = self.state(s);
                let gives = self.model("gives", &[q.gave, v.e, at]);
                (self.ob, self.row) = (Ob::Check(Raises::Result), None);
                let shown = self.shows(&[], self.post, s, Some(&v))?.1;
                Some(self.pair(fits, gives, fit, shown))
            }
        }
    }

    /// The proof of `fits && owes(next, to)`.
    fn goes<'b>(
        &mut self,
        fits: ExprId,
        fit: ExprId,
        next: &(ExprId, Next<'b>),
        to: &State,
    ) -> Res<ExprId> {
        let owes = self.owes(next.0, to);
        let p = self.arrive(&next.1, to)?;
        Some(self.pair(fits, owes, fit, p))
    }

    /// `s` with a local for each word of `xs`, each array of `ars` and the
    /// clock, and those locals in the order `everyState` binds them.
    fn forget(&mut self, xs: &[usize], ars: &[usize], s: &State) -> Res<(State, Vec<ExprId>)> {
        let mut to = s.clone();
        let mut locals = Vec::new();
        for (i, x) in self.slots.iter().enumerate() {
            if xs.contains(x) {
                let y = self.local(self.n.int);
                locals.push(y);
                to.words[i] = self.atom(y, What::Word);
                self.names_word(&to.words[i], *x);
            }
        }
        for (i, a) in self.arrays.iter().enumerate() {
            if ars.contains(a) {
                let y = self.local(self.n.list_int);
                locals.push(y);
                to.arrays[i] = self.seq(y, Write::Base);
                self.array_of.insert(to.arrays[i], *a);
            }
        }
        let nat = self.lg.k(vyrn_logic::NAT[0], 0);
        to.clock = self.local(nat);
        locals.push(to.clock);
        Some((to, locals))
    }

    /// `covers` of `ds` and its proof.
    fn covers(&mut self, xs: &[usize], ars: &[usize], ds: &[Do]) -> Res<(ExprId, ExprId)> {
        let none = (self.n.truth, self.n.refl);
        let Some((d, rest)) = ds.split_first() else {
            return Some(none);
        };
        let two = |w: &mut Self, a: (ExprId, ExprId), b: (ExprId, ExprId)| {
            (w.both(a.0, b.0), w.pair(a.0, b.0, a.1, b.1))
        };
        let d = match d {
            Do::Ite(_, a, b) => {
                let (a, b) = (self.covers(xs, ars, a)?, self.covers(xs, ars, b)?);
                two(self, a, b)
            }
            Do::Loop { body, .. } => self.covers(xs, ars, body)?,
            Do::Forget(ys, brs) => {
                let a = self.within(ys, xs, self.slots)?;
                let b = self.within(brs, ars, self.arrays)?;
                two(self, a, b)
            }
            _ => none,
        };
        let rest = self.covers(xs, ars, rest)?;
        Some(two(self, d, rest))
    }

    /// `fits` of `e` at `s` and its proof.
    fn fits(&mut self, e: &Ex, s: &State) -> Res<(ExprId, ExprId)> {
        self.ob = Ob::Fits;
        let none = (self.n.truth, self.n.refl);
        let two = |w: &mut Self, a: (ExprId, ExprId), b: (ExprId, ExprId)| {
            (w.both(a.0, b.0), w.pair(a.0, b.0, a.1, b.1))
        };
        let within = |w: &mut Self, inner: (ExprId, ExprId), v: &Val, lo: i128, hi: i128| {
            let (zero, down, hi) = (w.num(0), w.int(-lo), w.int(hi));
            let up = w.plus(v, &down);
            let (from, to) = (w.close(&zero, &up)?, w.close(v, &hi)?);
            let (fp, tp) = (w.le(zero.e, up.e), w.le(v.e, hi.e));
            let left = two(w, inner, (fp, from));
            Some(two(w, left, (tp, to)))
        };
        match e {
            Ex::Var(_) | Ex::Lit(_) | Ex::Len(_) => Some(none),
            Ex::Get(_, i) => self.fits(i, s),
            Ex::Fit(lo, m, a) => {
                let (inner, v) = (self.fits(a, s)?, self.value(a, s)?);
                within(self, inner, &v, *lo, lo + *m as i128 - 1)
            }
            Ex::Rel(_, a, b) => {
                let (a, b) = (self.fits(a, s)?, self.fits(b, s)?);
                Some(two(self, a, b))
            }
            Ex::Div(a, _) => self.fits(a, s),
            Ex::Call(..) => None,
            Ex::Op(op, args) => {
                let ps: Vec<_> = args.iter().map(|a| self.fits(a, s)).collect::<Res<_>>()?;
                let one = none;
                Some(match (*op, &ps[..]) {
                    (Calc::Add | Calc::Sub | Calc::Mul, &[a, b]) => {
                        let (inner, v) = (two(self, a, b), self.value(e, s)?);
                        within(self, inner, &v, model::INT64.0, i64::MAX as i128)?
                    }
                    (Calc::Neg, &[a]) => {
                        let (inner, v) = (two(self, one, a), self.value(e, s)?);
                        within(self, inner, &v, model::INT64.0, i64::MAX as i128)?
                    }
                    (Calc::Le, &[a, b]) => two(self, b, a),
                    (Calc::And | Calc::Or, &[a, b]) => {
                        let sum = two(self, a, b);
                        two(self, one, sum)
                    }
                    (_, &[a]) => a,
                    (_, &[a, b]) => two(self, a, b),
                    _ => return None,
                })
            }
        }
    }

    /// The claim of `ls` and `qs` at `s` and its proof.
    fn shows(
        &mut self,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
        given: Option<&Val>,
    ) -> Res<(ExprId, ExprId)> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut ps = Vec::new();
        for (i, p) in ls.iter().enumerate() {
            self.nth = i;
            ps.push(self.shows_poly(p, s, &binds)?);
        }
        for q in qs {
            let p = self.quant(q, s, given)?;
            let shown = self.shows_quant(q, s, &binds);
            ps.push((p, shown?));
        }
        Some(self.all(ps))
    }

    /// The invariant of loop `n` at `s` and its proof, where the loop starts
    /// (`entry`) or where a turn ends.
    fn holds(
        &mut self,
        n: usize,
        entry: bool,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
    ) -> Res<(ExprId, ExprId)> {
        let tags = self.tags;
        let mut ps = Vec::new();
        for (i, p) in ls.iter().enumerate() {
            let cand = tags[n].get(i).copied().flatten();
            (self.ob, self.row, self.nth) = (Ob::Inv { n, entry, cand }, None, i);
            // A candidate that failed at one arrival is dropped whatever the
            // others show.
            if cand.is_some_and(|j| self.lost.contains(&(n, j))) {
                let (l, h) = self.sides(p, s, &[])?;
                ps.push((self.le(l.e, h.e), self.n.refl));
                continue;
            }
            ps.push(self.shows_poly(p, s, &[])?);
        }
        for (i, q) in qs.iter().enumerate() {
            let cand = tags[n].get(ls.len() + i).copied().flatten();
            self.ob = Ob::Inv { n, entry, cand };
            let p = self.quant(q, s, None)?;
            let shown = match cand.is_some_and(|j| self.lost.contains(&(n, j))) {
                true => self.n.refl,
                false => {
                    self.guess = cand.is_some();
                    let shown = self.shows_quant(q, s, &[]);
                    self.guess = false;
                    shown?
                }
            };
            ps.push((p, shown));
        }
        let rest = (self.n.truth, self.n.refl);
        Some((ps.into_iter().rev()).fold(rest, |r, p| {
            (self.both(p.0, r.0), self.pair(p.0, r.0, p.1, r.1))
        }))
    }

    /// Whether the walk names the goal's row and goes on where no search
    /// shows it. No build runs a proof row, so that one is shown.
    fn names_row(&self) -> bool {
        let runs = matches!(self.ob, Ob::Check(rule) if rule.runs());
        self.every && runs && self.row.is_some()
    }

    /// Whether a goal of the same check row failed before.
    fn named(&self) -> bool {
        self.names_row() && self.failed.iter().any(|m| m.row == self.row)
    }

    /// Notes that no search shows `goal`, and stands in for its proof where
    /// it is a candidate's. Any other ends the walk: with fewer candidates
    /// there is only less to show it from.
    fn misses(
        &mut self,
        given: usize,
        needs: Option<&Poly>,
        goal: impl Fn(&mut Self) -> String,
    ) -> Res<ExprId> {
        let miss = |w: &Self, goal: String, breaks| Miss {
            ob: w.ob,
            row: w.row,
            nth: w.nth,
            goal,
            breaks,
        };
        if let Ob::Inv {
            n, cand: Some(j), ..
        } = self.ob
        {
            self.lost.insert((n, j));
            self.failed.push(miss(self, String::new(), Vec::new()));
            return Some(self.n.refl);
        }
        if self.every {
            self.failed.push(miss(self, String::new(), Vec::new()));
            return self.names_row().then_some(self.n.refl);
        }
        // Spelled once to learn which atoms it reads, then with each value of
        // one name told from the others.
        self.apart.clear();
        self.spells.take();
        self.telling(given);
        goal(self);
        self.tell_apart();
        let hyps = self.telling(given);
        let goal = goal(self);
        let goal = match hyps.is_empty() {
            true => goal,
            false => format!("{} |- {goal}", hyps.join(", ")),
        };
        let breaks = needs.map(|p| self.breaks(given, p)).unwrap_or_default();
        self.failed.push(miss(self, goal, breaks));
        None
    }

    /// Values of the words and lengths that decide `0 <= needs` which keep
    /// the first `given` facts and break it; empty where the search finds
    /// none, or where a fact that decides it reads anything else or is
    /// quantified.
    fn breaks(&self, given: usize, needs: &Poly) -> Vec<(String, i128)> {
        let every = |(_, f): &(ExprId, Fact)| matches!(f, Fact::Every(..));
        if self.facts[..given].iter().any(every) {
            return Vec::new();
        }
        let plain = |i: &usize| matches!(self.atoms[*i].1, What::Word | What::Count(_));
        let mut read: Vec<usize> = Vec::new();
        let add = |p: &Poly, read: &mut Vec<usize>| {
            for i in p.ts.keys().flatten() {
                if !read.contains(i) {
                    read.push(*i);
                }
            }
        };
        add(needs, &mut read);
        // Each fact, and whether it is an order or says two values differ.
        let facts: Vec<(Poly, bool)> = (self.facts[..given].iter())
            .filter_map(|(_, f)| match f {
                Fact::Le(.., d) => Some(((**d).clone(), true)),
                Fact::Apart(a, b) => Some((b.poly.plus(&a.poly, -1), false)),
                Fact::Every(..) | Fact::Steps(..) | Fact::Elems(..) => None,
            })
            .collect();
        loop {
            let before = read.len();
            for (p, _) in &facts {
                if p.ts.keys().flatten().any(|i| read.contains(i)) {
                    add(p, &mut read);
                }
            }
            if read.len() == before {
                break;
            }
        }
        if read.len() > WITNESS || !read.iter().all(plain) {
            return Vec::new();
        }
        let facts: Vec<&(Poly, bool)> = (facts.iter())
            .filter(|(p, _)| p.ts.keys().flatten().any(|i| read.contains(i)))
            .collect();
        let values: Vec<Vec<i128>> = (read.iter())
            .map(|x| {
                let mut out = vec![0, 1, 2, 3, -1, 10];
                for (p, _) in &facts {
                    let mut ts = p.ts.iter();
                    if let (Some((m, k)), None) = (ts.next(), ts.next()) {
                        if m[..] == [*x] {
                            let edge = -p.c / k;
                            out.extend([edge - 1, edge, edge + 1]);
                        }
                    }
                }
                let length = match self.atoms[*x].1 {
                    What::Count(_) => true,
                    _ => self.word_of.get(x).is_some_and(|x| (self.length)(*x)),
                };
                if length {
                    // No array is longer, whatever the facts leave open.
                    out.iter_mut().for_each(|v| *v = (*v).clamp(0, LENGTHS));
                }
                let mut seen = HashSet::new();
                out.retain(|v| seen.insert(*v));
                out
            })
            .collect();
        // Whether the facts whose atoms the first `n` of `read` are hold.
        let keeps = |env: &[i128]| {
            let at = |i: usize| read.iter().position(|x| *x == i).and_then(|k| env.get(k));
            let eval = |p: &Poly| {
                (p.ts.iter()).try_fold(p.c, |sum, (m, k)| {
                    let m = (m.iter()).try_fold(*k, |v, i| v.checked_mul(*at(*i)?))?;
                    sum.checked_add(m)
                })
            };
            let part = env.len() < read.len();
            let holds = |(p, le): &&(Poly, bool)| {
                eval(p).map_or(part, |v| if *le { v >= 0 } else { v != 0 })
            };
            facts.iter().copied().all(|f| holds(&f)) && (part || eval(needs).is_some_and(|v| v < 0))
        };
        let (mut env, mut next, mut tries) = (Vec::new(), vec![0; read.len() + 1], 0);
        while env.len() < read.len() {
            let k = env.len();
            tries += 1;
            let Some(v) = values[k].get(next[k]).filter(|_| tries <= TRIED) else {
                if tries > TRIED || env.pop().is_none() {
                    return Vec::new();
                }
                next[k] = 0;
                continue;
            };
            next[k] += 1;
            env.push(*v);
            if !keeps(&env) {
                env.pop();
            }
        }
        let out: Vec<(String, i128)> = (read.iter().zip(env))
            .map(|(i, v)| (self.spelled(*i), v))
            .collect();
        match out.iter().any(|(name, _)| name == ANY) {
            true => Vec::new(),
            false => out,
        }
    }

    /// Gives each value a name held and has been written over a spelling of
    /// its own, among the atoms last spelled: `old(x)` for the one it had where
    /// the body starts and `earlier(x)` for any other, once per later value.
    fn tell_apart(&mut self) {
        // A word or an array is older the sooner the walk met it.
        let age = |w: &Self, i: usize| match w.atoms[i].1 {
            What::Word => Some((i, i < w.entry.0)),
            What::Count(a) | What::At(a, _) => Some((a, a < w.entry.1)),
            _ => None,
        };
        let spelled = self.spells.take();
        // An element's name reads its index's, so it is told apart after.
        let (reads, plain): (Vec<_>, Vec<_>) =
            (spelled.into_iter()).partition(|i| matches!(self.atoms[*i].1, What::At(..)));
        for atoms in [plain, reads] {
            let mut of: BTreeMap<String, Vec<(usize, bool, usize)>> = BTreeMap::new();
            for i in atoms {
                if let Some((at, entry)) = age(self, i) {
                    let name = self.spelled(i);
                    of.entry(name).or_default().push((at, entry, i));
                }
            }
            of.remove(ANY);
            for (name, mut values) in of {
                values.sort_unstable();
                for (later, (_, entry, i)) in values.into_iter().rev().enumerate().skip(1) {
                    let name = match entry {
                        true => format!("old({name})"),
                        false => (0..later).fold(name.clone(), |n, _| format!("earlier({n})")),
                    };
                    self.apart.insert(i, name);
                }
            }
        }
    }

    /// Notes the obligation the walk shows, and answers whether naming it is
    /// all there is to do.
    fn names(&mut self) -> bool {
        if !self.met.contains(&self.ob) {
            self.met.push(self.ob);
        }
        self.naming
    }

    /// `q` at `s` in Vyrn, an `any` claim over one name.
    fn claimed(&mut self, q: &Quant, s: &State, binds: &[(usize, Val)]) -> String {
        let k = self.local(self.n.int);
        let k = self.atom(k, What::Word);
        self.names_word(&k, q.k);
        let mut bound = |p: &Poly| self.bound(p, s, binds).map(|v| self.sum_of(&v.poly));
        let (lo, hi) = (bound(&q.lo), bound(&q.hi));
        let mut binds = binds.to_vec();
        binds.push((q.k, k));
        let mut body = Vec::new();
        for p in &q.body {
            if let Some((l, h)) = self.sides(p, s, &binds) {
                body.push(self.order(&h.poly.plus(&l.poly, -1)));
            }
        }
        let k = (self.say)(Part::Word(q.k)).unwrap_or_default();
        let [lo, hi] = [lo, hi].map(|v| v.unwrap_or_else(|| ANY.into()));
        format!("any({k} in {lo}..{hi}, {})", body.join(" && "))
    }

    /// The orders of the first `given` facts that tell a reader something, in
    /// Vyrn: none a stronger one gives, that every value of a type satisfies,
    /// or that is of a comparison's own value.
    fn telling(&self, given: usize) -> Vec<String> {
        const RANGE: u128 = i64::MAX as u128;
        let mut names: Vec<String> = Vec::new();
        let mut told: Vec<(Poly, &Poly)> = Vec::new();
        for (p, f) in &self.facts[..given] {
            let Fact::Le(.., d) = f else {
                continue;
            };
            let flag = |i: &usize| matches!(self.atoms[*i].1, What::Flag(..));
            if self.typing.contains(p) || d.ts.keys().flatten().any(flag) {
                continue;
            }
            let mut read = Poly::constant(d.c);
            for (m, k) in &d.ts {
                let mut one = Poly::constant(0);
                let mut m: Vec<usize> = (m.iter())
                    .map(|i| {
                        let name = self.spelled(*i);
                        names.iter().position(|n| *n == name).unwrap_or_else(|| {
                            names.push(name);
                            names.len() - 1
                        })
                    })
                    .collect();
                m.sort_unstable();
                one.ts.insert(m, *k);
                read = read.plus(&one, 1);
            }
            if read.ts.is_empty() || read.c.unsigned_abs() >= RANGE {
                continue;
            }
            match told.iter_mut().find(|(q, _)| q.ts == read.ts) {
                Some((q, _)) if q.c <= read.c => {}
                Some(weaker) => *weaker = (read, d),
                None => told.push((read, d)),
            }
        }
        // Two orders, each the other way round, are one equation.
        let turned = |i: usize| {
            let back = told[i].0.scale(-1);
            told.iter().position(|(q, _)| *q == back)
        };
        (0..told.len())
            .filter_map(|i| match turned(i) {
                None => Some(self.order(told[i].1)),
                Some(j) => (i < j).then(|| self.equation(told[i].1)),
            })
            .collect()
    }

    /// `0 <= l` in Vyrn, each side with no negative term.
    fn order(&self, l: &Poly) -> String {
        if let Some(d) = l.parted() {
            return self.compared(&d, "!=");
        }
        let (more, less) = self.sides_of(l);
        match (more.is_empty(), less.is_empty()) {
            (true, true) => format!("{} >= 0", l.c),
            (false, true) => format!("{more} >= {}", -l.c),
            (true, false) => format!("{less} <= {}", l.c),
            (false, false) => match l.c {
                0 => format!("{more} >= {less}"),
                -1 => format!("{more} > {less}"),
                c if c < 0 => format!("{more} >= {less} + {}", -c),
                c => format!("{less} <= {more} + {c}"),
            },
        }
    }

    /// `l == 0` in Vyrn, each side with no negative term.
    fn equation(&self, l: &Poly) -> String {
        self.compared(l, "==")
    }

    /// `l` compared by `op` with zero in Vyrn, each side with no negative term.
    fn compared(&self, l: &Poly, op: &str) -> String {
        let (more, less) = self.sides_of(l);
        match (more.is_empty(), less.is_empty()) {
            (_, true) => format!("{more} {op} {}", -l.c),
            (true, false) => format!("{less} {op} {}", l.c),
            (false, false) => match l.c {
                0 => format!("{more} {op} {less}"),
                c if c < 0 => format!("{more} {op} {less} + {}", -c),
                c => format!("{less} {op} {more} + {c}"),
            },
        }
    }

    /// The terms `l` adds and those it takes away, each a sum in Vyrn.
    fn sides_of(&self, l: &Poly) -> (String, String) {
        let part = |more: bool| {
            let mut p = l.clone();
            p.ts.retain(|_, k| (*k > 0) == more);
            self.terms(&p.scale(if more { 1 } else { -1 }))
        };
        (part(true), part(false))
    }

    /// `l` in Vyrn.
    fn sum_of(&self, l: &Poly) -> String {
        match (self.terms(l), l.c) {
            (terms, c) if terms.is_empty() => format!("{c}"),
            (terms, 0) => terms,
            (terms, c) if c < 0 => format!("{terms} - {}", -c),
            (terms, c) => format!("{terms} + {c}"),
        }
    }

    fn terms(&self, l: &Poly) -> String {
        let mut out = String::new();
        for (m, k) in &l.ts {
            out += match (out.is_empty(), *k < 0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            if k.abs() != 1 {
                out += &format!("{} * ", k.abs());
            }
            let m: Vec<String> = m.iter().map(|x| self.spelled(*x)).collect();
            out += &m.join(" * ");
        }
        out
    }

    /// The atom `i` in Vyrn.
    fn spelled(&self, i: usize) -> String {
        let array = |a: &usize| self.array_of.get(a).copied();
        let of = |v: &Val| self.sum_of(&v.poly);
        let said = |part: Option<Part>| {
            (part.and_then(|part| (self.say)(part))).unwrap_or_else(|| ANY.into())
        };
        if let Some(name) = self.apart.get(&i) {
            return name.clone();
        }
        self.spells.borrow_mut().insert(i);
        match &self.atoms[i].1 {
            What::Word => said(self.word_of.get(&i).map(|x| Part::Word(*x))),
            What::Count(a) => said(array(a).map(Part::Count)),
            What::At(a, at) => said(array(a).map(|a| Part::At(a, self.sum_of(&at.poly)))),
            What::Quotient(v, d) => match of(v) {
                v if v.contains(' ') => format!("(({v}) / {d})"),
                v => format!("({v} / {d})"),
            },
            What::Flag(_, Cond::Less(a, b)) => format!("({} < {})", of(a), of(b)),
            What::Flag(_, Cond::Same(a, b)) => format!("({} == {})", of(a), of(b)),
            What::Flag(_, Cond::Not(a)) => format!("!({})", of(a)),
            What::Flag(_, Cond::Rel(k, a, b)) => format!("rel{k}({}, {})", of(a), of(b)),
        }
    }

    fn all(&mut self, ps: Vec<(ExprId, ExprId)>) -> (ExprId, ExprId) {
        (ps.into_iter().rev()).fold((self.n.truth, self.n.refl), |r, p| {
            (self.both(p.0, r.0), self.pair(p.0, r.0, p.1, r.1))
        })
    }

    fn shows_poly(&mut self, p: &Poly, s: &State, binds: &[(usize, Val)]) -> Res<(ExprId, ExprId)> {
        let (l, h) = self.sides(p, s, binds)?;
        Some((self.le(l.e, h.e), self.close(&l, &h)?))
    }

    fn shows_quant(&mut self, q: &Quant, s: &State, binds: &[(usize, Val)]) -> Res<ExprId> {
        self.scoped(|w| {
            let mut locals = Vec::new();
            for g in &q.guard {
                let (l, h) = w.sides(g, s, binds)?;
                let p = w.le(l.e, h.e);
                let x = w.local(p);
                w.knows(x, &l, &h);
                locals.push(x);
            }
            if q.any {
                if w.names() {
                    return Some(w.n.refl);
                }
                let given = w.facts.len();
                let (_, _, every) = w.fails(q, s, binds)?;
                let h = w.local(every);
                locals.push(h);
                let Some(p) = w.widen(|w, n| w.witness(h, q, s, binds, n)) else {
                    return w.misses(given, None, |w| w.claimed(q, s, binds));
                };
                return Some(w.bind(false, &locals, p));
            }
            let mut binds = binds.to_vec();
            if q.k != Quant::NONE {
                let (lo, hi) = (w.bound(&q.lo, s, &binds)?, w.bound(&q.hi, s, &binds)?);
                let k = w.local(w.n.int);
                let k_val = w.atom(k, What::Word);
                w.names_word(&k_val, q.k);
                let after = w.next(&k_val);
                let (from, to) = (w.le(lo.e, k), w.le(after.e, hi.e));
                let (a, b) = (w.local(from), w.local(to));
                w.knows(a, &lo, &k_val);
                w.knows(b, &after, &hi);
                locals.extend([k, a, b]);
                binds.push((q.k, k_val));
            }
            for (j, lo) in &q.inner {
                let v = w.bound(lo, s, &binds)?;
                binds.push((*j, v));
            }
            let mut ps = Vec::new();
            for p in &q.body {
                ps.push(w.shows_poly(p, s, &binds)?);
            }
            let p = w.all(ps).1;
            Some(w.bind(false, &locals, p))
        })
    }

    /// The local `k`, `q`'s body at it, and that each `k` in range fails it.
    fn fails(
        &mut self,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<(Val, ExprId, ExprId)> {
        let (lo, hi) = (self.bound(&q.lo, s, binds)?, self.bound(&q.hi, s, binds)?);
        let k = self.local(self.n.int);
        let k_val = self.atom(k, What::Word);
        let after = self.next(&k_val);
        let (from, to) = (self.le(lo.e, k), self.le(after.e, hi.e));
        let mut inner = binds.to_vec();
        inner.push((q.k, k_val.clone()));
        let body = self.body(q, s, &inner)?;
        let absurd = self.absurd();
        let out = self.lg.store().pi(body, absurd);
        let out = self.lg.store().pi(to, out);
        let out = self.lg.store().pi(from, out);
        let every = self.bind(true, &[k], out);
        Some((k_val, body, every))
    }

    /// The proof of `1 <= 0` from `h`, that each value fails `q`'s body, by
    /// one that does not.
    fn witness(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        splits: usize,
    ) -> Res<ExprId> {
        let (one, zero) = (self.num(1), self.num(0));
        let open = self.saturate(&one, &zero);
        if let Some(p) = self.void(&one, &zero) {
            return Some(p);
        }
        if let Some((f, i)) = self.unopened() {
            return self.opened(f, i, |w| w.witness(h, q, s, binds, splits));
        }
        let mut tries: Vec<Val> = Vec::new();
        for i in (0..self.atoms.len()).rev() {
            let at = match &self.atoms[i].1 {
                What::At(_, at) => at.clone(),
                _ => continue,
            };
            if !tries.iter().any(|v| v.poly == at.poly) {
                tries.push(at);
            }
        }
        tries.push(self.bound(&q.lo, s, binds)?);
        for k in tries {
            let p = self.scoped(|w| w.shown_at(h, q, s, binds, &k));
            if p.is_some() {
                return p;
            }
        }
        if splits == 0 {
            return None;
        }
        let absurd = self.absurd();
        for (x, y) in open {
            let p = self.split(&x, &y, absurd, |w| w.witness(h, q, s, binds, splits - 1));
            if p.is_some() {
                return p;
            }
        }
        None
    }

    /// `h` at `k`, where the facts show `k` in range and the body of it.
    fn shown_at(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        k: &Val,
    ) -> Res<ExprId> {
        let (lo, hi) = (self.bound(&q.lo, s, binds)?, self.bound(&q.hi, s, binds)?);
        let after = self.next(k);
        let from = self.linear(&lo, k)?;
        let to = self.linear(&after, &hi)?;
        let mut binds = binds.to_vec();
        binds.push((q.k, k.clone()));
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        let mut ps = Vec::new();
        for p in &q.body {
            let (l, r) = self.sides(p, s, &binds)?;
            let shown = self.scoped(|w| w.search(&l, &r, 1))?;
            ps.push((self.le(l.e, r.e), shown));
        }
        let body = self.all(ps).1;
        Some(self.apps(h, &[k.e, from, to, body]))
    }

    /// A known `any` claim no value is taken from yet, its guards shown.
    fn unopened(&mut self) -> Option<(usize, Vec<ExprId>)> {
        for f in 0..self.facts.len() {
            if self.said.contains(&(f, OPENED)) {
                continue;
            }
            let Fact::Every(q, s, given) = self.facts[f].1.clone() else {
                continue;
            };
            if !q.any {
                continue;
            }
            let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
            let guards: Option<Vec<ExprId>> = (q.guard.iter())
                .map(|g| {
                    let (l, r) = self.sides(g, &s, &binds)?;
                    self.linear(&l, &r)
                })
                .collect();
            if let Some(gs) = guards {
                return Some((f, gs));
            }
        }
        None
    }

    /// The proof of `1 <= 0` by `then`, which reads a value the `any` claim
    /// of fact `f` holds of.
    fn opened(
        &mut self,
        f: usize,
        guards: Vec<ExprId>,
        then: impl FnOnce(&mut Self) -> Res<ExprId>,
    ) -> Res<ExprId> {
        let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
            return None;
        };
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
        let (lo, hi) = (
            self.bound(&q.lo, &s, &binds)?,
            self.bound(&q.hi, &s, &binds)?,
        );
        let (k, body, _) = self.fails(&q, &s, &binds)?;
        let after = self.next(&k);
        let (from, to) = (self.le(lo.e, k.e), self.le(after.e, hi.e));
        let (a, b, c) = (self.local(from), self.local(to), self.local(body));
        let p = self.scoped(|w| {
            w.said.push((f, OPENED));
            w.knows(a, &lo, &k);
            w.knows(b, &after, &hi);
            let mut binds = binds.clone();
            binds.push((q.k, k.clone()));
            w.reads_body(c, &q, &s, &binds)?;
            then(w)
        })?;
        let p = self.bind(false, &[k.e, a, b, c], p);
        let args = [&guards[..], &[p]].concat();
        Some(self.apps(h, &args))
    }

    /// [`Walk::given`], in a case of the search.
    fn supposing(
        &mut self,
        p: ExprId,
        f: impl FnOnce(&mut Self, ExprId) -> Res<ExprId>,
    ) -> Res<ExprId> {
        self.supposed.push(p);
        let out = self.given(p, f);
        self.supposed.pop();
        out
    }

    /// The proof of `goal` by `then` where `x <= y` and where `y < x`.
    fn split(
        &mut self,
        x: &Val,
        y: &Val,
        goal: ExprId,
        mut then: impl FnMut(&mut Self) -> Res<ExprId>,
    ) -> Res<ExprId> {
        self.tries = self.tries.checked_sub(1)?;
        let past = self.next(y);
        let (low, high) = (self.le(x.e, y.e), self.le(past.e, x.e));
        let left = self.supposing(low, |w, h| {
            w.knows(h, x, y);
            then(w)
        })?;
        let right = self.supposing(high, |w, h| {
            w.knows(h, &past, x);
            then(w)
        })?;
        Some(self.model("ordered", &[x.e, y.e, goal, left, right]))
    }

    /// Adds what `h`, a proof of the claim of `ls` and `qs` at `s`, states.
    fn reads(
        &mut self,
        mut h: ExprId,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
        given: Option<&Val>,
    ) -> Res<()> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        for p in ls {
            let (l, hi) = self.sides(p, s, &binds)?;
            let x = self.side(0, h);
            self.knows(x, &l, &hi);
            h = self.side(1, h);
        }
        for q in qs {
            let x = self.side(0, h);
            match q.k == Quant::NONE && q.guard.is_empty() {
                true => self.reads_body(x, q, s, &binds)?,
                false => {
                    // One claim of one state says nothing twice.
                    let same = |f: &(ExprId, Fact)| match &f.1 {
                        Fact::Every(p, t, v) => {
                            **p == *q && t.same(s) && v.as_ref().map(|v| v.e) == given.map(|v| v.e)
                        }
                        _ => false,
                    };
                    if !self.facts.iter().any(same) {
                        let every =
                            Fact::Every(Rc::new(q.clone()), Rc::new(s.clone()), given.cloned());
                        self.facts.push((x, every));
                    }
                }
            }
            h = self.side(1, h);
        }
        Some(())
    }

    /// Adds what `h`, a proof of `q`'s body, states.
    fn reads_body(
        &mut self,
        mut h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<()> {
        let mut binds = binds.to_vec();
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        for p in &q.body {
            let (l, hi) = self.sides(p, s, &binds)?;
            let x = self.side(0, h);
            self.knows(x, &l, &hi);
            h = self.side(1, h);
        }
        Some(())
    }

    fn reads_typed(&mut self, mut h: ExprId, xs: &[Window], ars: &[Window], s: &State) -> Res<()> {
        for (x, (lo, hi)) in xs {
            let v = s.words[self.slot(*x)?].clone();
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            for (l, r) in [(&lo, &v), (&v, &hi)] {
                let x = self.side(0, h);
                self.typing.insert(x);
                self.knows(x, l, r);
                h = self.side(1, h);
            }
        }
        for (a, w) in ars {
            let x = self.side(0, h);
            let a = s.arrays[self.array(*a)?];
            self.facts.push((x, Fact::Elems(a, *w)));
            h = self.side(1, h);
        }
        Some(())
    }

    /// Adds what `h`, a proof that `v` read as a condition is `yes`, states.
    fn reads_cond(&mut self, h: ExprId, v: &Val, yes: bool) {
        let zero = self.num(0);
        let what = match *v.shape {
            Shape::Atom(i) => self.atoms[i].1.clone(),
            _ => What::Word,
        };
        match (what, yes) {
            (What::Flag(_, Cond::Less(a, b)), true) => {
                let p = self.model("flagBefore", &[a.e, b.e, h]);
                let a = self.next(&a);
                self.knows(p, &a, &b);
            }
            (What::Flag(_, Cond::Less(a, b)), false) => {
                let p = self.model("flagNotBefore", &[a.e, b.e, h]);
                self.knows(p, &b, &a);
            }
            (What::Flag(_, Cond::Same(a, b)), true) => {
                let p = self.model("flagSame", &[a.e, b.e, h]);
                self.knows_same(p, &a, &b);
            }
            (What::Flag(_, Cond::Same(a, b)), false) => {
                let p = self.model("flagApart", &[a.e, b.e, h]);
                self.facts.push((p, Fact::Apart(a, b)));
            }
            (What::Flag(_, Cond::Not(a)), _) => {
                let name = if yes { "turnedYes" } else { "turnedNo" };
                let p = self.model(name, &[a.e, h]);
                self.reads_cond(p, &a, !yes);
            }
            (What::Flag(p, Cond::Rel(..)), true) => {
                let one = self.num(1);
                let p = self.model("flagYes", &[p, h]);
                self.knows(p, &one, v);
            }
            (What::Flag(p, Cond::Rel(..)), false) => {
                let p = self.model("flagNo", &[p, h]);
                self.knows(p, v, &zero);
            }
            (_, true) => {
                let p = self.model("wordYes", &[v.e, h]);
                self.facts.push((p, Fact::Apart(v.clone(), zero)));
            }
            (_, false) => {
                let p = self.model("wordNo", &[v.e, h]);
                self.knows_same(p, v, &zero);
            }
        }
        // The branch on a comparison says its value too.
        if let Shape::Atom(i) = *v.shape {
            if let What::Flag(p, c) = &self.atoms[i].1 {
                if !matches!(c, Cond::Rel(..)) {
                    self.said.push((ATOM - 1 - i, i));
                    let (p, one) = (*p, self.num(1));
                    let zero = self.num(0);
                    match yes {
                        true => {
                            let p = self.model("flagYes", &[p, h]);
                            self.knows(p, &one, v);
                        }
                        false => {
                            let p = self.model("flagNo", &[p, h]);
                            self.knows(p, v, &zero);
                        }
                    }
                }
            }
        }
    }

    // The leaves: `a <= b` from the facts.

    /// The proof of `a <= b`, or a refusal it records.
    fn close(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        // A round that dropped a candidate proves nothing: only the other
        // candidates' goals still tell it something, and a row's goal, as what
        // the candidates do not show together, fewer do not.
        let cand = matches!(self.ob, Ob::Inv { cand: Some(_), .. });
        if !self.lost.is_empty() && !cand && !self.every || self.named() || self.names() {
            return Some(self.n.refl);
        }
        // What a fact says needs no search and counts against no cap: a loop
        // keeps most of its invariant by writing nothing it reads.
        if let Some(p) = self.said_by(a, b) {
            return Some(p);
        }
        if self.work > self.most {
            return None;
        }
        let given = self.facts.len();
        let p = self.widen(|w, n| w.search(a, b, n));
        p.or_else(|| {
            let goal = b.poly.plus(&a.poly, -1);
            self.misses(given, Some(&goal), |w| w.order(&goal))
        })
    }

    /// `a <= b` where a fact says it, word for word or as a sum.
    fn said_by(&mut self, a: &Val, b: &Val) -> Option<ExprId> {
        let says = b.poly.plus(&a.poly, -1);
        let (i, p, same) = (self.facts.iter().enumerate()).find_map(|(i, (p, f))| match f {
            Fact::Le(l, h, d) if **d == says => Some((i, *p, l.e == a.e && h.e == b.e)),
            _ => None,
        })?;
        match same {
            true => Some(p),
            false => self.sum(a, b, 1, &vec![(1, vec![0])], &[i], &[says]),
        }
    }

    /// `find` with one more split each time it fails.
    fn widen<T>(&mut self, mut find: impl FnMut(&mut Self, usize) -> Option<T>) -> Option<T> {
        self.tries = TRIES;
        self.dead.clear();
        // What holds with no case split holds for the goals after this one
        // too, so the facts it finds stay.
        let first = find(self, 0);
        first.or_else(|| (1..=SPLITS).find_map(|n| self.scoped(|w| find(w, n))))
    }

    /// Whether a goal begun within the cap is past it by a quarter. Its cases,
    /// each split again, can outgrow the rest of the walk many times over, and
    /// one a little past the cap may still close.
    fn spent(&self) -> bool {
        self.work > self.most + self.most / 4
    }

    fn search(&mut self, a: &Val, b: &Val, splits: usize) -> Res<ExprId> {
        if splits > 0 || self.supposed.is_empty() {
            return self.searched(a, b, splits);
        }
        let mut supposed = self.supposed.clone();
        supposed.sort_unstable();
        let case = (a.e, b.e, supposed);
        if self.dead.contains(&case) {
            return None;
        }
        let p = self.searched(a, b, splits);
        if p.is_none() {
            self.dead.insert(case);
        }
        p
    }

    fn searched(&mut self, a: &Val, b: &Val, splits: usize) -> Res<ExprId> {
        if self.spent() {
            return None;
        }
        if let Some(p) = self.linear(a, b) {
            return Some(p);
        }
        let open = self.saturate(a, b);
        if let Some(p) = self.linear(a, b).or_else(|| self.void(a, b)) {
            return Some(p);
        }
        if let Some(p) = self.products(a, b) {
            return Some(p);
        }
        let goal = self.le(a.e, b.e);
        if self.facts.iter().enumerate().any(|(f, (_, x))| {
            matches!(x, Fact::Every(q, ..) if q.any) && !self.said.contains(&(f, OPENED))
        }) {
            // Where `b < a`, the value an `any` claim holds of shows `1 <= 0`.
            let (one, zero, past) = (self.num(1), self.num(0), self.next(b));
            let high = self.le(past.e, a.e);
            let left = self.given(goal, |_, h| Some(h))?;
            let right = self.supposing(high, |w, h| {
                w.knows(h, &past, a);
                let (f, guards) = w.unopened()?;
                let p = w.opened(f, guards, |w| w.search(&one, &zero, splits))?;
                w.knows(p, &one, &zero);
                w.void(a, b)
            });
            if let Some(right) = right {
                return Some(self.model("ordered", &[a.e, b.e, goal, left, right]));
            }
        }
        if splits == 0 {
            return None;
        }
        // Which write an element the goal reads comes from is a case of its
        // own, and settling one ends: it counts for no split.
        if let Some((x, y)) = self.unsettled(a, b) {
            return self.split(&x, &y, goal, |w| w.search(a, b, splits));
        }
        for (x, y) in open {
            let p = self.split(&x, &y, goal, |w| w.search(a, b, splits - 1));
            if p.is_some() {
                return p;
            }
        }
        None
    }

    /// The order that settles which of the stores into its array wrote an
    /// element `a` or `b` reads, the last one first; `None` where the facts
    /// settle each, or no array has two.
    fn unsettled(&mut self, a: &Val, b: &Val) -> Option<(Val, Val)> {
        let atoms: Vec<usize> = (a.poly.ts.keys().chain(b.poly.ts.keys()).flatten())
            .copied()
            .collect();
        for i in atoms {
            let What::At(mut of, at) = self.atoms[i].1.clone() else {
                continue;
            };
            // One store is a split like any other.
            match &self.seqs[of].1 {
                Write::Put(old, ..) if matches!(self.seqs[*old].1, Write::Put(..)) => {}
                _ => continue,
            }
            while let Write::Put(old, j, _) = self.seqs[of].1.clone() {
                let (after, past) = (self.next(&at), self.next(&j));
                if self.plain(&after, &j).is_none() && self.plain(&past, &at).is_none() {
                    match (self.plain(&j, &at), self.plain(&at, &j)) {
                        (None, _) => return Some((j, at)),
                        (_, None) => return Some((at, j)),
                        _ => break,
                    }
                }
                of = old;
            }
        }
        None
    }

    /// `a <= b` from the facts and the products of two of them.
    fn products(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        if self.guess || (self.reach)(self.ob) < Reach::Bounds {
            return None;
        }
        let goal = b.poly.plus(&a.poly, -1);
        let (from, hs) = self.orders();
        let reach = Reach::Bounds;
        let (_, uses) = vcgen::scaled(&hs, &goal, reach)
            .or_else(|| vcgen::scaled(&hs, &Poly::constant(-1), reach))?;
        for (_, of) in &uses {
            let &[i, j] = &of[..] else { continue };
            let (x, Fact::Le(l, h, _)) = self.facts[from[i]].clone() else {
                continue;
            };
            let (y, Fact::Le(m, n, _)) = self.facts[from[j]].clone() else {
                continue;
            };
            let p = self.model("productOf", &[l.e, h.e, m.e, n.e, x, y]);
            let (ln, hm) = (self.times(&l, &n)?, self.times(&h, &m)?);
            let (lm, hn) = (self.times(&l, &m)?, self.times(&h, &n)?);
            let (low, high) = (self.plus(&ln, &hm), self.plus(&lm, &hn));
            self.knows(p, &low, &high);
        }
        self.linear(a, b).or_else(|| self.void(a, b))
    }

    /// The orders the facts state, each as what is at least 0, by its fact.
    fn orders(&self) -> (Vec<usize>, Vec<Poly>) {
        self.differences().map(|(i, d)| (i, d.clone())).unzip()
    }

    fn differences(&self) -> impl Iterator<Item = (usize, &Poly)> {
        self.facts
            .iter()
            .enumerate()
            .filter_map(|(i, (_, f))| match f {
                Fact::Le(.., d) => Some((i, &**d)),
                _ => None,
            })
    }

    /// Whether the facts show `a <= b` with no split.
    fn plain(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        self.linear(a, b)
    }

    /// Adds what the facts say of the atoms the goal reaches, and answers the
    /// orders no fact decides that would say more.
    fn saturate(&mut self, a: &Val, b: &Val) -> Vec<(Val, Val)> {
        // Each round reads one write further back.
        const ROUNDS: usize = 64;
        let mut open = Vec::new();
        for _ in 0..ROUNDS {
            let before = self.facts.len();
            open.clear();
            let reached = self.reached(a, b);
            for i in &reached {
                self.tells(*i, &mut open);
            }
            self.implied(&mut open);
            self.apart(&mut open);
            self.alike(&reached, &mut open);
            self.far(&reached);
            self.between(&reached);
            if self.facts.len() == before || self.spent() {
                break;
            }
        }
        open
    }

    /// Orders two values that differ, where the facts order them loosely.
    fn apart(&mut self, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            let (h, Fact::Apart(a, b)) = self.facts[f].clone() else {
                continue;
            };
            if self.said.contains(&(f, OPENED)) {
                continue;
            }
            let (low, high) = (self.linear(&a, &b), self.linear(&b, &a));
            let (x, y) = match (low.is_some(), high.is_some()) {
                (true, _) => (&a, &b),
                (_, true) => (&b, &a),
                _ => {
                    open.push((a, b));
                    continue;
                }
            };
            let past = self.next(x);
            let goal = self.le(past.e, y.e);
            let side = |w: &mut Self, l: &Val, r: &Val| {
                let after = w.next(l);
                let p = w.le(after.e, r.e);
                w.given(p, |w, h| {
                    w.knows(h, &after, r);
                    w.linear(&past, y).or_else(|| w.void(&past, y))
                })
            };
            let (Some(left), Some(right)) = (side(self, &a, &b), side(self, &b, &a)) else {
                continue;
            };
            self.said.push((f, OPENED));
            let p = self.model("unequal", &[a.e, b.e, goal, h, left, right]);
            self.knows(p, &past, y);
        }
    }

    /// Adds that reads of one array at equal indexes, and one comparison of
    /// equal values, answer alike.
    fn alike(&mut self, reached: &[usize], open: &mut Vec<(Val, Val)>) {
        // Only two atoms of one kind can: a body names a great many others.
        let mut kinds: BTreeMap<(bool, usize), Vec<usize>> = BTreeMap::new();
        for &i in reached {
            let kind = match &self.atoms[i].1 {
                What::At(a, _) => (true, *a),
                What::Flag(_, Cond::Rel(k, ..)) => (false, *k),
                _ => continue,
            };
            let before = kinds.entry(kind).or_default();
            before.push(i);
            for j in before[..before.len() - 1].to_vec() {
                let told = (ATOM - 1 - i, j);
                if self.said.contains(&told) {
                    continue;
                }
                let (x, y) = (self.atoms[i].clone(), self.atoms[j].clone());
                let (v, w) = (self.atom(x.0, What::Word), self.atom(y.0, What::Word));
                let p = match (x.1, y.1) {
                    (What::At(a, s), What::At(b, t)) if a == b => {
                        let Some((l, h)) = self.equal(&s, &t, open) else {
                            continue;
                        };
                        let xs = self.seqs[a].0;
                        self.model("readSame", &[xs, s.e, t.e, l, h])
                    }
                    (What::Flag(_, Cond::Rel(k, a, b)), What::Flag(_, Cond::Rel(m, c, d)))
                        if k == m =>
                    {
                        let (Some((l, h)), Some((m, n))) =
                            (self.equal(&a, &c, open), self.equal(&b, &d, open))
                        else {
                            continue;
                        };
                        let (rel, k) = (self.relations(), self.lg.nat(k as u64));
                        self.model("relSame", &[rel, k, a.e, b.e, c.e, d.e, l, h, m, n])
                    }
                    _ => continue,
                };
                self.said.push(told);
                self.knows_same(p, &v, &w);
            }
        }
    }

    /// Adds what a quantified fact of each value and the one before it says
    /// of two reads further apart: values that rise or fall at each step do
    /// at any distance.
    fn far(&mut self, reached: &[usize]) {
        for f in 0..self.facts.len() {
            match &self.facts[f].1 {
                Fact::Every(..) if !self.said.contains(&(f, OPENED)) => {
                    if let Some((a, link)) = self.link(f) {
                        // A guard may be known only later.
                        if self.steps_of(f, a, link).is_some() {
                            self.said.push((f, OPENED));
                        }
                    }
                }
                Fact::Steps(a, ..) => {
                    let a = *a;
                    let mut reads: Vec<Val> = Vec::new();
                    for i in reached {
                        if let What::At(b, at) = &self.atoms[*i].1 {
                            // One spelling of a place is enough.
                            if *b == a && !reads.iter().any(|x| x.poly == at.poly) {
                                reads.push(at.clone());
                            }
                        }
                    }
                    for (n, x) in reads.iter().enumerate() {
                        for y in reads.iter().skip(n + 1) {
                            self.apart_by(f, x, y);
                            self.apart_by(f, y, x);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The array fact `f` compares neighbours of, where it is a quantifier
    /// that says each value of one is at most the next, or at least.
    fn link(&self, f: usize) -> Option<(usize, Link)> {
        let Fact::Every(q, s, _) = &self.facts[f].1 else {
            return None;
        };
        if q.any || q.k == Quant::NONE {
            return None;
        }
        // How far past `k` a term of the body reads, and the array.
        let read = |m: &Vec<usize>| {
            let [c] = m[..] else { return None };
            let Atomic::Read { a, r: 1, j } = model::atomic(c) else {
                return None;
            };
            let a = s.arrays[self.array(a)?];
            if j == q.k {
                return Some((a, 0));
            }
            let (_, at) = q.inner.iter().find(|(i, _)| *i == j)?;
            let past = at.plus(&Poly::var(q.k, 1), -1);
            past.ts.is_empty().then_some((a, past.c))
        };
        q.body.iter().find_map(|p| {
            let mut ts = p.ts.iter();
            let (x, up) = ts.next()?;
            let Some((y, down)) = ts.next() else {
                // An order's `before` of the two: false the later one first,
                // or true the earlier one first.
                let [c] = x[..] else { return None };
                let (k, x, y) = model::rel_parts(c)?;
                let ((a, i), (b, j)) = (read(&vec![x])?, read(&vec![y])?);
                let (later, says) = match i > j {
                    true => (i, *up == -1 && p.c <= 0),
                    false => (j, *up == 1 && p.c <= -1),
                };
                let pair = a == b && (i - j).abs() == 1 && self.typing_of.o.contains(&k);
                let link = Link {
                    way: Way::Level(k),
                    high: later,
                    whole: i > j && p.c == 0 && q.body.len() == 1,
                };
                return (pair && says).then_some((a, link));
            };
            let ((a, i), (b, j)) = (read(x)?, read(y)?);
            let (high, low, sign) = if i > j { (i, j, *up) } else { (j, i, *down) };
            let pair = ts.next().is_none() && a == b && high == low + 1;
            let says = p.c <= 0 && *up == -*down && sign.abs() == 1;
            let way = if sign == 1 { Way::Rises } else { Way::Falls };
            let whole = p.c == 0 && q.body.len() == 1;
            (pair && says).then_some((a, Link { way, high, whole }))
        })
    }

    /// Adds that array `a` rises or falls at each step, as fact `f` says of
    /// its neighbours.
    fn steps_of(&mut self, f: usize, a: usize, link: Link) -> Res<()> {
        let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
            return None;
        };
        let binds: Vec<(usize, Val)> = given.iter().map(|v| (self.r, v.clone())).collect();
        self.guards(&q, &s, &binds, &mut Vec::new())?;
        let high = self.int(link.high);
        let (lo, hi) = (
            self.bound(&q.lo, &s, &binds)?,
            self.bound(&q.hi, &s, &binds)?,
        );
        let (lo, hi) = (self.plus(&lo, &high), self.plus(&hi, &high));
        let k = self.local(self.n.int);
        let k_val = self.atom(k, What::Word);
        let past = self.next(&k_val);
        let (above, below) = (self.le(lo.e, k), self.le(past.e, hi.e));
        let (above, below) = (self.local(above), self.local(below));
        let step = self.scoped(|w| {
            w.knows(above, &lo, &k_val);
            w.knows(below, &past, &hi);
            let one = w.num(1);
            let (at, before) = (w.minus(&k_val, &high), w.minus(&k_val, &one));
            w.instance(h, &q, &s, given.as_ref(), &at, &mut Vec::new())?;
            // The fact spells each place its own way.
            let (low, top) = (w.read_as(a, &before)?, w.read_as(a, &k_val)?);
            match link.way {
                Way::Rises => w.linear(&low, &top),
                Way::Falls => w.linear(&top, &low),
                Way::Level(k) => {
                    let first = w.related(k, &low, &top);
                    w.lawful(k, &low, &top, &first);
                    let (back, zero) = (w.related(k, &top, &low), w.num(0));
                    // Each spelling of a place compares as the others do.
                    let reached = w.reached(&back, &zero);
                    w.alike(&reached, &mut Vec::new());
                    w.linear(&back, &zero)
                }
            }
        })?;
        let step = self.bind(false, &[k, above, below], step);
        self.facts.push((step, Fact::Steps(a, link.way, lo, hi)));
        Some(())
    }

    /// Adds how the reads at `x` and at a later `y` compare, by the steps
    /// fact `f` states.
    fn apart_by(&mut self, f: usize, x: &Val, y: &Val) -> Res<()> {
        let (step, Fact::Steps(a, way, lo, hi)) = self.facts[f].clone() else {
            return None;
        };
        let later = self.linear(x, y)?;
        let (from, to) = (self.read(a, x), self.read(a, y));
        let (l, r) = match way {
            Way::Rises => (from, to),
            Way::Falls => (to, from),
            Way::Level(k) => (self.related(k, &to, &from), self.num(0)),
        };
        if self.linear(&l, &r).is_some() {
            return None;
        }
        let (after, end) = (self.next(x), self.next(y));
        let (start, end) = (self.linear(&lo, &after)?, self.linear(&end, &hi)?);
        let xs = self.seqs[a].0;
        let given = [xs, lo.e, hi.e, x.e, y.e, step, start, later, end];
        let p = match way {
            Way::Rises => self.model("risesFar", &given),
            Way::Falls => self.model("fallsFar", &given),
            Way::Level(k) => {
                let (level, one_way) = (self.law(Law::Level(k))?, self.law(Law::OneWay(k))?);
                let (rel, k) = (self.relations(), self.lg.nat(k as u64));
                let (at, says) = given.split_at(5);
                let args = [&[rel, k][..], at, &[level, one_way], says].concat();
                self.model("levelFar", &args)
            }
        };
        self.knows(p, &l, &r);
        Some(())
    }

    /// The proof of a law of the body's relations.
    fn law(&self, of: Law) -> Res<ExprId> {
        self.laws.iter().find(|(l, _)| *l == of).map(|(_, h)| *h)
    }

    /// Adds, of each three values an order compares pairwise, that it puts
    /// the outer two in order only by the one between.
    fn between(&mut self, reached: &[usize]) {
        let mut pairs: HashMap<(usize, ExprId, ExprId), usize> = HashMap::new();
        for i in reached {
            if let What::Flag(_, Cond::Rel(k, a, b)) = &self.atoms[*i].1 {
                if self.typing_of.o.contains(k) {
                    pairs.insert((*k, a.e, b.e), *i);
                }
            }
        }
        let mut found = Vec::new();
        for ((k, z, x), i) in &pairs {
            for ((m, w, y), j) in &pairs {
                if k == m && z == w && x != y && z != y && z != x {
                    if let Some(n) = pairs.get(&(*k, *y, *x)) {
                        found.push((*k, *i, *j, *n));
                    }
                }
            }
        }
        found.sort_unstable();
        for (k, i, j, n) in found {
            let told = (BETWEEN - i, j);
            if self.said.contains(&told) {
                continue;
            }
            let Some(level) = self.law(Law::Level(k)) else {
                continue;
            };
            self.said.push(told);
            let flag = |w: &Self, i: usize| match &w.atoms[i].1 {
                What::Flag(_, Cond::Rel(_, a, b)) => Some((a.clone(), b.clone())),
                _ => None,
            };
            let (Some((z, x)), Some((y, _))) = (flag(self, i), flag(self, n)) else {
                continue;
            };
            let (outer, first, second) = (
                self.related(k, &z, &x),
                self.related(k, &z, &y),
                self.related(k, &y, &x),
            );
            let (rel, r) = (self.relations(), self.lg.nat(k as u64));
            let p = self.model("levelHolds", &[rel, r, x.e, y.e, z.e, level]);
            let both = self.plus(&first, &second);
            self.knows(p, &outer, &both);
        }
    }

    /// The read of array `a` at `at`, which each read a fact has at an equal
    /// place is known to be.
    fn read_as(&mut self, a: usize, at: &Val) -> Res<Val> {
        let out = self.read(a, at);
        for i in 0..self.atoms.len() {
            let v = match &self.atoms[i].1 {
                What::At(b, v) if *b == a && v.poly == at.poly && v.e != at.e => v.clone(),
                _ => continue,
            };
            let (up, down) = (self.linear(at, &v)?, self.linear(&v, at)?);
            let p = self.model("readSame", &[self.seqs[a].0, at.e, v.e, up, down]);
            let same = self.read(a, &v);
            self.knows_same(p, &out, &same);
        }
        Some(out)
    }

    /// The proofs of `a <= b` and `b <= a`, open where only one holds.
    fn equal(&mut self, a: &Val, b: &Val, open: &mut Vec<(Val, Val)>) -> Option<(ExprId, ExprId)> {
        match (self.linear(a, b), self.linear(b, a)) {
            (Some(l), Some(h)) => Some((l, h)),
            (Some(_), None) => {
                self.asked(b, a, open);
                None
            }
            (None, Some(_)) => {
                self.asked(a, b, open);
                None
            }
            _ => None,
        }
    }

    /// Adds the body of each fact that binds nothing and whose guard holds.
    fn implied(&mut self, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
                continue;
            };
            if q.k != Quant::NONE || self.said.contains(&(f, OPENED)) {
                continue;
            }
            let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
            if let Some(args) = self.guards(&q, &s, &binds, open) {
                self.said.push((f, OPENED));
                let p = self.apps(h, &args);
                let _ = self.reads_body(p, &q, &s, &binds);
            }
        }
    }

    /// The proofs of `q`'s guards, or the first one open.
    fn guards(
        &mut self,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        open: &mut Vec<(Val, Val)>,
    ) -> Option<Vec<ExprId>> {
        let mut out = Vec::new();
        for g in &q.guard {
            let (l, r) = self.sides(g, s, binds)?;
            out.push(self.asked(&l, &r, open)?);
        }
        Some(out)
    }

    /// `a <= b` from the facts, which is open where they do not refute it.
    fn asked(&mut self, a: &Val, b: &Val, open: &mut Vec<(Val, Val)>) -> Res<ExprId> {
        let p = self.linear(a, b);
        if p.is_none()
            && !open
                .iter()
                .any(|(x, y)| x.poly == a.poly && y.poly == b.poly)
        {
            let past = self.next(b);
            if self.linear(&past, a).is_none() {
                open.push((a.clone(), b.clone()));
            }
        }
        p
    }

    /// The atoms of the goal and of each fact that shares one with those.
    fn reached(&self, a: &Val, b: &Val) -> Vec<usize> {
        fn atoms(v: &Val) -> impl Iterator<Item = usize> + '_ {
            v.poly.ts.keys().flatten().copied()
        }
        let mut seen = Seen::default();
        atoms(a).chain(atoms(b)).for_each(|x| seen.add(x));
        let all = seen.met.is_empty();
        let goal: Vec<usize> = (seen.met.iter())
            .filter_map(|i| match &self.atoms[*i].1 {
                What::At(a, _) => Some(*a),
                _ => None,
            })
            .collect();
        let pairs: Vec<(&Val, &Val)> = (self.facts.iter())
            .filter_map(|(_, f)| match f {
                Fact::Le(l, h, _) | Fact::Apart(l, h) => Some((l, h)),
                _ => None,
            })
            .collect();
        // A fact not known to agree with the others may show that no run
        // comes here, whatever the goal is.
        for (_, f) in self.facts.iter().skip(self.quiet) {
            if let Fact::Le(l, h, _) | Fact::Apart(l, h) = f {
                atoms(l).chain(atoms(h)).for_each(|x| seen.add(x));
            }
        }
        // A comparison may answer as one of equal values does, and a read
        // the goal makes as one of its array at an equal index.
        let like = |i: usize| match &self.atoms[i].1 {
            What::Flag(_, Cond::Rel(k, ..)) => Some((true, *k)),
            What::At(a, _) if goal.contains(a) => Some((false, *a)),
            _ => None,
        };
        let mut left = pairs.clone();
        let mut kinds: HashSet<(bool, usize)> = HashSet::new();
        // Of `seen`, in the order met, those whose parts are followed.
        let mut followed = 0;
        loop {
            let before = seen.met.len();
            left.retain(|(l, h)| {
                let own = || atoms(l).chain(atoms(h));
                let shares = all || own().any(|x| seen.has(x));
                if shares {
                    own().for_each(|x| seen.add(x));
                }
                !shares
            });
            // The values an atom compares and the index it reads at.
            let mut more = false;
            while followed < seen.met.len() {
                let i = seen.met[followed];
                followed += 1;
                match &self.atoms[i].1 {
                    What::At(_, v) | What::Quotient(v, _) => atoms(v).for_each(|x| seen.add(x)),
                    What::Flag(_, Cond::Rel(_, x, y)) => {
                        atoms(x).chain(atoms(y)).for_each(|x| seen.add(x));
                    }
                    _ => {}
                }
                if let Some(k) = like(i) {
                    more |= kinds.insert(k);
                }
            }
            if more {
                for (l, h) in &pairs {
                    for i in atoms(l).chain(atoms(h)) {
                        if like(i).is_some_and(|k| kinds.contains(&k)) {
                            seen.add(i);
                        }
                    }
                }
            }
            if seen.met.len() == before && followed == before {
                seen.met.sort_unstable();
                return seen.met;
            }
        }
    }

    /// Adds what is known of atom `i`.
    fn tells(&mut self, i: usize, open: &mut Vec<(Val, Val)>) {
        let (e, what) = self.atoms[i].clone();
        let v = self.atom(e, What::Word);
        let once = (ATOM, i);
        let told = self.said.contains(&once);
        match what {
            What::Word => {}
            What::Flag(p, c) if !told => {
                self.said.push(once);
                let (zero, one) = (self.num(0), self.num(1));
                let (l, h) = (self.model("flagLow", &[p]), self.model("flagHigh", &[p]));
                self.knows(l, &zero, &v);
                self.knows(h, &v, &one);
                if let Cond::Rel(k, a, b) = c {
                    self.lawful(k, &a, &b, &v);
                }
            }
            // A comparison says what it compares once its value is known.
            What::Flag(_, Cond::Rel(..)) => {}
            What::Flag(p, _) => {
                let known = (ATOM - 1 - i, i);
                if self.said.contains(&known) {
                    return;
                }
                let (zero, one) = (self.num(0), self.num(1));
                let (yes, h) = if let Some(h) = self.linear(&one, &v) {
                    (true, self.model("flagOn", &[p, h]))
                } else if let Some(h) = self.linear(&v, &zero) {
                    (false, self.model("flagOff", &[p, h]))
                } else {
                    return;
                };
                self.reads_cond(h, &v, yes);
            }
            What::Quotient(n, d) if !told => {
                let (zero, by) = (self.num(0), self.num(u128::from(d)));
                let less = self.lg.nat(d - 1);
                let past = self.next(&n);
                let Some(most) = self.times(&by, &v) else {
                    return;
                };
                if let Some(h) = self.plain(&zero, &n) {
                    let p = self.model("quotientUp", &[n.e, less, h]);
                    let (low, high) = (self.side(0, p), self.side(1, p));
                    let next = self.plus(&most, &by);
                    self.knows(low, &most, &n);
                    self.knows(high, &past, &next);
                } else if let Some(h) = self.plain(&past, &zero) {
                    let p = self.model("quotientDown", &[n.e, less, h]);
                    let (low, high) = (self.side(0, p), self.side(1, p));
                    let (next, up) = (self.next(&most), self.plus(&n, &by));
                    self.knows(low, &n, &most);
                    self.knows(high, &next, &up);
                } else {
                    open.push((zero, n));
                    return;
                }
                self.said.push(once);
            }
            What::Quotient(..) => {}
            What::Count(a) if !told => {
                let xs = self.seqs[a].0;
                let zero = self.num(0);
                let floor = self.model("countFloor", &[xs]);
                match self.seqs[a].1.clone() {
                    Write::Base => {}
                    Write::Put(old, i, x) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let p = self.model("putCount", &[ys, i.e, x.e]);
                        self.knows_same(p, &v, &n);
                    }
                    Write::Push(old, x) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let p = self.model("pushCount", &[ys, x.e]);
                        let n = self.next(&n);
                        self.knows_same(p, &v, &n);
                    }
                    Write::Pop(old) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let one = self.num(1);
                        if let Some(h) = self.plain(&one, &n) {
                            let p = self.model("popCount", &[ys, h]);
                            let less = self.next(&v);
                            self.knows_same(p, &less, &n);
                        } else if let Some(h) = self.plain(&n, &zero) {
                            let p = self.model("popNone", &[ys, h]);
                            self.knows(p, &v, &zero);
                        } else {
                            open.push((n, zero));
                            return;
                        }
                    }
                }
                self.said.push(once);
                self.knows(floor, &zero, &v);
            }
            What::Count(_) => {}
            What::At(a, at) => {
                if !told && !self.tells_read(a, &at, &v, open) {
                    return;
                }
                if !told {
                    self.said.push(once);
                }
                self.instances(a, i, &at, open);
            }
        }
    }

    /// Adds what the laws of relation `k` say of `v`, whether it holds of `a`
    /// and `b`.
    fn lawful(&mut self, k: usize, a: &Val, b: &Val, v: &Val) {
        for (law, h) in self.laws.clone() {
            let rel = self.relations();
            match law {
                Law::OneWay(o) if o == k => {
                    let back = self.related(k, b, a);
                    let k = self.lg.nat(k as u64);
                    let p = self.model("oneWayHolds", &[rel, k, a.e, b.e, h]);
                    let one = self.num(1);
                    let both = self.plus(v, &back);
                    self.knows(p, &both, &one);
                }
                Law::InTurn(t, x, y) if t == k => {
                    let first = self.related(x, a, b);
                    let [t, x, y] = [t, x, y].map(|k| self.lg.nat(k as u64));
                    let p = self.model("inTurnHolds", &[rel, t, x, y, a.e, b.e, h]);
                    self.knows(p, &first, v);
                }
                Law::Turned(t, x) if t == k => {
                    let back = self.related(x, b, a);
                    let [t, x] = [t, x].map(|k| self.lg.nat(k as u64));
                    let p = self.model("reverseHolds", &[rel, t, x, a.e, b.e, h]);
                    self.knows_same(p, v, &back);
                }
                _ => {}
            }
        }
    }

    /// Adds what the write that made array `a` says of its element `v` at
    /// `at`; false where which element it is stays open.
    fn tells_read(&mut self, a: usize, at: &Val, v: &Val, open: &mut Vec<(Val, Val)>) -> bool {
        match self.seqs[a].1.clone() {
            Write::Base => true,
            Write::Put(old, j, x) => {
                let ys = self.seqs[old].0;
                let past = self.next(at);
                if let Some(h) = self.plain(&past, &j) {
                    let was = self.read(old, at);
                    let p = self.model("putBefore", &[ys, j.e, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                let past = self.next(&j);
                if let Some(h) = self.plain(&past, at) {
                    let was = self.read(old, at);
                    let p = self.model("putPast", &[ys, j.e, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                let (up, down) = (self.plain(&j, at), self.plain(at, &j));
                let (zero, n) = (self.num(0), self.count(old));
                let next = self.next(&j);
                let floor = self.plain(&zero, &j);
                let room = self.plain(&next, &n);
                match (up, down) {
                    (Some(up), Some(down)) => {
                        if let (Some(floor), Some(room)) = (floor, room) {
                            let args = [ys, j.e, x.e, at.e, floor, room, up, down];
                            let p = self.model("putOn", &args);
                            self.knows_same(p, v, &x);
                            return true;
                        }
                    }
                    (None, _) => open.push((j, at.clone())),
                    (_, None) => open.push((at.clone(), j)),
                }
                false
            }
            Write::Push(old, x) => {
                let (ys, n) = (self.seqs[old].0, self.count(old));
                let past = self.next(at);
                if let Some(h) = self.plain(&past, &n) {
                    let was = self.read(old, at);
                    let p = self.model("pushOff", &[ys, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                match (self.plain(&n, at), self.plain(at, &n)) {
                    (Some(up), Some(down)) => {
                        let p = self.model("pushOn", &[ys, x.e, at.e, up, down]);
                        self.knows_same(p, v, &x);
                        return true;
                    }
                    (None, _) => open.push((n, at.clone())),
                    _ => {}
                }
                false
            }
            Write::Pop(old) => {
                let (ys, n) = (self.seqs[old].0, self.count(old));
                let past = self.next(at);
                let past = self.next(&past);
                match self.plain(&past, &n) {
                    Some(h) => {
                        let was = self.read(old, at);
                        let p = self.model("popOff", &[ys, at.e, h]);
                        self.knows_same(p, v, &was);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    /// Reads each quantified fact over array `a` at `at`, the index of atom
    /// `i`.
    fn instances(&mut self, a: usize, i: usize, at: &Val, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            if self.said.contains(&(f, i)) {
                continue;
            }
            let (h, fact) = self.facts[f].clone();
            match fact {
                Fact::Elems(b, (lo, hi)) if a == b => {
                    self.said.push((f, i));
                    let p = self.apps(h, &[at.e]);
                    let v = self.read(a, at);
                    let (lo, hi) = (self.int(lo), self.int(hi - 1));
                    let (l, r) = (self.side(0, p), self.side(1, p));
                    self.knows(l, &lo, &v);
                    self.knows(r, &v, &hi);
                }
                Fact::Every(q, s, given) if q.k != Quant::NONE && !q.any => {
                    // `k` where the body reads `a` at `k`.
                    let over = q
                        .body
                        .iter()
                        .any(|p| p.ts.keys().flatten().any(|c| self.reads_at(*c, q.k, a, &s)));
                    // The steps read off a claim of neighbours say all of it,
                    // and reading it at each value it names would walk down
                    // the array.
                    let stepped = self.said.contains(&(f, OPENED));
                    if stepped && self.link(f).is_some_and(|(_, l)| l.whole) {
                        if over && self.in_range(&q, &s, given.as_ref(), at, open).is_some() {
                            self.said.push((f, i));
                        }
                        continue;
                    }
                    if over && self.instance(h, &q, &s, given.as_ref(), at, open).is_some() {
                        self.said.push((f, i));
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether atom `c` of a claim reads array `a` of `s` at local `k`.
    fn reads_at(&self, c: usize, k: usize, a: usize, s: &State) -> bool {
        if let Some((_, x, y)) = model::rel_parts(c) {
            return self.reads_at(x, k, a, s) || self.reads_at(y, k, a, s);
        }
        match model::atomic(c) {
            Atomic::Read { a: b, r: 1, j } if j == k => {
                self.array(b).is_some_and(|b| s.arrays[b] == a)
            }
            _ => false,
        }
    }

    /// What a proof of `q` at `s` takes to say its body at `at`, and what
    /// its locals are: its guards, `at`, and that its range holds `at`.
    #[allow(clippy::type_complexity)]
    fn in_range(
        &mut self,
        q: &Quant,
        s: &State,
        given: Option<&Val>,
        at: &Val,
        open: &mut Vec<(Val, Val)>,
    ) -> Res<(Vec<(usize, Val)>, Vec<ExprId>)> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut args = self.guards(q, s, &binds, open)?;
        let (lo, hi) = (self.bound(&q.lo, s, &binds)?, self.bound(&q.hi, s, &binds)?);
        let next = self.next(at);
        args.push(at.e);
        args.push(self.asked(&lo, at, open)?);
        args.push(self.asked(&next, &hi, open)?);
        Some((binds, args))
    }

    /// Reads `h`, a proof of `q` at `s`, at `at`.
    fn instance(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        given: Option<&Val>,
        at: &Val,
        open: &mut Vec<(Val, Val)>,
    ) -> Res<()> {
        let (mut binds, args) = self.in_range(q, s, given, at, open)?;
        let p = self.apps(h, &args);
        binds.push((q.k, at.clone()));
        self.reads_body(p, q, s, &binds)
    }

    /// `a <= b` as a sum of the orders the facts state.
    fn linear(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        let reach = (self.reach)(self.ob).min(Reach::Ring);
        let goal = b.poly.plus(&a.poly, -1);
        // Only a fact that shares atoms with the goal, through others or not,
        // helps show it.
        let (from, hs) = self.near(goal.ts.keys().cloned().collect(), self.facts.len());
        self.work += hs.len() + 1;
        let (mu, uses) = vcgen::scaled(&hs, &goal, reach)?;
        self.sum(a, b, mu, &uses, &from, &hs)
    }

    /// `a <= b` from facts that contradict each other.
    fn void(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        // The facts before `quiet` agree, so one after them has a part in
        // any contradiction.
        let reach = (self.reach)(self.ob).min(Reach::Ring);
        let new = std::mem::replace(&mut self.quiet, self.facts.len());
        if new == self.facts.len() {
            return None;
        }
        let seen = (self.differences().filter(|(i, _)| *i >= new))
            .flat_map(|(_, d)| d.ts.keys().cloned())
            .collect();
        let (from, hs) = self.near(seen, new);
        self.work += hs.len() + 1;
        let (_, uses) = vcgen::scaled(&hs, &Poly::constant(-1), reach)?;
        self.quiet = new;
        self.sum(a, b, 0, &uses, &from, &hs)
    }

    /// The proof of any `p` from facts that contradict each other.
    fn never(&mut self, p: ExprId) -> Res<ExprId> {
        // A walk that only names its obligations meets each of them.
        if self.naming {
            return None;
        }
        let (zero, one) = (self.num(0), self.num(1));
        let below = self.void(&one, &zero)?;
        let floor = self.plain(&zero, &zero)?;
        Some(self.model("floorNever", &[zero.e, p, floor, below]))
    }

    /// The orders that share a product of atoms with `seen`, through others
    /// or not, and those from fact `new` on: the fact of each and its
    /// difference.
    fn near(
        &self,
        seen: std::collections::BTreeSet<Vec<usize>>,
        new: usize,
    ) -> (Vec<usize>, Vec<Poly>) {
        let hs: Vec<(usize, &Poly)> = self.differences().collect();
        // Most terms are one atom, which a table answers for.
        let mut atoms = Seen::default();
        let mut products: vyrn_logic::FxSet<&[usize]> = Default::default();
        for m in &seen {
            match m[..] {
                [x] => atoms.add(x),
                _ => _ = products.insert(m),
            }
        }
        let mut used: Vec<bool> = hs.iter().map(|(i, _)| *i >= new).collect();
        loop {
            let before = atoms.met.len() + products.len();
            for ((_, h), used) in hs.iter().zip(&mut used) {
                let meets = |m: &Vec<usize>| match m[..] {
                    [x] => atoms.has(x),
                    _ => products.contains(&m[..]),
                };
                if !*used && h.ts.keys().any(meets) {
                    *used = true;
                    for m in h.ts.keys() {
                        match m[..] {
                            [x] => atoms.add(x),
                            _ => _ = products.insert(m),
                        }
                    }
                }
            }
            if atoms.met.len() + products.len() == before {
                break;
            }
        }
        (hs.into_iter().zip(used))
            .filter_map(|((i, h), used)| used.then(|| (i, h.clone())))
            .unzip()
    }

    /// `a <= b` from `mu` times it as the sum `uses` of the facts `from`,
    /// which state `hs`, or from a sum below 0 where `mu` is 0.
    fn sum(
        &mut self,
        a: &Val,
        b: &Val,
        mu: i128,
        uses: &vcgen::PCert,
        from: &[usize],
        hs: &[Poly],
    ) -> Res<ExprId> {
        let goal = b.poly.plus(&a.poly, -1);
        let mut spare = match mu {
            0 => -1,
            mu => mu.checked_mul(goal.c)?.checked_add(mu - 1)?,
        };
        let mut weights = Vec::new();
        let mut used = Vec::new();
        for (k, of) in uses {
            let &[i] = &of[..] else { return None };
            spare = spare.checked_sub(k.checked_mul(hs[i].c)?)?;
            weights.push(self.lg.nat_wide(u128::try_from(*k).ok()?));
            used.push(self.facts[from[i]].clone());
        }
        let spare = self.lg.nat_wide(u128::try_from(spare).ok()?);
        let times = self.lg.nat_wide(mu as u128);
        let nat = self.lg.k(vyrn_logic::NAT[0], 0);
        let weights = self.items(nat, &weights);
        let cert = self
            .lg
            .app("std.arith.Cert.Sum", 0, &[weights, times, spare]);
        // The context: the atoms the certificate reads, in the order met.
        let mut ctx: Vec<usize> = Vec::new();
        let mut claims = self.lg.app("std.arith.Claims.NoClaims", 0, &[]);
        let mut proof = (self.n.truth, self.n.refl);
        for (x, f) in used.iter().rev() {
            let Fact::Le(l, h, _) = f else { return None };
            let (sl, sh) = (
                self.signed(&l.shape, &mut ctx),
                self.signed(&h.shape, &mut ctx),
            );
            claims = self.lg.app("std.arith.Claims.Claim", 0, &[sl, sh, claims]);
            let p = self.le(l.e, h.e);
            proof = (self.both(p, proof.0), self.pair(p, proof.0, *x, proof.1));
        }
        let (sa, sb) = (
            self.signed(&a.shape, &mut ctx),
            self.signed(&b.shape, &mut ctx),
        );
        let ctx: Vec<ExprId> = ctx.iter().map(|i| self.atoms[*i].0).collect();
        let ctx = self.items(self.n.int, &ctx);
        let args = [ctx, claims, sa, sb, cert, self.n.refl, proof.1];
        Some(self.lg.app("std.arith.claimsGive", 0, &args))
    }

    fn signed(&mut self, s: &Shape, ctx: &mut Vec<usize>) -> ExprId {
        let two = |w: &mut Self, name: &str, a: &Shape, b: &Shape, ctx: &mut Vec<usize>| {
            let (a, b) = (w.signed(a, ctx), w.signed(b, ctx));
            w.lg.app(&format!("std.arith.Signed.{name}"), 0, &[a, b])
        };
        let whole = |w: &mut Self, name: &str, n: u128| {
            let n = w.lg.nat_wide(n);
            let t = w.lg.app(name, 0, &[n]);
            w.lg.app("std.arith.Signed.Whole", 0, &[t])
        };
        match s {
            Shape::Num(n) => whole(self, "std.arith.Term.Num", *n),
            Shape::Atom(i) => {
                let at = ctx.iter().position(|j| j == i).unwrap_or_else(|| {
                    ctx.push(*i);
                    ctx.len() - 1
                });
                whole(self, "std.arith.Term.Atom", at as u128)
            }
            Shape::Plus(a, b) => two(self, "Total", a, b, ctx),
            Shape::Minus(a, b) => two(self, "Minus", a, b, ctx),
            Shape::Times(a, b) => two(self, "Product", a, b, ctx),
        }
    }
}

/// The statements `ss` as the model's, each word and array they name added to
/// `slots` and `arrays`.
struct Lower<'a> {
    t: &'a Typing,
    slots: std::collections::BTreeSet<usize>,
    arrays: std::collections::BTreeSet<usize>,
    /// How many loops are lowered.
    loops: usize,
}

impl Lower<'_> {
    fn ex(&mut self, e: &Ex) {
        match e {
            Ex::Var(x) => drop(self.slots.insert(*x)),
            Ex::Lit(_) => {}
            Ex::Len(a) => drop(self.arrays.insert(*a)),
            Ex::Get(a, i) => {
                self.arrays.insert(*a);
                self.ex(i);
            }
            Ex::Div(a, _) | Ex::Fit(_, _, a) => self.ex(a),
            Ex::Rel(_, a, b) => {
                self.ex(a);
                self.ex(b);
            }
            Ex::Call(_, ars, xs) => {
                self.arrays.extend(ars);
                self.slots.extend(xs);
            }
            Ex::Op(_, args) => args.iter().for_each(|a| self.ex(a)),
        }
    }

    fn atom(&mut self, c: usize, own: &[usize]) {
        if let Some((_, x, y)) = model::rel_parts(c) {
            self.atom(x, own);
            return self.atom(y, own);
        }
        let mut local = |x: usize| {
            if !own.contains(&x) {
                self.slots.insert(x);
            }
        };
        match model::atomic(c) {
            Atomic::Local(x) => local(x),
            Atomic::Read { a, r, j } => {
                if r == 1 {
                    local(j);
                }
                self.arrays.insert(a);
            }
        }
    }

    fn poly(&mut self, p: &Poly, own: &[usize]) {
        for c in p.ts.keys().flatten() {
            self.atom(*c, own);
        }
    }

    fn claim(&mut self, ls: &[Poly], qs: &[Quant], own: &[usize]) {
        for p in ls {
            self.poly(p, own);
        }
        for q in qs {
            let mut own = own.to_vec();
            for p in q.guard.iter().chain([&q.lo, &q.hi]) {
                self.poly(p, &own);
            }
            own.push(q.k);
            for (j, lo) in &q.inner {
                self.poly(lo, &own);
                own.push(*j);
            }
            for p in &q.body {
                self.poly(p, &own);
            }
        }
    }

    fn list(&mut self, ss: &[Stmt], out: &mut Vec<Do>) -> Res<()> {
        ss.iter().try_for_each(|s| self.stmt(s, out))
    }

    fn stmt(&mut self, s: &Stmt, out: &mut Vec<Do>) -> Res<()> {
        match s {
            Stmt::Set(x, e) => self.set(*x, e, out)?,
            Stmt::Ite(c, a, b) => {
                self.ex(c);
                let (mut l, mut r) = (Vec::new(), Vec::new());
                self.list(a, &mut l)?;
                self.list(b, &mut r)?;
                out.push(Do::Ite(c.clone(), l, r));
            }
            Stmt::Loop {
                inv, quants, body, ..
            } => {
                self.claim(inv, quants, &[]);
                let n = self.loops;
                self.loops += 1;
                let mut inner = Vec::new();
                self.list(body, &mut inner)?;
                let (mut words, mut arrays) = (Vec::new(), Vec::new());
                writes(&inner, &mut words, &mut arrays);
                words.sort_unstable();
                words.dedup();
                arrays.sort_unstable();
                arrays.dedup();
                inner.insert(0, self.typed(&words, &arrays));
                out.push(Do::Loop {
                    n,
                    inv: inv.clone(),
                    quants: quants.clone(),
                    words,
                    arrays,
                    body: inner,
                });
            }
            Stmt::Block(ss) => self.list(ss, out)?,
            Stmt::Brk => out.push(Do::Break),
            Stmt::Cont => out.push(Do::Continue),
            Stmt::Ret(e) => {
                self.ex(e);
                out.push(Do::Ret(e.clone()));
            }
            Stmt::Check(ls, rule, row) => {
                self.claim(ls, &[], &[]);
                out.push(Do::Check(
                    ls.clone(),
                    Ob::Check(*rule),
                    row.first().copied(),
                ));
            }
            Stmt::Store(a, i, e) => {
                let j = vcgen::ex_poly(i)?;
                let len = Poly::var(model::len_at(*a)?, 1);
                let bounds = vec![j.clone(), len.plus(&j, -1).shift(-1)];
                self.claim(&bounds, &[], &[]);
                self.ex(i);
                self.ex(e);
                let ob = Ob::Check(Raises::Row(Rule::ArrayIndex));
                out.push(Do::Check(bounds, ob, None));
                out.push(Do::Put(*a, i.clone(), e.clone()));
            }
            Stmt::Push(a, e) => {
                let len = Poly::var(model::len_at(*a)?, 1);
                self.arrays.insert(*a);
                self.ex(e);
                // An array of the greatest length runs out of memory.
                let room = len.scale(-1).shift(i128::from(i64::MAX) - 1);
                out.push(Do::Suppose(vec![room], Vec::new()));
                out.push(Do::Push(*a, e.clone()));
            }
            Stmt::Pop(a) => {
                self.arrays.insert(*a);
                out.push(Do::DropLast(*a));
            }
            Stmt::Forget(a) => {
                self.arrays.insert(*a);
                out.push(Do::Forget(Vec::new(), vec![*a]));
                out.push(self.typed(&[], &[*a]));
            }
            Stmt::Trap => out.push(Do::Check(vec![Poly::constant(-1)], Ob::Never, None)),
            Stmt::Assume(ls, qs) => {
                self.claim(ls, qs, &[]);
                out.push(Do::Suppose(ls.clone(), qs.clone()));
            }
        }
        Some(())
    }

    fn set(&mut self, x: usize, e: &Ex, out: &mut Vec<Do>) -> Res<()> {
        self.slots.insert(x);
        self.ex(e);
        let any = |out: &mut Vec<Do>| {
            let w = vcgen::win_t(e, self.t);
            let own = self.t.slot(x);
            let w = (w.0.max(own.0), w.1.min(own.1));
            // Words that turn unknown one after the other do so in one step:
            // the kernel goes through the whole state for each step.
            if let [.., Do::Forget(xs, _), Do::Typed(ws, _)] = &mut out[..] {
                if ws.iter().map(|w| w.0).eq(xs.iter().copied()) && !xs.contains(&x) {
                    xs.push(x);
                    ws.push((x, w));
                    return;
                }
            }
            out.push(Do::Forget(vec![x], Vec::new()));
            out.push(Do::Typed(vec![(x, w)], Vec::new()));
        };
        match e {
            Ex::Call(..) => any(out),
            e if plain(e) => out.push(Do::Set(x, e.clone())),
            _ => any(out),
        }
        Some(())
    }

    fn typed(&self, xs: &[usize], ars: &[usize]) -> Do {
        Do::Typed(
            xs.iter().map(|x| (*x, self.t.slot(*x))).collect(),
            ars.iter().map(|a| (*a, self.t.elems(*a))).collect(),
        )
    }
}

/// Whether the model has an expression for `e`.
fn plain(e: &Ex) -> bool {
    match e {
        Ex::Var(_) | Ex::Lit(_) | Ex::Len(_) => true,
        Ex::Get(_, i) => plain(i),
        Ex::Div(a, _) | Ex::Fit(_, _, a) => plain(a),
        Ex::Rel(_, a, b) => plain(a) && plain(b),
        Ex::Call(..) => false,
        Ex::Op(_, args) => args.iter().all(plain),
    }
}

fn writes(ds: &[Do], xs: &mut Vec<usize>, ars: &mut Vec<usize>) {
    for d in ds {
        match d {
            Do::Set(x, _) => xs.push(*x),
            Do::Put(a, ..) | Do::Push(a, _) | Do::DropLast(a) => ars.push(*a),
            Do::Forget(ys, brs) => {
                xs.extend(ys);
                ars.extend(brs);
            }
            Do::Ite(_, a, b) => {
                writes(a, xs, ars);
                writes(b, xs, ars);
            }
            Do::Loop { body, .. } => writes(body, xs, ars),
            _ => {}
        }
    }
}

/// A goal no search closed.
#[derive(Clone, Debug)]
pub struct Miss {
    pub ob: Ob,
    /// The check row it is of, where one states it.
    pub row: Option<Site>,
    /// Which fact of the row, or of the loop's invariant, it is.
    pub nth: usize,
    /// The goal under what the walk knows there, in Vyrn.
    pub goal: String,
    /// Values of the names it reads that keep what the walk knows and break
    /// it, where a small search finds them.
    pub breaks: Vec<(String, i128)>,
}

/// How [`prove`] answers.
#[derive(Debug)]
pub enum Answer {
    Proved,
    /// The model has no step for a statement, or the body has more goals
    /// than a proof may: the goals no search closed until then.
    Unread(Vec<Miss>),
    /// The goals no search closed.
    Open(Vec<Miss>),
    /// The kernel refuses the proof.
    Refused(String),
}

/// What [`prove`] shows of a body.
pub struct Claim<'a> {
    pub ss: &'a [Stmt],
    /// What holds where the body starts.
    pub pre: &'a [Poly],
    /// What holds of the result, in slot `r`.
    pub post: &'a [Quant],
    pub r: usize,
    pub typing: &'a Typing,
    /// The candidate each entry of each loop's invariant is.
    pub tags: &'a [Vec<Option<usize>>],
    /// The most its searches may read, at most [`WORK`].
    pub most: usize,
    /// Whether the walk goes past a check row it cannot show, as past a
    /// candidate, so that one walk names each.
    pub every: bool,
    /// What a certificate for an obligation may read.
    pub reach: &'a dyn Fn(Ob) -> Reach,
    /// How a refusal spells the body's names.
    pub say: &'a dyn Fn(Part) -> Option<String>,
    /// Whether a local holds a length.
    pub length: &'a dyn Fn(usize) -> bool,
}

/// What a build's profile calls the walks: its count is what their searches
/// read of [`WORK`], the same on every machine.
const FACTS_READ: &str = "vcgen: facts read";

/// Whether the kernel accepts the proof the walk writes of `c`.
pub fn prove(c: &Claim) -> Answer {
    let walked = walk(c, |w, ds| {
        let whole = prof::steps(FACTS_READ, || (w.whole(ds), w.work));
        // A round that ends early still tells which goals failed.
        if w.work <= w.most && !w.failed.is_empty() {
            return Answer::Open(std::mem::take(&mut w.failed));
        }
        match whole.map(|(ty, proof)| w.lg.check(ty, proof)) {
            Some(Ok(())) => Answer::Proved,
            Some(Err(why)) => Answer::Refused(why),
            None => Answer::Unread(std::mem::take(&mut w.failed)),
        }
    });
    walked.unwrap_or(Answer::Unread(Vec::new()))
}

/// The obligations of `c`, in the order a walk meets them; `None` where the
/// model has no step for a statement.
pub fn obligations(c: &Claim) -> Option<Vec<Ob>> {
    walk(c, |w, ds| {
        w.naming = true;
        w.whole(ds).map(|_| std::mem::take(&mut w.met))
    })?
}

/// Runs `f` over the statements of `c` as the model has them.
fn walk<T>(c: &Claim, f: impl FnOnce(&mut Walk, &[Do]) -> T) -> Option<T> {
    let mut low = Lower {
        t: c.typing,
        slots: Default::default(),
        arrays: Default::default(),
        loops: 0,
    };
    low.claim(c.pre, &[], &[]);
    low.claim(&[], c.post, &[c.r]);
    let mut body = Vec::new();
    low.list(c.ss, &mut body)?;
    let slots: Vec<usize> = low.slots.iter().copied().collect();
    let arrays: Vec<usize> = low.arrays.iter().copied().collect();
    let mut ds = vec![
        low.typed(&slots, &arrays),
        Do::Suppose(c.pre.to_vec(), Vec::new()),
    ];
    ds.append(&mut body);
    Some(with_logic(|lg| {
        lg.scoped(|lg| f(&mut Walk::new(lg, c, &slots, &arrays), &ds))
    }))
}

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
            atom_of: HashMap::new(),
            seqs: Vec::new(),
            facts: Vec::new(),
            quiet: 0,
            said: Said::default(),
            locals: Vec::new(),
            steps: HashMap::new(),
            failed: Vec::new(),
            met: Vec::new(),
            naming: false,
            say: c.say,
            length: c.length,
            word_of: HashMap::new(),
            entry: (0, 0),
            spells: Default::default(),
            apart: HashMap::new(),
            array_of: HashMap::new(),
            typing: HashSet::new(),
            tries: 0,
            supposed: Vec::new(),
            dead: HashSet::new(),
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
