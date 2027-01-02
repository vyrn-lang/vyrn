//! What single rows of a body bind: a literal, a copy, a variant, a loop over an array.

use super::*;

/// States each atom of `then` under every binding of the free type
/// parameters with which each atom of `when` holds in `st`. A free
/// parameter is a [`Type::Param`] left as a whole type argument of a call
/// once the call's and the instance's arguments are in: it ranges over the
/// arguments of the atoms `st` holds that match the rest of the atom.
pub(super) fn imply(st: &mut State, when: &[Opaque], then: &[Opaque]) {
    let mut bindings: Vec<QuickMap<String, Bound>> = vec![QuickMap::default()];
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
pub(super) fn bound(o: &Opaque, b: &QuickMap<String, Bound>) -> Opaque {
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
pub(super) fn matches(w: &Opaque, s: &Opaque, b: &mut QuickMap<String, Bound>) -> bool {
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
pub(super) const STORE: prelude::Role = prelude::Role::IndexStore;

pub(super) const READ: prelude::Role = prelude::Role::Index;

/// The name [`Facts::intrinsic`] keeps the clauses of the member of `role` of
/// the built-in type `key` by.
pub(super) fn place_name(role: prelude::Role, key: &str) -> String {
    vyrn_frontend::types::impl_method_name(role.name(), key, role.member(0))
}

/// The type parameters of the impl member `f` that the receiver type `ty`'s
/// type arguments bind.
pub(super) fn receiver_bound(f: &Function, ty: &Type) -> Vec<(String, Bound)> {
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
pub(super) fn arg_val(a: &Arg) -> Option<Val> {
    match a {
        Arg::Val(v) => Some(v.clone()),
        Arg::Place(Place::Name(n)) => Some(Val::Name(*n)),
        Arg::Place(_) => None,
    }
}

/// The variant the one `let` of `r` in `body` makes, `C(..)` or `N`, where
/// no row stores into `r`.
pub(super) fn literal<'b>(body: &'b Body, r: Name, program: &Program) -> Option<&'b str> {
    variant_of(let_of(body, r)?, program).map(|(c, _)| c)
}

/// The name `n` is a structural copy of (`let n = @copy(read m)`), where the
/// body writes neither: the two hold one value.
pub(super) fn copied_from(body: &Body, n: Name) -> Option<Name> {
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
pub(super) fn written(body: &Body, n: Name) -> bool {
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
pub(super) fn variant_of<'r>(
    rhs: &'r Rhs,
    program: &Program,
) -> Option<(&'r str, &'r [(Arg, Capability)])> {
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
pub(super) fn arm_variant<'v>(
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
pub(super) fn paid(o: &Opaque, v: Name, t: Name, k: usize) -> Option<Opaque> {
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
pub(super) fn unpaid(o: &Opaque, t: Name, binds: &[Name]) -> Opaque {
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
pub(super) fn same_as(o: &Opaque, n: Name) -> Option<Name> {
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
pub(super) fn one(v: Val) -> Side {
    Side {
        first: (1, Operand { of: v, part: None }),
        rest: Vec::new(),
    }
}

/// A `for` over the array `xs` that ends only after its last element, `x`
/// each turn's.
pub(super) struct Walk {
    pub(super) xs: Name,
    x: Name,
}

impl Walk {
    /// Whether `o` is an atom of each element of the array.
    pub(super) fn of(&self, o: &Opaque, key: usize) -> bool {
        o.args[key] == Element::Side(one(Val::Name(self.xs)))
    }

    /// The atom `o` of each element at this turn's.
    pub(super) fn at(&self, o: &Opaque, key: usize) -> Opaque {
        let mut o = o.clone();
        o.args[key] = Element::Side(one(Val::Name(self.x)));
        o
    }

    /// The atoms `st` holds of this turn's element, as atoms of each element.
    pub(super) fn shown(&self, st: &State) -> Vec<(Opaque, usize)> {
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
pub(super) fn walk_of(body: &Body, rows: &[St]) -> Option<Walk> {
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
pub(super) fn breaks(rows: &[St]) -> usize {
    let of = |s: &St| match s {
        St::Break { .. } => 1,
        St::Loop { .. } => 0,
        s => s.lists().map(|l| breaks(l)).sum(),
    };
    rows.iter().map(of).sum()
}

/// The entries of `a` that `b` holds too.
pub(super) fn both<T: Clone + PartialEq>(a: &[T], b: &[T]) -> Vec<T> {
    a.iter().filter(|x| b.contains(x)).cloned().collect()
}

/// Adds each of `more` to `into`, once.
pub(super) fn add<T: PartialEq>(into: &mut Vec<T>, more: impl IntoIterator<Item = T>) {
    for x in more {
        if !into.contains(&x) {
            into.push(x);
        }
    }
}

/// `xs[i] == v`, which a store of `v` into `xs[i]` states.
pub(super) fn element(xs: Name, i: &Val, v: &Val) -> Opaque {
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
pub(super) fn emptied(o: &Opaque) -> Option<Name> {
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
pub(super) fn some_tag(rhs: &Rhs, program: &Program) -> Option<u64> {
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
pub(super) fn variants<'t>(ty: &'t Type, program: &'t Program) -> Option<Cow<'t, [EnumVariant]>> {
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
pub(super) fn distinct(body: &Body, a: &Element, b: &Element) -> bool {
    let lit = |e: &Element| match e {
        Element::Side(s) => constant(body, &s.alone().filter(|o| o.part.is_none())?.of),
        _ => None,
    };
    matches!((lit(a), lit(b)), (Some(x), Some(y)) if x != y)
}
