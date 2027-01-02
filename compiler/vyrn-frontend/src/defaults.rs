//! Calls that leave out a default and give a later argument by name: `f(a, last: 2)`.
//!
//! The parser declares a function for each call that leaves out the last arguments
//! ([`crate::ast::short_name`]). A call that leaves out one before the last needs a function of its
//! own ([`crate::ast::skip_name`]), which [`add`] declares for the calls a program writes. So a
//! default still runs in the scope it is written in, reads the parameters before it, and is solved
//! with the type arguments of the call. Where each default left out is a number or a `Bool`, the
//! call passes it itself and needs none.

use crate::ast::*;
use std::collections::{BTreeSet, HashMap, HashSet};

crate::body_scope_descent!(Calls, calls_block, calls_stmt, calls_expr);

/// The calls that name arguments: what each calls as written, how many arguments come before the
/// named ones, and the names.
struct Named<'a>(
    BTreeSet<(&'a str, usize, Vec<&'a str>)>,
    &'a HashSet<&'a str>,
);

impl<'a> Calls<'a> for Named<'a> {
    const SCOPED: bool = false;
    fn expr(&mut self, e: &'a Expr, _: &HashSet<String>) -> bool {
        if let Expr::Call {
            name, args, given, ..
        } = e
        {
            let names = given.names();
            let name = crate::prelude::method_surface(name);
            if !names.is_empty() && self.1.contains(name) {
                let of = names.iter().map(|n| n.name.as_str()).collect();
                self.0.insert((name, args.len() - names.len(), of));
            }
        }
        true
    }
}

/// The names a linked call has for the function `f`: its own, and after a receiver the written one.
fn called<'a>(program: &'a Program, f: &'a str) -> [&'a str; 2] {
    let owned = owner_of(program.spellings.written(f));
    [f, owned.map_or(f, |(_, short)| short)]
}

/// Declares the function of each call in `program` that skips a default no call can pass itself.
pub fn add(program: &mut Program) {
    // Each default that no call can pass itself, and then those before the last parameter: most
    // programs hold none.
    let mut full: Vec<(&str, usize)> = (program.functions.iter())
        .filter(|f| (f.passes()).is_some_and(|d| d.scalar_literal(NodeId::NONE).is_none()))
        .filter_map(|f| Some((full_name(&f.name)?, f.params.len())))
        .collect();
    if full.is_empty() {
        return;
    }
    let by_name: HashMap<&str, &Function> = (program.functions.iter())
        .map(|f| (f.name.as_str(), f))
        .collect();
    full.retain(|(f, n)| by_name.get(f).is_some_and(|f| f.params.len() > n + 1));
    let full: BTreeSet<&str> = full.into_iter().map(|(f, _)| f).collect();
    let names: HashSet<&str> = full.iter().flat_map(|f| called(program, f)).collect();
    let mut found = Named(BTreeSet::new(), &names);
    let impls = (program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
    let bodies = (program.functions.iter().chain(impls)).filter_map(|f| f.body.written());
    let blocks = (program.tests.iter().chain(&program.benches)).map(|t| &t.body);
    for b in bodies.chain(blocks) {
        calls_block(b, &mut HashSet::new(), &mut found);
    }
    let predicates = (program.type_decls.iter()).filter_map(|t| t.predicate.as_deref());
    for e in (program.globals.iter().map(|g| &g.init)).chain(predicates) {
        calls_expr(e, &HashSet::new(), &mut found);
    }
    if found.0.is_empty() {
        return;
    }
    let mut out: Vec<Function> = Vec::new();
    for f in &full {
        for (_, first, named) in found.0.iter().filter(|c| called(program, f).contains(&c.0)) {
            let made = skipping(by_name[f], *first, named, &by_name);
            let new = |g: &Function| {
                !by_name.contains_key(g.name.as_str()) && out.iter().all(|o| o.name != g.name)
            };
            if let Some(g) = made.filter(new) {
                out.push(g);
            }
        }
    }
    let from = program.functions.len();
    program.functions.extend(out);
    program.number_appended(from);
}

/// The function that a call of `f` with `first` arguments and then those of the names `named`
/// calls: `f@4-1(a, c, d) { let b = X; return f@4(a, b, c, d) }`. `None` where the call skips no
/// default that it cannot pass itself, or is no call of `f`.
fn skipping(
    f: &Function,
    first: usize,
    named: &[&str],
    by_name: &HashMap<&str, &Function>,
) -> Option<Function> {
    let at = |n: &&str| f.params.iter().position(|p| p.name == **n);
    let named: Vec<usize> = named.iter().map(at).collect::<Option<_>>()?;
    let count = named.iter().max()? + 1;
    let skipped: Vec<usize> = (first..count).filter(|k| !named.contains(k)).collect();
    let value = |k: &usize| by_name.get(short_name(&f.name, *k).as_str())?.passes();
    let values: Vec<&Expr> = skipped.iter().map(value).collect::<Option<_>>()?;
    if (values.iter()).all(|v| v.scalar_literal(NodeId::NONE).is_some()) {
        return None;
    }
    // What takes the first `count` arguments.
    let short = short_name(&f.name, count);
    let whole = Some(f).filter(|f| f.params.len() == count);
    let to = by_name.get(short.as_str()).copied().or(whole)?;
    let like = by_name[short_name(&f.name, skipped[0]).as_str()];
    let line = f.params[skipped[0]].line;
    let mut stmts = Vec::new();
    let mut rule = to.ret_clause.clone();
    for (k, v) in skipped.iter().zip(&values).rev() {
        let p = &f.params[*k];
        rule = crate::parser::passing(rule, &p.name, v);
        stmts.push(Stmt::Let {
            name: p.name.to_string(),
            mutable: false,
            ty: Some(p.ty.clone()),
            value: (*v).clone(),
            clause: None,
            line,
            col: 0,
            id: Id::NEW,
        });
    }
    stmts.reverse();
    let args = f.params[..count].iter().map(|p| Expr::Var {
        name: p.name.to_string(),
        line,
        id: Id::NEW,
    });
    let mut call = Expr::call(to.name.as_str(), args.collect(), line);
    if let Expr::Call { mark, .. } = &mut call {
        if f.writes_await() {
            *mark = Mark::Await;
        }
    }
    stmts.push(Stmt::Return {
        value: Some(call),
        line,
        id: Id::NEW,
    });
    let given = (0..count).filter(|k| !skipped.contains(k));
    Some(Function {
        name: skip_name(&f.name, count, &skipped).into(),
        params: given
            .map(|k| Param {
                id: Id::NEW,
                ..f.params[k].clone()
            })
            .collect(),
        clause_bounds: match rule {
            Some(_) => f.clause_bounds.clone(),
            None => Default::default(),
        },
        ret_clause: rule,
        body: Body::Written(Block { id: Id::NEW, stmts }),
        ..like.clone()
    })
}
