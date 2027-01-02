//! Which module `let`s are constants, and the order in which module state is set.
//!
//! A module `let` without `mut` is a constant if making its value does nothing but allocate
//! and compute. A read of a constant is no effect, so a generator and a job may read it. The
//! search follows what an initializer runs: what it calls, a function or lambda it gives to
//! a call, and a function that state it reads may hold. One that reaches state declared
//! later, or a host function, is refused.

use super::*;

/// What one initializer runs and reads itself.
#[derive(Default)]
struct Row {
    calls: Vec<Name>,
    state: Vec<Name>,
    /// Whether it runs anything that a protocol may answer: a call or an operator.
    runs: bool,
}

/// Reads an initializer. What a lambda or a function's name stands for runs only where
/// `held` says so, as in an argument of a call.
struct Init<'a, 'p> {
    fns: &'a HashMap<&'a str, &'a Function>,
    at: &'a HashMap<&'p str, usize>,
    through: &'a NodeSet,
    owners: &'a [&'a NodeMap<String>],
    held: bool,
    row: Row,
}

impl Init<'_, '_> {
    fn add(to: &mut Vec<Name>, n: &str) {
        if to.iter().all(|m| m != n) {
            to.push(n.into());
        }
    }
}

impl BodyVisit<'_> for Init<'_, '_> {
    fn stmt(&mut self, s: &Stmt, locals: &HashSet<String>) {
        if let Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } = s {
            if !locals.contains(name) && self.at.contains_key(name.as_str()) {
                Self::add(&mut self.row.state, name);
            }
        }
    }

    fn expr(&mut self, e: &Expr, locals: &HashSet<String>) -> bool {
        match e {
            Expr::Var { name, .. } if !locals.contains(name) => {
                if self.at.contains_key(name.as_str()) {
                    Self::add(&mut self.row.state, name);
                } else if self.held && self.fns.contains_key(name.as_str()) {
                    Self::add(&mut self.row.calls, name);
                }
                true
            }
            Expr::Lambda { .. } => self.held,
            Expr::TryConstruct { name, .. } => {
                self.row.runs = true;
                Self::add(&mut self.row.calls, name);
                true
            }
            Expr::Binary { .. } | Expr::Unary { .. } => {
                self.row.runs = true;
                true
            }
            Expr::Call {
                name, form, args, ..
            } => {
                let value = self.through.contains(&e.id());
                let to = self.owners.iter().find_map(|o| o.get(&e.id()));
                let known = self.fns.contains_key(name.as_str());
                if value {
                    if !locals.contains(name) && self.at.contains_key(name.as_str()) {
                        Self::add(&mut self.row.state, name);
                    }
                } else {
                    (to.iter()).for_each(|t| Self::add(&mut self.row.calls, t));
                    Self::add(&mut self.row.calls, name);
                }
                // A case of a union only holds what it is given.
                let holds = *form == CallForm::Plain
                    && !(value || known || to.is_some())
                    && crate::prelude::builtin(name).is_none();
                self.row.runs |= !holds;
                let outside = self.held;
                self.held |= !holds;
                (args.iter()).for_each(|a| body_expr(a, locals, self));
                self.held = outside;
                false
            }
            _ => true,
        }
    }
}

/// Collects the names of the types and of the callees that a body or an initializer writes.
struct Spelled<'a>(&'a mut HashSet<String>);

impl Spelled<'_> {
    fn ty(&mut self, t: &Type) {
        crate::types::walk_type(t, &mut |t| {
            if let Some(n) = crate::types::decl_name(t) {
                self.0.insert(n.to_string());
            }
        });
    }
}

impl BodyVisit<'_> for Spelled<'_> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &Stmt, _: &HashSet<String>) {
        if let Stmt::Let { ty: Some(t), .. } = s {
            self.ty(t);
        }
    }

    fn expr(&mut self, e: &Expr, _: &HashSet<String>) -> bool {
        match e {
            Expr::Call {
                name, type_args, ..
            }
            | Expr::TryConstruct {
                name, type_args, ..
            } => {
                self.0.insert(name.clone());
                type_args
                    .iter()
                    .filter_map(Arg::ty)
                    .for_each(|t| self.ty(t));
            }
            Expr::StructLit { name, .. } => {
                self.0.insert(name.clone());
            }
            _ => {}
        }
        true
    }
}

