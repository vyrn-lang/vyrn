//! What a condition is where constants alone decide it, as `rank(lowest) <= 1` is for the
//! build setting `lowest`.
//!
//! No arithmetic and no float is folded: a node here has no type, and a sum wraps at the
//! width of its own.

use std::collections::HashMap;

use vyrn_frontend::ast::{BinOp, Expr, Function, Pattern, Program, Stmt, Type, TypeDecl, UnOp};
use vyrn_frontend::settings::settable;

/// How many calls deep a constant is looked for.
const DEPTH: u8 = 8;

#[derive(Debug, Clone, PartialEq)]
enum Const {
    Int(i64),
    Bool(bool),
    /// A union member with no fields, by its declaration's name.
    Member(String),
}

/// The declarations a condition may name.
pub(crate) struct Decide<'a> {
    pub program: &'a Program,
    pub types: &'a HashMap<String, TypeDecl>,
}

type Names<'n> = &'n dyn Fn(&str) -> Option<Const>;

impl Decide<'_> {
    /// The value of `e`, whose names are module state unless `local` holds them.
    pub fn condition(&self, e: &Expr, local: &dyn Fn(&str) -> bool) -> Option<bool> {
        let var = |n: &str| (!local(n)).then(|| self.global(n))?;
        match self.eval(e, &var, 0)? {
            Const::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// The value of the module `let` named `name`, if it is a constant.
    fn global(&self, name: &str) -> Option<Const> {
        let mut lets = self.program.globals.iter();
        let g = lets.find(|g| g.name == name && !g.mutable && g.held.is_none())?;
        // An initializer reads only bindings before its own.
        self.eval(&g.init, &|n| self.global(n), 0)
    }

    fn eval(&self, e: &Expr, var: Names, depth: u8) -> Option<Const> {
        let eval = |e: &Expr| self.eval(e, var, depth);
        let bool_of = |e: &Expr| match eval(e)? {
            Const::Bool(b) => Some(b),
            _ => None,
        };
        match e {
            // A literal over `Int64`'s range is stored as a negative number.
            Expr::Int(n, _) if *n >= 0 => Some(Const::Int(*n)),
            Expr::Bool(b, _) => Some(Const::Bool(*b)),
            Expr::Var { name, .. } => var(name),
            Expr::Unary { op, expr, .. } => match (op, &**expr) {
                (UnOp::Neg, Expr::Int(n, _)) if *n >= 0 => Some(Const::Int(-n)),
                (UnOp::Not, e) => Some(Const::Bool(!bool_of(e)?)),
                _ => None,
            },
            Expr::Binary { op, lhs, rhs, .. } => match op {
                BinOp::And => Some(Const::Bool(bool_of(lhs)? && bool_of(rhs)?)),
                BinOp::Or => Some(Const::Bool(bool_of(lhs)? || bool_of(rhs)?)),
                _ => {
                    let holds = op.row().cmp?;
                    let (Const::Int(l), Const::Int(r)) = (eval(lhs)?, eval(rhs)?) else {
                        return None;
                    };
                    Some(Const::Bool(holds.holds(Some(l.cmp(&r)))))
                }
            },
            Expr::Call { name, args, .. } => {
                let args: Option<Vec<Const>> = args.iter().map(eval).collect();
                self.call(name, &args?, depth)
            }
            Expr::StructLit { name, fields, .. } if fields.is_empty() => {
                self.call(name, &[], depth)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let Const::Member(m) = eval(scrutinee)? else {
                    return None;
                };
                let arm = arms.iter().find(|a| match &a.pattern {
                    Pattern::Variant(n, binders, _) => binders.is_empty() && *n == m,
                    Pattern::Wild(_) | Pattern::Other => true,
                    _ => false,
                })?;
                eval(arm.body.as_expr()?)
            }
            _ => None,
        }
    }

    /// The value of the member `name`, or of a call of the function `name`.
    fn call(&self, name: &str, args: &[Const], depth: u8) -> Option<Const> {
        if let (Some(d), []) = (self.types.get(name), args) {
            let empty = matches!(&d.base, Type::Record(fs) if fs.is_empty());
            return (empty && d.predicate.is_none()).then(|| Const::Member(name.to_string()));
        }
        if depth == DEPTH {
            return None;
        }
        let named = |f: &&Function| f.name == name && f.params.len() == args.len();
        let f = self.program.functions.iter().find(named)?;
        // A clause may stop the program, and an instance would be built for no caller.
        let plain = f.type_params.is_empty()
            && f.ret_clause.is_none()
            && f.params.iter().all(|p| p.clause.is_none())
            && settable(&f.ret, &|n| self.types.get(n).map(|d| d.base.clone()));
        let [Stmt::Return { value: Some(e), .. }] = f.body.written()?.stmts.as_slice() else {
            return None;
        };
        let held = |n: &str| {
            let at = f.params.iter().position(|p| p.name.as_str() == n)?;
            Some(args[at].clone())
        };
        plain.then(|| self.eval(e, &held, depth + 1))?
    }
}
