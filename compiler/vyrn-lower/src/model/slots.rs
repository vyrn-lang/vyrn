//! Slots: where the model keeps each name of a body, and the kinds of value it reads.

use super::*;

/// The slots that hold a predicate's value on an array where a clause reads
/// it: each `(call, array, slot)` is set where the body starts and again
/// after each write of the array, so it holds the call's value on the array
/// as it stands. A loop invariant states the predicate as the slot, and a
/// law's call assumes it, so a proof of an array's order through a loop
/// reads no quantifier.
#[derive(Default)]
pub(super) struct Ghosts {
    pub(super) known: Vec<(usize, usize, usize)>,
    pub(super) wanted: std::cell::RefCell<Vec<(usize, usize)>>,
    /// Whether the model is for a proof of the body's checks, which asks
    /// nothing of the result clause and leaves out each quantifier the model
    /// does not read: the function's own proof shows both.
    pub(super) kept: bool,
}

impl Ghosts {
    /// The slot of call `k` on array `a`, where one is known; else `None`,
    /// and the pair is wanted.
    pub(super) fn slot(&self, k: usize, a: usize) -> Option<usize> {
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

/// What a name of the body holds in the model.
pub(super) enum Kind {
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
pub(super) struct Variant {
    pub(super) name: String,
    /// How far past the tag's slot payload 0 is.
    pub(super) past: usize,
    pub(super) held: Vec<Type>,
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

/// The declaration of `name`: the program's, or the prelude's of a record that only
/// a generator reads, which no program holds.
fn declared<'t>(name: &str, types: &'t Types) -> Option<&'t TypeDecl> {
    types
        .get(name)
        .or_else(|| vyrn_frontend::prelude::gen_record(name))
}

/// The fields of the record `ty` names, where each is an integer or a
/// `Bool` and there is one at least.
fn record_of(ty: &Type, types: &Types) -> Option<Vec<Field>> {
    let fields = match ty {
        Type::Record(fs) => fs.clone(),
        Type::Named(n) => match declared(n, types)? {
            TypeDecl {
                base: Type::Record(fs),
                type_params,
                ..
            } if type_params.is_empty() => fs.clone(),
            _ => return None,
        },
        _ => return None,
    };
    (!fields.is_empty() && fields.iter().all(|f| bounds(&f.ty).is_some())).then_some(fields)
}

/// The fields of the record `ty` names, a generic one's at its type
/// arguments.
pub(super) fn record_fields(ty: &Type, types: &Types) -> Option<Vec<Field>> {
    match ty {
        Type::Record(fs) => Some(fs.clone()),
        Type::Named(n) => match declared(n, types)? {
            TypeDecl {
                base: Type::Record(fs),
                type_params,
                ..
            } if type_params.is_empty() => Some(fs.clone()),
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
                placed: false,
            }),
            Some(fs) if out.len() + fs.len() < WIDE => flat(&fs, types, &format!("{name}."), out)?,
            Some(_) => return Err("a record of more fields than a clause numbers"),
            // Any other field has a slot no row reads: a read of it sets any
            // value, a write of it sets nothing.
            None => out.push(Field {
                name,
                ty: f.ty.clone(),
                placed: false,
            }),
        }
    }
    Ok(())
}

