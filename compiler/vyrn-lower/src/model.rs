//! The model: a core body of the toy fragment as a `Vyrn.Stmt` term of
//! std/logic (`vyrn-logic/logic/Logic.lean`), and the logic kernel that
//! evaluates such terms.
//!
//! The toy fragment: every name of the body is an `Int64`, a `Bool`, an
//! `Array<Int64>`, or a record whose fields are `Int64` and `Bool`; a `Bool`
//! is an `Int64` holding 0 or 1. Its rows are lets and stores of a value or
//! of `+ - * == != < <= > >= && || ! -`, lets of an array's length or
//! element, a store of an element, `push` and `pop`, lets, stores and reads
//! of a record's fields, a record literal, `if`, loops, blocks, `break`,
//! `continue`, `return` of a value, traps, index checks, and checks of
//! clauses whose atoms compare sums with `< <= > >= ==` and no case of `or`.
//! [`Slots`] places each name in `Vyrn.Env`; a `let` of an array names the
//! slot of the array it reads. [`prog`] refuses any other body, naming the
//! first row outside the fragment.
//!
//! [`prog`] writes the body as [`Stmt`], which mirrors `Vyrn.Stmt` one
//! constructor to one, and [`term`] writes that as the kernel's term. The
//! tactics (`crate::vcgen`) read the mirror; only the term is trusted.
//!
//! A polynomial's variables are `Vyrn.Env.vals`'s atoms: a local's slot, or
//! the code [`len_at`], [`get_at`] or [`lit_at`] gives a read of an array.
//!
//! A clause atom is a list of `Vyrn.Poly`, each meaning `0 <= p`: the
//! comparison, and where the atom is not two lone operands, each product and
//! partial sum within `Int64`, which the emitted check requires
//! (`vyrn_codegen::direct`'s `clause_sum`).
//!
//! [`Logic`] owns a logic kernel environment loaded from an export of
//! std/logic. Every term a query builds is released when the query ends
//! ([`Logic::scoped`]), so a held [`ExprId`] never outlives its query.

use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;

use vyrn_frontend::ast::{BinOp, Field, Type, TypeDecl, UnOp};
use vyrn_frontend::core::check::{Arm, Arms, Atom, Bounded, Guard, Operand, Product, Raises, Side};
use vyrn_frontend::core::{Arg, Body, Ctor, Lit, Name, Op, Place, Rhs, St, Val};
pub use vyrn_logic::ExprId;
use vyrn_logic::{export, image, BigUint, Env, Expr};

/// The logic kernel with std/logic loaded.
pub struct Logic {
    env: Env,
}

/// A linear form `c + sum ts[i] * x_i` over the slots, as `Vyrn.Lin` reads
/// it: the certificates of `crate::facts` check over it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lin {
    pub c: i128,
    pub ts: Vec<i128>,
}

/// A monomial: the product of the atoms it lists, sorted, as `Vyrn.Mono`.
pub type Mono = Vec<usize>;

/// `Vyrn.atoms`: the atoms below it are locals.
pub const ATOMS: usize = 1 << 20;
/// `Vyrn.wide`: an element's index, a local or a literal, is below it.
pub const WIDE: usize = 1 << 10;

/// How many fresh locals a proof may take past [`Slots::bound`].
pub const FRESH: usize = 16;

/// The program's type declarations, by name.
pub type Types = HashMap<String, TypeDecl>;

/// What a name of the body holds in the model.
enum Kind {
    /// An `Int64` or a `Bool`, in the name's own slot.
    Scalar,
    /// An `Array<Int64>`, the list `Vyrn.Env.a` holds at the name's slot.
    Array,
    /// A record: field `fields[i]` in slot `first + i`, in declaration order.
    Record { first: usize, fields: Vec<Field> },
}

/// Where the model keeps each name of a body in `Vyrn.Env`: a scalar or an
/// array at the name's index in [`Body::names`], a record's fields one slot
/// each past the names, then the result, the quantifiers' bound and the
/// proof's fresh locals. A record has no slot of its own, so a row that
/// reads a record whole names each field.
pub struct Slots {
    kinds: Vec<Kind>,
    /// The result's slot, past every field's.
    pub r: usize,
}

impl Slots {
    /// The slots of `body`'s names, whose record types `types` declares;
    /// `Err` for a name of a type outside the fragment.
    pub fn of(body: &Body, types: &Types) -> Result<Slots, Unfit> {
        let scalar = |t: &Type| matches!(t, Type::Int | Type::Bool);
        let mut next = body.names.len();
        let mut kinds = Vec::with_capacity(body.names.len());
        for n in &body.names {
            let kind = match &n.ty {
                t if scalar(t) => Kind::Scalar,
                t if t.array_of() == Some(&Type::Int) => Kind::Array,
                Type::Named(t) => {
                    let fields = match types.get(t) {
                        Some(d) if d.type_params.is_empty() => match &d.base {
                            Type::Record(fs) if fs.iter().all(|f| scalar(&f.ty)) => fs,
                            _ => return Err("a record with a field other than Int64 or Bool"),
                        },
                        _ => return Err(
                            "a name of a type other than Int64, Bool, Array<Int64> and a record",
                        ),
                    };
                    let first = next;
                    next += fields.len();
                    Kind::Record {
                        first,
                        fields: fields.clone(),
                    }
                }
                _ => {
                    return Err(
                        "a name of a type other than Int64, Bool, Array<Int64> and a record",
                    )
                }
            };
            kinds.push(kind);
        }
        Ok(Slots { kinds, r: next })
    }

    /// The slot a quantifier binds, past the result's: one serves them all,
    /// as none nests in another. The proof's fresh locals follow it.
    pub fn bound(&self) -> usize {
        self.r + 1
    }

    fn kind(&self, x: usize) -> &Kind {
        self.kinds.get(x).unwrap_or(&Kind::Scalar)
    }

