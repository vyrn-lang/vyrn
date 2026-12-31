//! The model of a core body as the proofs read it: statements over slots,
//! which `crate::bodyproof` writes as a `Step` of std/bodymodel, and the logic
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
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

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

/// The slots that hold a predicate's value on an array where a clause reads
/// it: each `(call, array, slot)` is set where the body starts and again
/// after each write of the array, so it holds the call's value on the array
/// as it stands. A loop invariant states the predicate as the slot, and a
/// law's call assumes it, so a proof of an array's order through a loop
/// reads no quantifier.
#[derive(Default)]
struct Ghosts {
    known: Vec<(usize, usize, usize)>,
    wanted: std::cell::RefCell<Vec<(usize, usize)>>,
    /// Whether the model is for a proof of the body's checks, which asks
    /// nothing of the result clause and leaves out each quantifier the model
    /// does not read: the function's own proof shows both.
    kept: bool,
}

impl Ghosts {
    /// The slot of call `k` on array `a`, where one is known; else `None`,
    /// and the pair is wanted.
    fn slot(&self, k: usize, a: usize) -> Option<usize> {
        if let Some((.., g)) = self.known.iter().find(|(c, b, _)| *c == k && *b == a) {
            return Some(*g);
        }
        let mut w = self.wanted.borrow_mut();
        if !w.contains(&(k, a)) {
            w.push((k, a));
        }
        None
    }
}

/// How many inner binders a quantifier may take, each holding the bound
/// name plus a literal for an element at it: `xs[k - 1]`.
pub const INNER: usize = 2;

/// The program's type declarations, by name.
pub type Types = HashMap<String, TypeDecl>;

/// What a name of the body holds in the model.
enum Kind {
    /// An integer or a `Bool`, in the name's own slot.
    Scalar,
    /// An array of integers or `Bool`s, the list the state holds at the
    /// name's slot.
    Array { elem: Type },
    /// A record: field `fields[i]` in slot `first + i`, in declaration order.
    Record { first: usize, fields: Vec<Field> },
    /// An array of records, as one array per field, every array of one
    /// length: the first field's in the name's own array, so its length is
    /// the name's, and field `fields[i]` past it in array `first + i - 1`.
    Records { first: usize, fields: Vec<Field> },
    /// An array of arrays, strings included, as the array of their lengths:
    /// each inner element, of type `elem`, reads as any value of its type.
    Nested { elem: Type },
    /// A value the model holds nothing of: a float, a map, a function, a
    /// sum of a record. A row that reads one sets what it writes to any
    /// value of its type ([`Arrays::havoc`]).
    Opaque,
    /// A sum: its tag, the variant's position in its declaration, in slot
    /// `tag`, and what its variants hold in the slots after it. The names of
    /// one type share its variants.
    Sum { tag: usize, variants: Rc<[Variant]> },
}

/// A variant of a [`Kind::Sum`].
struct Variant {
    name: String,
    /// How far past the tag's slot payload 0 is.
    past: usize,
    held: Vec<Type>,
}

impl Kind {
    /// The kind of a further name of the type of this sum, its slots from
    /// `next`; `None` where this is no sum.
    fn again(&self, next: &mut usize) -> Option<Kind> {
        let Kind::Sum { variants, .. } = self else {
            return None;
        };
        let tag = *next;
        *next += variants.last().map_or(1, |v| v.past + v.held.len());
        Some(Kind::Sum {
            tag,
            variants: variants.clone(),
        })
    }
}

/// Why a type argument leaves a declaration outside the model.
const OUTSIDE: &str = "a declaration whose type arguments the model cannot substitute";

/// The fields of the record `ty` names, where each is an integer or a
/// `Bool` and there is one at least.
fn record_of(ty: &Type, types: &Types) -> Option<Vec<Field>> {
    let fields = match ty {
        Type::Record(fs) => fs.clone(),
        Type::Named(n) => match &types.get(n.as_str())?.base {
            Type::Record(fs) if types[n.as_str()].type_params.is_empty() => fs.clone(),
            _ => return None,
        },
        _ => return None,
    };
    (!fields.is_empty() && fields.iter().all(|f| bounds(&f.ty).is_some())).then_some(fields)
}

/// The fields of the record `ty` names, a generic one's at its type
/// arguments.
fn record_fields(ty: &Type, types: &Types) -> Option<Vec<Field>> {
    match ty {
        Type::Record(fs) => Some(fs.clone()),
        Type::Named(n) => match &types.get(n.as_str())?.base {
            Type::Record(fs) if types[n.as_str()].type_params.is_empty() => Some(fs.clone()),
            _ => None,
        },
        Type::App(vyrn_frontend::ast::Head::Decl(_), _) => {
            vyrn_frontend::types::record_fields(ty, types).map(|fs| fs.into_owned())
        }
        _ => None,
    }
}

/// `fields` as words, each under `prefix`: a field of a record is its own
/// fields, each spelled after its name and a dot. A field of a string or
/// an array of words holds its length.
fn flat(fields: &[Field], types: &Types, prefix: &str, out: &mut Vec<Field>) -> Result<(), Unfit> {
    for f in fields {
        let name = format!("{prefix}{}", f.name);
        match record_fields(&f.ty, types) {
            _ if bounds(&f.ty).is_some() || inner_elem(&f.ty).is_some() => out.push(Field {
                name,
                ty: f.ty.clone(),
            }),
            Some(fs) if out.len() + fs.len() < WIDE => flat(&fs, types, &format!("{name}."), out)?,
            Some(_) => return Err("a record of more fields than a clause numbers"),
            // Any other field has a slot no row reads: a read of it sets any
            // value, a write of it sets nothing.
            None => out.push(Field {
                name,
                ty: f.ty.clone(),
            }),
        }
    }
    Ok(())
}

/// The type of the elements of `ty`, a string or an array of words.
fn inner_elem(ty: &Type) -> Option<Type> {
    match ty {
        t if t.is_string() => Some(Type::IntN {
            bits: 8,
            signed: false,
        }),
        t => t.array_of().filter(|e| bounds(e).is_some()).cloned(),
    }
}

/// The window of the slot of a record's field or a variant's payload of type
/// `ty`: the length of an array of any element or of a string, at most `most`,
/// or a word; `None` for a type whose slot no row reads.
fn part_window(ty: &Type, most: i128) -> Option<(i128, i128)> {
    match ty.is_string() || ty.array_of().is_some() {
        true => Some((0, most + 1)),
        false => bounds(ty),
    }
}

/// The type a declaration's values are stored as: a union of records is the
/// sum of its members, each a variant of the fields it stores.
fn stored(d: &TypeDecl) -> &Type {
    d.sum.as_ref().map_or(&d.base, |c| &c.sum)
}

/// What a name of type `ty` holds, its parts numbered from `next`, which
/// moves past them; `Err` for a type outside the fragment.
fn kind_of(ty: &Type, types: &Types, next: &mut usize) -> Result<Kind, Unfit> {
    let scalar = |t: &Type| matches!(t, Type::Int | Type::Bool);
    if let Type::IntN { .. } = ty {
        return Ok(Kind::Scalar);
    }
    // A declaration reads as its base, each type parameter as the argument
    // at its position.
    // A value of a type parameter is opaque: the body only moves it and
    // hands it to calls, so a word stands for it, one word per value a run
    // meets, and each call of a quantifier's function is a relation on them.
    let opaque = |t: &Type| bounds(t).is_none() && vyrn_frontend::types::mentions_param(t);
    let base = match ty {
        t if scalar(t) || *t == Type::Unit => return Ok(Kind::Scalar),
        // A string is its UTF-8 bytes.
        t if t.is_string() => {
            let elem = Type::IntN {
                bits: 8,
                signed: false,
            };
            return Ok(Kind::Array { elem });
        }
        t if t
            .array_of()
            .is_some_and(|e| bounds(e).is_some() || opaque(e)) =>
        {
            let elem = t.array_of().cloned().unwrap_or(Type::Int);
            return Ok(Kind::Array { elem });
        }
        t if t.array_of().and_then(inner_elem).is_some() => {
            let elem = t.array_of().and_then(inner_elem).unwrap_or(Type::Int);
            return Ok(Kind::Nested { elem });
        }
        t if t.array_of().and_then(|e| record_of(e, types)).is_some() => {
            let fields = t
                .array_of()
                .and_then(|e| record_of(e, types))
                .unwrap_or_default();
            let first = *next;
            *next += fields.len() - 1;
            return Ok(Kind::Records { first, fields });
        }
        t if opaque(t) && matches!(t, Type::Param(_) | Type::Elem(_)) => return Ok(Kind::Scalar),
        // An array of any other element is its length.
        t if t.array_of().is_some() => {
            let elem = t.array_of().cloned().unwrap_or(Type::Int);
            return Ok(Kind::Array { elem });
        }
        Type::Named(n) => match types.get(n.as_str()) {
            // An alias of an array or a string reads as what it names.
            Some(d)
                if d.type_params.is_empty()
                    && d.members.is_empty()
                    && (d.base.array_of().is_some() || d.base.is_string()) =>
            {
                return kind_of(&d.base, types, next);
            }
            // A name of an integer with a rule holds the integer.
            Some(_) if bounds(word_of(ty, types)).is_some() => return Ok(Kind::Scalar),
            Some(d) if d.type_params.is_empty() => Cow::Borrowed(stored(d)),
            _ => return Ok(Kind::Opaque),
        },
        Type::App(vyrn_frontend::ast::Head::Decl(n), args) => {
            let d = types
                .get(n.as_str())
                .filter(|d| d.type_params.len() == args.len());
            let Some(d) = d else {
                return Ok(Kind::Opaque);
            };
            let at = |t: &Type| match t {
                Type::Param(p) => {
                    let i = d.type_params.iter().position(|q| q.name == *p)?;
                    args.get(i)?.ty().cloned()
                }
                t => Some(t.clone()),
            };
            match stored(d) {
                Type::Record(fs) => Cow::Owned(Type::Record(
                    (fs.iter())
                        .map(|f| {
                            Some(Field {
                                name: f.name.clone(),
                                ty: at(&f.ty)?,
                            })
                        })
                        .collect::<Option<_>>()
                        .ok_or(OUTSIDE)?,
                )),
                Type::Enum(vs) => Cow::Owned(Type::Enum(
                    (vs.iter())
                        .map(|v| {
                            let payload = v.payload.iter().map(at).collect::<Option<_>>()?;
                            Some(vyrn_frontend::ast::EnumVariant {
                                name: v.name.clone(),
                                payload,
                            })
                        })
                        .collect::<Option<_>>()
                        .ok_or(OUTSIDE)?,
                )),
                _ => return Ok(Kind::Opaque),
            }
        }
        t => Cow::Borrowed(t),
    };
    match &*base {
        Type::Record(fs) => {
            let mut fields = Vec::with_capacity(fs.len());
            flat(fs, types, "", &mut fields)?;
            let first = *next;
            *next += fields.len();
            Ok(Kind::Record { first, fields })
        }
        Type::Enum(vs) => {
            // A payload of a string or an array of words holds its length; a
            // binder of a record, a sum or another array would hold nothing
            // its rows read, so such a sum is opaque.
            let fits = |p: &Type| {
                bounds(p).is_some() || opaque(p) || inner_elem(p).is_some() || !composite(p, types)
            };
            if !vs.iter().flat_map(|v| &v.payload).all(fits) {
                return Ok(Kind::Opaque);
            }
            let tag = *next;
            *next += 1;
            let mut variants = Vec::with_capacity(vs.len());
            for v in vs {
                let past = *next - tag;
                *next += v.payload.len();
                variants.push(Variant {
                    name: v.name.clone(),
                    past,
                    held: v.payload.clone(),
                });
            }
            Ok(Kind::Sum {
                tag,
                variants: variants.into(),
            })
        }
        _ => Ok(Kind::Opaque),
    }
}

/// The integer or `Bool` a value of type `ty` is, where `ty` names one with a
/// rule of its own; `ty` itself otherwise.
fn word_of<'t>(ty: &'t Type, types: &'t Types) -> &'t Type {
    let Type::Named(n) = ty else { return ty };
    match types.get(n.as_str()) {
        Some(d) if d.type_params.is_empty() && bounds(&d.base).is_some() => &d.base,
        _ => ty,
    }
}

/// Whether one word stands for each value of type `ty` and for no other: an
/// integer or a `Bool`, or a value of a type parameter, which a body only
/// moves and hands to calls.
fn decides(ty: &Type, types: &Types) -> bool {
    bounds(word_of(ty, types)).is_some() || matches!(ty, Type::Param(_) | Type::Elem(_))
}

/// Whether a name of type `ty` has parts or arrays a row reads: a record,
/// a sum or an array, which [`kind_of`] reads part by part.
fn composite(ty: &Type, types: &Types) -> bool {
    let decl = |n: &str| types.get(n).map(|d| &d.base);
    match ty {
        Type::Record(_) | Type::Enum(_) => true,
        t if t.array_of().is_some() || t.is_string() => true,
        Type::Named(n) => matches!(decl(n.as_str()), Some(Type::Record(_) | Type::Enum(_))),
        Type::App(vyrn_frontend::ast::Head::Decl(n), _) => {
            matches!(decl(n.as_str()), Some(Type::Record(_) | Type::Enum(_)))
        }
        _ => false,
    }
}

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

/// Where the model keeps each name of a body in its state: a scalar or an
/// array at the name's index in [`Body::names`]; past the names, a record's
/// fields and a sum's tag and payloads one slot each, then the slot a
/// switch decides its arm in, then the result's parts, then the result,
/// the quantifiers' bound and the proof's fresh locals. A record or a sum
/// has no slot of its own, so a row that reads one whole names each part.
/// A returned sum's tag is the result itself.
pub struct Slots {
    /// Whether the word of each name decides its value ([`Slots::word`]), and
    /// whether each element's of each array does.
    words: Vec<bool>,
    elem_words: Vec<bool>,
    result_word: bool,
    kinds: Vec<Kind>,
    /// Each name's [`window`].
    windows: Vec<Option<(i128, u128)>>,
    /// Each name's [`bounds`].
    bounds: Vec<Option<(i128, i128)>>,
    /// Whether each name holds a value of a type parameter, which only an
    /// equality may compare.
    opaque: Vec<bool>,
    /// The result's [`window`]; `None` where every `return` hands back a
    /// literal, whose type the body does not say.
    result_window: Option<Option<(i128, u128)>>,
    /// What the result holds: its parts precede [`Slots::r`].
    result: Kind,
    /// The slot a switch sets to whether its arm's tag is the scrutinee's.
    test: usize,
    /// For each loop that states a measure, by its clause's line, the slot
    /// that holds the measure where a turn starts.
    measures: Vec<(usize, usize)>,
    /// The first of the slots that hold what a call's result clause reads as
    /// `old(..)`, set before the call ([`Arrays::ensured`]); every call takes
    /// the same.
    old: usize,
    /// The functions a clause's quantifier calls, relation `k` the `k`th,
    /// each at its type arguments and with the row the body's calls of it
    /// reach.
    rels: Vec<Rel>,
    /// The functions the body calls whose result clause states a
    /// quantifier, call `k` the `k`th, each with its type arguments here and
    /// its clause's quantifiers: a call assumes them.
    calls: Vec<Called>,
    /// The first of the slots the implications of the result clause take,
    /// one for each atom's value and one for each element index it reads.
    clause: usize,
    /// How a refusal spells each of those slots: the atom's clause text, or
    /// the index of an element it reads.
    clause_names: Vec<String>,
    /// The first of the slots a call of a law takes.
    law: usize,
    /// The first of the [`GHOSTS`] slots [`Ghosts`] take.
    ghost: usize,
    /// The relations of `std/order`'s `before`, which are orders
    /// ([`Typing::o`]), and each `(t, (a, b))` where order `t` is `a` then
    /// `b` ([`Typing::t`]).
    orders: Vec<usize>,
    thens: Vec<(usize, (usize, usize))>,
    /// Each `(t, a)` where order `t` is order `a` reversed ([`Typing::d`]).
    turns: Vec<(usize, usize)>,
    /// How each relation compares two integers ([`compares`]).
    compares: Vec<Option<bool>>,
    /// Each name of a validated integer type, with what the type's rule
    /// states of it.
    rules: Vec<(usize, Vec<Poly>)>,
    /// The result's slot, past every part's.
    pub r: usize,
}

/// A relation: a function a quantifier calls, at its type arguments, and
/// the row the body's calls of it reach.
#[derive(Clone, Debug)]
struct Rel {
    name: String,
    args: Vec<Bound>,
    row: Option<FnId>,
}

/// A function the body calls whose result clause states a quantifier.
#[derive(Clone, Debug)]
struct Called {
    row: FnId,
    /// The call's type arguments, by the callee's parameter name.
    solved: HashMap<String, Bound>,
    post: Vec<Bounded>,
    /// What theorems show of a function to `Prop`.
    claims: Claims,
}

/// The implications of law `l` at a call's type arguments `solved`.
/// `st` with each type argument of its call at `solved`.
fn at_solved(st: &Stated, solved: &[(String, Bound)]) -> Stated {
    let sub: HashMap<String, Bound> = solved.iter().cloned().collect();
    let mut st = st.clone();
    if let Head::Call(_, ts) = &mut st.atom.head {
        for t in ts.iter_mut() {
            *t = substitute_bound(t, &sub);
        }
    }
    st
}

pub fn law_implied(l: &vyrn_frontend::core::Law, solved: &[(String, Bound)]) -> Vec<Implied> {
    let sub: HashMap<String, Bound> = solved.iter().cloned().collect();
    let at = |st: &Stated| -> Stated {
        let mut st = st.clone();
        if let Head::Call(_, ts) = &mut st.atom.head {
            for t in ts.iter_mut() {
                *t = substitute_bound(t, &sub);
            }
        }
        st
    };
    (l.implied.iter())
        .map(|i| Implied {
            when: i.when.iter().map(at).collect(),
            then: i.then.iter().map(at).collect(),
            says: i.says.clone(),
        })
        .collect()
}

/// The functions `a` calls, at their type arguments after `sub`, in order,
/// once each.
fn called(a: &Arms, sub: &HashMap<String, Bound>, out: &mut Vec<Rel>) {
    fn arm(t: &Arm, sub: &HashMap<String, Bound>, out: &mut Vec<Rel>) {
        match t {
            Arm::Call(n, ts, xs) => {
                let args: Vec<Bound> = ts.iter().map(|b| substitute_bound(b, sub)).collect();
                if !out.iter().any(|r| r.name == *n && r.args == args) {
                    out.push(Rel {
                        name: n.clone(),
                        args,
                        row: None,
                    });
                }
                xs.iter().for_each(|x| arm(x, sub, out));
            }
            Arm::At(_, i) => i.iter().for_each(|(_, t)| arm(t, sub, out)),
            _ => {}
        }
    }
    a.iter().for_each(|(_, t)| arm(t, sub, out));
}

/// The order whose `before` relation `r` is, `before` being its linked name.
fn order_of(before: &str, r: &Rel) -> Option<Order> {
    match &r.args[..] {
        [Bound::Type(Type::Order(o))] if r.name == before => Some((**o).clone()),
        [Bound::Type(Type::Param(p))] if r.name == before => Some(Order::param(p)),
        _ => None,
    }
}

/// Each `(t, a)` where relation `t` is the `before` of the reverse of the
/// order `a` is of: `before<Desc<O>>(x, y)` is `before<O>(y, x)`. Of the two,
/// `t` is the one whose first key runs descending.
fn turns(before: Option<&str>, rels: &[Rel]) -> Vec<(usize, usize)> {
    let order = |r: &Rel| order_of(before?, r);
    let mut out = Vec::new();
    for (t, r) in rels.iter().enumerate() {
        let Some(o) = order(r).filter(|o| o.keys().first().is_some_and(|k| k.desc)) else {
            continue;
        };
        let back = Some(Order::desc(o));
        out.extend(rels.iter().position(|a| order(a) == back).map(|a| (t, a)));
    }
    out
}

/// The relations of `rels` that are orders, those of `before`, and each
/// `(t, (a, b))` where order `t` refines order `a` by the order `b` of the
/// keys past `a`'s: `before<t>` is `before<a>`, then `before<b>` among the
/// values `a` ties. `b` joins `rels` where no relation is it.
fn laws(before: Option<&str>, rels: &mut Vec<Rel>) -> (Vec<usize>, Vec<(usize, (usize, usize))>) {
    let Some(before) = before else {
        return (Vec::new(), Vec::new());
    };
    let order = |r: &Rel| order_of(before, r);
    let orders: Vec<usize> = (rels.iter().enumerate())
        .filter(|(_, r)| r.name == before)
        .map(|(k, _)| k)
        .collect();
    let mut thens = Vec::new();
    for t in orders.clone() {
        for &a in &orders {
            let (Some(ot), Some(oa)) = (order(&rels[t]), order(&rels[a])) else {
                continue;
            };
            let Some(rest) = ot.rest(&oa) else { continue };
            let Some(rest) = rest.instance(&|t| t.clone()) else {
                continue;
            };
            let args = vec![Bound::Type(rest)];
            let b = match rels.iter().position(|r| r.name == before && r.args == args) {
                Some(b) => b,
                None => {
                    rels.push(Rel {
                        name: before.to_string(),
                        args,
                        row: None,
                    });
                    rels.len() - 1
                }
            };
            thens.push((t, (a, b)));
        }
    }
    let orders = (rels.iter().enumerate())
        .filter(|(_, r)| r.name == before)
        .map(|(k, _)| k)
        .collect();
    (orders, thens)
}

/// How the relation of the order `args` names compares two integers, where
/// the element is its one key: `false` as `<`, `true` as `>`.
fn compares(args: &[Bound], types: &Types) -> Option<bool> {
    let [Bound::Type(Type::Order(o))] = args else {
        return None;
    };
    let [key] = o.keys() else { return None };
    let value = matches!(key.leaf, vyrn_frontend::order::Leaf::Value);
    (value && bounds(word_of(o.elem(), types)).is_some()).then_some(key.desc)
}

impl Slots {
    /// The slots of `body`'s names, whose record types `types` declares;
    /// `Err` for a name of a type outside the fragment.
    pub fn of(body: &Body, types: &Types) -> Result<Slots, Unfit> {
        let mut next = body.names.len();
        let mut kinds: Vec<Kind> = Vec::with_capacity(body.names.len());
        // The first name of each type that is a sum.
        let mut sums: Vec<usize> = Vec::new();
        for (x, n) in body.names.iter().enumerate() {
            let same = sums.iter().find(|y| body.names[**y].ty == n.ty);
            let k = match same.and_then(|y| kinds[*y].again(&mut next)) {
                Some(k) => k,
                None => kind_of(&n.ty, types, &mut next)?,
            };
            if same.is_none() && matches!(k, Kind::Sum { .. }) {
                sums.push(x);
            }
            kinds.push(k);
        }
        let words = body.names.iter().map(|n| word_of(&n.ty, types));
        let (windows, named) = words.map(|t| (window(t), bounds(t))).unzip();
        let opaque = (body.names.iter())
            .map(|n| bounds(&n.ty).is_none() && vyrn_frontend::types::mentions_param(&n.ty))
            .collect();
        let test = next;
        next += 1;
        let mut measures = Vec::new();
        for (s, _) in rows(&body.stmts) {
            if let St::Check(c) = s {
                if let Raises::Measure { line, start: true } = c.rule {
                    if !measures.iter().any(|(l, _)| *l == line) {
                        measures.push((line, next));
                        next += 1;
                    }
                }
            }
        }
        let old = next;
        let olds = body.ensured.iter().map(|e| e.clause.olds().len());
        next += olds.max().unwrap_or(0);
        // The result has the type of every name a `return` hands back; a
        // body that returns only literals returns a scalar.
        let returned = rows(&body.stmts).find_map(|(s, _)| match s {
            St::Return {
                value: Some(Val::Name(n)),
                is_try: false,
                ..
            } => Some(&body.names[n.index()].ty),
            _ => None,
        });
        let result = match returned {
            Some(ty) => kind_of(ty, types, &mut next)?,
            None => Kind::Scalar,
        };
        let result_window = returned.map(window);
        // Each function a quantifier calls is a relation, which every call
        // of it in the body computes: the body may reach one row of it.
        let mut rels = Vec::new();
        let quants = (body.post.iter()).chain(rows(&body.stmts).flat_map(|(s, _)| match s {
            St::Loop {
                invariant: Some(i), ..
            } => i.bounded.as_slice(),
            _ => &[],
        }));
        let own = HashMap::new();
        for q in quants {
            for (l, _, r) in &q.atoms {
                called(l, &own, &mut rels);
                called(r, &own, &mut rels);
            }
        }
        // A call of a function whose result clause states a quantifier
        // assumes it: the relations it calls join the body's.
        let mut calls: Vec<Called> = Vec::new();
        for (s, _) in rows(&body.stmts) {
            let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
                continue;
            };
            let Rhs::Call {
                kind: Callee::Fn(g),
                solved,
                ..
            } = rhs
            else {
                continue;
            };
            let Some((_, post)) = body.called.iter().find(|(h, _)| h == g) else {
                continue;
            };
            let solved: HashMap<String, Bound> = solved.iter().cloned().collect();
            if calls.iter().any(|c| c.row == *g && c.solved == solved) {
                continue;
            }
            for q in post {
                for (l, _, r) in &q.atoms {
                    called(l, &solved, &mut rels);
                    called(r, &solved, &mut rels);
                }
            }
            calls.push(Called {
                row: *g,
                solved,
                post: post.clone(),
                claims: Claims::default(),
            });
        }
        // An atom of an implication of the result clause is a call that
        // states a quantifier, which it assumes, or a relation.
        let implied = body
            .implied
            .iter()
            .flat_map(|i| i.when.iter().chain(&i.then));
        let own: Vec<Stated> = implied.chain(&body.needs).cloned().collect();
        // A call of a law holds its implications at the call's type
        // arguments; every call's atoms take the same slots, past the
        // clause's, as each sets them before it reads them.
        let mut instances: Vec<Vec<Stated>> = Vec::new();
        for (s, _) in rows(&body.stmts) {
            let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
                continue;
            };
            let Rhs::Call {
                kind: Callee::Fn(g),
                solved,
                ..
            } = rhs
            else {
                continue;
            };
            if let Some(l) = body.laws.iter().find(|l| l.id == *g) {
                let atoms = law_implied(l, solved).into_iter();
                instances.push(
                    atoms
                        .flat_map(|i| i.when.into_iter().chain(i.then))
                        .collect(),
                );
            }
            if let Some((_, need)) = body.requires.iter().find(|(h, _)| h == g) {
                instances.push(need.iter().map(|st| at_solved(st, solved)).collect());
            }
        }
        let names = |ss: &[Stated]| -> Vec<String> {
            let mut out = Vec::new();
            for st in ss {
                let at = st.atom.args.iter().filter(|t| matches!(t, Term::At(..)));
                out.push(format!("`{}`", st.says));
                out.extend(at.map(|_| format!("the index `{}` reads", st.says)));
            }
            out
        };
        let widest = instances.iter().map(|ss| names(ss)).max_by_key(Vec::len);
        let own_width = names(&own).len();
        let clause_names = [names(&own), widest.unwrap_or_default()].concat();
        // A loop invariant's atom is a ghost's ([`Ghosts`]).
        let invariants: Vec<Stated> = (rows(&body.stmts))
            .filter_map(|(s, _)| match s {
                St::Loop {
                    invariant: Some(inv),
                    ..
                } => Some(inv.opaque.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        for st in (own.iter().chain(instances.iter().flatten())).chain(&invariants) {
            let Head::Call(name, ts) = &st.atom.head else {
                continue;
            };
            let g = (body.implied_fns.iter()).find(|(n, ..)| n == name);
            let post =
                g.and_then(|(_, g, ps)| Some((ps, body.called.iter().find(|(h, _)| h == g)?)));
            match post {
                Some((ps, (g, post))) if ps.len() == ts.len() => {
                    let solved: HashMap<String, Bound> =
                        ps.iter().cloned().zip(ts.iter().cloned()).collect();
                    if !calls.iter().any(|c| c.row == *g && c.solved == solved) {
                        for q in post {
                            for (l, _, r) in &q.atoms {
                                called(l, &solved, &mut rels);
                                called(r, &solved, &mut rels);
                            }
                        }
                        calls.push(Called {
                            row: *g,
                            solved,
                            post: post.clone(),
                            claims: (body.claims.iter().find(|(h, _)| h == g))
                                .map(|(_, c)| *c)
                                .unwrap_or_default(),
                        });
                    }
                }
                Some(_) => return Err("a call in an implication without its type arguments"),
                None if !rels.iter().any(|r| r.name == *name && r.args == *ts) => rels.push(Rel {
                    name: name.clone(),
                    args: ts.clone(),
                    row: None,
                }),
                None => {}
            }
        }
        let clause = next;
        let law = clause + own_width;
        next += clause_names.len();
        let ghost = next;
        next += GHOSTS + REGHOSTS;
        for (s, _) in rows(&body.stmts) {
            let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
                continue;
            };
            let Rhs::Call {
                callee,
                kind: Callee::Fn(g),
                solved,
                ..
            } = rhs
            else {
                continue;
            };
            let args: Vec<&Bound> = solved.iter().map(|(_, b)| b).collect();
            // An order of integers the body asks is their comparison, named in
            // a clause or not.
            let named = |r: &Rel| r.name == *callee && r.args.iter().eq(args.iter().copied());
            if body.before.as_ref() == Some(callee) && !rels.iter().any(named) {
                let args: Vec<Bound> = args.iter().copied().cloned().collect();
                if compares(&args, types).is_some() {
                    rels.push(Rel {
                        name: callee.clone(),
                        args,
                        row: None,
                    });
                }
            }
            let same = |r: &&mut Rel| r.name == *callee && r.args.iter().eq(args.iter().copied());
            if let Some(r) = rels.iter_mut().find(same) {
                if r.row.is_some_and(|h| h != *g) {
                    return Err("two rows of a function a quantifier calls");
                }
                r.row = Some(*g);
            }
        }
        let (mut orders, thens) = laws(body.before.as_deref(), &mut rels);
        let compares: Vec<Option<bool>> = (rels.iter().enumerate())
            .map(|(k, r)| {
                let built = |(t, (a, b)): &(usize, (usize, usize))| [t, a, b].contains(&&k);
                match orders.contains(&k) && !thens.iter().any(built) {
                    true => compares(&r.args, types),
                    false => None,
                }
            })
            .collect();
        orders.retain(|k| compares[*k].is_none());
        let mut turns = turns(body.before.as_deref(), &rels);
        turns.retain(|(t, a)| compares[*t].is_none() && compares[*a].is_none());
        let words = body.names.iter().map(|n| decides(&n.ty, types)).collect();
        let elem = |k: &Kind| matches!(k, Kind::Array { elem } if decides(elem, types));
        let elem_words = kinds.iter().map(elem).collect();
        let mut slots = Slots {
            words,
            elem_words,
            result_word: returned.is_some_and(|ty| decides(ty, types)),
            kinds,
            windows,
            bounds: named,
            opaque,
            result_window,
            result,
            test,
            measures,
            old,
            rels,
            calls,
            clause,
            clause_names,
            law,
            ghost,
            orders,
            thens,
            turns,
            compares,
            rules: Vec::new(),
            r: next,
        };
        let rule = |(x, n): (usize, &vyrn_frontend::core::NameInfo)| {
            let Type::Named(d) = &n.ty else { return None };
            let (atoms, _) = vyrn_frontend::core::check::scalar_rule(types.get(d.as_str())?)?;
            let at = |_: usize| Some(Val::Name(vyrn_frontend::core::Name(x as u32)));
            let polys = (atoms.iter())
                .filter_map(|a| atom_polys(&a.with(&at)?, &slots))
                .flatten()
                .collect();
            Some((x, polys))
        };
        slots.rules = body.names.iter().enumerate().filter_map(rule).collect();
        Ok(slots)
    }

    /// What the rule of the validated integer type of name `x` states of
    /// it: each boundary that makes a value of the type checks the rule.
    pub fn rule(&self, x: usize) -> &[Poly] {
        let of = self.rules.iter().find(|(y, _)| *y == x);
        of.map_or(&[], |(_, ps)| ps)
    }

    /// How a refusal spells slot `x`, where an implication of the result
    /// clause takes it.
    /// The slot a switch's test and any value a row leaves pass through.
    pub fn test(&self) -> usize {
        self.test
    }

    pub fn clause_name(&self, x: usize) -> Option<&str> {
        let k = x.checked_sub(self.clause)?;
        self.clause_names.get(k).map(String::as_str)
    }

    /// The slot that holds the measure of the loop whose clause is on
    /// `line` where its turn starts.
    fn measure(&self, line: usize) -> Option<usize> {
        (self.measures.iter()).find_map(|(l, x)| (*l == line).then_some(*x))
    }

    /// The slot a quantifier binds, past the result's: one serves them all,
    /// as none nests in another but its [`INNER`] ones, which follow it. The
    /// proof's fresh locals follow those.
    pub fn bound(&self) -> usize {
        self.r + 1
    }

    /// The relation a call of `callee` is, where a quantifier calls it.
    /// The relation of the function `callee` at the type arguments `args`.
    pub fn rel<'b>(
        &self,
        callee: &str,
        args: impl IntoIterator<Item = &'b Bound>,
    ) -> Option<usize> {
        let args: Vec<&Bound> = args.into_iter().collect();
        (self.rels.iter()).position(|r| r.name == callee && r.args.iter().eq(args.iter().copied()))
    }

    /// The call number of the function `g` at the type arguments `solved`,
    /// whose result clause states a quantifier.
    fn call(&self, g: FnId, solved: &[(String, Bound)]) -> Option<usize> {
        let solved: HashMap<String, Bound> = solved.iter().cloned().collect();
        self.calls
            .iter()
            .position(|c| c.row == g && c.solved == solved)
    }

    fn kind(&self, x: usize) -> &Kind {
        match x == self.r {
            true => &self.result,
            false => self.kinds.get(x).unwrap_or(&Kind::Scalar),
        }
    }

    fn array(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Array { .. })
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

    /// Relation `k` on the words `x` and `y`.
    fn relates(&self, k: usize, x: Ex, y: Ex) -> Ex {
        match self.compares[k] {
            None => Ex::Rel(k, Box::new(x), Box::new(y)),
            Some(false) => Ex::Op(Calc::Lt, vec![x, y]),
            Some(true) => Ex::Op(Calc::Lt, vec![y, x]),
        }
    }

    /// Whether the word slot `x` holds decides the value it stands for, so a
    /// relation may read it: two values of one word are one value. A string or
    /// an array holds its length there and a record its parts, which two
    /// values may share.
    fn word(&self, x: usize) -> bool {
        self.words
            .get(x)
            .copied()
            .unwrap_or(x == self.r && self.result_word)
    }

    /// The same of the word of each element of array `a`.
    fn elem_word(&self, a: usize) -> bool {
        self.elem_words.get(a).copied().unwrap_or(false)
    }

    /// Whether name `x` is a record or a sum, which a row reads part by part.
    fn whole(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Record { .. } | Kind::Sum { .. })
    }

    /// The parts of name `x`, each its slot and how Vyrn spells it after the
    /// name: a record's fields, or a sum's tag and every variant's payloads.
    fn parts(&self, x: usize) -> Vec<(usize, String)> {
        match self.kind(x) {
            Kind::Record { first, fields } => (fields.iter().enumerate())
                .map(|(i, f)| (first + i, f.name.clone()))
                .collect(),
            Kind::Sum { tag, variants } => {
                let payloads = variants.iter().flat_map(|v| {
                    let slot = move |j| (tag + v.past + j, format!("{}.{j}", v.name));
                    (0..v.held.len()).map(slot)
                });
                std::iter::once((*tag, "tag".to_string()))
                    .chain(payloads)
                    .collect()
            }
            Kind::Scalar
            | Kind::Array { .. }
            | Kind::Records { .. }
            | Kind::Nested { .. }
            | Kind::Opaque => Vec::new(),
        }
    }

    /// The tag slot and the variants of sum name `x`.
    fn sum(&self, x: usize) -> Option<(usize, &Rc<[Variant]>)> {
        match self.kind(x) {
            Kind::Sum { tag, variants } => Some((*tag, variants)),
            _ => None,
        }
    }

    /// The tag of variant `c` of sum name `x`.
    fn variant(&self, x: usize, c: &str) -> Option<usize> {
        self.sum(x)?.1.iter().position(|v| v.name == c)
    }

    /// The [`window`] literal `v` returned reads in; `Err` for a negative
    /// one where no `return` names the result's type, which could be a
    /// `UInt64` past `Int64`.
    fn result_window(&self, v: &Val) -> Result<Option<(i128, u128)>, Unfit> {
        match (self.result_window, v) {
            (Some(w), _) => Ok(w),
            (None, Val::Lit(Lit::Int(i))) if *i < 0 => {
                Err("a negative literal whose type no return names")
            }
            (None, _) => Ok(None),
        }
    }

    /// The [`window`] of the type of what slot `x` holds: a name, a field
    /// or a payload.
    fn slot_window(&self, x: usize) -> Option<(i128, u128)> {
        if x < self.windows.len() {
            return self.window(x);
        }
        let mut parts = self.kinds.iter().chain([&self.result]);
        parts
            .find_map(|k| match k {
                Kind::Record { first, fields } => {
                    let f = fields.get(x.checked_sub(*first)?)?;
                    Some(window(&f.ty))
                }
                Kind::Sum { tag, variants } => variants
                    .iter()
                    .find_map(|v| Some(window(v.held.get(x.checked_sub(tag + v.past)?)?))),
                Kind::Scalar
                | Kind::Array { .. }
                | Kind::Records { .. }
                | Kind::Nested { .. }
                | Kind::Opaque => None,
            })
            .flatten()
    }

    /// The typing of the body's types: each name's, field's, payload's and
    /// tag's bounds, and each array's elements'. `set` says which slots the
    /// program writes.
    pub fn typing(&self, names: &[Type], set: impl Fn(usize) -> bool) -> Typing {
        let mut t = Typing {
            o: self.orders.clone(),
            t: self.thens.clone(),
            d: self.turns.clone(),
            ..Typing::default()
        };
        for x in 0..names.len() {
            // A list name's own slot, where the program writes it, holds a
            // length: of an inner array it took ([`Arrays::views`]), or of
            // the list a havoc made it.
            let length = set(x).then_some((x, (0, MAX + 1)));
            match self.kind(x) {
                Kind::Scalar => t.v.extend(self.bounds[x].map(|b| (x, b))),
                Kind::Array { elem } => {
                    t.a.extend(bounds(elem).map(|b| (x, b)));
                    t.v.extend(length);
                }
                Kind::Nested { .. } => {
                    t.a.push((x, (0, MAX + 1)));
                    t.v.extend(length);
                }
                Kind::Opaque => {}
                Kind::Records { first, fields } => {
                    t.v.extend(length);
                    let lists = std::iter::once(x).chain(*first..).zip(fields);
                    t.a.extend(lists.filter_map(|(a, f)| Some((a, bounds(&f.ty)?))));
                }
                Kind::Record { first, fields } => {
                    // A field of a string or an array holds its length.
                    let fs = fields.iter().enumerate();
                    let window = |ty: &Type| bounds(ty).or(Some((0, MAX + 1)));
                    t.v.extend(fs.filter_map(|(i, f)| Some((first + i, window(&f.ty)?))));
                }
                Kind::Sum { tag, variants } => {
                    t.v.push((*tag, (0, variants.len() as i128)));
                    let window = |ty: &Type| part_window(ty, MAX);
                    for v in variants.iter() {
                        let ps = v.held.iter().enumerate();
                        t.v.extend(ps.filter_map(|(j, p)| Some((tag + v.past + j, window(p)?))));
                    }
                }
            }
        }
        t
    }

    /// Whether name `x` is a record.
    fn record(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Record { .. })
    }

    /// Whether name `x` is an array of records.
    fn records(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Records { .. })
    }

    /// Whether name `x` is an array of words.
    fn words(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Array { .. })
    }

    /// Whether name `x` is an array: of words, or of records.
    pub fn list(&self, x: usize) -> bool {
        matches!(
            self.kind(x),
            Kind::Array { .. } | Kind::Records { .. } | Kind::Nested { .. }
        )
    }

    /// The slots that hold the length of a string or an array in a field of
    /// record name `x`.
    pub fn lengths(&self, x: usize) -> impl Iterator<Item = usize> + '_ {
        (self.fields(x))
            .filter(|(y, f)| self.list_elem(&f.ty).is_some() && !self.list(*y))
            .map(|(y, _)| y)
    }

    /// The type of the elements of `ty`, a string or an array.
    fn list_elem<'t>(&self, ty: &'t Type) -> Option<&'t Type> {
        match ty {
            t if t.is_string() => Some(&BYTE),
            t => t.array_of(),
        }
    }

    /// The type of the inner elements of the array of arrays name `x`.
    pub fn nested(&self, x: usize) -> Option<&Type> {
        match self.kind(x) {
            Kind::Nested { elem } => Some(elem),
            _ => None,
        }
    }

    /// The arrays array name `x` holds, each with the field of a record
    /// whose values it holds: `x` alone for an array of words.
    fn lists(&self, x: usize) -> Vec<(usize, Option<&Field>)> {
        match self.kind(x) {
            Kind::Records { first, fields } => (std::iter::once(x).chain(*first..))
                .zip(fields.iter().map(Some))
                .collect(),
            _ => vec![(x, None)],
        }
    }

    /// The array of field `f` of the records array name `x` holds.
    fn list_of(&self, x: usize, f: &str) -> Option<usize> {
        let lists = self.lists(x).into_iter();
        lists
            .filter_map(|(a, g)| Some((a, g?)))
            .find(|(_, g)| g.name == f)
            .map(|(a, _)| a)
    }

    /// The type of the elements of array `a`: a name's, or the one beside a
    /// field's slot.
    fn elem_type(&self, a: usize) -> Option<&Type> {
        if a < self.kinds.len() {
            return match self.kind(a) {
                Kind::Array { elem } => Some(elem),
                _ => None,
            };
        }
        (0..self.kinds.len())
            .flat_map(|x| self.fields(x))
            .find(|(y, _)| *y == a)
            .and_then(|(_, f)| self.list_elem(&f.ty))
    }

    /// The [`bounds`] of the elements of array `a`.
    pub fn elems(&self, a: usize) -> Option<(i128, i128)> {
        bounds(self.elem_type(a)?)
    }

    /// The [`window`] of the elements of array name `x`.
    fn elem_window(&self, x: usize) -> Option<(i128, u128)> {
        match self.kind(x) {
            Kind::Array { elem } => window(elem),
            _ => None,
        }
    }

    /// The [`window`] of name `x`'s type.
    fn window(&self, x: usize) -> Option<(i128, u128)> {
        self.windows.get(x).copied().flatten()
    }

    /// What every value of name `x` holds besides its type's rule: a sum's
    /// tag names one of its variants, and an integer lies in its window.
    pub fn facts(&self, x: usize) -> Vec<Poly> {
        if let Some((lo, m)) = self.window(x) {
            return vec![
                Poly::var(x, 1).shift(-lo),
                Poly::var(x, -1).shift(lo + m as i128 - 1),
            ];
        }
        match self.sum(x) {
            Some((tag, vs)) => vec![
                Poly::var(tag, 1),
                Poly::var(tag, -1).shift(vs.len() as i128 - 1),
            ],
            None => Vec::new(),
        }
    }

    /// Each slot of parameter `x` of type `ty` with the values a sampled
    /// call tries there: `values` for an `Int64`, both for a `Bool`, and
    /// each variant for a tag.
    pub fn choices(
        &self,
        x: usize,
        ty: &Type,
        values: &dyn Fn(usize) -> Vec<i64>,
    ) -> Vec<(usize, Vec<i64>)> {
        let of = |y: usize, t: &Type| match t {
            Type::Bool => (y, vec![0, 1]),
            _ => (y, values(y)),
        };
        match self.kind(x) {
            Kind::Record { first, fields } => (fields.iter().enumerate())
                .map(|(i, f)| of(first + i, &f.ty))
                .collect(),
            Kind::Sum { tag, variants } => {
                let tags = (tag.to_owned(), (0..variants.len() as i64).collect());
                let payloads = variants.iter().flat_map(|v| {
                    let held = v.held.iter().enumerate();
                    held.map(move |(j, t)| of(tag + v.past + j, t))
                });
                std::iter::once(tags).chain(payloads).collect()
            }
            Kind::Scalar | Kind::Array { .. } => vec![of(x, ty)],
            Kind::Records { .. } | Kind::Nested { .. } | Kind::Opaque => Vec::new(),
        }
    }

    /// The value of name `x` of type `ty` in Vyrn, each slot's value `at`
    /// gives.
    pub fn spell(&self, x: usize, ty: &Type, at: &dyn Fn(usize) -> i64) -> String {
        match self.kind(x) {
            Kind::Record { first, fields } => {
                let fs: Vec<String> = (fields.iter().enumerate())
                    .map(|(i, f)| format!("{}: {}", f.name, at(first + i)))
                    .collect();
                format!("{ty} {{ {} }}", fs.join(", "))
            }
            Kind::Sum { tag, variants } => {
                let Some(v) = usize::try_from(at(*tag)).ok().and_then(|t| variants.get(t)) else {
                    return format!("{ty}");
                };
                match v.held.len() {
                    0 => v.name.clone(),
                    n => {
                        let vs = (0..n).map(|j| at(tag + v.past + j).to_string());
                        let vs: Vec<String> = vs.collect();
                        format!("{}({})", v.name, vs.join(", "))
                    }
                }
            }
            Kind::Scalar | Kind::Array { .. } => at(x).to_string(),
            Kind::Records { .. } | Kind::Nested { .. } | Kind::Opaque => format!("{ty}"),
        }
    }

    /// The slot of field `f` of record name `x`.
    pub fn field(&self, x: usize, f: &str) -> Option<usize> {
        self.fields(x).find(|(_, g)| g.name == f).map(|(y, _)| y)
    }

    /// The slot a clause's `x.f` reads: field `f` of record name `x`, or for
    /// `g.length` that of its list field `g`, which holds the length. A value
    /// a variant of sum name `x` holds is one the slot has only where `x` is
    /// that variant.
    fn part(&self, x: usize, f: &str) -> Option<usize> {
        use vyrn_frontend::core::check::payload_of;
        if let Some((c, i)) = payload_of(f) {
            let (tag, variants) = self.sum(x)?;
            let v = &variants[self.variant(x, c)?];
            return bounds(v.held.get(i)?).map(|_| tag + v.past + i);
        }
        self.field(x, f).or_else(|| {
            let (g, _) = f.rsplit_once('.').filter(|(_, l)| is_length(l))?;
            let y = self.field(x, g)?;
            self.lengths(x).find(|z| *z == y)
        })
    }

    /// The array of records name and the field whose values array `a`
    /// holds, where it holds one's.
    pub fn list_owner(&self, a: usize) -> Option<(usize, String)> {
        let names = (0..self.kinds.len()).chain([self.r]);
        names.filter(|x| self.records(*x)).find_map(|x| {
            let lists = self.lists(x).into_iter();
            lists
                .filter_map(|(l, f)| Some((l, f?)))
                .find(|(l, _)| *l == a)
                .map(|(_, f)| (x, f.name.clone()))
        })
    }

    /// The length word of slot `y` where it is a record's field of a string
    /// or an array, which holds its length.
    pub fn length_part(&self, y: usize) -> Option<&'static str> {
        let kinds = self.kinds.iter().chain([&self.result]);
        kinds.into_iter().find_map(|k| match k {
            Kind::Record { first, fields } => {
                let f = fields.get(y.checked_sub(*first)?)?;
                match &f.ty {
                    t if bounds(t).is_some() => None,
                    t if t.is_string() => Some(prelude::BYTE_LENGTH),
                    _ => Some(prelude::LENGTH),
                }
            }
            _ => None,
        })
    }

    /// Whether slot `x` holds a length: an array's or a string's, a record's
    /// field of one, or what a variant of a sum holds of one.
    pub fn length(&self, x: usize) -> bool {
        let held = |k: &Kind| match k {
            Kind::Sum { tag, variants } => variants.iter().any(|v| {
                (x.checked_sub(tag + v.past).and_then(|j| v.held.get(j)))
                    .is_some_and(|p| inner_elem(p).is_some())
            }),
            _ => false,
        };
        (x < self.kinds.len() && self.list(x))
            || self.length_part(x).is_some()
            || self.kinds.iter().chain([&self.result]).any(held)
    }

    /// The name, the result's slot for the result, and the part of it that
    /// slot `y` holds, as [`Slots::parts`] spells it.
    pub fn owner(&self, y: usize) -> Option<(usize, String)> {
        let names = (0..self.kinds.len()).chain([self.r]);
        let mut found = names.filter_map(|x| {
            let part = self.parts(x).into_iter().find(|(z, _)| *z == y)?;
            Some((x, part.1))
        });
        found.next()
    }
}

