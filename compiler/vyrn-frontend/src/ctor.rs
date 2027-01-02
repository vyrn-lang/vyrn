//! The constructor of a `where` type: a value of a validated type
//! exists only through its producer.
//!
//! The predicate becomes ordinary Vyrn, generated per declaration and injected
//! into the linked program, so every backend compiles one body. Each
//! declaration gets two functions:
//!
//! - [`pred_name`]: `fn(binds..) -> Bool`, whose body is the `where` clause,
//!   with [`crate::types::predicate_binds`] as parameters (a record base binds
//!   every field, any other base binds `value`).
//! - [`ctor_name`]: `fn(value: Base)`, which calls the predicate and `panic`s
//!   with [`crate::trap::validation_of`]'s sentence when it fails.
//!
//! A fallible construction (`Age?(n)`) needs the predicate without the trap,
//! hence two functions. The constructor returns `Unit`: a validated value's
//! representation is its base, which the caller already holds, and returning
//! `value` would cross into the validated type and call the constructor again.
//! It uses `panic`, not a trap-table row, because the wording names the
//! declaration; the loader stamps no site onto it (see [`crate::loader`]'s
//! runtime-module rule), so every engine prints the same bytes.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    Arg, BinOp, Binder, Block, Bound, CallForm, ContractMemberKind, Expr, Field, Function, Head,
    Id, ImplBlock, Kind, Literal, Norm, Numbering, Param, Pattern, Program, ProtocolDecl, Stmt,
    Type, TypeDecl, TypeParam, UnOp,
};
use crate::ast::{Rules, WhereRule};
use crate::rules::{rule, Hole, Rule};
use crate::types::Decls;

/// The reserved prefix of both generated names. `$` is no identifier
/// character, so no program can spell or shadow one.
pub const PREFIX: &str = "where$";

/// The prefix of every predicate function's name.
pub const PRED_PREFIX: &str = "where$p";

/// Returns the name of `decl`'s predicate function: `fn(binds..) -> Bool`.
pub fn pred_name(name: &str) -> String {
    format!("{PRED_PREFIX}{name}")
}

/// What [`ctor_name`] puts before a type's name.
pub const CTOR_PREFIX: &str = "where$c";

/// Returns the name of `decl`'s constructor: `fn(value: Base)`, which traps.
pub fn ctor_name(name: &str) -> String {
    format!("{CTOR_PREFIX}{name}")
}

/// The prefix of the function that decides one rule of a `where` type alone. A program has
/// one for each rule of a type that names a rule, or whose rules a generated function asks.
pub const RULE_PREFIX: &str = "where$r";

/// The function that decides rule `k` of the type `name`, in the order written.
pub fn rule_name(name: &str, k: usize) -> String {
    format!("{RULE_PREFIX}{k}${name}")
}

/// The places in [`crate::types::predicate_binds`] of what `rule` reads of a record base, or
/// the value's own place: what its function takes.
pub fn rule_reads(decl: &TypeDecl, rule: &Expr) -> Vec<usize> {
    let mut named = HashSet::new();
    crate::ast::each_expr_in(rule, &mut |e| {
        if let Expr::Var { name, .. } = e {
            named.insert(name.clone());
        }
        true
    });
    let binds = crate::types::predicate_binds(decl).into_iter().enumerate();
    binds
        .filter(|(_, (n, _, field))| field.is_none() || named.contains(n))
        .map(|(i, _)| i)
        .collect()
}

/// Whether deciding `rule` may trap, as a rule after `value.length > 0` may: it calls or
/// indexes, or divides by what is no constant.
pub fn rule_traps(rule: &Expr) -> bool {
    let mut traps = false;
    crate::ast::each_expr_in(rule, &mut |e| {
        traps |= match e {
            Expr::Call { .. } | Expr::TryConstruct { .. } => true,
            Expr::Binary { op, rhs, .. } => {
                matches!(op, BinOp::Div | BinOp::Rem)
                    && !matches!(&**rhs, Expr::Int(n, _) if *n != 0)
            }
            _ => false,
        };
        !traps
    });
    traps
}

/// Returns the arguments of a call to [`pred_name`], given the expression for
/// the whole value: each field of a record base, or the value itself, as
/// [`crate::types::predicate_binds`] lists them.
fn pred_args(decl: &TypeDecl, value: Expr) -> Vec<Expr> {
    crate::types::predicate_binds(decl)
        .into_iter()
        .map(|(name, _, field)| match field {
            Some(_) => Expr::field(value.clone(), name, 0),
            None => value.clone(),
        })
        .collect()
}

/// Returns the predicate and constructor of every declaration with a `where`,
/// to append to a linked program. `check_and_synthesize` calls it before any
/// backend builds its function table; afterwards they are ordinary functions
/// to every pass.
///
/// `asked` names the types whose rules a generated function asks one at a time.
pub fn constructors(types: &[TypeDecl], asked: &HashSet<String>) -> Vec<Function> {
    // Stable, so a name declared twice ends on its last declaration, which
    // stands as it does in a table by name.
    let mut by_name: Vec<&TypeDecl> = types.iter().collect();
    by_name.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = Vec::new();
    for (i, decl) in by_name.iter().enumerate() {
        if by_name.get(i + 1).is_some_and(|d| d.name == decl.name) {
            continue;
        }
        if decl.predicate.is_none() {
            continue;
        }
        // A generic record's functions are generic too. A value type (`Key<m>`)
        // is erased, so nothing constructs one.
        if !decl.type_params.is_empty() && !matches!(decl.base, Type::Record(_)) {
            continue;
        }
        // Each states its declaration's lines, so it belongs to the declaration's module.
        let read = read_params(decl);
        let rules = match (&decl.predicate, asked.contains(&decl.name)) {
            (Some(rules), true) => rules.each(),
            _ => named_rules(decl),
        };
        let rules = rules.into_iter().enumerate().map(|(k, r)| {
            let reads = rule_reads(decl, r.holds);
            let keep = |i| reads.contains(&i);
            let f = holds_fn(decl, rule_name(&decl.name, k), r.holds.clone(), keep);
            let field = |p: &Param| Field {
                name: p.name.to_string(),
                ty: p.ty.clone(),
                placed: false,
            };
            let over = Type::Record(f.params.iter().map(field).collect());
            (f, solved_params(decl, &over))
        });
        let made = rules.chain([
            (predicate_fn(decl), read.clone()),
            (constructor_fn(decl), decl.type_params.clone()),
        ]);
        for (f, params) in made {
            out.push(Function {
                module: decl.module.clone(),
                type_params: params,
                type_bounds: decl.type_bounds.clone(),
                ..f
            });
        }
    }
    out
}

/// The types whose rules `fns` ask one at a time, by [`rule_name`].
pub fn asked(fns: &[Function]) -> HashSet<String> {
    let mut names = Vec::new();
    for f in fns {
        f.body.spelled(&mut names);
    }
    (names.into_iter())
        .filter_map(|n| Some(n.strip_prefix(RULE_PREFIX)?.split_once('$')?.1.to_string()))
        .collect()
}

/// The type parameters of `decl` that its fields name, which a call of the
/// predicate solves from the fields.
fn read_params(decl: &TypeDecl) -> Vec<TypeParam> {
    solved_params(decl, &decl.base)
}

/// The type parameters of `decl` that `over` names.
fn solved_params(decl: &TypeDecl, over: &Type) -> Vec<TypeParam> {
    let mut solved = HashMap::new();
    crate::types::solve_param(over, over, &mut solved);
    (decl.type_params.iter())
        .filter(|p| solved.contains_key(&p.name))
        .cloned()
        .collect()
}

/// `fn where$p<Name>(binds..) -> Bool { return <the where clause> }`, whose
/// body is the declaration's own predicate node.
fn predicate_fn(decl: &TypeDecl) -> Function {
    let holds = decl.predicate.clone().expect("predicate present").whole();
    holds_fn(decl, pred_name(&decl.name), holds, |_| true)
}

/// The rules of `decl` where one of them has a name; none otherwise.
fn named_rules(decl: &TypeDecl) -> Vec<WhereRule<'_>> {
    match &decl.predicate {
        Some(rules) if rules.names().next().is_some() => rules.each(),
        _ => Vec::new(),
    }
}

/// `fn name(binds..) -> Bool { return holds }`, over the names `decl`'s rules read that
/// `keep` takes by their place.
fn holds_fn(decl: &TypeDecl, name: String, holds: Expr, keep: impl Fn(usize) -> bool) -> Function {
    Function::synth(
        name,
        crate::types::predicate_binds(decl)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep(*i))
            .map(|(_, (name, ty, _))| Param::synth(name, ty))
            .collect(),
        Type::Bool,
        vec![Stmt::ret(holds, 0)],
    )
}

/// `fn where$c<Name>(value: Base) { if !where$p<Name>(..) { panic("..") } }`. Where a rule
/// has a name, each rule is asked again in turn, so the sentence names the first that fails.
fn constructor_fn(decl: &TypeDecl) -> Function {
    let value = Expr::var("value", 0);
    let holds = Expr::call(pred_name(&decl.name), pred_args(decl, value), 0);
    // A generic one at its name, so that the argument of a call fixes each
    // parameter, read by a field or not.
    let args = decl.type_params.iter().filter_map(|p| p.bound().arg());
    let over = match decl.type_params.is_empty() {
        true => decl.base.clone(),
        false => Type::App(Head::Decl(decl.name.as_str().into()), args.collect()),
    };
    let mut fails = Vec::new();
    for (k, r) in named_rules(decl).iter().enumerate() {
        let value = Expr::var("value", 0);
        let all = pred_args(decl, value);
        let args = rule_reads(decl, r.holds)
            .into_iter()
            .map(|i| all[i].clone());
        let holds = Expr::call(rule_name(&decl.name, k), args.collect(), 0);
        let says = r.name.map(|n| crate::trap::validation_of_rule(decl, n));
        let says = says.unwrap_or_else(|| crate::trap::validation_of(decl));
        fails.push(unless(holds, vec![panics(says, 0)]));
    }
    fails.push(failure(decl, 0));
    Function::synth(
        ctor_name(&decl.name),
        vec![Param::synth("value", over)],
        Type::Unit,
        vec![unless(holds, fails)],
    )
}

/// `if !holds { stmts }`.
fn unless(holds: Expr, stmts: Vec<Stmt>) -> Stmt {
    Stmt::If {
        id: Id::NEW,
        cond: Expr::Unary {
            id: Id::NEW,
            op: UnOp::Not,
            expr: Box::new(holds),
            line: 0,
        },
        then_block: Block { id: Id::NEW, stmts },
        else_block: None,
        line: 0,
    }
}

/// `panic(..)` with the sentence a failed rule of `decl` prints.
fn failure(decl: &TypeDecl, line: usize) -> Stmt {
    panics(crate::trap::validation_of(decl), line)
}

fn panics(says: String, line: usize) -> Stmt {
    Stmt::expr(Expr::call("panic", vec![Expr::str(says)], line))
}

/// A declaration the compiler writes: the values of `base` that `predicate`
/// holds of.
pub(crate) fn refinement(
    name: String,
    base: Type,
    predicate: Option<Expr>,
    members: Vec<Type>,
) -> TypeDecl {
    TypeDecl {
        proved: false,
        type_bounds: Default::default(),
        written: None,
        sum: None,
        limit: None,
        released: false,
        library: None,
        name,
        exported: false,
        export_to: Default::default(),
        module: None,
        doc: None,
        type_params: Vec::new(),
        base,
        predicate: predicate.map(Rules::from),
        members,
        annotations: Vec::new(),
        member_docs: Vec::new(),
        private_fields: Default::default(),
        measure: None,
        line: 0,
    }
}

/// The declaration of the literal type `l`: its base where `value == l`.
fn literal_decl(name: String, l: &Literal) -> TypeDecl {
    let rule = Expr::Binary {
        op: BinOp::Eq,
        lhs: Box::new(Expr::var("value", 0)),
        rhs: Box::new(l.expr()),
        line: 0,
        id: Id::NEW,
    };
    refinement(name, l.ty(), Some(rule), Vec::new())
}

/// The declaration of the union of `members`, each a validated scalar type
/// over one base: that base, the `||` of the members' rules, and the members.
fn union_decl(name: String, members: Vec<Type>, types: &dyn Decls) -> TypeDecl {
    let rule = |m: &Type| match m {
        Type::Named(n) => types.decl(n).and_then(|d| d.predicate.clone()),
        _ => None,
    };
    let rule = |m: &Type| rule(m).map(Rules::whole);
    let predicate = members
        .iter()
        .filter_map(rule)
        .reduce(|lhs, rhs| Expr::Binary {
            op: BinOp::Or,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            line: 0,
            id: Id::NEW,
        });
    let base = crate::types::resolve(&members[0], types);
    refinement(name, base, predicate, members)
}

crate::body_scope_descent!(RecordVisit, record_block, record_stmt, record_expr, mut);

/// Rewrites each construction of a declared record to its [`Expr::StructLit`]
/// at each site the visitor reaches.
struct RecordForms<'a> {
    /// Each declared record, literal type and alias of a number, by name.
    decls: HashMap<&'a str, &'a Type>,
    fresh: Numbering,
}

impl<'a> RecordForms<'a> {
    /// The fields of the declared record `name`, in order.
    fn fields(&self, name: &str) -> Option<&'a [crate::ast::Field]> {
        match self.decls.get(name)? {
            Type::Record(fs) => Some(fs),
            _ => None,
        }
    }

    /// The number type the alias `name` names, through other aliases too. A call of
    /// the alias is the conversion to that type.
    fn number(&self, name: &str) -> Option<&'a Type> {
        let mut t = *self.decls.get(name)?;
        // Past one step for each declaration, an alias cycle is all there is.
        for _ in 0..self.decls.len() {
            let Type::Named(n) = t else { break };
            t = self.decls.get(n.as_str())?;
        }
        t.is_numeric().then_some(t)
    }

    /// The literal the field `f`'s type is: such a field has one value, so a
    /// construction leaves it out.
    fn literal(&self, f: &'a crate::ast::Field) -> Option<&'a Literal> {
        match &f.ty {
            Type::Literal(l) => Some(&**l),
            Type::Named(n) => match self.decls.get(n.as_str())? {
                Type::Literal(l) => Some(&**l),
                _ => None,
            },
            _ => None,
        }
    }

    /// Writes `Circle { r }` as `Circle(_, r)`: a pattern of each field a value
    /// stores, in order. One that names another field, or one twice, stays for
    /// the checker to refuse.
    fn pattern(&mut self, p: &mut Pattern) {
        let Pattern::Fields(f) = p else { return };
        let Some(shape) = self.fields(&f.name) else {
            return;
        };
        let mut named: HashMap<&str, &Binder> =
            f.fields.iter().map(|n| n.as_str()).zip(&f.binds).collect();
        if named.len() != f.fields.len() {
            return;
        }
        let stored: Vec<_> = (shape.iter())
            .filter(|s| self.literal(s).is_none())
            .collect();
        let binds = (stored.into_iter())
            .map(|s| match named.remove(s.name.as_str()) {
                Some(b) => b.clone(),
                None => {
                    let mut b = Binder::synthetic("_");
                    self.fresh.binders(vec![&mut b]);
                    b
                }
            })
            .collect();
        if named.is_empty() {
            *p = Pattern::Variant(std::mem::take(&mut f.name), binds, f.at);
        }
    }

    fn function(&mut self, f: &mut Function) {
        let mut locals = (f.params.iter())
            .filter(|p| self.shadows(p.name.as_str()))
            .map(|p| p.name.to_string())
            .collect();
        if let Some(b) = f.body.written_mut() {
            record_block(b, &mut locals, self);
        }
    }
}

