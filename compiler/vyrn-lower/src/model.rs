//! The model of a core body as the proofs read it: statements over slots,
//! which `crate::bodyproof` writes as a `Step` of std/logic/body-model, and the logic
//! kernel that checks what is said of it.
//!
//! The model reads a body whose names are integers of any width, `Bool`s,
//! arrays, records and sums of those. A `Bool` is a slot holding 0 or 1. An
//! integer keeps its value in its slot, and an operation whose result is not
//! an `Int64`, or any conversion, fits its type's [`window`] ([`Ex::Fit`]).
//! [`Slots`] places each name; a `let` of an array names the slot of the array
//! it reads. [`prog`] refuses any other body, naming the first row it does not
//! read.
//!
//! What is trusted here is the reading: that the statements do what the body
//! does, and that what an [`Stmt::Assume`] and a [`Typing`] state holds.
//!
//! A polynomial's variables are atoms: a local's slot, or the code [`len_at`],
//! [`get_at`] or [`lit_at`] gives a read of an array.
//!
//! A clause atom is a list of [`Poly`]s, each at least 0: the comparison, and
//! where the atom is not two lone operands, each product and partial sum within
//! `Int64`, which the emitted check requires (`vyrn_codegen::direct`'s
//! `clause_sum`).
//!
//! [`Logic`] owns a logic kernel environment loaded from an image. Every term
//! a query builds is released when the query ends ([`Logic::scoped`]), so a
//! held [`ExprId`] never outlives its query.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;
use vyrn_frontend::hash::{QuickMap, QuickSet};

use vyrn_frontend::ast::{BinOp, Field, FnId, NodeId, Type, TypeDecl, UnOp};
use vyrn_frontend::core::check::{
    Answer, Arm, Arms, Atom, Bounded, Ensures, Flow, Guard, Head, Implied, Opaque, Operand,
    Product, Raises, Side, Site, Stated, Term,
};
use vyrn_frontend::core::{
    rows, Arg, Body, Callee, Claims, Ctor, HeadTerm, Lit, Name, Op, Place, Rhs, St, Test, Use, Val,
};
use vyrn_frontend::order::Order;
use vyrn_frontend::prelude::{self, is_length, ShapeMap};
use vyrn_frontend::types::{substitute_bound, Bound};
pub use vyrn_logic::ExprId;
use vyrn_logic::{image, BigUint, Env, Expr};

mod alone;
mod contracts;
mod keeps;
mod logic;
mod poly;
mod reading;
mod rows;
mod slots;
mod stmts;
mod values;

pub(crate) use alone::{alone, pieces};
pub use contracts::*;
pub use poly::*;
pub use reading::*;
use rows::*;
pub use slots::*;
pub use stmts::*;

/// The logic kernel with std/logic loaded.
pub struct Logic {
    env: Env,
}

/// A monomial: the product of the atoms it lists, sorted.
pub type Mono = Vec<usize>;

/// The largest factor a printed `!=` gives its first name.
const ROOT: i128 = 64;

/// The atoms below it are locals.
pub const ATOMS: usize = 1 << 20;
/// An element's index, a local or a literal, is below it.
pub const WIDE: usize = 1 << 10;

/// How many fresh locals a proof may take past [`Slots::bound`] and the
/// inner binders.
pub const FRESH: usize = 16;

/// The most ghosts a body keeps ([`Ghosts`]), and the most writes that set
/// one again: each such write sets a slot of its own, which it then copies
/// into the ghost, so a later write moves no fact an earlier one stated.
pub const GHOSTS: usize = 16;
pub const REGHOSTS: usize = 48;

/// How many inner binders a quantifier may take, each holding the bound
/// name plus a literal for an element at it: `xs[k - 1]`.
pub const INNER: usize = 2;

/// The program's type declarations, by name.
pub type Types = QuickMap<String, TypeDecl>;

/// Why a type argument leaves a declaration outside the model.
const OUTSIDE: &str = "a declaration whose type arguments the model cannot substitute";