    fn array(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Array)
    }

    /// The fields of record name `x`, each with its slot; empty for a name
    /// that is no record.
    pub fn fields(&self, x: usize) -> impl Iterator<Item = (usize, &Field)> {
        let (first, fields): (usize, &[Field]) = match self.kind(x) {
            Kind::Record { first, fields } => (*first, fields),
            _ => (0, &[]),
        };
        (fields.iter().enumerate()).map(move |(i, f)| (first + i, f))
    }

    fn record(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Record { .. })
    }

    /// The slot of field `f` of record name `x`.
    pub fn field(&self, x: usize, f: &str) -> Option<usize> {
        self.fields(x).find(|(_, g)| g.name == f).map(|(y, _)| y)
    }

    /// The record name and the field slot `y` holds.
    pub fn owner(&self, y: usize) -> Option<(usize, &str)> {
        (0..self.kinds.len()).find_map(|x| {
            self.fields(x)
                .find(|(z, _)| *z == y)
                .map(|(_, f)| (x, &*f.name))
        })
    }
}

fn code(a: usize, j: usize, r: usize) -> Option<usize> {
    let q = a.checked_mul(WIDE)?.checked_add(j)?;
    ATOMS.checked_add(q.checked_mul(3)?)?.checked_add(r)
}

/// `Vyrn.lenAt`: the length of array `a`.
pub fn len_at(a: usize) -> Option<usize> {
    code(a, 0, 0)
}

/// `Vyrn.getAt`: the element of array `a` at local `x`.
pub fn get_at(a: usize, x: usize) -> Option<usize> {
    (x < WIDE).then(|| code(a, x, 1)).flatten()
}

/// `Vyrn.litAt`: element `j` of array `a`.
pub fn lit_at(a: usize, j: i128) -> Option<usize> {
    let j = usize::try_from(j).ok().filter(|j| *j < WIDE)?;
    code(a, j, 2)
}

/// What atom `c` reads: a local, or the array, the kind of read (`0` the
/// length, `1` an element at a local, `2` an element) and the local or the
/// index, as `Vyrn.Env.vals` decodes it.
pub enum Atomic {
    Local(usize),
    Read { a: usize, r: usize, j: usize },
}

pub fn atomic(c: usize) -> Atomic {
    match c.checked_sub(ATOMS) {
        None => Atomic::Local(c),
        Some(d) => Atomic::Read {
            a: d / 3 / WIDE,
            r: d % 3,
            j: d / 3 % WIDE,
        },
    }
}

/// `Vyrn.dep`: whether atom `c` is an element at local `x`.
fn dep(x: usize, c: usize) -> bool {
    matches!(atomic(c), Atomic::Read { r: 1, j, .. } if j == x)
}

/// A polynomial `c + sum k * m` over the slots, as `Vyrn.Poly` reads it, and
/// the fact `0 <= c + ...` where it stands for one. No coefficient is zero.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Poly {
    pub c: i128,
    pub ts: BTreeMap<Mono, i128>,
}

impl Poly {
    pub fn constant(c: i128) -> Poly {
        Poly {
            c,
            ts: BTreeMap::new(),
        }
    }

    pub fn var(x: usize, k: i128) -> Poly {
        Poly::constant(0).plus_term(vec![x], k)
    }

    /// `self + k * m`; the empty monomial is the constant.
    fn plus_term(mut self, m: Mono, k: i128) -> Poly {
        if m.is_empty() {
            self.c += k;
            return self;
        }
        let v = self.ts.entry(m).or_insert(0);
        *v += k;
        if *v == 0 {
            self.ts.retain(|_, v| *v != 0);
        }
        self
    }

    /// Each term, the constant first as the empty monomial.
    fn terms(&self) -> impl Iterator<Item = (Mono, i128)> + '_ {
        std::iter::once((Vec::new(), self.c)).chain(self.ts.iter().map(|(m, k)| (m.clone(), *k)))
    }

    /// `self + k * o`.
    pub fn plus(&self, o: &Poly, k: i128) -> Poly {
        (o.terms()).fold(self.clone(), |p, (m, v)| p.plus_term(m, k * v))
    }

    pub fn scale(&self, k: i128) -> Poly {
        Poly::constant(0).plus(self, k)
    }

    pub fn shift(mut self, by: i128) -> Poly {
        self.c += by;
        self
    }

    /// `self * o`; `None` where a coefficient passes `i128`.
    pub fn mul(&self, o: &Poly) -> Option<Poly> {
        let mut out = Poly::constant(0);
        for (m, k) in self.terms() {
            for (n, j) in o.terms() {
                let mut mn: Mono = m.iter().chain(&n).copied().collect();
                mn.sort_unstable();
                out = out.plus_term(mn, k.checked_mul(j)?);
            }
        }
        Some(out)
    }

    /// `self` with slot `x` replaced by `e`, as `Vyrn.Poly.subst`.
    pub fn subst(&self, x: usize, e: &Poly) -> Option<Poly> {
        let mut out = Poly::constant(self.c);
        for (m, k) in &self.ts {
            let mut t = Poly::constant(*k);
            for y in m {
                let f = match *y == x {
                    true => e.clone(),
                    false => Poly::var(*y, 1),
                };
                t = t.mul(&f)?;
            }
            out = out.plus(&t, 1);
        }
        Some(out)
    }

    /// Whether a term reads local `x` or an element at it, as `Vyrn.Poly.free`
    /// denies it.
    pub fn reads(&self, x: usize) -> bool {
        (self.ts.keys().flatten()).any(|c| *c == x || dep(x, *c))
    }

    /// Whether no term reads an element at local `x`, as `Vyrn.Poly.clean`.
    pub fn clean(&self, x: usize) -> bool {
        (self.ts.keys().flatten()).all(|c| *c == x || !dep(x, *c))
    }

    /// Whether every monomial has one slot.
    pub fn linear(&self) -> bool {
        self.ts.keys().all(|m| m.len() == 1)
    }

    /// The value at the locals `env` with every array empty, as
    /// `Vyrn.Env.zero` holds them; `None` past `i128`.
    pub fn eval(&self, env: &[i64]) -> Option<i128> {
        let at = |c: usize| match atomic(c) {
            Atomic::Local(x) => i128::from(env[x]),
            Atomic::Read { .. } => 0,
        };
        (self.ts.iter()).try_fold(self.c, |acc, (m, k)| {
            let v = (m.iter()).try_fold(*k, |v, x| v.checked_mul(at(*x)))?;
            acc.checked_add(v)
        })
    }
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// The facts that make atom `a` hold, as the emitted check decides it.
/// `None` for an atom outside the toy fragment.
pub fn atom_polys(a: &Atom, slots: &Slots) -> Option<Vec<Poly>> {
    if !matches!(a.ty, Type::Int | Type::Bool) {
        return None;
    }
    let (l, r) = (side_poly(&a.l, slots)?, side_poly(&a.r, slots)?);
    let mut out = match a.op {
        BinOp::LtEq => vec![r.plus(&l, -1)],
        BinOp::Lt => vec![r.plus(&l, -1).shift(-1)],
        BinOp::GtEq => vec![l.plus(&r, -1)],
        BinOp::Gt => vec![l.plus(&r, -1).shift(-1)],
        BinOp::Eq => vec![r.plus(&l, -1), l.plus(&r, -1)],
        _ => return None,
    };
    if a.l.alone().is_none() || a.r.alone().is_none() {
        for side in [&a.l, &a.r] {
            if side.alone().is_none() {
                out.extend(side_ranges(side, slots)?);
            }
        }
    }
    Some(out)
}