impl RecordVisit for RecordForms<'_> {
    fn shadows(&self, name: &str) -> bool {
        self.fields(name).is_some() || self.number(name).is_some()
    }

    fn expr(&mut self, e: &mut Expr, locals: &HashSet<String>) -> bool {
        if let Expr::Call {
            form: crate::ast::CallForm::Plain,
            name,
            type_args,
            ..
        } = e
        {
            let number = self.number(name).filter(|_| type_args.is_empty());
            if let Some(n) = number.filter(|_| !locals.contains(name)) {
                *name = n.to_string();
                return true;
            }
        }
        let name = match e {
            Expr::Match { arms, .. } => {
                arms.iter_mut().for_each(|a| self.pattern(&mut a.pattern));
                return true;
            }
            Expr::Call {
                form: crate::ast::CallForm::Plain,
                mark: crate::ast::Mark::Plain,
                // The checker refuses a name here.
                given: crate::ast::Given::InOrder,
                name,
                type_args,
                ..
            } if type_args.is_empty() => name,
            Expr::Var { name, .. } | Expr::StructLit { name, .. } => name,
            _ => return true,
        };
        let Some(shape) = self.fields(name).filter(|_| !locals.contains(name)) else {
            return true;
        };
        let open = || shape.iter().filter(|f| self.literal(f).is_none());
        let fits = match e {
            Expr::Call { args, .. } => args.len() == open().count(),
            Expr::Var { .. } => open().next().is_none(),
            _ => true,
        };
        if !fits {
            return true;
        }
        let (id, name, line, alias, mut fields) = match std::mem::replace(e, Expr::int(0)) {
            Expr::Call {
                id,
                name,
                args,
                line,
                ..
            } => {
                let names = open().map(|f| f.name.clone());
                (id, name, line, None, names.zip(args).collect())
            }
            Expr::Var { id, name, line } => (id, name, line, None, Vec::new()),
            Expr::StructLit {
                id,
                name,
                alias,
                fields,
                line,
            } => (id, name, line, alias, fields),
            _ => unreachable!("matched above"),
        };
        for f in shape {
            let given = fields.iter().any(|(g, _)| *g == f.name);
            if let Some(l) = self.literal(f).filter(|_| !given) {
                let mut value = l.expr();
                self.fresh.expr(&mut value);
                fields.push((f.name.clone(), value));
            }
        }
        *e = Expr::StructLit {
            id,
            name,
            alias,
            fields,
            line,
        };
        true
    }
}

/// Writes each record built by position, `Some(n)` for `type Some<T> = { value:
/// T }`, and each record built by its name alone, `None` for `type None = {}`,
/// as the literal it stands for, and fills in each field whose type is a
/// literal. `Id(n)` of `type Id = Int64` becomes the conversion `Int64(n)`. A call whose count of values is another stays for the checker to
/// refuse. A pattern that names its fields is written by position too. It
/// rewrites the functions from `at` on, and with them, where `at` is
/// 0, everything else the program evaluates.
pub fn record_forms(program: &mut Program, at: usize) {
    // The rules are taken out, so the pass rewrites them and reads the types.
    let mut decls = std::mem::take(&mut program.type_decls);
    let mut rules: Vec<_> = decls.iter_mut().map(|d| d.predicate.take()).collect();
    let mut named = HashMap::with_capacity(decls.len());
    for (d, rule) in decls.iter().zip(&rules) {
        if matches!(
            (&d.base, rule),
            (Type::Record(_), _) | (Type::Literal(_) | Type::Named(_), None)
        ) || rule.is_none() && d.base.is_numeric()
        {
            named.insert(d.name.as_str(), &d.base);
        }
    }
    let mut forms = RecordForms {
        decls: named,
        fresh: Numbering::unit(program.units),
    };
    program.functions[at..]
        .iter_mut()
        .for_each(|f| forms.function(f));
    let whole = at == 0;
    for imp in program.impls.iter_mut().filter(|_| whole) {
        let bodies = imp.methods.iter_mut().chain(imp.places.iter_mut());
        bodies.for_each(|f| forms.function(f));
    }
    let blocks = program.tests.iter_mut().map(|t| &mut t.body);
    let blocks = blocks.chain(program.benches.iter_mut().map(|b| &mut b.body));
    for b in blocks.filter(|_| whole) {
        record_block(b, &mut HashSet::new(), &mut forms);
    }
    let bare = program.globals.iter_mut().map(|g| &mut g.init);
    for e in bare
        .chain(rules.iter_mut().flatten().map(|r| &mut **r))
        .filter(|_| whole)
    {
        record_expr(e, &HashSet::new(), &mut forms);
    }
    for (d, rule) in decls.iter_mut().zip(rules) {
        d.predicate = rule;
    }
    program.type_decls = decls;
    program.units += 1;
}

/// Writes out what an alias of an alias names and each alias with arguments:
/// after `type A = Array<Int64>`, `type B = A` is `Array<Int64>`, and `Cb<Int64>`
/// of `type Cb<T> = fn(T) -> T` is `fn(Int64) -> Int64`. An alias of a record
/// or a union with arguments, `type Ids = Page<Int64>`, is that type. An alias on a cycle
/// keeps its name: a recursive type needs it, and the checker refuses one that
/// names only itself.
fn write_aliases_out(program: &mut Program) {
    use crate::types::{based, chained, decl_index, decl_name, fits_kinds, names, names_type};
    let decls = &program.type_decls;
    let generic = |d: &TypeDecl| !d.type_params.is_empty() && d.type_bounds.is_empty();
    let written = |d: &TypeDecl| {
        decl_name(&d.base).is_some()
            || names(d) && (generic(d) || crate::vector::of(&d.base).is_some())
    };
    if !decls.iter().any(written) {
        return;
    }
    let types = decl_index(decls);
    let chains: Vec<(usize, Type)> = (decls.iter().enumerate())
        .filter_map(|(i, d)| Some((i, chained(&d.base, &types)?)))
        .collect();
    for (i, base) in chains {
        program.type_decls[i].base = base;
    }
    let types = decl_index(&program.type_decls);
    let count = program.type_decls.len();
    // `type Q = P` over a plain record is a union of one member instead.
    let record = |d: &TypeDecl| {
        let (mut of, mut applied) = (d, false);
        // Past one step for each declaration, an alias cycle is all there is.
        for _ in 0..count {
            if matches!(of.base, Type::Record(_) | Type::Union(_)) {
                return applied;
            }
            applied |= matches!(of.base, Type::App(..));
            let next = decl_name(&of.base).filter(|_| of.predicate.is_none());
            match next.and_then(|n| types.decl(n)) {
                Some(d) => of = d,
                None => return false,
            }
        }
        false
    };
    let whole: HashMap<String, TypeDecl> = (program.type_decls.iter())
        .filter(|d| {
            (generic(d) && names(d) || d.type_bounds.is_empty() && record(d))
                && !names_type(d, &d.name, &types)
        })
        .map(|d| (d.name.clone(), d.clone()))
        .collect();
    let vectors: HashMap<String, TypeDecl> = (program.type_decls.iter())
        .filter(|d| names(d) && crate::vector::of(&d.base).is_some())
        .map(|d| (d.name.clone(), d.clone()))
        .collect();
    if !vectors.is_empty() {
        call_by_alias(program, &vectors);
    }
    if whole.is_empty() {
        return;
    }
    let written = |t: &Type| {
        let d = whole
            .get(decl_name(t)?)
            .filter(|d| fits_kinds(d, t, &whole))?;
        based(t, &whole, |b| *b == d.base)
    };
    let members = |p: &Program| -> Vec<Option<String>> {
        (p.impls.iter())
            .flat_map(|i| i.methods.iter().map(|m| i.member(&m.name)))
            .collect()
    };
    let before = members(program);
    each_written_type(program, &mut |t, _| {
        while let Some(base) = written(t) {
            *t = base;
        }
    });
    // Std's stored rows and every call know a member by the name the parser gave it.
    let mut before = before.into_iter();
    for i in &mut program.impls {
        let names: Vec<String> = i.methods.iter().map(|m| m.name.to_string()).collect();
        for (method, old) in names.into_iter().zip(before.by_ref()) {
            if let Some(old) = old.filter(|old| i.member(&method).as_ref() != Some(old)) {
                i.flattened.push((method, old));
            }
        }
    }
    let records: HashMap<String, TypeDecl> = (program.type_decls.iter())
        .filter(|d| whole.contains_key(&d.name) && matches!(d.base, Type::App(Head::Decl(_), _)))
        .map(|d| (d.name.clone(), d.clone()))
        .collect();
    if !records.is_empty() {
        let aliases = program
            .type_decls
            .iter()
            .filter(|d| records.contains_key(&d.name));
        let aliases = aliases.map(|d| crate::ast::Alias {
            name: d.name.clone(),
            params: d.type_params.clone(),
            of: d.base.clone(),
        });
        std::sync::Arc::make_mut(&mut program.spellings).aliases = aliases.collect();
        build_by_alias(program, &records);
    }
}

/// Makes `Ids { .. }` and `Ids.of(x)` the literal and the call of the record
/// that the alias `Ids` names.
fn build_by_alias(program: &mut Program, aliases: &HashMap<String, TypeDecl>) {
    let record = |n: &str| match &aliases.get(n)?.base {
        Type::App(Head::Decl(r), args) => Some((r.to_string(), args)),
        _ => None,
    };
    // Each own function by its type's module and its written name: two modules may each
    // declare a type of one name, and a link renames the two and their functions apart.
    let spellings = &program.spellings;
    let home = |m: &Option<crate::ast::Name>| {
        (m.as_deref().map(crate::loader::declares_for))
            .filter(|m| *m != spellings.root)
            .map(str::to_string)
    };
    let owned: HashMap<(Option<String>, String), crate::ast::Name> = (program.functions.iter())
        .filter_map(|f| {
            let written = spellings.written(&f.name);
            crate::ast::owner_of(written)?;
            Some(((home(&f.module), written.to_string()), f.name.clone()))
        })
        .collect();
    let homes: HashMap<String, (Option<String>, String)> = (program.type_decls.iter())
        .filter(|d| {
            aliases
                .values()
                .any(|a| crate::types::decl_name(&a.base) == Some(&*d.name))
        })
        .map(|d| {
            let written = spellings.written(&d.name).to_string();
            (d.name.to_string(), (home(&d.module), written))
        })
        .collect();
    let mut build = |e: &mut Expr| match e {
        Expr::StructLit { name, alias, .. } => {
            if let Some((r, _)) = record(name) {
                *alias = Some(std::mem::replace(name, r));
            }
        }
        Expr::Call {
            form,
            name,
            type_args,
            ..
        } => {
            let CallForm::Static(head) = form else { return };
            let Some((r, args)) = record(head) else {
                return;
            };
            if aliases[head.as_str()].type_params.is_empty() && type_args.is_empty() {
                *type_args = args.as_slice().to_vec();
            }
            let own = homes.get(&r).and_then(|(home, ty)| {
                owned.get(&(home.clone(), crate::ast::owned_name(ty, name)))
            });
            match own {
                Some(own) => (*name, *form) = (own.to_string(), CallForm::Plain),
                None => *head = r,
            }
        }
        _ => {}
    };
    written_sites(program, &mut |_, _| {}, Some(&mut build), None);
}

/// Makes `Vec4.splat(x)` the call `Simd<Float32, 4>.splat(x)`, for each alias of a
/// vector: no other type of the compiler's has functions.
fn call_by_alias(program: &mut Program, vectors: &HashMap<String, TypeDecl>) {
    let mut call = |e: &mut Expr| {
        let Expr::Call {
            form,
            name,
            args,
            type_args,
            ..
        } = e
        else {
            return;
        };
        let CallForm::Static(head) = &*form else {
            return;
        };
        let Some(d) = vectors.get(head) else { return };
        let of = if type_args.is_empty() {
            d.type_params.is_empty().then(|| d.base.clone())
        } else {
            let ty = Type::App(
                Head::Decl(head.as_str().into()),
                type_args.as_slice().into(),
            );
            let fits = crate::types::fits_kinds(d, &ty, vectors);
            crate::types::based(&ty, vectors, |_| fits)
        };
        if let Some(Type::App(_, of)) = of {
            *form = CallForm::Plain;
            // The parser wrote `sqrt` as the builtin method `@sqrt`.
            let op = name.strip_prefix('@').unwrap_or(name);
            *name = crate::vector::call(args, op);
            *type_args = of.to_vec();
        }
    };
    written_sites(program, &mut |_, _| {}, Some(&mut call), None);
}

/// Makes each literal type and each union `program` writes a validated type
/// before the checker runs, so every pass checks it as one: `"GET"` becomes
/// the name of a declaration [`literal_decl`] writes and `Port | Age` of one
/// [`union_decl`] writes, and `type Get = "GET"` or `type Open = Port | Age`
/// becomes that declaration itself. A union of one scalar member is that member,
/// and one whose base absorbed the rest is the base. A declaration that names one
/// record, `type Locale = En`, is the union with that one member. A literal no type holds, and a
/// union that forms none ([`crate::types::canonical_union`]), stay for the
/// checker to refuse.
/// Running it again names only what the last run did not.
pub fn name_unions(program: &mut Program) {
    write_aliases_out(program);
    let decls = &program.type_decls;
    let named = |d: &TypeDecl| {
        let mut of = (crate::types::decl_name(&d.base)).filter(|_| d.predicate.is_none());
        // Past one step for each declaration, an alias cycle is all there is.
        for _ in decls {
            let Some(m) = of.and_then(|n| decls.iter().find(|m| m.name == n)) else {
                return false;
            };
            if matches!(m.base, Type::Record(_) | Type::Union(_)) {
                return true;
            }
            of = crate::types::decl_name(&m.base).filter(|_| m.predicate.is_none());
        }
        false
    };
    let ones: Vec<usize> = (0..decls.len()).filter(|&i| named(&decls[i])).collect();
    if !ones.is_empty() {
        let types = crate::types::decl_index(decls);
        let ones: Vec<(usize, Type)> = (ones.into_iter())
            .map(|i| (i, Type::Union(vec![decls[i].base.clone()])))
            .filter(|(_, one)| crate::types::cases(one, &types).is_some())
            .collect();
        for (i, one) in ones {
            program.type_decls[i].base = one;
        }
    }
    // A program that writes neither pays one walk and no allocation.
    let (mut literals, mut unions) = (false, Vec::new());
    each_written_type(program, &mut |t, _| {
        literals |= matches!(t, Type::Literal(_));
        if matches!(t, Type::Union(_)) && !unions.contains(t) {
            unions.push(t.clone());
        }
    });
    // Numbered after the program's own units, as `Program::number_appended`
    // numbers an appended function.
    let mut units = program.units;
    let mut number = |mut d: TypeDecl| {
        if let Some(p) = &mut d.predicate {
            Numbering::unit(units).expr(p);
            units += 1;
        }
        d
    };
    if literals {
        for d in (program.type_decls.iter_mut()).filter(|d| d.predicate.is_none()) {
            if let Type::Literal(l) = &d.base {
                if !l.fits() {
                    continue;
                }
                let of = number(literal_decl(d.name.clone(), l));
                (d.base, d.predicate) = (of.base, of.predicate);
            }
        }
        let mut known: HashSet<String> = (program.type_decls.iter())
            .map(|d| d.name.clone())
            .collect();
        let mut made: Vec<TypeDecl> = Vec::new();
        each_written_type(program, &mut |t, _| {
            let Type::Literal(l) = t else { return };
            if !l.fits() {
                return;
            }
            let n = l.to_string();
            if known.insert(n.clone()) {
                made.push(number(literal_decl(n.clone(), l)));
            }
            *t = Type::Named(n.into());
        });
        program.type_decls.extend(made);
    }
    // A union of records stays one: its members are its cases. The table is a
    // clone, built only where another union is written.
    let of = crate::types::decl_index(&program.type_decls);
    if unions.iter().all(|u| crate::types::cases(u, &of).is_some()) {
        program.units = units;
        return;
    }
    let types = crate::types::decl_map(program);
    let canonical = |ms: &[Type]| crate::types::canonical_union(ms, &types).ok();
    for d in program
        .type_decls
        .iter_mut()
        .filter(|d| d.predicate.is_none())
    {
        let Type::Union(ms) = &d.base else { continue };
        if crate::types::cases(&d.base, &types).is_some() {
            continue;
        }
        match canonical(ms) {
            Some(Type::Union(ms)) if ms.len() > 1 => {
                let u = number(union_decl(d.name.clone(), ms, &types));
                (d.base, d.predicate, d.members) = (u.base, u.predicate, u.members);
            }
            Some(Type::Union(mut ms)) => d.base = ms.remove(0),
            Some(base) => d.base = base,
            None => {}
        }
    }
    let mut made: Vec<TypeDecl> = Vec::new();
    each_written_type(program, &mut |t, _| {
        let Some(u) = (match &*t {
            Type::Union(ms) if crate::types::cases(t, &types).is_none() => canonical(ms),
            _ => None,
        }) else {
            return;
        };
        *t = match u {
            Type::Union(ms) if ms.len() > 1 => {
                let n = Type::Union(ms.clone()).to_string();
                if types.get(&n).is_none() && !made.iter().any(|d| d.name == n) {
                    made.push(number(union_decl(n.clone(), ms, &types)));
                }
                Type::Named(n.into())
            }
            Type::Union(mut ms) => ms.remove(0),
            base => base,
        };
    });
    program.units = units;
    program.type_decls.extend(made);
}

