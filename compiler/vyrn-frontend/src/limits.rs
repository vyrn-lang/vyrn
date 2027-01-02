//! The part of a type declaration's `where` clause that names only its type
//! parameters: `type Packet<T, N: UInt32> = { .. } where sizeOf<T>() * N <= 1024`.
//! Each use of the type holds its arguments to it, so a type states its own sizes
//! and no rule here names a type. `sizeOf<T>()` is the bytes `T` takes in memory.
//!
//! A use whose arguments still name a parameter is decided in each instance.

use crate::hash::{QuickMap, QuickSet};

use crate::ast::{Arg, BinOp, Expr, Head, Id, Kind, Rules, Type, TypeDecl, TypeParam, UnOp};
use crate::checker::pred_summary;
use crate::rules::{rule, DeclName, Rule};
use crate::types::{self, Decls};

/// The name of the size of a type in a limit.
pub const SIZE_OF: &str = "sizeOf";

/// The type whose bytes `e` reads, where `e` is `sizeOf<T>()`.
fn sized(e: &Expr) -> Option<&Type> {
    match e {
        Expr::Call {
            name,
            args,
            type_args,
            ..
        } if name == SIZE_OF && args.is_empty() => match type_args.as_slice() {
            [Arg::Type(t)] => Some(t),
            _ => None,
        },
        _ => None,
    }
}

/// Splits the `where` clause of a declaration with the parameters `params` into its
/// limit and the rule its values keep: each part of an `&&` that reads a parameter
/// and no other name is of the limit.
pub fn split(clause: Option<Rules>, params: &[TypeParam]) -> (Option<Expr>, Option<Rules>) {
    // A declaration without parameters has no limit, and its clause keeps its tree.
    if params.is_empty() {
        return (None, clause);
    }
    let (mut limit, mut rules) = (None, None);
    for (name, holds) in clause.into_iter().flat_map(Rules::into_rules) {
        let mut rule: Option<Rules> = None;
        let mut left = vec![holds];
        while let Some(e) = left.pop() {
            match e {
                Expr::Binary {
                    op: BinOp::And,
                    lhs,
                    rhs,
                    ..
                } => {
                    left.push(*rhs);
                    left.push(*lhs);
                }
                e => {
                    let (mut read, mut other) = (false, false);
                    names(&e, params, &mut read, &mut other);
                    let side = match read && !other {
                        true => &mut limit,
                        false => &mut rule,
                    };
                    *side = Rules::join(side.take(), Some(e.into()));
                }
            }
        }
        let rule = rule.map(|r| Rules::one(name, r.whole()));
        rules = Rules::join(rules, rule);
    }
    (limit.map(Rules::whole), rules)
}

/// `a && b`, or the one of them there is.
pub(crate) fn clause_of(a: Option<Expr>, b: Option<Expr>) -> Option<Expr> {
    match (a, b) {
        (Some(a), Some(b)) => Some(binary(BinOp::And, a, b, 0)),
        (a, b) => a.or(b),
    }
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr, line: usize) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        line,
        id: Id::NEW,
    }
}

/// Notes in `read` that `e` names one of `params`, and in `other` that it reads
/// anything else.
fn names(e: &Expr, params: &[TypeParam], read: &mut bool, other: &mut bool) {
    match e {
        Expr::Int(..) | Expr::Bool(..) => {}
        Expr::Var { name, .. } if params.iter().any(|p| p.name == *name) => *read = true,
        Expr::Unary { expr, .. } => names(expr, params, read, other),
        Expr::Binary { lhs, rhs, .. } => {
            names(lhs, params, read, other);
            names(rhs, params, read, other);
        }
        e if sized(e).is_some() => *read = true,
        _ => *other = true,
    }
}

