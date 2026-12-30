//! `region in a { body } else { other }`: the region's changes are kept only if it ends with
//! room to spare.
//!
//! To every reader but the emitter it is an `if` whose condition nobody knows:
//!
//! ```text
//! if attempt() {
//!     let mut kept = unset(x)      // for each name from outside that `body` assigns
//!     region in a { body, which assigns `kept` in place of `x` }
//!     if let Some(v) = kept { x = v }
//! } else { other }
//! ```
//!
//! So nothing outside changes before the region has ended. The emitter runs the first side, and
//! where the region's memory runs out it drops that side and runs `other`.
//! A name that `body` also reads is a copy in the region, under its own name, which `kept`
//! takes at the end.

use crate::ast::{Binder, Block, CallForm, Expr, Id, Mark, Stmt};
use crate::loader::{PLACES_ATTEMPT, PLACES_UNSET};
use crate::parser::if_let;
use crate::patterns::Written;
use std::collections::{BTreeMap, HashSet};

crate::body_scope_descent!(See, see_block, see_stmt, see_expr);
crate::body_scope_descent!(Turn, turn_block, turn_stmt, turn_expr, mut);

/// The name of the slot that holds what a region gives `x`.
const KEPT: &str = "@kept.";

/// Whether `name` is a slot that holds what a region gives a name outside it.
pub fn is_kept(name: &str) -> bool {
    name.starts_with(KEPT)
}

/// The names from outside a body that it assigns, each with whether it reads it too.
#[derive(Default)]
struct Assigned(BTreeMap<String, (bool, bool)>);

impl See<'_> for Assigned {
    fn stmt(&mut self, s: &Stmt, locals: &HashSet<String>) {
        match s {
            Stmt::Assign { name, .. } if !locals.contains(name) => {
                self.0.entry(name.clone()).or_default().0 = true
            }
            Stmt::Store { name, .. } if !locals.contains(name) => {
                self.0.insert(name.clone(), (true, true));
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &Expr, locals: &HashSet<String>) -> bool {
        if let Expr::Var { name, .. } = e {
            if !locals.contains(name) {
                self.0.entry(name.clone()).or_default().1 = true;
            }
        }
        true
    }
}

/// Turns each assignment of a name of the set from outside into one of its slot.
struct ToSlot(HashSet<String>);

impl Turn for ToSlot {
    fn stmt(&mut self, s: &mut Stmt, locals: &HashSet<String>) {
        if let Stmt::Assign {
            name, value, line, ..
        } = s
        {
            if self.0.contains(name) && !locals.contains(name) {
                let v = std::mem::replace(value, Expr::Bool(true, Id::NEW));
                *value = some(v, *line);
                *name = format!("{KEPT}{name}");
            }
        }
    }
}

fn some(v: Expr, line: usize) -> Expr {
    Expr::call(crate::sums::option().success(), vec![v], line)
}

fn var(name: &str, line: usize) -> Expr {
    Expr::Var {
        name: name.to_string(),
        line,
        id: Id::NEW,
    }
}

fn block(stmts: Vec<Stmt>) -> Block {
    Block { id: Id::NEW, stmts }
}

fn bind(name: String, value: Expr, line: usize) -> Stmt {
    Stmt::Let {
        id: Id::NEW,
        name,
        mutable: true,
        ty: None,
        clause: None,
        value,
        line,
        col: 0,
    }
}

fn assign(name: String, value: Expr, line: usize) -> Stmt {
    Stmt::Assign {
        id: Id::NEW,
        name,
        value,
        line,
    }
}

/// The region that `open` opens over `body`, with `other` where its memory runs out.
pub fn undone(
    open: Option<Box<Stmt>>,
    mut body: Block,
    other: Block,
    line: usize,
    cases: &mut usize,
) -> Stmt {
    let mut seen = Assigned::default();
    see_block(&body, &mut HashSet::new(), &mut seen);
    let assigned = seen.0.into_iter().filter(|(_, (assigns, _))| *assigns);
    let assigned: Vec<(String, bool)> = assigned.map(|(n, (_, reads))| (n, reads)).collect();
    let slots = assigned.iter().filter(|(_, reads)| !reads);
    let mut slots = ToSlot(slots.map(|(n, _)| n.clone()).collect());
    turn_block(&mut body, &mut HashSet::new(), &mut slots);

    let read: Vec<&String> = assigned.iter().filter(|a| a.1).map(|(n, _)| n).collect();
    if !read.is_empty() {
        let copy = |n: &String| Expr::Call {
            name: "@copy".into(),
            args: vec![var(n, line)],
            form: CallForm::Method,
            mark: Mark::Plain,
            type_args: Vec::new(),
            line,
            id: Id::NEW,
        };
        let mut within: Vec<Stmt> = read
            .iter()
            .map(|n| bind(n.to_string(), copy(n), line))
            .collect();
        // A `let` of the body's own may have the name too, so the body is a block of its own.
        within.push(Stmt::If {
            id: Id::NEW,
            cond: Expr::Bool(true, Id::NEW),
            then_block: body,
            else_block: None,
            line,
        });
        let keep = |n: &&String| assign(format!("{KEPT}{n}"), some(var(n, line), line), line);
        within.extend(read.iter().map(keep));
        body = block(within);
    }

    let mut first = Vec::new();
    for (n, _) in &assigned {
        let like = Expr::call(PLACES_UNSET, vec![var(n, line)], line);
        first.push(bind(format!("{KEPT}{n}"), like, line));
    }
    first.push(Stmt::Region {
        id: Id::NEW,
        open,
        body,
        line,
    });
    for (n, _) in assigned {
        let v = "@v";
        let took = block(vec![assign(n.clone(), var(v, line), line)]);
        let some = Written::Flat(
            crate::sums::option().success().into(),
            vec![Binder::synthetic(v)],
            Id::NEW,
        );
        let kept = var(&format!("{KEPT}{n}"), line);
        first.push(if_let(
            some,
            kept,
            (took, 0),
            (block(Vec::new()), 0),
            line,
            cases,
        ));
    }
    Stmt::If {
        id: Id::NEW,
        cond: Expr::call(PLACES_ATTEMPT, Vec::new(), line),
        then_block: block(first),
        else_block: Some(other),
        line,
    }
}
