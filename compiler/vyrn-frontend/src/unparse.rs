//! Spells a function the compiler wrote as Vyrn source, so an editor can show
//! it: a derived member ([`crate::ctor`]) has no text of its own.
//!
//! The output reads as the source would, one statement a line; an operand
//! that is itself an operation is parenthesized, so the grouping never rests
//! on precedence. A name the link renamed is spelled as written
//! ([`Spellings::written`]), and a name the compiler made (`@acc`) loses its
//! `@`.

use crate::ast::{
    ArgName, ArmBody, BinOp, Block, CallForm, Expr, Function, LambdaBody, MatchArm, Pattern,
    Spellings, Stmt, TUPLE,
};

/// `f`'s signature, then its body.
pub fn function(f: &Function, sp: &Spellings) -> String {
    let mut out = crate::symbols::function_detail(f, sp);
    match f.body.written() {
        Some(b) => {
            out.push(' ');
            block(b, 0, sp, &mut out);
        }
        None => out.push_str(" { .. }"),
    }
    out
}

/// A proposition, as a declaration's `where` spells it.
pub(crate) fn claim(e: &Expr, sp: &Spellings) -> String {
    let mut out = String::new();
    expr(e, 0, sp, &mut out);
    out
}

fn name<'a>(n: &'a str, sp: &'a Spellings) -> &'a str {
    let n = sp.written(n);
    n.strip_prefix('@').unwrap_or(n)
}

fn indent(depth: usize, out: &mut String) {
    out.extend(std::iter::repeat_n("    ", depth));
}

fn block(b: &Block, depth: usize, sp: &Spellings, out: &mut String) {
    out.push_str("{\n");
    for s in &b.stmts {
        indent(depth + 1, out);
        stmt(s, depth + 1, sp, out);
        out.push('\n');
    }
    indent(depth, out);
    out.push('}');
}

fn stmt(s: &Stmt, depth: usize, sp: &Spellings, out: &mut String) {
    match s {
        Stmt::Let {
            name: n,
            mutable,
            ty,
            value,
            ..
        } => {
            out.push_str(if *mutable { "let mut " } else { "let " });
            out.push_str(name(n, sp));
            if let Some(t) = ty {
                out.push_str(&format!(": {}", crate::symbols::type_to_string(t, sp)));
            }
            out.push_str(" = ");
            expr(value, depth, sp, out);
        }
        Stmt::Assign { name: n, value, .. } => {
            out.push_str(name(n, sp));
            out.push_str(" = ");
            expr(value, depth, sp, out);
        }
        Stmt::Return { value, .. } => {
            out.push_str("return");
            if let Some(v) = value {
                out.push(' ');
                expr(v, depth, sp, out);
            }
        }
        Stmt::If {
            cond,
            then_block,
            else_block,
            ..
        } => {
            out.push_str("if ");
            expr(cond, depth, sp, out);
            out.push(' ');
            block(then_block, depth, sp, out);
            if let Some(e) = else_block {
                out.push_str(" else ");
                block(e, depth, sp, out);
            }
        }
        Stmt::Expr(e, _) => expr(e, depth, sp, out),
        _ => out.push_str(".."),
    }
}

/// `e` as an operand: parenthesized where it is itself an operation.
fn operand(e: &Expr, depth: usize, sp: &Spellings, out: &mut String) {
    let grouped = matches!(
        e,
        Expr::Binary { .. }
            | Expr::Unary { .. }
            | Expr::IfExpr { .. }
            | Expr::Match { .. }
            | Expr::Forall { .. }
    );
    if grouped {
        out.push('(');
    }
    expr(e, depth, sp, out);
    if grouped {
        out.push(')');
    }
}

fn list(es: &[Expr], depth: usize, sp: &Spellings, out: &mut String) {
    for (i, e) in es.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        expr(e, depth, sp, out);
    }
}

/// The arguments `es` of a call, the last of them with the names `names`.
fn given(es: &[Expr], names: &[ArgName], depth: usize, sp: &Spellings, out: &mut String) {
    let (bare, named) = es.split_at(es.len() - names.len());
    list(bare, depth, sp, out);
    for (i, (n, e)) in names.iter().zip(named).enumerate() {
        if i > 0 || !bare.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&format!("{}: ", n.name));
        expr(e, depth, sp, out);
    }
}