/// The part of the rule of `d` that also names a parameter, such as `v < 5 || N < 3`.
/// A value parameter is part of a rule, and a field hides a parameter of its name.
pub fn mixed(d: &TypeDecl) -> Option<Rule> {
    let field = |n: &str| match &d.base {
        Type::Record(fs) => fs.iter().any(|f| f.name == n),
        _ => false,
    };
    let limits = |n: &str| {
        let p = d.type_params.iter().find(|p| p.name == n);
        p.is_some_and(|p| !matches!(p.kind, Kind::Value(_))) && !field(n)
    };
    fn part<'e>(e: &'e Expr, limits: &dyn Fn(&str) -> bool) -> Option<&'e Expr> {
        if let Expr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
            ..
        } = e
        {
            return part(lhs, limits).or_else(|| part(rhs, limits));
        }
        let mut named = false;
        crate::ast::each_expr_in(e, &mut |e| {
            named |= sized(e).is_some() || matches!(e, Expr::Var { name, .. } if limits(name));
            true
        });
        named.then_some(e)
    }
    // A type without parameters has none to name.
    let rule = d.predicate.as_ref().filter(|_| !d.type_params.is_empty())?;
    let part = part(rule, &limits)?;
    Some(rule!(LimitMixed, part = pred_summary(part)))
}

/// Each of `params` with what `args` gives it.
fn solved(params: &[TypeParam], args: &[Arg]) -> QuickMap<String, types::Bound> {
    (params.iter().zip(args))
        .map(|(p, a)| (p.name.clone(), a.clone().into()))
        .collect()
}

/// Why the limit of `d` cannot be decided at any use: a part of it is of the wrong
/// kind, such as `N && 1`.
pub fn unread(d: &TypeDecl) -> Option<Rule> {
    let limit = d.limit.as_ref()?;
    match kind(limit, &d.type_params) {
        Ok(true) => None,
        Ok(false) => Some(rule!(LimitNotBool, part = pred_summary(limit))),
        Err(part) => Some(rule!(LimitNotBool, part = pred_summary(part))),
    }
}

/// Whether `e` is a `Bool`; an integer otherwise. `Err` is the first part of it whose
/// operands are of another kind than its operator takes.
fn kind<'e>(e: &'e Expr, params: &[TypeParam]) -> Result<bool, &'e Expr> {
    let ok = |holds: bool, k: bool| if holds { Ok(k) } else { Err(e) };
    match e {
        Expr::Int(..) => Ok(false),
        Expr::Bool(..) => Ok(true),
        Expr::Var { name, .. } => {
            let kind = params.iter().find(|p| p.name == *name).map(|p| &p.kind);
            match kind {
                Some(Kind::Bool) => Ok(true),
                Some(k) if k.int_type().is_some() => Ok(false),
                _ => Err(e),
            }
        }
        Expr::Unary { op, expr, .. } => {
            let not = *op == UnOp::Not;
            ok(kind(expr, params)? == not, not)
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let (l, r) = (kind(lhs, params)?, kind(rhs, params)?);
            match op {
                BinOp::And | BinOp::Or => ok(l && r, true),
                BinOp::Eq | BinOp::NotEq => ok(l == r, true),
                op if op.row().cmp.is_some() => ok(!l && !r, true),
                _ => ok(!l && !r, false),
            }
        }
        _ => ok(sized(e).is_some(), false),
    }
}

/// What a part of a limit is. Its numbers are exact: a limit says nothing of a number
/// that wrapped.
#[derive(Clone, Copy, PartialEq)]
enum Val {
    Int(i128),
    Bool(bool),
}

/// `l op r`, or `None` where it has no value: a division by zero, or a number past
/// what the compiler counts to.
fn computed(op: BinOp, l: Val, r: Val) -> Option<Val> {
    let row = op.row();
    if let Some(c) = row.cmp {
        let order = match (l, r) {
            (Val::Int(a), Val::Int(b)) => a.cmp(&b),
            (Val::Bool(a), Val::Bool(b)) => a.cmp(&b),
            _ => return None,
        };
        return Some(Val::Bool(c.holds(Some(order))));
    }
    let (Val::Int(a), Val::Int(b)) = (l, r) else {
        return None;
    };
    Some(Val::Int(match op {
        BinOp::Add => a.checked_add(b)?,
        BinOp::Sub => a.checked_sub(b)?,
        BinOp::Mul => a.checked_mul(b)?,
        BinOp::Div => a.checked_div(b)?,
        BinOp::Rem => a.checked_rem(b)?,
        BinOp::Shl => a.checked_mul(1i128.checked_shl(u32::try_from(b).ok()?)?)?,
        // No other operator leaves the range of its operands.
        _ => (row.int)(i64::try_from(a).ok()?, i64::try_from(b).ok()?)?.into(),
    }))
}

