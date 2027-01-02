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
//! A name that `body` changes in place, or reads once it has assigned it, is a copy in the
//! region, under its own name, which `kept` takes at the end. Only a value that owns no heap
//! is copied so: the slot of any other says so ([`copied`]), and `vyrn-lower` refuses it.

use crate::ast::{Binder, Block, CallForm, Expr, Id, Mark, Stmt};
use crate::hash::QuickSet;
use crate::loader::{PLACES_ATTEMPT, PLACES_UNSET};
use crate::parser::if_let;
use crate::patterns::Written;
use std::collections::BTreeMap;

crate::body_scope_descent!(See, see_block, see_stmt, see_expr);
crate::body_scope_descent!(Turn, turn_block, turn_stmt, turn_expr, mut);

/// The name of the slot that holds what a region gives `x`.
const KEPT: &str = "@kept.";

/// What the slot's name has after [`KEPT`] where the region works on a copy.
const COPIED: &str = "@.";

/// Whether `name` is a slot that holds what a region gives a name outside it.
pub fn is_kept(name: &str) -> bool {
    name.starts_with(KEPT)
}

/// The name from outside that a region works on a copy of, where `slot` is its slot. The slot
/// is bound at the line that needs the copy.
pub fn copied(slot: &str) -> Option<&str> {
    slot.strip_prefix(KEPT)?.strip_prefix(COPIED)
}

/// The names from outside a body that it changes, each with the first line that needs a copy:
/// one that changes the value in place, or reads it where the body may have assigned it.
#[derive(Default)]
struct Changed {
    names: BTreeMap<String, Option<usize>>,
    /// The names assigned on the way here.
    assigned: QuickSet<String>,
    /// The reads and assignments so far, for a loop: its next turn reads what this one assigned.
    met: Vec<(String, Option<usize>)>,
    loops: Vec<usize>,
    /// The first statement of each open `else`, and what was assigned before its `if`.
    sides: Vec<(*const Stmt, QuickSet<String>)>,
}

impl Changed {
    fn copies(&mut self, name: &str, line: usize) {
        (self.names.entry(name.to_string()).or_default()).get_or_insert(line);
    }
}

impl See<'_> for Changed {
    fn stmt(&mut self, s: &Stmt, _: &QuickSet<String>) {
        if let Some((at, before)) = self.sides.last_mut() {
            if std::ptr::eq(*at, s) {
                std::mem::swap(before, &mut self.assigned);
            }
        }
        match s {
            Stmt::While { .. } | Stmt::ForIn { .. } => self.loops.push(self.met.len()),
            Stmt::If {
                else_block: Some(b),
                ..
            } => {
                let first = b.stmts.first().map_or(std::ptr::null(), |s| s as *const _);
                self.sides.push((first, self.assigned.clone()));
            }
            _ => {}
        }
    }

    fn after_stmt(&mut self, s: &Stmt, locals: &QuickSet<String>) {
        match s {
            Stmt::Assign { name, line, .. } | Stmt::Store { name, line, .. }
                if !locals.contains(name) =>
            {
                self.names.entry(name.clone()).or_default();
                self.assigned.insert(name.clone());
                self.met.push((name.clone(), None));
                if matches!(s, Stmt::Store { .. }) || s.stored_call().is_some() {
                    self.copies(name, *line);
                }
            }
            Stmt::While { .. } | Stmt::ForIn { .. } => {
                let from = self.loops.pop().unwrap_or(0);
                let turn = self.met[from..].to_vec();
                for (name, read) in &turn {
                    if let (Some(line), true) = (read, turn.contains(&(name.clone(), None))) {
                        self.copies(name, *line);
                    }
                }
            }
            Stmt::If {
                else_block: Some(_),
                ..
            } => {
                let (_, other) = self
                    .sides
                    .pop()
                    .unwrap_or((std::ptr::null(), QuickSet::default()));
                self.assigned.extend(other);
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
        if let Expr::Var { name, line, .. } = e {
            if !locals.contains(name) {
                self.met.push((name.clone(), Some(*line)));
                if self.assigned.contains(name) {
                    self.copies(name, *line);
                }
            }
        }
        true
    }
}

/// Turns each assignment of a name of the set from outside into one of its slot.
struct ToSlot(QuickSet<String>);

impl Turn for ToSlot {
    fn stmt(&mut self, s: &mut Stmt, locals: &QuickSet<String>) {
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
    let mut seen = Changed::default();
    see_block(&body, &mut QuickSet::default(), &mut seen);
    let changed = seen.names;
    let slot = |n: &str, copy: Option<usize>| match copy {
        Some(_) => format!("{KEPT}{COPIED}{n}"),
        None => format!("{KEPT}{n}"),
    };
    let straight = changed.iter().filter(|(_, copy)| copy.is_none());
    let mut slots = ToSlot(straight.map(|(n, _)| n.clone()).collect());
    turn_block(&mut body, &mut QuickSet::default(), &mut slots);

    let copied = || changed.iter().filter(|(_, copy)| copy.is_some());
    if copied().next().is_some() {
        let copy = |n: &String| Expr::Call {
            name: "@copy".into(),
            args: vec![var(n, line)],
            form: CallForm::Method,
            given: crate::ast::Given::InOrder,
            mark: Mark::Plain,
            type_args: Vec::new(),
            line,
            id: Id::NEW,
        };
        let mut within: Vec<Stmt> = copied()
            .map(|(n, _)| bind(n.to_string(), copy(n), line))
            .collect();
        // A `let` of the body's own may have the name too, so the body is a block of its own.
        within.push(Stmt::If {
            id: Id::NEW,
            cond: Expr::Bool(true, Id::NEW),
            then_block: body,
            else_block: None,
            line,
        });
        within.extend(copied().map(|(n, c)| assign(slot(n, *c), some(var(n, line), line), line)));
        body = block(within);
    }

    let mut first = Vec::new();
    for (n, copy) in &changed {
        let like = Expr::call(PLACES_UNSET, vec![var(n, line)], line);
        first.push(bind(slot(n, *copy), like, copy.unwrap_or(line)));
    }
    first.push(Stmt::Region {
        id: Id::NEW,
        open,
        body,
        line,
    });
    for (n, copy) in &changed {
        let v = "@v";
        let took = block(vec![assign(n.clone(), var(v, line), line)]);
        let some = Written::Flat(
            crate::sums::option().success().into(),
            vec![Binder::synthetic(v)],
            Id::NEW,
        );
        let kept = var(&slot(n, *copy), line);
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