fn code(a: usize, j: usize, r: usize) -> Option<usize> {
    let q = a.checked_mul(WIDE)?.checked_add(j)?;
    ATOMS.checked_add(q.checked_mul(3)?)?.checked_add(r)
}

/// The length of array `a`.
pub fn len_at(a: usize) -> Option<usize> {
    code(a, 0, 0)
}

/// Whether builtin `callee` answers a copy of its first argument.
fn copies(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Same { from: 0 })
}

/// Whether builtin `callee` answers its first argument with its second
/// pushed.
fn pushes(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Extend { from: 0, elem: 1 })
}

/// Whether builtin `callee` answers the array it takes as its first
/// argument, element for element.
fn holds(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Copy { from: 0 })
}

/// Whether builtin `callee` answers its first argument, which it takes, with
/// at most an element more, so both are one array.
fn grows(callee: &str) -> bool {
    pushes(callee) || holds(callee)
}

/// Whether builtin `callee` drops the last element of its first argument.
fn pops(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Truncate { arr: 0 })
}

/// The record name a field place starts from, and the fields on the way
/// to the last, each with its dot: `r.a.b` is `r` and `a.`.
fn path(p: &Place) -> Option<(Name, String)> {
    match p {
        Place::Name(n) => Some((*n, String::new())),
        Place::Field(q, f) => {
            let (n, prefix) = path(q)?;
            Some((n, format!("{prefix}{f}.")))
        }
        _ => None,
    }
}

/// The type of a string's elements.
static BYTE: Type = Type::IntN {
    bits: 8,
    signed: false,
};

/// For each name, whether it is a local array some row stores another
/// array into: not the one a push, a pop or a borrow of it answers, which
/// is the same array ([`Arrays::root`]).
fn reassigned(body: &Body, slots: &Slots) -> Vec<bool> {
    let mut root: Vec<usize> = (0..body.names.len()).collect();
    for (s, _) in rows(&body.stmts) {
        let St::Let(n, rhs) = s else { continue };
        let from = match rhs {
            Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)) => Some(*m),
            Rhs::Call { callee, args, .. } if grows(callee) || pops(callee) => match args.first() {
                Some((Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)) => Some(*m),
                _ => None,
            },
            _ => None,
        };
        if let Some(m) = from.filter(|m| m.index() < n.index() || root[m.index()] != n.index()) {
            root[n.index()] = root[m.index()];
        }
    }
    let mut out = vec![false; body.names.len()];
    for (s, _) in rows(&body.stmts) {
        let St::Store {
            place: Place::Name(n),
            value,
            ..
        } = s
        else {
            continue;
        };
        let other = match value {
            Val::Name(m) => root[n.index()] != root[m.index()],
            Val::Lit(Lit::Str(_)) => true,
            Val::Lit(_) => false,
        };
        if other && !body.params.contains(n) && slots.list(n.index()) {
            out[n.index()] = true;
        }
    }
    out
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

/// What atom `c` reads: a local, or the array, the kind of read (`0` the
/// length, `1` an element at a local, `2` an element) and the local or the
/// index.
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

/// Each part of a relation atom is an atom code below it.
pub const SPAN: usize = 1 << 24;

/// The atom that relation `k` on the words atoms `x` and `y` hold; `None`
/// where a part is past [`SPAN`] or the code past `usize`.
pub fn rel_at(k: usize, x: usize, y: usize) -> Option<usize> {
    if x >= SPAN || y >= SPAN {
        return None;
    }
    let q = k
        .checked_mul(SPAN)?
        .checked_add(x)?
        .checked_mul(SPAN)?
        .checked_add(y)?;
    let q = q.checked_mul(WIDE)?.checked_add(1)?;
    ATOMS.checked_add(q.checked_mul(3)?)
}

/// The relation and the parts
/// of relation atom `c`.
pub fn rel_parts(c: usize) -> Option<(usize, usize, usize)> {
    let d = c.checked_sub(ATOMS)?;
    (d % 3 == 0 && d / 3 % WIDE == 1).then(|| {
        let m = d / 3 / WIDE;
        (m / SPAN / SPAN, m / SPAN % SPAN, m % SPAN)
    })
}

/// Whether atom `c` reads local `x` other than as `x`: an element at it, or a
/// relation atom with a part that reads it.
fn dep(x: usize, c: usize) -> bool {
    let at = |c: usize| matches!(atomic(c), Atomic::Read { r: 1, j, .. } if j == x);
    at(c) || rel_parts(c).is_some_and(|(_, a, b)| [a, b].iter().any(|d| *d == x || at(*d)))
}

/// A polynomial `c + sum k * m` over the slots, and
/// the fact `0 <= c + ...` where it stands for one. No coefficient is zero.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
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

    /// What is at least zero where the integer `d` is not zero: its square,
    /// less one.
    pub fn apart(d: &Poly) -> Option<Poly> {
        Some(d.mul(d)?.shift(-1))
    }

    /// The linear `d` of which `self` is [`Poly::apart`].
    pub fn parted(&self) -> Option<Poly> {
        let square = |m: &Mono| matches!(m[..], [i, j] if i == j);
        let (first, k) = self.ts.iter().find(|(m, _)| square(m))?;
        let first = first[0];
        let lead = (1..=ROOT).find(|a| a * a == *k)?;
        // Each other term of `d` meets the first one twice in the square.
        let mut d = Poly::constant(0);
        for (m, k) in &self.ts {
            let rest: Mono = match m[..] {
                [i, j] if i == first => vec![j],
                [i, j] if j == first => vec![i],
                [i] if i == first => Vec::new(),
                _ => continue,
            };
            let by = if rest == [first] { lead } else { 2 * lead };
            d = d.plus_term(rest, k / by);
        }
        (Poly::apart(&d).as_ref() == Some(self)).then_some(d)
    }

    /// `self` with slot `x` replaced by `e`.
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

    /// `self` with each atom `c` read as `f(c)`.
    pub fn rename(&self, f: impl Fn(usize) -> usize) -> Option<Poly> {
        let mut out = Poly::constant(self.c);
        for (m, k) in &self.ts {
            let mut t = Poly::constant(*k);
            for y in m {
                t = t.mul(&Poly::var(f(*y), 1))?;
            }
            out = out.plus(&t, 1);
        }
        Some(out)
    }

    /// Whether a term reads local `x` or an element at it.
    pub fn reads(&self, x: usize) -> bool {
        (self.ts.keys().flatten()).any(|c| *c == x || dep(x, *c))
    }

    /// Whether it says only that an array's length is at least zero, or at
    /// most [`MAX`].
    fn of_a_length(&self) -> bool {
        let len = |c: usize| matches!(atomic(c), Atomic::Read { a, .. } if len_at(a) == Some(c));
        let mut ts = self.ts.iter();
        match (ts.next(), ts.next()) {
            (Some((m, k)), None) if m.len() == 1 && m.iter().all(|c| len(*c)) => {
                (*k == 1 && self.c == 0) || (*k == -1 && self.c == MAX)
            }
            _ => false,
        }
    }

    /// Whether every monomial has one slot.
    pub fn linear(&self) -> bool {
        self.ts.keys().all(|m| m.len() == 1)
    }

    /// The value at the locals `env` with every array empty, as
    /// a sampled run starts; `None` past `i128`.
    pub fn eval(&self, env: &[i128]) -> Option<i128> {
        let at = |c: usize| match atomic(c) {
            Atomic::Local(x) => env[x],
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

/// The facts `l op r` states; `None` for an operator that states none.
pub(crate) fn compared(op: BinOp, l: &Poly, r: &Poly) -> Option<Vec<Poly>> {
    Some(match op {
        BinOp::LtEq => vec![r.plus(l, -1)],
        BinOp::Lt => vec![r.plus(l, -1).shift(-1)],
        BinOp::GtEq => vec![l.plus(r, -1)],
        BinOp::Gt => vec![l.plus(r, -1).shift(-1)],
        BinOp::Eq => vec![r.plus(l, -1), l.plus(r, -1)],
        _ => return None,
    })
}

/// The greatest length of an array: an allocation past it traps, so a step
/// by a word of 32 bits from an index below a length never wraps.
pub(crate) const LENGTHS: i128 = crate::facts::LEN_MAX as i128;

/// The facts that make atom `a` hold, as the emitted check decides it.
/// `None` for an atom the model does not read.
pub fn atom_polys(a: &Atom, slots: &Slots) -> Option<Vec<Poly>> {
    // A comparison of another width compares two lone values, each its
    // integer, so its emitted check reads no sum.
    let lone = a.l.alone().is_some() && a.r.alone().is_some();
    let read = match &a.ty {
        Type::Int | Type::Bool => true,
        Type::IntN { .. } => lone,
        _ => false,
    };
    if !read {
        return None;
    }
    let w = window(&a.ty);
    let (l, r) = (side_poly(&a.l, slots, w)?, side_poly(&a.r, slots, w)?);
    let mut out = compared(a.op, &l, &r)?;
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
pub fn product_polys(p: &Product, slots: &Slots) -> Option<Vec<Poly>> {
    let mono = |(k, m): &(i64, Vec<Operand>)| {
        (m.iter()).try_fold(Poly::constant(i128::from(*k)), |acc, o| {
            acc.mul(&operand_poly(1, o, slots, None)?)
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

/// Operand `o` times `k`, a literal read in the window `w` of the
/// comparison's type.
fn operand_poly(k: i64, o: &Operand, slots: &Slots, w: Option<(i128, u128)>) -> Option<Poly> {
    let k = i128::from(k);
    match (&o.of, o.part.as_deref()) {
        (Val::Name(n), None) if !slots.whole(n.index()) => Some(Poly::var(n.index(), k)),
        (Val::Name(n), Some(f)) if is_length(f) && slots.list(n.index()) => {
            Some(Poly::var(len_at(n.index())?, k))
        }
        (Val::Name(n), Some(f)) => Some(Poly::var(slots.part(n.index(), f)?, k)),
        (Val::Lit(Lit::Int(v)), None) => Some(Poly::constant(k * lit_in(*v, w))),
        _ => None,
    }
}

/// The expression of side `s`: its terms summed left to right.
fn side_ex(s: &Side, slots: &Slots) -> Option<Ex> {
    let term = |(k, o): &(i64, Operand)| -> Option<Ex> {
        let e = match (&o.of, o.part.as_deref()) {
            (Val::Name(n), None) if !slots.whole(n.index()) => Ex::Var(n.index()),
            (Val::Name(n), Some(f)) if is_length(f) && slots.list(n.index()) => Ex::Len(n.index()),
            (Val::Name(n), Some(f)) => Ex::Var(slots.part(n.index(), f)?),
            (Val::Lit(Lit::Int(v)), None) => return Some(Ex::Lit(i128::from(*k) * i128::from(*v))),
            _ => return None,
        };
        Some(match k {
            1 => e,
            k => Ex::Op(Calc::Mul, vec![Ex::Lit(i128::from(*k)), e]),
        })
    };
    let mut out: Option<Ex> = None;
    for t in s.terms() {
        let t = term(t)?;
        out = Some(match out {
            None => t,
            Some(acc) => Ex::Op(Calc::Add, vec![acc, t]),
        });
    }
    Some(out.unwrap_or(Ex::Lit(0)))
}

fn side_poly(s: &Side, slots: &Slots, w: Option<(i128, u128)>) -> Option<Poly> {
    s.terms().try_fold(Poly::constant(0), |acc, (k, o)| {
        Some(acc.plus(&operand_poly(*k, o, slots, w)?, 1))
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
        let t = operand_poly(*k, o, slots, None)?;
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

/// A bounded quantifier: `body`, a conjunction, holds for each
/// value of local `k` in `lo..hi`, or for one where `any`.
#[derive(Clone, Debug, PartialEq)]
pub struct Quant {
    pub any: bool,
    pub k: usize,
    pub lo: Poly,
    pub hi: Poly,
    /// The inner binders, each local `j` over the one value of its sum, as
    /// `k - 1`, the body inside the last.
    pub inner: Vec<(usize, Poly)>,
    pub body: Vec<Poly>,
    /// The premises the quantifier holds under: the `Bool` result true, or
    /// false, then each comparison of `C ==> q`.
    pub guard: Vec<Poly>,
}

impl Quant {
    /// `k` of a quantifier that binds nothing: its body under its guard.
    pub const NONE: usize = usize::MAX;

    /// The body under the guard, binding nothing, as a law's call assumes
    /// its conclusion under its premises.
    pub fn plain(body: Vec<Poly>, guard: Vec<Poly>) -> Quant {
        Quant {
            any: false,
            k: Quant::NONE,
            lo: Poly::constant(0),
            hi: Poly::constant(1),
            inner: Vec::new(),
            body,
            guard,
        }
    }

    /// `p` for each element of the one array it reads an element of at
    /// local `k`; `None` where it reads none so.
    pub fn each(p: &Poly, k: usize) -> Option<Quant> {
        let a = p.ts.keys().flatten().find_map(|c| match atomic(*c) {
            Atomic::Read { a, r: 1, j } if j == k => Some(a),
            _ => None,
        })?;
        Some(Quant {
            any: false,
            k,
            lo: Poly::constant(0),
            hi: Poly::var(len_at(a)?, 1),
            inner: Vec::new(),
            body: vec![p.clone()],
            guard: Vec::new(),
        })
    }

    /// What it states of each element of one array, of array `x` instead, as
    /// it reads the length and the slot of that array of `x` too.
    fn over(&self, x: usize) -> Option<Quant> {
        let Atomic::Read { a, .. } = self.hi.ts.keys().flatten().map(|c| atomic(*c)).last()? else {
            return None;
        };
        let to = |p: &Poly| {
            p.rename(|c| match atomic(c) {
                Atomic::Read { a: b, r, j } if b == a => code(x, j, r).unwrap_or(c),
                Atomic::Local(b) if b == a => x,
                _ => c,
            })
        };
        let all = |ps: &[Poly]| ps.iter().map(to).collect::<Option<Vec<_>>>();
        Some(Quant {
            hi: to(&self.hi)?,
            body: all(&self.body)?,
            guard: all(&self.guard)?,
            ..self.clone()
        })
    }

    /// `ps`, those over an element at local `k` apart as [`Quant::each`].
    fn split(ps: Vec<Poly>, k: usize) -> (Vec<Poly>, Vec<Quant>) {
        let (mut plain, mut every) = (Vec::new(), Vec::new());
        for p in ps {
            match Quant::each(&p, k) {
                Some(q) => every.push(q),
                None => plain.push(p),
            }
        }
        (plain, every)
    }
}

/// The quantifier `q` over slots, `at` the slot of each name it reads.
fn quant(
    q: &Bounded,
    slots: &Slots,
    at: &dyn Fn(Name) -> Option<usize>,
    sub: &HashMap<String, Bound>,
) -> Option<Quant> {
    let k = slots.bound();
    let by = |n: usize| Some(Val::Name(Name(at(Name(n as u32))? as u32)));
    let pre = (q.pre.iter())
        .map(|a| a.with(&by))
        .collect::<Option<Vec<_>>>();
    let pre = pre.and_then(|atoms| clause_polys(&atoms, &[], slots));
    let name = |o: &Operand| match &o.of {
        Val::Name(n) => Some(Operand {
            of: Val::Name(Name(at(*n)? as u32)),
            part: o.part.clone(),
        }),
        _ => Some(o.clone()),
    };
    let inner = std::cell::RefCell::new(Vec::<(usize, Poly)>::new());
    // The local that holds index `i`: the bound name, a name, a literal, or
    // an inner binder over a sum of the bound name, lengths, names and
    // literals, as `k - 1` or `xs.length - 1`.
    let index = |i: &Arms| -> Option<Result<usize, i128>> {
        if let [(1, Arm::Of(o))] = &i[..] {
            return match name(o)? {
                Operand {
                    of: Val::Name(j),
                    part: None,
                } => Some(Ok(j.index())),
                Operand {
                    of: Val::Name(j),
                    part: Some(f),
                } if !is_length(&f) => Some(Ok(slots.part(j.index(), &f)?)),
                Operand {
                    of: Val::Lit(Lit::Int(j)),
                    part: None,
                } => Some(Err(i128::from(j))),
                _ => None,
            };
        }
        let lo = i.iter().try_fold(Poly::constant(0), |acc, (f, t)| {
            let t = match t {
                Arm::Bound => Poly::var(k, i128::from(*f)),
                Arm::Of(o) => operand_poly(*f, &name(o)?, slots, None)?,
                _ => return None,
            };
            Some(acc.plus(&t, 1))
        })?;
        if lo == Poly::var(k, 1) {
            return Some(Ok(k));
        }
        let mut inner = inner.borrow_mut();
        Some(match inner.iter().find(|(_, e)| *e == lo) {
            Some((j, _)) => Ok(*j),
            None if inner.len() < INNER => {
                let j = k + 1 + inner.len();
                inner.push((j, lo));
                Ok(j)
            }
            None => return None,
        })
    };
    // The atom of the word an argument of a call holds.
    let word = |t: &Arm| -> Option<usize> {
        match t {
            Arm::Bound => Some(k),
            Arm::Of(o) => match name(o)? {
                Operand {
                    of: Val::Name(n),
                    part: None,
                } if slots.word(n.index()) => Some(n.index()),
                _ => None,
            },
            Arm::At(xs, i) => {
                let Val::Name(xs) = name(xs)?.of else {
                    return None;
                };
                if !slots.elem_word(xs.index()) {
                    return None;
                }
                match index(i)? {
                    Ok(j) => get_at(xs.index(), j),
                    Err(j) => lit_at(xs.index(), j),
                }
            }
            Arm::Call(..) => None,
        }
    };
    let arms = |a: &Arms| -> Option<Poly> {
        a.iter().try_fold(Poly::constant(0), |acc, (f, t)| {
            let t = match t {
                Arm::Bound => Poly::var(k, i128::from(*f)),
                Arm::Of(o) => operand_poly(*f, &name(o)?, slots, None)?,
                Arm::At(..) => Poly::var(word(t)?, i128::from(*f)),
                Arm::Call(n, ts, xs) => {
                    let [x, y] = &xs[..] else { return None };
                    let ts: Vec<Bound> = ts.iter().map(|b| substitute_bound(b, sub)).collect();
                    let c = rel_at(slots.rel(n, &ts)?, word(x)?, word(y)?)?;
                    Poly::var(c, i128::from(*f))
                }
            };
            Some(acc.plus(&t, 1))
        })
    };
    let side = |s: &Side| {
        let by = |j: usize| Some(Val::Name(Name(at(Name(j as u32))? as u32)));
        side_poly(&s.with(&by)?, slots, None)
    };
    let mut body = Vec::new();
    // What `x` before `y` says where the order compares integers.
    let before = |t: &Arm| -> Option<Poly> {
        let Arm::Call(n, ts, xs) = t else { return None };
        let ts: Vec<Bound> = ts.iter().map(|b| substitute_bound(b, sub)).collect();
        let desc = slots.compares[slots.rel(n, &ts)?]?;
        let [x, y] = &xs[..] else { return None };
        let (x, y) = if desc { (y, x) } else { (x, y) };
        let past = |t: &Arm| Some(Poly::var(word(t)?, 1));
        Some(past(y)?.plus(&past(x)?, -1).shift(-1))
    };
    for (l, op, r) in &q.atoms {
        let held = match &l[..] {
            [(1, call)] => before(call),
            _ => None,
        };
        if let Some(p) = held {
            let bit = arms(r)?;
            body.push(match op {
                BinOp::GtEq if bit == Poly::constant(1) => p,
                BinOp::LtEq if bit == Poly::constant(0) => p.scale(-1).shift(-1),
                _ => return None,
            });
            continue;
        }
        let (l, r) = (arms(l)?, arms(r)?);
        body.extend(match op {
            BinOp::LtEq => vec![r.plus(&l, -1)],
            BinOp::Lt => vec![r.plus(&l, -1).shift(-1)],
            BinOp::GtEq => vec![l.plus(&r, -1)],
            BinOp::Gt => vec![l.plus(&r, -1).shift(-1)],
            BinOp::Eq => vec![r.plus(&l, -1), l.plus(&r, -1)],
            BinOp::NotEq => vec![Poly::apart(&l.plus(&r, -1))?],
            _ => return None,
        });
    }
    Some(Quant {
        any: q.any,
        k,
        lo: side(&q.lo)?,
        hi: side(&q.hi)?,
        inner: inner.into_inner(),
        body,
        guard: match &q.when {
            None => Vec::new(),
            Some(Answer::Bool(true)) => vec![Poly::var(at(Name(0))?, 1).shift(-1)],
            Some(Answer::Bool(false)) => vec![Poly::var(at(Name(0))?, -1)],
            Some(Answer::Variant(c)) => {
                let x = at(Name(0))?;
                let ((tag, _), v) = (slots.sum(x)?, slots.variant(x, c)? as i128);
                vec![Poly::var(tag, 1).shift(-v), Poly::var(tag, -1).shift(v)]
            }
        }
        .into_iter()
        .chain(pre?)
        .collect(),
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
        .map(|q| {
            quant(q, slots, &at, &HashMap::new()).ok_or("a result quantifier outside the fragment")
        })
        .collect()
}

/// Why a body has no model: the first construct it does not read.
pub type Unfit = &'static str;

/// An operation on words. A comparison and the three of `Bool` give `1` or
/// `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calc {
    Add,
    Sub,
    Neg,
    Mul,
    Lt,
    Le,
    Eq,
    Ne,
    Not,
    And,
    Or,
}

/// An expression: a local, a literal, an array's length or element (by the
/// array's slot), or an operation over its operands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ex {
    Var(usize),
    Lit(i128),
    Len(usize),
    Get(usize, Box<Ex>),
    /// The operand over a positive literal, rounded toward
    /// zero.
    Div(Box<Ex>, u64),
    /// The operand, which must lie in the `m` values from `lo`, as
    /// an operation of a type other than `Int64` wraps at its width.
    Fit(i128, u128, Box<Ex>),
    /// Whether relation `k` holds on the two words, as `1`
    /// or `0`; a pure `Bool` call over values of a type parameter.
    Rel(usize, Box<Ex>, Box<Ex>),
    /// Call `k` on the arrays and the words of the locals
    /// it lists, a value the proof reads only through its clause.
    Call(usize, Vec<usize>, Vec<usize>),
    Op(Calc, Vec<Ex>),
}

/// A statement of the model. A check carries the rule it
/// raises and a loop its clause's line, which only the tactics read.
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Set(usize, Ex),
    Ite(Ex, Vec<Stmt>, Vec<Stmt>),
    Loop {
        inv: Vec<Poly>,
        quants: Vec<Quant>,
        body: Vec<Stmt>,
        line: Option<usize>,
        /// What the elide walk holds at the head ([`Body::heads`]): no
        /// invariant, but `vcgen` tries each as one.
        heads: Vec<Poly>,
        /// What the walk holds there of each element of an array.
        elems: Vec<Quant>,
    },
    Block(Vec<Stmt>),
    Brk,
    Cont,
    Ret(Ex),
    /// The rows it is of, where check rows of the body state it: more than one
    /// where branches that state the same are one.
    Check(Vec<Poly>, Raises, Vec<Site>),
    Store(usize, Ex, Ex),
    Push(usize, Ex),
    Pop(usize),
    /// The array holds any elements, any number of them.
    Forget(usize),
    Trap,
    /// What a call's clause states of its result, or
    /// that a fresh array is empty.
    Assume(Vec<Poly>, Vec<Quant>),
}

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
    Ok(sliced(ss, slots.test, true))
}

/// Moves each check of `ss` over literals alone, a shift by a number, into
/// `out`, one of each.
fn take_fixed(ss: &mut Vec<Stmt>, out: &mut Vec<Stmt>) {
    ss.retain_mut(|s| {
        match s {
            Stmt::Check(ps, ..) if !ps.is_empty() && ps.iter().all(|p| p.ts.is_empty()) => {
                let check = std::mem::replace(s, Stmt::Trap);
                if !out.contains(&check) {
                    out.push(check);
                }
                return false;
            }
            Stmt::Block(b) | Stmt::Loop { body: b, .. } => take_fixed(b, out),
            Stmt::Ite(_, a, b) => {
                take_fixed(a, out);
                take_fixed(b, out);
            }
            _ => {}
        }
        true
    });
}

/// `ss` with a bare return for the rows past its last goal, where every run
/// of them returns (`last` where falling off the end does too): no goal is on
/// their paths.
fn ended(mut ss: Vec<Stmt>, last: bool) -> Vec<Stmt> {
    let at = (ss.iter())
        .rposition(|s| asks(std::slice::from_ref(s)))
        .map_or(0, |i| i + 1);
    if at < ss.len() && (returns(&ss[at..]) || last && !jumps(&ss[at..])) {
        ss.truncate(at);
        ss.push(Stmt::Ret(Ex::Lit(0)));
    }
    let inner = |s| match s {
        Stmt::Ite(c, a, b) => Stmt::Ite(c, ended(a, false), ended(b, false)),
        Stmt::Block(b) => Stmt::Block(ended(b, false)),
        Stmt::Loop {
            inv,
            quants,
            body,
            line,
            heads,
            elems,
        } => Stmt::Loop {
            inv,
            quants,
            body: ended(body, false),
            line,
            heads,
            elems,
        },
        s => s,
    };
    ss.into_iter().map(inner).collect()
}

/// Whether every run of `ss` that ends returns.
fn returns(ss: &[Stmt]) -> bool {
    let last = |s: &Stmt| match s {
        Stmt::Ret(_) => true,
        Stmt::Block(b) => returns(b),
        Stmt::Ite(_, a, b) => returns(a) && returns(b),
        _ => false,
    };
    !jumps(ss) && ss.iter().any(last)
}

/// Whether `ss` may leave a loop or a block around it by a jump.
fn jumps(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Brk | Stmt::Cont => true,
        Stmt::Ite(_, a, b) => jumps(a) || jumps(b),
        Stmt::Block(b) => jumps(b),
        _ => false,
    })
}

/// Whether a row of `ss` has a goal: a check that states something or a loop's
/// clause. An operation past its width wraps and stops no run, so that it fits
/// is a goal only where a check after it reads its value.
fn asks(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(ps, ..) => !ps.is_empty(),
        Stmt::Loop {
            inv, quants, body, ..
        } => !quants.is_empty() || !inv.iter().all(Poly::of_a_length) || asks(body),
        Stmt::Ite(_, a, b) => asks(a) || asks(b),
        Stmt::Block(b) => asks(b),
        _ => false,
    })
}

/// The model of `body` whose goals are those of `shows` it must show, under
/// what `contracts` gives it ([`Contract`]), each operation wrapping as `mode`
/// reads it and every other check assumed;
/// `None` where it shows none. Each goal is one row, numbered by its place
/// among the ones handed out beside the model.
pub fn obligations(
    body: &Body,
    slots: &Slots,
    contracts: &Contracts,
    shows: &Contracts,
    types: &Types,
    mode: Mode,
) -> Result<Option<(Vec<Stmt>, Vec<Poly>)>, Unfit> {
    let contract = Contract {
        contracts,
        shows,
        types,
        oblige: true,
    };
    let ss = model_of(
        body,
        slots,
        &std::cell::Cell::new(true),
        mode,
        Some(contract),
    )?;
    let left = leaves_fields(body, slots, shows, types, &ss);
    let mut ss = only_obligations(ss);
    if !left {
        ss.insert(
            0,
            Stmt::Check(vec![Poly::constant(-1)], Raises::Where, Vec::new()),
        );
    }
    if !any_obligation(&ss) {
        return Ok(None);
    }
    let mut goals = Vec::new();
    let ss = numbered(ss, &mut goals);
    Ok(Some((sliced(ended(ss, true), slots.test, false), goals)))
}

/// `ss` with each fact of a check a check of its own, its row the fact's
/// place in `goals`, which it joins where it is new.
fn numbered(ss: Vec<Stmt>, goals: &mut Vec<Poly>) -> Vec<Stmt> {
    let mut out = Vec::with_capacity(ss.len());
    for s in ss {
        match s {
            Stmt::Check(ps, rule, _) => {
                for p in ps {
                    let n = goals.iter().position(|g| *g == p).unwrap_or_else(|| {
                        goals.push(p.clone());
                        goals.len() - 1
                    });
                    let row = Site {
                        line: n,
                        ordinal: 0,
                    };
                    out.push(Stmt::Check(vec![p], rule, vec![row]));
                }
            }
            Stmt::Block(b) => out.push(Stmt::Block(numbered(b, goals))),
            Stmt::Ite(c, a, b) => {
                out.push(Stmt::Ite(c, numbered(a, goals), numbered(b, goals)));
            }
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => out.push(Stmt::Loop {
                inv,
                quants,
                body: numbered(body, goals),
                line,
                heads,
                elems,
            }),
            s => out.push(s),
        }
    }
    out
}

/// Whether no row of `ss`, the model of `body`, gives a new length to a field
/// `shows` says the body leaves alone ([`Keep::Fields`]).
fn leaves_fields(
    body: &Body,
    slots: &Slots,
    shows: &Contracts,
    types: &Types,
    ss: &[Stmt],
) -> bool {
    let keeps = body.id.and_then(|f| shows.keeps.get(&f));
    (keeps.into_iter().flatten()).all(|k| {
        let (k, of, longer) = match *k {
            Keep::Fields(k, of) => (k, of, false),
            Keep::Longer(k, of) => (k, of, true),
            _ => return true,
        };
        let Some(p) = body.params.get(k) else {
            return false;
        };
        // Each name that writes through the parameter.
        let source = &body.names[p.index()].source;
        // Each return shows how the parameter's own move
        // ([`Arrays::keeps_shown`]).
        let names = (0..body.names.len()).filter(|n| {
            use vyrn_frontend::core::BorrowKind;
            match *n == p.index() {
                true => !longer,
                false => matches!(&body.names[*n].borrow_kind,
                    Some(BorrowKind::Param { of, .. }) if of == source),
            }
        });
        let lengths = |n: usize| field_lengths(slots, types, &body.names[n].ty, n, "", of);
        let Some(kept) = names.map(lengths).collect::<Option<Vec<_>>>() else {
            return false;
        };
        kept.iter().flatten().all(|x| !sets(ss, *x))
    })
}

/// Whether a row of `ss` sets slot `x`. One that moves the elements an array
/// of that number holds beside it sets no slot.
fn sets(ss: &[Stmt], x: usize) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Set(y, _) => *y == x,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => sets(b, x),
        Stmt::Ite(_, a, b) => sets(a, x) || sets(b, x),
        _ => false,
    })
}

/// The slots that hold the lengths of the fields `of` sets the bit of, in the
/// record of type `ty` name `x` holds under the flat prefix `part`; `None`
/// where one has none.
fn field_lengths(
    slots: &Slots,
    types: &Types,
    ty: &Type,
    x: usize,
    part: &str,
    of: u64,
) -> Option<Vec<usize>> {
    let fields = record_fields(ty, types)?;
    (0..u64::BITS as usize)
        .filter(|i| of >> i & 1 == 1)
        .map(|i| {
            let f = fields.get(i)?;
            slots.list_elem(&f.ty)?;
            let y = slots.field(x, &format!("{part}{}", f.name))?;
            (!slots.list(y)).then_some(y)
        })
        .collect()
}

/// The value of `e`, where it reads only literals, as arithmetic on them
/// computes it, before any wrapping.
fn constant(e: &Ex) -> Option<i128> {
    match e {
        Ex::Lit(c) => Some(*c),
        Ex::Op(Calc::Neg, xs) if xs.len() == 1 => constant(&xs[0])?.checked_neg(),
        Ex::Op(op @ (Calc::Add | Calc::Sub | Calc::Mul), xs) if xs.len() == 2 => {
            let (a, b) = (constant(&xs[0])?, constant(&xs[1])?);
            match *op {
                Calc::Add => a.checked_add(b),
                Calc::Sub => a.checked_sub(b),
                _ => a.checked_mul(b),
            }
        }
        _ => None,
    }
}

/// The model `row` of a check a build runs: what it checks holds past it, in
/// each branch of the model's own test.
fn assumed_past(row: Stmt) -> Stmt {
    let each = |b: Vec<Stmt>| b.into_iter().map(assumed_past).collect();
    match row {
        Stmt::Check(ps, ..) => Stmt::Assume(ps, Vec::new()),
        Stmt::Block(b) => Stmt::Block(each(b)),
        Stmt::Ite(c, a, b) => Stmt::Ite(c, each(a), each(b)),
        row => row,
    }
}

/// `ss` with each check but an invariant's assumed, each trap a run's end,
/// and no loop's own invariant: what is left shows the invariants alone.
fn only_obligations(ss: Vec<Stmt>) -> Vec<Stmt> {
    (ss.into_iter())
        .map(|s| match s {
            Stmt::Check(ps, Raises::Where, at) => Stmt::Check(ps, Raises::Where, at),
            Stmt::Check(ps, ..) => Stmt::Assume(ps, Vec::new()),
            Stmt::Trap => Stmt::Assume(vec![Poly::constant(-1)], Vec::new()),
            // A wrapping write is any value of its window: no goal asks
            // that what it wraps lies in `Int64`. An array's length never
            // wraps ([`Arrays::bounded`]).
            Stmt::Set(x, Ex::Fit(lo, m, e)) if !matches!(*e, Ex::Call(OPAQUE, ..) | Ex::Len(_)) => {
                Stmt::Set(
                    x,
                    Ex::Fit(lo, m, Box::new(Ex::Call(OPAQUE, Vec::new(), Vec::new()))),
                )
            }
            Stmt::Block(b) => Stmt::Block(only_obligations(b)),
            Stmt::Ite(c, a, b) => Stmt::Ite(c, only_obligations(a), only_obligations(b)),
            Stmt::Loop {
                body,
                line,
                heads,
                elems,
                ..
            } => Stmt::Loop {
                inv: Vec::new(),
                quants: Vec::new(),
                body: only_obligations(body),
                line,
                heads,
                elems,
            },
            s => s,
        })
        .collect()
}

/// The units a variable of a [`Poly`] reads: a local, or an array atom's
/// array and the local that may be its index.
fn var_units(v: usize, out: &mut std::collections::BTreeSet<Unit>) {
    if v < ATOMS {
        out.insert(Unit::Name(v));
        return;
    }
    let (q, r) = ((v - ATOMS) / 3, (v - ATOMS) % 3);
    // An element atom reads its array's elements and its index, a local; a
    // length reads only the length.
    match r != 0 || q % WIDE != 0 {
        true => {
            out.insert(Unit::Elems(q / WIDE));
            out.insert(Unit::Name(q % WIDE));
        }
        false => {
            out.insert(Unit::Name(q / WIDE));
        }
    }
}

/// Atom `c` with each slot it reads as `f` gives it; `None` past `usize`.
fn atom_moved(c: usize, f: &dyn Fn(usize) -> usize) -> Option<usize> {
    if let Some((k, x, y)) = rel_parts(c) {
        return rel_at(k, atom_moved(x, f)?, atom_moved(y, f)?);
    }
    match atomic(c) {
        Atomic::Local(x) => Some(f(x)),
        Atomic::Read { a, r: 1, j } => code(f(a), f(j), 1),
        Atomic::Read { a, r, j } => code(f(a), j, r),
    }
}

impl Poly {
    fn moved(&self, f: &dyn Fn(usize) -> usize) -> Option<Poly> {
        for c in self.ts.keys().flatten() {
            atom_moved(*c, f)?;
        }
        self.rename(|c| atom_moved(c, f).unwrap_or(c))
    }
}

impl Quant {
    /// `self` with each slot as `f` gives it.
    pub fn moved(&self, f: &dyn Fn(usize) -> usize) -> Option<Quant> {
        let each = |ps: &[Poly]| ps.iter().map(|p| p.moved(f)).collect::<Option<_>>();
        let k = match self.k {
            Quant::NONE => Quant::NONE,
            k => f(k),
        };
        let inner = self.inner.iter().map(|(j, p)| Some((f(*j), p.moved(f)?)));
        Some(Quant {
            any: self.any,
            k,
            lo: self.lo.moved(f)?,
            hi: self.hi.moved(f)?,
            inner: inner.collect::<Option<_>>()?,
            body: each(&self.body)?,
            guard: each(&self.guard)?,
        })
    }
}

fn ex_moved(e: &Ex, f: &dyn Fn(usize) -> usize) -> Ex {
    let sub = |e: &Ex| Box::new(ex_moved(e, f));
    let each = |xs: &[usize]| xs.iter().map(|x| f(*x)).collect();
    match e {
        Ex::Var(x) => Ex::Var(f(*x)),
        Ex::Lit(i) => Ex::Lit(*i),
        Ex::Len(a) => Ex::Len(f(*a)),
        Ex::Get(a, i) => Ex::Get(f(*a), sub(i)),
        Ex::Div(a, d) => Ex::Div(sub(a), *d),
        Ex::Fit(lo, m, a) => Ex::Fit(*lo, *m, sub(a)),
        Ex::Rel(k, a, b) => Ex::Rel(*k, sub(a), sub(b)),
        Ex::Call(k, arrays, words) => Ex::Call(*k, each(arrays), each(words)),
        Ex::Op(c, xs) => Ex::Op(*c, xs.iter().map(|x| ex_moved(x, f)).collect()),
    }
}

/// `ps` with each slot as `f` gives it; `None` where an atom is past `usize`.
pub fn polys_moved(ps: &[Poly], f: &dyn Fn(usize) -> usize) -> Option<Vec<Poly>> {
    ps.iter().map(|p| p.moved(f)).collect()
}

/// `qs` with each slot as `f` gives it.
pub fn quants_moved(qs: &[Quant], f: &dyn Fn(usize) -> usize) -> Option<Vec<Quant>> {
    qs.iter().map(|q| q.moved(f)).collect()
}

/// `ss` with each slot as `f` gives it. `f` meets every slot `ss` names.
pub fn moved(ss: &[Stmt], f: &dyn Fn(usize) -> usize) -> Option<Vec<Stmt>> {
    let one = |s: &Stmt| {
        Some(match s {
            Stmt::Set(x, e) => Stmt::Set(f(*x), ex_moved(e, f)),
            Stmt::Ite(c, a, b) => Stmt::Ite(ex_moved(c, f), moved(a, f)?, moved(b, f)?),
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv: polys_moved(inv, f)?,
                quants: quants_moved(quants, f)?,
                body: moved(body, f)?,
                line: *line,
                heads: polys_moved(heads, f)?,
                elems: quants_moved(elems, f)?,
            },
            Stmt::Block(b) => Stmt::Block(moved(b, f)?),
            Stmt::Ret(e) => Stmt::Ret(ex_moved(e, f)),
            Stmt::Check(ps, r, at) => Stmt::Check(polys_moved(ps, f)?, r.clone(), at.clone()),
            Stmt::Store(a, i, v) => Stmt::Store(f(*a), ex_moved(i, f), ex_moved(v, f)),
            Stmt::Push(a, v) => Stmt::Push(f(*a), ex_moved(v, f)),
            Stmt::Pop(a) => Stmt::Pop(f(*a)),
            Stmt::Forget(a) => Stmt::Forget(f(*a)),
            Stmt::Assume(ps, qs) => Stmt::Assume(polys_moved(ps, f)?, quants_moved(qs, f)?),
            Stmt::Brk | Stmt::Cont | Stmt::Trap => s.clone(),
        })
    };
    ss.iter().map(one).collect()
}