/// The facts that make `p` hold. It is a fact of mathematical integers,
/// which no run-time check decides, so no range joins it.
fn product_polys(p: &Product, slots: &Slots) -> Option<Vec<Poly>> {
    let mono = |(k, m): &(i64, Vec<Operand>)| {
        (m.iter()).try_fold(Poly::constant(i128::from(*k)), |acc, o| {
            acc.mul(&operand_poly(1, o, slots)?)
        })
    };
    let sum = (p.sum.iter()).try_fold(Poly::constant(0), |acc, t| Some(acc.plus(&mono(t)?, 1)))?;
    Some(match p.op {
        BinOp::GtEq => vec![sum],
        BinOp::Gt => vec![sum.shift(-1)],
        BinOp::LtEq => vec![sum.scale(-1)],
        BinOp::Lt => vec![sum.scale(-1).shift(-1)],
        BinOp::Eq => vec![sum.clone(), sum.scale(-1)],
        _ => return None,
    })
}

/// The facts of a clause's comparisons and products.
fn clause_polys(atoms: &[Atom], products: &[Product], slots: &Slots) -> Option<Vec<Poly>> {
    let atoms = atoms.iter().map(|a| atom_polys(a, slots));
    let products = products.iter().map(|p| product_polys(p, slots));
    Some(atoms.chain(products).collect::<Option<Vec<_>>>()?.concat())
}

fn operand_poly(k: i64, o: &Operand, slots: &Slots) -> Option<Poly> {
    let k = i128::from(k);
    match (&o.of, o.part.as_deref()) {
        (Val::Name(n), None) if !slots.record(n.index()) => Some(Poly::var(n.index(), k)),
        (Val::Name(n), Some("length")) if slots.array(n.index()) => {
            Some(Poly::var(len_at(n.index())?, k))
        }
        (Val::Name(n), Some(f)) => Some(Poly::var(slots.field(n.index(), f)?, k)),
        (Val::Lit(Lit::Int(v)), None) => Some(Poly::constant(k * i128::from(*v))),
        _ => None,
    }
}

fn side_poly(s: &Side, slots: &Slots) -> Option<Poly> {
    s.terms().try_fold(Poly::constant(0), |acc, (k, o)| {
        Some(acc.plus(&operand_poly(*k, o, slots)?, 1))
    })
}

/// Each product and each partial sum of `s` within `Int64`.
fn side_ranges(s: &Side, slots: &Slots) -> Option<Vec<Poly>> {
    let mut out = Vec::new();
    let mut sum: Option<Poly> = None;
    let within = |l: &Poly, out: &mut Vec<Poly>| {
        out.push(l.clone().shift(-MIN));
        out.push(Poly::constant(MAX).plus(l, -1));
    };
    for (k, o) in s.terms() {
        let t = operand_poly(*k, o, slots)?;
        if *k != 1 {
            within(&t, &mut out);
        }
        sum = Some(match sum {
            None => t,
            Some(acc) => {
                let acc = acc.plus(&t, 1);
                within(&acc, &mut out);
                acc
            }
        });
    }
    Some(out)
}

/// A bounded quantifier of `Vyrn.F`: `body`, a conjunction, holds for each
/// value of local `k` in `lo..hi`, or for one where `any`.
#[derive(Clone, Debug)]
pub struct Quant {
    pub any: bool,
    pub k: usize,
    pub lo: Poly,
    pub hi: Poly,
    pub body: Vec<Poly>,
}