/// The window a value of `Int64` fills: the `2^64` values from `-2^63`.
pub const INT64: (i128, u128) = (i64::MIN as i128, 1 << 64);

/// The window an integer type's values fill: its least value and how many
/// there are; `None` for `Int64`, whose operations fit [`INT64`]
/// themselves, and for every type that is no integer. A slot holds
/// `[-2^63, 2^64)`, every width's window.
pub(crate) fn window(ty: &Type) -> Option<(i128, u128)> {
    let Type::IntN { bits, signed } = *ty else {
        return None;
    };
    let m = 1u128 << bits;
    Some((if signed { -((m / 2) as i128) } else { 0 }, m))
}

/// The bounds `[lo, hi)` every value of `ty` lies in: an integer's window,
/// and `[0, 2)` for a `Bool`; `None` for every other type.
pub fn bounds(ty: &Type) -> Option<(i128, i128)> {
    match ty {
        Type::Bool => Some((0, 2)),
        Type::Int => Some((INT64.0, INT64.0 + INT64.1 as i128)),
        t => window(t).map(|(lo, m)| (lo, lo + m as i128)),
    }
}

/// A typing: the bounds each slot and each array's elements
/// keep through a run, by slot; a slot it names no bounds of holds any
/// value of [`WORD`].
#[derive(Clone, Debug, Default)]
pub struct Typing {
    pub v: Vec<(usize, (i128, i128))>,
    pub a: Vec<(usize, (i128, i128))>,
    /// The relations that are orders' `before`: none holds both ways.
    pub o: Vec<usize>,
    /// `(t, (a, b))`: relation `t` is `a`, then `b` among `a`'s ties.
    pub t: Vec<(usize, (usize, usize))>,
    /// `(t, a)`: relation `t` is `a` with its operands turned round.
    pub d: Vec<(usize, usize)>,
}

/// The bounds of a value of any integer type.
pub const WORD: (i128, i128) = (i64::MIN as i128, 1 << 64);

impl Typing {
    /// `winOf T.v x`.
    pub fn slot(&self, x: usize) -> (i128, i128) {
        win_of(&self.v, x)
    }

    /// `winOf T.a a`.
    pub fn elems(&self, a: usize) -> (i128, i128) {
        win_of(&self.a, a)
    }
}

fn win_of(l: &[(usize, (i128, i128))], x: usize) -> (i128, i128) {
    match l.iter().find(|(y, _)| *y == x) {
        Some((_, (lo, hi))) if WORD.0 <= *lo && *lo <= 0 && 0 < *hi && *hi <= WORD.1 => (*lo, *hi),
        _ => WORD,
    }
}

/// The value literal `v` of a type with window `w` holds: the one in the
/// window its bits give, so a `UInt64` literal past `Int64` reads as itself.
pub(crate) fn lit_in(v: i64, w: Option<(i128, u128)>) -> i128 {
    match w {
        Some((lo, m)) => (i128::from(v) - lo).rem_euclid(m as i128) + lo,
        None => i128::from(v),
    }
}

/// Whether `rhs` writes no name but the one its row binds: a read, a value,
/// an operator, a literal, or a call that modifies no argument and is no
/// builtin that resizes or rewrites one.
fn pure(rhs: &Rhs) -> bool {
    match rhs {
        Rhs::Read(_) | Rhs::Val(_) | Rhs::Prim(..) | Rhs::Make(..) => true,
        Rhs::Call { callee, args, .. } => {
            prelude::flows(callee).is_empty()
                && (args.iter()).all(|(_, c)| *c != vyrn_frontend::ast::Capability::Modify)
        }
        _ => false,
    }
}