/// What a slice ([`sliced`]) needs or cuts: a local or an array's length,
/// by its slot, or the elements of an array, apart from its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Unit {
    Name(usize),
    Elems(usize),
}

fn poly_units(p: &Poly, out: &mut std::collections::BTreeSet<Unit>) {
    for m in p.ts.keys() {
        for v in m {
            var_units(*v, out);
        }
    }
}

/// The units `q` reads, but for the locals it binds.
fn quant_units(q: &Quant) -> std::collections::BTreeSet<Unit> {
    let mut out = std::collections::BTreeSet::new();
    let inner = q.inner.iter().map(|(_, p)| p);
    for p in [&q.lo, &q.hi]
        .into_iter()
        .chain(inner)
        .chain(&q.body)
        .chain(&q.guard)
    {
        poly_units(p, &mut out);
    }
    out.remove(&Unit::Name(q.k));
    for (j, _) in &q.inner {
        out.remove(&Unit::Name(*j));
    }
    out
}

fn ex_units(e: &Ex, out: &mut std::collections::BTreeSet<Unit>) {
    match e {
        Ex::Var(x) | Ex::Len(x) => {
            out.insert(Unit::Name(*x));
        }
        Ex::Lit(_) => {}
        Ex::Get(a, i) => {
            out.insert(Unit::Elems(*a));
            ex_units(i, out);
        }
        Ex::Div(a, _) | Ex::Fit(_, _, a) => ex_units(a, out),
        Ex::Rel(_, a, b) => {
            ex_units(a, out);
            ex_units(b, out);
        }
        Ex::Call(_, arrays, words) => out.extend(
            arrays
                .iter()
                .flat_map(|a| [Unit::Name(*a), Unit::Elems(*a)])
                .chain(words.iter().map(|w| Unit::Name(*w))),
        ),
        Ex::Op(_, xs) => xs.iter().for_each(|x| ex_units(x, out)),
    }
}

/// The unit each write of `s` changes.
fn writes(s: &Stmt, out: &mut std::collections::BTreeSet<Unit>) {
    match s {
        Stmt::Set(x, _) => {
            out.insert(Unit::Name(*x));
        }
        Stmt::Store(a, ..) => {
            out.insert(Unit::Elems(*a));
        }
        Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a) => {
            out.extend([Unit::Name(*a), Unit::Elems(*a)])
        }
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => b.iter().for_each(|s| writes(s, out)),
        Stmt::Ite(_, a, b) => a.iter().chain(b).for_each(|s| writes(s, out)),
        _ => {}
    }
}

/// `ss` without its sets of the slots `kept`.
fn leave(ss: &mut Vec<Stmt>, kept: &[usize]) {
    ss.retain_mut(|s| match s {
        Stmt::Set(x, _) => !kept.contains(x),
        Stmt::Block(b) => {
            leave(b, kept);
            true
        }
        _ => true,
    });
}

/// Whether `ss` shows a goal of [`sliced`]'s: an invariant's, or where
/// `all`, any check or return.
fn shows(ss: &[Stmt], all: bool) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(_, Raises::Where, _) => true,
        Stmt::Check(..) | Stmt::Ret(_) => all,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => shows(b, all),
        Stmt::Ite(_, a, b) => shows(a, all) || shows(b, all),
        _ => false,
    })
}

/// Whether `a` and `b` state the same, whichever check rows state it.
fn alike(a: &[Stmt], b: &[Stmt]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Stmt::Check(p, r, _), Stmt::Check(q, t, _)) => p == q && r == t,
            (Stmt::Block(a), Stmt::Block(b)) => alike(a, b),
            (Stmt::Ite(c, a, b), Stmt::Ite(d, x, y)) => c == d && alike(a, x) && alike(b, y),
            _ => a == b,
        })
}

/// Makes each check of `a` one of the rows of its like in `b` too.
fn join_rows(a: &mut [Stmt], b: Vec<Stmt>) {
    for (a, b) in a.iter_mut().zip(b) {
        match (a, b) {
            (Stmt::Check(_, _, at), Stmt::Check(_, _, more)) => {
                for row in more {
                    if !at.contains(&row) {
                        at.push(row);
                    }
                }
            }
            (Stmt::Block(a), Stmt::Block(b)) => join_rows(a, b),
            (Stmt::Ite(_, a, b), Stmt::Ite(_, x, y)) => {
                join_rows(a, x);
                join_rows(b, y);
            }
            _ => {}
        }
    }
}

/// Whether a run of `ss` may leave it other than at its end: a return, a
/// break or a continue, or an assumption no run passes.
fn leaves(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Ret(_) | Stmt::Brk | Stmt::Cont | Stmt::Trap => true,
        Stmt::Assume(ps, _) => ps.iter().any(|p| p.ts.is_empty() && p.c < 0),
        Stmt::Block(b) => leaves(b),
        Stmt::Ite(_, a, b) => leaves(a) || leaves(b),
        _ => false,
    })
}

/// `ss` cut to what its goals read: the units the goals read, and each unit
/// a write into a needed unit reads, and the condition of a branch that
/// writes one, leaves the rows or shows a goal. A goal is an invariant's
/// where `all` is false, and every check, return and loop invariant where
/// it is true. A write into any other unit goes, and a branch on any other
/// condition branches on any value: both hold of every run of `ss`, so a
/// goal shown of the cut rows holds of `ss`. The test slot an oracle's
/// value passes through stays a unit like any other, so two oracles never
/// read one value.
fn sliced(ss: Vec<Stmt>, test: usize, all: bool) -> Vec<Stmt> {
    use std::collections::BTreeSet;
    type Defs = std::collections::HashMap<Unit, BTreeSet<Unit>>;
    // What each name is set from, over every row that sets it: the value's
    // units and those of each test the row runs under.
    fn defs(ss: &[Stmt], under: &BTreeSet<Unit>, out: &mut Defs) {
        for s in ss {
            match s {
                Stmt::Set(x, e) => {
                    let to = out.entry(Unit::Name(*x)).or_default();
                    ex_units(e, to);
                    to.extend(under);
                }
                Stmt::Ite(c, a, b) => {
                    let mut under = under.clone();
                    ex_units(c, &mut under);
                    defs(a, &under, out);
                    defs(b, &under, out);
                }
                Stmt::Loop { body: b, .. } | Stmt::Block(b) => defs(b, under, out),
                _ => {}
            }
        }
    }
    fn grow(ss: &[Stmt], need: &mut BTreeSet<Unit>, all: bool, defs: &Defs) {
        for s in ss {
            match s {
                Stmt::Check(ps, Raises::Where, _) => ps.iter().for_each(|p| poly_units(p, need)),
                Stmt::Check(ps, ..) if all => ps.iter().for_each(|p| poly_units(p, need)),
                Stmt::Ret(e) if all => ex_units(e, need),
                // An assumption that ties a needed unit to others needs them,
                // and one of an array's elements where they are needed.
                Stmt::Assume(ps, qs) => {
                    for q in qs {
                        let u = quant_units(q);
                        let elems = |x: &Unit| matches!(x, Unit::Elems(_));
                        // A fact that binds nothing says something of what
                        // it concludes on, once its premises are known.
                        let mut says = BTreeSet::new();
                        if q.k == Quant::NONE {
                            q.body.iter().for_each(|p| poly_units(p, &mut says));
                        }
                        let read = |x: &Unit| need.contains(x);
                        if u.iter().any(|x| elems(x) && read(x)) || says.iter().any(read) {
                            need.extend(u);
                        }
                    }
                    for p in ps {
                        let mut u = BTreeSet::new();
                        poly_units(p, &mut u);
                        if u.iter().any(|x| need.contains(x)) {
                            need.extend(u);
                        }
                    }
                }
                Stmt::Set(x, e) if need.contains(&Unit::Name(*x)) => ex_units(e, need),
                Stmt::Store(a, i, v) if need.contains(&Unit::Elems(*a)) => {
                    ex_units(i, need);
                    ex_units(v, need);
                }
                Stmt::Push(a, v) if need.contains(&Unit::Elems(*a)) => ex_units(v, need),
                Stmt::Ite(c, a, b) => {
                    // A branch that leaves the rows decides what runs after.
                    // Otherwise the test matters only where a branch writes a
                    // needed unit or shows a goal, and the test reads, through
                    // what sets it, a unit a goal needs: one that reads none
                    // may pick either branch, which every run of the rows
                    // still is.
                    let mut read = BTreeSet::new();
                    ex_units(c, &mut read);
                    let mut todo: Vec<Unit> = read.iter().copied().collect();
                    while let Some(x) = todo.pop() {
                        for y in defs.get(&x).into_iter().flatten() {
                            if read.insert(*y) {
                                todo.push(*y);
                            }
                        }
                    }
                    let mut w = BTreeSet::new();
                    a.iter().chain(b).for_each(|s| writes(s, &mut w));
                    let matters =
                        w.iter().any(|u| need.contains(u)) || shows(a, all) || shows(b, all);
                    // What a branch assumes of a needed unit is known only
                    // where its test holds.
                    let known = a.iter().chain(b).any(|s| match s {
                        Stmt::Assume(ps, _) => ps.iter().any(|p| {
                            let mut u = BTreeSet::new();
                            poly_units(p, &mut u);
                            u.iter().any(|x| need.contains(x))
                        }),
                        _ => false,
                    });
                    if leaves(a)
                        || leaves(b)
                        || known
                        || (matters && read.iter().any(|u| need.contains(u)))
                    {
                        ex_units(c, need);
                    }
                    grow(a, need, all, defs);
                    grow(b, need, all, defs);
                }
                Stmt::Loop { inv, body, .. } => {
                    // That a length lies in its range is true of any array, so
                    // only what reads the array needs it.
                    if all {
                        inv.iter()
                            .filter(|p| !p.of_a_length())
                            .for_each(|p| poly_units(p, need));
                    }
                    grow(body, need, all, defs);
                }
                Stmt::Block(b) => grow(b, need, all, defs),
                _ => {}
            }
        }
    }
    fn cut(ss: Vec<Stmt>, need: &BTreeSet<Unit>, test: usize) -> Vec<Stmt> {
        let keep = |p: &Poly| {
            let mut u = BTreeSet::new();
            poly_units(p, &mut u);
            u.iter().all(|x| need.contains(x))
        };
        let keep_each = |q: &Quant| quant_units(q).is_subset(need);
        let mut out = Vec::with_capacity(ss.len());
        for s in ss {
            match s {
                Stmt::Set(x, _) if !need.contains(&Unit::Name(x)) => {}
                Stmt::Store(a, ..) if !need.contains(&Unit::Elems(a)) => {}
                Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Forget(a)
                    if !need.contains(&Unit::Name(a)) && !need.contains(&Unit::Elems(a)) => {}
                Stmt::Assume(ps, qs) => {
                    let ps: Vec<Poly> = ps.into_iter().filter(keep).collect();
                    let qs: Vec<Quant> = qs.into_iter().filter(keep_each).collect();
                    if !ps.is_empty() || !qs.is_empty() {
                        out.push(Stmt::Assume(ps, qs));
                    }
                }
                Stmt::Ite(c, a, b) => {
                    let (mut a, b) = (cut(a, need, test), cut(b, need, test));
                    // Two branches that state the same are one, whichever rows
                    // state it.
                    if alike(&a, &b) {
                        join_rows(&mut a, b);
                        out.extend(a);
                        continue;
                    }
                    let mut u = BTreeSet::new();
                    ex_units(&c, &mut u);
                    match u.iter().all(|x| need.contains(x)) {
                        true => out.push(Stmt::Ite(c, a, b)),
                        false => out.push(Stmt::Block(vec![
                            Stmt::Set(test, any(Some((0, 2)))),
                            Stmt::Ite(Ex::Var(test), a, b),
                        ])),
                    }
                }
                Stmt::Block(b) => out.extend(cut(b, need, test)),
                Stmt::Loop {
                    inv,
                    quants,
                    body,
                    line,
                    heads,
                    elems,
                } => out.push(Stmt::Loop {
                    inv: inv
                        .into_iter()
                        .filter(|p| !p.of_a_length() || keep(p))
                        .collect(),
                    quants,
                    body: cut(body, need, test),
                    line,
                    heads: heads.into_iter().filter(keep).collect(),
                    elems: elems.into_iter().filter(keep_each).collect(),
                }),
                s => out.push(s),
            }
        }
        out
    }
    // A quantified invariant reads more than its polynomials say.
    if all && any_quant(&ss) {
        return ss;
    }
    let mut sets = Defs::new();
    defs(&ss, &BTreeSet::new(), &mut sets);
    let mut need = BTreeSet::new();
    loop {
        let before = need.len();
        grow(&ss, &mut need, all, &sets);
        if need.len() == before {
            break;
        }
    }
    cut(ss, &need, test)
}

/// `f` of what each loop of `ss` may keep of each element of an array.
fn each_loop(ss: &mut [Stmt], f: &mut impl FnMut(&mut Vec<Quant>)) {
    for s in ss {
        match s {
            Stmt::Loop { body, elems, .. } => {
                f(elems);
                each_loop(body, f);
            }
            Stmt::Block(b) => each_loop(b, f),
            Stmt::Ite(_, a, b) => {
                each_loop(a, f);
                each_loop(b, f);
            }
            _ => {}
        }
    }
}

/// Whether a loop of `ss` keeps a quantified invariant.
fn any_quant(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Loop { quants, body, .. } => !quants.is_empty() || any_quant(body),
        Stmt::Block(b) => any_quant(b),
        Stmt::Ite(_, a, b) => any_quant(a) || any_quant(b),
        _ => false,
    })
}

fn any_obligation(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match s {
        Stmt::Check(_, Raises::Where, _) => true,
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => any_obligation(b),
        Stmt::Ite(_, a, b) => any_obligation(a) || any_obligation(b),
        _ => false,
    })
}

/// A part of an [`Invariant`]: a field's value, its length or each of its
/// elements, by the field's name, or the constant one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Val(String),
    Len(String),
    Elem(String),
    One,
}

/// `sum(k * part) >= 0` over the fields of one record value.
pub type Invariant = Vec<(Part, i64)>;

/// What a body keeps of its parameter of that number, an integer array it
/// takes by `modify`, or whose elements it answers, or a record it takes by
/// `modify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Every element it leaves lies between two the array held at entry.
    Elems(usize),
    /// The length never falls.
    Grows(usize),
    /// The length never rises.
    Shrinks(usize),
    /// Every element of the result lies between two the array held at entry.
    Result(usize),
    /// The length of each field whose bit is set, by the field's place in the
    /// record's declaration, a string or an array.
    Fields(usize, u64),
    /// The length of none of those fields falls.
    Longer(usize, u64),
}

impl Keep {
    /// The number of the parameter.
    pub fn param(self) -> usize {
        let (Keep::Elems(k)
        | Keep::Grows(k)
        | Keep::Shrinks(k)
        | Keep::Result(k)
        | Keep::Fields(k, _)
        | Keep::Longer(k, _)) = self;
        k
    }
}

/// The slots an array's least and greatest element and its length take, for
/// what a body keeps of a parameter ([`Keep`]).
#[derive(Clone, Copy)]
struct Marks {
    least: usize,
    most: usize,
    length: usize,
}

/// The most parameters [`Marks`] are kept for.
const MARKED: usize = 7;

/// The most `old(..)` operands of a callee's clause a whole-body proof keeps,
/// and past them the most fields of [`Keep::Longer`] it marks, of the body's
/// own parameters and of a call's arguments. The slots are the ghosts' that
/// [`Marks`] leave.
const OLDS: usize = 8;
const LONGER: usize = 5;

/// What whole-body proofs assume of a program and every body shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contracts {
    /// The invariants each record declaration keeps, a generic one's at any
    /// type arguments, by its name: every value of it a run meets holds
    /// each, but a record a body writes field by field, between its writes.
    pub of: BTreeMap<String, Vec<Invariant>>,
    /// The facts each body assumes where it starts, over the values
    /// and lengths of its parameters and of their fields, a parameter `k`
    /// named `Name(k + 1)`: every call of it shows them of its arguments.
    pub pre: HashMap<FnId, Vec<crate::facts::Lin>>,
    /// What each body shows where it returns, over the values and
    /// lengths of its result, of its parameters and of the parameters'
    /// fields, the result named `Name(0)`: the
    /// facts of every return, and those of every return of a value at
    /// least zero. A call outside the body's recursion assumes them.
    pub post: HashMap<FnId, (Vec<crate::facts::Lin>, Vec<crate::facts::Lin>)>,
    /// What each body keeps of the integer arrays it takes by `modify`, over
    /// any elements they held at entry: a call outside the body's recursion
    /// assumes it of its arguments.
    pub keeps: HashMap<FnId, Vec<Keep>>,
    /// Each body and the number of a parameter it owns whose length a fact of
    /// its `post` names as it was at entry ([`steady`]). At a return the array
    /// may be gone, so any other owned parameter says nothing to a call.
    pub steady: HashSet<(FnId, usize)>,
    /// Each body's recursion: bodies of one group reach each other by calls.
    /// A call within a group assumes no `post`, so none is read circularly.
    pub group: HashMap<FnId, usize>,
    /// The instances of each generic function: a call of one reads the
    /// contracts of the instance it runs.
    pub instances: std::sync::Arc<crate::elide::Instances>,
    /// The type of each parameter of a body whose facts name a parameter's
    /// field: a field's place means the same field only in an argument of
    /// the same type.
    pub params: std::sync::Arc<HashMap<FnId, Vec<Type>>>,
    /// The declared result clause of each body that has one: it checks or
    /// proves the clause before each return, so every call assumes it.
    pub states: std::sync::Arc<HashMap<FnId, Ensures>>,
    /// Each declaration whose invariants a body failed to show, by the
    /// first such body: what `vyrn why` names.
    pub broken: BTreeMap<String, FnId>,
    /// Each body whose entry facts a caller failed to show, by that caller.
    pub broken_pre: HashMap<FnId, FnId>,
    /// Each body whose `post` its own returns failed to show.
    pub broken_post: HashSet<FnId>,
}

impl Contracts {
    /// The row whose body call row `rhs` runs ([`crate::elide::runs`]).
    pub(crate) fn runs(&self, rhs: &Rhs) -> Option<FnId> {
        crate::elide::runs(&self.instances, rhs)
    }

    /// Whether no record declaration keeps an invariant.
    pub fn is_empty(&self) -> bool {
        self.of.values().all(Vec::is_empty)
    }
}

/// The numbers of the parameters of `body` it owns and names the length of in
/// a fact of `post`, and whose array no row grows, shrinks or hands to a call
/// that may: the facts of its length may hold of the one at entry, which
/// each return then shows ([`Arrays::post_shown`]).
pub fn steady(body: &Body, post: &[crate::facts::Lin]) -> Vec<usize> {
    use crate::facts::Term;
    let holds = |p: Name| {
        let mut of = HashSet::from([p]);
        rows(&body.stmts).all(|(s, _)| {
            let named = |a: &Arg| match a {
                Arg::Val(Val::Name(n)) => Some(*n),
                Arg::Place(p) => p.root(),
                Arg::Val(Val::Lit(_)) => None,
            };
            if let St::Let(n, Rhs::Val(Val::Name(m)) | Rhs::Read(Place::Name(m))) = s {
                if of.contains(m) {
                    of.insert(*n);
                }
            }
            let (St::Let(_, Rhs::Call { callee, args, .. })
            | St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            }) = s
            else {
                return true;
            };
            !(args.iter()).any(|(a, cap)| {
                (*cap == vyrn_frontend::ast::Capability::Modify || pushes(callee) || pops(callee))
                    && named(a).is_some_and(|n| of.contains(&n))
            })
        })
    };
    (body.params.iter().take(MARKED).enumerate())
        .filter(|(_, p)| {
            let info = &body.names[p.index()];
            info.releases && !info.is_modify_param()
        })
        .filter(|(k, _)| {
            (post.iter().flat_map(|f| &f.terms))
                .any(|(t, _)| matches!(t, Term::Len(n) if n.index() == k + 1))
        })
        .filter(|(_, p)| holds(**p))
        .map(|(k, _)| k)
        .collect()
}

/// What a model takes of the record [`Contracts`]: it assumes each where a
/// record comes from elsewhere (a parameter, a call's result, an element),
/// and where `oblige`, it shows each where a record a body holds goes
/// elsewhere (an argument, a stored, pushed or returned value, a parameter
/// at a return), with every other check assumed: what [`obligations`]
/// reads.
#[derive(Clone, Copy)]
pub struct Contract<'a> {
    pub contracts: &'a Contracts,
    /// Those of `contracts` a body with `oblige` set shows.
    pub shows: &'a Contracts,
    pub types: &'a Types,
    pub oblige: bool,
}

/// The record declarations of a name of type `ty`, each with the prefix its
/// fields' flat names take ([`flat`]): the record's own, and each record
/// field's, by the field's name and a dot.
fn record_decls(ty: &Type, types: &Types, prefix: &str, out: &mut Vec<(String, String)>) {
    let (Type::Named(d) | Type::App(vyrn_frontend::ast::Head::Decl(d), _)) = ty else {
        return;
    };
    let Some(fs) = record_fields(ty, types).filter(|_| out.len() <= WIDE) else {
        return;
    };
    out.push((prefix.to_string(), d.to_string()));
    for f in &fs {
        record_decls(&f.ty, types, &format!("{prefix}{}.", f.name), out);
    }
}

/// The flat prefix ([`flat`]) of what field place `p` of a name holds;
/// `None` for any other place.
fn field_path(p: &Place) -> Option<String> {
    match p {
        Place::Name(_) => Some(String::new()),
        Place::Field(b, f) => Some(format!("{}{f}.", field_path(b)?)),
        _ => None,
    }
}

/// That each array `ss` pushes to is no longer than [`LENGTHS`], those in its
/// loops too where `within`.
fn grown(ss: &[Stmt], within: bool) -> Vec<Poly> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Push(a, _) => out.extend(len_at(*a).map(|n| Poly::var(n, -1).shift(LENGTHS))),
            Stmt::Block(b) => out.extend(grown(b, within)),
            Stmt::Ite(_, a, b) if within => {
                out.extend([grown(a, within), grown(b, within)].concat())
            }
            Stmt::Loop { body, .. } if within => out.extend(grown(body, within)),
            _ => {}
        }
    }
    let mut kept: Vec<Poly> = Vec::new();
    out.retain(|p| {
        !kept.contains(p) && {
            kept.push(p.clone());
            true
        }
    });
    out
}

/// `len a = x`, as pairs `0 <= p`: array `a` has as many elements as slot
/// `x` says.
fn tied(a: usize, x: usize) -> Vec<Poly> {
    let Some(len) = len_at(a) else {
        return Vec::new();
    };
    let d = Poly::var(len, 1).plus(&Poly::var(x, 1), -1);
    vec![d.scale(-1), d]
}

/// The field slots of `body`'s records whose elements an invariant of `c`
/// bounds.
fn bounded_fields(body: &Body, slots: &Slots, c: &Contract) -> Vec<usize> {
    let mut out = Vec::new();
    for (x, info) in body.names.iter().enumerate() {
        if !slots.record(x) {
            continue;
        }
        let mut decls = Vec::new();
        record_decls(&info.ty, c.types, "", &mut decls);
        for (prefix, d) in decls {
            let both = [c.contracts, c.shows].map(|k| k.of.get(&d));
            for (part, _) in both.into_iter().flatten().flatten().flatten() {
                let Part::Elem(f) = part else { continue };
                let name = format!("{prefix}{f}");
                let of = slots.fields(x).find(|(_, g)| g.name == name);
                let held = |g: &Field| slots.list_elem(&g.ty).is_some_and(|t| bounds(t).is_some());
                match of {
                    Some((y, g)) if held(g) && !out.contains(&y) => out.push(y),
                    _ => {}
                }
            }
        }
    }
    out
}

/// For each name of `body`, whether a value it holds, or an element of its
/// array, may come to index an array, be compared with one that does, be an
/// argument, or be what a contract bounds, a record's where `fields`: the elements of any other array show
/// nothing.
fn needed(body: &Body, c: &Contract, fields: bool) -> Vec<bool> {
    use crate::facts::{Lin, Term};
    let of = c.contracts;
    // Whether a fact of `fs` is over the value of interface name `k`.
    let values = |fs: Option<&Vec<Lin>>, k: usize| {
        (fs.into_iter().flatten().flat_map(|f| &f.terms))
            .any(|(t, _)| matches!(t, Term::Val(n) if n.index() == k))
    };
    let mut need = vec![false; body.names.len()];
    let set = |v: &Val, need: &mut Vec<bool>| match v {
        Val::Name(n) => !std::mem::replace(&mut need[n.index()], true),
        Val::Lit(_) => false,
    };
    fn indexes(p: &Place, f: &mut dyn FnMut(&Val)) {
        match p {
            Place::Elem(q, i) => {
                f(i);
                indexes(q, f);
            }
            Place::Field(q, _) | Place::Key(q, _) => indexes(q, f),
            _ => {}
        }
    }
    let named = |a: &Arg| match a {
        Arg::Val(v) => Some(v.clone()),
        Arg::Place(p) => p.root().map(Val::Name),
    };
    let keeps = body.id.and_then(|f| of.keeps.get(&f));
    let elems = |k: &&Keep| !matches!(k, Keep::Fields(..) | Keep::Longer(..));
    for k in keeps.into_iter().flatten().filter(elems) {
        let p = body.params.get(k.param());
        need[p.map_or(0, |p| p.index())] |= p.is_some();
    }
    let answers = (body.id).is_some_and(|f| values(of.post.get(&f).map(|(all, _)| all), 0))
        || (keeps.into_iter().flatten()).any(|k| matches!(k, Keep::Result(_)));
    for (s, _) in rows(&body.stmts) {
        let rhs = match s {
            St::Let(_, rhs) | St::Do { rhs, .. } => rhs,
            St::Store { place, value, .. } => {
                indexes(place, &mut |v| _ = set(v, &mut need));
                if fields && matches!(place, Place::Field(..)) {
                    set(value, &mut need);
                }
                continue;
            }
            St::Return { value: Some(v), .. } if answers => {
                set(v, &mut need);
                continue;
            }
            _ => continue,
        };
        match rhs {
            Rhs::Read(p) | Rhs::Take(p) => indexes(p, &mut |v| _ = set(v, &mut need)),
            Rhs::Call { args, .. } => {
                let g = of.runs(rhs);
                for (k, (a, _)) in args.iter().enumerate() {
                    if g.is_some_and(|g| values(of.pre.get(&g), k + 1)) {
                        named(a).map(|v| set(&v, &mut need));
                    }
                }
            }
            Rhs::Make(Ctor::Record(..), vs) if fields => {
                for v in vs {
                    set(v, &mut need);
                }
            }
            _ => {}
        }
    }
    // What a needed name takes its value from is needed.
    let mut more = true;
    while std::mem::take(&mut more) {
        for (s, _) in rows(&body.stmts) {
            match s {
                St::Let(n, _) if need[n.index()] => {
                    s.operands(&mut |v, _| more |= set(v, &mut need));
                }
                St::Store { place, value, .. } if place.root().is_some_and(|n| need[n.index()]) => {
                    more |= set(value, &mut need);
                }
                _ => {}
            }
            // What a needed value is compared with bounds it.
            if let St::Let(_, Rhs::Prim(Op::Bin(op), vs, _)) = s {
                let orders = matches!(op, BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq);
                let of = |v: &Val| matches!(v, Val::Name(n) if need[n.index()]);
                if orders && vs.iter().any(of) {
                    for v in vs {
                        more |= set(v, &mut need);
                    }
                }
            }
            // An argument a call writes takes what the others hold.
            if let St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } = s
            {
                let writes = (args.iter())
                    .filter(|(_, cap)| *cap == vyrn_frontend::ast::Capability::Modify)
                    .filter_map(|(a, _)| named(a))
                    .any(|v| matches!(v, Val::Name(n) if need[n.index()]));
                for v in args.iter().filter(|_| writes).filter_map(|(a, _)| named(a)) {
                    more |= set(&v, &mut need);
                }
            }
        }
    }
    need
}

/// Those of the field slots `ys` that hold one array through the whole body:
/// each store into the field puts back the array the body took from it,
/// grown or not, and none replaces a record around it.
fn put_back(body: &Body, slots: &Slots, ys: &[usize]) -> Vec<usize> {
    let slot = |p: &Place| {
        let Place::Field(q, f) = p else { return None };
        let (n, prefix) = path(q)?;
        slots.field(n.index(), &format!("{prefix}{f}"))
    };
    let mut from: Vec<Option<usize>> = vec![None; body.names.len()];
    let mut out = ys.to_vec();
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Let(n, rhs) => {
                from[n.index()] = match rhs {
                    Rhs::Take(p) => slot(p),
                    Rhs::Val(Val::Name(m)) | Rhs::Read(Place::Name(m)) => from[m.index()],
                    Rhs::Call { callee, args, .. } if grows(callee) => match args.first() {
                        Some((Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)) => {
                            from[m.index()]
                        }
                        _ => None,
                    },
                    _ => None,
                }
            }
            St::Store { place, value, .. } => {
                let same = |y: usize| {
                    slot(place) == Some(y)
                        && matches!(value, Val::Name(m) if from[m.index()] == Some(y))
                };
                let Some((n, prefix)) = path(place) else {
                    continue;
                };
                let under = |y: usize| {
                    (slots.fields(n.index())).any(|(x, f)| {
                        x == y && (f.name.starts_with(&prefix) || slot(place) == Some(y))
                    })
                };
                out.retain(|y| !under(*y) || same(*y));
            }
            _ => {}
        }
    }
    out
}