/// The fence's row of each function asked for, made once.
struct Rows<'p, I> {
    program: &'p Program,
    through: &'p NodeSet,
    owners: Vec<&'p NodeMap<String>>,
    dispatched: Option<I>,
    cx: Option<FenceCx<'p>>,
    facts: HashMap<&'p str, Fenced>,
}

impl<'p, I: Iterator<Item = &'p (String, String)>> Rows<'p, I> {
    /// The row of `f`, and whether its own statements only allocate and compute.
    fn of(&mut self, f: &'p Function) -> (&Fenced, bool) {
        let cx = self.cx.get_or_insert_with(|| {
            let computes =
                |e: Effect| matches!(e, Effect::Alloc | Effect::Trap | Effect::Unbounded);
            let edges = self.dispatched.take().into_iter().flatten();
            let owners = std::mem::take(&mut self.owners);
            FenceCx::new(self.program, self.through, edges, owners, computes)
        });
        let row = (self.facts.entry(f.name.as_str())).or_insert_with(|| cx.row_of(f));
        let computes = row.impure.is_none() && cx.refused(&row.calls).is_none();
        (row, computes)
    }
}

/// A type whose rule reads module state, with the places of that state.
type Ruled<'p> = (&'p TypeDecl, Vec<usize>);

/// The constants of `program`, in order. Each initializer that runs something too early adds
/// its refusal to `out` and its name to `refused`. `inits` holds the impls each initializer
/// dispatches to.
pub(super) fn find<'p>(
    program: &'p Program,
    (through, owners): (&'p NodeSet, &[&'p NodeMap<String>]),
    checker: &Checker,
    inits: &[Vec<Name>],
    dispatched: impl Iterator<Item = &'p (String, String)>,
    refused: &mut HashSet<String>,
    out: &mut Vec<Diagnostic>,
) -> Vec<String> {
    if program.globals.is_empty() {
        return Vec::new();
    }
    let fns = by_name(program);
    let at: HashMap<&str, usize> = (program.globals.iter().enumerate())
        .map(|(i, g)| (g.name.as_str(), i))
        .collect();
    let row = |i: usize, held: bool| {
        let mut v = Init {
            fns: &fns,
            at: &at,
            through,
            owners,
            held,
            row: Row::default(),
        };
        body_expr(&program.globals[i].init, &HashSet::new(), &mut v);
        if v.row.runs || held {
            (inits[i].iter()).for_each(|to| Init::add(&mut v.row.calls, to));
        }
        v.row
    };
    let holds_fn = |name: &str| {
        let b = checker.globals.borrow();
        b.get(name).is_some_and(|(_, b)| checker.contains_fn(&b.ty))
    };
    let mut rows = Rows {
        program,
        through,
        owners: owners.to_vec(),
        dispatched: Some(dispatched),
        cx: None,
        facts: HashMap::new(),
    };
    let mut ruled: Vec<Ruled> = Vec::new();
    for t in &program.type_decls {
        let calls = t.predicate.as_deref().and_then(consteval::calls);
        let named = (calls.iter().flatten()).filter_map(|c| match c {
            Expr::Call { name, .. } => fns.get(name.as_str()).copied(),
            _ => None,
        });
        let mut met: Vec<&Function> = named.collect();
        let mut state = Vec::new();
        let mut next = 0;
        while let Some(&f) = met.get(next) {
            next += 1;
            let (row, _) = rows.of(f);
            state.extend(row.state.iter().filter_map(|g| at.get(g.as_str()).copied()));
            let calls = row
                .calls
                .iter()
                .filter_map(|c| fns.get(c.as_str()).copied());
            for c in calls {
                if !met.iter().any(|m| std::ptr::eq(*m, c)) {
                    met.push(c);
                }
            }
        }
        if !state.is_empty() {
            ruled.push((t, state));
        }
    }
    let mut constant = vec![false; program.globals.len()];
    'globals: for (i, g) in program.globals.iter().enumerate() {
        if refused.contains(&g.name) {
            continue;
        }
        let Row { calls, state, .. } = row(i, false);
        let mut fixed = !g.mutable;
        // Each function the initializer runs, with the place of its caller here.
        let mut met: Vec<(Name, Option<usize>)> = calls.into_iter().map(|c| (c, None)).collect();
        let mut seen: HashSet<Name> = met.iter().map(|m| m.0.clone()).collect();
        let (mut next, mut from, mut reads) = (0, None, state);
        loop {
            for s in &reads {
                let k = at.get(s.as_str()).copied();
                if let (Some(k), Some(f)) = (k.filter(|k| *k >= i), from) {
                    let own_name = DeclName(&g.name);
                    let (cur, via) = reached(&met, f);
                    let d = match k == i {
                        true => cerr!(g.line, GlobalReadsItselfVia, own_name, cur, via),
                        false => {
                            cerr!(
                                g.line,
                                GlobalReadsLaterVia,
                                own_name,
                                cur,
                                via,
                                name = DeclName(s)
                            )
                        }
                    };
                    out.push(d.in_file(g.module.clone()));
                    refused.insert(g.name.clone());
                    continue 'globals;
                }
                fixed &= k.is_some_and(|k| constant[k]);
                if let Some(k) = k.filter(|_| holds_fn(s)) {
                    let held = row(k, true).calls;
                    met.extend(
                        (held.into_iter())
                            .filter(|c| seen.insert(c.clone()))
                            .map(|c| (c, from)),
                    );
                }
            }
            let Some((name, _)) = met.get(next) else {
                break;
            };
            from = Some(next);
            next += 1;
            let Some(f) = fns.get(name.as_str()).copied() else {
                reads = Vec::new();
                continue;
            };
            if f.is_extern {
                let (own_name, (name, via)) = (DeclName(&g.name), reached(&met, next - 1));
                let d = cerr!(g.line, GlobalCalls, own_name, name, via);
                out.push(d.in_file(g.module.clone()));
                refused.insert(g.name.clone());
                continue 'globals;
            }
            let (row, computes) = rows.of(f);
            fixed &= computes;
            let more = row.calls.iter().filter(|c| seen.insert((*c).clone()));
            met.extend(more.map(|c| (c.clone(), from)).collect::<Vec<_>>());
            reads = row.state.clone();
        }
        // A value of a type is made by the code that names it, and its rule runs there.
        if ruled.iter().any(|(_, state)| state.iter().any(|k| *k >= i)) {
            let mut named = HashSet::new();
            let mut v = Spelled(&mut named);
            g.ty.iter().for_each(|t| v.ty(t));
            body_expr(&g.init, &HashSet::new(), &mut v);
            for f in met.iter().filter_map(|(n, _)| fns.get(n.as_str())) {
                f.params.iter().for_each(|p| v.ty(&p.ty));
                v.ty(&f.ret);
                if let Body::Written(b) = &f.body {
                    body_block(b, &mut HashSet::new(), &mut v);
                }
            }
            let makes = |t: &TypeDecl| {
                named.contains(&t.name)
                    || (named.iter().filter_map(|n| Decls::decl(checker, n)))
                        .any(|d| crate::types::names_type(d, &t.name, checker))
            };
            let late = (ruled.iter()).find_map(|(t, state)| {
                let k = state.iter().find(|k| **k >= i).filter(|_| makes(t))?;
                Some((t, *k))
            });
            if let Some((t, k)) = late {
                let (own_name, ty) = (DeclName(&g.name), DeclName(&t.name));
                let name = DeclName(&program.globals[k].name);
                let d = cerr!(g.line, GlobalRuleReadsLater, own_name, ty, name);
                out.push(d.in_file(g.module.clone()));
                refused.insert(g.name.clone());
                continue;
            }
        }
        constant[i] = fixed;
    }
    (program.globals.iter().zip(constant))
        .filter(|(_, c)| *c)
        .map(|(g, _)| g.name.clone())
        .collect()
}

/// The function at `f` of `met`, and the calls to it where the initializer does not make it
/// itself: " (via a -> b)".
fn reached(met: &[(Name, Option<usize>)], f: usize) -> (Hole, Hole) {
    let mut path = vec![f];
    while let Some(up) = met[path[path.len() - 1]].1 {
        path.push(up);
    }
    let name = |k: usize| Hole::Decl(met[k].0.to_string());
    if path.len() == 1 {
        return (name(f), Hole::Text(String::new()));
    }
    let mut parts = vec![Hole::Text(" (via ".to_string())];
    for (n, k) in path.iter().rev().enumerate() {
        if n > 0 {
            parts.push(Hole::Text(" -> ".to_string()));
        }
        parts.push(name(*k));
    }
    parts.push(Hole::Text(")".to_string()));
    (name(f), Hole::Parts(parts))
}