/// The parameters of a use of a type, with what the use gives them.
struct Use<'a> {
    params: &'a [TypeParam],
    args: &'a [Arg],
    types: &'a dyn Decls,
}

impl Use<'_> {
    fn arg(&self, name: &str) -> Option<&Arg> {
        self.args
            .get(self.params.iter().position(|p| p.name == name)?)
    }

    /// The bytes of `t`, a type over the parameters.
    fn bytes(&self, t: &Type) -> Option<u32> {
        if let Type::Param(p) = t {
            return crate::layout::bytes_of(self.arg(p)?.ty()?, self.types);
        }
        let t = types::substitute(t, &solved(self.params, self.args));
        crate::layout::bytes_of(&t, self.types)
    }

    fn value(&self, e: &Expr) -> Option<Val> {
        Some(match e {
            Expr::Int(n, _) => Val::Int((*n).into()),
            Expr::Bool(b, _) => Val::Bool(*b),
            Expr::Var { name, .. } => match self.arg(name)? {
                Arg::Const(n) => Val::Int(n.constant()?),
                Arg::Bool(b) => Val::Bool(*b),
                _ => return None,
            },
            Expr::Unary { op, expr, .. } => match (op, self.value(expr)?) {
                (UnOp::Neg, Val::Int(n)) => Val::Int(n.checked_neg()?),
                (UnOp::Not, Val::Bool(b)) => Val::Bool(!b),
                _ => return None,
            },
            Expr::Binary { op, lhs, rhs, .. } => match (op, self.value(lhs)?) {
                (BinOp::And, Val::Bool(false)) => Val::Bool(false),
                (BinOp::Or, Val::Bool(true)) => Val::Bool(true),
                (BinOp::And | BinOp::Or, _) => self.value(rhs)?,
                (op, l) => computed(*op, l, self.value(rhs)?)?,
            },
            e => Val::Int(self.bytes(sized(e)?)?.into()),
        })
    }

    /// The numbers the comparisons of `e` read, each part once with its value.
    fn read(&self, e: &Expr, out: &mut Vec<(String, i128)>) {
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op.row().cmp.is_some() => {
                for side in [lhs, rhs] {
                    let shown = (pred_summary(side), self.value(side));
                    if let ((s, Some(Val::Int(v))), false) =
                        (shown, matches!(**side, Expr::Int(..)))
                    {
                        if out.iter().all(|(o, _)| *o != s) {
                            out.push((s, v));
                        }
                    }
                }
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.read(lhs, out);
                self.read(rhs, out);
            }
            Expr::Unary { expr, .. } => self.read(expr, out),
            _ => {}
        }
    }
}

/// The numbers one part of `limit` may be, where it is a choice of them:
/// `N == 8 || N == 16`.
fn choices(limit: &Expr) -> Option<(String, Vec<i64>)> {
    match limit {
        Expr::Binary {
            op: BinOp::Or,
            lhs,
            rhs,
            ..
        } => {
            let ((l, mut a), (r, b)) = (choices(lhs)?, choices(rhs)?);
            a.extend(b);
            (l == r).then_some((l, a))
        }
        Expr::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
            ..
        } => match &**rhs {
            Expr::Int(n, _) => Some((pred_summary(lhs), vec![*n])),
            _ => None,
        },
        _ => None,
    }
}

/// `16, 32 or 64`.
fn listed(ns: &[i64]) -> String {
    let (last, rest) = ns.split_last().expect("a choice names a number");
    let rest: Vec<String> = rest.iter().map(i64::to_string).collect();
    match rest.is_empty() {
        true => last.to_string(),
        false => format!("{} or {last}", rest.join(", ")),
    }
}