/// Whether a row of `body` may leave each name's record other than as it
/// arrived, where [`Arrays::assumed`] gave it its invariants: a row writes
/// into it, takes a part of it, or passes a part of it to a call that
/// modifies it, or a row binds it other than to a call's result, a payload
/// or a record no name holds. A name no row leaves so holds its invariants from
/// where it arrives on, so it shows them nowhere.
fn dirty(body: &Body) -> Vec<bool> {
    let mut out = vec![false; body.names.len()];
    let mut mark = |p: &Place| {
        if let Some(n) = p.root() {
            out[n.index()] = true;
        }
    };
    let mut bound = Vec::new();
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Store { place, .. } => mark(place),
            St::Let(n, rhs) => match rhs {
                Rhs::Take(p) => {
                    mark(p);
                    // What it takes out of a name may be broken.
                    if !Arrays::held_elsewhere(p) {
                        bound.push(*n);
                    }
                }
                Rhs::Call { .. } => {}
                Rhs::Read(p) if Arrays::held_elsewhere(p) => {}
                _ => bound.push(*n),
            },
            _ => {}
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if let (
                    Arg::Place(p),
                    vyrn_frontend::ast::Capability::Modify
                    | vyrn_frontend::ast::Capability::Consume,
                ) = (a, cap)
                {
                    if !matches!(p, Place::Name(_)) {
                        mark(p);
                    }
                }
            }
        }
    }
    for n in bound {
        out[n.index()] = true;
    }
    out
}

/// The name `rhs` converts to the type of `n`, where that type holds every
/// value of the name's own.
fn widened(body: &Body, n: Name, rhs: &Rhs) -> Option<Name> {
    let of = |n: Name| bounds(&body.names[n.index()].ty);
    let Rhs::Prim(Op::Conv(_), args, _) = rhs else {
        return None;
    };
    let [Val::Name(m)] = args[..] else {
        return None;
    };
    let (from, to) = (of(m)?, of(n)?);
    (to.0 <= from.0 && from.1 <= to.1).then_some(m)
}

/// Whether each name of `body` is at least zero by its one `let`, and nothing
/// else writes it, a store or a call that takes it by `modify`: a length, a
/// literal, a mask by a literal, a conversion of a narrower word that has no
/// sign, or another such name.
fn naturals(body: &Body) -> Vec<bool> {
    let mut out = vec![false; body.names.len()];
    let writes = crate::elide::writes_count(&body.stmts, body.names.len());
    crate::elide::each_row(&body.stmts, &mut |s| {
        let St::Let(n, rhs) = s else { return };
        out[n.index()] = writes[n.index()] == 1
            && match rhs {
                Rhs::Read(Place::Field(_, f)) => is_length(f),
                Rhs::Val(Val::Lit(Lit::Int(c))) => *c >= 0,
                Rhs::Val(Val::Name(m)) => out[m.index()],
                Rhs::Prim(Op::Bin(BinOp::BitAnd), args, _) => {
                    (args.iter()).any(|a| matches!(a, Val::Lit(Lit::Int(c)) if *c >= 0))
                }
                Rhs::Prim(..) => (widened(body, *n, rhs))
                    .and_then(|m| bounds(&body.names[m.index()].ty))
                    .is_some_and(|(lo, _)| lo >= 0),
                _ => false,
            };
    });
    out
}

/// The slot of a fact's term `t` that names a field of record name `x` by
/// its place in the declaration: a word field's for its value, and a list
/// field's, which holds its length, for its length.
fn field_slot(
    body: &Body,
    slots: &Slots,
    types: &Types,
    x: usize,
    t: &crate::facts::Term,
) -> Option<usize> {
    use crate::facts::Term;
    let (Term::Field(_, i) | Term::Col(_, i)) = t else {
        return None;
    };
    let declared = vyrn_frontend::types::record_fields(&body.names[x].ty, types)?;
    let name = &declared.get(*i as usize)?.name;
    let (y, f) = slots.fields(x).find(|(_, f)| f.name == *name)?;
    let word = bounds(&f.ty).is_some();
    match t {
        Term::Field(..) => word,
        _ => !word && slots.list_elem(&f.ty).is_some(),
    }
    .then_some(y)
}

/// The facts of `given` over `body`'s parameters the model states: each
/// whose every term is a word parameter's value, a list parameter's
/// length, or either of a record parameter's field ([`field_slot`]), a term
/// of parameter `k` naming it as `Name(k + 1)`. The value of an array is
/// each of its elements, at [`Slots::bound`].
fn entry(body: &Body, slots: &Slots, types: &Types, given: &[crate::facts::Lin]) -> Vec<Poly> {
    use crate::facts::Term;
    let poly = |f: &crate::facts::Lin| {
        let mut out = Poly::constant(i128::from(f.c));
        for (t, k) in &f.terms {
            let p = *body.params.get(t.name()?.index().checked_sub(1)?)?;
            let x = p.index();
            let at = match t {
                Term::Val(_) if slots.words(x) => get_at(x, slots.bound())?,
                Term::Val(_) if !slots.whole(x) && !slots.list(x) => x,
                Term::Len(_) if slots.list(x) => len_at(x)?,
                t => field_slot(body, slots, types, x, t)?,
            };
            out = out.plus(&Poly::var(at, i128::from(*k)), 1);
        }
        Some(out)
    };
    given.iter().filter_map(poly).collect()
}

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

/// Whether the model of `body` reads each row, reads no oracle (a call's
/// value, [`any`]) and assumes nothing: each
/// run of it from one entry is the program's one run, traps included.
pub fn exact(body: &Body, slots: &Slots) -> bool {
    read_whole(body, slots, Mode::Shows).is_ok_and(|(ss, whole)| whole && evaluates(&ss))
}

/// [`prog`], and whether it reads each row: no row left any value
/// ([`Arrays::unread`]).
fn read_whole(body: &Body, slots: &Slots, mode: Mode) -> Result<(Vec<Stmt>, bool), Unfit> {
    let whole = std::cell::Cell::new(true);
    let ss = model_of(body, slots, &whole, mode, None)?;
    Ok((ss, whole.get()))
}

fn model_of(
    body: &Body,
    slots: &Slots,
    whole: &std::cell::Cell<bool>,
    mode: Mode,
    contract: Option<Contract>,
) -> Result<Vec<Stmt>, Unfit> {
    // A lambda reads copies of what it captures, so it writes no name of the
    // body's. Its own rows are another frame's, which a body proves beside its
    // own ([`crate::vcgen::removed`], [`crate::vcgen::obliged`]).
    if !body.lambdas.is_empty() && contract.is_none() {
        return Err("a lambda");
    }
    if slots.bound() + INNER + FRESH >= WIDE {
        return Err("more names than a clause numbers");
    }
    let mut read = vec![false; body.names.len()];
    for (s, _) in rows(&body.stmts) {
        s.operands(&mut |v, u| {
            if let (Val::Name(m), false) = (v, matches!(u, Use::Bind | Use::Release)) {
                read[m.index()] = true;
            }
        });
    }
    let mut lets = vec![0u32; body.names.len()];
    for (s, _) in rows(&body.stmts) {
        if let St::Let(n, _) = s {
            lets[n.index()] += 1;
        }
    }
    // A switch arm's binder no row binds is bound once, by its arm.
    for (s, _) in rows(&body.stmts) {
        if let St::Switch { arms, .. } = s {
            for b in arms.iter().flat_map(|a| &a.binds) {
                if lets[b.index()] == 0 {
                    lets[b.index()] = 1;
                }
            }
        }
    }
    let once: Vec<bool> = lets.iter().map(|k| *k == 1).collect();
    let natural = naturals(body);
    let dirty = match contract {
        Some(_) => dirty(body),
        None => Vec::new(),
    };
    let reassigned = reassigned(body, slots);
    let unread: Vec<usize> = (read.iter().enumerate())
        .filter(|(_, r)| !**r)
        .map(|(n, _)| n)
        .collect();
    // An implication that names the result is checked at each return over the
    // value it hands back.
    let result = Name(0);
    let names_result = (body.implied.iter())
        .flat_map(|i| i.when.iter().chain(&i.then))
        .any(|s| s.atom.reads(result));
    let bounded = contract.map_or(Vec::new(), |c| bounded_fields(body, slots, &c));
    let needed = contract.map_or(vec![false; body.names.len()], |c| {
        needed(body, &c, !bounded.is_empty())
    });
    let own: Vec<bool> = (0..body.names.len())
        .map(|x| needed[x] && reassigned[x] && once[x] && slots.words(x))
        .collect();
    let build = |ghosts: &Ghosts| -> Result<Vec<Stmt>, Unfit> {
        let mut m = Arrays {
            slots,
            root: (0..body.names.len()).collect(),
            known: Vec::new(),
            unread: unread.clone(),
            depth: 0,
            returned: names_result.then_some(body),
            body,
            ghosts,
            sized: (body.params.iter())
                .map(|p| p.index())
                .filter(|p| slots.list(*p))
                .collect(),
            views: vec![None; body.names.len()],
            once: once.clone(),
            natural: natural.clone(),
            reassigned: reassigned.clone(),
            whole: true,
            kept: mode != Mode::Shows,
            mode,
            contract,
            dirty: dirty.clone(),
            shown: vec![false; dirty.len()],
            every: Default::default(),
            stable: put_back(body, slots, &bounded),
            fields: bounded.clone(),
            fresh: Vec::new(),
            holds: vec![None; body.names.len()],
            own: own.clone(),
            needed: needed.clone(),
        };
        // An array another array is stored into is its length alone, which
        // its name's slot holds from its first row on: a `let`, or a store
        // in an arm where the name is declared before the arms.
        for n in (0..body.names.len()).filter(|n| reassigned[*n]) {
            m.views[n] = m.havoc_elem(n);
        }
        let mut ss = m.rows(&body.stmts)?;
        // A record parameter holds its invariants where the body starts, and
        // must hold them again at each return: a write may have changed it.
        // An exported body's arguments come from the host, which shows
        // nothing.
        let held: Vec<Poly> = (body.params.iter())
            .filter(|_| !body.export)
            .flat_map(|p| m.invariant(p.index()))
            .collect();
        // A run that falls off the end returns there.
        if contract.is_some_and(|c| c.oblige) && !crate::core::returns(&body.stmts) {
            ss.extend(m.at_return());
            ss.extend(m.post_shown(None));
            ss.extend(m.keeps_shown(None));
        }
        if !held.is_empty() {
            ss.insert(0, m.given(held));
        }
        ss.splice(0..0, m.keeps_marked());
        // The body's entry facts, which every call shows.
        let given = (contract.zip(body.id))
            .and_then(|(c, f)| Some((c, c.contracts.pre.get(&f)?)))
            .map(|(c, fs)| entry(body, slots, c.types, fs))
            .unwrap_or_default();
        if !given.is_empty() {
            ss.insert(0, m.given(given));
        }
        for p in &body.params {
            let ys: Vec<usize> = slots.fields(p.index()).map(|(y, _)| y).collect();
            for y in ys.into_iter().filter_map(|y| m.tracked(y)) {
                ss.splice(0..0, m.any_elems(y, y));
            }
        }
        // A loop may keep what a contract states of each element, where the
        // walk's own pass over the loop knew of no such fact.
        let mut every: Vec<Quant> = Vec::new();
        for q in m.every.take() {
            if !every.contains(&q) {
                every.push(q);
            }
        }
        // An array stored over in a loop holds what the array stored states.
        let calls: Vec<usize> = (0..MARKED)
            .filter_map(|k| m.marks(k, true))
            .flat_map(|m| [m.least, m.most])
            .collect();
        for x in m.fresh.iter().copied().filter(|x| m.own[*x]) {
            let of: Vec<Quant> = (every.iter())
                .filter(|q| {
                    !q.body
                        .iter()
                        .any(|p| calls.iter().any(|c| p.ts.keys().flatten().any(|t| t == c)))
                })
                .filter_map(|q| q.over(x))
                .collect();
            for q in of {
                if !every.contains(&q) {
                    every.push(q);
                }
            }
        }
        if !every.is_empty() {
            each_loop(&mut ss, &mut |elems| {
                let new = every.iter().filter(|q| !elems.contains(q));
                let new: Vec<Quant> = new.cloned().collect();
                elems.extend(new);
            });
        }
        whole.set(m.whole);
        // The arrays of a parameter's records start of one length.
        for p in body.params.iter().filter(|p| slots.records(p.index())) {
            let polys = same_lengths(slots, p.index())?;
            ss.insert(0, Stmt::Assume(polys, Vec::new()));
        }
        if !crate::core::returns(&body.stmts) {
            ss.push(Stmt::Ret(Ex::Lit(0)));
        }
        if body.implied.is_empty() && body.needs.is_empty() {
            return Ok(ss);
        }
        if names_result {
            let (entry, _) = implied(body, slots, ghosts, None)?;
            return Ok(entry.into_iter().chain(ss).collect());
        }
        let (entry, at_ret) = implied(body, slots, ghosts, None)?;
        Ok(entry
            .into_iter()
            .chain(before_returns(ss, &at_ret))
            .collect())
    };
    // A first build finds the ghosts the clauses read; a second reads them.
    let mut ghosts = Ghosts {
        kept: mode != Mode::Shows,
        ..Ghosts::default()
    };
    let first = build(&ghosts);
    let wanted = ghosts.wanted.take();
    if wanted.is_empty() {
        return first;
    }
    if wanted.len() > GHOSTS {
        return Err("more ghosts than the model keeps");
    }
    ghosts.known = (wanted.into_iter().enumerate())
        .map(|(i, (k, a))| (k, a, slots.ghost + i))
        .collect();
    let ss = build(&ghosts)?;
    let mut init = Vec::new();
    for (k, a, g) in &ghosts.known {
        call_stmts(
            *k,
            vec![*a],
            Vec::new(),
            &[*a],
            *g,
            (slots, ghosts.kept),
            &mut init,
        )?;
        // Nothing wrote the array yet, so it is what it was.
        if slots.calls[*k].claims.same {
            init.push(Stmt::Assume(vec![Poly::var(*g, 1).shift(-1)], Vec::new()));
        }
    }
    let mut temp = slots.ghost + GHOSTS;
    Ok(init
        .into_iter()
        .chain(reghost(ss, &ghosts, slots, &mut temp)?)
        .collect())
}

/// Each statement of `ss` with `pre` before each `return`.
fn before_returns(ss: Vec<Stmt>, pre: &[Stmt]) -> Vec<Stmt> {
    let each = |ss: Vec<Stmt>| before_returns(ss, pre);
    (ss.into_iter())
        .map(|s| match s {
            Stmt::Ret(e) => Stmt::Block(pre.iter().cloned().chain([Stmt::Ret(e)]).collect()),
            Stmt::Block(b) => Stmt::Block(each(b)),
            Stmt::Ite(c, a, b) => Stmt::Ite(c, each(a), each(b)),
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv,
                quants,
                body: each(body),
                line,
                heads,
                elems,
            },
            s => s,
        })
        .collect()
}

/// The statements that read the implications of `body`'s result clause:
/// where the body starts, the value of each atom that reads `old(..)`, and
/// before each return, the value of each other atom, then for each
/// implication `P ==> Q`, where each atom of `P` holds, a check of each atom
/// of `Q`. None where [`Ghosts::kept`] says the
/// function's own proof shows them.
fn implied(
    body: &Body,
    slots: &Slots,
    ghosts: &Ghosts,
    result: Option<&Val>,
) -> Result<(Vec<Stmt>, Vec<Stmt>), Unfit> {
    let params = body.params.len();
    // A name of the clause: the result, the value `result` a return hands
    // back, a parameter, or `old(..)` of one, which the body reads
    // where it starts.
    let by = |n: usize| match n.checked_sub(1) {
        None => result.cloned(),
        Some(k) if k < params => Some(Val::Name(body.params[k])),
        Some(k) => body.params.get(k - params).map(|p| Val::Name(*p)),
    };
    let old = |o: &Opaque| (1 + params..1 + 2 * params).any(|n| o.reads(Name(n as u32)));
    // The parameters the body writes, whose value where it ends may differ.
    let mut written = vec![false; params];
    for (s, _) in rows(&body.stmts) {
        let mut mark = |m: &Name| {
            if let Some(k) = body.params.iter().position(|p| p == m) {
                written[k] = true;
            }
        };
        s.operands(&mut |v, u| {
            if let (Val::Name(m), Use::Root | Use::Bind) = (v, u) {
                mark(m);
            }
        });
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, c) in args {
                if let (
                    Arg::Place(Place::Name(m)) | Arg::Val(Val::Name(m)),
                    vyrn_frontend::ast::Capability::Modify,
                ) = (a, c)
                {
                    mark(m);
                }
            }
        }
    }
    let mixed =
        |o: &Opaque| old(o) && (0..params).any(|k| written[k] && o.reads(Name(1 + k as u32)));
    let names_result = (body.implied.iter())
        .flat_map(|i| i.when.iter().chain(&i.then))
        .any(|s| s.atom.reads(Name(0)));
    let (mut entry, mut at_ret, mut checks) = (Vec::new(), Vec::new(), Vec::new());
    let mut next = slots.clause;
    for i in body.implied.iter().filter(|_| !ghosts.kept) {
        // An atom of `Q` is read where `P` holds, so a value it computes,
        // as an index, need fit only there.
        let mut inner = Vec::new();
        let mut value =
            |st: &vyrn_frontend::core::check::Stated, then: bool| -> Result<Held, Unfit> {
                // An atom read where the body starts sees each parameter as
                // it was, so one that also reads a parameter as it ends is
                // outside the model.
                if let Some(k) = since(&st.atom, params) {
                    let k = body.params[k].index();
                    let g = since_slot(&st.atom, k, slots, &body.implied_fns, ghosts)?;
                    return Ok(Held::word(g, !st.atom.neg));
                }
                if mixed(&st.atom) {
                    return Err("an atom of both `old(..)` and a parameter as it ends");
                }
                // Where no return is in view, only the atoms the start reads
                // are set.
                let o = match (st.atom.with(&by), result) {
                    (Some(o), _) => o,
                    (None, None) if !old(&st.atom) && names_result => {
                        next += atom_width(st);
                        return Ok(Held {
                            slot: 0,
                            truth: true,
                            polys: Vec::new(),
                        });
                    }
                    (None, _) => return Err("an implication that names the result"),
                };
                let out = match (old(&st.atom), then) {
                    (true, _) => &mut entry,
                    (false, false) => &mut at_ret,
                    (false, true) => &mut inner,
                };
                clause_atom(&o, slots, &body.implied_fns, ghosts, &mut next, out)
            };
        let when = (i.when.iter())
            .map(|st| value(st, false))
            .collect::<Result<Vec<_>, _>>()?;
        let then = (i.then.iter())
            .map(|st| value(st, true))
            .collect::<Result<Vec<_>, _>>()?;
        inner.push(Stmt::Check(
            then.into_iter().flat_map(|h| h.polys).collect(),
            Raises::Result,
            Vec::new(),
        ));
        let mut check = inner;
        for h in when.iter().rev() {
            check = vec![match h.truth {
                true => Stmt::Ite(Ex::Var(h.slot), check, Vec::new()),
                false => Stmt::Ite(Ex::Var(h.slot), Vec::new(), check),
            }];
        }
        checks.extend(check);
    }
    // Each parameter's opaque atom holds where the body starts; one the model
    // does not read is left unassumed.
    for st in &body.needs {
        let o = st
            .atom
            .with(&|n: usize| body.params.get(n).map(|p| Val::Name(*p)));
        let mut set = Vec::new();
        let at = next;
        match o.map(|o| clause_atom(&o, slots, &body.implied_fns, ghosts, &mut next, &mut set)) {
            Some(Ok(h)) => {
                entry.extend(set);
                entry.push(Stmt::Assume(h.polys, Vec::new()));
            }
            _ => {
                next = at + atom_width(st);
            }
        }
    }
    at_ret.extend(checks);
    Ok((entry, at_ret))
}

/// The parameter `k` where atom `o` of a result clause of `params`
/// parameters is `p(xs, old(xs))` of it.
fn since(o: &Opaque, params: usize) -> Option<usize> {
    let of = |t: &Term| match t {
        Term::Side(s) => match s.alone()? {
            Operand {
                of: Val::Name(n),
                part: None,
            } => Some(n.index()),
            _ => None,
        },
        _ => None,
    };
    let [x, y] = &o.args[..] else { return None };
    let k = of(x)?.checked_sub(1).filter(|k| *k < params)?;
    (of(y)? == 1 + params + k).then_some(k)
}

/// The slot of `p(xs, old(xs))`, atom `o` of array `a`: a ghost that holds
/// `p` of `xs` as it stands. The value `xs` had where the body starts is one
/// through the run, so the model reads the call as one of `xs` alone.
fn since_slot(
    o: &Opaque,
    a: usize,
    slots: &Slots,
    fns: &[(String, FnId, Vec<String>)],
    ghosts: &Ghosts,
) -> Result<usize, Unfit> {
    let Head::Call(callee, ts) = &o.head else {
        return Err("an atom of both `old(..)` and a parameter as it ends");
    };
    let g = fns.iter().find(|(n, ..)| n == callee);
    let solved = |ps: &[String]| -> Vec<(String, Bound)> {
        ps.iter().cloned().zip(ts.iter().cloned()).collect()
    };
    let k = g.and_then(|(_, g, ps)| slots.call(*g, &solved(ps)));
    if !slots.array(a) {
        return Err(
            "a call that relates an array to its `old(..)` where an element is not one \
                    word: a String and a record are not",
        );
    }
    let k = k.ok_or("an atom of both `old(..)` and a parameter as it ends")?;
    if !slots.calls[k].claims.same {
        return Err(
            "a call `p(xs, old(xs))` where no theorem of this file or of std shows \
                    `p(xs, xs)` for every element type; a swap also needs one that a trade of two \
                    elements keeps `p`",
        );
    }
    // The first build only learns the ghost; its slot comes later.
    Ok(ghosts.slot(k, a).unwrap_or(0))
}

/// How many slots atom `st` takes: its value's, and one for each index it
/// reads at.
fn atom_width(st: &Stated) -> usize {
    let at = |t: &&Term| matches!(t, Term::At(..));
    1 + st.atom.args.iter().filter(at).count()
}

/// How an atom of an implication holds: where slot `slot` holds `truth`,
/// and as a check, where `polys` hold.
struct Held {
    slot: usize,
    truth: bool,
    polys: Vec<Poly>,
}

impl Held {
    /// The atom whose value slot `slot` holds, `1` or `0`, where it is
    /// `truth`.
    fn word(slot: usize, truth: bool) -> Held {
        let polys = vec![match truth {
            true => Poly::var(slot, 1).shift(-1),
            false => Poly::var(slot, -1),
        }];
        Held { slot, truth, polys }
    }
}

/// The statements that set the value of atom `o`, over the body's names,
/// into the next slot from `next`, onto `out`, and how the atom holds.
fn clause_atom(
    o: &Opaque,
    slots: &Slots,
    fns: &[(String, FnId, Vec<String>)],
    ghosts: &Ghosts,
    next: &mut usize,
    out: &mut Vec<Stmt>,
) -> Result<Held, Unfit> {
    let mut take = || {
        *next += 1;
        *next - 1
    };
    let name = |t: &Term| match t {
        Term::Side(s) => match s.alone() {
            Some(Operand {
                of: Val::Name(n),
                part: None,
            }) if !slots.whole(n.index()) => Ok(n.index()),
            _ => Err("an implication's argument other than a name or an element"),
        },
        _ => Err("an implication's argument other than a name or an element"),
    };
    // An element's index or a side, as an expression.
    let mut arg = |t: &Term, out: &mut Vec<Stmt>| -> Result<Ex, Unfit> {
        match t {
            Term::At(
                Operand {
                    of: Val::Name(a),
                    part: None,
                },
                i,
            ) if slots.array(a.index()) => {
                let x = take();
                let i = side_ex(i, slots).ok_or("an index outside the fragment")?;
                out.push(Stmt::Set(x, i));
                Ok(Ex::Get(a.index(), Box::new(Ex::Var(x))))
            }
            Term::Side(s) => side_ex(s, slots).ok_or("an implication's side outside the fragment"),
            _ => Err("an implication's argument outside the fragment"),
        }
    };
    let (callee, ts) = match &o.head {
        Head::Call(callee, ts) => (callee, ts),
        Head::Is { variant, .. } => {
            let n = match o.args.first() {
                Some(Term::Side(s)) => s.alone().filter(|o| o.part.is_none()),
                _ => None,
            };
            let is = n.and_then(|n| match n.of {
                Val::Name(n) => Some((slots.sum(n.index())?.0, slots.variant(n.index(), variant)?)),
                Val::Lit(_) => None,
            });
            let (tag, v) = is.ok_or("a variant of an enum outside the fragment")?;
            let t = take();
            let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(v as i128)]);
            out.push(Stmt::Set(t, is));
            return Ok(Held::word(t, !o.neg));
        }
        Head::Compare(op) => {
            let [l, r] = &o.args[..] else {
                return Err("a comparison of other than two sides");
            };
            let (l, r) = (arg(l, out)?, arg(r, out)?);
            let (lp, rp) = (crate::vcgen::ex_poly(&l), crate::vcgen::ex_poly(&r));
            let (Some(lp), Some(rp)) = (lp, rp) else {
                return Err("a comparison outside the fragment");
            };
            let (le, lt) = (Calc::Le, Calc::Lt);
            let (e, polys) = match (op, o.neg) {
                (BinOp::LtEq, false) | (BinOp::Gt, true) => {
                    (Ex::Op(le, vec![l, r]), vec![rp.plus(&lp, -1)])
                }
                (BinOp::Lt, false) | (BinOp::GtEq, true) => {
                    (Ex::Op(lt, vec![l, r]), vec![rp.plus(&lp, -1).shift(-1)])
                }
                (BinOp::GtEq, false) | (BinOp::Lt, true) => {
                    (Ex::Op(le, vec![r, l]), vec![lp.plus(&rp, -1)])
                }
                (BinOp::Gt, false) | (BinOp::LtEq, true) => {
                    (Ex::Op(lt, vec![r, l]), vec![lp.plus(&rp, -1).shift(-1)])
                }
                (BinOp::Eq, false) | (BinOp::NotEq, true) => {
                    let up = rp.plus(&lp, -1);
                    (Ex::Op(Calc::Eq, vec![l, r]), vec![up.scale(-1), up])
                }
                (BinOp::Eq, true) | (BinOp::NotEq, false) => {
                    let t = take();
                    out.push(Stmt::Set(t, Ex::Op(Calc::Eq, vec![l, r])));
                    return Ok(Held::word(t, false));
                }
                _ => return Err("an operator other than a comparison in an implication"),
            };
            let t = take();
            out.push(Stmt::Set(t, e));
            return Ok(Held {
                slot: t,
                truth: true,
                polys,
            });
        }
    };
    let b = take();
    let e = match slots.rel(callee, ts) {
        Some(k) => {
            let mut word = |t: &Term| match t {
                Term::At(
                    Operand {
                        of: Val::Name(a),
                        part: None,
                    },
                    i,
                ) if slots.elem_word(a.index()) => {
                    let x = take();
                    let i = side_ex(i, slots).ok_or("an index outside the fragment")?;
                    out.push(Stmt::Set(x, i));
                    Ok(Ex::Get(a.index(), Box::new(Ex::Var(x))))
                }
                t => match name(t)? {
                    n if slots.word(n) => Ok(Ex::Var(n)),
                    _ => Err("a relation on other than two words"),
                },
            };
            let [x, y] = &o.args[..] else {
                return Err("a relation on other than two words");
            };
            let (x, y) = (word(x)?, word(y)?);
            out.push(Stmt::Set(b, slots.relates(k, x, y)));
            None
        }
        None => {
            let solved = |ps: &[String]| -> Vec<(String, Bound)> {
                ps.iter().cloned().zip(ts.iter().cloned()).collect()
            };
            let g = fns.iter().find(|(n, ..)| n == callee);
            let k = g.and_then(|(_, g, ps)| slots.call(*g, &solved(ps)));
            Some(k.ok_or("a call in an implication")?)
        }
    };
    if let Some(k) = e {
        let (mut arrays, mut words, mut slot) = (Vec::new(), Vec::new(), Vec::new());
        for t in &o.args {
            let n = name(t)?;
            if !slots.array(n) && slots.list(n) {
                return Err("a call on an array of records or arrays in a clause");
            }
            match slots.array(n) {
                true => arrays.push(n),
                false => words.push(n),
            }
            slot.push(n);
        }
        // A ghost's value, as it stands here.
        let ghost = match (&arrays[..], &words[..]) {
            ([a], []) => ghosts.slot(k, *a),
            _ => None,
        };
        match ghost {
            // A ghost holds the call's value on the array as it stands, so
            // the call's clause holds of it here.
            Some(g) => {
                out.push(Stmt::Assume(
                    Vec::new(),
                    posts(k, &slot, g, (slots, ghosts.kept))?,
                ));
                out.push(Stmt::Set(b, Ex::Var(g)));
            }
            None => call_stmts(k, arrays, words, &slot, b, (slots, ghosts.kept), out)?,
        }
    }
    Ok(Held::word(b, !o.neg))
}

/// Sets slot `b` to call `k`'s value on `arrays` and `words` (`slot` each
/// argument in order) and assumes the call's quantifiers.
fn call_stmts(
    k: usize,
    arrays: Vec<usize>,
    words: Vec<usize>,
    slot: &[usize],
    b: usize,
    slots: (&Slots, bool),
    out: &mut Vec<Stmt>,
) -> Result<(), Unfit> {
    let call = Ex::Fit(0, 2, Box::new(Ex::Call(k, arrays, words)));
    let quants = posts(k, slot, b, slots)?;
    out.push(Stmt::Set(b, call));
    out.push(Stmt::Assume(Vec::new(), quants));
    Ok(())
}

/// The quantifiers of call `k`'s clause where slot `b` holds its value on
/// the arguments `slot`; those the model reads alone where `kept` is
/// [`Ghosts::kept`].
fn posts(
    k: usize,
    slot: &[usize],
    b: usize,
    (slots, kept): (&Slots, bool),
) -> Result<Vec<Quant>, Unfit> {
    let at = |p: Name| match p.index().checked_sub(1) {
        None => Some(b),
        Some(j) => slot.get(j).copied(),
    };
    let c = &slots.calls[k];
    let quants = c.post.iter().map(|q| quant(q, slots, &at, &c.solved));
    match kept {
        true => Ok(quants.flatten().collect()),
        false => {
            (quants.collect::<Option<_>>()).ok_or("a call whose clause is outside the fragment")
        }
    }
}

/// Two stores of one array, which trade two of its elements where each writes
/// what the other's place held before both.
struct Trade {
    array: usize,
    /// Where the stores are in their list.
    first: usize,
    second: usize,
    /// The index and the value of each.
    at: [Ex; 2],
    put: [Ex; 2],
    /// Per ghost of the array, its slot, and the slots of the two elements,
    /// the first value and the ghost, as each was before both stores.
    held: Vec<(usize, [usize; 4])>,
}

/// Each pair of stores of `ss` next to each other on one array, with only rows
/// between that check a value or set a slot the second's index does not read. The
/// second reads no element itself: the first store may have changed it.
/// The second store of a pair starts no other.
fn trades(ss: &[Stmt]) -> Vec<Trade> {
    let mut out: Vec<Trade> = Vec::new();
    let mut last: Option<usize> = None;
    let mut set: Vec<(usize, &Ex)> = Vec::new();
    for (n, s) in ss.iter().enumerate() {
        match s {
            Stmt::Store(a, i, v) => {
                let first = last.and_then(|m| match &ss[m] {
                    Stmt::Store(b, j, w) if a == b => Some((m, j, w)),
                    _ => None,
                });
                // An index a row between computed is what that row computes.
                let i = match i {
                    Ex::Var(x) => set.iter().find(|(y, _)| y == x).map_or(i, |(_, e)| *e),
                    i => i,
                };
                let steady = !set.iter().any(|(x, _)| reads_slot(i, *x))
                    && (1..set.len()).all(|k| set[..k].iter().all(|(x, _)| *x != set[k].0))
                    && ![i, v].iter().any(|e| reads_slot(e, *a));
                last = match first.filter(|_| steady) {
                    Some((m, j, w)) => {
                        out.push(Trade {
                            array: *a,
                            first: m,
                            second: n,
                            at: [j.clone(), i.clone()],
                            put: [w.clone(), v.clone()],
                            held: Vec::new(),
                        });
                        None
                    }
                    None => Some(n),
                };
                set.clear();
            }
            Stmt::Set(x, e) => set.push((*x, e)),
            Stmt::Check(..) | Stmt::Assume(..) => {}
            _ => last = None,
        }
    }
    out
}

/// Whether `e` reads slot `x`, an array of which it reads an element or the
/// length included.
fn reads_slot(e: &Ex, x: usize) -> bool {
    match e {
        Ex::Var(y) | Ex::Len(y) => *y == x,
        Ex::Lit(_) => false,
        Ex::Get(a, i) => *a == x || reads_slot(i, x),
        Ex::Div(a, _) | Ex::Fit(_, _, a) => reads_slot(a, x),
        Ex::Rel(_, a, b) => reads_slot(a, x) || reads_slot(b, x),
        Ex::Call(_, arrays, words) => arrays.iter().chain(words).any(|y| *y == x),
        Ex::Op(_, es) => es.iter().any(|e| reads_slot(e, x)),
    }
}

/// Each statement of `ss` with each ghost of an array set again after each
/// write of the array.
fn reghost(
    ss: Vec<Stmt>,
    ghosts: &Ghosts,
    slots: &Slots,
    temp: &mut usize,
) -> Result<Vec<Stmt>, Unfit> {
    let mut out = Vec::new();
    let mut trades = trades(&ss);
    for (at, s) in ss.into_iter().enumerate() {
        // What a second store that trades two elements reads of the array
        // before the first one: each slot is set once.
        let mut traded = Vec::new();
        let first = trades.iter().position(|t| t.first == at);
        let second = trades.iter().position(|t| t.second == at);
        if let Some(t) = first.map(|i| &mut trades[i]) {
            for (k, b, g) in &ghosts.known {
                if *b != t.array || !slots.calls[*k].claims.trade {
                    continue;
                }
                if *temp + 6 > slots.ghost + GHOSTS + REGHOSTS {
                    return Err("more writes of an array a ghost reads than the model keeps");
                }
                let [i, j, x, y, v, was] = std::array::from_fn(|n| *temp + n);
                *temp += 6;
                let read = |i: usize| Ex::Get(t.array, Box::new(Ex::Var(i)));
                out.push(Stmt::Set(i, t.at[0].clone()));
                out.push(Stmt::Set(j, t.at[1].clone()));
                out.push(Stmt::Set(x, read(i)));
                out.push(Stmt::Set(y, read(j)));
                out.push(Stmt::Set(v, t.put[0].clone()));
                out.push(Stmt::Set(was, Ex::Var(*g)));
                t.held.push((*g, [x, y, v, was]));
            }
        }
        if let Some(t) = second.map(|i| &trades[i]) {
            for (g, [x, y, v, was]) in &t.held {
                let put = crate::vcgen::ex_poly(&t.put[1]).ok_or("a store outside the fragment")?;
                let same = |a: Poly, b: Poly| [a.plus(&b, -1), b.plus(&a, -1)];
                // `p` of the array with elements `i` and `j` traded holds
                // where `p` of the array before did.
                let guard = same(Poly::var(*v, 1), Poly::var(*y, 1))
                    .into_iter()
                    .chain(same(put, Poly::var(*x, 1)))
                    .chain([Poly::var(*was, 1).shift(-1)])
                    .collect();
                traded.push(Quant::plain(vec![Poly::var(*g, 1).shift(-1)], guard));
            }
        }
        let written = match &s {
            Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Store(a, ..) | Stmt::Forget(a) => Some(*a),
            _ => None,
        };
        out.push(match s {
            Stmt::Block(b) => Stmt::Block(reghost(b, ghosts, slots, temp)?),
            Stmt::Ite(c, a, b) => {
                let a = reghost(a, ghosts, slots, temp)?;
                Stmt::Ite(c, a, reghost(b, ghosts, slots, temp)?)
            }
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv,
                quants,
                body: reghost(body, ghosts, slots, temp)?,
                line,
                heads,
                elems,
            },
            s => s,
        });
        if let Some(a) = written {
            for (k, b, g) in &ghosts.known {
                if *b == a {
                    if *temp >= slots.ghost + GHOSTS + REGHOSTS {
                        return Err("more writes of an array a ghost reads than the model keeps");
                    }
                    call_stmts(
                        *k,
                        vec![a],
                        Vec::new(),
                        &[a],
                        *temp,
                        (slots, ghosts.kept),
                        &mut out,
                    )?;
                    out.push(Stmt::Set(*g, Ex::Var(*temp)));
                    *temp += 1;
                }
            }
        }
        if !traded.is_empty() {
            out.push(Stmt::Assume(Vec::new(), traded));
        }
    }
    Ok(out)
}