/// The quantifier `q` over slots, `at` the slot of each name it reads.
fn quant(q: &Bounded, slots: &Slots, at: &dyn Fn(Name) -> Option<usize>) -> Option<Quant> {
    let k = slots.bound();
    let name = |o: &Operand| match &o.of {
        Val::Name(n) => Some(Operand {
            of: Val::Name(Name(at(*n)? as u32)),
            part: o.part.clone(),
        }),
        _ => Some(o.clone()),
    };
    let arms = |a: &Arms| -> Option<Poly> {
        a.iter().try_fold(Poly::constant(0), |acc, (f, t)| {
            let t = match t {
                Arm::Bound => Poly::var(k, i128::from(*f)),
                Arm::Of(o) => operand_poly(*f, &name(o)?, slots)?,
                Arm::At(xs, i) => {
                    let Val::Name(xs) = name(xs)?.of else {
                        return None;
                    };
                    let c = match &i[..] {
                        [(1, Arm::Bound)] => get_at(xs.index(), k)?,
                        [(1, Arm::Of(o))] => match name(o)? {
                            Operand {
                                of: Val::Name(j),
                                part: None,
                            } => get_at(xs.index(), j.index())?,
                            Operand {
                                of: Val::Lit(Lit::Int(j)),
                                part: None,
                            } => lit_at(xs.index(), i128::from(j))?,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    Poly::var(c, i128::from(*f))
                }
            };
            Some(acc.plus(&t, 1))
        })
    };
    let side = |s: &Side| {
        let by = |j: usize| Some(Val::Name(Name(at(Name(j as u32))? as u32)));
        side_poly(&s.with(&by)?, slots)
    };
    let mut body = Vec::new();
    for (l, op, r) in &q.atoms {
        let (l, r) = (arms(l)?, arms(r)?);
        body.extend(match op {
            BinOp::LtEq => vec![r.plus(&l, -1)],
            BinOp::Lt => vec![r.plus(&l, -1).shift(-1)],
            BinOp::GtEq => vec![l.plus(&r, -1)],
            BinOp::Gt => vec![l.plus(&r, -1).shift(-1)],
            BinOp::Eq => vec![r.plus(&l, -1), l.plus(&r, -1)],
            _ => return None,
        });
    }
    Some(Quant {
        any: q.any,
        k,
        lo: side(&q.lo)?,
        hi: side(&q.hi)?,
        body,
    })
}

/// The quantifiers of `body`'s result clause over `slots`: the result is
/// slot `r`, parameter `k` its own slot.
pub fn post(body: &Body, slots: &Slots) -> Result<Vec<Quant>, Unfit> {
    let at = |n: Name| match n.index().checked_sub(1) {
        None => Some(slots.r),
        Some(k) => body.params.get(k).map(|p| p.index()),
    };
    (body.post.iter())
        .map(|q| quant(q, slots, &at).ok_or("a result quantifier outside the fragment"))
        .collect()
}

/// Why a body has no model: the first construct outside the toy fragment.
pub type Unfit = &'static str;

/// An expression of std/logic's `Vyrn.Ex`: a local, a literal, an array's
/// length or element (by the array's slot), or the constructor its full name
/// names (`Vyrn.Ex.add`, ..) over its operands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ex {
    Var(usize),
    Lit(i128),
    Len(usize),
    Get(usize, Box<Ex>),
    Op(&'static str, Vec<Ex>),
}

/// A statement of std/logic's `Vyrn.Stmt`, as [`term`] writes it. A list of
/// statements is their `seq`, ending in `skip`. A check carries the rule it
/// raises and a loop its clause's line, which only the tactics read.
#[derive(Clone, Debug)]
pub enum Stmt {
    Set(usize, Ex),
    Ite(Ex, Vec<Stmt>, Vec<Stmt>),
    Loop {
        inv: Vec<Poly>,
        quants: Vec<Quant>,
        body: Vec<Stmt>,
        line: Option<usize>,
    },
    Block(Vec<Stmt>),
    Brk,
    Cont,
    Ret(Ex),
    Check(Vec<Poly>, Raises),
    Store(usize, Ex, Ex),
    Push(usize, Ex),
    Pop(usize),
    Trap,
}

/// The `Vyrn.Stmt` of `body`, built in `logic`'s store, with each loop's
/// invariant taken from its row.
pub fn stmt(logic: &mut Logic, body: &Body, slots: &Slots) -> Result<ExprId, Unfit> {
    Ok(term(logic, &prog(body, slots)?))
}

/// The statements of `body` over `slots`, each loop's invariant taken from
/// its row.
pub fn prog(body: &Body, slots: &Slots) -> Result<Vec<Stmt>, Unfit> {
    if !body.lambdas.is_empty() {
        return Err("a lambda");
    }
    if slots.bound() + FRESH >= WIDE {
        return Err("more names than a clause numbers");
    }
    let mut m = Arrays {
        slots,
        root: (0..body.names.len()).collect(),
        copies: Vec::new(),
    };
    m.rows(&body.stmts)
}

/// The array each array name reads: a `let` of an array names the array it
/// reads, and a `push` names the array it grows.
struct Arrays<'a> {
    slots: &'a Slots,
    root: Vec<usize>,
    /// Each `(x, y)` where the rows so far, with no branch or loop between,
    /// set local `x` to local `y` and wrote neither since. An element read
    /// at `x` reads at `y`, which holds the same value: `Vyrn.wp` substitutes
    /// no expression for a local an element atom reads, so the read through
    /// a temporary `let i = s.lo` would leave the goal unnamed.
    copies: Vec<(usize, usize)>,
}

impl Arrays<'_> {
    fn array(&self, n: Name) -> bool {
        self.slots.array(n.index())
    }

    fn record(&self, n: Name) -> bool {
        self.slots.record(n.index())
    }

    fn val(&self, v: &Val) -> Result<Ex, Unfit> {
        val(v, self.slots)
    }

    /// The slot of field `f` of the record `p` names.
    fn field(&self, p: &Place, f: &str) -> Result<usize, Unfit> {
        match p {
            Place::Name(n) => {
                (self.slots.field(n.index(), f)).ok_or("a field of a name other than a record")
            }
            _ => Err("a field of a place other than a name"),
        }
    }

    /// Each field of record name `n` set from the same field of `m`.
    fn copy(&self, n: Name, m: Name) -> Stmt {
        let from = self.slots.fields(m.index()).map(|(y, _)| Ex::Var(y));
        let sets = (self.slots.fields(n.index()).zip(from)).map(|((x, _), e)| Stmt::Set(x, e));
        Stmt::Block(sets.collect())
    }

    /// The slot of the array `p` names.
    fn of(&self, p: &Place) -> Result<usize, Unfit> {
        match p {
            Place::Name(n) if self.array(*n) => Ok(self.root[n.index()]),
            _ => Err("a read of a place other than an array name"),
        }
    }

    fn rows(&mut self, ss: &[St]) -> Result<Vec<Stmt>, Unfit> {
        let mut out = Vec::with_capacity(ss.len());
        for s in ss {
            if let Some(s) = self.row(s)? {
                self.track(&s);
                out.push(s);
            }
        }
        Ok(out)
    }

    /// [`Arrays::copies`] after `s`.
    fn track(&mut self, s: &Stmt) {
        match s {
            Stmt::Set(x, e) => {
                self.copies.retain(|(a, b)| a != x && b != x);
                if let Ex::Var(y) = e {
                    if y != x && *y < WIDE {
                        self.copies.push((*x, *y));
                    }
                }
            }
            Stmt::Block(ss) => ss.iter().for_each(|s| self.track(s)),
            Stmt::Ite(..) | Stmt::Loop { .. } => self.copies.clear(),
            _ => {}
        }
    }

    /// The index `i` an element read reads at, through [`Arrays::copies`].
    fn index(&self, i: Ex) -> Ex {
        match i {
            Ex::Var(x) => match self.copies.iter().find(|(a, _)| *a == x) {
                Some((_, y)) => Ex::Var(*y),
                None => Ex::Var(x),
            },
            i => i,
        }
    }

    /// The rows `ss` of a branch or a loop body, which start from `copies`.
    fn nested(&mut self, ss: &[St], copies: Vec<(usize, usize)>) -> Result<Vec<Stmt>, Unfit> {
        self.copies = copies;
        self.rows(ss)
    }

    fn row(&mut self, s: &St) -> Result<Option<Stmt>, Unfit> {
        Ok(Some(match s {
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m))) if self.record(*n) => {
                self.copy(*n, *m)
            }
            St::Let(n, Rhs::Make(Ctor::Record(_, fs), vs)) if self.record(*n) => {
                let mut sets = Vec::with_capacity(fs.len());
                for (x, f) in self.slots.fields(n.index()) {
                    let at = (fs.iter().position(|g| *g == f.name))
                        .ok_or("a record literal that fills no field")?;
                    sets.push(Stmt::Set(x, self.val(&vs[at])?));
                }
                Stmt::Block(sets)
            }
            St::Let(n, _) if self.record(*n) => {
                return Err("a record other than a name's or a literal")
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if !matches!(&**p, Place::Name(m) if self.array(*m)) => {
                Stmt::Set(n.index(), Ex::Var(self.field(p, f)?))
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m))) if self.array(*n) => {
                self.root[n.index()] = self.root[m.index()];
                return Ok(None);
            }
            St::Let(n, Rhs::Call { callee, args, .. }) if self.array(*n) && callee == "@push" => {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                let v = match v {
                    Arg::Val(v) => self.val(v)?,
                    Arg::Place(Place::Name(x)) => Ex::Var(x.index()),
                    Arg::Place(_) => return Err("a push of a part"),
                };
                self.root[n.index()] = self.root[m.index()];
                Stmt::Push(self.root[m.index()], v)
            }
            St::Let(n, _) if self.array(*n) => return Err("an array other than a name's"),
            St::Let(n, Rhs::Read(Place::Elem(p, i))) => {
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(self.of(p)?, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if f == "length" => {
                Stmt::Set(n.index(), Ex::Len(self.of(p)?))
            }
            St::Let(n, rhs) => Stmt::Set(n.index(), ex(rhs, self.slots)?),
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.record(*n) => self.copy(*n, *m),
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } => Stmt::Set(self.field(p, f)?, self.val(value)?),
            St::Store {
                place: Place::Name(n),
                value,
                ..
            } if !self.array(*n) => Stmt::Set(n.index(), self.val(value)?),
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.root[n.index()] == self.root[m.index()] => return Ok(None),
            St::Store {
                place: Place::Elem(p, i),
                value,
                ..
            } => Stmt::Store(self.of(p)?, self.val(i)?, self.val(value)?),
            St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            } if callee == "@pop" => match &args[..] {
                [(Arg::Place(p), _)] => Stmt::Pop(self.of(p)?),
                [(Arg::Val(Val::Name(n)), _)] => Stmt::Pop(self.of(&Place::Name(*n))?),
                _ => return Err("a pop other than of a name"),
            },
            St::If {
                cond, then, els, ..
            } => {
                let at = self.copies.clone();
                let then = self.nested(then, at.clone())?;
                Stmt::Ite(self.val(cond)?, then, self.nested(els, at)?)
            }
            St::Loop {
                body, invariant, ..
            } => {
                let (inv, quants) = match invariant {
                    None => (Vec::new(), Vec::new()),
                    Some(inv) if inv.opaque.is_empty() => {
                        let at = |n: Name| Some(self.root[n.index()]);
                        let quants = (inv.bounded.iter()).map(|q| quant(q, self.slots, &at));
                        (
                            clause_polys(&inv.atoms, &inv.products, self.slots)
                                .ok_or("an invariant outside the fragment")?,
                            quants
                                .collect::<Option<_>>()
                                .ok_or("an invariant quantifier outside the fragment")?,
                        )
                    }
                    Some(_) => return Err("an invariant with an opaque atom"),
                };
                Stmt::Loop {
                    inv,
                    quants,
                    body: self.nested(body, Vec::new())?,
                    line: invariant.as_ref().map(|i| i.line),
                }
            }
            St::Block { body, .. } => Stmt::Block(self.rows(body)?),
            St::Break { .. } => Stmt::Brk,
            St::Continue { .. } => Stmt::Cont,
            St::Return {
                value: Some(v),
                is_try: false,
                ..
            } => Stmt::Ret(self.val(v)?),
            St::Trap => Stmt::Trap,
            St::Check(c) => match &c.guard {
                Guard::Clause {
                    atoms,
                    or,
                    products,
                    ..
                } if or.is_empty() => Stmt::Check(
                    clause_polys(atoms, products, self.slots)
                        .ok_or("a clause outside the fragment")?,
                    c.rule,
                ),
                Guard::Index(p, i) => {
                    let len = Poly::var(
                        len_at(self.of(p)?).ok_or("an array past a clause's atoms")?,
                        1,
                    );
                    let i = match self.val(i)? {
                        Ex::Var(x) => Poly::var(x, 1),
                        Ex::Lit(v) => Poly::constant(v),
                        _ => return Err("an index other than a name or a literal"),
                    };
                    Stmt::Check(vec![i.clone(), len.plus(&i, -1).shift(-1)], c.rule)
                }
                _ => return Err("a check other than a clause or an index"),
            },
            _ => return Err("a row outside the fragment"),
        }))
    }
}