/// `ty` with each union that `name_unions` declared in `types` replaced by its
/// name.
pub fn declared_unions(ty: &mut Type, types: &dyn Decls) {
    crate::types::walk_type_mut(ty, &mut |t| {
        let Type::Union(ms) = t else { return };
        if let Ok(u @ Type::Union(_)) = crate::types::canonical_union(ms, types) {
            let n = u.to_string();
            if types.decl(&n).is_some() {
                *t = Type::Named(n.into());
            }
        }
    });
}

/// Gives a parameter bounded by a refined integer type, as `N: Positive`
/// with `type Positive = UInt32 where value >= 1`, the kind of that type.
/// The parser read each `N` as a type argument, so this writes it as the
/// constant `N`. A parameter with another bound keeps it as a protocol.
fn refine_kinds(program: &mut Program) {
    for i in 0..program.type_decls.len() {
        let t = &mut program.type_decls[i];
        if t.type_bounds.is_empty() {
            continue;
        }
        let mut tps = std::mem::take(&mut t.type_params);
        let mut bounds = std::mem::take(&mut t.type_bounds);
        let named = bounded(&mut tps, &mut bounds, &program.type_decls);
        let t = &mut program.type_decls[i];
        (t.type_params, t.type_bounds) = (tps, bounds);
        if !named.is_empty() {
            (t.type_params
                .iter_mut()
                .filter_map(|tp| tp.default.as_mut()))
            .for_each(|d| const_args(std::slice::from_mut(d), &named));
            for ty in t.types_mut() {
                crate::types::walk_type_mut(ty, &mut |t| applied(t, &named));
            }
        }
    }
    let decls = &program.type_decls;
    for i in &mut program.impls {
        let named = bounded(&mut i.type_params, &mut i.type_bounds, decls);
        if !named.is_empty() {
            for t in i.types_mut() {
                crate::types::walk_type_mut(t, &mut |t| applied(t, &named));
            }
        }
    }
    let fns = (program.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    for f in program.functions.iter_mut().chain(fns) {
        let named = bounded(&mut f.type_params, &mut f.type_bounds, decls);
        if named.is_empty() {
            continue;
        }
        let mut sites = Sites {
            ty: &mut |t, _| applied(t, &named),
            args: Some(&mut |_, args| const_args(args, &named)),
            value: None,
            lets: None,
        };
        sites.function(f);
    }
}

/// Gives each function whose parameter `B` is bounded by a protocol that
/// declares `let SIZE` of an integer type a trailing const parameter named
/// `B.SIZE` of that kind, and writes each use of `B.SIZE` in a type argument
/// or a body as that constant. A call solves it from the impl that `B`'s
/// solution has ([`crate::types::Impls::assoc_const`]), or, where the
/// solution is the caller's parameter `C`, as the caller's `C.SIZE`. Every
/// such function carries the parameter, written or not, so a caller always
/// has the constant to pass on.
fn assoc_params(program: &mut Program) {
    let protocols = &program.protocols;
    if protocols.iter().all(|p| p.consts.is_empty()) {
        return;
    }
    let fns = (program.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    for f in program.functions.iter_mut().chain(fns) {
        let type_bounds = std::mem::take(&mut f.type_bounds);
        let kind = |dotted: &str| -> Option<Kind> {
            let (owner, name) = dotted.split_once('.')?;
            let bounds = type_bounds.get(owner)?;
            let declared = (protocols.iter())
                .filter(|p| bounds.iter().any(|b| b.protocol == p.name))
                .find_map(|p| p.consts.iter().find(|(c, _)| c == name));
            Some(Kind::of_type(&declared?.1)).filter(|k| k.int_type().is_some())
        };
        let added: std::cell::RefCell<Vec<TypeParam>> = Default::default();
        let add = |n: &str| {
            let Some(k) = kind(n) else { return false };
            let mut added = added.borrow_mut();
            if !added.iter().any(|tp| tp.name == *n) {
                let tp = TypeParam {
                    name: n.to_string(),
                    kind: k,
                    default: None,
                    of: None,
                    refined: None,
                };
                added.push(tp);
            }
            true
        };
        let rewrite = |args: &mut [Arg]| {
            for a in args {
                match a {
                    Arg::Type(Type::Named(n)) if add(n) => *a = Arg::Const(Norm::param(n.clone())),
                    Arg::Const(n) => n.each_param(&mut |p| {
                        add(p);
                    }),
                    _ => {}
                }
            }
        };
        let mut sites = Sites {
            ty: &mut |t, _| {
                if let Type::App(_, args) = t {
                    rewrite(args);
                }
            },
            args: None,
            lets: None,
            value: Some(&mut |e| {
                let Expr::Field { expr, field, .. } = e else {
                    return;
                };
                let Expr::Var { name, line, id } = &**expr else {
                    return;
                };
                if !type_bounds.contains_key(name) {
                    return;
                }
                let (n, line, id) = (format!("{name}.{field}"), *line, *id);
                if add(&n) {
                    *e = Expr::Var { name: n, line, id };
                }
            }),
        };
        sites.function(f);
        for owner in f.type_params.iter().map(|tp| &tp.name) {
            for p in protocols.iter().filter(|p| {
                type_bounds
                    .get(owner)
                    .is_some_and(|bs| bs.iter().any(|b| b.protocol == p.name))
            }) {
                for (c, _) in &p.consts {
                    add(&format!("{owner}.{c}"));
                }
            }
        }
        f.type_bounds = type_bounds;
        f.type_params.extend(added.into_inner());
    }
}

/// The const kind the bound `name` gives a parameter: `Bool`, a refined
/// integer type's, or a [`fieldless`] sum's.
pub(crate) fn kind_of(decls: &[TypeDecl], name: &str) -> Option<Kind> {
    if name == "Bool" {
        return Some(Kind::Bool);
    }
    let d = decls
        .iter()
        .find(|d| d.name == name && d.type_params.is_empty())?;
    match (&d.predicate, fieldless(decls, d)) {
        (_, Some(_)) => Some(Kind::Enum),
        (Some(_), None) => Some(Kind::of_type(&d.base)).filter(|k| *k != Kind::Type),
        (None, None) => None,
    }
}

/// Gives each parameter of a declaration whose one bound in
/// `bounds` gives a const kind ([`kind_of`]) that kind, takes the bound out
/// of `bounds`, and returns their names.
fn bounded(
    tps: &mut [TypeParam],
    bounds: &mut crate::ast::Bounds,
    decls: &[TypeDecl],
) -> HashSet<String> {
    let mut named = HashSet::new();
    for tp in tps.iter_mut().filter(|tp| tp.kind == Kind::Type) {
        let Some([b]) = bounds.get(&tp.name).map(Vec::as_slice) else {
            continue;
        };
        if let Some(k) = kind_of(decls, &b.protocol) {
            (tp.kind, tp.refined) = (k, Some(b.protocol.clone()));
            named.insert(tp.name.clone());
        }
    }
    bounds.retain(|n, _| !named.contains(n));
    named
}

/// Writes each type argument `N` of `named` in `args` as the constant `N`.
fn const_args(args: &mut [Arg], named: &HashSet<String>) {
    for a in args {
        if let Arg::Type(Type::Param(n)) = a {
            if named.contains(n.as_str()) {
                *a = Arg::Const(Norm::param(n.clone()));
            }
        }
    }
}

/// [`const_args`] on the arguments of `t`, a type application.
fn applied(t: &mut Type, named: &HashSet<String>) {
    if let Type::App(_, args) = t {
        const_args(args, named);
    }
}

/// Runs the rewrites the checker reads the written program through, in
/// order: kinds, the positions projections return, module constants, defaults,
/// value types, records by position, then unions.
/// Returns the value types it refuses, by line, which the check reports
/// before its own.
pub fn before_check(program: &mut Program) -> Vec<crate::diagnostics::Diagnostic> {
    tag_holes(program);
    refine_kinds(program);
    assoc_params(program);
    crate::project::positions(program);
    named_consts(program);
    fill_defaults(program);
    value_ctors(program);
    let mut refused = erase_values(program);
    record_forms(program, 0);
    refused.extend(crate::any::declare(program));
    name_unions(program);
    measures(program);
    derive_members(program);
    proofs(program);
    let refusal = |(line, r)| crate::diagnostics::Diagnostic::refusal(line, 0, "check", r);
    refused.into_iter().map(refusal).collect()
}

/// The function of `impl T { .. }` that takes what a hole holds, for a tag
/// whose second parameter is an `Array<T>`.
pub const HOLE: &str = "hole";

/// Makes each hole of a tag that takes an `Array<T>` the call `T.hole(e)`,
/// where the module of `T` declares it. Any other hole stays the `@value(e)`
/// the parser wrote.
fn tag_holes(program: &mut Program) {
    let makers: HashMap<&str, &str> = (program.functions.iter())
        .filter_map(|f| {
            let written = program.spellings.written(&f.name);
            crate::ast::owner_of(written).filter(|(_, n)| *n == HOLE)?;
            let Type::Named(made) = &f.ret else {
                return None;
            };
            Some((made.as_str(), f.name.as_str()))
        })
        .collect();
    if makers.is_empty() {
        return;
    }
    let tags: HashMap<String, String> = (program.functions.iter())
        .filter_map(|f| {
            let [_, holes] = &f.params[..] else {
                return None;
            };
            let Type::Named(t) = holes.ty.array_of()? else {
                return None;
            };
            let maker = makers.get(t.as_str())?;
            Some((f.name.to_string(), maker.to_string()))
        })
        .collect();
    crate::project::walk_program(program, &mut |e| {
        let Expr::Call { name, args, .. } = e else {
            return;
        };
        let (Some(maker), [_, Expr::Call { name, args, .. }]) =
            (tags.get(name.as_str()), &mut args[..])
        else {
            return;
        };
        let ("@list", [Expr::ArrayLit { elems, .. }]) = (name.as_str(), &mut args[..]) else {
            return;
        };
        for hole in elems {
            if let Expr::Call { name, .. } = hole {
                if name == crate::ast::TAG_VALUE {
                    name.clone_from(maker);
                }
            }
        }
    });
}

/// Writes the members of each impl that writes none, `impl Eq for P {}`,
/// from its protocol's derivations ([`crate::ast::Derive`]) over `P`'s
/// fields or variants, where the protocol derives every member and `P` is a
/// record or an enum. Each associated type the protocol declares is `P`.
/// A protocol that derives nothing gives a union of records its cases' own
/// members ([`forwarded`]). The members join the impl and, flattened, the
/// program, as the parser's do; any other impl is left for the checker to
/// refuse.
pub fn derive_members(program: &mut Program) {
    let at = program.functions.len();
    let mut made: Vec<(usize, usize, Vec<Function>)> = Vec::new();
    let mut own_types = None;
    for (i, imp) in program.impls.iter().enumerate() {
        if !imp.methods.is_empty() || !imp.places.is_empty() || imp.is_built_in() {
            continue;
        }
        let own = program
            .protocols
            .iter()
            .rev()
            .find(|p| p.name == imp.protocol);
        let decl = match own {
            Some(p) => p,
            None => match crate::prelude::protocol_named(&[], &imp.protocol) {
                Some(i) => crate::prelude::protocol(i),
                None => continue,
            },
        };
        let derives = match own {
            Some(p) => &p.derives[..],
            None => crate::prelude::derives(&imp.protocol),
        };
        if decl.methods.is_empty() {
            continue;
        }
        // A value of an `any P` is reached through `P`, whatever `P` derives.
        let derives = match crate::any::of(&imp.ty) {
            Some(_) => &[],
            None => derives,
        };
        let Some(key) = crate::types::type_key(&imp.ty) else {
            continue;
        };
        // `Option` and `Result` are declared in their homes alone.
        let declared = match crate::sums::named(&key) {
            Some(sum) => sum.declared(),
            None => &program.type_decls,
        };
        let tuple = matches!(imp.ty, Type::Record(_))
            .then(|| refinement(String::new(), imp.ty.clone(), None, Vec::new()));
        let own = || declared.iter().find(|d| d.name == *key);
        let Some(td) = tuple.as_ref().or_else(own) else {
            continue;
        };
        let ambient;
        let types = match std::ptr::eq(declared, &program.type_decls[..]) {
            true => own_types.get_or_insert_with(|| crate::types::decl_index(declared)),
            false => {
                ambient = crate::types::decl_index(declared);
                &ambient
            }
        };
        if !derives.is_empty() && passed_over(program, imp, types).is_some() {
            continue;
        }
        let members: Option<Vec<Function>> = match (&td.base, derives) {
            (Type::Union(_), []) => forwarded(program, imp, decl, types).and_then(Result::ok),
            _ => Shape::of(td, types).and_then(|shape| {
                (decl.methods.iter())
                    .map(|sig| {
                        let d = derives.iter().find(|d| d.member == sig.name)?;
                        derived_member(imp, &decl.assoc, sig, d, &shape)
                    })
                    .collect()
            }),
        };
        let Some(members) = members else { continue };
        let (members, unread) = match derives {
            [] => {
                let absent = unread_members(program, imp, &td.base, types);
                (members.into_iter()).partition(|f| !absent.contains(&&*f.name))
            }
            _ => (members, Vec::new()),
        };
        made.push((i, members.len(), unread));
        program.functions.extend(members);
    }
    program.number_appended(at);
    let mut next = at;
    for (i, count, unread) in made {
        let imp = &mut program.impls[i];
        let decl_assoc = (program
            .protocols
            .iter()
            .rev()
            .find(|p| p.name == imp.protocol))
        .map(|p| p.assoc.clone())
        .or_else(|| {
            crate::prelude::protocol_named(&[], &imp.protocol)
                .map(|i| crate::prelude::protocol(i).assoc.clone())
        })
        .unwrap_or_default();
        let bound = (decl_assoc.into_iter()).map(|(a, _)| (a, Arg::Type(imp.ty.clone())));
        if crate::any::of(&imp.ty).is_none() {
            imp.assoc = bound.collect();
        }
        imp.derived = true;
        let members = &mut program.functions[next..next + count];
        // Its module wrote the impl, so its private fields are theirs to read.
        for f in members.iter_mut() {
            f.module = imp.module.clone();
        }
        imp.methods.extend(members.iter().cloned().chain(unread));
        // Its members may name an impl's operand, so each is flattened after.
        for f in members {
            f.name = imp.member(&f.name).expect("its target has a key").into();
        }
        next += count;
    }
}

/// The members of `imp`'s protocol that a case of the union `base` implements and
/// the load left unread, because the program calls none of that name: its impl
/// lists the member, and the program holds no function of it.
fn unread_members<'p>(
    program: &'p Program,
    imp: &ImplBlock,
    base: &Type,
    types: &dyn crate::types::Decls,
) -> Vec<&'p str> {
    let Some(cases) = crate::types::written_cases(base, types) else {
        return Vec::new();
    };
    // The root's own members are all read.
    let of_a_case = |i: &&ImplBlock| {
        if i.module.is_none() || i.protocol != imp.protocol {
            return false;
        }
        let key = crate::types::type_key(&i.ty);
        let held = |c| crate::any::held(c, types).unwrap_or(c);
        (cases.iter()).any(|c| crate::types::type_key(held(c)) == key)
    };
    (program.impls.iter().filter(of_a_case))
        .flat_map(|i| i.methods.iter().map(move |m| (i, m)))
        .filter(|(i, m)| {
            (i.member(&m.name)).is_some_and(|n| program.functions.iter().all(|f| *f.name != *n))
        })
        .map(|(_, m)| &*m.name)
        .collect()
}