fn expr(e: &Expr, depth: usize, sp: &Spellings, out: &mut String) {
    match e {
        Expr::Int(n, _) => out.push_str(&n.to_string()),
        Expr::Byte(b, _) => out.push_str(&format!("b'{}'", b.escape_ascii())),
        Expr::Float(f, _) => out.push_str(&format!("{f:?}")),
        Expr::Bool(b, _) => out.push_str(&b.to_string()),
        Expr::Str(s, _) => out.push_str(&format!("{s:?}")),
        Expr::Var { name: n, .. } => out.push_str(name(n, sp)),
        Expr::Unary { op, expr: x, .. } => {
            out.push_str(crate::parser::unop_text(*op));
            operand(x, depth, sp, out);
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            operand(lhs, depth, sp, out);
            out.push_str(&format!(" {} ", crate::parser::binop_text(*op)));
            match (op, rhs.as_ref()) {
                // `==>` groups to the right, so a chain of premises reads flat.
                (
                    BinOp::Implies,
                    Expr::Binary {
                        op: BinOp::Implies, ..
                    },
                ) => expr(rhs, depth, sp, out),
                _ => operand(rhs, depth, sp, out),
            }
        }
        Expr::Call {
            name: n,
            args,
            form,
            given: to,
            ..
        } => match (form, args.split_first()) {
            (CallForm::Method, Some((recv, rest))) => {
                operand(recv, depth, sp, out);
                out.push_str(&format!(".{}(", name(n, sp)));
                given(rest, to.names(), depth, sp, out);
                out.push(')');
            }
            _ => {
                out.push_str(name(n, sp));
                out.push('(');
                given(args, to.names(), depth, sp, out);
                out.push(')');
            }
        },
        Expr::Field { expr: x, field, .. } => {
            operand(x, depth, sp, out);
            out.push_str(&format!(".{field}"));
        }
        Expr::IfExpr {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            out.push_str("if ");
            expr(cond, depth, sp, out);
            out.push_str(" { ");
            expr(then_branch, depth, sp, out);
            out.push_str(" }");
            if let Some(e) = else_branch {
                out.push_str(" else { ");
                expr(e, depth, sp, out);
                out.push_str(" }");
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            out.push_str("match ");
            expr(scrutinee, depth, sp, out);
            out.push_str(" {\n");
            for a in arms {
                indent(depth + 1, out);
                arm(a, depth + 1, sp, out);
                out.push('\n');
            }
            indent(depth, out);
            out.push('}');
        }
        Expr::StructLit { name, fields, .. } if name == TUPLE => {
            out.push('(');
            for (i, (_, v)) in fields.iter().enumerate() {
                out.push_str(if i == 0 { "" } else { ", " });
                expr(v, depth, sp, out);
            }
            out.push(')');
        }
        Expr::StructLit {
            name: n,
            alias,
            fields,
            ..
        } => {
            let n = alias.as_ref().unwrap_or(n);
            out.push_str(&format!("{} {{ ", name(n, sp)));
            for (i, (f, v)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("{f}: "));
                expr(v, depth, sp, out);
            }
            out.push_str(" }");
        }
        Expr::ArrayLit { elems, .. } => {
            out.push('[');
            list(elems, depth, sp, out);
            out.push(']');
        }
        Expr::Try { expr: x, .. } => {
            operand(x, depth, sp, out);
            out.push('?');
        }
        Expr::Consume { place, .. } => {
            out.push_str("consume ");
            operand(place, depth, sp, out);
        }
        Expr::Lambda { params, body, .. } => {
            let param = |p: &crate::ast::LambdaParam| {
                let of = |t| format!(": {}", crate::symbols::type_to_string(t, sp));
                format!(
                    "{}{}",
                    name(&p.name, sp),
                    p.ty.as_ref().map_or_else(String::new, of)
                )
            };
            let names: Vec<String> = params.iter().map(param).collect();
            match (&names[..], &params[..]) {
                ([one], [p]) if p.ty.is_none() => out.push_str(&format!("{one} -> ")),
                _ => out.push_str(&format!("({}) -> ", names.join(", "))),
            }
            match body {
                LambdaBody::Expr(x) => expr(x, depth, sp, out),
                LambdaBody::Block(b) => block(b, depth, sp, out),
            }
        }
        Expr::Forall { var, ty, body, .. } => {
            let ty = crate::symbols::type_to_string(ty, sp);
            out.push_str(&format!("forall {}: {ty}, ", name(var, sp)));
            expr(body, depth, sp, out);
        }
        Expr::TryConstruct { .. } | Expr::MapLit { .. } | Expr::Bounded { .. } => {
            out.push_str("..")
        }
    }
}

fn arm(a: &MatchArm, depth: usize, sp: &Spellings, out: &mut String) {
    match &a.pattern {
        Pattern::Variant(v, binders, _) => {
            out.push_str(if v == TUPLE { "" } else { name(v, sp) });
            if !binders.is_empty() {
                let names: Vec<&str> = binders.iter().map(|b| name(&b.name, sp)).collect();
                out.push_str(&format!("({})", names.join(", ")));
            }
        }
        Pattern::Fields(p) => {
            let field = |(f, b): (&String, &crate::ast::Binder)| match *f == b.name {
                true => f.clone(),
                false => format!("{f}: {}", name(&b.name, sp)),
            };
            let fields: Vec<String> = p.fields.iter().zip(&p.binds).map(field).collect();
            out.push_str(&format!(
                "{} {{ {} }}",
                name(&p.name, sp),
                fields.join(", ")
            ));
        }
        Pattern::Success(b) => out.push_str(&format!("Ok({})", name(&b.name, sp))),
        Pattern::Failure(b) => out.push_str(&format!("Err({})", name(&b.name, sp))),
        Pattern::Literals(ls, _) => {
            out.push_str(&crate::patterns::spelled(ls));
        }
        Pattern::Wild(_) | Pattern::Other => out.push('_'),
    }
    out.push_str(" => ");
    match &a.body {
        ArmBody::Expr(e) => expr(e, depth, sp, out),
        ArmBody::Block(b) => block(b, depth, sp, out),
    }
}
