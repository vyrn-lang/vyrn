//! The part of a type declaration's `where` clause that names only its type
//! parameters: `type Packet<T, N: UInt32> = { .. } where sizeOf<T>() * N <= 1024`.
//! Each use of the type holds its arguments to it, so a type states its own sizes
//! and no rule here names a type. `sizeOf<T>()` is the bytes `T` takes in memory.
//!
//! A use whose arguments still name a parameter is decided in each instance.

use std::collections::HashMap;

use crate::ast::{Arg, BinOp, Expr, Head, Id, Kind, Type, TypeDecl, TypeParam, UnOp};
use crate::checker::pred_summary;
use crate::consteval::{self, ConstVal};
use crate::rules::{rule, Rule};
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
pub fn split(clause: Option<Expr>, params: &[TypeParam]) -> (Option<Expr>, Option<Expr>) {
    let (mut limit, mut rule) = (None, None);
    // A declaration without parameters has no limit, and its clause keeps its tree.
    if params.is_empty() {
        return (None, clause);
    }
    let mut left = Vec::from_iter(clause);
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
                *side = clause_of(side.take(), Some(e));
            }
        }
    }
    (limit, rule)
}

/// `a && b`, or the one of them there is.
fn clause_of(a: Option<Expr>, b: Option<Expr>) -> Option<Expr> {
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

/// The parameters of a use of a type, with what the use gives them.
struct Use<'a> {
    given: HashMap<String, ConstVal>,
    solved: HashMap<String, types::Bound>,
    types: &'a dyn Decls,
}

impl Use<'_> {
    /// `e` with each `sizeOf<T>()` as its number.
    fn closed(&self, e: &Expr) -> Option<Expr> {
        Some(match e {
            Expr::Unary { op, expr, .. } => Expr::Unary {
                op: *op,
                expr: Box::new(self.closed(expr)?),
                line: 0,
                id: Id::NEW,
            },
            Expr::Binary { op, lhs, rhs, .. } => {
                binary(*op, self.closed(lhs)?, self.closed(rhs)?, 0)
            }
            e => match sized(e) {
                Some(t) => {
                    let t = types::substitute(t, &self.solved);
                    Expr::int(i64::from(crate::layout::bytes_of(&t, self.types)?))
                }
                None => e.clone(),
            },
        })
    }

    fn value(&self, e: &Expr) -> Option<ConstVal> {
        consteval::eval(&self.closed(e)?, &self.given)
    }

    /// The numbers the comparisons of `e` read, each part once with its value.
    fn read(&self, e: &Expr, out: &mut Vec<(String, ConstVal)>) {
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op.row().cmp.is_some() => {
                for side in [lhs, rhs] {
                    let shown = (pred_summary(side), self.value(side));
                    if let ((s, Some(v)), false) = (shown, matches!(**side, Expr::Int(..))) {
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
    let mut of = Use {
        given: HashMap::new(),
        solved: HashMap::new(),
        types: decls,
    };
    for (p, a) in params.iter().zip(args) {
        if open(a) {
            return None;
        }
        let value = match a {
            Arg::Const(n) => n
                .constant()
                .and_then(|c| i64::try_from(c).ok())
                .map(ConstVal::Int),
            Arg::Bool(b) => Some(ConstVal::Bool(*b)),
            _ => None,
        };
        of.given.extend(value.map(|v| (p.name.clone(), v)));
        of.solved.insert(p.name.clone(), a.clone().into());
    }
    match of.value(limit).and_then(ConstVal::as_bool) {
        Some(true) => None,
        Some(false) => {
            if let Some((part, ns)) = choices(limit) {
                let is = of.value(limit_part(limit))?;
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
        None => Some(rule!(
            LimitUndecided,
            ty,
            name,
            clause = pred_summary(limit)
        )),
    }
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