/// The type under the union of `imp`, an impl that writes no member, that writes its own impl
/// of the protocol: a derivation reads the fields of each case, so it would pass that over.
pub fn passed_over(
    program: &Program,
    imp: &ImplBlock,
    types: &dyn crate::types::Decls,
) -> Option<Type> {
    let writes = |t: &Type| {
        let key = crate::types::type_key(t);
        let own = |i: &ImplBlock| {
            i.protocol == imp.protocol
                && !i.derived
                && !i.methods.is_empty()
                && crate::types::type_key(&i.ty) == key
        };
        key.is_some() && program.impls.iter().any(own)
    };
    crate::types::under_union(&imp.ty, types, &writes)
}

/// The members of `imp`, an impl that writes none for a union of records: each
/// is a `match` that rebuilds the case the value is and calls the case's own
/// member. `Err` says why one cannot be, as a clause. `None` where the type is
/// no such union, or `decl` derives its members.
pub fn forwarded(
    program: &Program,
    imp: &ImplBlock,
    decl: &crate::ast::ProtocolDecl,
    types: &dyn crate::types::Decls,
) -> Option<Result<Vec<Function>, Hole>> {
    let cases = crate::types::written_cases(&imp.ty, types)?;
    let derives = crate::any::of(&imp.ty).is_none()
        && (!decl.derives.is_empty() || !crate::prelude::derives(&imp.protocol).is_empty());
    let written = !imp.methods.is_empty() || !imp.places.is_empty();
    (!derives && !written).then(|| forwarded_to(&cases, program, imp, decl, types))
}

/// How a given member names the fields of the case it takes apart, which it
/// builds again before anything reads it.
pub const REBUILT: &str = "@case";

/// [`forwarded`] over the union's `cases`.
fn forwarded_to(
    cases: &[Type],
    program: &Program,
    imp: &ImplBlock,
    decl: &crate::ast::ProtocolDecl,
    types: &dyn crate::types::Decls,
) -> Result<Vec<Function>, Hole> {
    let of = |m: &Type, why: String| {
        let quote = || Hole::Text("`".into());
        Hole::Parts(vec![
            quote(),
            Hole::Type(m.clone()),
            quote(),
            Hole::Text(why),
        ])
    };
    use crate::ast::{ArmBody, Binder, Capability, MatchArm, Pattern};
    let open = crate::any::of(&imp.ty).is_some();
    let protocol = &imp.protocol;
    let of_role = |m: &Type, protocol: &str| {
        (program.impls.iter()).any(|i| {
            i.protocol == *protocol && crate::types::type_key(&i.ty) == crate::types::type_key(m)
        })
    };
    let implements = |m: &Type| of_role(m, protocol);
    if let Some(m) = cases.iter().find(|m| !open && !implements(m)) {
        return Err(of(m, format!(" has no impl of `{protocol}`")));
    }
    forwards(decl, &imp.assoc)?;
    let line = imp.line;
    // A type the impl fixes stands for its name in the protocol.
    let own = |t: &Type| {
        let mut t = crate::types::with_self(t.clone(), &imp.ty);
        crate::types::walk_type_mut(&mut t, &mut |t| {
            let Type::Param(a) = &*t else { return };
            let fixed = imp.assoc.iter().find(|(n, _)| *n == a.as_str());
            if let Some((_, Arg::Type(to))) = fixed {
                *t = to.clone();
            }
        });
        t
    };
    let block = |stmts| Block { id: Id::NEW, stmts };
    let member = |sig: &crate::ast::MethodSig| {
        let name = &sig.name;
        let recv = sig
            .recv
            .as_ref()
            .expect("a member that forwards has a receiver");
        let param = |name: String, capability, ty| Param {
            name: name.into(),
            capability,
            ty,
            line,
            col: 0,
            id: Id::NEW,
            clause: None,
            effects: None,
            default: None,
        };
        let mut params = vec![param("self".into(), recv.cap, imp.ty.clone())];
        for (k, (t, cap)) in sig.params.iter().zip(&sig.param_caps).enumerate() {
            // A refusal names the parameter as the protocol does.
            let once = |n: &&String| sig.names.iter().filter(|m| m == n).count() == 1;
            let name = sig.names.get(k).filter(once).cloned();
            let name = name.unwrap_or_else(|| format!("@given{k}"));
            params.push(Param {
                effects: sig.param_effects[k].clone(),
                ..param(name, *cap, own(t))
            });
        }
        let this = Expr::var("self", line);
        let mut arms = Vec::new();
        for m in cases {
            if crate::any::held(m, types).is_some() {
                let held = crate::any::held(m, types).unwrap_or(m);
                let waits = awaits(program, protocol, held, name);
                arms.push(any_arm(m, &imp.ty, (protocol, sig), &params, waits, line));
                continue;
            }
            if let Some(n) = crate::types::decl_name(m).filter(|n| crate::any::is_empty(n)) {
                let why = "a wait that was cancelled left nothing in this value";
                let body = block(vec![panics(why.into(), line)]);
                arms.push(MatchArm::new(
                    Pattern::variant(n, vec![]),
                    ArmBody::Block(body),
                ));
                continue;
            }
            let fields = crate::types::record_fields(m, types).unwrap_or_default();
            let stored = crate::types::case_fields(m, types);
            let held = stored
                .iter()
                .find(|f| crate::declared::owns_heap(&f.ty, types));
            if let Some(f) = held.filter(|_| recv.cap != Capability::Consume) {
                let f = &f.name;
                let why = format!(" owns memory in `{f}`, which a call of `{name}` would copy");
                return Err(of(m, why));
            }
            if recv.cap != Capability::Consume && of_role(m, crate::prelude::Role::Owned.name()) {
                let why = format!(" has a release, which a call of `{name}` would run");
                return Err(of(m, why));
            }
            let mut kept = 0..stored.len();
            let fields = (fields.iter())
                .map(|f| {
                    let value = match crate::types::only_value(&f.ty, types) {
                        Some(l) => l.expr(),
                        None => Expr::var(format!("{REBUILT}{}", kept.next()?), line),
                    };
                    Some((f.name.clone(), value))
                })
                .map(|f| f.expect("a case stores each field of more than one value"))
                .collect();
            let case = Expr::StructLit {
                id: Id::NEW,
                alias: None,
                name: crate::types::decl_name(m).unwrap_or_default().to_string(),
                fields,
                line,
            };
            let mut bound = Stmt::let_("@one", case, line);
            if let Stmt::Let { ty, mutable, .. } = &mut bound {
                (*ty, *mutable) = (Some(m.clone()), recv.cap == Capability::Modify);
            }
            let args = (params.iter().skip(1)).map(|p| Expr::var(&p.name, line));
            let mut call = Expr::call(
                name.clone(),
                std::iter::once(Expr::var("@one", line))
                    .chain(args)
                    .collect(),
                line,
            );
            if let Expr::Call {
                form,
                mark,
                type_args,
                ..
            } = &mut call
            {
                *type_args = passed_types(sig);
                *form = crate::ast::CallForm::Protocol(protocol.as_str().into());
                *mark = marked(awaits(program, protocol, m, name));
            }
            let unit = sig.ret == Type::Unit;
            let mut stmts = vec![bound];
            if recv.cap == Capability::Modify {
                stmts.push(match unit {
                    true => Stmt::expr(call),
                    false => Stmt::let_("@out", call, line),
                });
                stmts.push(Stmt::Assign {
                    name: "self".into(),
                    value: Expr::var("@one", line),
                    line,
                    id: Id::NEW,
                });
                if !unit {
                    stmts.push(Stmt::ret(Expr::var("@out", line), line));
                }
            } else {
                stmts.push(match unit {
                    true => Stmt::expr(call),
                    false => Stmt::ret(call, line),
                });
            }
            let binders = (0..stored.len())
                .map(|k| Binder::synthetic(format!("{REBUILT}{k}")))
                .collect();
            let case = crate::types::decl_name(m).unwrap_or_default();
            let pattern = Pattern::variant(case, binders);
            arms.push(MatchArm::new(pattern, ArmBody::Block(block(stmts))));
        }
        let scrutinee = match recv.cap {
            Capability::Consume => consumed(this, line),
            // A changed value goes back into its case.
            Capability::Modify if open => consumed(this, line),
            _ => this,
        };
        let body = match cases {
            [] => panics(format!("no value enters `{}`", imp.ty), line),
            _ => Stmt::expr(Expr::Match {
                scrutinee: Box::new(scrutinee),
                arms,
                stmt_pos: true,
                nest: None,
                line,
                id: Id::NEW,
            }),
        };
        let mut type_bounds = imp.type_bounds.clone();
        for (p, bs) in &sig.type_bounds {
            type_bounds.extend(p, bs.iter().cloned());
        }
        let mut f = Function {
            type_params: [&imp.type_params[..], &sig.type_params].concat(),
            type_bounds,
            line,
            ..Function::synth(name.clone(), params, own(&sig.ret), vec![body])
        };
        // What each case's own member promises holds of the one that calls it.
        let promised = sig
            .clause
            .clone()
            .filter(|_| crate::prelude::protocol_named(&program.protocols, protocol).is_none());
        f.ret_clause = promised.map(|c| crate::loader::member_clause(sig, c, &f));
        Ok(f)
    };
    decl.methods.iter().map(member).collect()
}

/// What a derivation folds over: each record the type is, its linked name, the name its
/// module wrote, which a derivation reads, and its fields, leaving out a field whose type has one value, as the record's
/// literal does.
struct Shape {
    /// Whether a value is matched to tell which case it is.
    union: bool,
    cases: Vec<(String, String, Vec<String>)>,
}

impl Shape {
    /// The shape of `td`, a record or a union of records; `None` for any other
    /// declaration.
    fn of(td: &TypeDecl, types: &dyn crate::types::Decls) -> Option<Shape> {
        let stored = |t: &Type| -> Vec<String> {
            let fields = crate::types::case_fields(t, types);
            fields.into_iter().map(|f| f.name).collect()
        };
        let cases = match &td.base {
            t @ Type::Record(_) => vec![(td.name.clone(), td.written().into(), stored(t))],
            t => (crate::types::written_cases(t, types)?.iter())
                .map(|m| {
                    let name = crate::types::decl_name(m).unwrap_or_default();
                    let written = types.decl(name).map_or(name, TypeDecl::written);
                    (name.to_string(), written.to_string(), stored(m))
                })
                .collect(),
        };
        let union = !matches!(td.base, Type::Record(_));
        Some(Shape { union, cases })
    }
}

/// Whether the member `name` of `ty`'s impl of `protocol` awaits a call: a body
/// that waits marks each call it waits for.
fn awaits(program: &Program, protocol: &str, ty: &Type, name: &str) -> bool {
    let key = crate::types::type_key(ty);
    let imp = (program.impls.iter())
        .find(|i| i.protocol == protocol && crate::types::type_key(&i.ty) == key);
    imp.is_some_and(|i| {
        // A std module's impl holds each member with an empty body, and its
        // flattened copy has the member's own.
        let full = i.member(name);
        i.methods.iter().any(|m| m.name == name && m.writes_await())
            || (program.functions.iter())
                .find(|f| Some(&*f.name) == full.as_deref())
                .is_some_and(Function::writes_await)
    })
}

/// The type arguments a forwarded call of `sig` writes: the member's own, which
/// its arguments may not fix. None where one is a constructor, which no call
/// writes.
fn passed_types(sig: &crate::ast::MethodSig) -> Vec<Arg> {
    let written = (sig.type_params.iter()).filter(|p| !p.name.contains('.'));
    let args = written.map(|p| p.bound().arg()).collect::<Option<_>>();
    args.unwrap_or_default()
}

fn marked(waits: bool) -> crate::ast::Mark {
    match waits {
        true => crate::ast::Mark::Await,
        false => crate::ast::Mark::Plain,
    }
}

fn consumed(place: Expr, line: usize) -> Expr {
    Expr::Consume {
        place: Box::new(place),
        line,
        id: Id::NEW,
    }
}

/// The arm of the member `sig` for the case `m` of an `any P`: the value's own
/// member, called on the value where the case holds it. A member that changes
/// `self` takes the value out and puts it back, and where it waits, `self`
/// holds the case of [`crate::any::empty`] in between.
fn any_arm(
    m: &Type,
    any: &Type,
    (protocol, sig): (&str, &crate::ast::MethodSig),
    params: &[Param],
    waits: bool,
    line: usize,
) -> crate::ast::MatchArm {
    use crate::ast::{ArmBody, Binder, CallForm, Capability, MatchArm, Pattern};
    let case = crate::types::decl_name(m).unwrap_or_default();
    let modify = params[0].capability == Capability::Modify;
    let on = |on: &str| {
        let args = params[1..].iter().map(|p| Expr::var(&p.name, line));
        let args = std::iter::once(Expr::var(on, line)).chain(args).collect();
        let mut call = Expr::call(sig.name.clone(), args, line);
        if let Expr::Call {
            form,
            mark,
            type_args,
            ..
        } = &mut call
        {
            *type_args = passed_types(sig);
            *form = CallForm::Protocol(protocol.into());
            *mark = marked(waits);
        }
        call
    };
    let unit = sig.ret == Type::Unit;
    let mut stmts = Vec::new();
    if modify {
        let mut one = Stmt::let_("@one", Expr::var("@case", line), line);
        if let Stmt::Let { mutable, .. } = &mut one {
            *mutable = true;
        }
        stmts.push(one);
        let put = |name: String, fields| Stmt::Assign {
            name: "self".into(),
            value: Expr::StructLit {
                id: Id::NEW,
                alias: None,
                name,
                fields,
                line,
            },
            line,
            id: Id::NEW,
        };
        if let Some(any) = crate::any::written_of(any).filter(|_| waits) {
            stmts.push(put(crate::any::empty(any), Vec::new()));
        }
        stmts.push(match unit {
            true => Stmt::expr(on("@one")),
            false => Stmt::let_("@out", on("@one"), line),
        });
        let held = vec![(crate::any::VALUE.to_string(), Expr::var("@one", line))];
        stmts.push(put(case.to_string(), held));
        if !unit {
            stmts.push(Stmt::ret(Expr::var("@out", line), line));
        }
    } else {
        stmts.push(match unit {
            true => Stmt::expr(on("@case")),
            false => Stmt::ret(on("@case"), line),
        });
    }
    let pattern = Pattern::variant(case, vec![Binder::synthetic("@case")]);
    let body = Block { id: Id::NEW, stmts };
    MatchArm::new(pattern, ArmBody::Block(body))
}