/// The type of the elements of `ty`, a string or an array of words.
pub(super) fn inner_elem(ty: &Type) -> Option<Type> {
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
pub(super) fn part_window(ty: &Type, most: i128) -> Option<(i128, i128)> {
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
        Type::Named(n) => match declared(n, types) {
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
                                placed: f.placed,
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
    match declared(n, types) {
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
    let decl = |n: &str| declared(n, types).map(|d| &d.base);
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
    pub(super) bounds: Vec<Option<(i128, i128)>>,
    /// Whether each name holds a value of a type parameter, which only an
    /// equality may compare.
    pub(super) opaque: Vec<bool>,
    /// The result's [`window`]; `None` where every `return` hands back a
    /// literal, whose type the body does not say.
    result_window: Option<Option<(i128, u128)>>,
    /// What the result holds: its parts precede [`Slots::r`].
    result: Kind,
    /// The slot a switch sets to whether its arm's tag is the scrutinee's.
    pub(super) test: usize,
    /// For each loop that states a measure, by its clause's line, the slot
    /// that holds the measure where a turn starts.
    measures: Vec<(usize, usize)>,
    /// The first of the slots that hold what a call's result clause reads as
    /// `old(..)`, set before the call ([`Arrays::ensured`]); every call takes
    /// the same.
    pub(super) old: usize,
    /// The functions a clause's quantifier calls, relation `k` the `k`th,
    /// each at its type arguments and with the row the body's calls of it
    /// reach.
    rels: Vec<Rel>,
    /// The functions the body calls whose result clause states a
    /// quantifier, call `k` the `k`th, each with its type arguments here and
    /// its clause's quantifiers: a call assumes them.
    pub(super) calls: Vec<Called>,
    /// The first of the slots the implications of the result clause take,
    /// one for each atom's value and one for each element index it reads.
    pub(super) clause: usize,
    /// How a refusal spells each of those slots: the atom's clause text, or
    /// the index of an element it reads.
    clause_names: Vec<String>,
    /// The first of the slots a call of a law takes.
    pub(super) law: usize,
    /// The first of the [`GHOSTS`] slots [`Ghosts`] take.
    pub(super) ghost: usize,
    /// The relations of `std/sorting`'s `before`, which are orders
    /// ([`Typing::o`]), and each `(t, (a, b))` where order `t` is `a` then
    /// `b` ([`Typing::t`]).
    orders: Vec<usize>,
    thens: Vec<(usize, (usize, usize))>,
    /// Each `(t, a)` where order `t` is order `a` reversed ([`Typing::d`]).
    turns: Vec<(usize, usize)>,
    /// How each relation compares two integers ([`compares`]).
    pub(super) compares: Vec<Option<bool>>,
    /// Each name of a validated integer type, with what the type's rule
    /// states of it.
    rules: Vec<(usize, Vec<Poly>)>,
    /// The result's slot, past every part's.
    pub r: usize,
}

/// A relation: a function a quantifier calls, at its type arguments, and
/// the row the body's calls of it reach.
#[derive(Clone, Debug)]
pub(super) struct Rel {
    name: String,
    args: Vec<Bound>,
    row: Option<FnId>,
}

/// A function the body calls whose result clause states a quantifier.
#[derive(Clone, Debug)]
pub(super) struct Called {
    row: FnId,
    /// The call's type arguments, by the callee's parameter name.
    pub(super) solved: QuickMap<String, Bound>,
    pub(super) post: Vec<Bounded>,
    /// What theorems show of a function to `Prop`.
    pub(super) claims: Claims,
}

/// The implications of law `l` at a call's type arguments `solved`.
/// `st` with each type argument of its call at `solved`.
pub(super) fn at_solved(st: &Stated, solved: &[(String, Bound)]) -> Stated {
    let sub: QuickMap<String, Bound> = solved.iter().cloned().collect();
    let mut st = st.clone();
    if let Head::Call(_, ts) = &mut st.atom.head {
        for t in ts.iter_mut() {
            *t = substitute_bound(t, &sub);
        }
    }
    st
}

pub fn law_implied(l: &vyrn_frontend::core::Law, solved: &[(String, Bound)]) -> Vec<Implied> {
    let sub: QuickMap<String, Bound> = solved.iter().cloned().collect();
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
fn called(a: &Arms, sub: &QuickMap<String, Bound>, out: &mut Vec<Rel>) {
    fn arm(t: &Arm, sub: &QuickMap<String, Bound>, out: &mut Vec<Rel>) {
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
pub(super) fn turns(before: Option<&str>, rels: &[Rel]) -> Vec<(usize, usize)> {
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
pub(super) fn laws(
    before: Option<&str>,
    rels: &mut Vec<Rel>,
) -> (Vec<usize>, Vec<(usize, (usize, usize))>) {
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
pub(super) fn compares(args: &[Bound], types: &Types) -> Option<bool> {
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
        let own = QuickMap::default();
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
            let solved: QuickMap<String, Bound> = solved.iter().cloned().collect();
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
                    let solved: QuickMap<String, Bound> =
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
    pub(super) fn measure(&self, line: usize) -> Option<usize> {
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
    pub(super) fn call(&self, g: FnId, solved: &[(String, Bound)]) -> Option<usize> {
        let solved: QuickMap<String, Bound> = solved.iter().cloned().collect();
        self.calls
            .iter()
            .position(|c| c.row == g && c.solved == solved)
    }

    pub(super) fn kind(&self, x: usize) -> &Kind {
        match x == self.r {
            true => &self.result,
            false => self.kinds.get(x).unwrap_or(&Kind::Scalar),
        }
    }

    pub(super) fn array(&self, x: usize) -> bool {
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
    pub(super) fn relates(&self, k: usize, x: Ex, y: Ex) -> Ex {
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
    pub(super) fn word(&self, x: usize) -> bool {
        self.words
            .get(x)
            .copied()
            .unwrap_or(x == self.r && self.result_word)
    }

    /// The same of the word of each element of array `a`.
    pub(super) fn elem_word(&self, a: usize) -> bool {
        self.elem_words.get(a).copied().unwrap_or(false)
    }

    /// Whether name `x` is a record or a sum, which a row reads part by part.
    pub(super) fn whole(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Record { .. } | Kind::Sum { .. })
    }

    /// The parts of name `x`, each its slot and how Vyrn spells it after the
    /// name: a record's fields, or a sum's tag and every variant's payloads.
    pub(super) fn parts(&self, x: usize) -> Vec<(usize, String)> {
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
    pub(super) fn sum(&self, x: usize) -> Option<(usize, &Rc<[Variant]>)> {
        match self.kind(x) {
            Kind::Sum { tag, variants } => Some((*tag, variants)),
            _ => None,
        }
    }

    /// The tag of variant `c` of sum name `x`.
    pub(super) fn variant(&self, x: usize, c: &str) -> Option<usize> {
        self.sum(x)?.1.iter().position(|v| v.name == c)
    }

    /// The [`window`] literal `v` returned reads in; `Err` for a negative
    /// one where no `return` names the result's type, which could be a
    /// `UInt64` past `Int64`.
    pub(super) fn result_window(&self, v: &Val) -> Result<Option<(i128, u128)>, Unfit> {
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
    pub(super) fn slot_window(&self, x: usize) -> Option<(i128, u128)> {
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
    pub(super) fn record(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Record { .. })
    }

    /// Whether name `x` is an array of records.
    pub(super) fn records(&self, x: usize) -> bool {
        matches!(self.kind(x), Kind::Records { .. })
    }

    /// Whether name `x` is an array of words.
    pub(super) fn words(&self, x: usize) -> bool {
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
    pub(super) fn list_elem<'t>(&self, ty: &'t Type) -> Option<&'t Type> {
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
    pub(super) fn lists(&self, x: usize) -> Vec<(usize, Option<&Field>)> {
        match self.kind(x) {
            Kind::Records { first, fields } => (std::iter::once(x).chain(*first..))
                .zip(fields.iter().map(Some))
                .collect(),
            _ => vec![(x, None)],
        }
    }

    /// The array of field `f` of the records array name `x` holds.
    pub(super) fn list_of(&self, x: usize, f: &str) -> Option<usize> {
        let lists = self.lists(x).into_iter();
        lists
            .filter_map(|(a, g)| Some((a, g?)))
            .find(|(_, g)| g.name == f)
            .map(|(a, _)| a)
    }

    /// The type of the elements of array `a`: a name's, or the one beside a
    /// field's slot.
    pub(super) fn elem_type(&self, a: usize) -> Option<&Type> {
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
    pub(super) fn elem_window(&self, x: usize) -> Option<(i128, u128)> {
        match self.kind(x) {
            Kind::Array { elem } => window(elem),
            _ => None,
        }
    }

    /// The [`window`] of name `x`'s type.
    pub(super) fn window(&self, x: usize) -> Option<(i128, u128)> {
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
    pub(super) fn part(&self, x: usize, f: &str) -> Option<usize> {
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

pub(super) fn code(a: usize, j: usize, r: usize) -> Option<usize> {
    let q = a.checked_mul(WIDE)?.checked_add(j)?;
    ATOMS.checked_add(q.checked_mul(3)?)?.checked_add(r)
}

/// The length of array `a`.
pub fn len_at(a: usize) -> Option<usize> {
    code(a, 0, 0)
}

/// Whether builtin `callee` answers a copy of its first argument.
pub(super) fn copies(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Same { from: 0 })
}

/// Whether builtin `callee` answers its first argument with its second
/// pushed.
pub(super) fn pushes(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Extend { from: 0, elem: 1 })
}

/// Whether builtin `callee` answers the array it takes as its first
/// argument, element for element.
pub(super) fn holds(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Copy { from: 0 })
}

/// Whether builtin `callee` answers its first argument, which it takes, with
/// at most an element more, so both are one array.
pub(super) fn grows(callee: &str) -> bool {
    pushes(callee) || holds(callee)
}

/// Whether builtin `callee` drops the last element of its first argument.
pub(super) fn pops(callee: &str) -> bool {
    prelude::flows(callee).contains(&Flow::Truncate { arr: 0 })
}

/// The record name a field place starts from, and the fields on the way
/// to the last, each with its dot: `r.a.b` is `r` and `a.`.
pub(super) fn path(p: &Place) -> Option<(Name, String)> {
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
pub(super) static BYTE: Type = Type::IntN {
    bits: 8,
    signed: false,
};

/// For each name, whether it is a local array some row stores another
/// array into: not the one a push, a pop or a borrow of it answers, which
/// is the same array ([`Arrays::root`]).
pub(super) fn reassigned(body: &Body, slots: &Slots) -> Vec<bool> {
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