fn ex(rhs: &Rhs, slots: &Slots) -> Result<Ex, Unfit> {
    let (op, args) = match rhs {
        Rhs::Val(v) => return val(v, slots),
        Rhs::Prim(op, args, _) => (op, args),
        _ => return Err("a right-hand side other than a value or an operator"),
    };
    let mut args = (args.iter().map(|v| val(v, slots))).collect::<Result<Vec<_>, _>>()?;
    let head = match (op, args.len()) {
        (Op::Un(UnOp::Neg), 1) => "Vyrn.Ex.neg",
        (Op::Un(UnOp::Not), 1) => "Vyrn.Ex.not",
        (Op::Bin(b), 2) => match b {
            BinOp::Add => "Vyrn.Ex.add",
            BinOp::Sub => "Vyrn.Ex.sub",
            BinOp::Mul => "Vyrn.Ex.mul",
            BinOp::Eq => "Vyrn.Ex.eq",
            BinOp::NotEq => "Vyrn.Ex.ne",
            BinOp::Lt => "Vyrn.Ex.lt",
            BinOp::LtEq => "Vyrn.Ex.le",
            BinOp::Gt | BinOp::GtEq => {
                args.reverse();
                match b {
                    BinOp::Gt => "Vyrn.Ex.lt",
                    _ => "Vyrn.Ex.le",
                }
            }
            BinOp::And => "Vyrn.Ex.and",
            BinOp::Or => "Vyrn.Ex.or",
            _ => return Err("an operator outside the fragment"),
        },
        _ => return Err("an operator outside the fragment"),
    };
    Ok(Ex::Op(head, args))
}

