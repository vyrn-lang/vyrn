//! The rule of an integer type, as comparisons of its value.

use super::*;

/// The callee `name` as a source writes it: a clause's [`word`] without its mark.
pub fn written(name: &str) -> &str {
    match name {
        OLD | DECREASES => &name[1..],
        _ => name,
    }
}

/// One side of a comparison in the clause `of` states in `f`, with its
/// integer type; `None` for a literal, which takes the other side's.
pub(super) fn operand(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let Expr::Call {
        name,
        type_args,
        args,
        ..
    } = e
    else {
        return read(of, e, decls, false);
    };
    if name == PAYLOAD {
        return payload(of, args, decls);
    }
    match (name == OLD, of, type_args.as_slice(), args.as_slice()) {
        (true, Of::Result(_), [], [e]) => read(of, e, decls, true),
        (true, Of::Result(_), _, _) => Err(of.form()),
        (true, ..) => Err(rule!(OldOutside)),
        (false, ..) => Err(of.form()),
    }
}

/// The spelling of the integer a `Some` result holds in a result clause:
/// `@some(value)`. The `y` of `value == C(y) ==>` reads as it. `@` is no
/// identifier character, so only the compiler writes it: the erasure of a
/// value type ([`crate::ctor`]), where `Option<Index<xs>>` states
/// `@some(value) < xs.length`, and [`bind_payload`].
pub const PAYLOAD: &str = "@some";

/// [`operand`] of `@some(value)` in the clause `of`: the integer the
/// result holds where it is `Some`, as the part [`PAYLOAD`] of `Name(0)`.
pub(super) fn payload(
    of: Of,
    args: &[Expr],
    decls: &dyn Decls,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let (
        Of::Result(_),
        [Expr::Var { name, .. }, Expr::Var { name: c, .. }, Expr::Int(i, _), Expr::Int(..)],
    ) = (of, args)
    else {
        return Err(of.form());
    };
    let Type::Enum(vs) = crate::types::resolve(of.subject(), decls) else {
        return Err(of.form());
    };
    let at = (vs.iter().find(|v| v.name == *c))
        .and_then(|v| v.payload.get(usize::try_from(*i).ok()?))
        .map(|p| crate::types::resolve(p, decls));
    match at.filter(|p| name == "value" && p.is_integral()) {
        Some(p) => Ok((
            Operand {
                of: Val::Name(Name(0)),
                part: Some(payload_part(c, *i as usize)),
            },
            Some(p),
        )),
        None => Err(of.form()),
    }
}

/// [`operand`] of `e`, a literal or a read of a name, inside `old(..)`
/// where `old`.
pub(super) fn read(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
    old: bool,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let form = || of.form();
    let lit = |n: Option<i64>| {
        let of = Val::Lit(Lit::Int(n.filter(|_| !old).ok_or_else(form)?));
        Ok((Operand { of, part: None }, None))
    };
    let integer = |t: Type| match t.is_integral() {
        true => Ok(t),
        false => Err(form()),
    };
    let (name, part) = match e {
        Expr::Int(n, _) => return lit(Some(*n)),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => return lit(n.checked_neg()),
            _ => return Err(form()),
        },
        Expr::Var { name, .. } => (name, None),
        Expr::Field { expr, field, .. } => match &**expr {
            Expr::Var { name, .. } => (name, Some(field.clone())),
            // A field's length, one level deep: `value.shape.length`.
            Expr::Field { expr, field: f, .. } if crate::prelude::is_length(field) => match &**expr
            {
                Expr::Var { name, .. } => (name, Some(format!("{f}.{field}"))),
                _ => return Err(form()),
            },
            _ => return Err(form()),
        },
        _ => return Err(form()),
    };
    let (j, ty) = sibling(of, name, old)?;
    let length = crate::prelude::LENGTH;
    // `x.length` on a user type reads the part its `impl Length` states.
    let part = match part {
        Some(p) if p == length => match crate::types::length_part(ty, decls) {
            Some(m) if m != length => Some(m.to_string()),
            _ => Some(p),
        },
        p => p,
    };
    let base = crate::types::resolve(ty, decls);
    let field = |name: &str| {
        let fs = crate::types::record_fields(&base, decls).ok_or_else(form)?;
        let t = &fs.iter().find(|x| x.name == name).ok_or_else(form)?.ty;
        Ok(crate::types::resolve(t, decls))
    };
    let measured = |t: &Type, part: &str| match crate::prelude::measured_by(part) {
        Some(crate::prelude::Role::Length) => crate::types::length_part(t, decls) == Some(length),
        r => r.is_some_and(|r| crate::prelude::built_in(r.name(), t)),
    };
    let ty = match part.as_deref() {
        None => integer(base)?,
        Some(p) if measured(&base, p) => Type::Int,
        Some(p) => match p.split_once('.') {
            Some((f, len)) if measured(&field(f)?, len) => Type::Int,
            Some(_) => return Err(form()),
            None => integer(field(p)?)?,
        },
    };
    let of = Val::Name(Name(j as u32));
    Ok((Operand { of, part }, Some(ty)))
}

/// Whether `decl` is a validated integer type: a construction of it from a
/// name is a check row ([`Guard::Scalar`]).
pub fn integer_rule(decl: &TypeDecl) -> bool {
    decl.predicate.is_some()
        && decl.type_params.is_empty()
        && crate::validate::width(&decl.base).is_some()
}

/// The name `rhs` constructs a validated integer type from at run time, and
/// the type: `T(consume n)`. A constant the checker proved is a
/// [`Callee::Proven`] call and has no row.
pub fn scalar_arg(rhs: &Rhs, decls: &dyn Decls) -> Option<(Name, String)> {
    let Rhs::Call {
        callee,
        args,
        kind: Callee::Named,
        ..
    } = rhs
    else {
        return None;
    };
    let [(Arg::Val(Val::Name(n)), _)] = args.as_slice() else {
        return None;
    };
    integer_rule(decls.decl(callee)?).then(|| (*n, callee.clone()))
}