/// Whether the model reads a check of `guard` as a check, so a proof of the
/// body shows it holds.
pub fn reads(guard: &Guard) -> bool {
    match guard {
        Guard::Index(..) | Guard::Span(..) | Guard::Below(..) => true,
        Guard::Range(s, ..) => matches!(s, Val::Name(_)),
        Guard::NonZero(Val::Lit(Lit::Int(k))) => *k != 0,
        Guard::NoOverflow(_, Val::Lit(Lit::Int(k)), _) => *k != -1,
        Guard::NonZero(d) | Guard::NoOverflow(_, d, _) => matches!(d, Val::Name(_)),
        _ => false,
    }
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

impl Arrays<'_> {
    /// `0 <= p` where the invariant's atom `o`, a predicate of one array,
    /// holds: of its ghost's slot.
    fn ghost_atom(&self, o: &Opaque) -> Result<Poly, Unfit> {
        let Head::Call(callee, ts) = &o.head else {
            return Err("an invariant's atom other than a call");
        };
        let start = |n: Name| self.body.starts.iter().find(|(_, s)| *s == n);
        if let [x, y] = &o.args[..] {
            let of = |t: &Term| match t {
                Term::Side(s) => match s.alone()? {
                    Operand {
                        of: Val::Name(n),
                        part: None,
                    } => Some(*n),
                    _ => None,
                },
                _ => None,
            };
            let whole = of(x).zip(of(y)).filter(|(x, y)| {
                start(*y).is_some_and(|(p, _)| p == x) && self.root[x.index()] == x.index()
            });
            if let Some((x, _)) = whole {
                let fns = &self.body.implied_fns;
                let g = since_slot(o, x.index(), self.slots, fns, self.ghosts)?;
                return Ok(match o.neg {
                    true => Poly::var(g, -1),
                    false => Poly::var(g, 1).shift(-1),
                });
            }
        }
        let [Term::Side(side)] = &o.args[..] else {
            return Err("an invariant's call of other than one array");
        };
        let Some(Operand {
            of: Val::Name(n),
            part: None,
        }) = side.alone()
        else {
            return Err("an invariant's call of other than one array");
        };
        if !self.array(*n) {
            return Err("an invariant's call of other than one array");
        }
        let g = (self.body.implied_fns.iter()).find(|(f, ..)| f == callee);
        let solved = |ps: &[String]| -> Vec<(String, Bound)> {
            ps.iter().cloned().zip(ts.iter().cloned()).collect()
        };
        let k = g.and_then(|(_, g, ps)| self.slots.call(*g, &solved(ps)));
        let k = k.ok_or("an invariant's call of a predicate with no clause")?;
        // The first build only learns the ghost; its slot comes later.
        let g = self.ghosts.slot(k, self.root[n.index()]).unwrap_or(0);
        Ok(match o.neg {
            true => Poly::var(g, -1),
            false => Poly::var(g, 1).shift(-1),
        })
    }

    /// A call of law `l` on `args` at `solved`: its step, run on the
    /// caller's names, with its implications assumed. Each atom of a premise
    /// that reads `old(..)` is set before the step, every other after it.
    fn law(
        &mut self,
        l: &vyrn_frontend::core::Law,
        args: &[Passed],
        solved: &[(String, Bound)],
    ) -> Result<Stmt, Unfit> {
        let name = |k: usize| match args.get(k) {
            Some((Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)), _)) => Ok(*n),
            _ => Err("a law's argument other than a name"),
        };
        let params = args.len();
        let step = match l.step {
            vyrn_frontend::core::Step::Push(a, v) => {
                let v = name(v)?;
                if self.array(v) || self.whole(v) {
                    return Err("a law's push of other than a word");
                }
                if self.view(name(a)?).is_some() {
                    return Err("a law's push onto an array whose elements no slot holds");
                }
                Stmt::Push(self.root[name(a)?.index()], Ex::Var(v.index()))
            }
            vyrn_frontend::core::Step::Pop(a)
                if self.slots.records(self.root[name(a)?.index()]) =>
            {
                return Err("a law's pop of an array of records")
            }
            vyrn_frontend::core::Step::Pop(a) if self.view(name(a)?).is_some() => {
                return Err("a law's pop of an array whose elements no slot holds")
            }
            vyrn_frontend::core::Step::Pop(a) => Stmt::Pop(self.root[name(a)?.index()]),
            vyrn_frontend::core::Step::Hold => Stmt::Block(Vec::new()),
        };
        let root = |n: Name| Val::Name(Name(self.root[n.index()] as u32));
        let mut names = Vec::new();
        for k in 0..params {
            names.push(root(name(k)?));
        }
        // The result (none: a law answers `Unit`), each parameter, then
        // `old(..)` of each.
        let by = |n: usize| match n.checked_sub(1) {
            None => None,
            Some(k) => names.get(k % params.max(1)).cloned(),
        };
        let old = |o: &Opaque| (1 + params..1 + 2 * params).any(|n| o.reads(Name(n as u32)));
        let stepped = match l.step {
            vyrn_frontend::core::Step::Push(a, _) | vyrn_frontend::core::Step::Pop(a) => Some(a),
            vyrn_frontend::core::Step::Hold => None,
        };
        let mixed = |o: &Opaque| old(o) && stepped.is_some_and(|a| o.reads(Name(1 + a as u32)));
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let mut next = self.slots.law;
        let fns = &self.body.implied_fns;
        let mut assumed = Vec::new();
        for i in law_implied(l, solved) {
            let mut held = |st: &Stated, out: &mut Vec<Stmt>| -> Result<Held, Unfit> {
                if mixed(&st.atom) {
                    return Err("an atom of both `old(..)` and a parameter as it ends");
                }
                let o = st.atom.with(&by).ok_or("a law's atom over its result")?;
                clause_atom(&o, self.slots, fns, self.ghosts, &mut next, out)
            };
            let mut when = Vec::new();
            for st in &i.when {
                let out = if old(&st.atom) {
                    &mut before
                } else {
                    &mut after
                };
                when.push(held(st, out)?);
            }
            let mut inner = Vec::new();
            let then = (i.then.iter())
                .map(|st| held(st, &mut inner))
                .collect::<Result<Vec<_>, _>>()?;
            // The conclusion is assumed under its premises as one guarded
            // fact, not as a branch: a branch would copy the rest of the
            // body's goals into each case of every law's call.
            assumed.extend(inner);
            assumed.push(Stmt::Assume(
                Vec::new(),
                vec![Quant::plain(
                    then.into_iter().flat_map(|h| h.polys).collect(),
                    when.into_iter().flat_map(|h| h.polys).collect(),
                )],
            ));
        }
        Ok(Stmt::Block(
            (before.into_iter())
                .chain([step])
                .chain(after)
                .chain(assumed)
                .collect(),
        ))
    }

    /// A measure's row: where a turn starts, `m >= 0`, then `m` kept in the
    /// loop's measure slot; where a turn ends, `m >= 0` and `m` below the
    /// kept value, so the proof shows the measure falls.
    fn measure(&self, atoms: &[Atom], rule: Raises, row: Site) -> Result<Stmt, Unfit> {
        let Raises::Measure { line, start } = rule else {
            return Err("a measure row of another rule");
        };
        let ([a], Some(x)) = (atoms, self.slots.measure(line)) else {
            return Err("a measure of more than one comparison");
        };
        let mut polys = atom_polys(a, self.slots).ok_or("a measure outside the fragment")?;
        let m = (side_poly(&a.l, self.slots, None).zip(side_poly(&a.r, self.slots, None)))
            .map(|(l, r)| l.plus(&r, -1))
            .ok_or("a measure outside the fragment")?;
        if start {
            let at = (side_ex(&a.l, self.slots).zip(side_ex(&a.r, self.slots)))
                .map(|(l, r)| Ex::Op(Calc::Sub, vec![l, r]))
                .ok_or("a measure outside the fragment")?;
            return Ok(Stmt::Block(vec![
                Stmt::Check(polys, rule, vec![row]),
                Stmt::Set(x, at),
            ]));
        }
        polys.push(Poly::var(x, 1).plus(&m, -1).shift(-1));
        Ok(Stmt::Check(polys, rule, vec![row]))
    }

    fn array(&self, n: Name) -> bool {
        self.slots.array(n.index())
    }

    /// The call of `g` at `solved` on `args` into local `n`: its value is
    /// any its window holds, of which the callee's clause holds.
    fn call(
        &self,
        n: usize,
        g: FnId,
        solved: &[(String, Bound)],
        args: &[Passed],
    ) -> Result<Stmt, Unfit> {
        let k = self.slots.call(g, solved).ok_or("a call")?;
        let (mut arrays, mut words, mut slot) = (Vec::new(), Vec::new(), Vec::new());
        for (a, _) in args {
            let Arg::Val(Val::Name(m)) = a else {
                return Err("a call on other than names it reads");
            };
            if self.whole(*m) || !self.slots.array(m.index()) && self.slots.list(m.index()) {
                return Err("a call on a record, a sum or an array of records or arrays");
            }
            if self.view(*m).is_some() {
                return Err("a call on an element of an array of arrays");
            }
            if matches!(self.slots.kind(m.index()), Kind::Opaque) {
                return Err("a call on a value the model holds nothing of");
            }
            if self.array(*m) {
                arrays.push(self.root[m.index()]);
                slot.push(self.root[m.index()]);
            } else {
                words.push(m.index());
                slot.push(m.index());
            }
        }
        // Each atom the callee requires of its parameters holds at the call.
        let mut checks = Vec::new();
        if let Some((_, need)) = self.body.requires.iter().find(|(h, _)| *h == g) {
            let by = |k: usize| match args.get(k)? {
                (Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)), _) => {
                    Some(Val::Name(Name(self.root[n.index()] as u32)))
                }
                (Arg::Val(v), _) => Some(v.clone()),
                _ => None,
            };
            let mut next = self.slots.law;
            for st in need {
                let o = at_solved(st, solved)
                    .atom
                    .with(&by)
                    .ok_or("a requirement over a part")?;
                let fns = &self.body.implied_fns;
                let h = clause_atom(&o, self.slots, fns, self.ghosts, &mut next, &mut checks)?;
                checks.push(Stmt::Check(h.polys, Raises::Clause, Vec::new()));
            }
        }
        let e = Ex::Call(k, arrays, words);
        let e = match self.slots.bounds.get(n).copied().flatten() {
            Some((lo, hi)) => Ex::Fit(lo, (hi - lo) as u128, Box::new(e)),
            None => e,
        };
        let at = |p: Name| match p.index().checked_sub(1) {
            None => Some(n),
            Some(j) => slot.get(j).copied(),
        };
        let c = &self.slots.calls[k];
        let quants = (c.post.iter())
            .map(|q| quant(q, self.slots, &at, &c.solved))
            .collect::<Option<Vec<_>>>()
            .ok_or("a call whose clause is outside the fragment")?;
        checks.extend([Stmt::Set(n, e), Stmt::Assume(Vec::new(), quants)]);
        Ok(Stmt::Block(checks))
    }

    fn whole(&self, n: Name) -> bool {
        self.slots.whole(n.index())
    }

    fn val(&self, v: &Val) -> Result<Ex, Unfit> {
        val(v, self.slots, None)
    }

    /// Value `v` set into slot `x`: a literal reads in the slot's window.
    fn val_at(&self, v: &Val, x: usize) -> Result<Ex, Unfit> {
        val(v, self.slots, self.slots.slot_window(x))
    }

    /// The slot of field `f` of the record `p` names.
    fn field(&self, p: &Place, f: &str) -> Result<usize, Unfit> {
        let (n, prefix) = path(p).ok_or("a field of a place other than a name's")?;
        (self.slots.field(n.index(), &format!("{prefix}{f}")))
            .ok_or("a field of a name other than a record")
    }

    /// Each field of record name `r` with the slot of the same field of the
    /// record at `p`'s field `f`, a record in a record.
    fn sub_fields(&self, p: &Place, f: &str, r: Name) -> Result<Vec<(usize, usize)>, Unfit> {
        let (n, prefix) = path(p).ok_or("a field of a place other than a name's")?;
        let at = format!("{prefix}{f}.");
        (self.slots.fields(r.index()))
            .map(|(x, g)| {
                let y = self.slots.field(n.index(), &format!("{at}{}", g.name));
                Ok((x, y.ok_or("a record of a type other than its field's")?))
            })
            .collect()
    }

    /// Each part of `to`, a record or a sum, set from the same part of `m`.
    fn copy(&self, to: usize, m: Name) -> Stmt {
        let from = self
            .slots
            .parts(m.index())
            .into_iter()
            .map(|(y, _)| Ex::Var(y));
        let parts = self.slots.parts(to).into_iter();
        Stmt::Block(parts.zip(from).map(|((x, _), e)| Stmt::Set(x, e)).collect())
    }

    /// The switch on sum name `on` over `arms`, as a test of each tag in
    /// order: past the tests of the tags below `v`, `tag < v + 1` holds just
    /// where the tag is `v`, so each test is a comparison a proof reads,
    /// and the last tag needs none, as every value of a sum holds a tag of
    /// its variants ([`Slots::facts`]). A tag's branch sets the binders of
    /// the first arm that takes it from the variant's payloads and runs it.
    fn switch(&mut self, on: Name, arms: &[vyrn_frontend::core::Arm]) -> Result<Stmt, Unfit> {
        let Some((tag, variants)) = self.slots.sum(on.index()) else {
            return self.any_arm(on, arms);
        };
        let variants = variants.clone();
        let start = self.known.clone();
        let (from, mut every) = (self.sized.len(), None);
        let mut branches = Vec::with_capacity(variants.len());
        for (v, variant) in variants.iter().enumerate() {
            let (first, ps) = (tag + variant.past, &variant.held);
            let arm = (arms.iter())
                .find(|a| match a.test {
                    Test::Tag(t) => t == v as u64,
                    Test::Else => true,
                    Test::Holds(_) => false,
                })
                .ok_or("a switch that leaves a variant to a predicate")?;
            if arm.binds.len() > ps.len() || (arm.test == Test::Else && !arm.binds.is_empty()) {
                return Err("a switch arm binding past its variant's payloads");
            }
            let mut body: Vec<Stmt> = (arm.binds.iter().enumerate())
                .map(|(j, b)| Stmt::Set(b.index(), Ex::Var(first + j)))
                .collect();
            // A binder of a string or an array of words holds its length.
            for (b, p) in arm.binds.iter().zip(ps) {
                if let Some(e) = inner_elem(p) {
                    self.views[b.index()] = Some(e);
                }
            }
            self.known = start.clone();
            body.iter().for_each(|s| self.track(s));
            body.extend(self.arrives(&arm.binds));
            let skip = arm.reads(&Val::Name(on)).len();
            body.extend(self.rows(&arm.body[skip..])?);
            self.arm_sized(from, &mut every);
            branches.push(body);
        }
        self.sized.extend(every.unwrap_or_default());
        // An arm may pass an oracle's value through the test slot, which
        // would hide the tag's test from it.
        let test = self.spare();
        let mut out = branches.pop().ok_or("a switch on a sum of no variant")?;
        for (v, body) in branches.into_iter().enumerate().rev() {
            let below = Ex::Op(Calc::Lt, vec![Ex::Var(tag), Ex::Lit(v as i128 + 1)]);
            out = vec![Stmt::Set(test, below), Stmt::Ite(Ex::Var(test), body, out)];
        }
        Ok(Stmt::Block(out))
    }

    /// `then` of any value of window `w`, which the test slot holds first:
    /// a proof reads an oracle's value only where a set stores it.
    fn through_test(&self, w: Option<(i128, i128)>, then: impl Fn(Ex) -> Stmt) -> Stmt {
        let test = self.slots.test;
        Stmt::Block(vec![Stmt::Set(test, any(w)), then(Ex::Var(test))])
    }

    /// A switch on a value no slot holds: any one of `arms`, with its
    /// binders each any value of its type. A choice the oracle's Boolean
    /// makes picks the arm, so every arm's runs are the model's.
    fn any_arm(&mut self, on: Name, arms: &[vyrn_frontend::core::Arm]) -> Result<Stmt, Unfit> {
        let start = self.known.clone();
        let (from, mut every) = (self.sized.len(), None);
        let mut branches = Vec::with_capacity(arms.len());
        for arm in arms {
            self.known = start.clone();
            let mut body = Vec::new();
            for b in &arm.binds {
                body.push(
                    (self.havoc(*b, true)).ok_or("a binder of a switch the model cannot set")?,
                );
            }
            body.iter().for_each(|s| self.track(s));
            body.extend(self.arrives(&arm.binds));
            let skip = arm.reads(&Val::Name(on)).len();
            body.extend(self.rows(&arm.body[skip..])?);
            self.arm_sized(from, &mut every);
            branches.push(body);
        }
        self.sized.extend(every.unwrap_or_default());
        let mut out = branches.pop().ok_or("a switch of no arm")?;
        for body in branches.into_iter().rev() {
            out =
                vec![self.through_test(Some((0, 2)), |c| Stmt::Ite(c, body.clone(), out.clone()))];
        }
        self.known.clear();
        Ok(Stmt::Block(out))
    }

    /// The set of local `x` to operation `e`, as it wraps in the `m` values
    /// from `lo`: a step by a literal, a counter's, or by a name at least zero,
    /// a length, is exact where a test of its operand against the room the
    /// step leaves shows it fits, and any value elsewhere; any other operation
    /// any value. `None` for no such operation.
    fn wrapping(&self, x: usize, e: &Ex, (lo, m): (i128, u128)) -> Option<Stmt> {
        let hi = lo + m as i128 - 1;
        let every = (lo, hi);
        let wrapped = Stmt::Set(x, any(Some((lo, hi + 1))));
        let Ex::Op(op, args) = e else { return None };
        // Literals alone make one value, which wraps or does not.
        if let Some(c) = constant(e) {
            let c = (c - lo).rem_euclid(m as i128) + lo;
            return Some(Stmt::Set(x, Ex::Lit(c)));
        }
        // The model computes in `Int64`: a `UInt64` past it is any value.
        let hi = hi.min(MAX);
        let natural = |e: &Ex| matches!(e, Ex::Var(y) if self.natural.get(*y) == Some(&true));
        let le = |a, b| Ex::Op(Calc::Le, vec![a, b]);
        // `a + c` lies in `Int64` where `a <= hi - c` for `c >= 0`, and
        // `lo - c <= a` for `c < 0`.
        let by = |a: &Ex, c: i128| match c >= 0 {
            true => le(a.clone(), Ex::Lit(hi - c)),
            false => le(Ex::Lit(lo - c), a.clone()),
        };
        let room = match (*op, &args[..]) {
            // A step down from a `UInt64` may still be past `Int64`.
            (Calc::Sub, [a, Ex::Lit(c)]) if hi < every.1 && *c > 0 => {
                let within = [(Ex::Lit(lo + c), a.clone()), (a.clone(), Ex::Lit(hi + c))];
                return Some(Stmt::Block(self.exact_where(x, e, &within, every)));
            }
            (Calc::Add, [a, Ex::Lit(c)] | [Ex::Lit(c), a]) => by(a, *c),
            // A value at least zero has room for a step down, a length's last
            // index.
            (Calc::Sub, [a, Ex::Lit(c)]) if (lo..=0).contains(&-*c) && natural(a) => {
                return Some(Stmt::Set(x, e.clone()))
            }
            (Calc::Sub, [a, Ex::Lit(c)]) => by(a, -*c),
            // Two values at least zero differ by a value of a signed type.
            (Calc::Sub, [a, b]) if lo < 0 && natural(a) && natural(b) => {
                return Some(Stmt::Set(x, e.clone()))
            }
            (Calc::Sub, [a, b]) if natural(b) => {
                let least = Ex::Op(Calc::Add, vec![Ex::Lit(lo), b.clone()]);
                le(least, a.clone())
            }
            (Calc::Add, [a, b]) if natural(a) || natural(b) => {
                let (a, b) = if natural(b) { (a, b) } else { (b, a) };
                let most = Ex::Op(Calc::Sub, vec![Ex::Lit(hi), b.clone()]);
                le(a.clone(), most)
            }
            (Calc::Add | Calc::Sub, [a, b]) if self.mode == Mode::WrapsAll => {
                return Some(self.summed(x, e, *op == Calc::Add, a, b, every));
            }
            (Calc::Mul, [a, Ex::Lit(c)] | [Ex::Lit(c), a]) if *c > 0 => {
                let within = [
                    (Ex::Lit(-(-lo).div_euclid(*c)), a.clone()),
                    (a.clone(), Ex::Lit(hi.div_euclid(*c))),
                ];
                return Some(Stmt::Block(self.exact_where(x, e, &within, every)));
            }
            (Calc::Add | Calc::Sub | Calc::Mul | Calc::Neg, _) => return Some(wrapped),
            _ => return None,
        };
        // A slot no oracle's value passes through holds whether the step has
        // room, so `cmpF` resolves each branch on it.
        let test = self.spare();
        Some(Stmt::Block(vec![
            Stmt::Set(test, room),
            Stmt::Ite(Ex::Var(test), vec![Stmt::Set(x, e.clone())], vec![wrapped]),
        ]))
    }

    /// The rule of record name `r`'s type, where all it states is which of its
    /// fields are equally long.
    fn equal_columns(&self, r: Name) -> Option<Vec<Poly>> {
        let Type::Named(t) = &self.body.names[r.index()].ty else {
            return None;
        };
        let rule = self.contract?.types.get(t.as_str())?.predicate.as_ref()?;
        let pairs = vyrn_frontend::types::predicate_equal_lengths(rule);
        (pairs.len() == crate::elide::conjuncts(rule)).then_some(())?;
        let mut out = Vec::new();
        for (a, b) in pairs {
            let length = |f: &str| {
                let y = self.slots.field(r.index(), f)?;
                let y = if self.slots.list(y) { len_at(y)? } else { y };
                Some(Poly::var(y, 1))
            };
            let past = length(&a)?.plus(&length(&b)?, -1);
            out.extend([past.scale(-1), past]);
        }
        Some(out)
    }

    /// The rule of the validated integer type `t` over name `n`, where its
    /// comparisons are the whole of it.
    fn scalar(&self, n: Name, t: &str) -> Option<Vec<Poly>> {
        let decl = self.contract?.types.get(t)?;
        let (atoms, true) = vyrn_frontend::core::check::scalar_rule(decl)? else {
            return None;
        };
        let polys = atoms.iter().map(|a| {
            let a = a.with(&|_| Some(Val::Name(n)))?;
            atom_polys(&a, self.slots)
        });
        Some(polys.collect::<Option<Vec<_>>>()?.concat())
    }

    /// What the validated integer type of the name `s` binds states of it,
    /// where `s` receives the value from a call or a place. A value the body
    /// computes has a check of its own, which the model reads as one.
    fn ruled(&self, s: &St) -> Option<Stmt> {
        let St::Let(n, Rhs::Call { .. } | Rhs::Read(_)) = s else {
            return None;
        };
        let ps = self.slots.rule(n.index());
        (self.mode != Mode::Shows && !ps.is_empty()).then(|| Stmt::Assume(ps.to_vec(), Vec::new()))
    }

    /// The set of integer `n` to a remainder by a positive literal, what a
    /// whole number of them leaves of the dividend, to a mask by a literal
    /// at least zero, a value from zero to the mask, or to a shift right by a
    /// literal, the whole number of its powers of two in a value at least
    /// zero. A mask one below a power of two leaves such a value's remainder.
    /// `None` for any other `rhs`.
    fn masked(&self, n: Name, rhs: &Rhs) -> Option<Stmt> {
        let Rhs::Prim(Op::Bin(op), args, _) = rhs else {
            return None;
        };
        let ty = &self.body.names[n.index()].ty;
        let (lo, hi) = bounds(ty).filter(|_| *ty != Type::Bool)?;
        // A literal is read at the operation's width.
        let inside = |c: i64| i128::from(c) < hi;
        match (op, &args[..]) {
            (BinOp::Rem, [Val::Name(a), Val::Lit(Lit::Int(d))])
                if self.mode == Mode::WrapsAll && *d >= 1 && inside(*d) =>
            {
                let (a, d) = (Ex::Var(a.index()), *d as i128);
                let whole = Ex::Op(
                    Calc::Mul,
                    vec![Ex::Lit(d), Ex::Div(Box::new(a.clone()), d as u64)],
                );
                let left = Ex::Op(Calc::Sub, vec![a.clone(), whole]);
                // The model computes in `Int64`.
                let within = [(a, Ex::Lit(MAX))];
                let within = &within[..usize::from(hi - 1 > MAX)];
                let every = (if lo < 0 { 1 - d } else { 0 }, d - 1);
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &left,
                    within,
                    every,
                )))
            }
            (BinOp::Shr, [Val::Name(a), Val::Lit(Lit::Int(k))])
                if self.mode == Mode::WrapsAll && (0..63).contains(k) && inside(1 << k) =>
            {
                let a = Ex::Var(a.index());
                let whole = Ex::Div(Box::new(a.clone()), 1 << k);
                let within = [(Ex::Lit(0), a.clone()), (a, Ex::Lit(MAX))];
                let within = &within[..1 + usize::from(hi - 1 > MAX)];
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &whole,
                    within,
                    (lo, hi - 1),
                )))
            }
            (
                BinOp::BitAnd,
                [Val::Name(a), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(a)],
            ) if self.mode == Mode::WrapsAll
                && *c >= 1
                && inside(*c)
                && (*c as u64 + 1).is_power_of_two()
                && *c < i64::MAX =>
            {
                let (a, d) = (Ex::Var(a.index()), *c as i128 + 1);
                let whole = Ex::Op(
                    Calc::Mul,
                    vec![Ex::Lit(d), Ex::Div(Box::new(a.clone()), d as u64)],
                );
                let left = Ex::Op(Calc::Sub, vec![a.clone(), whole]);
                let within = [(Ex::Lit(0), a.clone()), (a, Ex::Lit(MAX))];
                let within = &within[..1 + usize::from(hi - 1 > MAX)];
                Some(Stmt::Block(self.exact_where(
                    n.index(),
                    &left,
                    within,
                    (0, d - 1),
                )))
            }
            (
                BinOp::BitAnd,
                [Val::Name(_), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(_)],
            ) if self.mode != Mode::Shows && *c >= 0 && inside(*c) => {
                Some(Stmt::Set(n.index(), any(Some((0, *c as i128 + 1)))))
            }
            (BinOp::Rem | BinOp::Shr | BinOp::BitAnd, [Val::Name(a), Val::Name(b)])
                if self.mode == Mode::WrapsAll =>
            {
                Some(self.by_signs(*op, n.index(), a.index(), b.index(), (lo, hi)))
            }
            _ => None,
        }
    }

    /// The set of local `x` to the remainder, the shift right or the mask of
    /// local `a` by local `b`: any value, and what the signs of the two bound
    /// it by. A value at least zero bounds each from above, and leaves none
    /// below zero; so does a mask at least zero. A divisor above zero bounds a
    /// remainder. A shift by at least a literal `c` the body compares its count
    /// with is at most a `2^c`th.
    fn by_signs(&self, op: BinOp, x: usize, a: usize, b: usize, every: (i128, i128)) -> Stmt {
        let var = |y| Poly::var(y, 1);
        let over = |hi: Poly| hi.plus(&var(x), -1);
        let assume = |ps: Vec<Poly>| vec![Stmt::Assume(ps, Vec::new())];
        // `then` where local `y` is at least `c`.
        let from = |y: usize, c: i128, then: Vec<Stmt>| match c == 0 && self.natural[y] {
            true => Stmt::Block(then),
            false => self.by_test(
                Ex::Op(Calc::Le, vec![Ex::Lit(c), Ex::Var(y)]),
                then,
                Vec::new(),
            ),
        };
        let mut out = vec![Stmt::Set(x, any(Some(every)))];
        let low = vec![var(x), over(var(a))];
        match op {
            BinOp::Rem => {
                let below = over(var(b)).shift(-1);
                let above = var(x).plus(&var(b), 1).shift(-1);
                out.push(from(b, 1, assume(vec![below, above])));
            }
            BinOp::BitAnd => {
                out.push(from(b, 0, assume(vec![var(x), over(var(b))])));
            }
            _ => {}
        }
        if op == BinOp::Shr {
            for c in self.compared(b) {
                let part = over(var(a)).plus(&var(x), 1 - (1 << c));
                let part = from(b, c, assume(vec![part]));
                out.push(from(a, 0, vec![part]));
            }
        }
        out.push(from(a, 0, assume(low)));
        Stmt::Block(out)
    }

    /// The literals of `1..=62` the body compares local `y` with, at most two.
    fn compared(&self, y: usize) -> Vec<i128> {
        let mut out = Vec::new();
        crate::elide::each_row(&self.body.stmts, &mut |s| {
            let St::Let(_, Rhs::Prim(Op::Bin(op), args, _)) = s else {
                return;
            };
            let ([Val::Name(n), Val::Lit(Lit::Int(c))] | [Val::Lit(Lit::Int(c)), Val::Name(n)]) =
                &args[..]
            else {
                return;
            };
            let orders = matches!(op, BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq);
            let c = i128::from(*c);
            if orders && n.index() == y && (1..=62).contains(&c) && !out.contains(&c) {
                out.push(c);
            }
        });
        out.truncate(2);
        out
    }

    /// The set of local `x` to `e` where each `a <= b` of `within` holds, and
    /// to any value of `lo..=hi` elsewhere.
    fn exact_where(
        &self,
        x: usize,
        e: &Ex,
        within: &[(Ex, Ex)],
        (lo, hi): (i128, i128),
    ) -> Vec<Stmt> {
        let Some(((a, b), rest)) = within.split_first() else {
            return vec![Stmt::Set(x, e.clone())];
        };
        let test = self.spare();
        vec![
            Stmt::Set(test, Ex::Op(Calc::Le, vec![a.clone(), b.clone()])),
            Stmt::Ite(
                Ex::Var(test),
                self.exact_where(x, e, rest, (lo, hi)),
                vec![Stmt::Set(x, any(Some((lo, hi + 1))))],
            ),
        ]
    }

    /// The set of local `x` to `e`, the sum of `a` and `b` where `add` and
    /// their difference elsewhere, by the sign of `b`: each room it is tested
    /// against lies in `Int64` itself.
    fn summed(&self, x: usize, e: &Ex, add: bool, a: &Ex, b: &Ex, every: (i128, i128)) -> Stmt {
        let (lo, hi) = (every.0, every.1.min(MAX));
        let room = |op, end| match end {
            0 if op == Calc::Add => b.clone(),
            _ => Ex::Op(op, vec![Ex::Lit(end), b.clone()]),
        };
        // For `b >= 0` a sum may pass `hi` and a difference `lo`.
        let most = |room| (a.clone(), room);
        let least = |room| (room, a.clone());
        let (up, down) = match add {
            true => (vec![most(room(Calc::Sub, hi))], least(room(Calc::Sub, lo))),
            false => {
                let mut up = vec![least(room(Calc::Add, lo))];
                up.extend((hi < every.1).then(|| most(Ex::Lit(hi))));
                (up, most(room(Calc::Add, hi)))
            }
        };
        let test = self.spare();
        Stmt::Block(vec![
            Stmt::Set(test, Ex::Op(Calc::Le, vec![Ex::Lit(0), b.clone()])),
            Stmt::Ite(
                Ex::Var(test),
                self.exact_where(x, e, &up, every),
                self.exact_where(x, e, &[down], every),
            ),
        ])
    }

    /// The slot of the array `p` names.
    fn of(&self, p: &Place) -> Result<usize, Unfit> {
        match p {
            Place::Name(n) if self.view(*n).is_some() => {
                Err("an element of an array of arrays read whole")
            }
            Place::Name(n) if self.slots.list(n.index()) => Ok(self.root[n.index()]),
            _ => Err("a read of a place other than an array name"),
        }
    }

    /// A clause's `polys` with the length of each name that holds one in its
    /// slot ([`Arrays::views`]) read there. An error where the clause reads
    /// such a name otherwise: no slot holds its elements, and its own slot
    /// is no value of it.
    fn view_lengths(&self, polys: Vec<Poly>) -> Result<Vec<Poly>, Unfit> {
        const PAST: Unfit = "a clause of an element of an array of arrays";
        let view = |a: usize| self.views.get(a).is_some_and(Option::is_some);
        let slot = |c: usize| match atomic(c) {
            Atomic::Read { a, .. } if view(a) && len_at(a) == Some(c) => a,
            _ => c,
        };
        let past = |c: usize| match atomic(c) {
            Atomic::Local(x) => view(x),
            Atomic::Read { a, .. } => view(a) && len_at(a) != Some(c),
        };
        let read = |p: Poly| {
            let whole = p.ts.keys().flatten().any(|c| match rel_parts(*c) {
                Some((_, x, y)) => past(x) || past(y),
                None => past(*c),
            });
            match whole {
                true => Err(PAST),
                false => p.rename(slot).ok_or(PAST),
            }
        };
        polys.into_iter().map(read).collect()
    }

    /// The type of the elements of the inner array name `n` holds, if it
    /// holds one.
    fn view(&self, n: Name) -> Option<&Type> {
        self.views.get(n.index())?.as_ref()
    }

    /// The array of lengths of the array of arrays `p` names.
    fn nested_of(&self, p: &Place) -> Option<usize> {
        let a = self.of(p).ok()?;
        self.slots.nested(a).is_some().then_some(a)
    }

    /// The length of inner array `p`, an element of an array of arrays: one
    /// a name holds, or one at an index.
    fn inner_len(&self, p: &Place) -> Option<Ex> {
        match p {
            Place::Name(n) => self.view(*n).map(|_| Ex::Var(n.index())),
            Place::Elem(q, i) => {
                let a = self.nested_of(q)?;
                Some(Ex::Get(a, Box::new(self.index(self.val(i).ok()?))))
            }
            Place::Field(q, f) => self.field_list(q, f).map(|(x, _)| Ex::Var(x)),
            _ => None,
        }
    }

    /// The slot of field `f` of the record `p` names, a string or an array,
    /// which holds its length, and the type of its elements.
    fn field_list(&self, p: &Place, f: &str) -> Option<(usize, &Type)> {
        let (r, prefix) = path(p)?;
        let name = format!("{prefix}{f}");
        let (x, g) = self.slots.fields(r.index()).find(|(_, g)| g.name == name)?;
        (bounds(&g.ty).is_none()).then_some(())?;
        Some((x, self.slots.list_elem(&g.ty)?))
    }

    /// The type of the elements of inner array `p`.
    fn inner_elem(&self, p: &Place) -> Option<&Type> {
        match p {
            Place::Name(n) => self.view(*n),
            Place::Elem(q, _) => self.slots.nested(self.nested_of(q)?),
            Place::Field(q, f) => self.field_list(q, f).map(|(_, t)| t),
            _ => None,
        }
    }

    /// The facts the walk holds at the head of the loop at `site`
    /// ([`Body::heads`]), each where the model reads every term.
    /// The value of an array is each of its elements, at [`Slots::bound`].
    fn heads(&self, site: NodeId) -> Vec<Poly> {
        let mut out = Vec::new();
        for (_, terms) in self.body.heads.iter().filter(|(at, _)| *at == site) {
            let mut fact = Some(Poly::constant(0));
            for t in terms {
                // The walk names an array by the name it reads it under,
                // the model by the array it borrows; a name that holds an
                // element of an array of arrays holds its length itself.
                let term = |k: i64, n: Name, len: bool| {
                    let root = self.root[n.index()];
                    if !len && self.slots.words(root) {
                        let at = get_at(self.elems_of(&Place::Name(n))?, self.slots.bound())?;
                        return Some(Poly::var(at, i128::from(k)));
                    }
                    let part = (len && self.view(n).is_none()).then(|| prelude::LENGTH.to_string());
                    let of = Val::Name(Name(root as u32));
                    operand_poly(k, &Operand { of, part }, self.slots, None)
                };
                match *t {
                    HeadTerm::Val(k, n) => {
                        fact = fact.zip(term(k, n, false)).map(|(f, p)| f.plus(&p, 1))
                    }
                    HeadTerm::Len(k, n) => {
                        fact = fact.zip(term(k, n, true)).map(|(f, p)| f.plus(&p, 1))
                    }
                    HeadTerm::Ge(c) => {
                        out.extend(fact.map(|f| f.shift(i128::from(c))));
                        fact = Some(Poly::constant(0));
                    }
                }
            }
        }
        out
    }

    /// The length a push or a store of array name `v` puts in an array of
    /// lengths.
    fn length_of(&self, v: Name) -> Result<Ex, Unfit> {
        match self.view(v) {
            Some(_) => Ok(Ex::Var(v.index())),
            None if self.slots.list(v.index()) => Ok(Ex::Len(self.root[v.index()])),
            None => Err("an element of an array of arrays other than an array"),
        }
    }

    /// [`Arrays::length_of`] `v` as a slot takes it. An array's own length
    /// has no window the typing reads, so a slot it is set to would lose the
    /// typing's `0..=MAX`, and so would each slot that one is set to: where
    /// the rows bound the length, the value states the window.
    fn bounded(&self, v: Name) -> Result<Ex, Unfit> {
        Ok(match self.length_of(v)? {
            Ex::Len(a) if self.sized.contains(&a) => {
                Ex::Fit(0, MAX as u128 + 1, Box::new(Ex::Len(a)))
            }
            len => len,
        })
    }

    /// The pop of the array `p` names: of each of its arrays.
    fn pop(&self, p: &Place) -> Result<Stmt, Unfit> {
        let a = self.of(p)?;
        let lists = self.slots.lists(a).into_iter();
        Ok(Stmt::Block(lists.map(|(l, _)| Stmt::Pop(l)).collect()))
    }

    /// The array, the place and, for a store, the value of a builtin that
    /// answers the element it takes out of an array: it stores another there
    /// ([`Flow::Write`]) or moves the last one there ([`Flow::SwapOut`]).
    fn displaces<'b>(
        &self,
        callee: &str,
        args: &'b [Passed],
    ) -> Option<(Cow<'b, Place>, &'b Val, Option<&'b Val>)> {
        let value = |k: usize| match &args.get(k)?.0 {
            Arg::Val(v) => Some(v),
            Arg::Place(_) => None,
        };
        let place = |k: usize| match &args.get(k)?.0 {
            Arg::Place(p) => Some(Cow::Borrowed(p)),
            Arg::Val(Val::Name(n)) => Some(Cow::Owned(Place::Name(*n))),
            Arg::Val(Val::Lit(_)) => None,
        };
        prelude::flows(callee).iter().find_map(|f| match *f {
            Flow::Write { arr, at, elem } => Some((place(arr)?, value(at)?, Some(value(elem)?))),
            Flow::SwapOut { arr, at } => Some((place(arr)?, value(at)?, None)),
            _ => None,
        })
    }

    /// Name `n` as element `i` of the array `p` names, where `v` then lies, or
    /// the last element, which its place loses.
    fn displaced(&mut self, n: Name, p: &Place, i: &Val, v: Option<&Val>) -> Result<Stmt, Unfit> {
        const PAST: Unfit = "an element taken out that is more than a word";
        let a = self.of(p)?;
        // Of an array whose elements no slot holds, only the length moves.
        let elem = Place::Elem(Box::new(p.clone()), i.clone());
        if self.unheld(&elem) && !self.slots.elem_word(a) {
            let any = self.havoc(n, true).ok_or(PAST)?;
            let pop = v.is_none().then_some(Stmt::Pop(a));
            return Ok(Stmt::Block(std::iter::once(any).chain(pop).collect()));
        }
        let i = self.index(self.val(i)?);
        let at = Box::new(i.clone());
        let last = |l| Ex::Get(l, Box::new(Ex::Op(Calc::Sub, vec![Ex::Len(l), Ex::Lit(1)])));
        let parts: Vec<(usize, usize, Ex)> = match v {
            _ if self.whole(n) => {
                let takes = self.by_field(p, n)?.into_iter();
                let gives = match v {
                    Some(Val::Name(r)) => self.by_field(p, *r)?,
                    Some(_) => return Err(PAST),
                    None => Vec::new(),
                };
                (takes.enumerate())
                    .map(|(k, (l, x))| {
                        (
                            l,
                            x,
                            gives.get(k).map_or_else(|| last(l), |(_, y)| Ex::Var(*y)),
                        )
                    })
                    .collect()
            }
            // An array of arrays holds the length of each.
            _ if self.slots.list(n.index()) && self.slots.nested(a).is_some() => {
                let put = match v {
                    Some(Val::Name(m)) => self.bounded(*m)?,
                    Some(_) => return Err(PAST),
                    None => last(a),
                };
                self.views[n.index()] = self.slots.nested(a).cloned();
                vec![(a, n.index(), put)]
            }
            _ if !self.slots.array(a) || self.slots.list(n.index()) => return Err(PAST),
            Some(v) => {
                let w = match p {
                    Place::Name(m) => self.slots.elem_window(m.index()),
                    _ => None,
                };
                vec![(a, n.index(), val(v, self.slots, w)?)]
            }
            None => vec![(a, n.index(), last(a))],
        };
        let mut out = Vec::new();
        for (l, x, put) in parts {
            out.push(Stmt::Set(x, Ex::Get(l, at.clone())));
            out.push(Stmt::Store(l, i.clone(), put));
            out.extend(v.is_none().then_some(Stmt::Pop(l)));
        }
        Ok(Stmt::Block(out))
    }

    /// The array of field `f` of the elements of the array of records `p`
    /// names.
    fn list_of(&self, p: &Place, f: &str) -> Result<usize, Unfit> {
        let a = self.of(p)?;
        (self.slots.list_of(a, f)).ok_or("a field of an element other than a record's")
    }

    /// Each array of the array of records `p` names, with the slot of the
    /// same field of record name `r`.
    fn by_field(&self, p: &Place, r: Name) -> Result<Vec<(usize, usize)>, Unfit> {
        let a = self.of(p)?;
        if !self.slots.records(a) {
            return Err("a record in an array other than of records");
        }
        let lists = self.slots.lists(a).into_iter();
        lists
            .map(|(l, f)| {
                let f = f.ok_or("an array of records with a word")?;
                let x = self.slots.field(r.index(), &f.name);
                Ok((l, x.ok_or("a record of a type other than its array's")?))
            })
            .collect()
    }

    fn obliges(&self) -> bool {
        self.contract.is_some_and(|c| c.oblige)
    }

    /// The record invariants of name `x` over its slots: of its type's
    /// declaration and of each record field's, less any naming a field the
    /// model does not hold.
    fn invariant(&self, x: usize) -> Vec<Poly> {
        let of = self.contract.map(|c| c.contracts);
        self.invariants(of, x, "").into_iter().flatten().collect()
    }

    /// The check that the part of name `x` whose fields' flat names start
    /// with `part` holds its record invariants, the whole name for an empty
    /// `part`. One the model cannot state fails, so no body shows an
    /// invariant it left unread.
    fn showing(&self, x: usize, part: &str) -> Option<Stmt> {
        let of = self.contract.map(|c| c.shows);
        let ps: Vec<Poly> = (self.invariants(of, x, part).into_iter())
            .map(|p| p.unwrap_or(Poly::constant(-1)))
            .collect();
        (!ps.is_empty()).then(|| self.goals(ps))
    }

    /// Each record invariant `of` gives the records of name `x` under the
    /// flat prefix `part`, `None` for one naming a field the model does not
    /// hold.
    fn invariants(&self, of: Option<&Contracts>, x: usize, part: &str) -> Vec<Option<Poly>> {
        let (Some(c), Some(of)) = (self.contract, of.filter(|c| !c.is_empty())) else {
            return Vec::new();
        };
        let Some(info) = self.body.names.get(x) else {
            return Vec::new();
        };
        let record = matches!(self.slots.kind(x), Kind::Record { .. });
        let mut decls = Vec::new();
        record_decls(&info.ty, c.types, "", &mut decls);
        let mut out = Vec::new();
        decls.retain(|(prefix, _)| prefix.starts_with(part));
        for (prefix, d) in decls {
            for inv in of.of.get(&d).into_iter().flatten() {
                if !record {
                    out.push(None);
                    continue;
                }
                out.push(inv.iter().try_fold(Poly::constant(0), |p, (part, k)| {
                    let at = match part {
                        Part::One => return Some(p.shift(i128::from(*k))),
                        Part::Val(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            (!self.slots.list(y)).then_some(y)?
                        }
                        Part::Len(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            match self.slots.list(y) {
                                true => len_at(y)?,
                                // A field of a string or an array of words
                                // holds its length.
                                false => y,
                            }
                        }
                        Part::Elem(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            get_at(self.tracked(y)?, self.slots.bound())?
                        }
                    };
                    Some(p.plus(&Poly::var(at, i128::from(*k)), 1))
                }));
            }
        }
        out
    }

    /// Whether a record value at place `p` is held by no name: an element,
    /// a key's value or module state, or a field of one.
    fn held_elsewhere(p: &Place) -> bool {
        match p {
            Place::Name(_) => false,
            Place::Field(b, _) => Self::held_elsewhere(b),
            Place::Elem(..) | Place::Key(..) | Place::Global(_) => true,
        }
    }

    /// The type of place `p`, a named array's as the array; `None` for a place
    /// of module state or a key.
    fn place_type(&self, p: &Place) -> Option<Type> {
        let types = self.contract?.types;
        let ty = match p {
            Place::Name(n) => self.body.names[n.index()].ty.clone(),
            Place::Elem(b, _) => match self.place_type(b)? {
                t if t.as_intrinsic().is_some() => t.as_intrinsic()?.1.clone(),
                t => t.array_of()?.clone(),
            },
            Place::Field(b, f) => {
                let fs = record_fields(&self.place_type(b)?, types)?;
                fs.into_iter().find(|x| &x.name == f)?.ty
            }
            Place::Key(..) | Place::Global(_) => return None,
        };
        let array = |t: &Type| t.array_of().is_some() || t.as_intrinsic().is_some();
        let base = vyrn_frontend::types::resolved(&ty, types);
        Some(match array(&base) {
            true => base.into_owned(),
            false => ty,
        })
    }

    /// The declaration of the record whose field place `p` writes, where
    /// the model can name it; `None` for a place of module state or a key.
    fn written_decl(&self, p: &Place) -> Option<Option<String>> {
        let Place::Field(b, _) = p else {
            return Some(None);
        };
        match self.place_type(b) {
            Some(Type::Named(d) | Type::App(vyrn_frontend::ast::Head::Decl(d), _)) => {
                Some(Some(d.to_string()))
            }
            Some(_) => Some(None),
            None => None,
        }
    }

    /// What row `s` must show of the record invariants before it runs: each
    /// record name it hands on or passes to a call holds its type's, and a
    /// write into a field of a record no name holds shows nothing of it, so
    /// it obliges what no proof closes where that record's type has any.
    fn obliged(&mut self, s: &St) -> Vec<Stmt> {
        let Some(c) = self.contract else {
            return Vec::new();
        };
        let mut names = Vec::new();
        let mut parts = Vec::new();
        let mut broken = false;
        let mut place = |p: &Place, writes: bool| {
            // A write into an element of the field breaks what bounds each.
            let mut of = p;
            while let Place::Elem(q, _) = of {
                of = q;
            }
            let inside = of != p;
            let counts = |v: &Vec<Invariant>| {
                let elem = |i: &Invariant| i.iter().any(|(p, _)| matches!(p, Part::Elem(_)));
                v.iter().any(|i| !inside || elem(i))
            };
            if writes && Self::held_elsewhere(of) && matches!(of, Place::Field(..)) {
                broken |= match self.written_decl(of) {
                    Some(Some(d)) => c.shows.of.get(&d).is_some_and(counts),
                    Some(None) => false,
                    None => c.shows.of.values().any(counts),
                };
            }
        };
        match s {
            // A record parameter must hold its invariants again where the
            // body returns: a write may have changed it.
            St::Return { .. } => names.extend(&self.body.params),
            St::Store { place: p, .. } => place(p, true),
            St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } => {
                for (a, cap) in args {
                    match a {
                        Arg::Val(Val::Name(n)) => names.push(*n),
                        Arg::Place(Place::Name(n)) => names.push(*n),
                        // The callee sees the field alone.
                        Arg::Place(p) if !Self::held_elsewhere(p) => {
                            parts.extend(p.root().zip(field_path(p)))
                        }
                        Arg::Place(p) => place(p, *cap == vyrn_frontend::ast::Capability::Modify),
                        Arg::Val(_) => {}
                    }
                }
            }
            // A stored lambda reads its captures as they are here.
            St::Let(_, Rhs::Prim(vyrn_frontend::core::Op::Closure(_), caps, _)) => {
                names.extend(caps.iter().filter_map(|v| match v {
                    Val::Name(n) => Some(*n),
                    Val::Lit(_) => None,
                }));
            }
            _ => {}
        }
        s.operands(&mut |v, u| {
            if let (Val::Name(n), Use::Hand) = (v, u) {
                names.push(*n);
            }
        });
        names.sort();
        names.dedup();
        names.retain(|n| self.dirty[n.index()] && !self.shown[n.index()]);
        parts.retain(|(n, _)| self.dirty[n.index()] && !self.shown[n.index()]);
        for n in &names {
            self.shown[n.index()] = true;
        }
        let whole = names.iter().map(|n| (*n, String::new()));
        let mut out: Vec<Stmt> = (whole.chain(parts))
            .filter_map(|(n, part)| self.showing(n.index(), &part))
            .collect();
        if broken {
            out.push(Stmt::Check(
                vec![Poly::constant(-1)],
                Raises::Where,
                Vec::new(),
            ));
        }
        out.extend(self.entry_shown(s));
        if let St::Return { value, is_try, .. } = s {
            let value = value.as_ref().filter(|_| !is_try);
            out.extend(self.post_shown(value));
            out.extend(self.keeps_shown(value));
        }
        out
    }

    /// What a call of a body with entry facts shows of its arguments: each
    /// fact over the argument values and lengths.
    fn entry_shown(&self, s: &St) -> Option<Stmt> {
        use crate::facts::Term;
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            return None;
        };
        let Rhs::Call { args, .. } = rhs else {
            return None;
        };
        let contracts = self.contract?.shows;
        let g = contracts.runs(rhs)?;
        let facts = contracts.pre.get(&g)?;
        let arg = |t: &Term| -> Option<Poly> {
            let k = t.name()?.index().checked_sub(1)?;
            let a = match &args.get(k)?.0 {
                Arg::Val(v) => v.clone(),
                Arg::Place(Place::Name(m)) => Val::Name(*m),
                Arg::Place(_) => return None,
            };
            self.arg_poly(g, k, t, &a)
        };
        Some(self.facts_shown(facts, arg))
    }

    /// The array that holds the elements of field slot `y`, if one does.
    fn tracked(&self, y: usize) -> Option<usize> {
        self.fields.contains(&y).then_some(y)
    }

    /// The array that holds the elements of the integer array at `p`, if one
    /// does.
    fn elems_of(&self, p: &Place) -> Option<usize> {
        match p {
            Place::Name(n) if self.view(*n).is_some() => self.holds[n.index()],
            Place::Name(n) if self.slots.words(n.index()) => Some(self.root[n.index()]),
            Place::Field(q, f) => self.tracked(self.field_list(q, f)?.0),
            _ => None,
        }
    }

    /// Array `a` holds any elements, as many as slot `x` says.
    fn any_elems(&self, a: usize, x: usize) -> Vec<Stmt> {
        vec![Stmt::Forget(a), Stmt::Assume(tied(a, x), Vec::new())]
    }

    /// Array `a` holds the elements of `from`, as many as slot `x` says, or
    /// any where no array holds them.
    fn elems_from(&self, a: usize, x: usize, from: Option<usize>) -> Vec<Stmt> {
        if from == Some(a) {
            return Vec::new();
        }
        let mut out = self.any_elems(a, x);
        out.extend(self.elems_same(a, from));
        out
    }

    /// Each element of array `a` is the one of `from` at its index.
    fn elems_same(&self, a: usize, from: Option<usize>) -> Option<Stmt> {
        let k = self.slots.bound();
        let d = Poly::var(get_at(a, k)?, 1).plus(&Poly::var(get_at(from?, k)?, 1), -1);
        let same = Quant {
            any: false,
            k,
            lo: Poly::constant(0),
            hi: Poly::var(len_at(a)?, 1),
            inner: Vec::new(),
            body: vec![d.scale(-1), d],
            guard: Vec::new(),
        };
        Some(Stmt::Assume(Vec::new(), vec![same]))
    }

    /// Array `x` of a name whose slot holds its length holds the elements of
    /// `from`, or any, and no other name's row writes it.
    fn elems_own(&mut self, x: usize, from: Option<usize>) -> Vec<Stmt> {
        if !self.fresh.contains(&x) {
            self.fresh.push(x);
        }
        self.elems_from(x, x, from)
    }

    /// Row `s` where it reads or writes an element of an integer array whose
    /// name's or field's slot holds its length and whose elements an array
    /// holds.
    fn element(&mut self, s: &St) -> Option<Stmt> {
        let beside = |p: &Place| match p {
            Place::Name(n) => self.view(*n).is_some(),
            _ => true,
        };
        match s {
            St::Let(n, Rhs::Read(Place::Elem(p, i))) if beside(p) => {
                let a = self.elems_of(p)?;
                let i = self.index(self.val(i).ok()?);
                Some(Stmt::Set(n.index(), Ex::Get(a, Box::new(i))))
            }
            St::Store {
                place: Place::Elem(p, i),
                value,
                ..
            } if beside(p) => {
                let a = self.elems_of(p)?;
                let v = val(value, self.slots, self.slots.elem_type(a).and_then(window));
                Some(match (self.val(i), v) {
                    (Ok(i), Ok(v)) => Stmt::Store(a, i, v),
                    _ => Stmt::Block(self.any_elems(a, self.length_slot(p)?)),
                })
            }
            _ => None,
        }
    }

    /// The slot that holds the length of the array at `p`.
    fn length_slot(&self, p: &Place) -> Option<usize> {
        match p {
            Place::Name(n) => self.view(*n).map(|_| n.index()),
            Place::Field(q, f) => self.field_list(q, f).map(|(x, _)| x),
            _ => None,
        }
    }

    /// The elements row `s` leaves in each array beside a slot that holds
    /// its length: the ones it moves, or any where the model reads no more.
    fn elems_after(&mut self, s: &St) -> Vec<Stmt> {
        let mut out = Vec::new();
        if self.contract.is_none() {
            return out;
        }
        // Every tracked field of name `x` whose flat name `of` admits, from
        // the array `from` gives for that name.
        let fields = |m: &Self, x: Name, from: &dyn Fn(&str) -> Option<usize>| {
            let of: Vec<(usize, String)> = (m.slots.fields(x.index()))
                .filter(|(y, _)| m.fields.contains(y))
                .map(|(y, f)| (y, f.name.clone()))
                .collect();
            of.into_iter()
                .flat_map(|(y, f)| m.elems_from(y, y, from(&f)))
                .collect::<Vec<_>>()
        };
        let field = |m: &Self, x: Name, f: &str| m.tracked(m.slots.field(x.index(), f)?);
        match s {
            St::Let(n, rhs) if self.slots.words(n.index()) && self.view(*n).is_some() => {
                let x = n.index();
                let whole = self.once[x] && !self.reassigned[x] && self.needed[x];
                let of = |m: &Self, p: &Place| m.elems_of(p).filter(|_| whole);
                // An array a name is stored over holds its own elements, so
                // only a borrow, which ends before the store, may share them.
                let moves = |m: &Self, v: &Arg| match v {
                    Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) => m.own[n.index()],
                    _ => false,
                };
                let from = match rhs {
                    Rhs::Read(p) | Rhs::Take(p) if self.own[x] => Some(self.elems_of(p)),
                    Rhs::Val(v @ Val::Name(m))
                        if self.own[x] || moves(self, &Arg::Val(v.clone())) =>
                    {
                        Some(self.elems_of(&Place::Name(*m)))
                    }
                    Rhs::Call { callee, args, .. } if whole || self.own[x] => {
                        match prelude::shape_map(callee, args) {
                            ShapeMap::Copies(k) => match args.get(k) {
                                Some((Arg::Val(Val::Name(m)), _)) => {
                                    self.elems_of(&Place::Name(*m)).map(Some)
                                }
                                Some((Arg::Place(p), _)) => self.elems_of(p).map(Some),
                                _ => None,
                            },
                            _ => None,
                        }
                    }
                    _ => None,
                };
                self.holds[x] = match rhs {
                    _ if from.is_some() => {
                        out.extend(self.elems_own(x, from.flatten()));
                        Some(x)
                    }
                    Rhs::Read(p) => of(self, p),
                    Rhs::Val(Val::Name(m)) => of(self, &Place::Name(*m)),
                    Rhs::Take(p) => of(self, p).filter(|a| self.stable.contains(a)),
                    Rhs::Call { callee, args, .. } if pushes(callee) => match &args[..] {
                        [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] => {
                            let mut a =
                                of(self, &Place::Name(*m)).filter(|_| self.view(*m).is_some());
                            if let Some(from) = a.filter(|_| self.own[m.index()]) {
                                if !self.fresh.contains(&x) {
                                    self.fresh.push(x);
                                }
                                let of = len_at(x).zip(len_at(from));
                                let of =
                                    of.map(|(x, y)| Poly::var(x, 1).plus(&Poly::var(y, 1), -1));
                                out.push(Stmt::Forget(x));
                                out.extend(
                                    of.map(|d| Stmt::Assume(vec![d.scale(-1), d], Vec::new())),
                                );
                                out.extend(self.elems_same(x, Some(from)));
                                a = Some(x);
                            }
                            if let Some(a) = a {
                                let w = self.slots.elem_type(a).and_then(window);
                                let v = match v {
                                    Arg::Val(v) => val(v, self.slots, w).ok(),
                                    Arg::Place(Place::Name(x)) => Some(Ex::Var(x.index())),
                                    Arg::Place(_) => None,
                                };
                                match v {
                                    Some(v) => out.push(Stmt::Push(a, v)),
                                    None => out.extend(self.any_elems(a, x)),
                                }
                            }
                            a
                        }
                        _ => None,
                    },
                    Rhs::Call { .. } if whole && self.bounds_result(rhs) => {
                        out.extend(self.elems_own(x, None));
                        Some(x)
                    }
                    _ if self.own[x] => {
                        out.extend(self.elems_own(x, None));
                        Some(x)
                    }
                    _ => None,
                };
            }
            St::Let(n, rhs) if self.slots.record(n.index()) => {
                let from = |f: &str| match rhs {
                    Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)) => field(self, *m, f),
                    Rhs::Make(Ctor::Record(_, fs), vs) => {
                        let (head, rest) = match f.split_once('.') {
                            Some((head, rest)) => (head, Some(rest)),
                            None => (f, None),
                        };
                        let Val::Name(m) = vs.get(fs.iter().position(|g| *g == head)?)? else {
                            return None;
                        };
                        match rest {
                            Some(rest) => field(self, *m, rest),
                            None => self.elems_of(&Place::Name(*m)),
                        }
                    }
                    _ => None,
                };
                out.extend(fields(self, *n, &from));
            }
            St::Store { place, value, .. } => {
                if let (Some((n, prefix)), false) = (path(place), self.fields.is_empty()) {
                    // The field itself, or each field of the record there.
                    let whole = prefix.strip_suffix('.').unwrap_or(&prefix);
                    let of: Vec<(usize, String)> = (self.slots.fields(n.index()))
                        .filter(|(y, f)| {
                            self.fields.contains(y)
                                && (f.name == whole || f.name.starts_with(&prefix))
                        })
                        .map(|(y, f)| (y, f.name.clone()))
                        .collect();
                    for (y, f) in of {
                        let from = match value {
                            Val::Name(m) if f == whole => self.elems_of(&Place::Name(*m)),
                            Val::Name(m) => field(self, *m, &f[prefix.len()..]),
                            Val::Lit(_) => None,
                        };
                        out.extend(self.elems_from(y, y, from));
                    }
                }
                if let (Place::Name(n), Val::Name(m)) = (place, value) {
                    let mine = self.holds[n.index()].filter(|_| self.view(*n).is_some());
                    let from = self.elems_of(&Place::Name(*m));
                    if let Some(a) = mine.filter(|a| from != Some(*a)) {
                        let from = from.filter(|_| self.own[n.index()]);
                        out.extend(self.elems_from(a, n.index(), from));
                    }
                }
            }
            _ => {}
        }
        // A call leaves any elements in what it modifies.
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if *cap != vyrn_frontend::ast::Capability::Modify {
                    continue;
                }
                let p = match a {
                    Arg::Val(Val::Name(n)) => Place::Name(*n),
                    Arg::Place(p) => p.clone(),
                    Arg::Val(Val::Lit(_)) => continue,
                };
                out.extend(self.elems_modified(&p));
            }
        }
        out
    }

    /// Any elements in each array beside a slot of what `p` names a part of.
    fn elems_modified(&self, p: &Place) -> Vec<Stmt> {
        let mut p = p;
        while let Place::Elem(q, _) | Place::Key(q, _) = p {
            p = q;
        }
        if let Place::Name(n) = p {
            let a = self.holds[n.index()].filter(|_| self.view(*n).is_some());
            if let Some(a) = a {
                return self.any_elems(a, n.index());
            }
        }
        let Some((n, prefix)) = path(p) else {
            return Vec::new();
        };
        let whole = prefix.strip_suffix('.').unwrap_or(&prefix);
        let under = |f: &Field| f.name == whole || f.name.starts_with(&prefix);
        (self.slots.fields(n.index()))
            .filter(|(y, f)| self.fields.contains(y) && under(f))
            .flat_map(|(y, _)| self.any_elems(y, y))
            .collect()
    }

    /// The slots for what is kept of parameter `k`: this body's own, or, where
    /// `call`, a callee's. `None` past [`MARKED`] and where ghosts take them.
    fn marks(&self, k: usize, call: bool) -> Option<Marks> {
        (k < MARKED && self.ghosts.known.is_empty()).then_some(())?;
        // The last two serve [`Arrays::spare`] and [`Arrays::goals`].
        let of = 3 * (k + usize::from(call) * MARKED);
        let last = self.slots.ghost + GHOSTS + REGHOSTS - 3 - of;
        Some(Marks {
            least: last,
            most: last - 1,
            length: last - 2,
        })
    }

    /// `least <= e` and `e <= most` for each element `e` of array `a`.
    fn between(&self, a: usize, m: Marks) -> Option<Vec<Poly>> {
        let e = Poly::var(get_at(a, self.slots.bound())?, 1);
        let least = e.plus(&Poly::var(m.least, 1), -1);
        Some(vec![least, Poly::var(m.most, 1).plus(&e, -1)])
    }

    /// What this body must keep of its parameters, each with the parameter
    /// and the slots it takes.
    fn keeps(&self) -> Vec<(Keep, Option<(Name, Marks)>)> {
        let of = (self.contract.filter(|c| c.oblige).zip(self.body.id))
            .and_then(|(c, f)| c.shows.keeps.get(&f));
        (of.into_iter().flatten())
            .map(|k| {
                let j = k.param();
                (
                    *k,
                    self.body.params.get(j).copied().zip(self.marks(j, false)),
                )
            })
            .collect()
    }

    /// Where the body starts, each element of a parameter it keeps lies
    /// between any two marks that hold of all, and its length is its mark.
    fn keeps_marked(&self) -> Vec<Stmt> {
        let mut ps = Vec::new();
        for (k, of) in self.keeps() {
            let Some((p, m)) = of else { continue };
            let p = Place::Name(p);
            match k {
                Keep::Elems(_) | Keep::Result(_) => ps.extend(
                    self.elems_of(&p)
                        .and_then(|a| self.between(a, m))
                        .into_iter()
                        .flatten(),
                ),
                Keep::Fields(..) | Keep::Longer(..) => {}
                Keep::Grows(_) | Keep::Shrinks(_) => {
                    ps.extend(self.length_moves(&p, m).into_iter().flatten())
                }
            }
        }
        for (x, m) in self.own_longer().into_iter().flatten().flatten() {
            let past = Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            ps.extend([past.scale(-1), past]);
        }
        for k in 0..self.body.params.len() {
            let p = Place::Name(self.body.params[k]);
            let m = self.steady(self.body.id, k).then(|| self.marks(k, false));
            ps.extend(
                m.flatten()
                    .and_then(|m| self.length_moves(&p, m))
                    .into_iter()
                    .flatten(),
            );
        }
        match ps.is_empty() {
            true => Vec::new(),
            false => vec![self.given(ps)],
        }
    }

    /// Whether the facts `f` shows read the length of its parameter `k` as it
    /// was at entry.
    fn steady(&self, f: Option<FnId>, k: usize) -> bool {
        (self.contract.zip(f)).is_some_and(|(c, f)| c.contracts.steady.contains(&(f, k)))
    }

    /// How far the length of the array at `p` lies past its mark, and short
    /// of it.
    fn length_moves(&self, p: &Place, m: Marks) -> Option<[Poly; 2]> {
        let len = match p {
            Place::Name(n) => self.length_of(*n).ok()?,
            p => Ex::Var(self.length_slot(p)?),
        };
        let past = crate::vcgen::ex_poly(&len)?.plus(&Poly::var(m.length, 1), -1);
        Some([past.clone(), past.scale(-1)])
    }

    /// What a return of `value` shows of what the body keeps.
    fn keeps_shown(&self, value: Option<&Val>) -> Vec<Stmt> {
        let mut ps = Vec::new();
        for (k, of) in self.keeps() {
            // Its model shows it whole ([`leaves_fields`]).
            if matches!(k, Keep::Fields(..) | Keep::Longer(..)) {
                continue;
            }
            let goal = of.and_then(|(p, m)| {
                let p = Place::Name(p);
                match k {
                    Keep::Elems(_) => self.between(self.elems_of(&p)?, m),
                    Keep::Result(_) => {
                        let Val::Name(v) = value? else { return None };
                        self.between(self.elems_of(&Place::Name(*v))?, m)
                    }
                    Keep::Grows(_) => Some(vec![self.length_moves(&p, m)?[0].clone()]),
                    Keep::Shrinks(_) => Some(vec![self.length_moves(&p, m)?[1].clone()]),
                    Keep::Fields(..) | Keep::Longer(..) => None,
                }
            });
            ps.extend(goal.unwrap_or_else(|| vec![Poly::constant(-1)]));
        }
        for of in self.own_longer() {
            let past = |(x, m)| Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            let goal = of.map(|of| of.into_iter().map(past).collect());
            ps.extend(goal.unwrap_or_else(|| vec![Poly::constant(-1)]));
        }
        match ps.is_empty() {
            true => Vec::new(),
            false => vec![self.goals(ps)],
        }
    }

    /// The slot of the length of each field a [`Keep::Longer`] of `ks` names,
    /// in the record at the place `at` says its parameter is, and the slot
    /// that marks it: of a call's argument where `call`. `None` for one the
    /// model holds no such slot of, or past [`LONGER`].
    fn longer(
        &self,
        ks: impl IntoIterator<Item = Keep>,
        at: impl Fn(usize) -> Option<Place>,
        call: bool,
    ) -> Vec<Option<Vec<(usize, usize)>>> {
        let mut marks = 0..LONGER;
        let first = self.slots.ghost + OLDS + usize::from(call) * LONGER;
        (ks.into_iter())
            .filter_map(|k| match k {
                Keep::Longer(k, of) => Some((k, of)),
                _ => None,
            })
            .map(|(k, of)| {
                self.ghosts.known.is_empty().then_some(())?;
                let p = at(k)?;
                let (n, part) = path(&p)?;
                let (ty, types) = (self.place_type(&p)?, self.contract?.types);
                let xs = field_lengths(self.slots, types, &ty, n.index(), &part, of)?;
                (xs.into_iter())
                    .map(|x| Some((x, first + marks.next()?)))
                    .collect()
            })
            .collect()
    }

    /// [`Arrays::longer`] of what this body shows of its parameters.
    fn own_longer(&self) -> Vec<Option<Vec<(usize, usize)>>> {
        let at = |k: usize| self.body.params.get(k).copied().map(Place::Name);
        self.longer(self.keeps().into_iter().map(|(k, _)| k), at, false)
    }

    /// What the callee of row `s` keeps of the arrays the call modifies: the
    /// rows that mark them before the call, and what holds after it. A mark
    /// is an element of the array, where it has one, so what held of each
    /// element before holds of each after.
    fn keeps_assumed(&self, s: &St) -> (Vec<Stmt>, Vec<Stmt>) {
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let (St::Let(_, rhs @ Rhs::Call { args, .. })
        | St::Do {
            rhs: rhs @ Rhs::Call { args, .. },
            ..
        }) = s
        else {
            return (before, after);
        };
        let mut marked = Vec::new();
        for k in self.kept(rhs) {
            let j = k.param();
            let p = match args.get(j) {
                Some((Arg::Val(Val::Name(n)), _)) => Place::Name(*n),
                Some((Arg::Place(p), _)) => p.clone(),
                _ => continue,
            };
            let Some(m) = self.marks(j, true) else {
                continue;
            };
            let Some(moves) = self.length_moves(&p, m) else {
                continue;
            };
            match k {
                Keep::Elems(_) | Keep::Result(_) => {
                    let of = self.elems_of(&p);
                    let Some((a, ps)) = of.and_then(|a| Some((a, self.between(a, m)?))) else {
                        continue;
                    };
                    if *k == Keep::Elems(j) {
                        after.push(self.given(ps.clone()));
                    }
                    if marked.contains(&j) {
                        continue;
                    }
                    marked.push(j);
                    // Any value an element may hold.
                    let mark = || any(self.slots.elems(a));
                    before.extend([Stmt::Set(m.least, mark()), Stmt::Set(m.most, mark())]);
                    before.push(self.given(ps.clone()));
                    let some = |p: &Poly| {
                        let q = Quant::each(&p.scale(-1), self.slots.bound())?;
                        let guard = vec![q.hi.clone().shift(-1)];
                        Some(Quant {
                            any: true,
                            guard,
                            ..q
                        })
                    };
                    let met: Vec<Quant> = ps.iter().filter_map(some).collect();
                    before.push(Stmt::Assume(Vec::new(), met));
                }
                Keep::Grows(_) | Keep::Shrinks(_) => {
                    let set = Stmt::Set(m.length, any(Some((0, LENGTHS + 1))));
                    if !before.contains(&set) {
                        before.push(set);
                        before.push(Stmt::Assume(moves.to_vec(), Vec::new()));
                    }
                    let i = usize::from(matches!(k, Keep::Shrinks(_)));
                    after.push(Stmt::Assume(vec![moves[i].clone()], Vec::new()));
                }
                // The call writes no slot of it ([`Arrays::modified_any`]).
                Keep::Fields(..) | Keep::Longer(..) => {}
            }
        }
        let at = |k: usize| match &args.get(k)?.0 {
            Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
            Arg::Place(p) => Some(p.clone()),
            Arg::Val(Val::Lit(_)) => None,
        };
        let longer = self.longer(self.kept(rhs).iter().copied(), at, true);
        for (x, m) in longer.into_iter().flatten().flatten() {
            let past = Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            before.push(Stmt::Set(m, any(Some((0, LENGTHS + 1)))));
            before.push(Stmt::Assume(vec![past.scale(-1), past.clone()], Vec::new()));
            after.push(Stmt::Assume(vec![past], Vec::new()));
        }
        (before, after)
    }

    /// What the callee of `rhs` keeps, where it lies outside this body's
    /// recursion.
    fn kept(&self, rhs: &Rhs) -> &[Keep] {
        let of = self.contract.and_then(|c| {
            let g = c.contracts.runs(rhs)?;
            let ks = c.contracts.keeps.get(&g)?;
            (!self.recursive(c.contracts, g)).then_some(ks)
        });
        of.map_or(&[], Vec::as_slice)
    }

    /// What the callee of row `s` keeps of an argument in the array it
    /// answers, over the marks [`Arrays::keeps_assumed`] set.
    fn keeps_answered(&self, s: &St) -> Vec<Stmt> {
        let St::Let(n, rhs @ Rhs::Call { .. }) = s else {
            return Vec::new();
        };
        let Some(a) = self.elems_of(&Place::Name(*n)) else {
            return Vec::new();
        };
        (self.kept(rhs).iter())
            .filter(|k| matches!(k, Keep::Result(_)))
            .filter_map(|k| Some(self.given(self.between(a, self.marks(k.param(), true)?)?)))
            .collect()
    }

    /// Whether the contract of the call `rhs` bounds each element of the
    /// array it answers.
    fn bounds_result(&self, rhs: &Rhs) -> bool {
        use crate::facts::Term;
        let of = self.contract.and_then(|c| {
            let g = c.contracts.runs(rhs)?;
            c.contracts.post.get(&g)
        });
        let kept = (self.kept(rhs).iter()).any(|k| matches!(k, Keep::Result(_)));
        kept || of.is_some_and(|(post, _)| {
            (post.iter().flat_map(|f| &f.terms))
                .any(|(t, _)| matches!(t, Term::Val(n) if n.index() == 0))
        })
    }

    /// The goals `ps`. One over each element of an array is a goal of the
    /// element at any one index within its length.
    fn goals(&self, ps: Vec<Poly>) -> Stmt {
        let bound = self.slots.bound();
        let (mut plain, every) = Quant::split(ps, bound);
        self.every.borrow_mut().extend(every.iter().cloned());
        // A body with ghosts has no slot left for the index.
        if !every.is_empty() && !self.ghosts.known.is_empty() {
            plain.push(Poly::constant(-1));
        }
        let (at, spare) = (self.slots.ghost + GHOSTS + REGHOSTS - 2, self.spare());
        let mut of: BTreeMap<usize, Vec<Poly>> = BTreeMap::new();
        for q in every {
            let a = q.hi.ts.keys().flatten().map(|c| atomic(*c));
            let named = q.body.iter().map(|p| {
                p.rename(|c| match atomic(c) {
                    Atomic::Read { a, r: 1, j } if j == bound => get_at(a, at).unwrap_or(c),
                    _ => c,
                })
            });
            match (a.last(), named.collect::<Option<Vec<_>>>()) {
                (Some(Atomic::Read { a, .. }), Some(ps)) => of.entry(a).or_default().extend(ps),
                _ => plain.push(Poly::constant(-1)),
            }
        }
        let mut out = Vec::new();
        if !plain.is_empty() {
            out.push(Stmt::Check(plain, Raises::Where, Vec::new()));
        }
        for (a, ps) in of {
            let below = Ex::Op(Calc::Lt, vec![Ex::Var(at), Ex::Len(a)]);
            let within = vec![
                Stmt::Set(spare, below),
                Stmt::Ite(
                    Ex::Var(spare),
                    vec![Stmt::Check(ps, Raises::Where, Vec::new())],
                    Vec::new(),
                ),
            ];
            out.extend([
                Stmt::Set(at, any(Some((INT64.0, INT64.0 + INT64.1 as i128)))),
                Stmt::Set(spare, Ex::Op(Calc::Le, vec![Ex::Lit(0), Ex::Var(at)])),
                Stmt::Ite(Ex::Var(spare), within, Vec::new()),
            ]);
        }
        match out.len() {
            1 => out.remove(0),
            _ => Stmt::Block(out),
        }
    }

    /// What the model assumes of facts `ps`, as [`Arrays::goals`] shows them.
    fn given(&self, ps: Vec<Poly>) -> Stmt {
        let (ps, qs) = Quant::split(ps, self.slots.bound());
        self.every.borrow_mut().extend(qs.iter().cloned());
        Stmt::Assume(ps, qs)
    }

    /// What a fact's term `t` reads of value `v`: its value, or its length.
    /// The value of an array is each of its elements, at [`Slots::bound`].
    fn term_poly(&self, t: &crate::facts::Term, v: &Val) -> Option<Poly> {
        use crate::facts::Term;
        match (t, v) {
            (Term::Val(_), Val::Lit(Lit::Int(c))) => Some(Poly::constant(i128::from(*c))),
            (Term::Val(_), Val::Name(m))
                if !self.slots.whole(m.index())
                    && !self.slots.list(m.index())
                    && self.view(*m).is_none() =>
            {
                Some(Poly::var(m.index(), 1))
            }
            (Term::Val(_), Val::Name(m)) if self.slots.words(m.index()) => {
                let at = get_at(self.elems_of(&Place::Name(*m))?, self.slots.bound())?;
                Some(Poly::var(at, 1))
            }
            (Term::Len(_), Val::Lit(Lit::Str(text))) => Some(Poly::constant(text.len() as i128)),
            (Term::Len(_), Val::Name(m)) => crate::vcgen::ex_poly(&self.length_of(*m).ok()?),
            (Term::Field(r, i), Val::Name(m)) if r.index() == 0 => {
                let (t, p) = crate::elide::payload(*i)?;
                let (tag, variants) = self.slots.sum(m.index())?;
                let v = variants.get(usize::try_from(t).ok()?)?;
                bounds(v.held.get(p)?)?;
                Some(Poly::var(tag + v.past + p, 1))
            }
            (t, Val::Name(m)) => {
                let types = self.contract?.types;
                let y = field_slot(self.body, self.slots, types, m.index(), t)?;
                Some(Poly::var(y, 1))
            }
            _ => None,
        }
    }

    /// [`Arrays::term_poly`] of a fact of `g`'s about its parameter `k`, of
    /// the call's argument `v`: a field's only of an argument of the
    /// parameter's type.
    fn arg_poly(&self, g: FnId, k: usize, t: &crate::facts::Term, v: &Val) -> Option<Poly> {
        use crate::facts::Term;
        if let (Term::Field(..) | Term::Col(..), Val::Name(m)) = (t, v) {
            let c = self.contract?;
            let resolved = |ty| vyrn_frontend::types::resolved(ty, c.types);
            let ty = c.contracts.params.get(&g)?.get(k)?;
            if resolved(&self.body.names[m.index()].ty) != resolved(ty) {
                return None;
            }
        }
        self.term_poly(t, v)
    }

    /// Fact `f` over the values `at` gives each named term, or `None` where it
    /// gives a term none.
    fn fact_poly(
        f: &crate::facts::Lin,
        at: impl Fn(&crate::facts::Term) -> Option<Poly>,
    ) -> Option<Poly> {
        (f.terms.iter()).try_fold(Poly::constant(i128::from(f.c)), |p, (t, k)| {
            Some(p.plus(&at(t)?.scale(i128::from(*k)), 1))
        })
    }

    /// The goals that `fs` hold ([`Arrays::fact_poly`]). One the model cannot
    /// state is a goal no proof closes, and leaves the others theirs.
    fn facts_shown(
        &self,
        fs: &[crate::facts::Lin],
        at: impl Fn(&crate::facts::Term) -> Option<Poly>,
    ) -> Stmt {
        let goal = |f| Self::fact_poly(f, &at).unwrap_or(Poly::constant(-1));
        self.goals(fs.iter().map(goal).collect())
    }

    /// Whether a call of `g` from this body lies in the body's recursion,
    /// where it assumes no `post` of `g`.
    fn recursive(&self, c: &Contracts, g: FnId) -> bool {
        match (self.body.id, c.group.get(&g)) {
            (Some(f), Some(k)) => c.group.get(&f) == Some(k),
            _ => true,
        }
    }

    /// A slot no oracle's value passes through, which holds a condition
    /// between its set and the branch on it: the last temporary a ghost
    /// may take ([`reghost`]), where the body has no ghost; the test slot,
    /// where it has.
    fn spare(&self) -> usize {
        match self.ghosts.known.is_empty() {
            true => self.slots.ghost + GHOSTS + REGHOSTS - 1,
            false => self.slots.test,
        }
    }

    /// `yes` where `test` holds and `no` where it does not.
    fn by_test(&self, test: Ex, yes: Vec<Stmt>, no: Vec<Stmt>) -> Stmt {
        let spare = self.spare();
        let branch = Stmt::Ite(Ex::Var(spare), yes, no);
        Stmt::Block(vec![Stmt::Set(spare, test), branch])
    }

    /// The word a check reads.
    fn word(&self, v: &Val) -> Result<Poly, Unfit> {
        match self.val(v)? {
            Ex::Var(x) => Ok(Poly::var(x, 1)),
            Ex::Lit(v) => Ok(Poly::constant(v)),
            _ => Err("an index other than a name or a literal"),
        }
    }

    /// The length the type of the array at `p` states.
    fn stated_length(&self, p: &Place) -> Option<usize> {
        let ty = match (self.place_type(p), p) {
            (Some(ty), _) => ty,
            (None, Place::Name(n)) => self.body.names[n.index()].ty.clone(),
            _ => return None,
        };
        let (k, _, n) = ty.as_inline()?;
        (k == vyrn_frontend::ast::Intrinsic::ArrayN).then_some(n)
    }

    /// The length of the array at `p`, which a check reads.
    fn place_length(&self, p: &Place) -> Result<Poly, Unfit> {
        if let Some(n) = self.stated_length(p) {
            return Ok(Poly::constant(n as i128));
        }
        match self.inner_len(p) {
            Some(e) => crate::vcgen::ex_poly(&e).ok_or("an index past the atoms"),
            None => {
                let len = len_at(self.of(p)?).ok_or("an array past a clause's atoms")?;
                Ok(Poly::var(len, 1))
            }
        }
    }

    /// `then` where result name `n` is at least zero.
    fn where_natural(&self, n: Name, then: Vec<Stmt>) -> Stmt {
        let spare = self.spare();
        let ge = Ex::Op(Calc::Le, vec![Ex::Lit(0), Ex::Var(n.index())]);
        Stmt::Block(vec![
            Stmt::Set(spare, ge),
            Stmt::Ite(Ex::Var(spare), then, Vec::new()),
        ])
    }

    /// Facts `fs` of the result name `n`, each as `state` puts it: one over
    /// what a variant holds only where `n` is that variant, and `None` where
    /// `state` or the model has no reading of one.
    fn by_variant(
        &self,
        n: Name,
        fs: &[crate::facts::Lin],
        state: impl Fn(&[crate::facts::Lin]) -> Option<Stmt>,
    ) -> Option<Vec<Stmt>> {
        use crate::facts::Term;
        let variant = |f: &crate::facts::Lin| {
            f.terms.iter().find_map(|(t, _)| match t {
                Term::Field(r, i) if r.index() == 0 => crate::elide::payload(*i).map(|(t, _)| t),
                _ => None,
            })
        };
        let mut of: BTreeMap<Option<u64>, Vec<crate::facts::Lin>> = BTreeMap::new();
        for f in fs {
            of.entry(variant(f)).or_default().push(f.clone());
        }
        (of.iter())
            .map(|(t, fs)| {
                let then = state(fs)?;
                let Some(t) = t else {
                    return Some(then);
                };
                let (tag, _) = self.slots.sum(n.index())?;
                let spare = self.spare();
                let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(i128::from(*t))]);
                Some(Stmt::Block(vec![
                    Stmt::Set(spare, is),
                    Stmt::Ite(Ex::Var(spare), vec![then], Vec::new()),
                ]))
            })
            .collect()
    }

    /// What a return of `ret` shows of this body's `post`: its facts,
    /// where a Bool result returns `true`, and its `when` facts, where an
    /// integer result is at least zero.
    fn post_shown(&self, ret: Option<&Val>) -> Vec<Stmt> {
        use crate::facts::{Lin, Term};
        let Some((post, when)) = (self.contract)
            .filter(|c| c.oblige)
            .zip(self.body.id)
            .and_then(|(c, f)| c.shows.post.get(&f))
        else {
            return Vec::new();
        };
        let at = |t: &Term| -> Option<Poly> {
            match t.name()?.index().checked_sub(1) {
                None => self.term_poly(t, ret?),
                Some(k) if matches!(t, Term::Len(_)) && self.steady(self.body.id, k) => {
                    Some(Poly::var(self.marks(k, false)?.length, 1))
                }
                Some(k) => self.term_poly(t, &Val::Name(*self.body.params.get(k)?)),
            }
        };
        let show = |fs: &[Lin]| self.facts_shown(fs, at);
        let never = || show(&[Lin::k(-1)]);
        let boolean = match ret {
            Some(Val::Lit(Lit::Bool(_))) => true,
            Some(Val::Name(n)) => self.body.names[n.index()].ty == Type::Bool,
            _ => false,
        };
        let mut out = Vec::new();
        if !post.is_empty() {
            out.extend(match (boolean, ret) {
                (false, Some(Val::Name(n))) => {
                    match self.by_variant(*n, post, |fs| Some(show(fs))) {
                        Some(ss) => Some(Stmt::Block(ss)),
                        None => Some(never()),
                    }
                }
                (false, _) => Some(show(post)),
                (true, Some(Val::Lit(Lit::Bool(b)))) => b.then(|| show(post)),
                (true, Some(Val::Name(n))) => Some(Stmt::Ite(
                    self.index(Ex::Var(n.index())),
                    vec![show(post)],
                    Vec::new(),
                )),
                (true, _) => Some(never()),
            });
        }
        if !when.is_empty() {
            out.extend(match ret {
                Some(Val::Lit(Lit::Int(c))) => (*c >= 0).then(|| show(when)),
                Some(Val::Name(n)) if !boolean && !self.slots.list(n.index()) => {
                    Some(self.where_natural(*n, vec![show(when)]))
                }
                _ => Some(never()),
            });
        }
        out
    }

    /// What call row `s` lets the model assume of its callee's `post`,
    /// after the call: each fact over the result and over arguments the
    /// call only reads, where the call lies outside this body's recursion.
    fn post_assumed(&self, s: &St) -> Vec<Stmt> {
        use crate::facts::Term;
        use vyrn_frontend::ast::Capability;
        let (n, rhs) = match s {
            St::Let(n, rhs) => (Some(*n), rhs),
            St::Do { rhs, .. } => (None, rhs),
            _ => return Vec::new(),
        };
        let Rhs::Call { args, .. } = rhs else {
            return Vec::new();
        };
        let Some(c) = self.contract else {
            return Vec::new();
        };
        let Some(g) = c.contracts.runs(rhs) else {
            return Vec::new();
        };
        let Some((post, when)) = c.contracts.post.get(&g) else {
            return Vec::new();
        };
        if self.recursive(c.contracts, g) {
            return Vec::new();
        }
        // A name the call may write holds another value after it, and so
        // does every name of its array.
        let written: Vec<usize> = (args.iter())
            .filter(|(_, cap)| *cap != Capability::Read)
            .filter_map(|(a, _)| match a {
                Arg::Place(p) => p.root(),
                Arg::Val(Val::Name(m)) => Some(*m),
                Arg::Val(_) => None,
            })
            .map(|m| self.root[m.index()])
            .collect();
        let at = |t: &Term| -> Option<Poly> {
            let k = t.name()?.index().checked_sub(1);
            // No row of the model writes the slots of a name a call takes.
            if let (Some(k), Term::Len(_)) = (k, t) {
                if self.steady(Some(g), k) {
                    let (Arg::Val(v), Capability::Consume) = args.get(k)? else {
                        return None;
                    };
                    return self.term_poly(t, v);
                }
            }
            let v = match k {
                None => Val::Name(n?),
                Some(k) => match args.get(k)? {
                    (_, cap) if *cap != Capability::Read => return None,
                    (Arg::Val(v), _) => v.clone(),
                    (Arg::Place(Place::Name(m)), _) => Val::Name(*m),
                    (Arg::Place(_), _) => return None,
                },
            };
            match v {
                Val::Name(m) if Some(m) != n && written.contains(&self.root[m.index()]) => None,
                v => match k {
                    Some(k) => self.arg_poly(g, k, t, &v),
                    None => self.term_poly(t, &v),
                },
            }
        };
        let each = |fs: &[crate::facts::Lin]| -> Vec<Poly> {
            (fs.iter()).filter_map(|f| Self::fact_poly(f, at)).collect()
        };
        // What a variant of the result holds is known only where it is that
        // variant.
        let (held, post): (Vec<_>, Vec<_>) = (post.iter().cloned()).partition(|f| {
            (f.terms.iter()).any(|(t, _)| matches!(t, Term::Field(r, _) if r.index() == 0))
        });
        let (ps, ws) = (each(&post), each(when));
        let boolean = n.is_some_and(|n| self.body.names[n.index()].ty == Type::Bool);
        let mut out = Vec::new();
        if !ps.is_empty() {
            let a = self.given(ps);
            out.push(match (boolean, n) {
                (true, Some(n)) => Stmt::Ite(Ex::Var(n.index()), vec![a], Vec::new()),
                _ => a,
            });
        }
        let assume = |fs: &[crate::facts::Lin]| Some(self.given(each(fs)));
        let held = n.and_then(|n| self.by_variant(n, &held, assume));
        out.extend(held.into_iter().flatten());
        if let (false, Some(n)) = (ws.is_empty(), n) {
            if !boolean && !self.slots.list(n.index()) && !self.slots.whole(n.index()) {
                out.push(self.where_natural(n, vec![self.given(ws)]));
            }
        }
        out
    }

    /// What a return shows: each record parameter it may have changed.
    fn at_return(&mut self) -> Vec<Stmt> {
        let params: Vec<Name> = (self.body.params.iter())
            .filter(|p| self.dirty[p.index()] && !self.shown[p.index()])
            .copied()
            .collect();
        (params.into_iter())
            .filter_map(|p| self.showing(p.index(), ""))
            .collect()
    }

    /// What row `s` lets the model assume of the record invariants after it
    /// runs: a record a call answers, or one read from an element, a key or
    /// module state, holds its type's, and so does a record name a call
    /// modifies, or the record in its field, which the callee shows at its
    /// return.
    fn assumed(&mut self, s: &St) -> Vec<Stmt> {
        if self.contract.is_none() {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut parts = Vec::new();
        match s {
            St::Let(n, Rhs::Call { .. }) => names.push(*n),
            St::Let(n, Rhs::Read(p) | Rhs::Take(p)) if Self::held_elsewhere(p) => names.push(*n),
            _ => {}
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if *cap != vyrn_frontend::ast::Capability::Modify {
                    continue;
                }
                match a {
                    Arg::Place(Place::Name(m)) | Arg::Val(Val::Name(m)) => names.push(*m),
                    Arg::Place(p) => parts.extend(p.root().zip(field_path(p))),
                    Arg::Val(_) => {}
                }
            }
        }
        let mut out = self.arrives(&names);
        let of = self.contract.map(|c| c.contracts);
        for (n, part) in parts {
            let ps: Vec<Poly> = (self.invariants(of, n.index(), &part).into_iter())
                .flatten()
                .collect();
            if !ps.is_empty() {
                out.push(self.given(ps));
            }
        }
        out.extend(self.post_assumed(s));
        out
    }

    /// That each record of `names` holds its invariants as a row binds it,
    /// where the row that made it showed them: a call's result, an element, or
    /// a payload, which no row writes in place.
    fn arrives(&mut self, names: &[Name]) -> Vec<Stmt> {
        if self.contract.is_none() {
            return Vec::new();
        }
        for n in names {
            self.shown[n.index()] = true;
        }
        (names.iter())
            .map(|n| self.invariant(n.index()))
            .filter(|ps| !ps.is_empty())
            .map(|ps| self.given(ps))
            .collect()
    }

    /// [`Arrays::shown`] after row `s`: a write into a name, a take or a
    /// modifying call of a part of it, or a new binding of it leaves it
    /// unshown, and so does every row that holds rows, for each name.
    fn unshow(&mut self, s: &St) {
        if self.contract.is_none() {
            return;
        }
        match s {
            St::If { .. } | St::Loop { .. } | St::Switch { .. } | St::Block { .. } => {
                self.shown.fill(false);
            }
            St::Store { place, .. } | St::Let(_, Rhs::Take(place)) => {
                if let Some(n) = place.root() {
                    self.shown[n.index()] = false;
                }
            }
            _ => {}
        }
        if let St::Let(n, _) = s {
            self.shown[n.index()] = false;
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, _) in args {
                if let Arg::Place(p) = a {
                    if let Some(n) = p.root() {
                        self.shown[n.index()] = false;
                    }
                }
            }
        }
    }

    fn rows(&mut self, ss: &[St]) -> Result<Vec<Stmt>, Unfit> {
        let mut out = Vec::with_capacity(ss.len());
        for s in ss {
            // A loop's head meets writes its turns make.
            if let (St::Loop { .. }, Some(_)) = (s, self.contract) {
                self.shown.fill(false);
            }
            out.extend(self.olds_kept(s));
            let row = match self.element(s).map_or_else(|| self.row(s), |s| Ok(Some(s))) {
                Ok(row) => row,
                Err(why) => {
                    self.whole = false;
                    Some(self.unread(s).ok_or(why)?)
                }
            };
            let row = match (row, s) {
                (Some(row), St::Check(c)) if self.kept && c.runs() || self.obliges() => {
                    Some(assumed_past(row))
                }
                (row, _) => row,
            };
            if self.obliges() {
                let checks = self.obliged(s);
                out.extend(checks);
            }
            // A loop tries each record name's invariants as its own.
            let row = match row {
                Some(Stmt::Loop {
                    inv,
                    quants,
                    body,
                    line,
                    mut heads,
                    mut elems,
                }) if self.contract.is_some() => {
                    let kept = (0..self.body.names.len()).flat_map(|x| self.invariant(x));
                    let (plain, every) = Quant::split(kept.collect(), self.slots.bound());
                    heads.extend(plain);
                    heads.extend(grown(&body, true));
                    elems.extend(every);
                    // The elements a slot's length has stay as many.
                    for a in self.fields.iter().chain(&self.fresh) {
                        heads.extend(tied(*a, *a));
                    }
                    Some(Stmt::Loop {
                        inv,
                        quants,
                        body,
                        line,
                        heads,
                        elems,
                    })
                }
                row => row,
            };
            let (before, after) = self.keeps_assumed(s);
            out.extend(before);
            if let Some(s) = row {
                self.track(&s);
                let grown = match self.kept && self.contract.is_some() {
                    true => grown(std::slice::from_ref(&s), false),
                    false => Vec::new(),
                };
                out.push(s);
                // The allocation of a longer array ends the run.
                out.extend((!grown.is_empty()).then(|| Stmt::Assume(grown, Vec::new())));
            }
            out.extend(self.ruled(s));
            out.extend(self.elems_after(s));
            out.extend(after);
            out.extend(self.keeps_answered(s));
            self.unshow(s);
            out.extend(self.assumed(s));
            // Past the row, which decides what holds its result's length.
            out.extend(self.ensured(s));
            out.extend(self.quantified(s));
        }
        Ok(out)
    }

    /// The quantifiers the result clause of the callee of row `s` states of a
    /// result of several parts: a call that binds one word assumes its own
    /// ([`Arrays::call`]). A quantifier over an argument the callee may write,
    /// or one the model does not read, is left out, which assumes less.
    fn quantified(&self, s: &St) -> Option<Stmt> {
        let St::Let(
            n,
            Rhs::Call {
                kind: Callee::Fn(g),
                args,
                solved,
                ..
            },
        ) = s
        else {
            return None;
        };
        let k = self.slots.call(*g, solved).filter(|_| self.whole(*n))?;
        let at = |p: Name| match p.index().checked_sub(1) {
            None => Some(n.index()),
            Some(j) => match args.get(j)? {
                (
                    Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)),
                    vyrn_frontend::ast::Capability::Read,
                ) => Some(self.root[m.index()]),
                _ => None,
            },
        };
        let c = &self.slots.calls[k];
        let held = c.post.iter();
        let held: Vec<Quant> = held
            .filter_map(|q| quant(q, self.slots, &at, &c.solved))
            .collect();
        (!held.is_empty()).then(|| Stmt::Assume(Vec::new(), held))
    }

    /// The declared result clause of the callee of row `s`, a direct call
    /// ([`Body::ensured`], or [`Contracts::states`] in a whole-body proof),
    /// with the name the call binds, its arguments and the first slot that
    /// keeps what the clause reads as `old(..)`: in a whole-body proof that
    /// states no ghost, a ghost's.
    fn stated<'s>(
        &'s self,
        s: &'s St,
    ) -> Option<(Option<Name>, &'s [Passed], &'s Ensures, Option<usize>)> {
        let (n, rhs) = match s {
            St::Let(n, rhs) => (Some(*n), rhs),
            St::Do { rhs, .. } => (None, rhs),
            _ => return None,
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            args,
            solved,
            ..
        } = rhs
        else {
            return None;
        };
        let own = (self.body.ensured.iter()).find(|e| e.id == *g && e.solved == *solved);
        if let Some(e) = own {
            return Some((n, args, &e.clause, Some(self.slots.old)));
        }
        let contracts = self.contract.as_ref()?.contracts;
        let e = contracts.states.get(&contracts.runs(rhs)?)?;
        let room = self.ghosts.known.is_empty() && e.olds().len() <= OLDS;
        Some((n, args, e, room.then_some(self.slots.ghost)))
    }

    /// The value of argument `k` of `args` as the model reads it.
    fn passed(&self, args: &[Passed], k: usize) -> Option<Val> {
        match &args.get(k)?.0 {
            Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)) => Some(self.rooted(*m)),
            Arg::Val(v) => Some(v.clone()),
            Arg::Place(_) => None,
        }
    }

    /// The sets that keep, before the call of row `s`, what its callee's
    /// result clause reads as `old(..)`.
    fn olds_kept(&self, s: &St) -> Vec<Stmt> {
        let Some((_, args, e, Some(first))) = self.stated(s) else {
            return Vec::new();
        };
        let kept = e.olds().into_iter().enumerate().map(|(j, (k, part, _))| {
            let was = self
                .passed(args, k)
                .and_then(|of| match (of, part.as_deref()) {
                    (Val::Name(m), Some(f)) if is_length(f) => self.length_of(m).ok(),
                    (Val::Name(m), Some(f)) => self.slots.field(m.index(), f).map(Ex::Var),
                    (Val::Name(m), None) => (!self.whole(m)).then(|| Ex::Var(m.index())),
                    (Val::Lit(_), _) => None,
                });
            // One the model does not read is any value.
            Stmt::Set(first + j, was.unwrap_or_else(|| any(None)))
        });
        kept.collect()
    }

    /// What the declared result clause of the callee of row `s` states after
    /// it, over the call's result and arguments and what
    /// [`Arrays::olds_kept`] set. Every return of the callee checks or proves
    /// the clause. A comparison the model does not read is left out, which
    /// assumes less.
    fn ensured(&self, s: &St) -> Vec<Stmt> {
        let Some((n, args, e, first)) = self.stated(s) else {
            return Vec::new();
        };
        let param = |k: usize| self.passed(args, k);
        let olds = e.olds();
        let old = |k: usize, part: Option<&str>| {
            let at = || (olds.iter()).position(|(m, p, _)| *m == k && p.as_deref() == part);
            let slot = first? + at()?;
            Some(Val::Name(Name(slot as u32)))
        };
        let result = n.map(|n| self.rooted(n));
        let result = result.as_ref();
        let read = |ps: Option<Vec<Poly>>| self.view_lengths(ps?).ok();
        let assume = |ps: Vec<Poly>| vec![Stmt::Assume(ps, Vec::new())];
        let mut after = Vec::new();
        for p in e.products_over(result, &param, &old).flatten() {
            after.extend(
                read(product_polys(&p, self.slots))
                    .map(assume)
                    .into_iter()
                    .flatten(),
            );
        }
        for a in e.payload_over(result, &param, &old).flatten() {
            let assume = |ps| Stmt::Assume(ps, Vec::new());
            after.extend(n.and_then(|n| self.of_variant(n, &a, assume)));
        }
        // An implication is one guarded fact, so it also serves a premise the
        // body tests later. It is left out where a premise is not read.
        for (when, then) in e.guarded_over(result, &param, &old) {
            let polys = |a: &Atom| read(atom_polys(a, self.slots));
            let when = when.iter().map(polys).collect::<Option<Vec<_>>>();
            let then: Vec<Poly> = then.iter().filter_map(polys).flatten().collect();
            if let (Some(when), false) = (when, then.is_empty()) {
                let fact = Quant::plain(then, when.concat());
                after.push(Stmt::Assume(Vec::new(), vec![fact]));
            }
        }
        // One of several cases holds, and the oracle's Boolean picks it, so
        // every run is the model's. Where one says nothing the model reads,
        // neither do they all.
        let mut cases = (0..e.cases()).map(|c| -> Vec<Poly> {
            (e.over(c, result, &param, &old).flatten())
                .filter_map(|a| read(atom_polys(&a, self.slots)))
                .flatten()
                .collect()
        });
        let mut said: Vec<Vec<Poly>> = cases.by_ref().take_while(|c| !c.is_empty()).collect();
        if said.len() == e.cases() {
            let last = said.pop().map(assume).unwrap_or_default();
            after.extend(said.into_iter().fold(last, |rest, c| {
                let pick = |x| Stmt::Ite(x, assume(c.clone()), rest.clone());
                vec![self.through_test(Some((0, 2)), pick)]
            }));
        }
        after
    }

    /// Name `n` as the model reads it: an array under the name it borrows.
    fn rooted(&self, n: Name) -> Val {
        Val::Name(Name(self.root[n.index()] as u32))
    }

    /// Atom `a` over what a variant of the sum name `n` holds, as `state` puts
    /// it, where `n` is that variant; `None` where the model does not read it.
    fn of_variant(&self, n: Name, a: &Atom, state: impl FnOnce(Vec<Poly>) -> Stmt) -> Option<Stmt> {
        use vyrn_frontend::core::check::payload_of;
        let (tag, _) = self.slots.sum(n.index())?;
        let sides = || a.l.terms().chain(a.r.terms());
        let mut of = sides().filter_map(|(_, o)| payload_of(o.part.as_deref()?));
        let (c, _) = of.next()?;
        if of.any(|(d, _)| d != c) {
            return None;
        }
        let t = self.slots.variant(n.index(), c)?;
        let ps = self.view_lengths(atom_polys(a, self.slots)?).ok()?;
        let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(t as i128)]);
        Some(self.by_test(is, vec![state(ps)], Vec::new()))
    }

    /// The elements of array literal `vs` that array name `x` takes, each a
    /// name or a literal in `Int64`, whose push the logic shows fits; `None`
    /// for an array of other elements or a literal past `LITERAL` of them.
    fn elements(&self, x: usize, vs: &[Val]) -> Option<Vec<Ex>> {
        let Kind::Array { elem } = self.slots.kind(x) else {
            return None;
        };
        bounds(elem)?;
        (vs.len() <= LITERAL).then_some(())?;
        let w = self.slots.elem_window(x);
        let int64 = -(MAX + 1)..=MAX;
        vs.iter()
            .map(|v| match val(v, self.slots, w).ok()? {
                Ex::Lit(c) if !int64.contains(&c) => None,
                e @ (Ex::Lit(_) | Ex::Var(_)) => Some(e),
                _ => None,
            })
            .collect()
    }

    /// What the clause of builtin `callee` states of the length of the
    /// array its call hands `n`, which holds that length
    /// ([`Arrays::views`]): what its shape map says ([`prelude::shape_map`]),
    /// or its receiver's, shifted within the clause's bounds
    /// ([`prelude::resizes`]). `None` where the clause has a case for only
    /// some receivers, or the model reads no operand's length.
    fn resized(&self, n: Name, callee: &str, args: &[Passed]) -> Option<Stmt> {
        self.view(n)?;
        let len = |k: usize| match &args.get(k)?.0 {
            Arg::Val(Val::Lit(Lit::Str(text))) => Some(Poly::constant(text.len() as i128)),
            Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)) => {
                crate::vcgen::ex_poly(&self.length_of(*m).ok()?)
            }
            _ => None,
        };
        let (base, lo, hi) = match prelude::shape_map(callee, args) {
            ShapeMap::Copies(k) => (len(k)?, &0, &Some(0)),
            ShapeMap::Appends(k) => (len(0)?.plus(&len(k)?, 1), &0, &Some(0)),
            ShapeMap::Empties => (Poly::constant(0), &0, &Some(0)),
            _ => match prelude::resizes(callee, args)? {
                [((None, None), (lo, hi))] => (len(0)?, lo, hi),
                _ => return None,
            },
        };
        let shift = Poly::var(n.index(), 1).plus(&base, -1);
        let mut polys = vec![shift.clone().shift(-i128::from(*lo))];
        polys.extend(hi.map(|hi| shift.scale(-1).shift(i128::from(hi))));
        Some(Stmt::Assume(polys, Vec::new()))
    }

    /// That length `len` is `k` past the `k` pushes of a literal, which a
    /// search would find by reading each.
    fn filled(&self, len: usize, k: usize) -> Option<Stmt> {
        let over = Poly::var(len, 1).shift(-(k as i128));
        (self.contract.is_some() && k > 1)
            .then(|| Stmt::Assume(vec![over.scale(-1), over], Vec::new()))
    }

    /// The length array name `place` takes with array `value`, where a slot
    /// holds the value's length.
    fn stored_length(&self, place: &Place, value: &Val) -> Option<Stmt> {
        let (Place::Name(n), Val::Name(m)) = (place, value) else {
            return None;
        };
        let from = self.length_of(*m).ok()?;
        let a = self.root[n.index()];
        let to = (self.slots.list(n.index()) && a != self.root[m.index()]).then(|| len_at(a))??;
        let past = Poly::var(to, 1).plus(&crate::vcgen::ex_poly(&from)?, -1);
        Some(Stmt::Assume(vec![past.scale(-1), past], Vec::new()))
    }

    /// Row `s`, which the model does not read, as what it may write: a
    /// `let` or a `do` of a right-hand side that writes no other name
    /// ([`pure`]) sets its name to any value ([`Arrays::havoc`]), and a
    /// store into a value no slot holds sets nothing. `None` for any other
    /// row, which leaves the body outside the model: a check above all,
    /// since a proof that covered one the model cannot state would remove
    /// it with nothing shown.
    fn unread(&mut self, s: &St) -> Option<Stmt> {
        match s {
            St::Let(n, rhs @ Rhs::Call { callee, args, .. }) if pure(rhs) => {
                let havoc = self.havoc(*n, true)?;
                let len = self.resized(*n, callee, args);
                Some(Stmt::Block(std::iter::once(havoc).chain(len).collect()))
            }
            St::Let(n, rhs) if pure(rhs) => self.havoc(*n, true),
            St::Do { rhs, .. } if pure(rhs) => Some(Stmt::Block(Vec::new())),
            // A check a build runs, where the model assumes such checks
            // ([`removed`]), is an assumption it may drop: a run past it goes
            // on either way. Any other check stays a goal, so one the model
            // cannot state leaves the body outside: a proof that covered it
            // would remove a check nothing showed.
            // A proof row is no check: the program is refused where the prover
            // leaves one open, so none is removed with it.
            St::Check(c) if self.kept && (c.runs() || !c.rule.runs()) => {
                Some(Stmt::Block(Vec::new()))
            }
            // A store of one array into a name that holds its length in
            // its own slot leaves that slot the stored array's length.
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.view(*n).is_some() && !self.unheld(&Place::Name(*n)) => {
                match self.bounded(*m) {
                    Ok(len) => Some(Stmt::Set(n.index(), len)),
                    Err(_) => self.store_any(&Place::Name(*n)),
                }
            }
            St::Store { place, value, .. } => {
                let mut out = vec![self.store_any(place)?];
                out.extend(self.stored_length(place, value));
                Some(Stmt::Block(out))
            }
            // A take leaves a hole, which the kernel lets no row read before
            // a store fills it, so what its slots say stands for nothing. The
            // list it takes from a field is as long as the field's slot says.
            St::Let(n, Rhs::Take(p)) => {
                let mut out = vec![self.havoc(*n, true)?];
                if let (Place::Field(q, f), Some(_)) = (p, self.view(*n)) {
                    let len = self.field_list(q, f).map(|(x, _)| Ex::Var(x));
                    out.extend(len.map(|len| Stmt::Set(n.index(), len)));
                }
                Some(Stmt::Block(out))
            }
            // A call writes any value into each place it modifies.
            St::Let(n, rhs @ Rhs::Call { callee, args, .. }) => {
                let mut out = self.modified_any(rhs, args)?;
                out.push(self.havoc(*n, true)?);
                out.extend(self.resized(*n, callee, args));
                Some(Stmt::Block(out))
            }
            St::Do {
                rhs: rhs @ Rhs::Call { args, .. },
                ..
            } => Some(Stmt::Block(self.modified_any(rhs, args)?)),
            _ => None,
        }
    }

    /// Whether no slot holds anything of place `p`: module state, an opaque
    /// name, a field no slot holds ([`Arrays::no_slot`]), an element of an
    /// array whose elements no slot holds (a view's, a field's), and any part
    /// of such a place.
    fn unheld(&self, p: &Place) -> bool {
        match p {
            Place::Global(_) => true,
            Place::Name(n) => matches!(self.slots.kind(n.index()), Kind::Opaque),
            Place::Elem(q, _) => {
                self.unheld(q)
                    || match &**q {
                        Place::Name(a) if self.view(*a).is_some() => true,
                        Place::Name(a) => match self.slots.kind(a.index()) {
                            Kind::Array { elem } => bounds(elem).is_none(),
                            _ => false,
                        },
                        // A field's array is its length alone.
                        Place::Field(r, f) => self.field_list(r, f).is_some(),
                        _ => false,
                    }
            }
            Place::Field(q, f) => self.unheld(q) || self.no_slot(q, f),
            Place::Key(q, _) => self.unheld(q),
        }
    }

    /// Whether field `f` of the record `p` names is of a type whose slot no
    /// row reads ([`part_window`]), a map or a float.
    fn no_slot(&self, p: &Place, f: &str) -> bool {
        let Some((r, prefix)) = path(p) else {
            return false;
        };
        let name = format!("{prefix}{f}");
        (self.slots.fields(r.index()))
            .any(|(_, g)| g.name == name && part_window(&g.ty, MAX).is_none())
    }

    /// Each place of `args` the call `rhs` modifies set to any value, but the
    /// lengths its callee leaves alone ([`Keep::Fields`]).
    fn modified_any(&mut self, rhs: &Rhs, args: &[Passed]) -> Option<Vec<Stmt>> {
        let modified = args
            .iter()
            .filter(|(_, c)| *c == vyrn_frontend::ast::Capability::Modify);
        let places: Vec<Place> = modified
            .map(|(a, _)| match a {
                Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
                Arg::Place(p) => Some(p.clone()),
                Arg::Val(Val::Lit(_)) => None,
            })
            .collect::<Option<_>>()?;
        let mut out: Vec<Stmt> = (places.iter())
            .map(|p| self.store_any(p))
            .collect::<Option<_>>()?;
        let kept: Vec<usize> = (self.kept(rhs).iter())
            .filter_map(|k| {
                let Keep::Fields(k, of) = *k else { return None };
                let p = match &args.get(k)?.0 {
                    Arg::Val(Val::Name(n)) => Place::Name(*n),
                    Arg::Place(p) => p.clone(),
                    Arg::Val(Val::Lit(_)) => return None,
                };
                let (n, part) = path(&p)?;
                let (ty, types) = (self.place_type(&p)?, self.contract?.types);
                field_lengths(self.slots, types, &ty, n.index(), &part, of)
            })
            .flatten()
            .collect();
        if !kept.is_empty() {
            leave(&mut out, &kept);
        }
        Some(out)
    }

    /// Place `place` set to any value of its type: a name's slots each so
    /// ([`Arrays::havoc`]), a field's, and each word an array holds of an
    /// element. `None` where the model cannot say so.
    fn store_any(&mut self, place: &Place) -> Option<Stmt> {
        if self.unheld(place) {
            return Some(Stmt::Block(Vec::new()));
        }
        match place {
            Place::Name(n) if self.slots.list(n.index()) && self.view(*n).is_some() => {
                self.havoc(*n, false)
            }
            // Any elements, any number of them.
            Place::Name(n) if self.slots.list(n.index()) => {
                self.contract?;
                let a = self.root[n.index()];
                let mut polys = same_lengths(self.slots, a).ok()?;
                let len = Poly::var(len_at(a)?, 1);
                polys.extend([len.scale(-1).shift(LENGTHS), len]);
                let lists = self.slots.lists(a).into_iter();
                let mut out: Vec<Stmt> = lists.map(|(l, _)| Stmt::Forget(l)).collect();
                out.push(Stmt::Assume(polys, Vec::new()));
                Some(Stmt::Block(out))
            }
            Place::Name(n) => self.havoc(*n, false),
            Place::Field(p, f) => {
                let (r, prefix) = path(p)?;
                let name = format!("{prefix}{f}");
                let inner = format!("{name}.");
                let parts: Vec<(usize, Type)> = (self.slots.fields(r.index()))
                    .filter(|(_, g)| g.name == name || g.name.starts_with(&inner))
                    .map(|(x, g)| (x, g.ty.clone()))
                    .collect();
                if parts.is_empty() {
                    return None;
                }
                let sets = parts.into_iter().filter_map(|(x, ty)| {
                    part_window(&ty, MAX).map(|w| Stmt::Set(x, any(Some(w))))
                });
                Some(Stmt::Block(sets.collect()))
            }
            Place::Elem(q, i) => {
                let Place::Name(n) = &**q else { return None };
                if self.view(*n).is_some() {
                    return Some(Stmt::Block(Vec::new()));
                }
                if bounds(self.body.names[n.index()].ty.array_of()?).is_some() {
                    return None;
                }
                // Each array holds a word of the element: a field of it, or
                // its length.
                let (i, test) = (self.val(i).ok()?, self.slots.test);
                let lists = self.slots.lists(self.root[n.index()]).into_iter();
                let stores = lists.flat_map(|(a, f)| {
                    let w = match (f, self.slots.kind(n.index())) {
                        (Some(f), _) => part_window(&f.ty, MAX),
                        (None, Kind::Nested { .. }) => Some((0, MAX + 1)),
                        (None, _) => None,
                    };
                    let store = Stmt::Store(a, i.clone(), Ex::Var(test));
                    [Stmt::Set(test, any(w)), store]
                });
                Some(Stmt::Block(stores.collect()))
            }
            _ => None,
        }
    }

    /// Local `x` set to the length `len`, at most [`LENGTHS`].
    fn length(&self, x: usize, len: Ex) -> Stmt {
        let set = Stmt::Set(x, len);
        if !self.kept {
            return set;
        }
        let room = Poly::var(x, -1).shift(LENGTHS);
        Stmt::Block(vec![set, Stmt::Assume(vec![room], Vec::new())])
    }

    /// Name `n` set to any value of its type: a word to any value of its
    /// window, a record's or a sum's slots each so, and an array, where
    /// `fresh` says this row binds it first, to a name that holds any
    /// length and elements no slot holds ([`Arrays::views`]).
    fn havoc(&mut self, n: Name, fresh: bool) -> Option<Stmt> {
        let most = if self.kept { LENGTHS } else { MAX };
        let length = Some((0, most + 1));
        let x = n.index();
        Some(match self.slots.kind(x) {
            Kind::Opaque => Stmt::Block(Vec::new()),
            Kind::Scalar => Stmt::Set(x, any(self.slots.bounds[x])),
            Kind::Record { first, fields } => Stmt::Block(
                (fields.iter().enumerate())
                    .filter_map(|(i, f)| {
                        let w = part_window(&f.ty, most);
                        w.map(|w| Stmt::Set(first + i, any(Some(w))))
                    })
                    .collect(),
            ),
            Kind::Sum { tag, variants } => {
                let mut sets = vec![Stmt::Set(*tag, any(Some((0, variants.len() as i128))))];
                for v in variants.iter() {
                    for (j, p) in v.held.iter().enumerate() {
                        let w = part_window(p, most);
                        sets.extend(w.map(|w| Stmt::Set(tag + v.past + j, any(Some(w)))));
                    }
                }
                Stmt::Block(sets)
            }
            Kind::Array { .. } | Kind::Records { .. } | Kind::Nested { .. } => {
                // A name another row binds too may be read as an array there.
                if !fresh && self.view(n).is_none() || !self.once[x] {
                    return None;
                }
                self.views[x] = Some(self.havoc_elem(x)?);
                Stmt::Set(x, any(length))
            }
        })
    }

    /// The type of the elements of array name `n`, a string's bytes.
    fn havoc_elem(&self, n: usize) -> Option<Type> {
        let ty = &self.body.names[n].ty;
        match self.slots.kind(n) {
            _ if ty.is_string() => Some(BYTE.clone()),
            // A named type's elements are its base's.
            Kind::Array { elem } if ty.array_of().is_none() => Some(elem.clone()),
            _ => ty.array_of().cloned(),
        }
    }

    /// [`Arrays::known`] after `s`.
    fn track(&mut self, s: &Stmt) {
        fn reads(e: &Ex, x: usize) -> bool {
            match e {
                Ex::Var(y) => *y == x,
                Ex::Op(_, a) => a.iter().any(|e| reads(e, x)),
                _ => false,
            }
        }
        // A local, or a comparison of locals and literals.
        let plain = |e: &Ex| {
            let leaf = |e: &Ex| matches!(e, Ex::Var(y) if *y < WIDE) || matches!(e, Ex::Lit(_));
            match e {
                Ex::Var(y) => *y < WIDE,
                Ex::Op(Calc::Lt | Calc::Le, a) => a.iter().all(leaf),
                _ => false,
            }
        };
        match s {
            Stmt::Set(x, e) => {
                self.known.retain(|(a, f)| a != x && !reads(f, *x));
                if plain(e) && !reads(e, *x) {
                    self.known.push((*x, e.clone()));
                }
            }
            Stmt::Block(ss) => ss.iter().for_each(|s| self.track(s)),
            Stmt::Ite(..) | Stmt::Loop { .. } => self.known.clear(),
            _ => {}
        }
    }

    /// The local `x` copies, through [`Arrays::known`], for an element read
    /// or a branch at `x`.
    fn index(&self, i: Ex) -> Ex {
        match i {
            Ex::Var(x) => match self.known.iter().find(|(a, _)| *a == x) {
                Some((_, Ex::Var(y))) => Ex::Var(*y),
                _ => Ex::Var(x),
            },
            i => i,
        }
    }

    /// The value a set stores: the comparison a copied local holds, through
    /// [`Arrays::known`], or `e`.
    fn settle(&self, e: Ex) -> Ex {
        match e {
            Ex::Var(y) => match self.known.iter().find(|(a, _)| *a == y) {
                Some((_, c @ Ex::Op(..))) => c.clone(),
                _ => Ex::Var(y),
            },
            e => e,
        }
    }

    /// The rows `ss` of a branch or a loop body, which start from `known`.
    fn nested(&mut self, ss: &[St], known: Vec<(usize, Ex)>) -> Result<Vec<Stmt>, Unfit> {
        self.known = known;
        self.rows(ss)
    }

    /// Takes the arrays an arm made, those of [`Arrays::sized`] past `from`,
    /// and keeps in `every` those each arm so far made. A run that takes
    /// another arm never makes an array only this one does, so its length
    /// is bounded past the arms only where every arm bounds it.
    fn arm_sized(&mut self, from: usize, every: &mut Option<Vec<usize>>) {
        let own = self.sized.split_off(from);
        match every {
            Some(all) => all.retain(|a| own.contains(a)),
            None => *every = Some(own),
        }
    }

    /// The set of local `n` to `v`: a `Bool` literal as the comparison of
    /// literals that `wp` splits on, which holds the same value.
    fn set(&self, n: usize, v: &Val) -> Result<Stmt, Unfit> {
        let e = match v {
            Val::Lit(Lit::Bool(b)) => {
                let op = if *b { Calc::Le } else { Calc::Lt };
                Ex::Op(op, vec![Ex::Lit(0), Ex::Lit(0)])
            }
            v => self.settle(self.val_at(v, n)?),
        };
        Ok(Stmt::Set(n, e))
    }

    fn row(&mut self, s: &St) -> Result<Option<Stmt>, Unfit> {
        Ok(Some(match s {
            // An array another array is stored into is its length alone,
            // which its name's slot holds.
            St::Let(n, rhs) if self.reassigned[n.index()] => {
                let len = match rhs {
                    Rhs::Read(Place::Name(m))
                    | Rhs::Take(Place::Name(m))
                    | Rhs::Val(Val::Name(m)) => self.bounded(*m)?,
                    Rhs::Make(Ctor::Array, vs) => Ex::Lit(vs.len() as i128),
                    Rhs::Val(Val::Lit(Lit::Str(text))) => Ex::Lit(text.len() as i128),
                    // A copy is as long as what it copies.
                    Rhs::Call { callee, args, .. } if copies(callee) => match args.first() {
                        Some((Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)) => {
                            self.length_of(*m)?
                        }
                        _ => return Err("a copy of a place other than a name"),
                    },
                    rhs if pure(rhs) => {
                        let call = Ex::Call(OPAQUE, Vec::new(), Vec::new());
                        Ex::Fit(0, MAX as u128 + 1, Box::new(call))
                    }
                    _ => return Err("an array of no length the model reads"),
                };
                Stmt::Set(n.index(), len)
            }
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.reassigned[n.index()] => Stmt::Set(n.index(), self.bounded(*m)?),
            St::Store {
                place: Place::Name(n),
                value: Val::Lit(Lit::Str(text)),
                ..
            } if self.reassigned[n.index()] => Stmt::Set(n.index(), Ex::Lit(text.len() as i128)),
            // A borrow of an element of an array of arrays keeps its index.
            St::Let(n, Rhs::Read(Place::Elem(p, i)))
                if self.slots.list(n.index()) && self.nested_of(p).is_some() =>
            {
                let a = self.nested_of(p).ok_or("matched above")?;
                self.views[n.index()] = self.slots.nested(a).cloned();
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(a, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)))
                if self.view(*m).is_some() =>
            {
                self.views[n.index()] = self.view(*m).cloned();
                Stmt::Set(n.index(), Ex::Var(m.index()))
            }
            // A borrow of a record's field, a string or an array of words.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if self.slots.list(n.index()) && self.field_list(p, f).is_some() =>
            {
                let (x, t) = self.field_list(p, f).ok_or("matched above")?;
                self.views[n.index()] = Some(t.clone());
                Stmt::Set(n.index(), Ex::Var(x))
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if copies(callee)
                    && matches!(&args[..], [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)] if self.view(*m).is_some()) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)] = &args[..] else {
                    return Err("matched above");
                };
                self.views[n.index()] = self.view(*m).cloned();
                Stmt::Set(n.index(), Ex::Var(m.index()))
            }
            // The length of an array whose type states it.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if is_length(f) && self.stated_length(p).is_some() =>
            {
                let len = self.stated_length(p).ok_or("matched above")?;
                Stmt::Set(n.index(), Ex::Lit(len as i128))
            }
            // An inner array's length; any value of its elements' type.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if is_length(f) && self.inner_len(p).is_some() =>
            {
                let len = self.inner_len(p).ok_or("matched above")?;
                self.length(n.index(), len)
            }
            St::Let(n, Rhs::Read(Place::Elem(p, _))) if self.inner_elem(p).is_some() => {
                let any = Ex::Call(OPAQUE, Vec::new(), Vec::new());
                match self.inner_elem(p).and_then(bounds) {
                    Some((lo, hi)) => {
                        Stmt::Set(n.index(), Ex::Fit(lo, (hi - lo) as u128, Box::new(any)))
                    }
                    // An element no word holds: any value, which the model
                    // reads nowhere.
                    None if matches!(self.slots.kind(n.index()), Kind::Opaque) => {
                        Stmt::Set(n.index(), any)
                    }
                    None => return Err("an inner element of a type other than a word"),
                }
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m))) if self.whole(*n) => {
                self.copy(n.index(), *m)
            }
            St::Let(
                n,
                Rhs::Call {
                    kind: Callee::Ctor,
                    callee,
                    args,
                    ..
                },
            ) if self.whole(*n) => {
                let (tag, variants) = self.slots.sum(n.index()).ok_or("a variant of a record")?;
                let word = callee.rsplit('.').next().unwrap_or(callee);
                let (t, v) = (variants.iter().enumerate())
                    .find(|(_, v)| v.name == word)
                    .ok_or("a variant its sum does not declare")?;
                let (first, count) = (tag + v.past, v.held.len());
                let mut sets = vec![Stmt::Set(tag, Ex::Lit(t as i128))];
                if args.len() != count {
                    return Err("a variant with other than its payloads");
                }
                let lists: Vec<bool> = v.held.iter().map(|p| inner_elem(p).is_some()).collect();
                for (j, (a, _)) in args.iter().enumerate() {
                    let v = match a {
                        Arg::Val(Val::Name(x)) | Arg::Place(Place::Name(x)) if lists[j] => {
                            self.length_of(*x)?
                        }
                        Arg::Val(v) => self.val_at(v, first + j)?,
                        Arg::Place(Place::Name(x)) => self.val(&Val::Name(*x))?,
                        Arg::Place(_) => return Err("a payload of a part"),
                    };
                    sets.push(Stmt::Set(first + j, v));
                }
                Stmt::Block(sets)
            }
            St::Let(n, Rhs::Make(Ctor::Record(_, fs), vs)) if self.whole(*n) => {
                let mut sets = Vec::with_capacity(fs.len());
                for (x, f) in self.slots.fields(n.index()) {
                    // A field of a record in the record takes the same field
                    // of the record the literal names.
                    if let Some((head, rest)) = f.name.split_once('.') {
                        let at = (fs.iter().position(|g| *g == head))
                            .ok_or("a record literal that fills no field")?;
                        let Val::Name(m) = &vs[at] else {
                            return Err("a record in a record other than a name's");
                        };
                        let y = (self.slots.field(m.index(), rest))
                            .ok_or("a record of a type other than its field's")?;
                        sets.push(Stmt::Set(x, Ex::Var(y)));
                        continue;
                    }
                    let at = (fs.iter().position(|g| *g == f.name))
                        .ok_or("a record literal that fills no field")?;
                    let v = match (&vs[at], bounds(&f.ty), inner_elem(&f.ty)) {
                        // A field the model holds nothing of takes nothing;
                        // an array field of any element holds its length.
                        (_, None, None) if f.ty.array_of().is_none() => continue,
                        (Val::Name(m), None, _) => self.length_of(*m)?,
                        (Val::Lit(Lit::Str(text)), None, _) => Ex::Lit(text.len() as i128),
                        (v, _, _) => self.val_at(v, x)?,
                    };
                    sets.push(Stmt::Set(x, v));
                }
                Stmt::Block(sets)
            }
            // A popped value no row reads leaves only the pop.
            St::Let(n, Rhs::Call { callee, args, .. })
                if pops(callee) && self.unread.contains(&n.index()) =>
            {
                match &args[..] {
                    [(Arg::Place(p), _)] => self.pop(p)?,
                    [(Arg::Val(Val::Name(m)), _)] => self.pop(&Place::Name(*m))?,
                    _ => return Err("a pop other than of a name"),
                }
            }
            // `pop` answers the `Some` of the last element, which it drops,
            // or `None` from an empty array.
            St::Let(n, Rhs::Call { callee, args, .. }) if self.whole(*n) && pops(callee) => {
                let a = match &args[..] {
                    [(Arg::Place(p), _)] => self.of(p)?,
                    [(Arg::Val(Val::Name(m)), _)] => self.of(&Place::Name(*m))?,
                    _ => return Err("a pop other than of a name"),
                };
                // The builtin answers a sum of two variants: one with the
                // element, one with nothing.
                if !self.slots.array(a) {
                    return Err("a pop of a record or an array");
                }
                let (tag, variants) = self.slots.sum(n.index()).ok_or("a pop into a record")?;
                let at = |k: usize| variants.iter().position(|v| v.held.len() == k);
                let (Some(some), Some(none), 2) = (at(1), at(0), variants.len()) else {
                    return Err("a pop into a sum other than an option");
                };
                let payload = tag + variants[some].past;
                let test = self.slots.test;
                let last = Ex::Op(Calc::Sub, vec![Ex::Len(a), Ex::Lit(1)]);
                let full = vec![
                    Stmt::Set(tag, Ex::Lit(some as i128)),
                    Stmt::Set(payload, Ex::Get(a, Box::new(last))),
                    Stmt::Pop(a),
                ];
                let empty = vec![Stmt::Set(tag, Ex::Lit(none as i128))];
                let nonempty = Ex::Op(Calc::Lt, vec![Ex::Lit(0), Ex::Len(a)]);
                Stmt::Block(vec![
                    Stmt::Set(test, nonempty),
                    Stmt::Ite(Ex::Var(test), full, empty),
                ])
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.displaces(callee, args).is_some() =>
            {
                let (p, i, v) = self.displaces(callee, args).ok_or("matched above")?;
                self.displaced(*n, &p, i, v)?
            }
            // A record in a record, read whole.
            St::Let(n, Rhs::Read(Place::Field(p, f))) if self.slots.record(n.index()) => {
                let sets = self.sub_fields(p, f, *n)?.into_iter();
                Stmt::Block(sets.map(|(x, y)| Stmt::Set(x, Ex::Var(y))).collect())
            }
            St::Let(n, Rhs::Read(Place::Elem(p, i))) if self.whole(*n) => {
                let i = self.index(self.val(i)?);
                let sets = self.by_field(p, *n)?.into_iter();
                Stmt::Block(
                    sets.map(|(l, x)| Stmt::Set(x, Ex::Get(l, Box::new(i.clone()))))
                        .collect(),
                )
            }
            St::Let(n, _) if self.whole(*n) => {
                return Err("a record or a sum other than a name's, a literal or a variant")
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if matches!(&**p, Place::Elem(..)) => {
                let Place::Elem(p, i) = &**p else {
                    unreachable!("matched above")
                };
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(self.list_of(p, f)?, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if !matches!(&**p, Place::Name(m) if self.slots.list(m.index())) => {
                Stmt::Set(n.index(), Ex::Var(self.field(p, f)?))
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)))
                if self.slots.list(n.index()) =>
            {
                self.root[n.index()] = self.root[m.index()];
                return Ok(None);
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if holds(callee)
                    && self.slots.list(n.index())
                    && matches!(args.first(), Some((Arg::Val(Val::Name(m)), _)) if self.view(*m).is_none()) =>
            {
                let Some((Arg::Val(Val::Name(m)), _)) = args.first() else {
                    unreachable!("matched above")
                };
                self.root[n.index()] = self.root[m.index()];
                return Ok(None);
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.slots.records(n.index()) && pushes(callee) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                let (Arg::Val(Val::Name(r)) | Arg::Place(Place::Name(r))) = v else {
                    return Err("a push of a record other than a name's");
                };
                let pushes = self.by_field(&Place::Name(*m), *r)?.into_iter();
                self.root[n.index()] = self.root[m.index()];
                Stmt::Block(pushes.map(|(l, x)| Stmt::Push(l, Ex::Var(x))).collect())
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.slots.nested(n.index()).is_some() && pushes(callee) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                let (Arg::Val(Val::Name(v)) | Arg::Place(Place::Name(v))) = v else {
                    return Err("a push of an array other than a name's");
                };
                if self.view(*m).is_some() {
                    return Err("a push onto an array whose elements no slot holds");
                }
                let len = self.length_of(*v)?;
                self.root[n.index()] = self.root[m.index()];
                Stmt::Push(self.root[m.index()], len)
            }
            St::Let(n, Rhs::Call { callee, args, .. }) if self.array(*n) && pushes(callee) => {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                if self.view(*m).is_some() {
                    return Err("a push onto an array whose elements no slot holds");
                }
                let w = self.slots.elem_window(m.index());
                let v = match v {
                    Arg::Val(v) => val(v, self.slots, w),
                    Arg::Place(Place::Name(x)) => Ok(Ex::Var(x.index())),
                    Arg::Place(_) => Err("a push of a part"),
                };
                let a = self.root[m.index()];
                self.root[n.index()] = a;
                match v {
                    Ok(v) => Stmt::Push(a, v),
                    // A value the model does not read is any element.
                    Err(_) => {
                        let elem = match self.slots.kind(m.index()) {
                            Kind::Array { elem } => bounds(elem),
                            _ => None,
                        };
                        self.through_test(elem, |e| Stmt::Push(a, e))
                    }
                }
            }
            // An empty array no loop encloses is the array's first value: its
            // slot is read nowhere before, so the runs of the model that
            // keep it empty are the program's.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.slots.list(n.index()) && vs.is_empty() && self.depth == 0 =>
            {
                let mut polys = Vec::new();
                for (a, _) in self.slots.lists(n.index()) {
                    let len = len_at(a).ok_or("an array past a clause's atoms")?;
                    polys.extend([Poly::var(len, -1), Poly::var(len, 1)]);
                }
                self.sized.push(n.index());
                Stmt::Assume(polys, Vec::new())
            }
            // An array literal of words no loop encloses is its elements,
            // pushed onto an empty array.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.depth == 0 && self.elements(n.index(), vs).is_some() =>
            {
                let len = len_at(n.index()).ok_or("an array past a clause's atoms")?;
                let empty = Stmt::Assume(vec![Poly::var(len, -1), Poly::var(len, 1)], Vec::new());
                let elems = self.elements(n.index(), vs).ok_or("matched above")?;
                let pushes = elems.into_iter().map(|e| Stmt::Push(n.index(), e));
                self.sized.push(n.index());
                let filled = self.filled(len, vs.len());
                Stmt::Block(std::iter::once(empty).chain(pushes).chain(filled).collect())
            }
            // Any other array literal no loop encloses holds as many
            // elements as it lists, each any value: its slots are read
            // nowhere before, so the runs that give them the literal's
            // elements are the program's.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.slots.list(n.index()) && self.depth == 0 =>
            {
                let mut polys = Vec::new();
                let k = vs.len() as i128;
                for (a, _) in self.slots.lists(n.index()) {
                    let len = len_at(a).ok_or("an array past a clause's atoms")?;
                    polys.extend([Poly::var(len, -1).shift(k), Poly::var(len, 1).shift(-k)]);
                }
                self.sized.push(n.index());
                Stmt::Assume(polys, Vec::new())
            }
            // A string literal no loop encloses is its bytes, pushed onto
            // an empty array.
            St::Let(n, Rhs::Val(Val::Lit(Lit::Str(text))))
                if self.slots.array(n.index()) && self.depth == 0 && text.len() <= LITERAL =>
            {
                let len = len_at(n.index()).ok_or("an array past a clause's atoms")?;
                let empty = Stmt::Assume(vec![Poly::var(len, -1), Poly::var(len, 1)], Vec::new());
                let bytes = text
                    .bytes()
                    .map(|b| Stmt::Push(n.index(), Ex::Lit(b.into())));
                self.sized.push(n.index());
                let filled = self.filled(len, text.len());
                Stmt::Block(std::iter::once(empty).chain(bytes).chain(filled).collect())
            }
            St::Let(n, _) if self.slots.list(n.index()) => {
                return Err("an array other than a name's")
            }
            St::Let(n, Rhs::Read(Place::Elem(p, i))) => {
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(self.of(p)?, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if is_length(f) => {
                self.length(n.index(), Ex::Len(self.of(p)?))
            }
            St::Let(n, Rhs::Val(v)) => self.set(n.index(), v)?,
            St::Let(
                n,
                Rhs::Call {
                    kind: Callee::Fn(g),
                    args,
                    solved,
                    ..
                },
            ) if self.slots.call(*g, solved).is_some() => self.call(n.index(), *g, solved, args)?,
            St::Let(n, rhs) if self.masked(*n, rhs).is_some() => {
                self.masked(*n, rhs).ok_or("matched above")?
            }
            St::Let(n, rhs) => {
                let e = ex(rhs, self.slots, self.slots.window(n.index()))?;
                // Where the model shows the removed rows alone, an operation
                // may wrap as the wasm does: no goal asks that it fits.
                let width = self.slots.window(n.index());
                if self.mode == Mode::WrapsAll || self.mode == Mode::Wraps && width.is_none() {
                    let width = width.unwrap_or(INT64);
                    if let Some(s) = self.wrapping(n.index(), &e, width) {
                        return Ok(Some(s));
                    }
                }
                // An operation or a conversion wraps at its result's width.
                // `Int64`'s operations wrap in the slot already; a
                // conversion to it wraps a `UInt64` past it.
                let conv = matches!(rhs, Rhs::Prim(Op::Conv(_), ..));
                // A proof of what the body shows its callers reads a write
                // that may wrap as any value ([`only_obligations`]). This one
                // never does: it is the value it converts, in that one's
                // window, which an element's slot states nowhere else.
                if let (true, Some(m)) = (self.kept, widened(self.body, *n, rhs)) {
                    let (x, y) = (Poly::var(n.index(), 1), Poly::var(m.index(), 1));
                    return Ok(Some(Stmt::Block(vec![
                        Stmt::Set(n.index(), any(self.slots.bounds[m.index()])),
                        Stmt::Assume(vec![x.plus(&y, -1), y.plus(&x, -1)], Vec::new()),
                    ])));
                }
                if conv && self.mode == Mode::WrapsAll {
                    let (lo, m) = width.unwrap_or(INT64);
                    let hi = lo + m as i128 - 1;
                    let within = [(Ex::Lit(lo), e.clone()), (e.clone(), Ex::Lit(hi))];
                    let set = self.exact_where(n.index(), &e, &within, (lo, hi));
                    return Ok(Some(Stmt::Block(set)));
                }
                let wraps =
                    conv || matches!(e, Ex::Op(Calc::Add | Calc::Sub | Calc::Mul | Calc::Neg, _));
                Stmt::Set(
                    n.index(),
                    match (self.slots.window(n.index()), conv) {
                        (Some((lo, m)), _) if wraps => Ex::Fit(lo, m, Box::new(e)),
                        (None, true) => Ex::Fit(INT64.0, INT64.1, Box::new(e)),
                        _ => e,
                    },
                )
            }
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.whole(*n) => self.copy(n.index(), *m),
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } if matches!(&**p, Place::Elem(..)) => {
                let Place::Elem(p, i) = &**p else {
                    unreachable!("matched above")
                };
                let l = self.list_of(p, f)?;
                let lists = self.slots.lists(self.of(p)?);
                let w = (lists.iter()).find_map(|(m, g)| window(&g.filter(|_| *m == l)?.ty));
                Stmt::Store(l, self.val(i)?, val(value, self.slots, w)?)
            }
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } if matches!(value, Val::Name(m) if self.slots.record(m.index())) => {
                let Val::Name(m) = value else {
                    return Err("matched above");
                };
                let sets = self.sub_fields(p, f, *m)?.into_iter();
                Stmt::Block(sets.map(|(y, x)| Stmt::Set(x, Ex::Var(y))).collect())
            }
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } => match (self.field_list(p, f), value) {
                (Some((x, _)), Val::Name(m)) => Stmt::Set(x, self.length_of(*m)?),
                (Some(_), _) => return Err("a field of an array set from a literal"),
                (None, _) => {
                    let x = self.field(p, f)?;
                    Stmt::Set(x, self.val_at(value, x)?)
                }
            },
            St::Store {
                place: Place::Name(n),
                value,
                ..
            } if !self.slots.list(n.index()) => self.set(n.index(), value)?,
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.root[n.index()] == self.root[m.index()] => return Ok(None),
            // A store into an inner array keeps its length.
            St::Store {
                place: Place::Elem(p, _),
                ..
            } if self.inner_elem(p).is_some() && matches!(&**p, Place::Elem(..)) => {
                Stmt::Block(Vec::new())
            }
            St::Store {
                place: Place::Elem(p, i),
                value: Val::Name(v),
                ..
            } if self.nested_of(p).is_some() => {
                let a = self.nested_of(p).ok_or("matched above")?;
                Stmt::Store(a, self.val(i)?, self.length_of(*v)?)
            }
            St::Store {
                place: Place::Elem(p, i),
                value: Val::Name(r),
                ..
            } if self.whole(*r) => {
                let i = self.val(i)?;
                let stores = self.by_field(p, *r)?.into_iter();
                Stmt::Block(
                    stores
                        .map(|(l, x)| Stmt::Store(l, i.clone(), Ex::Var(x)))
                        .collect(),
                )
            }
            St::Store {
                place: Place::Elem(p, i),
                value,
                ..
            } => {
                let w = match &**p {
                    Place::Name(n) => self.slots.elem_window(n.index()),
                    _ => None,
                };
                Stmt::Store(self.of(p)?, self.val(i)?, val(value, self.slots, w)?)
            }
            St::Do {
                rhs:
                    Rhs::Call {
                        kind: Callee::Fn(g),
                        args,
                        solved,
                        ..
                    },
                ..
            } if self.body.laws.iter().any(|l| l.id == *g) => {
                let body = self.body;
                let l = body
                    .laws
                    .iter()
                    .find(|l| l.id == *g)
                    .expect("matched above");
                self.law(l, args, solved)?
            }
            St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            } if pops(callee) => match &args[..] {
                [(Arg::Place(p), _)] => self.pop(p)?,
                [(Arg::Val(Val::Name(n)), _)] => self.pop(&Place::Name(*n))?,
                _ => return Err("a pop other than of a name"),
            },
            St::If {
                cond, then, els, ..
            } => {
                let (at, cond) = (self.known.clone(), self.index(self.val(cond)?));
                // A literal condition runs one branch.
                if let Ex::Lit(v) = cond {
                    return Ok(Some(Stmt::Block(match v != 0 {
                        true => self.nested(then, at)?,
                        false => self.nested(els, at)?,
                    })));
                }
                let (from, mut every) = (self.sized.len(), None);
                let then = self.nested(then, at.clone())?;
                self.arm_sized(from, &mut every);
                let els = self.nested(els, at)?;
                self.arm_sized(from, &mut every);
                self.sized.extend(every.unwrap_or_default());
                Stmt::Ite(cond, then, els)
            }
            St::Loop {
                body,
                invariant,
                site,
                ..
            } => {
                let (heads, elems) = Quant::split(self.heads(*site), self.slots.bound());
                let (inv, quants) = match invariant {
                    None => (Vec::new(), Vec::new()),
                    Some(inv) => {
                        let at = |n: Name| Some(self.root[n.index()]);
                        let quants = (inv.bounded.iter())
                            .map(|q| quant(q, self.slots, &at, &HashMap::new()));
                        let polys = clause_polys(&inv.atoms, &inv.products, self.slots)
                            .ok_or("an invariant outside the fragment")?;
                        // The function's own proof shows each, so a proof of
                        // its checks may leave out one the model cannot read.
                        let quants = match self.kept {
                            true => quants.flatten().collect(),
                            false => (quants.collect::<Option<_>>())
                                .ok_or("an invariant quantifier outside the fragment")?,
                        };
                        (self.view_lengths(polys)?, quants)
                    }
                };
                // Each predicate of an array the invariant calls is its ghost.
                let mut inv = inv;
                for st in invariant.iter().flat_map(|i| &i.opaque) {
                    match self.ghost_atom(&st.atom) {
                        Ok(p) => inv.push(p),
                        Err(_) if self.kept => {}
                        Err(why) => return Err(why),
                    }
                }
                // Each bounded length stays in `0..=MAX`: a pop lowers one
                // only where it is past 0, and a push raises one only where
                // it is below `MAX`.
                for a in &self.sized {
                    let len = Poly::var(len_at(*a).ok_or("an array past a clause's atoms")?, 1);
                    inv.push(len.clone());
                    inv.push(len.scale(-1).shift(MAX));
                    inv.extend(same_lengths(self.slots, *a)?);
                }
                self.depth += 1;
                let body = self.nested(body, Vec::new());
                self.depth -= 1;
                Stmt::Loop {
                    inv,
                    quants,
                    body: body?,
                    line: invariant.as_ref().map(|i| i.line),
                    heads,
                    elems,
                }
            }
            St::Block { body, .. } => Stmt::Block(self.rows(body)?),
            St::Break { .. } => Stmt::Brk,
            St::Continue { .. } => Stmt::Cont,
            St::Return {
                value: Some(Val::Name(o)),
                is_try: false,
                ..
            } if self.whole(*o) => {
                let Stmt::Block(mut sets) = self.copy(self.slots.r, *o) else {
                    return Err("a return of no parts");
                };
                if let Some(body) = self.returned {
                    let (_, at) = implied(body, self.slots, self.ghosts, Some(&Val::Name(*o)))?;
                    sets.extend(at);
                }
                sets.push(Stmt::Ret(Ex::Lit(0)));
                Stmt::Block(sets)
            }
            St::Return {
                value: Some(v),
                is_try: false,
                ..
            } if self.returned.is_some() => {
                let body = self.returned.expect("matched above");
                // An array is read where its elements stand, and a word where
                // its slot or its literal does.
                let (named, e) = match v {
                    Val::Name(o) if self.array(*o) => (self.rooted(*o), Ex::Lit(0)),
                    v => {
                        let w = self.slots.result_window(v)?;
                        let e = match v {
                            Val::Name(_) => self.val(v)?,
                            v => val(v, self.slots, w)?,
                        };
                        match (v, &e) {
                            (Val::Lit(_), Ex::Lit(_)) => (v.clone(), e),
                            (_, Ex::Var(x)) => (Val::Name(Name(*x as u32)), e),
                            _ => return Err("an implication that names a result no slot holds"),
                        }
                    }
                };
                let (_, mut at) = implied(body, self.slots, self.ghosts, Some(&named))?;
                at.push(Stmt::Ret(e));
                Stmt::Block(at)
            }
            St::Return {
                value: None,
                is_try: false,
                ..
            } => Stmt::Ret(Ex::Lit(0)),
            St::Return {
                value: Some(v),
                is_try: false,
                ..
            } => {
                let w = self.slots.result_window(v)?;
                let e = match v {
                    Val::Name(_) => self.val(v),
                    v => val(v, self.slots, w),
                };
                match e {
                    Ok(e) => Stmt::Ret(e),
                    // A value the model does not read is any result.
                    Err(_) => {
                        let w = w.map(|(lo, m)| (lo, lo + m as i128));
                        self.through_test(w, Stmt::Ret)
                    }
                }
            }
            St::Switch {
                on: Val::Name(on),
                arms,
                ..
            } => self.switch(*on, arms)?,
            // A panic ends the run as a check a build runs does: where those
            // are assumed, no run passes it.
            St::Trap if self.kept => Stmt::Assume(vec![Poly::constant(-1)], Vec::new()),
            St::Trap => Stmt::Trap,
            // A release changes no value the model reads.
            St::Drop(..) | St::Row { .. } => return Ok(None),
            St::Check(c) => match &c.guard {
                Guard::Clause { atoms, .. } if matches!(c.rule, Raises::Measure { .. }) => {
                    self.measure(atoms, c.rule, c.site)?
                }
                Guard::Clause { atoms, .. } if c.rule == Raises::Payload => {
                    let goal = |ps| Stmt::Check(ps, c.rule, vec![c.site]);
                    let shown = atoms.iter().map(|a| {
                        let mut sides = a.l.terms().chain(a.r.terms());
                        let n = sides.find_map(|(_, o)| match (&o.of, o.part.as_deref()) {
                            (Val::Name(n), Some(p)) => {
                                vyrn_frontend::core::check::payload_of(p).map(|_| *n)
                            }
                            _ => None,
                        })?;
                        self.of_variant(n, a, goal)
                    });
                    let shown: Option<Vec<Stmt>> = shown.collect();
                    Stmt::Block(shown.ok_or("a clause over a variant it does not read")?)
                }
                Guard::Clause {
                    atoms,
                    or,
                    products,
                    ..
                } if or.is_empty() => {
                    let polys = clause_polys(atoms, products, self.slots)
                        .ok_or("a clause outside the fragment")?;
                    Stmt::Check(self.view_lengths(polys)?, c.rule, vec![c.site])
                }
                Guard::Index(p, i) => {
                    let (i, len) = (self.word(i)?, self.place_length(p)?);
                    Stmt::Check(
                        vec![i.clone(), len.plus(&i, -1).shift(-1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Span(p, i, n) => {
                    let (i, len) = (self.word(i)?, self.place_length(p)?);
                    Stmt::Check(
                        vec![i.clone(), len.plus(&i, -1).shift(-i128::from(*n))],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Range(Val::Name(s), a, b) => {
                    let (a, b) = (self.word(a)?, self.word(b)?);
                    let len = self.place_length(&Place::Name(*s))?;
                    Stmt::Check(
                        vec![a.clone(), b.plus(&a, -1), len.plus(&b, -1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Below(k, bits) => {
                    let k = self.word(k)?;
                    Stmt::Check(
                        vec![k.clone(), k.scale(-1).shift(i128::from(*bits) - 1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Scalar(n, t) => {
                    let ps = self.scalar(*n, t).ok_or("a rule outside the fragment")?;
                    Stmt::Check(ps, c.rule, vec![c.site])
                }
                Guard::Rule(r) => {
                    let ps = self
                        .equal_columns(*r)
                        .ok_or("a rule outside the fragment")?;
                    Stmt::Check(ps, c.rule, vec![c.site])
                }
                Guard::NonZero(Val::Lit(Lit::Int(k))) if *k != 0 => {
                    Stmt::Check(vec![], c.rule, vec![c.site])
                }
                Guard::NoOverflow(_, Val::Lit(Lit::Int(k)), _) if *k != -1 => {
                    Stmt::Check(vec![], c.rule, vec![c.site])
                }
                // A value other than zero is below it or above it.
                Guard::NonZero(d @ Val::Name(_)) => {
                    let (at, d) = (self.val(d)?, self.word(d)?);
                    let below = Ex::Op(Calc::Lt, vec![at, Ex::Lit(0)]);
                    let shown = |p| vec![Stmt::Check(vec![p], c.rule, vec![c.site])];
                    self.by_test(below, shown(d.scale(-1).shift(-1)), shown(d.shift(-1)))
                }
                Guard::NoOverflow(a, d @ Val::Name(_), bits) => {
                    let least = -(1i128 << (bits - 1));
                    let (at, a) = (self.val(d)?, self.word(a)?);
                    let turns = Ex::Op(Calc::Eq, vec![at, Ex::Lit(-1)]);
                    let past = vec![a.shift(-least - 1)];
                    let shown = Stmt::Check(past, c.rule, vec![c.site]);
                    self.by_test(turns, vec![shown], Vec::new())
                }
                _ => return Err("a check other than a clause or an index"),
            },
            // A `?` hands back the error it met, which the model holds
            // nothing of: any value, where no clause of the result needs it.
            St::Return { is_try: true, .. }
                if self.body.post.is_empty() && self.returned.is_none() =>
            {
                self.through_test(None, Stmt::Ret)
            }
            St::Return { is_try: true, .. } => return Err("a return of a `?`"),
            St::Do { .. } => return Err("a call for its effect on its arguments"),
            St::Store {
                place: Place::Global(_),
                ..
            } => return Err("a store into module state"),
            St::Store {
                place: Place::Name(_),
                ..
            } => return Err("a store of an array into another"),
            St::Store { .. } => return Err("a store outside the fragment"),
            _ => return Err("a row outside the fragment"),
        }))
    }
}

/// The expression of `rhs`, set into a slot of window `w`: an operation's
/// literals read in its operands' window, which a comparison takes from a
/// name it compares and every other operation from `w`.
fn ex(rhs: &Rhs, slots: &Slots, w: Option<(i128, u128)>) -> Result<Ex, Unfit> {
    let (op, args) = match rhs {
        Rhs::Val(v) => return val(v, slots, w),
        // A value of a type with a rule is the value the rule was asked of.
        Rhs::Call {
            kind: Callee::Named | Callee::Proven,
            args,
            ..
        } if matches!(args[..], [(Arg::Val(Val::Name(_)), _)]) => match &args[..] {
            [(Arg::Val(v), _)] => return val(v, slots, w),
            _ => return Err("a call"),
        },
        // An operator on arrays, a string's equality, reads their contents,
        // which no slot holds.
        Rhs::Prim(_, args, _)
            if args
                .iter()
                .any(|v| matches!(v, Val::Name(n) if slots.list(n.index()))) =>
        {
            return Err("an operator on an array")
        }
        // An operator on a float or another value the model holds nothing
        // of answers any value.
        Rhs::Prim(_, args, _)
            if (args.iter()).any(
                |v| matches!(v, Val::Name(n) if matches!(slots.kind(n.index()), Kind::Opaque)),
            ) =>
        {
            return Err("an operator on a value the model holds nothing of")
        }
        Rhs::Prim(op, args, _) => (op, args),
        // A call of a function a quantifier calls is its relation on the
        // words of the two arguments.
        Rhs::Call {
            callee,
            kind: Callee::Fn(_),
            args,
            solved,
            ..
        } => {
            let k = slots
                .rel(callee, solved.iter().map(|(_, b)| b))
                .ok_or("a call")?;
            let word = |a: &Arg| match a {
                Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) if slots.word(n.index()) => {
                    Ok(Ex::Var(n.index()))
                }
                _ => Err("a relation on other than two words"),
            };
            return match &args[..] {
                [(a, _), (b, _)] => Ok(slots.relates(k, word(a)?, word(b)?)),
                _ => Err("a relation on other than two words"),
            };
        }
        _ => return Err("a right-hand side other than a value or an operator"),
    };
    let named = args.iter().find_map(|v| match v {
        Val::Name(n) => Some(slots.window(n.index())),
        Val::Lit(_) => None,
    });
    // A value of a type parameter is a word that stands for it. Its `==` is
    // the type's own, which may tell a value from itself, as a `Float64`'s
    // does, or call two values equal.
    let opaque = |v: &Val| matches!(v, Val::Name(n) if slots.opaque[n.index()]);
    if args.iter().any(opaque) {
        return Err("an operation on a value of a type parameter");
    }
    let w = match op {
        Op::Bin(
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::Lt
            | BinOp::LtEq
            | BinOp::Gt
            | BinOp::GtEq
            | BinOp::And
            | BinOp::Or,
        ) => named,
        Op::Conv(_) => named,
        _ => Some(w),
    };
    // Literals alone carry no type: one past `Int64` could be a `UInt64`'s.
    let w = w.or_else(|| {
        (args.iter())
            .all(|v| !matches!(v, Val::Lit(Lit::Int(i)) if *i < 0))
            .then_some(None)
    });
    let Some(w) = w else {
        return Err("an operation on negative literals alone");
    };
    let mut args = (args.iter().map(|v| val(v, slots, w))).collect::<Result<Vec<_>, _>>()?;
    let head = match (op, args.len()) {
        // An integer's conversion is its value, wrapped by the let's width.
        (Op::Conv(Type::Int | Type::IntN { .. }), 1) => return Ok(args.remove(0)),
        (Op::Un(UnOp::Neg), 1) => Calc::Neg,
        // A Bool is not when it is at most 0, a comparison a branch on the
        // negation reads back.
        (Op::Un(UnOp::Not), 1) => {
            args.push(Ex::Lit(0));
            Calc::Le
        }
        (Op::Bin(b), 2) => match b {
            BinOp::Add => Calc::Add,
            BinOp::Sub => Calc::Sub,
            BinOp::Mul => Calc::Mul,
            BinOp::Eq => Calc::Eq,
            BinOp::NotEq => Calc::Ne,
            BinOp::Lt => Calc::Lt,
            BinOp::LtEq => Calc::Le,
            BinOp::Gt | BinOp::GtEq => {
                args.reverse();
                match b {
                    BinOp::Gt => Calc::Lt,
                    _ => Calc::Le,
                }
            }
            BinOp::And => Calc::And,
            BinOp::Or => Calc::Or,
            BinOp::Div => {
                return match args.pop() {
                    Some(Ex::Lit(d)) if d >= 1 => Ok(Ex::Div(Box::new(args.remove(0)), d as u64)),
                    _ => Err("a divisor other than a positive literal"),
                };
            }
            _ => return Err("an operator outside the fragment"),
        },
        _ => return Err("an operator outside the fragment"),
    };
    Ok(Ex::Op(head, args))
}

/// Value `v`; a literal reads in window `w` of its type.
fn val(v: &Val, slots: &Slots, w: Option<(i128, u128)>) -> Result<Ex, Unfit> {
    match v {
        Val::Name(n) if slots.whole(n.index()) => Err("a record or a sum as a value"),
        Val::Name(n) => Ok(Ex::Var(n.index())),
        Val::Lit(Lit::Int(i)) => Ok(Ex::Lit(lit_in(*i, w))),
        Val::Lit(Lit::Bool(b)) => Ok(Ex::Lit(i128::from(*b))),
        Val::Lit(Lit::Byte(b)) => Ok(Ex::Lit(i128::from(*b))),
        Val::Lit(_) => Err("a literal other than an integer or a Boolean"),
    }
}

impl Logic {
    /// Loads an image `vyrn_logic::image` wrote from a checked export.
    pub fn from_image(image: &[u8]) -> Result<Logic, String> {
        image::load(image).map(|env| Logic { env })
    }

    /// The value the definition `name` stands for.
    pub fn value(&mut self, name: &str) -> ExprId {
        let n = self.env.store.name(name);
        match self.env.get(n).map(|c| &c.kind) {
            Some(vyrn_logic::Kind::Def { value, .. }) => *value,
            _ => panic!("`{name}` is a definition of the model"),
        }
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

    /// `Bool.true` or `Bool.false`.
    pub fn bool(&mut self, b: bool) -> ExprId {
        self.k(if b { vyrn_logic::ON } else { vyrn_logic::OFF }, 0)
    }

    pub fn nat(&mut self, n: u64) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    /// The natural `n`, which may pass `u64`.
    pub fn nat_wide(&mut self, n: u128) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    pub fn int(&mut self, v: i128) -> ExprId {
        match v >= 0 {
            true => {
                let n = self.env.store.nat_lit(BigUint::from(v as u128));
                self.app(vyrn_logic::INT[1], 0, &[n])
            }
            false => {
                let n = self.env.store.nat_lit(BigUint::from((-1 - v) as u128));
                self.app(vyrn_logic::INT[2], 0, &[n])
            }
        }
    }

    /// The weak head normal form of `e` over locals of the types `locals`.
    pub fn whnf(&mut self, locals: &[ExprId], e: ExprId) -> Option<ExprId> {
        self.env.session_in(locals).whnf(e).ok()
    }

    /// Which argument the recursor `head` waits for.
    pub fn major(&self, head: ExprId) -> Option<usize> {
        let (n, _) = self.env.store.head_const(head)?;
        match &self.env.get(n)?.kind {
            vyrn_logic::Kind::Rec(r) => {
                Some((r.num_params + r.num_motives + r.num_minors + r.num_indices) as usize)
            }
            _ => None,
        }
    }

    /// The natural `e` evaluates to.
    pub fn nat_value(&mut self, locals: &[ExprId], e: ExprId) -> Option<i128> {
        let v = self.whnf(locals, e)?;
        if let Expr::Nat(i) = self.env.store.node(v) {
            return i128::try_from(self.env.store.nat_value(i)).ok();
        }
        let (head, args) = self.env.store.spine(v);
        let (head, _) = self.env.store.head_const(head)?;
        match self.env.store.show_name(head) {
            n if n == vyrn_logic::NAT[1] => Some(0),
            n if n == vyrn_logic::NAT[2] => Some(self.nat_value(locals, *args.first()?)? + 1),
            _ => None,
        }
    }

    pub fn nat_ty(&mut self) -> ExprId {
        self.k(vyrn_logic::NAT[0], 0)
    }

    /// `@Eq.refl Bool true`, the proof that a closed `Bool` evaluating to
    /// `true` is `true`.
    pub fn refl_true(&mut self) -> ExprId {
        let (bool, yes) = (self.k(vyrn_logic::BOOL, 0), self.k(vyrn_logic::ON, 0));
        self.refl(bool, yes)
    }

    /// Checks the closed `value` against the closed type `ty`.
    pub fn check(&mut self, ty: ExprId, value: ExprId) -> Result<(), String> {
        self.env.check(ty, value).map_err(|e| e.to_string())
    }

    /// `Equal.refl ty v`, for `ty` a type in `Type`.
    pub fn refl(&mut self, ty: ExprId, v: ExprId) -> ExprId {
        let st = &mut self.env.store;
        let z = st.zero();
        let refl = st.name(vyrn_logic::REFL);
        let refl = st.cnst(refl, &[z]);
        st.apps(refl, &[ty, v])
    }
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
        assert_eq!(sliced(ss.clone(), test, false), ss);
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
        let [Stmt::Block(b), Stmt::Check(..)] = &sliced(ss, test, false)[..] else {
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