fn val(v: &Val, slots: &Slots) -> Result<Ex, Unfit> {
    match v {
        Val::Name(n) if slots.record(n.index()) => Err("a record as a value"),
        Val::Name(n) => Ok(Ex::Var(n.index())),
        Val::Lit(Lit::Int(i)) => Ok(Ex::Lit(i128::from(*i))),
        Val::Lit(Lit::Bool(b)) => Ok(Ex::Lit(i128::from(*b))),
        Val::Lit(_) => Err("a literal other than an integer or a Boolean"),
    }
}

/// The `Vyrn.Stmt` of `ss` in `lg`'s store.
pub fn term(lg: &mut Logic, ss: &[Stmt]) -> ExprId {
    let mut out = lg.k("Vyrn.Stmt.skip", 0);
    for s in ss.iter().rev() {
        let s = stmt_term(lg, s);
        out = lg.app("Vyrn.Stmt.seq", 0, &[s, out]);
    }
    out
}

fn stmt_term(lg: &mut Logic, s: &Stmt) -> ExprId {
    match s {
        Stmt::Set(x, e) => {
            let e = ex_term(lg, e);
            let x = lg.nat(*x as u64);
            lg.app("Vyrn.Stmt.set", 0, &[x, e])
        }
        Stmt::Ite(c, a, b) => {
            let c = ex_term(lg, c);
            let (a, b) = (term(lg, a), term(lg, b));
            lg.app("Vyrn.Stmt.ite", 0, &[c, a, b])
        }
        Stmt::Loop {
            inv, quants, body, ..
        } => {
            let inv = lg.conj(inv, quants);
            let b = term(lg, body);
            lg.app("Vyrn.Stmt.loop", 0, &[inv, b])
        }
        Stmt::Block(body) => term(lg, body),
        Stmt::Brk => lg.k("Vyrn.Stmt.brk", 0),
        Stmt::Cont => lg.k("Vyrn.Stmt.cont", 0),
        Stmt::Ret(e) => {
            let e = ex_term(lg, e);
            lg.app("Vyrn.Stmt.ret", 0, &[e])
        }
        Stmt::Check(ls, _) => {
            let ls = lg.polys(ls);
            lg.app("Vyrn.Stmt.check", 0, &[ls])
        }
        Stmt::Store(a, i, e) => {
            let (a, i, e) = (lg.nat(*a as u64), ex_term(lg, i), ex_term(lg, e));
            lg.app("Vyrn.Stmt.store", 0, &[a, i, e])
        }
        Stmt::Push(a, e) => {
            let (a, e) = (lg.nat(*a as u64), ex_term(lg, e));
            lg.app("Vyrn.Stmt.push", 0, &[a, e])
        }
        Stmt::Pop(a) => {
            let a = lg.nat(*a as u64);
            lg.app("Vyrn.Stmt.pop", 0, &[a])
        }
        Stmt::Trap => lg.k("Vyrn.Stmt.trap", 0),
    }
}

fn ex_term(lg: &mut Logic, e: &Ex) -> ExprId {
    match e {
        Ex::Var(x) => {
            let x = lg.nat(*x as u64);
            lg.app("Vyrn.Ex.var", 0, &[x])
        }
        Ex::Lit(v) => {
            let i = lg.int(*v);
            lg.app("Vyrn.Ex.lit", 0, &[i])
        }
        Ex::Len(a) => {
            let a = lg.nat(*a as u64);
            lg.app("Vyrn.Ex.len", 0, &[a])
        }
        Ex::Get(a, i) => {
            let (a, i) = (lg.nat(*a as u64), ex_term(lg, i));
            lg.app("Vyrn.Ex.get", 0, &[a, i])
        }
        Ex::Op(head, args) => {
            let args: Vec<ExprId> = args.iter().map(|a| ex_term(lg, a)).collect();
            lg.app(head, 0, &args)
        }
    }
}