/// The comparisons the rule of the validated integer type `decl` states of
/// every value of it, over `Val::Name(Name(0))` for `value` ([`Atom::with`]),
/// and whether they are the whole rule. Each `&&` operand that compares
/// `value` or an integer literal the base holds is one. Any other operand
/// states none: a `||`, arithmetic, which wraps, `=~` or a call. `None` where
/// [`integer_rule`] is false.
pub fn scalar_rule(decl: &TypeDecl) -> Option<(Vec<Atom>, bool)> {
    if !integer_rule(decl) {
        return None;
    }
    let mut atoms = Vec::new();
    let whole = scalar_conjuncts(decl.predicate.as_ref()?, &decl.base, &mut atoms);
    Some((atoms, whole))
}

/// Appends the comparisons of `e`, one `&&` operand of a rule over `value`
/// of the integer type `ty`, and answers whether they are all of `e`.
fn scalar_conjuncts(e: &Expr, ty: &Type, out: &mut Vec<Atom>) -> bool {
    let Expr::Binary { op, lhs, rhs, .. } = e else {
        return false;
    };
    if *op == BinOp::And {
        let l = scalar_conjuncts(lhs, ty, out);
        return scalar_conjuncts(rhs, ty, out) && l;
    }
    let Some((bits, signed)) = crate::validate::width(ty) else {
        return false;
    };
    let lit = |k: i64| (crate::validate::wrap(k, bits, signed) == k).then(|| Val::Lit(Lit::Int(k)));
    let operand = |e: &Expr| {
        let of = match e {
            Expr::Var { name, .. } if name == "value" => Val::Name(Name(0)),
            Expr::Int(k, _) => lit(*k)?,
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } => match &**expr {
                Expr::Int(k, _) => lit(k.checked_neg()?)?,
                _ => return None,
            },
            _ => return None,
        };
        Some(Operand { of, part: None })
    };
    match (op.compare(), operand(lhs), operand(rhs)) {
        (Some(_), Some(l), Some(r)) => {
            out.push(Atom {
                l: Side::one(l),
                op: *op,
                r: Side::one(r),
                ty: ty.clone(),
            });
            true
        }
        _ => false,
    }
}

/// The name `name` names in the clause `of`, inside `old(..)` where `old`,
/// as [`Of`] numbers it, and its declared type. `value` is the clause's own
/// subject. A parameter clause may name an earlier `read` parameter, a
/// result clause any `read` or `modify` parameter, and a `let` clause or an
/// invariant a local name in scope.
pub(super) fn sibling<'f>(
    of: Of<'f>,
    name: &str,
    old: bool,
) -> Result<(usize, &'f Type), crate::rules::Rule> {
    let (f, before, shift) = match of {
        Of::Result(_) if name == "value" && old => return Err(of.form()),
        Of::Param(_, k) if name == "value" => return Ok((k, of.subject())),
        Of::Result(_) | Of::Let { .. } if name == "value" => return Ok((0, of.subject())),
        Of::Let {
            name: binding,
            names,
            ..
        } => {
            let at = names.iter().position(|(n, _)| n == name);
            return match at {
                Some(j) => Ok((j + 1, &names[j].1)),
                None => Err(rule!(LetClauseName, binding, name)),
            };
        }
        Of::Loop { line, names, .. } => {
            let at = names.iter().position(|(n, _)| match old {
                true => *n == old_name(name),
                false => n == name,
            });
            return match at {
                Some(j) => Ok((j, &names[j].1)),
                None if old => Err(rule!(OldOutside)),
                None => Err(rule!(InvariantName, line, name)),
            };
        }
        Of::Param(f, k) => (f, k, 0),
        Of::Result(f) => (f, f.params.len(), 1),
    };
    let at = f.params[..before].iter().position(|p| p.name == name);
    let fname = crate::rules::DeclName(&f.name);
    match (at, of) {
        (None, Of::Param(_, k)) if f.params[k].name == name => Err(rule!(ClauseOwn, param = name)),
        (None, Of::Param(_, k)) => Err(rule!(ClauseLater, param = f.params[k].name.as_str(), name)),
        (None, _) => Err(rule!(ResultClauseName, name = fname, param = name)),
        // A `modify` parameter is its value at the return, or where the call
        // starts inside `old(..)`; a `read` one is the same at both.
        (Some(j), Of::Result(_)) if f.params[j].capability == Capability::Modify => {
            let at = if old { shift + f.params.len() } else { shift };
            Ok((j + at, &f.params[j].ty))
        }
        // An intrinsic has no body to change a `consume` parameter: `push`
        // states the element it appends.
        (Some(j), Of::Result(_))
            if f.is_intrinsic && f.params[j].capability == Capability::Consume =>
        {
            Ok((j + shift, &f.params[j].ty))
        }
        // The body proves the clause again after each write of the
        // `modify` parameter while the clause's own is read later.
        (Some(j), Of::Param(..)) if f.params[j].capability == Capability::Modify => {
            Ok((j + shift, &f.params[j].ty))
        }
        (Some(j), _) if f.params[j].capability != Capability::Read => {
            let cap = f.params[j].capability.word();
            Err(match of {
                Of::Param(_, k) => {
                    rule!(ClauseChanges, param = f.params[k].name.as_str(), name, cap)
                }
                _ => rule!(ResultClauseChanges, name = fname, param = name, cap),
            })
        }
        (Some(j), _) => Ok((j + shift, &f.params[j].ty)),
    }
}