/// Whether each member of `decl` can be called on a value whose type the call
/// does not know, where `fixes` is what its type fixes, and why one cannot.
pub(crate) fn forwards(
    decl: &crate::ast::ProtocolDecl,
    fixes: &[(String, Arg)],
) -> Result<(), Hole> {
    let why = |s: String| Err(Hole::Text(s));
    let open = |(a, _): &&(String, _)| fixes.iter().all(|(f, _)| f != a);
    if let Some((a, _)) = decl.assoc.iter().find(open) {
        return why(format!("each of its types fixes `{a}` for itself"));
    }
    if let Some((c, _)) = decl.consts.first() {
        return why(format!("each of its types binds `{c}` for itself"));
    }
    for sig in &decl.methods {
        let name = &sig.name;
        let Some(recv) = &sig.recv else {
            return why(format!("`{name}` takes no `self` to tell them apart"));
        };
        if sig.result_cap.is_some() {
            return why(format!("`{name}` is a projection"));
        }
        let mut of_self = false;
        if let Some(c) = &sig.clause {
            crate::ast::each_expr_in(c, &mut |e| {
                of_self |= matches!(e, Expr::Var { name, .. } if name == "self");
                true
            });
        }
        if of_self {
            return why(format!("`{name}` states a `where` clause about `self`"));
        }
        let whole = matches!(&sig.ret, Type::Named(n) if n == crate::ast::SELF);
        let names_self = |t: &Type| crate::types::with_self(t.clone(), &Type::Unit) != *t;
        if recv.ty.is_some()
            || sig.params.iter().any(names_self)
            || (names_self(&sig.ret) && !whole)
        {
            return why(format!("`{name}` names `Self` beside its receiver"));
        }
    }
    Ok(())
}

/// Writes the members of each `any P`'s impls again, over the cases the type
/// has. Each keeps its row in the program.
pub(crate) fn forward_again(program: &mut Program) {
    loop {
        // A member that calls one written later in the pass may wait by it.
        hold_waits(program);
        let before = waiting_forwards(program);
        forward_once(program);
        if waiting_forwards(program) == before {
            return;
        }
    }
}

/// Adds the case of [`crate::any::empty`] to each `any P` that holds a value
/// whose member changes it and waits.
fn hold_waits(program: &mut Program) {
    let types = crate::types::decl_map(program);
    let mut found = Vec::new();
    for imp in program.impls.iter().filter(|i| i.derived) {
        let Some(any) = crate::any::written_of(&imp.ty) else {
            continue;
        };
        let decl = crate::prelude::declared_or(&program.protocols, &imp.protocol);
        let cases = crate::types::written_cases(&imp.ty, &types).unwrap_or_default();
        let held: Vec<&Type> = (cases.iter())
            .filter_map(|c| crate::any::held(c, &types))
            .collect();
        let changes = (decl.iter().flat_map(|d| &d.methods))
            .filter(|m| (m.recv.as_ref()).is_some_and(|r| r.cap == crate::ast::Capability::Modify));
        let waits = |m: &crate::ast::MethodSig| {
            (held.iter()).any(|t| awaits(program, &imp.protocol, t, &m.name))
        };
        let empty = crate::any::empty(any);
        let held_back = types.contains_key(&empty) || found.iter().any(|(_, e)| *e == empty);
        if !held_back && changes.into_iter().any(waits) {
            found.push((imp.ty.clone(), empty));
        }
    }
    for (ty, empty) in found {
        let name = crate::types::decl_name(&ty).unwrap_or_default();
        let of = program.type_decls.iter_mut().find(|d| d.name == name);
        if let Some(Type::Union(cases)) = of.map(|d| &mut d.base) {
            cases.push(Type::Named(empty.as_str().into()));
            let base = Type::Record(Vec::new());
            let empty = refinement(empty, Type::Unit, None, Vec::new());
            program.type_decls.push(TypeDecl { base, ..empty });
        }
    }
}

/// How many members of the `any P`s' own impls await a call.
fn waiting_forwards(program: &Program) -> usize {
    let own = |i: &&ImplBlock| i.derived && crate::any::of(&i.ty).is_some();
    (program.impls.iter().filter(own))
        .flat_map(|i| i.methods.iter().map(move |m| (i, m)))
        .filter(|(i, m)| awaits(program, &i.protocol, &i.ty, &m.name))
        .count()
}

fn forward_once(program: &mut Program) {
    let types = crate::types::decl_map(program);
    let mut made: Vec<(usize, Vec<Function>)> = Vec::new();
    for (i, imp) in program.impls.iter().enumerate() {
        if crate::any::of(&imp.ty).is_none() || !imp.derived {
            continue;
        }
        let decl = crate::prelude::declared_or(&program.protocols, &imp.protocol);
        let cases = crate::types::written_cases(&imp.ty, &types);
        let (Some(decl), Some(cases)) = (decl, cases) else {
            continue;
        };
        let absent = unread_members(program, imp, &imp.ty, &types);
        // `any::declare` refused the protocol where this cannot.
        if let Ok(mut fns) = forwarded_to(&cases, program, imp, decl, &types) {
            fns.retain(|f| !absent.contains(&&*f.name));
            made.push((i, fns));
        }
    }
    for (i, fns) in made {
        let imp = &mut program.impls[i];
        for f in fns {
            let linked = imp.member(&f.name);
            let own = imp.methods.iter_mut().find(|m| m.name == f.name);
            let flat = (program.functions.iter_mut()).find(|g| Some(&*g.name) == linked.as_deref());
            let (Some(own), Some(flat)) = (own, flat) else {
                continue;
            };
            own.body = f.body.clone();
            flat.body = f.body;
            Numbering::unit(program.units).function(flat);
            program.units += 1;
        }
    }
}

/// The member `sig` of `imp` that `d` derives over `shape`.
fn derived_member(
    imp: &ImplBlock,
    assoc: &[(String, Option<Type>)],
    sig: &crate::ast::MethodSig,
    d: &crate::ast::Derive,
    shape: &Shape,
) -> Option<Function> {
    let recv = sig.recv.as_ref()?;
    let line = imp.line;
    let own = |t: &Type| {
        let mut t = crate::types::with_self(t.clone(), &imp.ty);
        crate::types::walk_type_mut(&mut t, &mut |x| {
            if matches!(x, Type::Param(a) if assoc.iter().any(|(n, _)| n == a.as_str())) {
                *x = imp.ty.clone();
            }
        });
        t
    };
    let mut params = vec![Param {
        name: "self".into(),
        capability: recv.cap,
        ty: imp.ty.clone(),
        line,
        col: 0,
        id: Id::NEW,
        clause: None,
        effects: None,
        default: None,
    }];
    for (j, t) in sig.params.iter().enumerate() {
        let name = (sig.names.get(j).cloned()).unwrap_or_else(|| match sig.params.len() {
            1 => "other".into(),
            _ => format!("other{j}"),
        });
        params.push(Param {
            name: name.into(),
            capability: sig
                .param_caps
                .get(j)
                .copied()
                .unwrap_or(crate::ast::Capability::Read),
            ty: own(t),
            line,
            col: 0,
            id: Id::NEW,
            clause: None,
            effects: None,
            default: None,
        });
    }
    // A member of two values pairs the other operand's fields with the
    // receiver's.
    let other = match &params[1..] {
        [p] if p.ty == imp.ty => Some(p.name.to_string()),
        [] => None,
        _ => return None,
    };
    let ret = own(&sig.ret);
    let (acc, that_tag) = ("@acc", "@that");
    // A derivation's expressions are the protocol's text; spelled out here,
    // each reports at the impl that asked for it, its binders replaced by
    // what they stand for.
    let at = |c: &Expr, binders: &[String], values: &[Expr]| {
        let mut e = c.clone();
        crate::project::walk_bare(&mut e, &mut |x| x.move_to(line));
        crate::project::walk_bare(&mut e, &mut |x| {
            if let Expr::Var { name, .. } = x {
                if let Some(k) = binders.iter().position(|b| b == name.as_str()) {
                    if let Some(v) = values.get(k) {
                        *x = v.clone();
                    }
                }
            }
        });
        // `named` is known here, so an `if` on it is the branch it takes.
        crate::project::walk_bare(&mut e, &mut |x| {
            if let Expr::IfExpr {
                cond,
                then_branch,
                else_branch: Some(other),
                ..
            } = x
            {
                if let Expr::Bool(holds, _) = **cond {
                    let taken = if holds { then_branch } else { other };
                    *x = std::mem::replace(&mut **taken, Expr::int(0));
                }
            }
        });
        e
    };
    let block = |stmts| Block { id: Id::NEW, stmts };
    // The statements of one record or variant: start, each field's step and
    // its stop, then the finish. Each value so far is a name of its own,
    // `@acc0` to `@accN`, as the logic binds each name once.
    let accs = |k: usize| format!("{acc}{k}");
    let typed = |name: String, value, ty: &Type| {
        let mut s = Stmt::let_(name, value, line);
        if let Stmt::Let { ty: t, .. } = &mut s {
            *t = Some(ty.clone());
        }
        s
    };
    let bind = |k: usize, value| typed(accs(k), value, &ret);
    // A variant's index and a field's position are Int64 names, so a clause
    // may call a member on one: `tag.hash()`.
    let index = |n: String, k: usize| typed(n, Expr::int(k as i64), &Type::Int);
    // Each is bound only where its clause names it.
    let named_tag = d.start.binders.len() > 1;
    let named_at = d.field.binders.len() > 3 + usize::from(other.is_some());
    let named_count =
        d.start.binders.len() > 2 || (d.finish.as_ref()).is_some_and(|f| f.binders.len() > 1);
    let fold = |name: &str, tag: usize, parts: Vec<(Expr, Option<Expr>, String)>| {
        let mut stmts = Vec::new();
        let positional = |f: &String| f.starts_with(|c: char| c.is_ascii_digit());
        let named = !parts.first().is_some_and(|(_, _, f)| positional(f));
        let named = Expr::Bool(named, Id::NEW);
        if named_tag {
            stmts.push(index("@tag".into(), tag));
        }
        let n = parts.len();
        if named_count {
            stmts.push(index("@parts".into(), n));
        }
        let (tag, count) = (Expr::var("@tag", line), Expr::var("@parts", line));
        let with = [Expr::str(name), tag, count.clone(), named.clone()];
        stmts.push(bind(0, at(&d.start.body, &d.start.binders, &with)));
        for (k, (a, b, field)) in parts.into_iter().enumerate() {
            let mut with = vec![Expr::var(accs(k), line), a];
            with.extend(b);
            if named_at {
                stmts.push(index(format!("@at{k}"), k));
            }
            let position = Expr::var(format!("@at{k}"), line);
            with.extend([Expr::str(field), position, Expr::str(name), named.clone()]);
            stmts.push(bind(k + 1, at(&d.field.body, &d.field.binders, &with)));
            // After the last field, a stop returns what the fold returns,
            // unless a finish shapes that.
            let last = k + 1 == n && d.finish.is_none();
            if let Some(c) = d.stop.as_ref().filter(|_| !last) {
                with[0] = Expr::var(accs(k + 1), line);
                stmts.push(Stmt::If {
                    cond: at(c, &d.field.binders, &with),
                    then_block: block(vec![Stmt::ret(Expr::var(accs(k + 1), line), line)]),
                    else_block: None,
                    line,
                    id: Id::NEW,
                });
            }
        }
        let done = Expr::var(accs(n), line);
        let done = match &d.finish {
            Some(f) => at(&f.body, &f.binders, &[done, count, named]),
            None => done,
        };
        stmts.push(Stmt::ret(done, line));
        stmts
    };
    let this = || Expr::var("self", line);
    let that = |o: &str| Expr::var(o, line);
    let body = match &shape.cases[..] {
        [(_, written, fields)] if !shape.union => fold(
            written,
            0,
            (fields.iter())
                .map(|f| {
                    let a = Expr::field(this(), f, line);
                    let b = other.as_deref().map(|o| Expr::field(that(o), f, line));
                    (a, b, f.clone())
                })
                .collect(),
        ),
        variants => {
            let binders = |tag: &str, fields: &[String]| -> Vec<crate::ast::Binder> {
                (0..fields.len())
                    .map(|k| crate::ast::Binder::synthetic(format!("@{tag}{k}")))
                    .collect()
            };
            let pattern = |name: &str, xs| crate::ast::Pattern::variant(name.to_string(), xs);
            let arm = |pattern, body| {
                crate::ast::MatchArm::new(pattern, crate::ast::ArmBody::Block(block(body)))
            };
            let matching = |scrutinee: Expr, arms, stmt_pos| Expr::Match {
                scrutinee: Box::new(scrutinee),
                arms,
                stmt_pos,
                nest: None,
                line,
                id: Id::NEW,
            };
            let payload = |fields: &[String],
                           xs: &[crate::ast::Binder],
                           ys: Option<&[crate::ast::Binder]>| {
                (xs.iter().zip(fields).enumerate())
                    .map(|(k, (x, field))| {
                        let y = ys.map(|ys| Expr::var(&ys[k].name, line));
                        (Expr::var(&x.name, line), y, field.clone())
                    })
                    .collect::<Vec<_>>()
            };
            // What two different variants give reads the other's index only
            // where its clause binds it.
            let apart = (other.as_deref())
                .filter(|_| variants.len() > 1)
                .map(|_| d.apart.as_ref().ok_or(()))
                .transpose()
                .ok()?;
            let mut stmts = Vec::new();
            if let (Some(o), Some(c)) = (other.as_deref(), apart) {
                if c.binders.len() > 1 {
                    let arms = (variants.iter().enumerate())
                        .map(|(t, (name, _, fields))| {
                            crate::ast::MatchArm::new(
                                pattern(name, binders("z", fields)),
                                crate::ast::ArmBody::Expr(Expr::int(t as i64)),
                            )
                        })
                        .collect();
                    let mut tag = Stmt::let_(that_tag, matching(that(o), arms, false), line);
                    if let Stmt::Let { ty, .. } = &mut tag {
                        *ty = Some(Type::Int);
                    }
                    stmts.push(tag);
                }
            }
            let arms = (variants.iter().enumerate())
                .map(|(t, (name, written, fields))| {
                    let xs = binders("x", fields);
                    let body = match (other.as_deref(), apart) {
                        (None, _) => fold(written, t, payload(fields, &xs, None)),
                        (Some(o), apart) => {
                            let ys = binders("y", fields);
                            let same = fold(written, t, payload(fields, &xs, Some(&ys)));
                            let mut inner = vec![arm(pattern(name, ys), same)];
                            if let Some(c) = apart {
                                let tags = [Expr::int(t as i64), Expr::var(that_tag, line)];
                                let give = at(&c.body, &c.binders, &tags);
                                inner.push(arm(
                                    crate::ast::Pattern::Other,
                                    vec![Stmt::ret(give, line)],
                                ));
                            }
                            vec![Stmt::expr(matching(that(o), inner, true))]
                        }
                    };
                    arm(pattern(name, xs), body)
                })
                .collect();
            stmts.push(Stmt::expr(matching(this(), arms, true)));
            stmts
        }
    };
    Some(Function {
        type_params: imp.type_params.clone(),
        type_bounds: imp.type_bounds.clone(),
        line,
        module: imp.module.clone(),
        ..Function::synth(sig.name.clone(), params, ret, body)
    })
}

/// Gives each impl the proof its protocol states for a theorem the impl
/// does not prove: `impl LawfulEq for Point {}` proves `reflexive` by
/// `LawfulEq`'s script, over `Point`.
fn given_proofs(program: &mut Program) {
    for b in &mut program.impls {
        let Some(p) = program.protocols.iter().find(|p| p.name == b.protocol) else {
            continue;
        };
        for t in p.theorems.iter().filter(|t| !t.tactics.is_empty()) {
            let name = program.spellings.written(t.name.as_str());
            if b.proofs.iter().any(|q| q.name == name) {
                continue;
            }
            b.proofs.push(crate::ast::ImplProof {
                name: name.to_string(),
                given: true,
                tactics: t.tactics.clone(),
                line: b.line,
                col: b.col,
            });
        }
    }
}

