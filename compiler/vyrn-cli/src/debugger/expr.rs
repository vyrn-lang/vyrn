//! Evaluates a Vyrn expression over the variables of a stopped program: names, fields,
//! elements and operators. It calls no function, so it changes nothing.

use super::value::{nth, Parts, Scalar, Value, View};
use vyrn_frontend::ast::{BinOp, Expr, Stmt, UnOp};
use vyrn_frontend::parser::binop_text;
use vyrn_frontend::prelude;

pub enum Got {
    Value(Value),
    Scalar(Scalar),
}

impl Got {
    pub fn truth(&self) -> Option<bool> {
        match self {
            Got::Scalar(Scalar::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn shown(&self, view: &View) -> String {
        match self {
            Got::Value(v) => view.text(v),
            Got::Scalar(Scalar::Int(n)) => n.to_string(),
            Got::Scalar(Scalar::Float(x)) => format!("{x:?}"),
            Got::Scalar(Scalar::Bool(b)) => b.to_string(),
            Got::Scalar(Scalar::Text(s)) => format!("{s:?}"),
        }
    }
}

/// The value of `written`, whose names are `names`, the last of a name first.
pub fn evaluate(written: &str, names: &[(String, Value)], view: &View) -> Result<Got, String> {
    let e = parse(written)?;
    // A bare `Bool` is a condition too.
    match walk(&e, names, view)? {
        Got::Value(v) => match view.scalar(&v) {
            Some(b @ Scalar::Bool(_)) => Ok(Got::Scalar(b)),
            _ => Ok(Got::Value(v)),
        },
        got => Ok(got),
    }
}

fn parse(written: &str) -> Result<Expr, String> {
    let bad = || format!("`{}` is no expression", written.trim());
    let source = format!("fn it() {{\n    let it = ({written}\n)\n}}\n");
    let tokens = vyrn_frontend::lexer::lex(&source).map_err(|_| bad())?;
    let mut program = vyrn_frontend::parser::parse(tokens).map_err(|_| bad())?;
    let f = program
        .functions
        .pop()
        .filter(|_| program.functions.is_empty());
    let body = f.as_ref().and_then(|f| f.body.written());
    match body.map(|b| &b.stmts[..]) {
        Some([Stmt::Let { value, .. }]) => Ok(value.clone()),
        _ => Err(bad()),
    }
}

fn walk(e: &Expr, names: &[(String, Value)], view: &View) -> Result<Got, String> {
    let scalar = |e: &Expr| match walk(e, names, view)? {
        Got::Scalar(s) => Ok(s),
        Got::Value(v) => view
            .scalar(&v)
            .ok_or_else(|| format!("{} is no number, Bool or String", view.type_name(&v.ty))),
    };
    let value = |e: &Expr| match walk(e, names, view)? {
        Got::Value(v) => Ok(v),
        Got::Scalar(_) => Err("a number, Bool or String has no parts".to_string()),
    };
    Ok(match e {
        Expr::Int(n, _) => Got::Scalar(Scalar::Int((*n).into())),
        Expr::Byte(n, _) => Got::Scalar(Scalar::Int((*n).into())),
        Expr::Float(x, _) => Got::Scalar(Scalar::Float(*x)),
        Expr::Bool(b, _) => Got::Scalar(Scalar::Bool(*b)),
        Expr::Str(s, _) => Got::Scalar(Scalar::Text(s.clone())),
        Expr::Var { name, .. } => {
            let found = names.iter().rev().find(|(n, _)| n == name);
            let (_, v) = found.ok_or_else(|| format!("no variable `{name}` holds a value here"))?;
            Got::Value(v.clone())
        }
        Expr::Unary { op, expr, .. } => Got::Scalar(match (op, scalar(expr)?) {
            (UnOp::Neg, Scalar::Int(n)) => Scalar::Int(-n),
            (UnOp::Neg, Scalar::Float(x)) => Scalar::Float(-x),
            (UnOp::Not, Scalar::Bool(b)) => Scalar::Bool(!b),
            _ => return Err("an operator on a value it does not take".to_string()),
        }),
        Expr::Binary { op, lhs, rhs, .. } => Got::Scalar(match (op, scalar(lhs)?) {
            (BinOp::And, l @ Scalar::Bool(false)) | (BinOp::Or, l @ Scalar::Bool(true)) => l,
            (_, l) => binary(*op, l, scalar(rhs)?)?,
        }),
        Expr::Field { expr, field, .. } => {
            let v = value(expr)?;
            let parts = view.open(&v);
            let length = match (&parts, field.as_str()) {
                (_, prelude::BYTE_LENGTH) => view.byte_length(&v),
                (Parts::Row { len, .. }, prelude::LENGTH) => Some(*len),
                (Parts::Entries { at, .. }, prelude::LENGTH) => Some(at.len() as u64),
                _ => None,
            };
            if let Some(n) = length {
                return Ok(Got::Scalar(Scalar::Int(n.into())));
            }
            let none = || format!("{} holds no `{field}`", view.type_name(&v.ty));
            let Parts::Named(fields) = parts else {
                return Err(none());
            };
            let found = fields.into_iter().find(|(name, _)| name == field);
            Got::Value(found.ok_or_else(none)?.1)
        }
        Expr::Call { name, args, .. } if name == "@at" => {
            let [of, at] = args.as_slice() else {
                return Err("an element has one index".to_string());
            };
            let (v, at) = (value(of)?, scalar(at)?);
            match (view.open(&v), &at) {
                (Parts::Row { len, first, stride }, Scalar::Int(i)) => {
                    let i = u64::try_from(*i).ok().filter(|i| *i < len);
                    let i = i.ok_or_else(|| format!("no such element: the length is {len}"))?;
                    Got::Value(nth(&first, stride, i))
                }
                (
                    Parts::Entries {
                        at: held,
                        key,
                        value,
                    },
                    _,
                ) => {
                    let is = |i: &u64| view.scalar(&nth(&key.0, key.1, *i)).as_ref() == Some(&at);
                    let i = held.into_iter().find(is).ok_or("the map has no such key")?;
                    Got::Value(nth(&value.0, value.1, i))
                }
                _ => return Err(format!("{} has no elements", view.type_name(&v.ty))),
            }
        }
        Expr::Call { .. } => return Err("the debugger calls no function".to_string()),
        _ => {
            return Err("the debugger reads names, fields, elements and operators only".to_string())
        }
    })
}

fn binary(op: BinOp, l: Scalar, r: Scalar) -> Result<Scalar, String> {
    use Scalar::{Bool, Float, Int, Text};
    let order = match (&l, &r) {
        (Int(a), Int(b)) => a.partial_cmp(b),
        (Float(a), Float(b)) => a.partial_cmp(b),
        (Text(a), Text(b)) => a.partial_cmp(b),
        (Bool(a), Bool(b)) => a.partial_cmp(b),
        _ => return Err(format!("`{}` takes two values of one type", binop_text(op))),
    };
    Ok(match (op, l, r) {
        (BinOp::Eq, ..) => Bool(order.is_some_and(|o| o.is_eq())),
        (BinOp::NotEq, ..) => Bool(!order.is_some_and(|o| o.is_eq())),
        (BinOp::Lt, ..) => Bool(order.is_some_and(|o| o.is_lt())),
        (BinOp::LtEq, ..) => Bool(order.is_some_and(|o| o.is_le())),
        (BinOp::Gt, ..) => Bool(order.is_some_and(|o| o.is_gt())),
        (BinOp::GtEq, ..) => Bool(order.is_some_and(|o| o.is_ge())),
        (BinOp::And, Bool(a), Bool(b)) => Bool(a && b),
        (BinOp::Or, Bool(a), Bool(b)) => Bool(a || b),
        (_, Int(a), Int(b)) => {
            let made = match op {
                BinOp::Add => a.checked_add(b),
                BinOp::Sub => a.checked_sub(b),
                BinOp::Mul => a.checked_mul(b),
                BinOp::Div => a.checked_div(b),
                BinOp::Rem => a.checked_rem(b),
                BinOp::BitAnd => Some(a & b),
                BinOp::BitOr => Some(a | b),
                BinOp::BitXor => Some(a ^ b),
                _ => return Err(format!("the debugger has no `{}`", binop_text(op))),
            };
            Int(made.ok_or("the result is no number")?)
        }
        (BinOp::Add, Float(a), Float(b)) => Float(a + b),
        (BinOp::Sub, Float(a), Float(b)) => Float(a - b),
        (BinOp::Mul, Float(a), Float(b)) => Float(a * b),
        (BinOp::Div, Float(a), Float(b)) => Float(a / b),
        _ => return Err(format!("the debugger has no `{}` here", binop_text(op))),
    })
}