impl Logic {
    /// Loads and re-checks the export `input`; refuses it whole if the
    /// kernel refuses any declaration.
    pub fn load(input: impl BufRead) -> Result<Logic, String> {
        let mut env = Env::default();
        let report = export::check(&mut env, input)?;
        match report.refused.first() {
            Some((name, e)) => Err(format!("`{name}`: {e}")),
            None => Ok(Logic { env }),
        }
    }

    /// Loads an image `vyrn_logic::image` wrote from a checked export.
    pub fn from_image(image: &[u8]) -> Result<Logic, String> {
        image::load(image).map(|env| Logic { env })
    }

    /// The store terms are built in, for a term no method here builds.
    pub fn store(&mut self) -> &mut vyrn_logic::Store {
        &mut self.env.store
    }

    /// Runs `f`, then drops every term it built.
    pub fn scoped<T>(&mut self, f: impl FnOnce(&mut Logic) -> T) -> T {
        let mark = self.env.store.mark();
        let out = f(self);
        self.env.store.release(mark);
        out
    }

    /// The constant `name` at universe level 0 for each of its `levels`
    /// parameters.
    pub fn k(&mut self, name: &str, levels: usize) -> ExprId {
        let s = &mut self.env.store;
        let n = s.name(name);
        let z = s.zero();
        s.cnst(n, &vec![z; levels])
    }

    pub fn app(&mut self, f: &str, levels: usize, args: &[ExprId]) -> ExprId {
        let f = self.k(f, levels);
        self.env.store.apps(f, args)
    }

    pub fn nat(&mut self, n: u64) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    pub fn int(&mut self, v: i128) -> ExprId {
        match v >= 0 {
            true => {
                let n = self.env.store.nat_lit(BigUint::from(v as u128));
                self.app("Int.ofNat", 0, &[n])
            }
            false => {
                let n = self.env.store.nat_lit(BigUint::from((-1 - v) as u128));
                self.app("Int.negSucc", 0, &[n])
            }
        }
    }

    /// The list of `xs`, each of type `ty`, a type in `Type`.
    pub fn list(&mut self, ty: ExprId, xs: &[ExprId]) -> ExprId {
        let nil = self.k("List.nil", 1);
        let mut out = self.env.store.app(nil, ty);
        for x in xs.iter().rev() {
            out = self.app("List.cons", 1, &[ty, *x, out]);
        }
        out
    }

    pub fn lin(&mut self, l: &Lin) -> ExprId {
        let int = self.k("Int", 0);
        let c = self.int(l.c);
        let ts: Vec<ExprId> = l.ts.iter().map(|t| self.int(*t)).collect();
        let ts = self.list(int, &ts);
        self.app("Vyrn.Lin.mk", 0, &[c, ts])
    }

    /// The `Vyrn.Mono` of a monomial, a list of slots.
    fn mono(&mut self, m: &[usize]) -> ExprId {
        let nat = self.k("Nat", 0);
        let xs: Vec<ExprId> = m.iter().map(|x| self.nat(*x as u64)).collect();
        self.list(nat, &xs)
    }

    fn mono_ty(&mut self) -> ExprId {
        self.k("Vyrn.Mono", 0)
    }

    pub fn poly(&mut self, p: &Poly) -> ExprId {
        let (int, mono) = (self.k("Int", 0), self.mono_ty());
        let pair = self.app("Prod", 2, &[mono, int]);
        let c = self.int(p.c);
        let ts: Vec<ExprId> = (p.ts.iter())
            .map(|(m, k)| {
                let (m, k) = (self.mono(m), self.int(*k));
                self.app("Prod.mk", 2, &[mono, int, m, k])
            })
            .collect();
        let ts = self.list(pair, &ts);
        self.app("Vyrn.Poly.mk", 0, &[c, ts])
    }

    /// The `Vyrn.F` of each `0 <= l` of `ls`, then each quantifier of `qs`,
    /// joined by `Vyrn.F.and` and ending in `Vyrn.F.tt`.
    pub fn conj(&mut self, ls: &[Poly], qs: &[Quant]) -> ExprId {
        let mut out = self.k("Vyrn.F.tt", 0);
        for q in qs.iter().rev() {
            let (k, lo, hi) = (self.nat(q.k as u64), self.poly(&q.lo), self.poly(&q.hi));
            let b = self.conj(&q.body, &[]);
            let head = if q.any { "Vyrn.F.any" } else { "Vyrn.F.all" };
            let q = self.app(head, 0, &[k, lo, hi, b]);
            out = self.app("Vyrn.F.and", 0, &[q, out]);
        }
        for l in ls.iter().rev() {
            let l = self.poly(l);
            let a = self.app("Vyrn.F.atom", 0, &[l]);
            out = self.app("Vyrn.F.and", 0, &[a, out]);
        }
        out
    }

    pub fn polys(&mut self, ps: &[Poly]) -> ExprId {
        let ty = self.k("Vyrn.Poly", 0);
        let ps: Vec<ExprId> = ps.iter().map(|p| self.poly(p)).collect();
        self.list(ty, &ps)
    }

    /// The `Vyrn.PCert` of `uses`: each a multiplier and the premises, by
    /// number, whose product it scales.
    pub fn pcert(&mut self, uses: &[(i128, Vec<usize>)]) -> ExprId {
        let (int, mono) = (self.k("Int", 0), self.mono_ty());
        let pair = self.app("Prod", 2, &[int, mono]);
        let uses: Vec<ExprId> = (uses.iter())
            .map(|(k, is)| {
                let (k, is) = (self.int(*k), self.mono(is));
                self.app("Prod.mk", 2, &[int, mono, k, is])
            })
            .collect();
        self.list(pair, &uses)
    }

    /// Whether the closed `Bool` term `e` evaluates to `true`.
    pub fn holds(&mut self, e: ExprId) -> bool {
        let yes = self.k("Bool.true", 0);
        self.env.whnf(e).is_ok_and(|v| v == yes)
    }

    /// The constructor `e` evaluates to, by name, and its arguments;
    /// `None` where its head is no constant.
    pub fn ctor(&mut self, e: ExprId) -> Option<(String, Vec<ExprId>)> {
        let v = self.env.whnf(e).ok()?;
        let (head, args) = self.env.store.spine(v);
        let (name, _) = self.env.store.head_const(head)?;
        Some((self.env.store.show_name(name), args))
    }