/// Adds each theorem an impl proves to [`Program::theorems`], or to
/// [`Program::lemmas`] for an imported module's impl: its protocol's
/// statement of it, of the impl's type, with the impl's tactics. It is
/// named `T.name`, as a tactic cites it.
pub fn proofs(program: &mut Program) {
    given_proofs(program);
    let (mut out, mut lemmas) = (Vec::new(), Vec::new());
    for b in &program.impls {
        let Some(p) = program.protocols.iter().find(|p| p.name == b.protocol) else {
            continue;
        };
        let Some(key) = crate::types::owner_key(&b.ty) else {
            continue;
        };
        for proof in &b.proofs {
            let written =
                |t: &&crate::ast::Theorem| program.spellings.written(t.name.as_str()) == proof.name;
            let Some(t) = p.theorems.iter().find(written) else {
                continue;
            };
            let key = program.spellings.written(&key);
            // A generic impl's type parameters and bounds are the proof's:
            // `impl<T: Eq> LawfulEq for List<T>` proves its laws for each `T`.
            let mut type_bounds = b.type_bounds.clone();
            for (tp, bs) in &t.type_bounds {
                type_bounds.extend(tp, bs.iter().cloned());
            }
            let t = crate::ast::Theorem {
                name: format!("{key}.{}", proof.name).into(),
                type_params: (b.type_params.iter())
                    .chain(&t.type_params)
                    .cloned()
                    .collect(),
                type_bounds,
                tactics: proof.tactics.clone(),
                of: Some(b.ty.clone()),
                given_by: proof.given.then(|| p.module.clone()),
                module: b.module.clone(),
                line: proof.line,
                col: proof.col,
                ..t.clone()
            };
            match b.module {
                None => out.push(t),
                Some(_) => lemmas.push(t),
            }
        }
    }
    program.theorems.extend(out);
    // A theorem may cite those above it, an impl's proofs included.
    program.theorems.sort_by_key(|t| t.line);
    cited_first(program);
    program.lemmas.extend(lemmas);
}

/// Puts each theorem an impl's proof cites before that proof: impls stand in any order.
fn cited_first(program: &mut Program) {
    /// Places `i` after what it cites; a cycle is left for the prover to refuse.
    fn place(i: usize, ts: &[crate::ast::Theorem], of: &crate::ast::Spellings, o: &mut Order) {
        if std::mem::replace(&mut o.seen[i], true) {
            return;
        }
        let cites = crate::movecheck::cites(&ts[i], of);
        for j in (0..ts.len()).filter(|j| *j != i && cites(&ts[*j])) {
            place(j, ts, of, o);
        }
        o.order.push(i);
    }
    struct Order {
        seen: Vec<bool>,
        order: Vec<usize>,
    }
    let ts = &program.theorems;
    let mut o = Order {
        seen: vec![false; ts.len()],
        order: Vec::with_capacity(ts.len()),
    };
    for i in 0..ts.len() {
        match ts[i].of {
            Some(_) => place(i, ts, &program.spellings, &mut o),
            None if !o.seen[i] => {
                o.seen[i] = true;
                o.order.push(i);
            }
            None => {}
        }
    }
    let mut ts: Vec<_> = std::mem::take(&mut program.theorems)
        .into_iter()
        .map(Some)
        .collect();
    (program.theorems).extend(o.order.into_iter().filter_map(|i| ts[i].take()));
}

/// Sets [`TypeDecl::measure`] on each type whose `impl Length` member states
/// `where value == self.part`.
pub fn measures(program: &mut Program) {
    let length = crate::prelude::Role::Length;
    let Program {
        impls, type_decls, ..
    } = program;
    for b in impls.iter().filter(|b| b.protocol == length.name()) {
        let (Type::Named(k) | Type::App(Head::Decl(k), _)) = &b.ty else {
            continue;
        };
        let m = b.methods.iter().find(|m| m.name == length.member(0));
        let Some(p) = m.and_then(|m| self_part(m.ret_clause.as_ref()?)) else {
            continue;
        };
        if let Some(d) = type_decls.iter_mut().find(|d| d.name == *k) {
            d.measure = Some(p);
        }
    }
}

/// The field path `p` of `value == self.p`, either side first.
fn self_part(clause: &Expr) -> Option<String> {
    fn path(e: &Expr) -> Option<String> {
        let Expr::Field { expr, field, .. } = e else {
            return None;
        };
        match &**expr {
            Expr::Var { name, .. } if name == "self" => Some(field.clone()),
            inner => Some(format!("{}.{field}", path(inner)?)),
        }
    }
    let Expr::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
        ..
    } = clause
    else {
        return None;
    };
    match (&**lhs, &**rhs) {
        (Expr::Var { name, .. }, e) | (e, Expr::Var { name, .. }) if name == "value" => path(e),
        _ => None,
    }
}

/// Returns the name of the checked constructor of the value type `name`,
/// `Index<xs>(i)` ([`value_ctors`]).
pub fn checked_name(name: &str) -> String {
    format!("{PREFIX}v{name}")
}

/// Returns the name of the fallible constructor of the value type `name`,
/// `Index<xs>?(i)` ([`value_ctors`]).
pub fn try_name(name: &str) -> String {
    format!("{PREFIX}t{name}")
}

/// Rewrites each construction of a value type, `Index<xs>(i)` and
/// `Index<xs>?(i)`, into a call of a function this appends once per type
/// and form: the value, then each value argument as a `read` parameter of
/// its kind, named as the declaration names it. The checked one returns the
/// value type itself, `fn(value: consume Int64, xs: Array<T>) -> Index<xs>`,
/// and traps with the type's sentence where the rule fails; the fallible one
/// returns `None` there, and an `Option` of the value type, whose `Some` keeps
/// the rule, where the base is an integer type. A declaration with a
/// constant parameter, or a value parameter whose kind is a protocol, has
/// neither, and its constructions stay the checker's to refuse.
fn value_ctors(program: &mut Program) {
    if !program.type_decls.iter().any(valued) {
        return;
    }
    let makes = |d: &TypeDecl| {
        valued(d)
            && d.predicate.is_some()
            && d.type_params.iter().all(|tp| match &tp.kind {
                Kind::Type => true,
                Kind::Value(Type::Named(k)) => {
                    !program.protocols.iter().any(|p| p.name == *k)
                        && crate::prelude::protocol_named(&program.protocols, k).is_none()
                }
                Kind::Value(_) => true,
                _ => false,
            })
    };
    let made: HashMap<String, TypeDecl> = (program.type_decls.iter())
        .filter(|d| makes(d))
        .map(|d| (d.name.clone(), d.clone()))
        .collect();
    if made.is_empty() {
        return;
    }
    let declared: HashSet<String> = program.type_decls.iter().map(|d| d.name.clone()).collect();
    let mut wanted: Vec<(String, bool)> = Vec::new();
    let mut fresh = Numbering::unit(program.units);
    crate::project::walk_program(program, &mut |e| {
        let (name, type_args, args, line, fallible) = match e {
            Expr::Call {
                given: crate::ast::Given::InOrder,
                name,
                type_args,
                args,
                line,
                ..
            } => (name, type_args, args, *line, false),
            Expr::TryConstruct {
                name,
                type_args,
                args,
                line,
                ..
            } => (name, type_args, args, *line, true),
            _ => return,
        };
        let Some(d) = made.get(name.as_str()) else {
            return;
        };
        if args.len() != 1 || type_args.len() != d.type_params.len() {
            return;
        }
        let mut values = Vec::new();
        for (tp, a) in d.type_params.iter().zip(type_args.iter()) {
            match (&tp.kind, a) {
                (Kind::Value(_), Arg::Type(Type::Named(path))) => {
                    let mut segs = path.split('.');
                    let root = Expr::var(segs.next().unwrap_or_default(), line);
                    let mut place = segs.fold(root, |e, seg| Expr::field(e, seg, line));
                    fresh.expr(&mut place);
                    values.push(place);
                }
                (Kind::Value(_), _) => return,
                _ => {}
            }
        }
        if !wanted.contains(&(d.name.clone(), fallible)) {
            wanted.push((d.name.clone(), fallible));
        }
        *name = match fallible {
            true => try_name(&d.name),
            false => checked_name(&d.name),
        };
        type_args.clear();
        args.extend(values);
        if fallible {
            let Expr::TryConstruct {
                id,
                name,
                args,
                line,
                ..
            } = std::mem::replace(e, Expr::int(0))
            else {
                unreachable!("matched above")
            };
            *e = Expr::Call {
                id,
                form: crate::ast::CallForm::Plain,
                given: crate::ast::Given::InOrder,
                mark: crate::ast::Mark::Plain,
                name,
                args,
                type_args: Vec::new(),
                line,
            };
        }
    });
    if wanted.is_empty() {
        return;
    }
    program.units += 1;
    let at = program.functions.len();
    for (name, fallible) in wanted {
        let d = &made[&name];
        let f = value_ctor_fn(d, fallible, &declared);
        program.functions.push(Function {
            module: d.module.clone(),
            line: d.line,
            ..f
        });
    }
    program.number_appended(at);
}

/// Whether `p` is a value argument of a constructor [`value_ctors`]
/// appends: its type is the kind the declaration states, whose names the
/// argument's type fixes, as at the declaration.
pub fn valued_param(f: &Function, p: &Param) -> bool {
    let synthesized =
        (f.name.strip_prefix(PREFIX)).is_some_and(|n| n.starts_with('v') || n.starts_with('t'));
    synthesized && p.name != "value"
}

/// The constructor [`value_ctors`] appends for `d`: checked, or `fallible`.
fn value_ctor_fn(d: &TypeDecl, fallible: bool, declared: &HashSet<String>) -> Function {
    let line = d.line;
    let mut type_params: Vec<TypeParam> = Vec::new();
    let mut param = |n: &str| {
        if !type_params.iter().any(|tp| tp.name == n) {
            type_params.push(TypeParam {
                name: n.to_string(),
                kind: Kind::Type,
                default: None,
                of: None,
                refined: None,
            });
        }
    };
    let mut params = vec![Param {
        capability: crate::ast::Capability::Consume,
        ..Param::synth("value", d.base.clone())
    }];
    let mut args = Vec::new();
    for tp in &d.type_params {
        match &tp.kind {
            Kind::Value(kind) => {
                let mut kind = kind.clone();
                free_params(&mut kind, declared);
                crate::types::walk_type(&kind, &mut |t| {
                    if let Type::Param(n) = t {
                        param(n);
                    }
                });
                params.push(Param::synth(tp.name.as_str(), kind));
                args.push(Arg::Type(Type::Named(tp.name.clone().into())));
            }
            _ => {
                param(&tp.name);
                args.push(Arg::Type(Type::Param(tp.name.clone().into())));
            }
        }
    }
    let mut base = d.base.clone();
    crate::types::walk_type_mut(&mut base, &mut |t| match t {
        Type::Named(n) if type_params.iter().any(|tp| tp.name == *n) => {
            *t = Type::Param(std::mem::take(n))
        }
        _ => {}
    });
    params[0].ty = base.clone();
    let own = Type::App(Head::Decl(d.name.clone().into()), args.into());
    let holds = d
        .predicate
        .clone()
        .expect("a value type with a rule")
        .whole();
    let value = || Expr::var("value", line);
    let (ret, stmts) = match fallible {
        false => {
            let fail = failure(d, line);
            let pass = Stmt::If {
                id: Id::NEW,
                cond: holds,
                then_block: Block {
                    id: Id::NEW,
                    stmts: vec![Stmt::ret(value(), line)],
                },
                else_block: None,
                line,
            };
            (own, vec![pass, fail])
        }
        true => {
            let option = crate::sums::option();
            let some = Expr::call(option.success(), vec![value()], line);
            let none = Expr::var(option.failure(), line);
            let held = match crate::validate::width(&base) {
                Some(_) => own,
                None => base,
            };
            let ret = Type::option(held);
            let pick = Stmt::If {
                id: Id::NEW,
                cond: holds,
                then_block: Block {
                    id: Id::NEW,
                    stmts: vec![Stmt::ret(some, line)],
                },
                else_block: None,
                line,
            };
            (ret, vec![pick, Stmt::ret(none, line)])
        }
    };
    let name = match fallible {
        true => try_name(&d.name),
        false => checked_name(&d.name),
    };
    Function {
        type_params,
        ..Function::synth(name, params, ret, stmts)
    }
}

/// Whether `d` takes a value parameter: whether its applications are value
/// types.
pub fn valued(d: &TypeDecl) -> bool {
    (d.type_params.iter()).any(|tp| matches!(tp.kind, Kind::Value(_)))
}