/// Whether the model `ss` reads no oracle and assumes nothing, so
/// a run of it reads only its arguments.
fn evaluates(ss: &[Stmt]) -> bool {
    fn ex(e: &Ex) -> bool {
        match e {
            Ex::Call(..) => false,
            Ex::Var(_) | Ex::Lit(_) | Ex::Len(_) => true,
            Ex::Get(_, e) | Ex::Div(e, _) | Ex::Fit(_, _, e) => ex(e),
            Ex::Rel(_, a, b) => ex(a) && ex(b),
            Ex::Op(_, a) => a.iter().all(ex),
        }
    }
    ss.iter().all(|s| match s {
        Stmt::Set(_, e) | Stmt::Ret(e) | Stmt::Push(_, e) => ex(e),
        Stmt::Store(_, i, e) => ex(i) && ex(e),
        Stmt::Ite(c, a, b) => ex(c) && evaluates(a) && evaluates(b),
        Stmt::Loop { body, .. } | Stmt::Block(body) => evaluates(body),
        Stmt::Assume(..) | Stmt::Forget(_) => false,
        _ => true,
    })
}

/// An argument of a call, and how the callee takes it.
type Passed = (Arg, vyrn_frontend::ast::Capability);

/// The oracle an inner element of an array of arrays reads: a
/// proof reads no call's value, so each read is any value of its window.
const OPAQUE: usize = 1 << 20;

/// Any value of window `w`, from `lo` below `hi`: the oracle's, which
/// a proof reads as every value there; every word without a window.
fn any(w: Option<(i128, i128)>) -> Ex {
    let call = Ex::Call(OPAQUE, Vec::new(), Vec::new());
    match w {
        Some((lo, hi)) => Ex::Fit(lo, (hi - lo) as u128, Box::new(call)),
        None => call,
    }
}

/// The most bytes of a string literal the model pushes one by one.
const LITERAL: usize = 64;

/// `len a = len x` for each array `a` of array of records name `x` past the
/// name's own, as pairs `0 <= p`: every array of one holds one length.
fn same_lengths(slots: &Slots, x: usize) -> Result<Vec<Poly>, Unfit> {
    let at = |a: usize| len_at(a).map(|l| Poly::var(l, 1));
    let x_len = at(x).ok_or("an array past a clause's atoms")?;
    let mut polys = Vec::new();
    for (a, _) in slots.lists(x).into_iter().skip(1) {
        let a_len = at(a).ok_or("an array past a clause's atoms")?;
        polys.push(a_len.plus(&x_len, -1));
        polys.push(x_len.plus(&a_len, -1));
    }
    Ok(polys)
}

/// The element of array `a` at local `x`.
pub fn get_at(a: usize, x: usize) -> Option<usize> {
    (x < WIDE).then(|| code(a, x, 1)).flatten()
}

/// Element `j` of array `a`.
pub fn lit_at(a: usize, j: i128) -> Option<usize> {
    let j = usize::try_from(j).ok().filter(|j| *j < WIDE)?;
    code(a, j, 2)
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// The greatest length of an array: an allocation past it traps, so a step
/// by a word of 32 bits from an index below a length never wraps.
pub(crate) const LENGTHS: i128 = crate::facts::LEN_MAX as i128;

/// Why a body has no model: the first construct it does not read.
pub type Unfit = &'static str;

/// The statements of `body` over `slots`, each loop's invariant taken from
/// its row.
pub fn prog(body: &Body, slots: &Slots) -> Result<Vec<Stmt>, Unfit> {
    read_whole(body, slots, Mode::Shows).map(|(ss, _)| ss)
}

/// [`prog`] with each check a build runs assumed, not shown: past it, a
/// run of the program holds what it checks. A panic ends the run the same
/// way. The goals left are the rows a pass removed, and the proof rows.
/// Where `mode` lets an operation wrap as the wasm does
/// ([`Arrays::wrapping`]), no goal asks it fits.
pub fn removed(
    body: &Body,
    slots: &Slots,
    mode: Mode,
    contract: Option<Contract>,
) -> Result<Vec<Stmt>, Unfit> {
    let contract = contract.map(|c| Contract { oblige: false, ..c });
    let whole = contract.is_some();
    let mut ss = model_of(body, slots, &std::cell::Cell::new(true), mode, contract)?;
    if whole {
        // What no value decides is shown before the first row, so no path to
        // it is walked.
        let mut fixed = Vec::new();
        take_fixed(&mut ss, &mut fixed);
        ss.splice(0..0, fixed);
        ss = ended(ss, true);
    }
    Ok(sliced(ss, slots.test, Goals::Every))
}

/// `sum(k * part) >= 0` over the fields of one record value.
pub type Invariant = Vec<(Part, i64)>;

/// What the model makes of a check a build runs and of an operation's
/// overflow.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    /// Every check is a goal, and so is each operation's fit.
    Shows,
    /// A check a build runs is assumed.
    Assumes,
    /// As `Assumes`, and an `Int64` operation wraps.
    Wraps,
    /// As `Wraps`, and so do an operation of every other width and a
    /// conversion, each exact where tests of its operands show it fits.
    WrapsAll,
}