    /// The value of the closed `Int` term `e`; `None` where it does not
    /// evaluate to a literal.
    pub fn int_value(&mut self, e: ExprId) -> Option<i128> {
        let (head, args) = self.ctor(e)?;
        let n = self.nat_value(*args.first()?)?;
        match &*head {
            "Int.ofNat" => Some(n),
            "Int.negSucc" => Some(-1 - n),
            _ => None,
        }
    }

    fn nat_value(&mut self, e: ExprId) -> Option<i128> {
        let v = self.env.whnf(e).ok()?;
        if let Expr::Nat(i) = self.env.store.node(v) {
            return i128::try_from(self.env.store.nat_value(i)).ok();
        }
        match self.ctor(v)? {
            (head, _) if head == "Nat.zero" => Some(0),
            (head, args) if head == "Nat.succ" => Some(self.nat_value(*args.first()?)? + 1),
            _ => None,
        }
    }

    /// The elements of the closed list `e`.
    pub fn list_value(&mut self, mut e: ExprId) -> Option<Vec<ExprId>> {
        let mut out = Vec::new();
        loop {
            match self.ctor(e)? {
                (head, _) if head == "List.nil" => return Some(out),
                (head, args) if head == "List.cons" && args.len() == 3 => {
                    out.push(args[1]);
                    e = args[2];
                }
                _ => return None,
            }
        }
    }

    /// The value of the closed `Vyrn.Poly` term `e`.
    pub fn poly_value(&mut self, e: ExprId) -> Option<Poly> {
        let (head, args) = self.ctor(e)?;
        let [c, ts] = args[..] else { return None };
        if head != "Vyrn.Poly.mk" {
            return None;
        }
        let mut out = Poly::constant(self.int_value(c)?);
        for t in self.list_value(ts)? {
            let (_, mk) = self.ctor(t)?;
            let [_, _, m, k] = mk[..] else { return None };
            let m = (self.list_value(m)?.into_iter())
                .map(|x| self.nat_value(x).and_then(|x| usize::try_from(x).ok()))
                .collect::<Option<Mono>>()?;
            out = out.plus_term(m, self.int_value(k)?);
        }
        Some(out)
    }

    /// Checks the closed `value` against the closed type `ty`.
    pub fn check(&mut self, ty: ExprId, value: ExprId) -> Result<(), String> {
        self.env.check(ty, value).map_err(|e| e.to_string())
    }

    /// `@Eq.refl.{1} ty v`, for `ty` a type in `Type`.
    pub fn refl(&mut self, ty: ExprId, v: ExprId) -> ExprId {
        let st = &mut self.env.store;
        let z = st.zero();
        let one = st.succ(z);
        let refl = st.name("Eq.refl");
        let refl = st.cnst(refl, &[one]);
        st.apps(refl, &[ty, v])
    }

    /// `@Eq.refl Bool true`, the proof that a closed `Bool` evaluating to
    /// `true` is `true`.
    pub fn refl_true(&mut self) -> ExprId {
        let (bool, yes) = (self.k("Bool", 0), self.k("Bool.true", 0));
        self.refl(bool, yes)
    }

    /// The type `Vyrn.toy_sound` gives: `Triple (fun s => pre.holds s) p
    /// (fun v s' => post.holds (s'.set r v))`.
    pub fn triple(&mut self, r: usize, p: ExprId, pre: ExprId, post: ExprId) -> ExprId {
        let env = self.k("Vyrn.Env", 0);
        let int64 = self.k("Vyrn.Int64", 0);
        let s = self.env.store.bvar(0);
        let holds = self.app("Vyrn.F.holds", 0, &[s, pre]);
        let pre_fn = self.env.store.lam(env, holds);
        let (v, s1) = (self.env.store.bvar(1), self.env.store.bvar(0));
        let r = self.nat(r as u64);
        let set = self.app("Vyrn.Env.set", 0, &[s1, r, v]);
        let holds = self.app("Vyrn.F.holds", 0, &[set, post]);
        let inner = self.env.store.lam(env, holds);
        let post_fn = self.env.store.lam(int64, inner);
        self.app("Vyrn.Triple", 0, &[pre_fn, p, post_fn])
    }

    /// The `Vyrn.Env` with each `(slot, value)` of `args` set and 0 elsewhere.
    pub fn state(&mut self, args: &[(usize, i64)]) -> ExprId {
        let mut env = self.k("Vyrn.Env.zero", 0);
        for (x, v) in args {
            let (x, v) = (self.nat(*x as u64), self.int(i128::from(*v)));
            let v = self.app("Vyrn.Int64.wrap", 0, &[v]);
            env = self.app("Vyrn.Env.set", 0, &[env, x, v]);
        }
        env
    }

    /// What `Vyrn.exec p` gives from [`Logic::state`] of `args`, with `fuel`
    /// turns for each loop: `Ok(Some(v))` for a return of `v`, `Ok(None)`
    /// for a trap, `Err` for out of fuel or a term that does not evaluate.
    pub fn exec(
        &mut self,
        p: ExprId,
        args: &[(usize, i64)],
        fuel: u64,
    ) -> Result<Option<i128>, String> {
        let env = self.state(args);
        let fuel = self.nat(fuel);
        let run = self.app("Vyrn.exec", 0, &[p, env, fuel]);
        let (head, args) = self.ctor(run).ok_or("the run does not evaluate")?;
        match &*head {
            "Vyrn.Outcome.ok" => {
                let v = *args.last().ok_or("an ok without a value")?;
                self.int_value(v)
                    .map(Some)
                    .ok_or_else(|| "a result that is no literal".into())
            }
            "Vyrn.Outcome.trap" => Ok(None),
            "Vyrn.Outcome.out" => Err("out of fuel".into()),
            other => Err(format!("`{other}` is no outcome")),
        }
    }
}