/// Erases every value type, an application of a declaration with a value
/// parameter such as `Index<xs>`, to the declaration's base. At the top of
/// a parameter's or the result's type, the declaration's rule, each value
/// parameter replaced by its argument's name, joins that clause, which every
/// call checks and the body assumes as if written there
/// ([`crate::core::check::clauses`]); so a call substitutes its argument for
/// the name, and an argument that is no name leaves only the base. A value
/// type on a `let` joins its clause, a promise every write of the names it
/// reads keeps. A value type anywhere else is refused. No pass after this
/// one sees a value type.
fn erase_values(program: &mut Program) -> Vec<(usize, Rule)> {
    if !program.type_decls.iter().any(valued) {
        return Vec::new();
    }
    let declared: HashSet<String> = program.type_decls.iter().map(|d| d.name.clone()).collect();
    for d in &mut program.type_decls {
        let mut free = HashSet::new();
        for tp in &mut d.type_params {
            if let Kind::Value(ty) = &mut tp.kind {
                free_params(ty, &declared);
                crate::types::walk_type(ty, &mut |t| {
                    if let Type::Param(n) = t {
                        free.insert(n.clone());
                    }
                });
            }
        }
        // The base may name what the argument's type fixes: `K` in
        // `type Key<m: Map<K, V>> = K where m.has(value)`, and an associated
        // type of a protocol kind, `m.Key` in `type Key<m: Contains> = m.Key`.
        let values: Vec<&str> = (d.type_params.iter())
            .filter(|tp| matches!(tp.kind, Kind::Value(_)))
            .map(|tp| tp.name.as_str())
            .collect();
        let projects = |n: &str| n.split_once('.').is_some_and(|(o, _)| values.contains(&o));
        crate::types::walk_type_mut(&mut d.base, &mut |t| match t {
            Type::Named(n) if free.contains(n.as_str()) || projects(n) => {
                *t = Type::Param(std::mem::take(n))
            }
            _ => {}
        });
    }
    let kinds = Kinds::of(program);
    let mut refused = Vec::new();
    let fns = (program.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    for f in program.functions.iter_mut().chain(fns) {
        // Each site reads the parameters before it in place: a copy of them
        // per site cost every program that loads a valued type.
        for k in 0..f.params.len() {
            let (before, rest) = f.params.split_at_mut(k);
            let p = &mut rest[0];
            let roots = Roots::Param(before);
            erase_site(
                &mut p.ty,
                &mut p.clause,
                p.line,
                roots,
                &kinds,
                &mut refused,
            );
        }
        let roots = Roots::Result(&f.params);
        erase_site(
            &mut f.ret,
            &mut f.ret_clause,
            f.line,
            roots,
            &kinds,
            &mut refused,
        );
    }
    for d in &mut program.type_decls {
        erase_fields(d, &kinds, &mut refused);
        // The checker records a type for each node of a rule, so a rule this
        // grew is numbered again, as a unit of its own.
        if let (true, Some(e)) = (d.proved, &mut d.predicate) {
            crate::ast::Numbering::unit(program.units).expr(e);
            program.units += 1;
        }
    }
    // A base the argument's type fixes is unknown before the check, so the
    // `let` takes its value's type, which the rule's calls then type
    // (`Checker::value_calls`).
    let mut lets = |ty: &mut Option<Type>, clause: &mut Option<Rules>, line: usize| {
        let Some(t) = ty else { return };
        if erase_site(t, clause, line, Roots::Let, &kinds, &mut refused) && clause.is_some() {
            *ty = None;
        }
    };
    written_sites(program, &mut |_, _| {}, None, Some(&mut lets));
    each_written_type(program, &mut |t, line| {
        let Type::App(Head::Decl(name), args) = &*t else {
            return;
        };
        if let Some(d) = kinds.decls.get(name.as_str()).filter(|d| valued(d)) {
            let base = erased_base(d, args, &HashMap::new());
            let name = crate::rules::DeclName(&d.name);
            refused.push((line, rule!(ValueTypePlace, name, ty = &*t)));
            *t = base;
        }
    });
    refused.sort_by_key(|(line, _)| *line);
    refused
}

/// Writes each name of a value parameter's type that no declaration
/// declares, below the type's head, as a type parameter: `T` in
/// `xs: Array<T>`, which the argument's type fixes.
fn free_params(ty: &mut Type, declared: &HashSet<String>) {
    if matches!(ty, Type::Named(_)) {
        return;
    }
    crate::types::walk_type_mut(ty, &mut |t| match t {
        Type::Named(n) if !declared.contains(n.as_str()) => *t = Type::Param(std::mem::take(n)),
        _ => {}
    });
}

/// The base of `d` applied to `args`: its type and constant parameters
/// replaced, its value parameters dropped, and each name its arguments'
/// types fix replaced as `solved` solves it.
fn erased_base(d: &TypeDecl, args: &[Arg], solved: &HashMap<String, crate::types::Bound>) -> Type {
    let subst: HashMap<String, crate::types::Bound> = (d.type_params.iter().zip(args))
        .filter(|(tp, _)| !matches!(tp.kind, Kind::Value(_)))
        .map(|(tp, a)| (tp.name.clone(), a.clone().into()))
        .chain(solved.iter().map(|(n, a)| (n.clone(), a.clone())))
        .collect();
    crate::types::substitute(&d.base, &subst)
}

/// Erases the value type `ty` on `line`, if it is one, to its base, and
/// joins its rule to `clause` ([`value_site`]), or pushes the rule it is
/// refused by to `refused` and leaves the base alone. Returns whether the
/// base still names a type parameter `d` does not declare, one only its
/// argument's type fixes.
fn erase_site(
    ty: &mut Type,
    clause: &mut Option<Rules>,
    line: usize,
    roots: Roots<'_>,
    kinds: &Kinds,
    refused: &mut Vec<(usize, Rule)>,
) -> bool {
    if let Roots::Result(_) = roots {
        payload_site(ty, clause, line, roots, kinds, refused);
    }
    let Type::App(Head::Decl(name), args) = &*ty else {
        return false;
    };
    let Some(d) = kinds.decls.get(name.as_str()).filter(|d| valued(d)) else {
        return false;
    };
    let (base, rule) = match value_site(d, args, line, roots, kinds) {
        Ok(erased) => erased,
        Err(r) => {
            refused.push((line, r));
            (erased_base(d, args, &HashMap::new()), None)
        }
    };
    let mut open = false;
    crate::types::walk_type(&base, &mut |t| {
        open |= matches!(t, Type::Param(n) if !d.type_params.iter().any(|tp| tp.name == *n));
    });
    *ty = base;
    *clause = Rules::join(rule, clause.take());
    open
}

/// Erases each value type a variant of the enum result type `ty` holds to
/// its base, where that is an integer type, and joins its rule, with
/// `@some(value, C, i)` in place of `value` for each variant `C` and
/// position `i` that holds it, to the result clause `clause`: the integer
/// prover reads it of the integer the variant holds
/// ([`crate::core::check::PAYLOAD`]), and no build checks it.
fn payload_site(
    ty: &mut Type,
    clause: &mut Option<Rules>,
    line: usize,
    roots: Roots<'_>,
    kinds: &Kinds,
    refused: &mut Vec<(usize, Rule)>,
) {
    // Only a value type has a site: reading every enum result's variants
    // cost each program that loads none.
    let valued_at = |t: &Type| matches!(t, Type::App(Head::Decl(n), _) if kinds.decls.get(n.as_str()).is_some_and(valued));
    let any = match &*ty {
        Type::App(Head::Decl(_), args) => args
            .iter()
            .any(|a| matches!(a, Arg::Type(t) if valued_at(t))),
        Type::Enum(vs) => vs.iter().flat_map(|v| &v.payload).any(valued_at),
        _ => false,
    };
    if !any {
        return;
    }
    // Each payload type to erase, with the variants and positions that
    // hold it.
    let mut sites: Vec<(&mut Type, Vec<(String, usize, usize)>)> = Vec::new();
    match ty {
        Type::App(Head::Decl(name), args) => {
            let mut at: Vec<Vec<(String, usize, usize)>> = vec![Vec::new(); args.len()];
            if let Some(sum) = crate::sums::named(name.as_str()) {
                for (c, ps) in &sum.variants {
                    for (i, k) in ps.iter().enumerate() {
                        if let Some(at) = at.get_mut(*k) {
                            at.push((c.to_string(), i, ps.len()));
                        }
                    }
                }
            } else if let Some(d) = kinds.decls.get(name.as_str()) {
                let Type::Enum(vs) = &d.base else { return };
                for v in vs {
                    for (i, t) in v.payload.iter().enumerate() {
                        let k = (d.type_params.iter()).position(
                            |p| matches!(t, Type::Param(n) | Type::Named(n) if *n == p.name),
                        );
                        if let Some(at) = k.and_then(|k| at.get_mut(k)) {
                            at.push((v.name.clone(), i, v.payload.len()));
                        }
                    }
                }
            }
            for (a, held) in args.iter_mut().zip(at) {
                if let (Arg::Type(t), false) = (a, held.is_empty()) {
                    sites.push((t, held));
                }
            }
        }
        Type::Enum(vs) => {
            for v in vs.iter_mut() {
                let (c, n) = (v.name.clone(), v.payload.len());
                for (i, t) in v.payload.iter_mut().enumerate() {
                    sites.push((t, vec![(c.clone(), i, n)]));
                }
            }
        }
        _ => return,
    }
    for (inner, held) in sites {
        // Only the integer prover reads a payload, so a value type over
        // another base stays where it is, and is refused there.
        let (mut base, mut rule, mut own) = (inner.clone(), None, Vec::new());
        erase_site(&mut base, &mut rule, line, roots, kinds, &mut own);
        if crate::validate::width(&base).is_none() {
            continue;
        }
        *inner = base;
        refused.append(&mut own);
        let Some(rule) = rule else { continue };
        for (c, i, n) in held {
            let mut rule = rule.clone();
            crate::project::walk_bare(&mut rule, &mut |e| {
                if matches!(e, Expr::Var { name, .. } if name == "value") {
                    *e = crate::core::check::payload_read_of(&c, i, n, line);
                }
            });
            *clause = Rules::join(Some(rule), clause.take());
        }
    }
}

/// Erases each field of the record `d` whose type is a value type over
/// another field, as `at: Index<xs>`, to its base, and joins its rule, with
/// the field in place of `value`, to `d`'s rule, which no build then checks
/// ([`TypeDecl::proved`]).
fn erase_fields(d: &mut TypeDecl, kinds: &Kinds, refused: &mut Vec<(usize, Rule)>) {
    let Type::Record(fields) = &d.base else {
        return;
    };
    // Only a field of a value type has a site: copying every record's fields
    // cost each program that loads a value type.
    let valued_at = |t: &Type| matches!(t, Type::App(Head::Decl(n), _) if kinds.decls.get(n.as_str()).is_some_and(valued));
    if !fields.iter().any(|f| valued_at(&f.ty)) {
        return;
    }
    let mut fields = fields.clone();
    for k in 0..fields.len() {
        if !valued_at(&fields[k].ty) {
            continue;
        }
        let mut clause = None;
        let others: Vec<_> = (fields.iter().enumerate())
            .filter(|(j, _)| *j != k)
            .map(|(_, f)| f.clone())
            .collect();
        erase_site(
            &mut fields[k].ty,
            &mut clause,
            d.line,
            Roots::Field(&others),
            kinds,
            refused,
        );
        let Some(mut rule) = clause else { continue };
        let field = fields[k].name.clone();
        crate::project::walk_bare(&mut rule, &mut |e| {
            if matches!(e, Expr::Var { name, .. } if name == "value") {
                *e = Expr::var(&field, d.line);
            }
        });
        d.proved = true;
        d.predicate = Rules::join(d.predicate.take(), Some(rule));
    }
    d.base = Type::Record(fields);
}

/// What a value type's site reads: the type declarations, and for a value
/// parameter whose kind is a protocol, as `m: Contains`, that protocol and
/// its impls, the program's and std/types/builtins'.
struct Kinds {
    decls: HashMap<String, TypeDecl>,
    protocols: Vec<ProtocolDecl>,
    impls: Vec<ImplBlock>,
}

impl Kinds {
    fn of(program: &Program) -> Kinds {
        let declared = &program.protocols;
        let named = |p: &str| {
            (declared.iter().find(|d| d.name == p).cloned()).or_else(|| {
                let i = crate::prelude::protocol_named(declared, p)?;
                Some(crate::prelude::protocol(i).clone())
            })
        };
        let mut protocols: Vec<ProtocolDecl> = Vec::new();
        for tp in program.type_decls.iter().flat_map(|d| &d.type_params) {
            let Kind::Value(Type::Named(p)) = &tp.kind else {
                continue;
            };
            if !protocols.iter().any(|q| q.name == *p) {
                protocols.extend(named(p));
            }
        }
        let of_kind = |i: &&ImplBlock| protocols.iter().any(|p| p.name == i.protocol);
        Kinds {
            decls: crate::types::decl_map(program),
            impls: program.impls.iter().filter(of_kind).cloned().collect(),
            protocols,
        }
    }

    /// The protocol the kind `kind` names, where it names one.
    fn protocol(&self, kind: &Type) -> Option<&ProtocolDecl> {
        let Type::Named(p) = kind else { return None };
        self.protocols.iter().find(|q| q.name == *p)
    }

    /// Each associated type of `p` and the type the impl of `p` for `ty`
    /// fixes it to: the type its member states where `p`'s signature of the
    /// member names it. `None` where `ty` has no impl of `p`.
    fn fixed(&self, p: &ProtocolDecl, ty: &Type) -> Option<Vec<(String, Type)>> {
        let key = crate::types::home_key(ty)?;
        let imp = (self
            .impls
            .iter()
            .chain(crate::prelude::built_in_impls_of(&p.name)))
        .find(|i| {
            let serves = crate::types::serves(&i.ty, &key);
            i.protocol == p.name && (serves || crate::types::home_key(&i.ty).as_ref() == Some(&key))
        })?;
        let generic = |t: &Type| {
            let mut t = t.clone();
            crate::types::walk_type_mut(&mut t, &mut |x| match x {
                Type::Named(n) if imp.type_params.iter().any(|tp| tp.name == *n) => {
                    *x = Type::Param(std::mem::take(n))
                }
                _ => {}
            });
            t
        };
        let mut solved = HashMap::new();
        crate::types::solve_param(&generic(&imp.ty), ty, &mut solved);
        let mut out = Vec::new();
        for (a, _) in &p.assoc {
            let names = |t: &Type| matches!(t, Type::Param(n) | Type::Named(n) if n == a);
            let stated = p.methods.iter().find_map(|sig| {
                let m = (imp.methods.iter().chain(&imp.places)).find(|f| f.name == sig.name)?;
                let own = m.params.iter().skip(usize::from(sig.recv.is_some()));
                let at = sig.params.iter().zip(own.map(|q| &q.ty));
                at.chain([(&sig.ret, &m.ret)])
                    .find(|(s, _)| names(s))
                    .map(|(_, t)| t)
            });
            if let Some(t) = stated {
                out.push((a.clone(), crate::types::substitute(&generic(t), &solved)));
            }
        }
        Some(out)
    }
}

/// Where a value type stands, and the names its argument may root at.
#[derive(Clone, Copy)]
enum Roots<'a> {
    /// A parameter, after the parameters given: a `read` or a `modify` one.
    Param(&'a [crate::ast::Param]),
    /// The result, of a function with the parameters given: a `read` one.
    Result(&'a [crate::ast::Param]),
    /// A `let`: a local name before it, which the promise's clause resolves
    /// ([`crate::core::check::Promise`]).
    Let,
    /// A record field, beside the other fields given.
    Field(&'a [crate::ast::Field]),
}

/// The base and the rule of `d` applied to `args` at `roots` on `line`. A
/// value argument is a name, a field path of one, or its `.length`, of the
/// parameter's kind; the rule reads it in place of the value parameter.
/// The error is the rule the site is refused by.
fn value_site(
    d: &TypeDecl,
    args: &[Arg],
    line: usize,
    roots: Roots<'_>,
    kinds: &Kinds,
) -> Result<(Type, Option<Rules>), Rule> {
    let decls = &kinds.decls;
    let ty = Type::App(Head::Decl(d.name.clone().into()), args.into());
    let name = crate::rules::DeclName(&d.name);
    if args.len() != d.type_params.len() {
        let (want, got) = (d.type_params.len(), args.len());
        return Err(rule!(TypeArity, name, want, got));
    }
    let subst: HashMap<String, crate::types::Bound> = (d.type_params.iter().zip(args))
        .map(|(tp, a)| (tp.name.clone(), a.clone().into()))
        .collect();
    let (mut places, mut solved) = (HashMap::new(), HashMap::new());
    for (i, (tp, a)) in d.type_params.iter().zip(args).enumerate() {
        let Kind::Value(kind) = &tp.kind else {
            continue;
        };
        let path = match a {
            Arg::Type(Type::Named(n)) => n.split('.').collect::<Vec<_>>(),
            _ => return Err(rule!(ValueArgNotName, name, arg = a)),
        };
        let place = (path[1..].iter()).fold(Expr::var(path[0], line), |e, seg| {
            Expr::field(e, *seg, line)
        });
        places.insert(tp.name.as_str(), place);
        use crate::ast::Capability::{Modify, Read};
        let root = |before: &[crate::ast::Param], caps: &[crate::ast::Capability]| {
            let p = (before.iter()).find(|p| p.name == path[0] && caps.contains(&p.capability));
            p.map(|p| p.ty.clone())
                .ok_or_else(|| rule!(ValueArgNotRead, name = path[0], ty))
        };
        let root_ty = match roots {
            Roots::Param(before) => root(before, &[Read, Modify])?,
            Roots::Result(before) => root(before, &[Read])?,
            Roots::Let => continue,
            Roots::Field(fields) => match fields.iter().find(|f| f.name == path[0]) {
                Some(f) => f.ty.clone(),
                None => return Err(rule!(ValueArgNotField, name = path[0], ty)),
            },
        };
        let part = |t: Option<Type>, seg: &&str| {
            let t = t?;
            if *seg == crate::prelude::LENGTH && crate::types::length_part(&t, decls).is_some() {
                return Some(Type::Int);
            }
            let fs = crate::types::record_fields(&t, decls)?;
            fs.iter().find(|f| f.name == *seg).map(|f| f.ty.clone())
        };
        // A part the type does not have is the clause's to refuse.
        if let Some(aty) = path[1..].iter().fold(Some(root_ty), part) {
            let kind = crate::types::substitute(kind, &subst);
            // A protocol kind takes any type that implements it, and fixes
            // the parameter's projections, `m.Key`, as the impl fixes them.
            if let Some(p) = kinds.protocol(&kind) {
                let Some(fixed) = kinds.fixed(p, &aty) else {
                    let (i, got, want) = (i + 1, format!("a value of `{aty}`"), &tp.kind);
                    return Err(rule!(KindMismatch, name, i, got, want));
                };
                let projected = |(a, t)| (format!("{}.{a}", tp.name), crate::types::Bound::Type(t));
                solved.extend(fixed.into_iter().map(projected));
                continue;
            }
            let mut free = HashMap::new();
            crate::types::solve_param(&kind, &aty, &mut free);
            if !crate::types::assignable(&aty, &crate::types::substitute(&kind, &free), decls) {
                let (i, got, want) = (i + 1, format!("a value of `{aty}`"), &tp.kind);
                return Err(rule!(KindMismatch, name, i, got, want));
            }
            solved.extend(free);
        }
    }
    let rule = d.predicate.clone().map(|mut e| {
        crate::project::walk_bare(&mut e, &mut |e| {
            if let Expr::Var { name, .. } = e {
                if let Some(place) = places.get(name.as_str()) {
                    *e = place.clone();
                }
            }
        });
        e
    });
    Ok((erased_base(d, args, &solved), rule))
}

/// The names of the cases of `d` when it is a non-generic sum whose every case
/// is fieldless: the constants of a kind.
fn fieldless<'d>(decls: &'d [TypeDecl], d: &'d TypeDecl) -> Option<Vec<&'d str>> {
    let empty = |t: &'d Type| {
        let Type::Named(n) = t else { return None };
        let m = decls.iter().find(|m| m.name == n.as_str())?;
        let bare = m.type_params.is_empty() && m.predicate.is_none();
        (bare && matches!(&m.base, Type::Record(fs) if fs.is_empty())).then_some(m.name.as_str())
    };
    match &d.base {
        _ if !d.type_params.is_empty() => None,
        Type::Union(ms) => ms.iter().map(empty).collect(),
        _ => None,
    }
}

/// Writes each module `let` that consteval folds to an integer, as `SIZE`
/// in `BoundedArray<Int64, SIZE>` with `let SIZE: UInt32 = 8`, as its value,
/// in every type argument and every constant, and each type argument that
/// names a case of a [`fieldless`] sum as that case. A case that is a type of
/// its own is one only where the parameter it is written for takes a case.
/// A parameter of the same name shadows a `let`, and a `let mut` is state,
/// never a constant.
fn named_consts(program: &mut Program) {
    let mut env = HashMap::new();
    // The value of held state is not its initializer's.
    let fixed = |g: &&crate::ast::GlobalDecl| !g.mutable && g.held.is_none();
    for g in program.globals.iter().filter(fixed) {
        let int = g.ty.as_ref().is_none_or(|t| Kind::of_type(t) != Kind::Type);
        if let (true, Some(v @ crate::consteval::ConstVal::Int(_))) =
            (int, crate::consteval::eval(&g.init, &env))
        {
            env.insert(g.name.clone(), v);
        }
    }
    for d in &program.type_decls {
        env.remove(&d.name);
    }
    let lets: HashMap<String, i128> = (env.into_iter())
        .filter_map(|(n, v)| match v {
            crate::consteval::ConstVal::Int(v) => Some((n, v.into())),
            _ => None,
        })
        .collect();
    // Only a parameter of an enum kind takes a variant, and most programs
    // have none, so the table is built only where one exists.
    let fns = program.functions.iter().map(|f| &f.type_params);
    let decls = program.type_decls.iter().map(|d| &d.type_params);
    let impls = program.impls.iter().map(|i| &i.type_params);
    let enum_kind = (fns.chain(decls).chain(impls))
        .flatten()
        .any(|tp| tp.kind == Kind::Enum);
    let types: HashSet<String> = match enum_kind {
        true => program.type_decls.iter().map(|d| d.name.clone()).collect(),
        false => HashSet::new(),
    };
    let variants: HashMap<String, String> = (program.type_decls.iter())
        .filter(|_| enum_kind)
        .filter_map(|d| Some((d, fieldless(&program.type_decls, d)?)))
        .flat_map(|(d, vs)| vs.into_iter().map(|v| (v.to_string(), d.name.clone())))
        .collect();
    let variant = |n: &str, takes: bool| {
        (variants.get(n).filter(|_| takes || !types.contains(n)))
            .map(|e| (e.clone(), n.to_string()))
    };
    // Where each declaration takes a case.
    let mut kinds: HashMap<String, Vec<bool>> = HashMap::new();
    let mut takes = |name: &str, tps: &[TypeParam]| {
        if tps.iter().any(|tp| tp.kind == Kind::Enum) {
            let at = tps.iter().map(|tp| tp.kind == Kind::Enum).collect();
            kinds.insert(name.to_string(), at);
        }
    };
    if enum_kind {
        (program.type_decls.iter()).for_each(|d| takes(&d.name, &d.type_params));
        let members = program.impls.iter().flat_map(|i| &i.methods);
        (program.functions.iter().chain(members)).for_each(|f| takes(&f.name, &f.type_params));
    }
    if lets.is_empty() && variants.is_empty() {
        return;
    }
    let bind = |own: &[TypeParam], p: &str| {
        let v = lets.get(p).filter(|_| own.iter().all(|tp| tp.name != p));
        v.map(|v| Norm::lit(*v))
    };
    let fold = |of: &str, args: &mut [Arg], own: &[TypeParam]| {
        let takes = kinds.get(of);
        for (i, a) in args.iter_mut().enumerate() {
            match a {
                Arg::Type(Type::Named(n)) if lets.contains_key(n.as_str()) => {
                    *a = Arg::Const(Norm::lit(lets[n.as_str()]));
                }
                Arg::Type(Type::Named(n)) => {
                    let takes = takes.is_some_and(|at| at.get(i) == Some(&true));
                    if let Some((e, v)) = variant(n, takes) {
                        *a = Arg::Variant(e, v);
                    }
                }
                Arg::Const(n) => *n = n.substitute(&|p| bind(own, p)),
                _ => {}
            }
        }
    };
    let declared = |h: &Head| match h {
        Head::Decl(n) => n.clone(),
        _ => crate::ast::Name::default(),
    };
    let in_type = |t: &mut Type, own: &[TypeParam]| {
        crate::types::walk_type_mut(t, &mut |t| {
            if let Type::App(h, args) = t {
                fold(&declared(h), args, own);
            }
        })
    };
    for d in &mut program.type_decls {
        // Only a `let` needs the names that shadow it.
        let own = match lets.is_empty() {
            true => Vec::new(),
            false => d.type_params.clone(),
        };
        d.types_mut().for_each(|t| in_type(t, &own));
        // A default is read as the argument it stands for.
        let args = d.type_params.iter().map(|tp| tp.default.clone());
        let mut args: Vec<Arg> = args.map(|a| a.unwrap_or(Arg::Bool(false))).collect();
        fold(&d.name, &mut args, &own);
        for (tp, a) in d.type_params.iter_mut().zip(args) {
            tp.default = tp.default.take().map(|_| a);
        }
    }
    for i in &mut program.impls {
        in_type(&mut i.ty, &i.type_params);
        for t in i.assoc.iter_mut().filter_map(|(_, t)| t.ty_mut()) {
            in_type(t, &i.type_params);
        }
    }
    let fns = (program.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    for f in program.functions.iter_mut().chain(fns) {
        // Only a `let` needs the names that shadow it.
        let own = match lets.is_empty() {
            true => Vec::new(),
            false => f.type_params.clone(),
        };
        let mut sites = Sites {
            ty: &mut |t, _| {
                if let Type::App(h, args) = t {
                    fold(&declared(h), args, &own);
                }
            },
            args: Some(&mut |of, args| fold(of, args, &own)),
            value: None,
            lets: None,
        };
        sites.function(f);
    }
    let mut sites = Sites {
        ty: &mut |t, _| {
            if let Type::App(h, args) = t {
                fold(&declared(h), args, &[]);
            }
        },
        args: Some(&mut |of, args| fold(of, args, &[])),
        value: None,
        lets: None,
    };
    for g in &mut program.globals {
        if let Some(t) = &mut g.ty {
            sites.walk(t, 0);
        }
        sites_expr(&mut g.init, &mut HashSet::new(), &mut sites);
    }
    for b in program.tests.iter_mut().chain(&mut program.benches) {
        sites_block(&mut b.body, &mut HashSet::new(), &mut sites);
    }
}

/// Writes each default a type leaves out, so every pass after this one reads
/// `Pool<String>` as `Pool<String, 64>` and `Gpu` as `Gpu<NoFloats>`. A type
/// short of a parameter with no default stays short, for the check to refuse.
fn fill_defaults(program: &mut Program) {
    let mut left: Vec<(String, Vec<TypeParam>)> = (program.type_decls.iter())
        .filter(|d| d.type_params.iter().any(|tp| tp.default.is_some()))
        .map(|d| (d.name.clone(), d.type_params.clone()))
        .collect();
    // A default may leave out arguments too, so each declaration waits until
    // the ones its defaults need are whole. One that needs itself never is, and
    // a type that leaves out its arguments is refused.
    let mut whole: HashMap<String, Vec<TypeParam>> = HashMap::new();
    while !left.is_empty() {
        let short = |t: &Type| {
            let mut found = false;
            crate::types::walk_type(t, &mut |t| {
                let (n, given) = match t {
                    Type::Named(n) => (n, 0),
                    Type::App(Head::Decl(n), args) => (n, args.len()),
                    _ => return,
                };
                found |= left.iter().any(|(d, tps)| d == n && given < tps.len());
            });
            found
        };
        let waits = |tp: &TypeParam| tp.default.as_ref().and_then(Arg::ty).is_some_and(short);
        let (ready, rest): (Vec<_>, Vec<_>) =
            (left.iter().cloned()).partition(|(_, tps)| !tps.iter().any(waits));
        if ready.is_empty() {
            break;
        }
        for (name, mut tps) in ready {
            for a in tps.iter_mut().filter_map(|tp| tp.default.as_mut()) {
                if let Arg::Type(t) = a {
                    crate::types::walk_type_mut(t, &mut |t| filled(t, &whole));
                }
            }
            whole.insert(name, tps);
        }
        left = rest;
    }
    if !whole.is_empty() {
        each_written_type(program, &mut |t, _| filled(t, &whole));
    }
}

/// Writes the defaults `t` leaves out, of the declarations in `whole`.
fn filled(t: &mut Type, whole: &HashMap<String, Vec<TypeParam>>) {
    let (name, args) = match t {
        Type::Named(n) => (&*n, &[][..]),
        Type::App(Head::Decl(n), args) => (&*n, &args[..]),
        _ => return,
    };
    let Some(tps) = whole.get(name.as_str()).filter(|t| t.len() > args.len()) else {
        return;
    };
    let mut subst: HashMap<String, Bound> = (tps.iter().zip(args))
        .map(|(tp, a)| (tp.name.clone(), Bound::from(a.clone())))
        .collect();
    let mut all = args.to_vec();
    for tp in &tps[args.len()..] {
        let Some(d) = &tp.default else { return };
        let a = crate::types::substitute_arg(d, &subst);
        subst.insert(tp.name.clone(), Bound::from(a.clone()));
        all.push(a);
    }
    *t = Type::App(Head::Decl(name.clone()), all.into());
}

crate::body_scope_descent!(TypeSites, sites_block, sites_stmt, sites_expr, mut);

/// The hooks of a walk over written types: `ty` on each type and each part
/// of it, with its line; `args`, where set, on a call's name and type arguments
/// before `ty` sees them; and `value`, where set, on each expression before
/// its parts.
struct Sites<'f> {
    ty: &'f mut dyn FnMut(&mut Type, usize),
    args: Option<&'f mut dyn FnMut(&str, &mut [Arg])>,
    value: Option<&'f mut dyn FnMut(&mut Expr)>,
    /// Each annotated `let`'s type and clause, with its line, before `ty`
    /// walks the type.
    lets: Option<&'f mut dyn FnMut(&mut Option<Type>, &mut Option<Rules>, usize)>,
}

impl Sites<'_> {
    fn walk(&mut self, t: &mut Type, line: usize) {
        crate::types::walk_type_mut(t, &mut |t| (self.ty)(t, line));
    }

    /// The types of `f`'s signature, clauses and body.
    fn function(&mut self, f: &mut Function) {
        for p in &mut f.params {
            self.walk(&mut p.ty, p.line);
            if let Some(c) = &mut p.clause {
                sites_expr(c, &mut HashSet::new(), self);
            }
        }
        self.walk(&mut f.ret, f.line);
        for t in f.type_bounds.types_mut() {
            self.walk(t, f.line);
        }
        if let Some(c) = &mut f.ret_clause {
            sites_expr(c, &mut HashSet::new(), self);
        }
        if let Some(b) = f.body.written_mut() {
            sites_block(b, &mut HashSet::new(), self);
        }
    }
}

impl TypeSites for Sites<'_> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &mut Stmt, _: &HashSet<String>) {
        if let Stmt::Let {
            ty: ty @ Some(_),
            clause,
            line,
            ..
        } = s
        {
            if let Some(lets) = &mut self.lets {
                lets(ty, clause, *line);
            }
            if let Some(t) = ty {
                self.walk(t, *line);
            }
            if let Some(c) = clause {
                sites_expr(c, &mut HashSet::new(), self);
            }
        }
        // A loop's invariant writes types as a clause does.
        if let Stmt::While {
            invariant: Some(c), ..
        } = s
        {
            sites_expr(c, &mut HashSet::new(), self);
        }
    }

    fn expr(&mut self, e: &mut Expr, _: &HashSet<String>) -> bool {
        if let Some(value) = &mut self.value {
            value(e);
        }
        if let Expr::Call {
            name, type_args, ..
        } = e
        {
            if let Some(args) = &mut self.args {
                args(name, type_args);
            }
        }
        let line = e.line();
        for t in e.types_mut() {
            self.walk(t, line);
        }
        true
    }
}