/// Why `ty` is no type: its arguments break the limit its declaration states. `None`
/// where they keep it, or where one still names a parameter.
pub fn fault(ty: &Type, decls: &dyn Decls) -> Option<Rule> {
    let Type::App(head, args) = ty else {
        return None;
    };
    let (params, limit, name): (&[TypeParam], &Expr, &str) = match head {
        Head::Intrinsic(k) => {
            let d = crate::prelude::stated(*k)?;
            (&d.type_params, d.limit.as_ref()?, k.name())
        }
        Head::Decl(n) => {
            let d = decls.decl(n)?;
            (&d.type_params, d.limit.as_ref()?, n)
        }
        Head::Param(_) => return None,
    };
    if args.iter().any(open) {
        return None;
    }
    let of = Use {
        params,
        args,
        types: decls,
    };
    let name = DeclName(name);
    match of.value(limit) {
        Some(Val::Bool(true)) => None,
        Some(Val::Bool(false)) => {
            if let Some((part, ns)) = choices(limit) {
                let Some(Val::Int(is)) = of.value(limit_part(limit)) else {
                    return None;
                };
                return Some(rule!(LimitChoice, ty, name, part, is, want = listed(&ns)));
            }
            let mut read = Vec::new();
            of.read(limit, &mut read);
            let read: Vec<String> = (read.iter())
                .map(|(s, v)| format!("`{s}` is {v}"))
                .collect();
            let clause = pred_summary(limit);
            Some(rule!(
                LimitBroken,
                ty,
                name,
                clause,
                read = read.join(" and ")
            ))
        }
        _ => Some(rule!(
            LimitUndecided,
            ty,
            name,
            clause = pred_summary(limit)
        )),
    }
}

/// Why a type that `ty` holds is no type at the arguments of `ty`: the field
/// `p: Array<P<Int64, N>>` of `Outer<9>` is held to the limit of `P`. The declaration
/// of `ty` was decided where its fields name no parameter.
pub fn within(ty: &Type, decls: &dyn Decls) -> Option<Rule> {
    let why = held(ty, decls, &mut QuickSet::default(), 0)?;
    Some(rule!(LimitWithin, ty, why))
}

/// A type that holds itself at new arguments without end is refused where it is declared,
/// so the walk stops there.
fn held(ty: &Type, decls: &dyn Decls, seen: &mut QuickSet<Type>, depth: u32) -> Option<Rule> {
    let Type::App(Head::Decl(name), args) = ty else {
        return None;
    };
    let d = decls.decl(name)?;
    let fixed = !args.is_empty() && !args.iter().any(open);
    if !fixed || !limited(&d.base, decls, &mut Vec::new()) || depth > 64 || !seen.insert(ty.clone())
    {
        return None;
    }
    let solved = solved(&d.type_params, args);
    let mut fault = None;
    types::walk_type(&d.base, &mut |t| {
        if fault.is_none() && matches!(t, Type::App(..)) && types::mentions_param(t) {
            let t = types::substitute(t, &solved);
            fault = types::use_fault(&t, decls).or_else(|| held(&t, decls, seen, depth + 1));
        }
    });
    fault
}

/// Whether `ty` holds a type with a limit, itself or through a
/// declaration it applies, so that a use of it can be refused. `seen` are the
/// declarations on the way.
fn limited<'a>(ty: &'a Type, decls: &'a dyn Decls, seen: &mut Vec<&'a str>) -> bool {
    let here = match ty {
        Type::App(Head::Intrinsic(k), _) => crate::prelude::stated(*k).is_some(),
        Type::App(Head::Decl(n), _) if !seen.contains(&n.as_str()) => {
            seen.push(n);
            (decls.decl(n)).is_some_and(|d| d.limit.is_some() || limited(&d.base, decls, seen))
        }
        _ => false,
    };
    here || ty.children().any(|t| limited(t, decls, seen))
}

/// Whether `a` names a parameter, or a type the checker already refused.
fn open(a: &Arg) -> bool {
    let mut err = false;
    if let Arg::Type(t) = a {
        types::walk_type(t, &mut |t| err |= *t == Type::Err);
    }
    err || types::arg_mentions_param(a)
}

/// The part that [`choices`] of `limit` compares.
fn limit_part(limit: &Expr) -> &Expr {
    match limit {
        Expr::Binary {
            op: BinOp::Or, lhs, ..
        } => limit_part(lhs),
        Expr::Binary { lhs, .. } => lhs,
        e => e,
    }
}