/// The array each array name reads: a `let` of an array names the array it
/// reads, and a `push` names the array it grows.
struct Arrays<'a> {
    slots: &'a Slots,
    root: Vec<usize>,
    /// Each `(x, e)` where the rows so far, with no branch or loop between,
    /// set local `x` to `e`, a local or a comparison of locals and literals,
    /// and wrote neither `x` nor a local `e` reads since, so `x` holds the
    /// value of `e`. A proof reads no expression through a local that
    /// an element atom or a branch reads, so an element read and a branch at
    /// a copy `x` of `y` read `y`, and a copy of a comparison sets the
    /// comparison, which a branch splits on. Each reads the same value.
    known: Vec<(usize, Ex)>,
    /// The names no row reads but a drop: a value of a type parameter one
    /// binds is never read.
    unread: Vec<usize>,
    /// How many loops enclose the row being read.
    depth: usize,
    /// Where an implication of the result clause names an array result, the
    /// body: each return checks it over the array it hands back.
    returned: Option<&'a Body>,
    body: &'a Body,
    ghosts: &'a Ghosts,
    /// The arrays whose length the rows so far bound in `0..=MAX`: each
    /// parameter's, and each fresh array's. A loop keeps each bound.
    sized: Vec<usize>,
    /// For each name that holds an element of an array of arrays or a field
    /// of a record, the type of its elements: the name's slot holds its
    /// length, as it stood where the name took it.
    views: Vec<Option<Type>>,
    /// Whether one `let` alone binds each name.
    once: Vec<bool>,
    /// Whether each name is at least zero wherever it is read ([`naturals`]).
    natural: Vec<bool>,
    /// Whether a row stores another array into each name, a local array:
    /// the model holds its length alone ([`reassigned`]).
    reassigned: Vec<bool>,
    /// Whether each row so far is read, none left any value.
    whole: bool,
    /// Whether a check a build runs is assumed, and a panic passed by no
    /// run ([`removed`]).
    kept: bool,
    /// Which operations wrap ([`Arrays::wrapping`]).
    mode: Mode,
    /// The record invariants the rows assume and, where it obliges, show.
    contract: Option<Contract<'a>>,
    /// Whether a row may leave each name's record other than as it arrived
    /// ([`dirty`]): only such a name shows its invariants.
    dirty: Vec<bool>,
    /// What the contracts the rows met state of each element of an array.
    every: std::cell::RefCell<Vec<Quant>>,
    /// The slot of each record field that holds the length of an integer
    /// array some contract bounds each element of: the array of that number
    /// holds the elements, as many as the slot says ([`Arrays::elems_after`]).
    fields: Vec<usize>,
    /// Those of [`Arrays::fields`] a row takes the array out of only to put
    /// the same one back ([`put_back`]).
    stable: Vec<usize>,
    /// The array names a call answers whose slot holds their length and
    /// whose elements a contract bounds, which the array of that number
    /// holds.
    fresh: Vec<usize>,
    /// For each name whose slot holds its length, the array that holds its
    /// elements, if one does.
    holds: Vec<Option<usize>>,
    /// Whether each name is a [`needed`] integer array a row stores another
    /// over: the array of its number holds its elements, and no other name's.
    own: Vec<bool>,
    /// Whether each name's value or elements may show something ([`needed`]).
    needed: Vec<bool>,
    /// Whether each name holds its invariants as the rows so far left it,
    /// shown or assumed with no write since, in straight-line rows: a name
    /// that does shows them again nowhere.
    shown: Vec<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two oracles' values stay two: a slice keeps each write of the test slot
    /// that a needed name reads, so `x == y` of two values the model takes as
    /// any is no goal the cut rows show. Cutting those writes left every read
    /// of the slot one value, fixed for the run, and closed the goal.
    #[test]
    fn a_slice_keeps_each_oracle_write_a_needed_name_reads() {
        let test = 9;
        let read = |x| [Stmt::Set(test, any(None)), Stmt::Set(x, Ex::Var(test))];
        let mut ss: Vec<Stmt> = read(1).into_iter().chain(read(2)).collect();
        let equal = Poly::var(1, 1).plus(&Poly::var(2, 1), -1);
        ss.push(Stmt::Check(
            vec![equal.clone(), equal.scale(-1)],
            Raises::Where,
            Vec::new(),
        ));
        assert_eq!(sliced(ss.clone(), test, Goals::Clauses), ss);
    }

    #[test]
    fn a_slice_lets_a_test_that_reads_no_needed_unit_pick_either_branch() {
        let (test, byte, out, picked) = (9, 2, 3, 1);
        let len = Poly::var(len_at(out).expect("an array's length"), 1);
        let ss = vec![
            Stmt::Set(picked, Ex::Op(Calc::Eq, vec![Ex::Var(byte), Ex::Lit(46)])),
            Stmt::Ite(
                Ex::Var(picked),
                vec![Stmt::Push(out, Ex::Lit(92)), Stmt::Push(out, Ex::Var(byte))],
                vec![Stmt::Push(out, Ex::Var(byte))],
            ),
            Stmt::Check(vec![len], Raises::Where, Vec::new()),
        ];
        let [Stmt::Block(b), Stmt::Check(..)] = &sliced(ss, test, Goals::Clauses)[..] else {
            panic!("the test's own row stays");
        };
        assert!(
            matches!(&b[..], [Stmt::Set(t, _), Stmt::Ite(Ex::Var(u), ..)] if *t == test && *u == test)
        );
    }

    /// Rows past the last goal go only where every run of them returns: one
    /// that may leave the loop around it still runs what follows that loop.
    #[test]
    fn rows_past_every_goal_end_in_a_bare_return() {
        let ret = |x| Stmt::Ret(Ex::Var(x));
        let set = |x| Stmt::Set(x, Ex::Lit(1));
        let done = || Stmt::Ret(Ex::Lit(0));
        let ite = |a, b| Stmt::Ite(Ex::Var(1), a, b);
        let check = || {
            let at = Poly::var(2, 1);
            Stmt::Check(vec![at], Raises::Where, Vec::new())
        };

        let early = vec![ite(vec![set(3), ret(3)], vec![]), check(), set(4)];
        let cut = vec![ite(vec![done()], vec![]), check(), done()];
        assert_eq!(ended(early, true), cut);

        let both = vec![check(), ite(vec![ret(3)], vec![set(3), ret(4)])];
        assert_eq!(ended(both, false), vec![check(), done()]);

        let jump = vec![ite(vec![set(3), Stmt::Brk], vec![]), ret(3)];
        assert_eq!(ended(jump.clone(), false)[0], jump[0]);

        let falls = vec![ite(vec![set(3)], vec![ret(3)])];
        let kept = vec![ite(vec![set(3)], vec![done()])];
        assert_eq!(ended(falls, false), kept);
    }
}