/// [`each_written_type`] over one function: its signature, clauses and body.
pub(crate) fn each_type_of(f: &mut Function, ty: &mut dyn FnMut(&mut Type, usize)) {
    let mut sites = Sites {
        ty,
        args: None,
        value: None,
        lets: None,
    };
    sites.function(f);
}

/// Calls `f` on every type that `b` writes, a whole type at a time.
pub(crate) fn each_type_in(b: &mut Block, f: &mut dyn FnMut(&mut Type)) {
    struct Whole<'f>(&'f mut dyn FnMut(&mut Type));
    impl TypeSites for Whole<'_> {
        const SCOPED: bool = false;
        fn stmt(&mut self, s: &mut Stmt, _: &HashSet<String>) {
            if let Stmt::Let { ty: Some(t), .. } = s {
                (self.0)(t);
            }
        }
        fn expr(&mut self, e: &mut Expr, _: &HashSet<String>) -> bool {
            e.types_mut().into_iter().for_each(|t| (self.0)(t));
            true
        }
    }
    sites_block(b, &mut HashSet::new(), &mut Whole(f));
}

/// Calls `f` on every type `program` writes, and on each part of it, outer
/// first, with the line of its site, 0 where the site has none: a
/// declaration's base, a signature, an annotation, and a call's type
/// arguments in a body or a clause.
pub(crate) fn each_written_type(program: &mut Program, f: &mut dyn FnMut(&mut Type, usize)) {
    written_sites(program, f, None, None);
}

/// [`each_written_type`], which also calls `value` on each expression and `lets`
/// on each annotated `let` ([`Sites`]).
fn written_sites<'f>(
    program: &mut Program,
    f: &'f mut dyn FnMut(&mut Type, usize),
    value: Option<&'f mut dyn FnMut(&mut Expr)>,
    lets: Option<&'f mut dyn FnMut(&mut Option<Type>, &mut Option<Rules>, usize)>,
) {
    let mut sites = Sites {
        ty: f,
        args: None,
        value,
        lets,
    };
    let walk = |t: &mut Type, line: usize, sites: &mut Sites| sites.walk(t, line);
    for d in &mut program.type_decls {
        let line = d.line;
        (d.types_mut()).for_each(|t| walk(t, line, &mut sites));
    }
    let fns = (program.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    for f in program.functions.iter_mut().chain(fns) {
        sites.function(f);
    }
    for i in &mut program.impls {
        i.types_mut().for_each(|t| walk(t, 0, &mut sites));
    }
    for g in &mut program.globals {
        let line = g.init.line();
        if let Some(t) = &mut g.ty {
            walk(t, line, &mut sites);
        }
        sites_expr(&mut g.init, &mut HashSet::new(), &mut sites);
    }
    for t in (program.protocols.iter_mut()).flat_map(|p| {
        p.methods
            .iter_mut()
            .flat_map(crate::ast::MethodSig::types_mut)
    }) {
        walk(t, 0, &mut sites);
    }
    for m in program.contracts.iter_mut().flat_map(|c| &mut c.members) {
        match &mut m.kind {
            ContractMemberKind::Value { ty, .. } => walk(ty, 0, &mut sites),
            ContractMemberKind::Fn { params, ret, .. } => {
                for t in params.iter_mut().chain(std::iter::once(ret)) {
                    walk(t, 0, &mut sites);
                }
            }
        }
    }
    for b in program.tests.iter_mut().chain(&mut program.benches) {
        sites_block(&mut b.body, &mut HashSet::new(), &mut sites);
    }
}
