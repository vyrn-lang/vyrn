//! Type checker. Checks signatures, names, operand types, `mut` assignment,
//! calls and all-paths return. For a validated type it also checks
//! each predicate, refuses a constant construction that fails it, and refuses a
//! raw base value where the validated type is expected.

use crate::ast::{NodeMap, NodeSet};
use crate::hash::{QuickMap, QuickSet};
use std::cell::RefCell;

use crate::ast::*;
use crate::consteval;
use crate::diagnostics::Diagnostic;
use crate::prelude::Role;
use crate::rules::{rule, DeclName, Hole, Rule};
use crate::types::mentions_param as type_mentions_param;
use crate::types::walk_type;
use crate::types::Decls;
use crate::types::Reach;
use crate::vector;

pub mod recheck;
use recheck::Text;

/// A checker error on a whole line (column 0): most AST nodes carry no column.
/// `cerr!(line, Rule, hole = expr, ..)` fills each hole with `expr`'s
/// `Display`; a bare `hole` reads the binding of that name.
macro_rules! cerr {
    ($line:expr; $rule:expr) => {
        $crate::diagnostics::Diagnostic::refusal($crate::checker::line_of($line), 0, "check", $rule)
    };
    ($line:expr, $rule:ident $(, $h:ident $(= $e:expr)?)* $(,)?) => {
        $crate::rules::refuse!("check", $crate::checker::line_of($line), 0, $rule $(, $h $(= $e)?)*)
    };
}

/// A checker error at a column span. `$span` is `(col, end_col)`, 1-based;
/// `(0, 0)`, from a synthesized declaration, means the whole line.
macro_rules! cerr_at {
    ($line:expr, $span:expr, $($arg:tt)*) => {{
        let (col, end_col) = $span;
        cerr!($line, $($arg)*).at(col, end_col)
    }};
}

/// `d` as the mismatch of argument `i` of `callee`, where it is the one
/// [`Checker::unify`] states with no callee to name.
fn argued(d: Diagnostic, callee: &str, i: usize) -> Diagnostic {
    match d.rule {
        Some(Rule::ArgExpected { pty, aty }) => {
            cerr!(
                d.line,
                FnValueArgType,
                name = DeclName(callee),
                arg = i + 1,
                pty,
                aty
            )
        }
        _ => d,
    }
}

/// Whether a const argument of a type in `tys` mentions a parameter `p`
/// accepts under arithmetic, where no solve reads it.
fn under_arithmetic<'t>(tys: impl Iterator<Item = &'t Type>, p: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    for t in tys {
        walk_type(t, &mut |t| {
            if let Type::App(_, args) = t {
                for n in args.iter().filter_map(Arg::norm).filter(|n| !n.is_plain()) {
                    n.each_param(&mut |q| found |= p(q));
                }
            }
        });
    }
    found
}

/// The line a `cerr!` was given, by value: a node matched by reference hands
/// out `&usize`, and this accepts both.
pub(crate) fn line_of(l: impl std::borrow::Borrow<usize>) -> usize {
    *l.borrow()
}

/// `d` narrowed to the name a call spells at column `col` of `line`, where `d`
/// states that line and no column. A callee with no spelling of its own (`@at`,
/// whose column is its `]`) and a call no source spells (`col` 0) keep the whole
/// line. A refusal of an argument on the call's line that states no column also
/// lands on the callee's name. The span measures the name the source wrote,
/// not the linked one (`grow`, not `grow__from0`).
fn spelled_at(d: Diagnostic, line: usize, col: usize, name: &str, sp: &Spellings) -> Diagnostic {
    let spelled = crate::prelude::method_surface(sp.written(name));
    match d.col == 0 && d.line == line && d.file.is_none() && col > 0 && !spelled.starts_with('@') {
        true => d.at(col, col + spelled.chars().count()),
        false => d,
    }
}

/// The refusal of a construction of the value type `d` with the type
/// arguments `written`, which `ctor::value_ctors` left: one without each
/// value argument, a value argument that is no name, or a type whose
/// constructor no signature can state.
fn value_construct(d: &TypeDecl, written: &[Arg], line: usize) -> Diagnostic {
    let name = DeclName(&d.name);
    if written.len() != d.type_params.len() {
        let params: Vec<&str> = d.type_params.iter().map(|tp| tp.name.as_str()).collect();
        let form = format!("{}<{}>(..)", d.name, params.join(", "));
        return cerr!(line, ValueConstruct, name, form);
    }
    let named = |tp: &crate::ast::TypeParam, a: &Arg| {
        !matches!(tp.kind, Kind::Value(_)) || matches!(a, Arg::Type(Type::Named(_)))
    };
    match (d.type_params.iter().zip(written)).find(|(tp, a)| !named(tp, a)) {
        Some((_, arg)) => cerr!(line, ValueArgNotName, name, arg),
        None => cerr!(line, ValueConstructKind, name),
    }
}

/// `d` on the name spelled at `col` (0 for none), where `d` has no column.
/// The editor spans the token there.
fn on_name(mut d: Diagnostic, col: usize) -> Diagnostic {
    if d.col == 0 {
        d.col = col;
    }
    d
}

/// `d` at the column of `start`, the node it refuses, when `d` has no column
/// and `start` is on its line.
fn on_start(d: Diagnostic, (line, col): (usize, usize)) -> Diagnostic {
    match d.line == line && d.file.is_none() {
        true => on_name(d, col),
        false => d,
    }
}

/// The receiver of a protocol-call sentence as the source wrote it: a name or a
/// field path, else `x`, because no other expression keeps its spelling.
fn receiver_text(e: Option<&Expr>) -> String {
    match e {
        Some(Expr::Var { name, .. }) => name.clone(),
        Some(Expr::Field { expr, field, .. }) => format!("{}.{field}", receiver_text(Some(expr))),
        _ => "x".to_string(),
    }
}

/// Whether a body is checked as generation code: its own `gen fn` marker, or a
/// whole-program generator host.
fn in_gen_of(f: &Function, host: Host) -> bool {
    f.is_gen || host.gen
}

/// The atom-stream primitives a generator host's decoders call: one starts a
/// reflected answer, two take the next atom. `vyrn-codegen` lowers them. They
/// exist only in a generator host ([`Host::gen`]), so no program can name them.
pub const GEN_REFLECT: &str = "__vyrnGenReflect";
pub const GEN_NEXT_INT: &str = "__vyrnGenNextInt";
pub const GEN_NEXT_STR: &str = "__vyrnGenNextStr";
/// Turns a reflected type's spelling, the next atom, into `Code`: the decoder
/// of a reflected `Code` field calls it.
pub const GEN_CODE: &str = "__vyrnGenCode";
/// Hands a `Code` generator's result to the host; only the engine's wrapper calls it.
pub const GEN_RESULT: &str = "__vyrnGenResult";

/// The generator-host entry points the engine appends as ordinary functions:
/// each asks the host for a value and decodes it by its static type. A
/// builtin's call site is redirected to one.
pub const GEN_ENTRY_MODULE_INTERFACE: &str = "__vyrnGenModuleInterface";
pub const GEN_ENTRY_MODULE_CODE: &str = "__vyrnGenModuleCode";
pub const GEN_ENTRY_LEX: &str = "__vyrnGenLex";
pub const GEN_ENTRY_CODE_RUNS: &str = "__vyrnGenCodeRuns";
pub const GEN_ENTRY_TEST_IMPORTS: &str = "__vyrnGenTestImports";
pub const GEN_ENTRY_VALUE_CHAINS: &str = "__vyrnGenValueChains";
pub const GEN_ENTRY_VYRN_MODULE: &str = "__vyrnGenVyrnModule";
pub const GEN_ENTRY_VYRN_TYPE: &str = "__vyrnGenVyrnType";
pub const GEN_ENTRY_TYPE_ARG: &str = "__vyrnGenTypeArg";

/// The nullary entry `contractOf(contract)` calls, one per contract.
pub fn gen_entry_contract_of(contract: &str) -> String {
    format!("__vyrnGenContractOf_{contract}")
}

/// The type a gen-host primitive returns at that arity.
fn gen_host_primitive(name: &str, argc: usize, host: Host) -> Option<Type> {
    if !host.gen {
        return None;
    }
    match (name, argc) {
        (GEN_REFLECT, 2) => Some(Type::Unit),
        (GEN_NEXT_INT, 0) => Some(Type::Int),
        (GEN_NEXT_STR, 0) => Some(Type::string()),
        (GEN_CODE, 1) => Some(Type::Named("Code".into())),
        (GEN_RESULT, 1) => Some(Type::Unit),
        _ => None,
    }
}

/// A local binding in one function body, with the type the check decided.
/// The editor indexes these for hover, definition, completion and highlight.
#[derive(Debug, Clone)]
pub struct LocalBinding {
    pub name: String,
    pub kind: LocalKind,
    /// What the check decided, else what the source declares. `None` for an
    /// unannotated `let` in a body the check did not reach.
    pub ty: Option<Type>,
    /// Whether the source writes the type: an annotated `let`, a parameter.
    pub annotated: bool,
    /// 1-based line of the name.
    pub line: usize,
    /// 1-based name column.
    pub col: usize,
    /// 1-based name end column.
    pub end_col: usize,
    /// The enclosing function's declaration line.
    pub fn_line: usize,
}

pub use crate::ast::LocalKind;

/// The root module's bindings and what each of its name occurrences names.
#[derive(Debug, Clone, Default)]
pub struct Binders {
    /// Every binding, in source order ([`local_index`]).
    pub locals: Vec<LocalBinding>,
    /// Each name occurrence a root body resolved, by its `(line, col)`: the
    /// position of the local binder it names, or `None` for a name past the
    /// locals (module state, a function, a variant). Empty unless the editor
    /// asked ([`with_uses`]).
    pub uses: Uses,
    /// The members the root's bodies name, recorded as [`Self::uses`] is.
    pub members: Members,
}

/// The members bodies name, by position.
#[derive(Debug, Clone, Default)]
pub struct Members {
    /// The type a member is read on, by the `(line, col)` of the name after
    /// the dot: `x` of `p.x`, `area` of `s.area()`. A method of a type's base
    /// is read on the base.
    pub on: QuickMap<(usize, usize), Type>,
    /// The record and the field each value of a record literal and each binder
    /// of a record pattern stands for, by where the value or the binder starts.
    pub fields: QuickMap<(usize, usize), (String, String)>,
    /// The parameter each argument name of a call names, by where the name starts.
    pub args: QuickMap<(usize, usize), Argument>,
}

/// A parameter, as the name before an argument names it.
#[derive(Debug, Clone)]
pub struct Argument {
    pub name: String,
    pub ty: Type,
    /// The module and the `(line, col)` that declare it; `None` for one no source
    /// writes, and for a protocol's.
    pub site: Option<(Option<Name>, (usize, usize))>,
}

impl Members {
    /// Adds `m`; a position's first answer stands.
    fn extend(&mut self, m: Members) {
        for (at, ty) in m.on {
            self.on.entry(at).or_insert(ty);
        }
        for (at, f) in m.fields {
            self.fields.entry(at).or_insert(f);
        }
        for (at, a) in m.args {
            self.args.entry(at).or_insert(a);
        }
    }

    /// The same members at the positions `at` gives.
    fn moved(self, at: impl Fn((usize, usize)) -> (usize, usize)) -> Members {
        Members {
            on: self.on.into_iter().map(|(k, t)| (at(k), t)).collect(),
            fields: self.fields.into_iter().map(|(k, f)| (at(k), f)).collect(),
            args: self.args.into_iter().map(|(k, a)| (at(k), a)).collect(),
        }
    }
}

/// Occurrence position to binder position ([`Binders::uses`]).
pub type Uses = QuickMap<(usize, usize), Option<(usize, usize)>>;

crate::body_scope_descent!(BinderIndex, index_block, index_stmt, index_expr);

/// The editor's local index for one function body. A binder's position is
/// the whole answer, so the scope stack is off.
struct LocalIndex<'a> {
    types: &'a QuickMap<(usize, usize), Type>,
    fn_line: usize,
    out: &'a mut Vec<LocalBinding>,
}

impl LocalIndex<'_> {
    fn row(
        &mut self,
        name: &str,
        kind: LocalKind,
        line: usize,
        col: usize,
        declared: Option<&Type>,
    ) {
        // A desugar's binder has no column; a phantom local is worse than none.
        if col == 0 {
            return;
        }
        self.out.push(LocalBinding {
            name: name.to_string(),
            kind,
            // A body the check never reached decided nothing; fall back to
            // the declared type.
            ty: self
                .types
                .get(&(line, col))
                .cloned()
                .or_else(|| declared.cloned()),
            annotated: declared.is_some(),
            line,
            col,
            end_col: col + name.chars().count(),
            fn_line: self.fn_line,
        });
    }
}

impl BinderIndex<'_> for LocalIndex<'_> {
    const SCOPED: bool = false;

    fn bind(
        &mut self,
        name: &str,
        line: usize,
        col: usize,
        kind: LocalKind,
        declared: Option<&Type>,
    ) {
        self.row(name, kind, line, col, declared);
    }
}

/// Every binding the root module's functions and impl methods make, and the
/// `value` of each refinement, in source order. `types` is what the check
/// decided, keyed by binder position.
///
/// Projection bodies and `test` blocks are skipped: `symbols::fn_lines` does
/// not scope a cursor to them.
pub(crate) fn local_index(
    program: &Program,
    types: &QuickMap<(usize, usize), Type>,
) -> Vec<LocalBinding> {
    let mut out = Vec::new();
    let methods = program.impls.iter().flat_map(|i| i.methods.iter());
    for f in program.functions.iter().chain(methods) {
        if f.module.is_some() {
            continue;
        }
        let mut v = LocalIndex {
            types,
            fn_line: f.line,
            out: &mut out,
        };
        // A short function's parameters are its full one's.
        for p in f.params.iter().filter(|_| !f.is_short()) {
            v.row(&p.name, LocalKind::Param, p.line, p.col, Some(&p.ty));
        }
        if let Some(b) = f.body.written() {
            index_block(b, &mut QuickSet::default(), &mut v);
        }
    }
    // A refinement's `value` has no binder token, so its row sits at column 0
    // of the declaration's line, as a declaration's symbol does.
    for (line, base) in refinements(program) {
        out.push(LocalBinding {
            name: "value".to_string(),
            kind: LocalKind::Param,
            ty: Some(base.clone()),
            annotated: true,
            line,
            col: 0,
            end_col: 0,
            fn_line: line,
        });
    }
    // One row per position. An impl method `parse_accum` flattened into
    // `functions` is walked twice, and a refutable `let` binds the
    // same token as its `match` arm. The stable sort keeps the arm's row,
    // pushed first, which is right: a pattern binder is never `mut`.
    out.sort_by_key(|b| (b.fn_line, b.line, b.col));
    out.dedup_by_key(|b| (b.line, b.col));
    out
}

/// The declaration line and the type of `value` of each refinement the root
/// module writes ([`TypeDecl::refined`]). A synthetic one (`User.age`) shares
/// its record's line, so it is left out.
pub(crate) fn refinements(program: &Program) -> impl Iterator<Item = (usize, &Type)> {
    (program.type_decls.iter())
        .filter(|t| t.module.is_none() && !crate::ast::is_synthetic(&t.name))
        .filter_map(|t| Some((t.line, t.refined()?)))
}

/// Whether no function may take `name`: a built-in type's, which converts
/// where it is called, or a variant `std/option` or `std/result` declares. A builtin's
/// name is free: the link renames a declaration of one apart from it.
pub fn reserved(name: &str) -> bool {
    crate::spelled::is_built_in(name) || crate::sums::of_variant(name).is_some()
}

/// The parameters a call to `f` writes: all but the caller's line
/// ([`Function::caller_line`]).
fn written_params(f: &Function) -> impl Iterator<Item = &Param> {
    f.params[..f.params.len() - usize::from(f.caller_line)].iter()
}

/// Each function's written parameter types and result, by [`DeclId::index`],
/// the parameter types of every function in one list.
struct Sigs<'a> {
    params: Vec<Type>,
    of: Vec<(std::ops::Range<usize>, &'a Type)>,
}

impl<'a> Sigs<'a> {
    fn of(functions: &'a [Function]) -> Sigs<'a> {
        let mut params = Vec::new();
        let of = (functions.iter())
            .map(|f| {
                let from = params.len();
                params.extend(written_params(f).map(|p| p.ty.clone()));
                (from..params.len(), &f.ret)
            })
            .collect();
        Sigs { params, of }
    }

    /// The parameter types and result of the function at `index`.
    fn get(&self, index: usize) -> (&[Type], &'a Type) {
        let (at, ret) = &self.of[index];
        (&self.params[at.clone()], ret)
    }
}

/// Returns the diagnostics, every `derive` site, the refused set, the root's
/// bindings and the record. The refused set holds the functions and module
/// state the diagnostics all belong to, except a body whose refusals its
/// trapped statements state ([`Recorded::trapped`]), so every other body is
/// typed; it is `None` when a refusal stands anywhere else.
///
/// Only a check says which types enter an `any P` ([`crate::any`]) and which
/// implied impls the program rests on ([`crate::implied`]), so a program with
/// one is checked again with them added.
pub fn check_accum_with_sites(program: &mut Program) -> (Appended, Binders, Recorded) {
    // One at a time, because a call sorts the cases it adds. The check below states again
    // what a case is refused for.
    for held in std::mem::take(&mut program.entered) {
        let _ = crate::any::close(program, &[held]);
    }
    loop {
        let (mut out, binders, _, derived, mut refused, made) =
            check_accum_inner(program, true, 0, None);
        let made = made.unwrap_or_default();
        // Both grow the program from one check, so it is typed once for them.
        match crate::any::close(program, &made.entered) {
            Ok(entered) => {
                let asked = out.is_empty() && crate::implied::add(program, &made.asks);
                if asked {
                    crate::ctor::derive_members(program);
                }
                if entered || asked {
                    continue;
                }
            }
            Err(why) => {
                let said = |(line, r)| Diagnostic::refusal(line, 0, "check", r);
                out.extend(why.into_iter().map(said));
                refused = None;
            }
        }
        return ((out, derived, refused), binders, made);
    }
}

/// Checks `program`, whose functions before `at` passed a check alone, typing
/// only the bodies from `at` on. Returns the diagnostics, the `derive` sites of
/// those bodies, and the refused set, as a whole check would, and the record of
/// those bodies, which [`Recorded::extend`] adds to the earlier check's.
///
/// A body is typed against the declarations alone and reads them by name, so
/// an earlier body keeps its verdict.
pub fn check_appended(
    program: &Program,
    at: usize,
    earlier: Option<&Recorded>,
) -> (Appended, Recorded) {
    let (out, _, _, derived, typed, made) = check_accum_inner(program, true, at, earlier);
    ((out, derived, typed), made.unwrap_or_default())
}

pub type Appended = (
    Vec<Diagnostic>,
    Vec<crate::gen::Site>,
    Option<QuickSet<String>>,
);

/// The growable array an array literal is where it meets no element count:
/// as a receiver, or against an unsolved constructor.
fn growable() -> &'static Type {
    static GROWABLE: std::sync::LazyLock<Type> =
        std::sync::LazyLock::new(|| Type::array(Type::Param("_".into())));
    &GROWABLE
}

/// Whether `e` is an array literal.
fn is_literal(e: &Expr) -> bool {
    matches!(e, Expr::ArrayLit { .. })
}

/// The name `e` copies, where it is `x.copy()`.
fn copied_name(e: &Expr) -> Option<&str> {
    match e {
        Expr::Call { name, args, .. } if name == "@copy" => match &args[..] {
            [Expr::Var { name, .. }] => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a `let` in `b` binds an array literal and states no type.
fn binds_literal(b: &Block) -> bool {
    b.stmts.iter().any(|s| match s {
        Stmt::Let {
            ty: None,
            clause: None,
            value,
            ..
        } => is_literal(value),
        Stmt::If {
            then_block,
            else_block,
            ..
        } => binds_literal(then_block) || else_block.as_ref().is_some_and(binds_literal),
        Stmt::While { body, .. } | Stmt::ForIn { body, .. } | Stmt::Region { body, .. } => {
            binds_literal(body)
        }
        Stmt::Expr(Expr::Match { arms, .. }, _) => (arms.iter())
            .any(|a| matches!(&a.body, crate::ast::ArmBody::Block(b) if binds_literal(b))),
        _ => false,
    })
}

/// Whether a use in `body` may grow a `let` that binds an array literal and
/// states no type ([`Checker::grow`]): one that is no index of the name, no
/// `.length` and no `for` over it, or a `[]`, which a use must fix. A body that
/// only reads its tables is typed once.
fn may_grow(body: &Block) -> bool {
    crate::body_scope_descent!(Uses, uses_block, uses_stmt, uses_expr);
    /// Each such `let`, and how many of its uses are none of the three.
    struct Lets<'a>(Vec<(&'a str, i32)>);
    impl<'a> Lets<'a> {
        fn count(&mut self, name: &str, by: i32) {
            if let Some((_, n)) = self.0.iter_mut().find(|(l, _)| *l == name) {
                *n += by;
            }
        }
        /// `e` is read for an element or its length.
        fn read(&mut self, e: &Expr) {
            if let Expr::Var { name, .. } = e {
                self.count(name, -1);
            }
        }
    }
    impl<'a> Uses<'a> for Lets<'a> {
        const SCOPED: bool = false;
        fn stmt(&mut self, s: &'a Stmt, _: &QuickSet<String>) {
            match s {
                Stmt::Let {
                    name,
                    ty: None,
                    clause: None,
                    value: Expr::ArrayLit { elems, .. },
                    ..
                } => self.0.push((name, elems.is_empty().into())),
                Stmt::Assign { name, .. } => self.count(name, 1),
                Stmt::ForIn { iter, .. } => self.read(iter),
                _ => {}
            }
        }
        fn expr(&mut self, e: &'a Expr, _: &QuickSet<String>) -> bool {
            match e {
                Expr::Var { name, .. } => self.count(name, 1),
                Expr::Field { expr, field, .. } if field == "length" => self.read(expr),
                Expr::Call { name, args, .. } if name == crate::project::AT => self.read(&args[0]),
                _ => {}
            }
            true
        }
    }
    let mut lets = Lets(Vec::new());
    uses_block(body, &mut QuickSet::default(), &mut lets);
    lets.0.iter().any(|(_, n)| *n > 0)
}

/// Whether an impl for `ty` can dispatch: a value of `ty` carries the name
/// the impl is keyed by. A validated scalar erases to its base, so it carries
/// none.
fn dispatches_on(ty: &Type, types: &QuickMap<&str, (DeclId, &TypeDecl)>) -> bool {
    match ty {
        Type::Bool => true,
        t if t.is_string() || t.is_numeric() => true,
        Type::App(Head::Intrinsic(k), _) => k.keys_impls(),
        Type::Record(fs) => crate::ast::positional(fs),
        // The two built-in sums, under either spelling.
        _ if crate::types::is_sum_alias(ty) => true,
        // A refinement type is its own type: dispatch is static, by the
        // type the checker gives the value.
        Type::Named(n) => types.get(n.as_str()).is_some_and(|(_, d)| {
            matches!(d.base, Type::Enum(_) | Type::Record(_) | Type::Union(_))
                || d.predicate.is_some()
        }),
        Type::App(Head::Decl(n), _) => matches!(
            types.get(n.as_str()).map(|(_, d)| &d.base),
            Some(Type::Enum(_) | Type::Record(_) | Type::Union(_))
        ),
        _ => false,
    }
}

/// Whether `e` is `recv.f(..)`.
fn is_dot_call(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Call {
            form: CallForm::Method,
            ..
        }
    )
}

/// Whether `e` is the `Option` case that holds nothing, which names no type.
fn is_none(e: &Expr) -> bool {
    matches!(e, Expr::Var { name, .. } if name == crate::sums::option().failure())
}

/// `f`'s `self`, where it takes one, and its other parameters.
fn self_split(f: &Function) -> (Option<&Param>, &[Param]) {
    let first = f.params.first().filter(|p| p.name == "self");
    (first, &f.params[usize::from(first.is_some())..])
}

/// The type parameter `ty` is or applies: `T`, or `F` of `F<A>`.
fn param_head(ty: &Type) -> Option<&str> {
    match ty {
        Type::Param(t) | Type::App(Head::Param(t), _) => Some(t.as_str()),
        _ => None,
    }
}

/// Whether every member of `p` tells its impls `a` and `b` for one type apart
/// by an operand ([`ImplBlock::selector`]). A member that takes the same types
/// in both would have two bodies for one call, and a projection is chosen by
/// its receiver alone. An operand that is a parameter of one impl may be any
/// type, so it differs only from the target itself.
fn told_apart(p: &ProtocolDecl, a: &ImplBlock, b: &ImplBlock) -> bool {
    let any = Some(std::borrow::Cow::Borrowed(crate::ast::ANY));
    !p.methods.is_empty()
        && p.methods.iter().all(|m| {
            let (x, y) = (a.selector(&m.name), b.selector(&m.name));
            let overlap = (x == any && y.is_some()) || (y == any && x.is_some());
            m.result_cap.is_none() && x != y && !overlap
        })
}

/// What a bound of `me` that writes `fixes` and grants `p` fixes each of `p`'s
/// associated types to: the type it writes for one of that name, else the
/// protocol's default. A type neither states is left out. A protocol the bound
/// names and one it requires share an associated type of one name, so
/// `V: AddAssign<Other = K>` grants `Add<Other = K>`.
fn fixed_by(fixes: &[(String, Arg)], p: &ProtocolDecl, me: &Type) -> QuickMap<String, Bound> {
    (p.assoc.iter())
        .filter_map(|(a, d)| {
            let written = fixes.iter().find(|(f, _)| f == a).map(|(_, t)| t.clone());
            let own = || Some(Arg::Type(crate::types::with_self(d.clone()?, me)));
            Some((a.clone(), written.or_else(own)?.into()))
        })
        .collect()
}

/// An impl head as written (`impl<T> Show for Option<T>`), for the overlap
/// diagnostic.
fn render_impl_head(imp: &crate::ast::ImplBlock) -> Hole {
    let binder = if imp.type_params.is_empty() {
        String::new()
    } else {
        let ps: Vec<String> = imp
            .type_params
            .iter()
            .map(|p| match imp.type_bounds.get(&p.name) {
                Some(bs) => {
                    let bs: Vec<String> = bs.iter().map(|b| b.to_string()).collect();
                    format!("{}: {}", p.name, bs.join(" + "))
                }
                None => p.to_string(),
            })
            .collect();
        format!("<{}>", ps.join(", "))
    };
    Hole::Parts(vec![
        Hole::Text(format!("impl{binder} {} for ", imp.protocol)),
        Hole::Type(imp.ty.clone()),
    ])
}

/// A method signature as the conformance diagnostic quotes it:
/// `fn area(modify self, Int64) -> Bool`. It prints capabilities, which must
/// agree, and no parameter names, which a `MethodSig` does not have.
fn render_method_sig(
    name: &str,
    recv: Option<(Capability, Option<Type>)>,
    params: &[Type],
    caps: &[Capability],
    ret: &Type,
) -> Hole {
    let word = |c: Capability| match c {
        Capability::Read => "",
        Capability::Modify => "modify ",
        Capability::Consume => "consume ",
    };
    let mut parts = vec![Hole::Text(format!("fn {name}("))];
    let mut sep = "";
    if let Some((cap, ty)) = recv {
        parts.push(Hole::Text(format!("{}self", word(cap))));
        if let Some(t) = ty {
            parts.push(Hole::Text(": ".to_string()));
            parts.push(Hole::Type(t));
        }
        sep = ", ";
    }
    for (i, t) in params.iter().enumerate() {
        let c = caps.get(i).copied().unwrap_or(Capability::Read);
        parts.push(Hole::Text(format!("{sep}{}", word(c))));
        parts.push(Hole::Type(t.clone()));
        sep = ", ";
    }
    parts.push(Hole::Text(") -> ".to_string()));
    parts.push(Hole::Type(ret.clone()));
    Hole::Parts(parts)
}

/// Type-checks `program` and returns every diagnostic, the root's bindings
/// by `(line, name)`, the stored-function facts, the `derive` sites, the
/// refused set and, when `recording`, the record.
///
/// Accumulation is bounded: the top-level loops over `program.functions` and
/// `program.type_decls` push-and-continue, so an error in one function or type
/// does not suppress errors in the others. Inside a single function body the
/// check is first-error per statement.
#[allow(clippy::type_complexity)]
fn check_accum_inner(
    program: &Program,
    recording: bool,
    bodies_from: usize,
    earlier: Option<&Recorded>,
) -> (
    Vec<Diagnostic>,
    Binders,
    StoredFnEffects,
    Vec<crate::gen::Site>,
    Option<QuickSet<String>>,
    Option<Recorded>,
) {
    let mut out = Vec::new();
    // The functions and module state with a refusal, and how many diagnostics
    // they gave: when that is every diagnostic, every other body is typed.
    let mut refused: QuickSet<String> = QuickSet::default();
    let mut in_bodies = 0usize;

    let mut required_asks = Vec::new();

    // 1. Collect and validate type declarations.
    let mut types: QuickMap<&str, (DeclId, &TypeDecl)> = QuickMap::default();
    for (i, t) in program.type_decls.iter().enumerate() {
        let name = DeclName(&t.name);
        // A declared type keys its impls by its name (`types::type_key`), and
        // a built-in type's name is its key: the parser reads one as the
        // built-in type wherever a type stands. The link drops
        // what the home of an ambient type (`prelude::ambient_type`) or sum
        // declares of it.
        if crate::spelled::is_built_in(&t.name) || crate::sums::homing(&t.name).is_some() {
            out.push(cerr!(t.line, RedefinesBuiltinType, name).in_file(t.module.clone()));
            continue;
        }
        if types.contains_key(t.name.as_str()) {
            // Each body is judged under each declaration
            // (`vyrn_lower::pipeline`).
            in_bodies += 1;
            out.push(cerr!(t.line, TypeDefinedTwice, name).in_file(t.module.clone()));
            continue;
        }
        types.insert(&t.name, (DeclId::nth(DeclKind::Type, i), t));
    }

    // A type with no end stops the check: whatever reads its fields would not
    // stop.
    let whole = out.len();
    for (_, t) in types.values() {
        if let Some((field, held, param)) = crate::types::grows(t, &Declared(&types)) {
            let (name, param) = (DeclName(&t.name), param.to_string());
            let rule = match field {
                Some(field) => rule!(FieldGrows, name, field, held, param),
                None => rule!(TypeGrows, name, held, param),
            };
            out.push(cerr!(t.line; rule).in_file(t.module.clone()));
        }
    }
    if out.len() > whole {
        out[whole..].sort_by_key(|d| (d.file.clone(), d.line));
        return (
            out,
            Default::default(),
            Default::default(),
            Vec::new(),
            None,
            None,
        );
    }

    // 2. Collect function signatures (forward references allowed). A call
    // writes no caller's line ([`Function::caller_line`]).
    let sigs = Sigs::of(&program.functions);
    let mut fn_decls: QuickMap<&str, DeclId> = QuickMap::default();
    for (i, f) in program.functions.iter().enumerate() {
        let name = &f.name;
        // A refused declaration still leaves every other body to the typed
        // judgment: a name declared twice is judged under each declaration
        // (`vyrn_lower::pipeline`), and any other refused name leaves with
        // the bodies that name it.
        // An extern keeps its spelling, which a builtin or an intrinsic answers to.
        let builtin = || {
            f.is_extern
                && (crate::prelude::builtin(name).is_some()
                    || program.intrinsics().iter().any(|i| i.name == *name))
        };
        let rule = if reserved(name) || builtin() {
            rule!(ReservedName, name)
        } else if fn_decls.contains_key(name.as_str()) {
            rule!(FunctionDefinedTwice, name = DeclName(name))
        } else if types.contains_key(name.as_str()) {
            rule!(FunctionIsType, name = DeclName(name))
        } else {
            fn_decls.insert(name, DeclId::nth(DeclKind::Fn, i));
            continue;
        };
        if !fn_decls.contains_key(name.as_str()) {
            refused.insert(name.to_string());
        }
        in_bodies += 1;
        let (col, end_col) = f.name_span(&program.spellings);
        out.push(
            cerr!(f.line; rule)
                .at(col, end_col)
                .in_file(f.module.clone()),
        );
    }
    // What a clause says of its function names no value of a call.
    for f in &program.functions {
        let Some(of) = crate::ast::claimed(&f.name) else {
            continue;
        };
        let full = program.functions.iter().find(|g| g.name == *of);
        let value =
            |n: &str| n == "value" || full.is_some_and(|g| g.params.iter().any(|p| p.name == *n));
        let mut met = None;
        if let Some(b) = f.body.written() {
            crate::ast::each_expr(b, &mut |e| {
                if let Expr::Var { name, line, .. } = e {
                    met = met
                        .take()
                        .or_else(|| value(name).then(|| (name.clone(), *line)));
                }
                met.is_none()
            });
        }
        if let Some((value, line)) = met {
            let rule = rule!(ClaimOfValue, name = DeclName(of), value);
            out.push(cerr!(line; rule).in_file(f.module.clone()));
        }
    }
    // A type's own functions live in the module that declares it, and a
    // method takes no field's name.
    let mut away: QuickSet<(&Option<Name>, String)> = QuickSet::default();
    // The constructor of a field's own rule, `where$pListen.port`, in a program checked
    // before: no type owns it.
    let functions = (program.functions.iter())
        .filter(|f| !f.name.starts_with(crate::ctor::PREFIX) && !f.is_short())
        .filter_map(|f| {
            let (ty, name) = crate::ast::owner_of(program.spellings.written(&f.name))?;
            Some((f, std::borrow::Cow::from(ty), name, None))
        });
    let places = (program.impls.iter().filter(|i| i.is_own())).flat_map(|i| {
        let key = crate::types::type_key(&i.ty);
        let ty = key.map(|k| program.spellings.written(&k).to_string());
        (i.places.iter())
            .filter_map(move |f| Some((f, ty.clone()?.into(), f.name.as_str(), Some(i))))
    });
    let mut placed: QuickSet<(&Option<Name>, String)> = QuickSet::default();
    for (f, ty, name, place) in functions.chain(places) {
        let ty = &*ty;
        // Two modules may each declare a type written `ty`: the function's own
        // module's wins, then the first declared, never the hash map's order. A type of
        // the prelude, on no line of a source, has the home std gives it, and there a
        // program's own type of that name is not meant.
        let spec = (crate::prelude::TYPE_HOMES.iter()).find(|(t, _)| *t == ty);
        let linked = program.homes.get(ty).map(String::as_str);
        let at_home = linked.is_some() && linked == f.module.as_deref();
        let decl = (types.values())
            .filter(|(_, d)| d.line != 0 && program.spellings.written(&d.name) == ty)
            .filter(|(_, d)| !at_home || d.module == f.module)
            .min_by_key(|(id, d)| (d.module != f.module, id.index));
        let home = match decl {
            Some((_, d)) => d.module.as_ref().map(Name::to_string),
            None => linked.or_else(|| Some(spec?.1)).map(str::to_string),
        };
        let field =
            |d: &TypeDecl| matches!(&d.base, Type::Record(fs) if fs.iter().any(|x| x.name == name));
        let known = decl.is_some() || spec.is_some();
        let root = Some(program.spellings.root.as_str());
        let rule = if !known || home.as_deref().or(root) != f.module.as_deref().or(root) {
            if !away.insert((&f.module, ty.to_string())) {
                continue;
            }
            match known {
                true => {
                    let module = home.unwrap_or_else(|| program.spellings.root.clone());
                    rule!(OwnedAwayFromType, ty, module)
                }
                false => rule!(UnknownType, n = ty),
            }
        } else if decl.is_some_and(|(_, d)| field(d)) {
            rule!(OwnedNamesField, ty, name)
        } else if let Some(imp) = place {
            let owned = crate::ast::owned_name(ty, name);
            let same =
                |g: &&Function| g.module == f.module && program.spellings.written(&g.name) == owned;
            if let Some(protocol) = crate::prelude::projecting(name) {
                rule!(OwnProjectionOfProtocol, ty, name, protocol)
            } else if imp.holds_parts() && !crate::project::is_part(f) {
                rule!(PartShape, name)
            } else if f.params.iter().any(|p| p.default.is_some()) {
                rule!(ParamDefault)
            } else if program.functions.iter().any(|g| same(&g))
                || !placed.insert((&f.module, owned.clone()))
            {
                rule!(FunctionDefinedTwice, name = DeclName(&owned))
            } else {
                continue;
            }
        } else {
            continue;
        };
        let (col, end_col) = f.name_span(&program.spellings);
        out.push(
            cerr!(f.line; rule)
                .at(col, end_col)
                .in_file(f.module.clone()),
        );
    }
    let all_bounds: QuickMap<&str, &crate::ast::Bounds> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), &f.type_bounds))
        .collect();
    let protocol_methods = ProtocolMethods::new(&program.protocols);
    // Projection names protocols declare, for refusing one on a bounded
    // receiver: a projection inlines, and a type variable has no body.
    let protocol_places: crate::hash::QuickSet<String> = program
        .protocols
        .iter()
        .flat_map(|p| p.methods.iter())
        .filter(|m| m.result_cap.is_some())
        .map(|m| m.name.clone())
        .collect();
    // The declaration an impl of `name` conforms to: the program's own, or
    // the prelude's it does not replace, parsed here on its first ask.
    let protocol_decl = |name: &str| {
        (program.protocols.iter().rev().find(|p| p.name == name)).or_else(|| {
            crate::prelude::protocol_named(&program.protocols, name).map(crate::prelude::protocol)
        })
    };
    for imp in program.impls.iter().filter(|i| !i.is_own()) {
        let mark = out.len();
        let decl = protocol_decl(&imp.protocol);
        // `x.length` names one thing: the impl's member or the field.
        let length = crate::prelude::Role::Length;
        let has_field = |name: &str| match types.get(name).map(|(_, d)| &d.base) {
            Some(Type::Record(fs)) => fs.iter().any(|f| f.name == length.member(0)),
            _ => false,
        };
        if imp.protocol == length.name()
            && crate::prelude::protocol_named(&program.protocols, length.name()).is_some()
            && crate::types::type_key(&imp.ty).is_some_and(|k| has_field(&k))
        {
            out.push(cerr_at!(
                imp.line,
                imp.head_span(),
                LengthFieldAndImpl,
                ty = imp.ty
            ));
        }
        // The impl binds exactly the associated types the protocol declares,
        // each by `type A = ..` or by a member whose declaration names it; the
        // parser has substituted the written ones into the methods already.
        if let Some(p) = decl {
            let declared = &p.assoc;
            for (name, _) in declared.iter().filter(|(_, d)| d.is_none()) {
                let names = |t: &Type| crate::types::names_param(t, name);
                let by_member =
                    (p.methods.iter()).any(|m| names(&m.ret) || m.params.iter().any(names));
                if !imp.assoc.iter().any(|(a, _)| a == name) && !by_member {
                    out.push(cerr_at!(
                        imp.line,
                        imp.head_span(),
                        ImplMissesAssociatedType,
                        protocol = imp.protocol,
                        ty = imp.ty,
                        name
                    ));
                }
            }
            for (name, to) in &imp.assoc {
                if let Err(r) = crate::types::assoc_takes(p, name, to) {
                    out.push(cerr!(imp.line; r));
                }
            }
            let bound = |n: &String| imp.consts.iter().any(|(c, ..)| c == n);
            for (name, _) in p.consts.iter().filter(|(n, _)| !bound(n)) {
                let (protocol, ty) = (&imp.protocol, &imp.ty);
                let at = imp.head_span();
                out.push(cerr_at!(
                    imp.line,
                    at,
                    AssocConstMissing,
                    protocol,
                    ty,
                    name
                ));
            }
            for (name, ty, e) in &imp.consts {
                let declared = p.consts.iter().find(|(c, _)| c == name);
                if let Some((_, want)) = declared.filter(|(_, want)| want != ty) {
                    let protocol = &imp.protocol;
                    out.push(cerr!(
                        imp.line,
                        AssocConstType,
                        protocol,
                        name,
                        want,
                        got = ty
                    ));
                } else if let Err(r) = crate::types::assoc_value(name, ty, e) {
                    out.push(cerr!(imp.line; r));
                }
                if declared.is_none() {
                    let (protocol, ty) = (&imp.protocol, &imp.ty);
                    let at = imp.head_span();
                    out.push(cerr_at!(
                        imp.line,
                        at,
                        ImplBindsUndeclaredConst,
                        protocol,
                        ty,
                        name
                    ));
                }
            }
            for (name, _) in &imp.assoc {
                if !declared.iter().any(|(a, _)| a == name) {
                    out.push(cerr_at!(
                        imp.line,
                        imp.head_span(),
                        ImplBindsUndeclaredType,
                        protocol = imp.protocol,
                        ty = imp.ty,
                        name
                    ));
                }
            }
        }
        // Every method the protocol declares, against what the impl provides.
        // A bounded generic types `x.area()` from the protocol's signature, so
        // the impl must agree with it.
        if let Some(p) = decl {
            // A constructor protocol's impl names its constructor with one
            // hole, `impl Mappable for Option<_>`; its members' `Self<..>`
            // applies it.
            let ctor = match p.is_ctor() {
                false => None,
                true => match (Ctor::of_head(&imp.ty), crate::types::holes(&imp.ty)) {
                    (Some(c), 1) => Some(c),
                    (_, holes) => {
                        let (protocol, ty) = (&imp.protocol, &imp.ty);
                        let at = imp.head_span();
                        out.push(match (holes, ty) {
                            (0, Type::Named(_)) => {
                                cerr_at!(imp.line, at, CtorBareImpl, protocol, ty)
                            }
                            _ => cerr_at!(imp.line, at, CtorImplHoles, protocol, ty),
                        });
                        None
                    }
                },
            };
            // Every position naming an associated type is held to what the
            // impl fixes it to.
            let fixed = crate::types::assoc_of(p, imp);
            let refused_ctor = p.is_ctor() && ctor.is_none();
            for sig in p.methods.iter().filter(|_| !refused_ctor) {
                let own = if sig.result_cap.is_some() {
                    &imp.places
                } else {
                    &imp.methods
                };
                let provided = own.iter().find(|m| m.name == sig.name);
                let want = || {
                    let recv = sig.recv.as_ref().map(|r| (r.cap, r.ty.clone()));
                    render_method_sig(&sig.name, recv, &sig.params, &sig.param_caps, &sig.ret)
                };
                // The member as the impl's `f` must state it: `Self<..>`
                // applies the impl's constructor, and the member's own type
                // parameters are `f`'s, in order. The receiver's type is the
                // impl's head where the protocol writes a bare `self`.
                let bound = |f: &crate::ast::Function| {
                    // `B.SIZE` trails as a constant of its own ([`crate::ctor`]).
                    let own: Vec<&TypeParam> = (f.type_params.iter().skip(imp.type_params.len()))
                        .filter(|tp| !tp.name.contains('.'))
                        .collect();
                    let mut subst = std::borrow::Cow::Borrowed(&fixed);
                    for (w, g) in sig.type_params.iter().zip(&own) {
                        subst.to_mut().insert(w.name.clone(), g.bound());
                    }
                    if let Some(c) = &ctor {
                        (subst.to_mut()).insert(SELF.to_string(), Bound::Ctor(c.clone()));
                    }
                    let sub = |t: &Type| {
                        crate::types::with_self(crate::types::substitute(t, &*subst), &imp.ty)
                    };
                    let recv = (sig.recv.as_ref()).map(|r| (r.cap, r.ty.as_ref().map(sub)));
                    let params: Vec<Type> = sig.params.iter().map(sub).collect();
                    (
                        own.len() == sig.type_params.len(),
                        recv,
                        params,
                        sub(&sig.ret),
                    )
                };
                // Whether a provided method or projection agrees with the
                // declaration. A bare `self`'s type is the impl's head and is
                // skipped; its capability is compared, or a `modify self` impl
                // would mutate through a `self` borrow.
                let agrees = |f: &crate::ast::Function| {
                    let (arity, recv, params, ret) = bound(f);
                    let (own, got) = self_split(f);
                    let recv_agrees = match (recv, own) {
                        (Some((_, Some(w))), Some(g)) => w == g.ty,
                        (Some((_, None)), Some(_)) | (None, None) => true,
                        _ => false,
                    };
                    arity
                        && recv_agrees
                        && got.len() == params.len()
                        && ret == f.ret
                        && std::iter::zip(got, &params).all(|(g, w)| *w == g.ty)
                };
                // A generic body is judged per instance, so an impl may demand
                // less than its protocol. A projection's receiver capability is
                // its result's, and the drop's call of `release` hands `self`
                // over, so those two match exactly.
                let exact = sig.result_cap.is_some() || imp.protocol == Role::Owned.name();
                let demands_more = |f: &crate::ast::Function| {
                    let got = f.params.iter().map(|p| p.capability);
                    std::iter::zip(got, sig.caps()).any(|(g, w)| if exact { g != w } else { g > w })
                };
                // How a disagreeing member reads, and the declaration as this
                // impl binds it: a position naming an associated type reads
                // the impl's type there.
                let rendered = |f: &crate::ast::Function| {
                    let (own, rest) = self_split(f);
                    let got: Vec<Type> = rest.iter().map(|p| p.ty.clone()).collect();
                    let got_caps: Vec<Capability> = rest.iter().map(|p| p.capability).collect();
                    let (_, recv, params, ret) = bound(f);
                    let want = render_method_sig(&sig.name, recv, &params, &sig.param_caps, &ret);
                    let own = own.map(|p| (p.capability, ctor.as_ref().map(|_| p.ty.clone())));
                    (
                        render_method_sig(&f.name, own, &got, &got_caps, &f.ret),
                        want,
                    )
                };
                if sig.result_cap.is_some() {
                    let Some(f) = provided else {
                        out.push(cerr_at!(
                            imp.line,
                            imp.head_span(),
                            ImplMissesProjection,
                            protocol = imp.protocol,
                            ty = imp.ty,
                            want = want()
                        ));
                        continue;
                    };
                    if !agrees(f) || demands_more(f) {
                        let (got, want) = rendered(f);
                        out.push(cerr_at!(
                            f.line,
                            f.name_span(&program.spellings),
                            ProjectionMismatchesProtocol,
                            name = f.name,
                            protocol = imp.protocol,
                            want,
                            got
                        ));
                    }
                    continue;
                }
                let Some(f) = provided else {
                    let decls = crate::types::decl_map(program);
                    if let Some(Err(why)) = crate::ctor::forwarded(program, imp, p, &decls) {
                        let (protocol, ty) = (&imp.protocol, &imp.ty);
                        let at = imp.head_span();
                        out.push(cerr_at!(imp.line, at, UnionNotForwarded, protocol, ty, why));
                        break;
                    }
                    out.push(cerr_at!(
                        imp.line,
                        imp.head_span(),
                        ImplMissesMethod,
                        protocol = imp.protocol,
                        ty = imp.ty,
                        want = want()
                    ));
                    continue;
                };
                if !agrees(f) || (exact && demands_more(f)) {
                    let (got, want) = rendered(f);
                    out.push(cerr_at!(
                        f.line,
                        f.name_span(&program.spellings),
                        MethodMismatchesProtocol,
                        head = render_impl_head(imp),
                        protocol = imp.protocol,
                        want,
                        got
                    ));
                } else if demands_more(f) {
                    out.push(cerr_at!(
                        f.line,
                        f.name_span(&program.spellings),
                        ImplDemandsMore,
                        head = render_impl_head(imp),
                        protocol = imp.protocol,
                        member = f.name
                    ));
                }
                if !sig.effects.is_empty() {
                    let most = crate::effects::clause(&sig.effects);
                    let more = crate::effects::clause(&f.effects).minus(most);
                    if !more.is_pure() {
                        out.push(cerr_at!(
                            f.line,
                            f.name_span(&program.spellings),
                            ImplStatesMore,
                            head = render_impl_head(imp),
                            protocol = imp.protocol,
                            member = sig.name,
                            more = more.quoted()
                        ));
                    }
                }
                let (_, own) = self_split(f);
                for (p, most) in own.iter().zip(&sig.param_effects) {
                    let promised = most.as_deref().map(crate::effects::clause);
                    let Some(admits) = p.most() else { continue };
                    let less = promised.map(|m| m.minus(admits));
                    if less.is_some_and(crate::effects::Effects::is_pure) {
                        continue;
                    }
                    let less = less.map_or_else(|| "every effect".into(), |l| l.quoted());
                    out.push(cerr_at!(
                        f.line,
                        f.name_span(&program.spellings),
                        ImplAdmitsLess,
                        head = render_impl_head(imp),
                        protocol = imp.protocol,
                        member = sig.name,
                        param = p.name,
                        less
                    ));
                }
            }
            // A method the protocol does not declare is unreachable: dispatch
            // keys on the protocol's names (`Checker::call`). Often a typo.
            for m in &imp.methods {
                if p.methods.iter().any(|sig| sig.name == m.name) {
                    continue;
                }
                // Ties go to declaration order.
                let near = p
                    .methods
                    .iter()
                    .map(|sig| {
                        (
                            crate::contracts::edit_distance(&m.name, &sig.name),
                            &sig.name,
                        )
                    })
                    .filter(|(d, _)| *d <= crate::contracts::NEAR_THRESHOLD)
                    .min_by_key(|(d, _)| *d)
                    .map(|(_, n)| n);
                let fix = match near {
                    Some(n) => format!("did you mean `{n}`?"),
                    // `x.m(..)` falls through to a free function named `m`.
                    None => format!(
                        "Vyrn has no inherent methods, so a helper is a plain \
                         `fn {}(x: {}, ..)` at the top level \u{2014} `x.{}(..)` calls that",
                        m.name, imp.ty, m.name
                    ),
                };
                let (own, rest) = self_split(m);
                let got: Vec<Type> = rest.iter().map(|p| p.ty.clone()).collect();
                let got_caps: Vec<Capability> = rest.iter().map(|p| p.capability).collect();
                let recv = own.map(|p| (p.capability, None));
                out.push(cerr_at!(
                    m.line,
                    m.name_span(&program.spellings),
                    ImplMethodUndeclared,
                    head = render_impl_head(imp),
                    sig = render_method_sig(&m.name, recv, &got, &got_caps, &m.ret),
                    protocol = imp.protocol,
                    fix
                ));
            }
        } else {
            out.push(cerr_at!(
                imp.line,
                imp.head_span(),
                ImplUnknownProtocol,
                protocol = imp.protocol,
                ty = imp.ty
            ));
        }

        // Rendering calls `toString` whatever declares `Show`, so a program that
        // replaces the prelude's declaration must still return a String.
        if imp.protocol == Role::Show.name()
            && program.protocols.iter().any(|p| p.name == imp.protocol)
        {
            for m in &imp.methods {
                if m.name == Role::Show.member(0) && !m.ret.is_string() {
                    out.push(cerr_at!(
                        m.line,
                        m.name_span(&program.spellings),
                        ShowReturnsString,
                        ret = m.ret
                    ));
                }
            }
        }
        // Each protocol the implemented one requires has an impl for the same
        // type: a bound grants what the protocol requires (`prelude::grants`).
        if let Some(key) = crate::types::type_key(&imp.ty) {
            let requires = match program.protocols.iter().find(|p| p.name == imp.protocol) {
                Some(p) => p.requires.iter().map(String::as_str).collect(),
                None => (crate::prelude::PROTOCOLS.iter())
                    .find(|p| p.name == imp.protocol)
                    .map_or(Vec::new(), |p| p.requires.to_vec()),
            };
            let bound = |t: &str, p: &str| {
                (imp.type_bounds.get(t).into_iter().flatten())
                    .any(|b| crate::prelude::grants(&program.protocols, &b.protocol, p))
            };
            let implied = crate::implied::Implied {
                decls: &Declared(&types),
                impls: &program.impls,
                protocols: &program.protocols,
                bound: &bound,
            };
            let proves = (program.protocols.iter())
                .any(|p| p.name == imp.protocol && !p.theorems.is_empty());
            for required in requires {
                let mut asks = Vec::new();
                let held = program.impls.get(required, &key).is_some()
                    || implied.holds(required, &imp.ty, &imp.module, &mut asks);
                if held {
                    // A proof reads the members of what its protocol requires.
                    if proves {
                        required_asks.extend(asks);
                    }
                } else {
                    out.push(cerr_at!(
                        imp.line,
                        imp.head_span(),
                        ImplLacksRequired,
                        head = render_impl_head(imp),
                        protocol = imp.protocol,
                        required,
                        ty = imp.ty
                    ));
                }
            }
        }
        // An impl proves each theorem its protocol states, and only those.
        let stated = program.protocols.iter().find(|p| p.name == imp.protocol);
        let stated = stated.map_or(&[][..], |p| &p.theorems[..]);
        for t in stated {
            let theorem = program.spellings.written(t.name.as_str());
            if !imp.proofs.iter().any(|p| p.name == theorem) {
                out.push(cerr_at!(
                    imp.line,
                    imp.head_span(),
                    ImplLacksTheorem,
                    head = render_impl_head(imp),
                    protocol = imp.protocol,
                    theorem
                ));
            }
        }
        for p in &imp.proofs {
            let known =
                |t: &&crate::ast::Theorem| program.spellings.written(t.name.as_str()) == p.name;
            if !stated.iter().any(|t| known(&t)) {
                out.push(cerr_at!(
                    p.line,
                    (p.col, p.col + p.name.len()),
                    ImplProvesUnstated,
                    protocol = imp.protocol,
                    theorem = p.name
                ));
            }
        }
        let tuple = matches!(imp.ty, Type::Record(_));
        // `impl P for Option` leaves the type's argument out.
        let bare = match &imp.ty {
            Type::Named(n) => crate::spelled::misapplied(n, &[]),
            _ => None,
        };
        match crate::types::type_key(&imp.ty) {
            Some(key) if dispatches_on(&imp.ty, &types) && (imp.implied || !tuple) => {
                // A second impl for one (protocol, type constructor) key is
                // refused at its declaration, naming the first. Not "overlaps":
                // `Option<Int64>` and `Option<String>` are disjoint, but
                // dispatch keys on the constructor (`types::type_key`), and
                // on the operand's where the protocol lets it differ.
                let first = (program.impls.all(&imp.protocol, &key))
                    .take_while(|f| !std::ptr::eq(*f, imp))
                    .find(|f| !decl.is_some_and(|p| told_apart(p, f, imp)));
                if let Some(first) = first {
                    let open = [first, imp].into_iter().find(|i| i.ty.open_int().is_some());
                    let whole = match open {
                        Some(sizes) => render_impl_head(sizes),
                        None => Hole::Parts(vec![
                            Hole::Text(format!("impl<T> {} for ", imp.protocol)),
                            Hole::Decl(key.to_string()),
                            Hole::Text("<T>".into()),
                        ]),
                    };
                    out.push(cerr_at!(
                        imp.line,
                        imp.head_span(),
                        ImplHeadCollides,
                        head = render_impl_head(imp),
                        prev = render_impl_head(first),
                        prev_line = first.line,
                        whole = whole,
                        protocol = imp.protocol
                    ));
                }
            }
            // An impl that only proves theorems dispatches nothing, so any
            // type the logic reads takes one: `impl LawfulEq for UInt8`.
            _ if imp.methods.is_empty() && imp.places.is_empty() && !imp.proofs.is_empty() => {}
            _ if bare.is_some() => {
                let (col, end_col) = imp.head_span();
                out.extend(bare.map(|rule| cerr!(imp.line; rule).at(col, end_col)));
            }
            _ => {
                let named_scalar = match &imp.ty {
                    Type::Named(n) | Type::App(Head::Decl(n), _) => types
                        .get(n.as_str())
                        .map(|(_, d)| &d.base)
                        .filter(|b| !matches!(b, Type::Enum(_) | Type::Record(_))),
                    _ => None,
                };
                let why = if let Some(base) = named_scalar {
                    format!(
                        "`{}` erases to `{base}` at run time, so a value of it carries no name \
                         to dispatch on; implement `{}` for `{base}`, or give `{}` a record type",
                        imp.ty, imp.protocol, imp.ty
                    )
                } else if tuple {
                    format!(
                        "a tuple has the impls its parts give it; name it, `type Pair = {}`, \
                         and implement `{}` for that",
                        imp.ty, imp.protocol
                    )
                } else {
                    "implement protocols for a number, `Bool`, `String`, a record, a union, `Option` \
                     or `Result`"
                        .to_string()
                };
                out.push(cerr_at!(
                    imp.line,
                    imp.head_span(),
                    ImplUnsupported,
                    protocol = imp.protocol,
                    ty = imp.ty,
                    why
                ))
            }
        }
        // A refused impl refuses every method it provides or its protocol
        // declares, under the impl's key.
        for d in &mut out[mark..] {
            d.file = imp.module.as_ref().map(Name::to_string);
        }
        if out.len() > mark {
            in_bodies += out.len() - mark;
            let declared = protocol_decl(&imp.protocol)
                .into_iter()
                .flat_map(|p| p.methods.iter().map(|m| m.name.as_str()));
            for m in imp.methods.iter().map(|m| m.name.as_str()).chain(declared) {
                refused.extend(imp.member(m));
            }
        }
    }

    // Neither an `extern` nor a `gen fn` may become a stored function value.
    let extern_fns: crate::hash::QuickSet<String> = program
        .functions
        .iter()
        .filter(|f| f.is_extern)
        .map(|f| f.name.to_string())
        .collect();
    let gen_fns: crate::hash::QuickSet<String> = program
        .functions
        .iter()
        .filter(|f| f.is_gen)
        .map(|f| f.name.to_string())
        .collect();

    // Contracts are comptime-only: the checker validates their
    // member types and types `contractOf(Name)`.
    let contracts: QuickMap<String, ContractDecl> = program
        .contracts
        .iter()
        .map(|c| (c.name.clone(), c.clone()))
        .collect();

    let cx = Cx {
        host: program.host,
        functions: &program.functions,
        intrinsics: program.intrinsics(),
        fn_decls: &fn_decls,
        sigs: &sigs,
        types: &types,
        joined: (types.values())
            .filter(|(_, d)| matches!(d.base, Type::Union(_)))
            .map(|(_, d)| (d.name.as_str(), Default::default()))
            .collect(),
        contracts: &contracts,
        all_bounds: &all_bounds,
        param_orders: &program.param_orders,
        protocol_methods: &protocol_methods,
        protocols: &program.protocols,
        spellings: &program.spellings,
        protocol_places: &protocol_places,
        impls: &program.impls,
        part_names: (program.impls.iter())
            .filter(|i| i.holds_parts())
            .flat_map(|i| i.places.iter().map(|f| f.name.as_str()))
            .collect(),
        expansions: &program.expansions,
        extern_fns: &extern_fns,
        gen_fns: &gen_fns,
        islands: &program.islands[..],
        orders: &program.orders,
        homes: &program.homes,
        owned: Owned::of(&program.functions, &program.spellings),
        record_reads: recording && program.session.get().is_some(),
        record_uses: USES.with(|u| u.get()),
    };
    let mut checker = Checker::new(&cx, recording);
    checker.recheck = (program.session.get())
        .filter(|_| recording)
        .map(|s| recheck::Session::open(program, s));

    // 2b. Module state, in declaration order. A failed global still binds, as
    //     `Err`, so bodies that read it do not cascade "unknown variable".
    in_bodies += checker.check_globals(program, &mut out, &mut refused);

    // 3. Validate each type decl (base kind, referenced-type existence, predicate).
    for (i, t) in (0..).zip(&program.type_decls) {
        checker.reading(SourceBody::TypeDecl(i));
        if let Err(s) = checker.unit(|| checker.check_type_decl(t)) {
            out.extend(s);
        }
        for a in t.annotations.iter().filter(|a| a.generator.is_none()) {
            if let Err(s) =
                checker.unit(|| checker.check_annotation(Annotated::Type(t), a, program))
            {
                out.extend(s.map(|d| d.in_file(t.module.clone())));
            }
        }
    }
    checker.reader.set(None);
    for f in &program.functions {
        for a in &f.annotations {
            if let Err(s) = checker.unit(|| checker.check_annotation(Annotated::Fn(f), a, program))
            {
                out.extend(s.map(|d| d.in_file(f.module.clone())));
            }
        }
    }

    // 3b. Validate each contract decl: member types exist, defaults match.
    for c in &program.contracts {
        for s in checker.check_contract_decl(c) {
            out.push(s.in_file(c.module.clone()));
        }
    }

    // 3c. Validate each protocol decl at its own line: its method signatures
    //     name types that exist.
    for p in &program.protocols {
        for s in checker.check_protocol_decl(p) {
            out.push(s.in_file(p.module.clone()));
        }
    }

    // 4. `main`, a whole-program error at line 0. A library (any export), a
    // file with tests or benches, and a server need
    // none.
    let sig = |name: &str| fn_decls.get(name).map(|d| sigs.get(d.index()));
    let is_library = program.functions.iter().map(|f| f.exported).any(|e| e)
        || program.type_decls.iter().any(|t| t.exported)
        || program.protocols.iter().any(|p| p.exported)
        || program.contracts.iter().any(|c| c.exported)
        || !program.tests.is_empty()
        || !program.benches.is_empty()
        || !program.theorems.is_empty()
        || program.functions.iter().any(Function::is_served);
    match sig("main") {
        None if !is_library => out.push(cerr!(0, NoMain)),
        None => {}
        Some(main) if !main.0.is_empty() || *main.1 != Type::Int => {
            out.push(cerr!(0, MainSignature))
        }
        _ => {}
    }

    // 5. Check functions, each independently, on every thread. A body reads
    //    another only through `sigs`, so none waits for another. A worker
    //    types into a checker of its own, and the merge takes each body's
    //    diagnostics and record in source order, as one thread would.
    let typing = crate::prof::phase("check: bodies");
    let bodies: Vec<(u32, &Function)> = (0..).zip(&program.functions).skip(bodies_from).collect();
    let replayed: Vec<Option<Typed>> = (bodies.iter())
        .map(|&(i, f)| checker.replayed(SourceBody::Fn(i), Text::Fn(f)))
        .collect();
    let fresh: Vec<(u32, &Function)> = (bodies.iter().zip(&replayed))
        .filter(|(_, r)| r.is_none())
        .map(|(b, _)| *b)
        .collect();
    let globals = checker.globals.borrow().clone();
    let typed = crate::par::in_parallel(
        &fresh,
        |(_, f)| weight(f),
        || {
            let c = Checker::new(&cx, recording);
            *c.globals.borrow_mut() = globals.clone();
            c
        },
        |c, &(i, f)| c.signature_and_body(SourceBody::Fn(i), f),
    );
    // One allocation for the types the bodies add, not one per doubling.
    if let Some(r) = &mut checker.acc.borrow_mut().record {
        let all = typed.iter().chain(replayed.iter().flatten());
        let n = (all.filter_map(|t| t.record.as_ref())).map(|p| p.node_types.len());
        r.node_types.reserve(n.sum());
    }
    let mut typed = typed.into_iter();
    for (&(i, f), r) in bodies.iter().zip(replayed) {
        let t = r.unwrap_or_else(|| {
            let mut t = typed.next().expect("one typed body per body not replayed");
            checker.store(SourceBody::Fn(i), Text::Fn(f), &mut t);
            t
        });
        // A body whose refusals its trapped statements state is still typed.
        if !t.diags.is_empty() && t.trapped.is_empty() {
            refused.insert(f.name.to_string());
        }
        in_bodies += t.diags.len();
        out.extend(checker.absorb(t));
    }
    drop(typing);

    // 6. Projection, test and bench bodies. A test or bench is a Unit body
    //    under an unspellable name (`test@<index>`), absent from `fn_decls`, so no
    //    code can call it.
    if bodies_from == 0 {
        check_places(&checker, program, &mut out);
        let (tests, benches) = (&program.tests, &program.benches);
        let (in_test, in_bench) = (&checker.in_test, &checker.in_bench);
        let before = out.len();
        check_named_blocks(&checker, tests, "test", in_test, SourceBody::Test, &mut out);
        check_named_blocks(
            &checker,
            benches,
            "bench",
            in_bench,
            SourceBody::Bench,
            &mut out,
        );
        in_bodies += out.len() - before;
        checker.reader.set(None);
    }

    let mut acc = checker.acc.take();
    let mut effects = std::mem::take(&mut acc.stored);

    // 7. Comptime purity of every `gen fn` and its callees, after
    //    the body checks so a generator's type errors come first.
    let dispatched = (earlier.iter()).flat_map(|r| &r.stored.dispatched);
    let dispatched = dispatched.chain(&effects.dispatched);
    let owned = earlier.into_iter().chain(&acc.record).map(|r| &r.owned);
    let owned: Vec<_> = owned.collect();
    check_comptime_purity(
        program,
        &effects.through,
        dispatched.clone(),
        Vec::clone(&owned),
        &mut out,
    );
    if !effects.lent.is_empty() {
        let globals = checker.globals.borrow();
        let keeps = |n: &str| {
            let held = globals.get(n);
            held.is_none_or(|(_, b)| checker.contains_heap(&b.ty))
        };
        check_lent(program, &effects, dispatched, owned, keeps, &mut out);
    }
    for d in &mut out {
        d.name_union(&program.type_decls);
        d.speak(&program.spellings);
    }

    // The outputs name each type parameter as written, not as one solve
    // renamed it ([`Checker::rename_apart`]). The record keeps the renamed
    // names ([`Recorded::node_substs`]).
    let written = |t: &mut Type| {
        if let Some(w) = crate::types::written_params(t) {
            *t = w;
        }
    };
    // Hover shows a union; the passes after this one see its base.
    let lowered = |t: &mut Type| {
        written(t);
        crate::types::decay_unions(t, &checker);
    };
    for s in effects.sources.iter_mut().chain(&mut effects.arg_sources) {
        lowered(&mut s.sig);
    }
    acc.binders.values_mut().for_each(written);
    acc.members.on.values_mut().for_each(written);
    let mut derived = acc.derive;
    for site in &mut derived {
        lowered(&mut site.ty);
    }
    let binders = Binders {
        locals: local_index(program, &acc.binders),
        uses: acc.uses,
        members: acc.members,
    };
    let typed = (in_bodies == out.len()).then_some(refused);
    let mut seen = QuickSet::default();
    let mut reads = acc.reads;
    reads.retain(|r| seen.insert(r.clone()));
    let record = acc.record.map(|r| Recorded {
        stored: effects.clone(),
        asks: required_asks.into_iter().chain(acc.asks).collect(),
        reads,
        trapped: acc.trapped.into_iter().collect(),
        ..r
    });
    (out, binders, effects, derived, typed, record)
}

/// What typing adds to a checker. [`Checker::acc`] holds the sum over every
/// body typed so far; [`Checker::taken`] cuts one body's part out and
/// [`Checker::absorb`] adds it back. A field is listed here and in
/// [`Typed::extend`], nowhere else.
#[derive(Clone, Default)]
struct Typed {
    /// A body's diagnostics. The accumulator never holds any: `errors` does.
    diags: Vec<Diagnostic>,
    /// The record [`record`] asks for, or `None`, so the editor's keystroke
    /// path does not pay for it.
    record: Option<Recorded>,
    /// The read rows, in the order read ([`Recorded::reads`]).
    reads: Vec<(SourceBody, Key)>,
    /// The type of every root-module binding, keyed by binder position, for
    /// editor hover. A binding in a statement that did not type has no row.
    binders: QuickMap<(usize, usize), Type>,
    /// What each root-module name occurrence names ([`Binders::uses`]), first answer kept.
    uses: Uses,
    /// As [`Binders::members`].
    members: Members,
    stored: StoredFnEffects,
    derive: Vec<crate::gen::Site>,
    /// The implied impls the bodies rest on ([`Recorded::asks`]).
    asks: Vec<crate::implied::Ask>,
    /// The statements this accumulation trapped ([`Recorded::trapped`]).
    trapped: Vec<NodeId>,
}

impl Typed {
    /// An empty accumulation that records when `recording`.
    fn empty(recording: bool) -> Typed {
        Typed {
            record: recording.then(Default::default),
            ..Default::default()
        }
    }

    /// Adds `t` after `self`. A binder's first answer stands: a desugar types
    /// a copy again.
    fn extend(&mut self, t: Typed) {
        self.diags.extend(t.diags);
        if let (Some(r), Some(part)) = (&mut self.record, t.record) {
            r.extend(part);
        }
        self.reads.extend(t.reads);
        for (at, ty) in t.binders {
            self.binders.entry(at).or_insert(ty);
        }
        for (at, to) in t.uses {
            self.uses.entry(at).or_insert(to);
        }
        self.members.extend(t.members);
        self.stored.extend(t.stored);
        self.derive.extend(t.derive);
        self.asks.extend(t.asks);
        self.trapped.extend(t.trapped);
    }
}

/// The expressions `f`'s body holds, the measure
/// [`crate::par::in_parallel`] orders by.
fn weight(f: &Function) -> usize {
    crate::body_scope_descent!(Count, count_block, count_stmt, count_expr);
    struct N(usize);
    impl Count<'_> for N {
        const SCOPED: bool = false;

        fn expr(&mut self, _: &Expr, _: &QuickSet<String>) -> bool {
            self.0 += 1;
            true
        }
    }
    let mut n = N(0);
    if let Some(b) = f.body.written() {
        count_block(b, &mut QuickSet::default(), &mut n);
    }
    n.0
}

/// Checks every projection body as a function body, plus three rules of its
/// own. It is inlined, so it returns once, as its last statement. It returns
/// a place, because a value would be a hidden copy. The place is
/// rooted in `self` or a parameter, which the access site owns.
fn check_places(checker: &Checker, program: &Program, out: &mut Vec<Diagnostic>) {
    for (i, (_, f)) in (0..).zip(crate::project::all(program)) {
        checker.body(SourceBody::Place(i), Text::Fn(f), out, |out| {
            let Some(body) = f.body.written() else { return };
            let mut push = |d: Diagnostic| out.push(d.in_file(f.module.clone()));
            if crate::project::is_optional(f) {
                check_optional_place(checker, f, &mut push);
                return;
            }
            let yields = count_yields(body);
            if yields != 1
                || !matches!(body.stmts.last(), Some(Stmt::Return { value: Some(_), .. }))
            {
                push(cerr_at!(
                    f.line,
                    f.name_span(checker.spellings),
                    ProjectionOneReturn,
                    name = f.name
                ));
                return;
            }
            let Some(Stmt::Return { value: Some(y), .. }) = body.stmts.last() else {
                unreachable!("checked just above")
            };
            if crate::project::has_try(body) {
                push(cerr_at!(
                    f.line,
                    f.name_span(checker.spellings),
                    ProjectionUsesTry,
                    name = f.name
                ));
                return;
            }
            // A `modify` result rooted at a parameter that is not `modify` is the
            // argument's value at the site, with nowhere to write.
            let modifies =
                f.params.first().map(|p| p.capability) == Some(crate::ast::Capability::Modify);
            let places = crate::project::arms(y);
            let no_place = places.iter().any(|y| {
                crate::project::place_root(y).is_none_or(|r| {
                    let read = |p: &crate::ast::Param| {
                        p.name == r && p.capability != crate::ast::Capability::Modify
                    };
                    modifies && f.params.iter().any(read)
                })
            });
            if no_place {
                push(cerr_at!(
                    f.line,
                    f.name_span(checker.spellings),
                    ProjectionReturnsValue,
                    name = f.name
                ));
                return;
            }
            // A read projection's roots are transitive: a prologue `let` that
            // borrows from an accepted root is one. A modify projection
            // takes no prologue roots: a write through a copied handle can land
            // in the copy.
            let prologue = match modifies {
                true => &body.stmts[..0],
                false => &body.stmts[..body.stmts.len() - 1],
            };
            rooted_where_the_site_owns(f, y, prologue.iter(), checker.spellings, &mut push);
            let r = checker.function(f);
            if let Err(s) = r {
                push(s);
            }
            if modifies {
                places.iter().for_each(|y| checker.stores_through(y));
            }
            for s in checker.errors.borrow_mut().drain(..) {
                push(s);
            }
        });
    }
}

/// Checks an optional projection, `-> read Option<T>`: a prologue,
/// one `if <miss> { return None }`, the hit's statements, then
/// `return Some(<place>)`. A second miss test is refused: statements between
/// two would run after the first decided.
fn check_optional_place(checker: &Checker, f: &Function, push: &mut impl FnMut(Diagnostic)) {
    let Some(body) = f.body.written() else { return };
    // `a[i]`, `a[i] = v` and `for` consume a place unconditionally, so the
    // members their sugar dispatches cannot be the optional kind.
    if ["at", "atSet", "nth"].contains(&f.name.as_str()) {
        push(cerr_at!(
            f.line,
            f.name_span(checker.spellings),
            OptionalProjectionSugarName,
            name = f.name
        ));
        return;
    }
    if f.params.first().map(|p| p.capability) != Some(crate::ast::Capability::Read) {
        push(cerr_at!(
            f.line,
            f.name_span(checker.spellings),
            OptionalProjectionReadSelf,
            name = f.name
        ));
        return;
    }
    let shape = cerr_at!(
        f.line,
        f.name_span(checker.spellings),
        OptionalProjectionShape,
        name = f.name
    );
    let n = body.stmts.len();
    if n < 2 || count_yields(body) != 2 {
        push(shape);
        return;
    }
    // Statements after the miss exit run only on a hit, when the place exists.
    let Some(at) = body.stmts.iter().position(crate::project::is_miss_return) else {
        push(shape);
        return;
    };
    let Some(Stmt::Return { value: Some(v), .. }) = body.stmts.last() else {
        push(shape);
        return;
    };
    if at + 1 == n {
        push(shape);
        return;
    }
    let Expr::Call { name, args, .. } = v else {
        push(shape);
        return;
    };
    if name != crate::sums::option().success() || args.len() != 1 {
        push(shape);
        return;
    }
    let y = &args[0];
    if crate::project::has_try(body) {
        push(cerr_at!(
            f.line,
            f.name_span(checker.spellings),
            ProjectionUsesTry,
            name = f.name
        ));
        return;
    }
    if crate::project::place_root(y).is_none() {
        push(cerr_at!(
            f.line,
            f.name_span(checker.spellings),
            OptionalProjectionReturnsValue,
            name = f.name
        ));
        return;
    }
    // Roots trace through borrowing `let`s before and after the miss exit;
    // `tryField` binds its payload after it.
    let prologue = body.stmts[..n - 1]
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != at)
        .map(|(_, s)| s);
    rooted_where_the_site_owns(f, y, prologue, checker.spellings, push);
    if let Err(s) = checker.function(f) {
        push(s);
    }
    for s in checker.errors.borrow_mut().drain(..) {
        push(s);
    }
}

/// Refuses a projection whose place is not rooted in `self`, a parameter, or
/// a `let` in `prologue` that borrows from one.
fn rooted_where_the_site_owns<'s>(
    f: &Function,
    y: &Expr,
    prologue: impl Iterator<Item = &'s Stmt>,
    sp: &Spellings,
    push: &mut impl FnMut(Diagnostic),
) {
    let mut roots: crate::hash::QuickSet<String> =
        f.params.iter().map(|p| p.name.to_string()).collect();
    // A `let` that borrows from no root shadows a root of its name.
    for s in prologue {
        if let Stmt::Let { name, value, .. } = s {
            if let_borrows_from(value, &roots) {
                roots.insert(name.clone());
            } else {
                roots.remove(name);
            }
        }
    }
    let foreign = (crate::project::arms(y).into_iter())
        .filter_map(crate::project::place_root)
        .find(|root| !roots.contains(root));
    if let Some(root) = foreign {
        push(cerr_at!(
            f.line,
            f.name_span(sp),
            ProjectionForeignRoot,
            name = f.name,
            root
        ));
    }
}

/// Whether a `let`'s initializer borrows from one of `roots`: a
/// place rooted there, or the refutable-`let` desugar's `match` on a root
/// whose every arm panics or yields a binder of its own pattern.
fn let_borrows_from(e: &Expr, roots: &crate::hash::QuickSet<String>) -> bool {
    if let Some(r) = crate::project::place_root(e) {
        return roots.contains(&r);
    }
    let Expr::Match {
        scrutinee, arms, ..
    } = e
    else {
        return false;
    };
    let Expr::Var { name, .. } = &**scrutinee else {
        return false;
    };
    if !roots.contains(name) {
        return false;
    }
    arms.iter().all(|arm| {
        let Some(body) = arm.body.as_expr() else {
            return false;
        };
        if let Expr::Call { name, .. } = body {
            if crate::ast::is_panic(name) {
                return true;
            }
        }
        let binders = arm.pattern.bindings();
        crate::project::place_root(body).is_some_and(|r| binders.contains(&r.as_str()))
    })
}

/// How many value `return`s a projection body has, counting every branch.
fn count_yields(b: &crate::ast::Block) -> usize {
    b.stmts
        .iter()
        .map(|s| match s {
            Stmt::Return { value: Some(_), .. } => 1,
            _ => crate::ast::sub_blocks(s)
                .into_iter()
                .map(count_yields)
                .sum(),
        })
        .sum()
}

/// Checks every `test` or `bench` body as a Unit function named
/// `<noun>@<index>`, with `host` raised so `assert` or `blackBox` is legal.
/// A name may not repeat inside one module.
fn check_named_blocks(
    checker: &Checker,
    blocks: &[NamedBlock],
    noun: &str,
    host: &RefCell<bool>,
    body: fn(u32) -> SourceBody,
    out: &mut Vec<Diagnostic>,
) {
    let mut seen: QuickMap<&str, usize> = QuickMap::default();
    for t in blocks {
        if let Some(prev) = seen.get(t.name.as_str()) {
            out.push(cerr!(t.line, DuplicateBlockName, noun, name = t.name, prev));
        } else {
            seen.insert(&t.name, t.line);
        }
    }
    *host.borrow_mut() = true;
    for (i, t) in blocks.iter().enumerate() {
        checker.body(body(i as u32), Text::Block(t), out, |out| {
            // The head is synthetic but the body is the real node, so what the
            // checker records lands on the nodes `own` and the lowering walk.
            let synthetic = Function {
                line: t.line,
                ..Function::synth(format!("{noun}@{i}"), Vec::new(), Type::Unit, Vec::new())
            };
            if let Err(s) = checker.function_body(&synthetic, &t.body) {
                out.push(s.in_file(None::<String>));
            }
            for s in checker.errors.borrow_mut().drain(..) {
                out.push(s.in_file(None::<String>));
            }
        });
    }
    *host.borrow_mut() = false;
}

/// The declaration a call was checked against; the typed judgment states the
/// call's refusal from it.
#[derive(Debug, Clone)]
pub struct CallDecl {
    /// The name a reader can write.
    pub shown: String,
    /// The parameter types, the receiver's first where `recv`.
    pub params: Vec<Type>,
    /// How many of the last parameters have a default.
    pub defaults: usize,
    /// How many type parameters the callee declares.
    pub type_params: usize,
    /// A method call: the receiver is argument 1 and no type argument is read.
    pub recv: bool,
}

/// What the checker decided, keyed by node.
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    /// The implied impls the program rests on and does not hold
    /// ([`crate::implied`]), in the order asked.
    pub asks: Vec<crate::implied::Ask>,
    /// The static type of every expression the checker typed, and of the
    /// binding each `drop` names, keyed by the statement.
    pub node_types: NodeMap<Type>,
    /// The static type of every join (a `match` or `if` expression), before
    /// instantiation. A subset of [`Recorded::node_types`], kept apart for the
    /// emitters, which cannot tell a join from its address.
    pub joins: NodeMap<Type>,
    /// Every solved type parameter of a generic call or record literal, keyed
    /// by the [`Expr::Call`] or [`Expr::StructLit`] node: the callee or record
    /// name, and the solved arguments in its type-parameter order. The checker
    /// refines nothing later, so the solution governs its whole subtree. A
    /// parameter goes by its renamed-apart name (`T'n`,
    /// [`crate::ast::written_param`]), as the subtree's types name it, so a
    /// caller's `T` stays apart from the callee's.
    pub node_substs: NodeMap<(String, Vec<(String, Bound)>)>,
    /// A declared call whose arity, type-argument count or argument the typed
    /// judgment refuses, keyed by the [`Expr::Call`] node.
    pub calls: NodeMap<CallDecl>,
    /// The function values the program stores and passes, which the effect
    /// judgment reads for a call through a value.
    pub stored: StoredFnEffects,
    /// Each source body's name lookups, each key once per body, in the order
    /// read: a function, module state and a type declaration
    /// ([`Checker::read`]). A body the check typed again repeats its
    /// rows.
    pub reads: Vec<(SourceBody, Key)>,
    /// Each body a [`recheck`] entry holds, replayed or stored by this check,
    /// with the entry's serial. A serial names one record of one body, so a
    /// reader keyed by it may reuse what it derived from that record.
    pub entries: Vec<(SourceBody, u64)>,
    /// Each string literal that crosses into an island type, once, in the order
    /// first typed ([`Recorded::add_site`]).
    pub islands: Vec<crate::gen::IslandSite>,
    /// Each statement whose refusal the checker states, the innermost that
    /// states it. The core builds it as a trap and binds its name `Err`, so
    /// the typed judgment judges the rest of the body.
    pub trapped: NodeSet,
    /// The linked callee of each dot call a type's own function answers,
    /// keyed by the call node, which the driver writes into the call.
    pub owned: NodeMap<String>,
    /// Where the arguments of each call that names some go, keyed by the call
    /// node, which the driver writes into the call.
    pub placed: NodeMap<Placed>,
    /// The place each read of a named part is, `v.parts[0]` for `v.x`, keyed by the field's node,
    /// which the driver writes in its stead.
    pub parts: NodeMap<Expr>,
    /// The steps and the leaf of each store through a named part, keyed by the statement.
    pub part_stores: NodeMap<(Vec<Step>, Step)>,
    /// Per record node ([`crate::types::record_node`]), each node whose place
    /// a value of it took ([`Decls::coerced`]). A value changes its record
    /// type nowhere else, so check elision closes a record's facts over these
    /// edges.
    pub coercions: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Each type a value of which enters an `any P`, for [`crate::any::close`].
    pub entered: Vec<crate::any::Entry>,
}

/// Where the arguments of a call go that gives some by name.
#[derive(Debug, Clone, Default)]
pub struct Placed {
    /// Per parameter up to the last one given: the written argument it takes,
    /// or `None` for its default.
    pub slots: Vec<Option<usize>>,
    /// The parameters in the order their arguments are written.
    pub runs: Vec<usize>,
}

impl Recorded {
    /// Adds the record of the bodies a synthesis appended ([`check_appended`]).
    /// The earlier bodies' entries stand, because a body is typed against the
    /// declarations alone. The tail's module-state initializers were typed
    /// again, so its stored sources repeat theirs; every reader treats the
    /// sources as a set.
    pub fn extend(&mut self, tail: Recorded) {
        self.node_types.extend(tail.node_types);
        self.joins.extend(tail.joins);
        self.node_substs.extend(tail.node_substs);
        self.calls.extend(tail.calls);
        self.stored.extend(tail.stored);
        self.reads.extend(tail.reads);
        self.entries.extend(tail.entries);
        for site in tail.islands {
            self.add_site(site);
        }
        self.trapped.extend(tail.trapped);
        self.owned.extend(tail.owned);
        self.placed.extend(tail.placed);
        self.parts.extend(tail.parts);
        self.part_stores.extend(tail.part_stores);
        for (from, tos) in tail.coercions {
            self.coercions.entry(from).or_default().extend(tos);
        }
        for e in tail.entered {
            if !self.entered.contains(&e) {
                self.entered.push(e);
            }
        }
    }

    /// Adds `site` unless its literal is one already. A body is typed once per
    /// check that reads it and a `where` predicate once per boundary of its type,
    /// and the editor colours a literal once.
    fn add_site(&mut self, site: crate::gen::IslandSite) {
        let same = |s: &crate::gen::IslandSite| {
            (s.line, s.col) == (site.line, site.col) && s.module == site.module
        };
        if !self.islands.iter().any(same) {
            self.islands.push(site);
        }
    }
}

/// One pass that returns the diagnostics, the root's bindings and the record.
fn recording_check(program: &Program) -> (Vec<Diagnostic>, Binders, Recorded) {
    let (diags, binders, _, _, _, made) = check_accum_inner(program, true, 0, None);
    (diags, binders, made.unwrap_or_default())
}

/// Checks `program` and returns the record. Diagnostics are dropped: the
/// caller has already checked.
pub fn record(program: &Program) -> Recorded {
    recording_check(program).2
}

/// Checks the program as [`record`] does and returns the diagnostics and the
/// root's bindings. It never reuses a body.
pub fn check_accum_recording(program: &Program) -> (Vec<Diagnostic>, Binders) {
    let (diags, binders, _) = recording_check(program);
    (diags, binders)
}

thread_local! {
    /// Set by [`with_uses`].
    static USES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with this thread's checks recording [`Binders::uses`]. The editor
/// asks; `vyrn check` does not, and a row costs a lookup per name.
pub fn with_uses<T>(f: impl FnOnce() -> T) -> T {
    let outer = USES.with(|u| u.replace(true));
    let r = f();
    USES.with(|u| u.set(outer));
    r
}

/// What every body is typed against: the declarations and tables steps 1 to 2
/// of [`check_accum_inner`] build. Shared by the threads that type bodies.
struct Cx<'a> {
    functions: &'a [Function],
    /// The `intrinsic fn` declarations, each a call's contract as a prelude
    /// row's signature is ([`Program::intrinsics`]).
    intrinsics: &'a [Function],
    /// The first function declared under each name that the checker accepts;
    /// [`Checker::resolve_fn`] reads it.
    fn_decls: &'a QuickMap<&'a str, DeclId>,
    sigs: &'a Sigs<'a>,
    /// The type declarations by name with their ids, which the checker reads
    /// as [`crate::types::Decls`], recording each lookup.
    types: &'a QuickMap<&'a str, (DeclId, &'a TypeDecl)>,
    /// The cases of each union declaration, built at the first ask
    /// ([`Decls::joined`]).
    joined: QuickMap<&'a str, std::sync::OnceLock<Option<Cases>>>,
    contracts: &'a QuickMap<String, ContractDecl>,
    /// Function name to (type parameter to bounds).
    all_bounds: &'a QuickMap<&'a str, &'a crate::ast::Bounds>,
    /// Function name to the orders it writes over its `Order` parameters.
    param_orders: &'a QuickMap<String, Vec<crate::order::Order>>,
    /// Method name to (protocol, signature).
    protocol_methods: &'a ProtocolMethods<'a>,
    /// The declared protocols, the prelude's included.
    protocols: &'a [crate::ast::ProtocolDecl],
    spellings: &'a crate::ast::Spellings,
    /// Projection names protocols declare.
    protocol_places: &'a crate::hash::QuickSet<String>,
    /// Every `impl` block, by type key.
    impls: &'a crate::types::Impls,
    /// The name of each named part of a type ([`crate::ast::PARTS`]).
    part_names: QuickSet<&'a str>,
    /// The program's projection expansions, which the checker makes.
    expansions: &'a crate::project::Expansions,
    /// The program's [`Host`].
    host: Host,
    /// `extern` functions, which cannot be function values.
    extern_fns: &'a crate::hash::QuickSet<String>,
    /// `gen fn`s, which cannot be function values.
    gen_fns: &'a crate::hash::QuickSet<String>,
    /// [`Program::islands`].
    islands: &'a [crate::gen::Island],
    /// `std/sorting`'s compiler-known declarations.
    orders: &'a crate::order::Names,
    /// [`Program::homes`].
    homes: &'a std::collections::BTreeMap<String, String>,
    /// The functions of every `impl T { .. }`.
    owned: Owned<'a>,
    /// Whether a recording check records read rows ([`Recorded::reads`]): yes
    /// in a host with a session ([`crate::session`]), which rechecks per
    /// function. `vyrn check` has none, and a row costs a push per name lookup.
    record_reads: bool,
    /// Whether the check records [`Binders::uses`] ([`with_uses`]), read once
    /// on the calling thread.
    record_uses: bool,
}

/// One body's typing state over a [`Cx`], which it reads through `Deref`.
/// Each protocol method's name to the protocols that declare it, with their
/// signatures; a projection requirement never dispatches as a method. The
/// program's own protocols are read at construction, and a prelude protocol is
/// parsed on the first ask for one of its methods (`prelude::protocol`), so a
/// compile parses only the protocols its program calls through.
struct ProtocolMethods<'a> {
    declared: &'a [crate::ast::ProtocolDecl],
    own: QuickMap<&'a str, Vec<(&'a str, &'a MethodSig)>>,
}

impl<'a> ProtocolMethods<'a> {
    fn new(declared: &'a [crate::ast::ProtocolDecl]) -> Self {
        let mut own: QuickMap<&str, Vec<(&str, &MethodSig)>> = QuickMap::default();
        for p in declared {
            for m in p.methods.iter().filter(|m| m.result_cap.is_none()) {
                own.entry(&m.name).or_default().push((&p.name, m));
            }
        }
        ProtocolMethods { declared, own }
    }

    /// Whether some protocol declares the method `name`, asked without a parse.
    fn contains(&self, name: &str) -> bool {
        self.own.contains_key(name) || crate::prelude::protocol_declares(self.declared, name)
    }

    /// Each protocol that declares the method `name` and its signature: the
    /// prelude's first, then the program's.
    fn get<'n>(
        &'n self,
        name: &'n str,
    ) -> impl Iterator<Item = (&'a str, &'a MethodSig)> + use<'a, 'n> {
        let named = move |m: &str, cap: bool| m == name && !cap;
        let prelude = (0..crate::prelude::PROTOCOLS.len())
            .filter(move |&i| {
                let p = &crate::prelude::PROTOCOLS[i];
                (p.members.iter()).any(|m| named(m.name, m.result_cap.is_some()))
                    && crate::prelude::protocol_named(self.declared, p.name).is_some()
            })
            .map(crate::prelude::protocol)
            .flat_map(move |p| {
                (p.methods.iter())
                    .filter(move |m| named(&m.name, m.result_cap.is_some()))
                    .map(move |m| (p.name.as_str(), m))
            });
        prelude.chain(self.own.get(name).into_iter().flatten().copied())
    }
}

/// The functions of every `impl T { .. }` ([`crate::ast::owned_name`]).
#[derive(Default)]
struct Owned<'a> {
    /// Each one's module, written type key `T` and linked name, by the `f` a
    /// dot call spells.
    by: QuickMap<&'a str, Vec<(Option<&'a str>, &'a str, &'a str)>>,
}

impl<'a> Owned<'a> {
    fn of(functions: &'a [Function], spellings: &'a crate::ast::Spellings) -> Owned<'a> {
        let mut out = Owned::default();
        for f in functions.iter().filter(|f| !f.is_short()) {
            let written = spellings.written(&f.name);
            if let Some((ty, short)) = crate::ast::owner_of(written) {
                let at = (f.module.as_deref(), ty, f.name.as_str());
                out.by.entry(short).or_default().push(at);
            }
        }
        out
    }
}

struct Checker<'a> {
    cx: &'a Cx<'a>,
    /// The function being checked ([`Checker::enter`]).
    frame: RefCell<Frame>,
    /// Whether each prelude record asked about is generation-only
    /// ([`Checker::gen_only`]).
    gen_records: RefCell<crate::hash::QuickMap<Name, bool>>,
    /// Scope depths at each enclosing `region` entry. A binding below the top
    /// depth is outer: a heap value assigned to it would dangle when the
    /// region frees.
    region_floor: RefCell<Vec<usize>>,
    /// Everything typing has added so far ([`Typed`]).
    acc: RefCell<Typed>,
    /// A body's statement errors, cleared per function. A failed `let` or
    /// `for` binds its name to [`Type::Err`] so later uses do not cascade.
    errors: RefCell<Vec<Diagnostic>>,
    /// The body's `let`s that bind an array literal and state no type
    /// ([`Checker::grow`]).
    array_lets: RefCell<Vec<ArrayLet>>,
    /// Per name and place of a `let` that copies one of those names, the place of the `let`
    /// that binds the literal: `let ys = xs.copy()` has the type of `xs`, so what grows `ys`
    /// grows `xs`.
    array_copies: RefCell<QuickMap<(String, (usize, usize)), (usize, usize)>>,
    /// Module state, filled in declaration order before any body is checked.
    /// [`Scope`] reads it when its frames run out
    /// ([`Checker::resolve_global`]).
    globals: RefCell<QuickMap<String, (DeclId, Binding)>>,
    /// Inside a `test` body: `assert` and `assertEq` are legal.
    in_test: RefCell<bool>,
    /// Inside a `bench` body: `blackBox` is legal, as in a `test`.
    in_bench: RefCell<bool>,
    /// Whether the unit [`Checker::unit`] runs typed a node [`Checker::judged`],
    /// or read a name typed [`Type::Err`].
    unknown: std::cell::Cell<bool>,
    /// The line of the enclosing statement, for a literal, which carries none.
    stmt_line: RefCell<usize>,
    /// The source body being checked, when the check records: every name
    /// lookup then records a read row for it ([`Checker::reading`]).
    reader: std::cell::Cell<Option<SourceBody>>,
    /// The substitution the innermost generic call just solved, for the
    /// [`Checker::expr`] wrapper that knows the call node's address. A nested
    /// call consumes and clears it before its caller writes one.
    pending_subst: RefCell<Option<(String, Vec<(String, Bound)>)>>,
    /// The declaration of the call [`Checker::check_declared_call`] just typed
    /// `Err`, for the same wrapper.
    pending_call: RefCell<Option<CallDecl>>,
    /// The type of each dot call that is the receiver of the call being checked: it is
    /// typed to pick the callee and stands in the arguments too, and typing it twice
    /// at every link would double the work of a chain with its length.
    received: RefCell<Vec<(NodeId, Type)>>,
    /// The named parts whose places are being typed, outermost first, each by its address.
    open_parts: RefCell<Vec<usize>>,
    /// The serial [`Checker::rename_apart`] gives the next instantiation of the body
    /// ([`Checker::reading`]).
    fresh: std::cell::Cell<u32>,
    /// The bounds of each renamed-apart constructor parameter of a call:
    /// inference takes an argument's hole from the impl of one of them.
    /// A body reuses no fresh name, and the next one starts with none of these.
    ctor_bounds: RefCell<QuickMap<String, Vec<String>>>,
    /// The per-body reuse, on the loading thread's checker when the host
    /// rechecks per function ([`Cx::record_reads`]).
    recheck: Option<recheck::Session<'a>>,
}

/// What the checker knows of the function it is typing. [`Checker::enter`]
/// replaces it whole at the start of a body and nothing restores it, so
/// between two bodies it is the last one's.
#[derive(Default)]
struct Frame {
    /// Inside a `gen fn` body: `Code` and the code-quote builtins are legal.
    /// A `gen fn` body is never emitted.
    in_gen: bool,
    /// The module being checked; `None` is the root.
    here: Option<Name>,
    /// Whether the module is the root. Only the root is indexed: two modules
    /// share a position.
    in_root: bool,
    /// Whether an expansion is being typed ([`Checker::record_desugar`]). Its body reads
    /// as the module that wrote it, so no field is private to it.
    expanding: bool,
    /// The function's type parameters and their bounds.
    bounds: crate::ast::Bounds,
    /// The function's name.
    name: Name,
    /// Its type parameters no call fixes ([`Function::unfixed`]): the
    /// instance takes each at `Never`, so only a clause names one.
    unfixed: Vec<String>,
    /// The const parameters in scope: the function's, or a type
    /// declaration's while [`Checker::check_type_decl`] reads its body.
    consts: Vec<TypeParam>,
    /// The constructor parameters in scope, `F` of `F<_>`: the function's,
    /// or a protocol member's and `Self` while
    /// [`Checker::check_protocol_decl`] reads its signature.
    ctors: Vec<String>,
    /// Whether the function has a `proof` block, so its loop invariants may
    /// multiply values ([`crate::core::check::Product`]).
    proof: bool,
    /// What the alternatives read so far of each arm of the `match` being
    /// checked bind, by where the arm's pattern starts.
    alternatives: QuickMap<(usize, usize), Vec<Type>>,
}

impl Frame {
    fn of(f: &Function, host: Host) -> Frame {
        Frame {
            in_gen: in_gen_of(f, host),
            here: f.module.clone(),
            in_root: f.module.is_none(),
            expanding: false,
            bounds: f.type_bounds.clone(),
            name: f.name.clone(),
            unfixed: (f.type_params.iter())
                .filter(|p| f.unfixed(&p.name))
                .map(|p| p.name.clone())
                .collect(),
            consts: consts_of(&f.type_params),
            ctors: ctors_of(&f.type_params).collect(),
            proof: !f.proof.is_empty(),
            alternatives: QuickMap::default(),
        }
    }
}

/// Each type parameter of one instantiation with its fresh name, in
/// declaration order ([`Checker::rename_apart`]). As a
/// [`crate::types::Solution`] it renames a written parameter where
/// [`crate::types::substitute`] reads it, so no renaming table is built.
type Fresh<'a> = Vec<(&'a TypeParam, String)>;

/// The fresh parameter `f` of `tp`'s kind.
fn fresh_param(tp: &TypeParam, f: &str) -> Bound {
    match tp.kind {
        Kind::Type => Bound::Type(Type::Param(f.into())),
        Kind::Ctor => Bound::Ctor(Ctor::param(f.to_string())),
        _ => Bound::Const(Norm::param(f)),
    }
}

/// The solution `subst` holds for the parameter `pairs` writes `name`.
fn solved<'s>(
    subst: &'s QuickMap<String, Bound>,
    pairs: &Fresh<'_>,
    name: &str,
) -> Option<&'s Bound> {
    let (_, f) = pairs.iter().find(|(tp, _)| tp.name == name)?;
    subst.get(f)
}

impl crate::types::Solution for [(&TypeParam, String)] {
    fn bound(&self, name: &str) -> Option<std::borrow::Cow<'_, Bound>> {
        let (tp, f) = self.iter().find(|(tp, _)| tp.name == name)?;
        Some(std::borrow::Cow::Owned(fresh_param(tp, f)))
    }
}

/// The kind of `tp` as a sentence names it: an enum kind names its enum.
fn kind_text(tp: &TypeParam) -> String {
    match (&tp.kind, &tp.refined) {
        (Kind::Enum, Some(e)) => format!("a variant of `{e}`"),
        (k, _) => k.to_string(),
    }
}

/// The const parameters of `type_params`.
fn consts_of(type_params: &[TypeParam]) -> Vec<TypeParam> {
    let consts = (type_params.iter())
        .filter(|tp| !matches!(tp.kind, Kind::Type | Kind::Ctor | Kind::Value(_)));
    consts.cloned().collect()
}

/// The constructor parameters of `type_params`, by name.
fn ctors_of(type_params: &[TypeParam]) -> impl Iterator<Item = String> + '_ {
    let ctors = type_params.iter().filter(|tp| tp.kind == Kind::Ctor);
    ctors.map(|tp| tp.name.clone())
}

impl<'a> std::ops::Deref for Checker<'a> {
    type Target = Cx<'a>;

    fn deref(&self) -> &Cx<'a> {
        self.cx
    }
}

/// A declaration a call is checked against: a user function, a seeded builtin
/// row, an impl method or a protocol member. [`Checker::check_declared_call`]
/// reads it.
struct DeclaredCall<'a> {
    /// The name `all_bounds` is keyed by: a function name, or
    /// an impl method's mangled one.
    key: &'a str,
    /// The name a refusal prints: the surface name the reader wrote, never an
    /// `@` spelling or a mangled impl symbol.
    shown: &'a str,
    params: &'a [Type],
    ret: &'a Type,
    type_params: Option<&'a Vec<TypeParam>>,
    caps: Option<&'a Vec<Capability>>,
    bounds: Option<&'a crate::ast::Bounds>,
    /// The already typed receiver of a dispatched call. It is solved, not
    /// coerced, because the impl was selected by it.
    recv: Option<&'a Type>,
    /// The type arguments the caller wrote (`fromJson<Shape>(s)`), in
    /// declaration order; the arguments infer the rest.
    written: &'a [Arg],
    /// Whether the call is `recv.f<..>(..)`: the receiver gives the parameters
    /// its type names, and `written` are the others.
    dot: bool,
}

impl DeclaredCall<'_> {
    /// The parameters `written` gives, each with its place in the declaration.
    fn writable(&self) -> impl Iterator<Item = (usize, &TypeParam)> {
        let given = self.params.first().filter(|_| self.dot);
        let written = self.type_params.map_or(0, |tps| TypeParam::written(tps));
        let params = self.type_params.into_iter().flatten().enumerate();
        (params.take(written))
            .filter(move |(_, tp)| !given.is_some_and(|r| crate::types::names_param(r, &tp.name)))
    }
}

#[derive(Clone)]
struct Binding {
    ty: Type,
    mutable: bool,
    /// The binder's `(line, col)`; `(0, 0)` for module state, a predicate's
    /// field and a desugar's binder.
    at: (usize, usize),
}

/// A `let` that binds an array literal and states no type: `let xs = [1, 2]`.
struct ArrayLet {
    /// The binder's `(line, col)`.
    at: (usize, usize),
    /// The growable type a use of the name needs. `None` where each use takes
    /// the inline array.
    grown: Option<Type>,
    /// Whether it is a `[]` whose element a use may still fix.
    open: bool,
}

/// A stack of lexical frames, innermost last, and whether a name the frames do
/// not answer falls through to module state. Do not copy module state into a
/// frame: that made the check quadratic in the number of globals.
///
/// [`Scope::open`] is a function body or a global's initializer.
/// [`Scope::closed`] is a `where` predicate or a member default, which see only
/// their fields. Both start with one empty frame; `region_floor` compares
/// depths.
#[derive(Clone)]
struct Scope {
    frames: Vec<QuickMap<String, Binding>>,
    globals: bool,
}

impl Scope {
    /// A scope that sees module state.
    fn open() -> Self {
        Scope {
            frames: vec![QuickMap::default()],
            globals: true,
        }
    }

    /// A scope that sees only what is put in it.
    fn closed() -> Self {
        Scope {
            frames: vec![QuickMap::default()],
            globals: false,
        }
    }
}

impl std::ops::Deref for Scope {
    type Target = Vec<QuickMap<String, Binding>>;
    fn deref(&self) -> &Self::Target {
        &self.frames
    }
}

impl std::ops::DerefMut for Scope {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.frames
    }
}

/// The program's declarations, read for no body.
struct Declared<'a>(&'a QuickMap<&'a str, (DeclId, &'a TypeDecl)>);

impl Decls for Declared<'_> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        self.0.get(name).map(|(_, d)| *d)
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.0.values().map(|(_, d)| *d).find(|d| is(d))
    }
}

impl Decls for Checker<'_> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        let types = self.types;
        self.read(name, types.get(name).map(|(d, t)| (*d, *t)))
    }

    /// Not in a check that records reads: a body is checked again when a
    /// declaration it read changes, and one that takes the cases from here
    /// reads no member.
    fn joined<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a Cases> {
        let held = self.joined.get(d.name.as_str())?;
        if self.record_reads {
            return None;
        }
        (held.get_or_init(|| crate::types::joined_cases(d, &Declared(self.types)))).as_ref()
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.types.values().map(|(_, d)| *d).find(|d| is(d))
    }

    fn within(&self, module: Option<&str>) -> bool {
        self.frame.borrow().here.as_deref() == module
    }

    fn coerced(&self, from: &Type, to: &Type) {
        let nodes = crate::types::record_node(from).zip(crate::types::record_node(to));
        let Some((from, to)) = nodes.filter(|(a, b)| a != b) else {
            return;
        };
        if let Some(r) = self.acc.borrow_mut().record.as_mut() {
            if !r.coercions.get(&*from).is_some_and(|t| t.contains(&*to)) {
                let tos = r.coercions.entry(from.into_owned()).or_default();
                tos.insert(to.into_owned());
            }
        }
    }

    fn enters(&self, from: &Type, protocol: &str) -> bool {
        // The type a parameter stands for is known at no one place.
        let open = crate::types::mentions_param(from);
        if open || !self.satisfies(from, &Bounded::plain(protocol)) {
            return false;
        }
        if let Some(r) = self.acc.borrow_mut().record.as_mut() {
            let entry = (protocol.to_string(), from.clone());
            if !r.entered.contains(&entry) {
                r.entered.push(entry);
            }
        }
        true
    }
}

/// The declaration an annotation sits on, or on a member of.
#[derive(Clone, Copy)]
enum Annotated<'a> {
    Type(&'a TypeDecl),
    Fn(&'a Function),
}

impl<'a> Annotated<'a> {
    fn name(self) -> &'a str {
        match self {
            Annotated::Type(t) => &t.name,
            Annotated::Fn(f) => &f.name,
        }
    }

    fn module(self) -> &'a Option<Name> {
        match self {
            Annotated::Type(t) => &t.module,
            Annotated::Fn(f) => &f.module,
        }
    }

    fn exported(self) -> bool {
        match self {
            Annotated::Type(t) => t.exported,
            Annotated::Fn(f) => f.exported,
        }
    }
}

impl<'a> Checker<'a> {
    /// A checker with no body typed yet, recording when `recording`.
    fn new(cx: &'a Cx<'a>, recording: bool) -> Checker<'a> {
        Checker {
            cx,
            frame: Default::default(),
            gen_records: Default::default(),
            region_floor: Default::default(),
            acc: RefCell::new(Typed::empty(recording)),
            errors: Default::default(),
            array_lets: Default::default(),
            array_copies: Default::default(),
            globals: Default::default(),
            in_test: Default::default(),
            in_bench: Default::default(),
            unknown: Default::default(),
            stmt_line: Default::default(),
            reader: Default::default(),
            pending_subst: Default::default(),
            pending_call: Default::default(),
            received: Default::default(),
            open_parts: Default::default(),
            fresh: Default::default(),
            ctor_bounds: Default::default(),
            recheck: None,
        }
    }

    fn recording(&self) -> bool {
        self.acc.borrow().record.is_some()
    }

    /// Hands the solved type arguments to the [`Checker::expr`] wrapper,
    /// keyed by the names [`Checker::rename_apart`] gave them in `pairs`.
    fn note_subst(&self, name: &str, subst: &QuickMap<String, Bound>, pairs: &Fresh<'_>) {
        let args: Vec<(String, Bound)> = (pairs.iter())
            .filter_map(|(_, f)| subst.get(f).map(|t| (f.clone(), t.clone())))
            .collect();
        *self.pending_subst.borrow_mut() = Some((name.to_string(), args));
    }

    /// Names each of `type_params` apart for one instantiation, as `T'n`:
    /// the caller's own `T` and the callee's `T` are two parameters while a
    /// call or a record literal solves. Returns, in order, each parameter
    /// with its fresh name. A sentence prints the written name
    /// ([`crate::ast::written_param`]), and the check's outputs other than the
    /// record carry it ([`crate::types::written_params`]).
    fn rename_apart<'t>(&self, type_params: &'t [TypeParam]) -> Fresh<'t> {
        let n = self.fresh.get();
        self.fresh.set(n + 1);
        (type_params.iter())
            .map(|tp| (tp, format!("{}'{n}", tp.name)))
            .collect()
    }

    // ---- type relations -------------------------------------------------

    /// The representation type: a named type decays to its base.
    fn base(&self, ty: &Type) -> Type {
        crate::types::resolve(ty, self)
    }

    /// What a built-in operator reads `ty` as: its base, or `ty` as written
    /// where that is a record or a union, which no built-in operator takes and
    /// a refusal names.
    fn operand(&self, ty: &Type) -> Type {
        match self.base(ty) {
            Type::Record(_) | Type::Enum(_) => ty.clone(),
            base => base,
        }
    }

    /// Types an `if let` scrutinee that is an optional projection call and
    /// records its expansion. Returns the declared `Option<T>` with the impl
    /// head solved from the receiver, or `None` for any other scrutinee. The
    /// pattern must be `Some(..)`.
    fn optional_scrutinee(
        &self,
        scrutinee: &Expr,
        pattern: &crate::ast::Pattern,
        scope: &Scope,
        fn_ret: &Type,
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        let Expr::Call { name, args, .. } = scrutinee else {
            return Ok(None);
        };
        if args.is_empty()
            || self.sig(name).is_some()
            || !self
                .impls
                .iter()
                .any(|i| i.places.iter().any(|p| p.name == *name))
        {
            return Ok(None);
        }
        let recv = self.expr(&args[0], scope, None, Some(fn_ret))?;
        let found =
            (self.impls.place(&recv, name)).or_else(|| self.impls.place(&self.base(&recv), name));
        let Some((imp, f)) = found else {
            return Ok(None);
        };
        if !crate::project::is_optional(f) {
            return Ok(None);
        }
        let some = crate::sums::option().success();
        if !matches!(pattern, crate::ast::Pattern::Variant(v, ..) if v == some) {
            return Err(cerr!(line, OptionalPlaceTested, name));
        }
        let subst =
            self.solve_projection_call(imp, f, name, &recv, args, scope, Some(fn_ret), line)?;
        if self.recording() {
            if let Ok(Some(p)) = self.expansions.optional_site(
                self.impls,
                Some(&recv),
                name,
                &args[0],
                &args[1..],
                line,
            ) {
                self.record_desugar(scope, |c, sc| {
                    sc.push(QuickMap::default());
                    for s in &p.prologue {
                        if c.stmt(s, fn_ret, sc).is_err() {
                            return;
                        }
                    }
                    let _ = c.expr(&p.miss, sc, None, Some(fn_ret));
                    for s in &p.hit {
                        if c.stmt(s, fn_ret, sc).is_err() {
                            return;
                        }
                    }
                    let _ = c.expr(&p.place, sc, None, Some(fn_ret));
                });
            }
        }
        Ok(Some(crate::types::substitute(&f.ret, &subst)))
    }

    /// The type of a projection access on a user container: the declared
    /// result with the impl head solved from the receiver, the arguments
    /// checked. `None` for a builtin container or a type without the member.
    fn place_result(
        &self,
        recv: &Type,
        method: &str,
        args: &[Expr],
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        // The declared type first, because the impl is keyed by its name;
        // then the base, for a validated type.
        let found =
            (self.impls.place(recv, method)).or_else(|| self.impls.place(&self.base(recv), method));
        let Some((imp, f)) = found else {
            return Ok(None);
        };
        // An optional projection's `Option` exists only as the two arms of
        // the `if let` that tests it.
        if crate::project::is_optional(f) {
            return Err(cerr!(line, OptionalPlaceRead, method));
        }
        let recv = recv.clone();
        let subst = self.solve_projection_call(imp, f, method, &recv, args, scope, fn_ret, line)?;
        Ok(Some(crate::types::substitute(&f.ret, &subst)))
    }

    /// Checks a projection call's arity and arguments, with the impl head
    /// solved against the receiver, and returns that substitution.
    #[allow(clippy::too_many_arguments)]
    fn solve_projection_call(
        &self,
        imp: &crate::ast::ImplBlock,
        f: &crate::ast::Function,
        name: &str,
        recv: &Type,
        args: &[Expr],
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<QuickMap<String, Bound>, Diagnostic> {
        if args.len() - 1 != f.params.len() - 1 {
            return Err(cerr!(
                line,
                ProjectionArity,
                name,
                want = f.params.len() - 1,
                got = args.len() - 1
            ));
        }
        // The receiver may name the caller's own `N`, which is not the impl's.
        let pairs = self.rename_apart(&imp.type_params);
        let head = crate::types::substitute(&imp.ty, pairs.as_slice());
        let mut subst: QuickMap<String, Bound> = QuickMap::default();
        self.unify(&head, recv, &mut subst, line)?;
        let subst: QuickMap<String, Bound> = (pairs.iter())
            .filter_map(|(tp, f)| Some((tp.name.clone(), subst.remove(f)?)))
            .collect();
        // A body that does more than name a place may keep what it is given, as
        // `getOrInsert` keeps a key.
        let names = |s: &Stmt| matches!(s, Stmt::Let { .. } | Stmt::Return { .. });
        let keeps = (f.params[0].capability == Capability::Modify)
            .then(|| f.body.written().filter(|b| !b.stmts.iter().all(names)))
            .flatten()
            .and_then(|_| crate::project::place_root(&args[0]));
        for (arg, p) in args[1..].iter().zip(&f.params[1..]) {
            let want = crate::types::substitute(&p.ty, &subst);
            if let Some(root) = &keeps {
                self.region_store_guard(root, &want, scope, line, Id::NEW)?;
            }
            let got = self.expr(arg, scope, Some(&want), fn_ret)?;
            if !self.coercible(&got, &want) {
                return Err(cerr!(line, ProjectionArgType, name, got, want));
            }
            self.prove_coercion(arg, &want, line)?;
        }
        Ok(subst)
    }

    /// Whether the type key `key` implements `protocol`: it declares the impl,
    /// and the impl's target dispatches ([`dispatches_on`]).
    fn implements(&self, protocol: &str, key: &str) -> bool {
        (self.impls.get(protocol, key)).is_some_and(|i| dispatches_on(&i.ty, self.types))
    }

    /// Whether the module being checked is the home of the protocol `name`, or imports it.
    fn reaches_protocol(&self, name: &str) -> bool {
        let here = self.frame.borrow();
        let root = &self.spellings.root;
        (self.protocols.iter().find(|d| d.name == name)).is_some_and(|d| {
            let home = d.module.as_deref().unwrap_or(root);
            (self.spellings).reaches(here.here.as_deref().unwrap_or(root), home)
        })
    }

    /// Whether `ty` implements `protocol`, an implied impl included, which the
    /// record then asks for ([`crate::implied`]).
    fn has_impl(&self, protocol: &str, ty: &Type) -> bool {
        let bound = |t: &str, p: &str| self.param_has_bound(t, p);
        let implied = crate::implied::Implied {
            decls: self,
            impls: self.impls,
            protocols: self.protocols,
            bound: &bound,
        };
        let here = self.frame.borrow().here.clone();
        let mut asks = Vec::new();
        let holds = implied.holds(protocol, ty, &here, &mut asks);
        if holds {
            asks.retain(|(p, t)| {
                crate::types::type_key(t).is_some_and(|k| self.impls.get(p, &k).is_none())
            });
            self.acc.borrow_mut().asks.extend(asks);
        }
        holds
    }

    /// The impl member that answers the row `name` for a receiver of type
    /// `t` whose type declares an impl of the row's role
    /// ([`crate::prelude::row_role`]): `x.copy()` calls the type's `impl
    /// Copy`. `None` where the type declares none.
    fn is_protocol(&self, name: &str) -> bool {
        (self.protocols.iter().any(|d| d.name == name))
            || crate::prelude::protocol_named(self.protocols, name).is_some()
    }

    fn declared_role(&self, name: &str, t: &Type) -> Option<String> {
        let role = crate::prelude::row_role(name)?;
        if crate::types::built_in_key(t).is_some() || !self.impls.any_of(role.name()) {
            return None;
        }
        let key = crate::types::type_key(t)?;
        (self.implements(role.name(), &key))
            .then(|| self.impls.method(role.name(), t, role.member(0)))
            .flatten()
    }

    /// Refuses a structural copy of `t` with a release inside: a field copy would
    /// run it twice. A type that refers to itself is copied by a walk per type,
    /// which ends because no type grows ([`crate::types::grows`]).
    fn structural_copy(&self, t: &Type, line: usize) -> Result<(), Diagnostic> {
        let declares = |r: Role, k: &str| self.implements(r.name(), k);
        if let Some(owned) = crate::declared::uncopied(t, self, &declares) {
            return Err(cerr!(line, CopyOwned, owned = &owned));
        }
        Ok(())
    }

    fn reaches(&self, ty: &Type, at: &dyn Fn(&Type) -> Reach) -> bool {
        crate::types::reaches(ty, self, at)
    }

    /// Refuses a `fork` of `name` that answers `ret` where no task can start: through a
    /// function value, inside a `region`, whose arena the task may outlive, or of a call
    /// whose result holds a task.
    fn forkable(
        &self,
        name: &str,
        form: &CallForm,
        ret: &Type,
        line: usize,
        scope: &Scope,
    ) -> Result<(), Diagnostic> {
        if *form == CallForm::Plain && self.lookup(scope, name).is_some() {
            return Err(cerr!(line, ForkValue, name = DeclName(name)));
        }
        if !self.region_floor.borrow().is_empty() {
            return Err(cerr!(line, ForkInRegion));
        }
        if self.contains_scoped(ret) {
            return Err(cerr!(line, ForkScopedResult, ty = ret));
        }
        Ok(())
    }

    /// Whether `ty` holds a `Scoped` value anywhere, through named types and
    /// type arguments. A `fn` type holds none.
    fn contains_scoped(&self, ty: &Type) -> bool {
        let scoped = Role::Scoped.name();
        self.reaches(ty, &|t| match t {
            Type::Fn(_, _) => Reach::No,
            t if crate::prelude::built_in(scoped, t) => Reach::Yes,
            Type::Named(k) | Type::App(Head::Decl(k), _) if self.implements(scoped, k) => {
                Reach::Yes
            }
            _ => Reach::Parts,
        })
    }

    /// Whether `ty` contains a function-value type anywhere, for
    /// the positions a function value may not take.
    fn contains_fn(&self, ty: &Type) -> bool {
        crate::types::contains_fn(ty, self)
    }

    /// Types a claim, where a `Prop` is expected: a quantifier, an
    /// implication, a connective of claims, or an equality of any two values
    /// of one type, which is the logic's and needs no `Eq` impl. `None` for
    /// any other form, which is typed as a value, a `Bool` one a claim.
    fn claim(
        &self,
        expr: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Option<Type>, Diagnostic> {
        let prop = Some(&Type::PROP);
        match expr {
            Expr::Forall {
                var,
                ty,
                body,
                line,
                ..
            } => {
                self.ensure_type_exists(ty, *line)?;
                let mut inner = Scope {
                    frames: scope.frames.clone(),
                    globals: scope.globals,
                };
                inner.push(QuickMap::default());
                self.bind(&mut inner, var, ty.clone(), false, (*line, 0));
                self.expr(body, &inner, prop, fn_ret)?;
            }
            Expr::Bounded {
                var,
                lo,
                hi,
                body,
                line,
                ..
            } => {
                self.expr(lo, scope, Some(&Type::Int), fn_ret)?;
                self.expr(hi, scope, Some(&Type::Int), fn_ret)?;
                let mut inner = Scope {
                    frames: scope.frames.clone(),
                    globals: scope.globals,
                };
                inner.push(QuickMap::default());
                self.bind(&mut inner, var, Type::Int, false, (*line, 0));
                self.expr(body, &inner, prop, fn_ret)?;
            }
            Expr::Binary {
                op, lhs, rhs, line, ..
            } => match op {
                BinOp::Implies | BinOp::And | BinOp::Or => {
                    self.expr(lhs, scope, prop, fn_ret)?;
                    self.expr(rhs, scope, prop, fn_ret)?;
                }
                BinOp::Eq | BinOp::NotEq => {
                    let lt = self.expr(lhs, scope, None, fn_ret)?;
                    let rt = self.expr(rhs, scope, Some(&lt), fn_ret)?;
                    if !self.assignable(&rt, &lt) && !self.assignable(&lt, &rt) {
                        return Err(cerr!(*line, EqualityOperands, l = lt, r = rt));
                    }
                }
                _ => return Ok(None),
            },
            Expr::Unary {
                op: UnOp::Not,
                expr: operand,
                ..
            } => {
                self.expr(operand, scope, prop, fn_ret)?;
            }
            _ => return Ok(None),
        }
        Ok(Some(Type::PROP))
    }

    fn assignable(&self, from: &Type, to: &Type) -> bool {
        crate::types::assignable(from, to, self)
    }

    /// Whether `ty` mentions an open type parameter: one that is not the
    /// current function's own. An open parameter in an expectation says
    /// nothing, so the value decides: `Deque { front: [2, 1] }` passes
    /// `Array<T>` down with `T` unsolved.
    fn mentions_open_param(&self, b: &Bound) -> bool {
        match b {
            Bound::Type(ty) => self.has_open(ty),
            Bound::Const(n) => self.open_const(n),
            Bound::Ctor(c) => self.has_open(&c.apply(Vec::new())),
            Bound::Bool(_) | Bound::Variant(..) => false,
        }
    }

    /// Whether `n` mentions a const parameter no enclosing declaration binds.
    fn open_const(&self, n: &Norm) -> bool {
        let cur = self.frame.borrow();
        let rigid = self.type_params(&cur.name);
        let mut open = false;
        n.each_param(&mut |p| {
            open |= !rigid.is_some_and(|ps| ps.iter().any(|tp| tp.name == *p));
        });
        open
    }

    /// Calls `f` with each open parameter in `ty`, type and const, in order.
    fn each_open(&self, ty: &Type, f: &mut impl FnMut(&str)) {
        let cur = self.frame.borrow();
        let rigid = self.type_params(&cur.name);
        crate::types::each_param(ty, &mut |n| {
            if !rigid.is_some_and(|ps| ps.iter().any(|tp| tp.name == *n)) {
                f(n);
            }
        });
    }

    /// Whether `ty` mentions an open parameter.
    fn has_open(&self, ty: &Type) -> bool {
        let mut open = false;
        self.each_open(ty, &mut |_| open = true);
        open
    }

    /// The open parameters in `ty` by written name, without repeats.
    fn open_params(&self, ty: &Type) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        self.each_open(ty, &mut |n| {
            let w = crate::ast::written_param(n);
            if !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        });
        out
    }

    /// Whether `ty` is itself an open type parameter, or an integer whose size
    /// is one. A compound that only
    /// mentions one (`Array<T>`) is not: a backend builds a literal inside
    /// out, so a nested element's type must be known first.
    fn is_open_param(&self, ty: &Type) -> bool {
        (matches!(ty, Type::Param(_)) || ty.open_int().is_some()) && self.has_open(ty)
    }

    /// The integer type an integer literal takes where a `want` is expected; `None`
    /// where it keeps its own.
    fn literal_int(&self, want: &Type) -> Option<Type> {
        let base = self.base(want);
        (base.is_integral() && !self.is_open_param(&base)).then_some(base)
    }

    /// Refuses a call of a `let`'s clause that takes `value`, of type `vty`,
    /// where the other arguments' types fix another type for it through the
    /// callee's declaration: a value type whose base its argument's type
    /// fixes gave the `let` no type of its own ([`crate::ctor`]), so its rule
    /// types the value.
    fn value_calls(
        &self,
        clause: &Expr,
        scope: &Scope,
        vty: &Type,
        line: usize,
    ) -> Result<(), Diagnostic> {
        for c in consteval::calls(clause).into_iter().flatten() {
            let Expr::Call { name, args, .. } = c else {
                continue;
            };
            let named = |a: &Expr| match a {
                Expr::Var { name, .. } if name == "value" => Some(None),
                Expr::Var { name, .. } => Some(Some(self.lookup(scope, name)?.ty)),
                _ => None,
            };
            let Some(tys) = args.iter().map(named).collect::<Option<Vec<_>>>() else {
                continue;
            };
            // A receiver whose type implements the row's role calls its impl.
            let role = (tys.first().cloned().flatten())
                .and_then(|t| self.declared_role(name, &t))
                .and_then(|callee| self.declared(&callee));
            let want = role.or_else(|| self.declared(name)).and_then(|g| {
                let mut solved = QuickMap::default();
                for (p, t) in g.params.iter().zip(&tys) {
                    if let Some(t) = t {
                        crate::types::solve_param(&p.ty, t, &mut solved);
                    }
                }
                let at = tys.iter().position(Option::is_none)?;
                Some(crate::types::substitute(&g.params.get(at)?.ty, &solved))
            });
            if let Some(want) = want.filter(|w| !self.key_fits(vty, w)) {
                return Err(cerr!(line, LetValueType, want, got = vty));
            }
        }
        Ok(())
    }

    /// The declaration a call of `name` reaches: a function of the program,
    /// an `intrinsic fn`, or a builtin method's in its home
    /// ([`crate::prelude::method_decl`]).
    fn declared(&self, name: &str) -> Option<&Function> {
        (self.resolve_fn(name).map(|d| &self.functions[d.index()]))
            .or_else(|| self.intrinsics.iter().find(|g| g.name == *name))
            .or_else(|| crate::prelude::method_decl(name))
    }

    fn key_fits(&self, k: &Type, key: &Type) -> bool {
        self.coercible(&self.base(k), &self.base(key))
    }

    fn coercible(&self, from: &Type, to: &Type) -> bool {
        crate::types::coercible(from, to, self)
    }

    /// Records a string literal that flows into an island type as a site the
    /// island verdict reads ([`crate::gen::island_verdicts`]).
    fn note_island(&self, expr: &Expr, to: &Type) {
        let Type::Named(n) = to else {
            return;
        };
        if let Some(island) = self.islands.iter().find(|i| &i.ty == n) {
            self.note_site(expr, island);
        }
    }

    /// Records `expr`, if it is a string literal, as a site of `island`.
    fn note_site(&self, expr: &Expr, island: &crate::gen::Island) {
        let Expr::Str(text, _) = expr else {
            return;
        };
        if let Some(r) = self.acc.borrow_mut().record.as_mut() {
            let (line, col) = expr.start();
            r.add_site(crate::gen::IslandSite {
                module: self.frame.borrow().here.as_ref().map(Name::to_string),
                line,
                col,
                text: text.clone(),
                island: island.clone(),
            });
        }
    }

    /// Refuses a constant, or a record literal of constants, that fails the
    /// predicate of the named type it flows into. Other values keep the
    /// runtime check; a string literal into an island type is noted.
    fn prove_coercion(&self, expr: &Expr, to: &Type, line: usize) -> Result<(), Diagnostic> {
        self.note_island(expr, to);
        let decl = crate::types::decl_name(to).and_then(|n| self.decl(n));
        let Some(decl) = decl.filter(|d| d.predicate.is_some()) else {
            return Ok(());
        };
        match crate::validate::constant_verdict(expr, decl) {
            Some((false, _)) => Err(self.broken_rule(expr, decl, line)),
            _ => Ok(()),
        }
    }

    /// The refusal of the constant `expr`, which a rule of `decl` refuses, by that rule.
    fn broken_rule(&self, expr: &Expr, decl: &TypeDecl, line: usize) -> Diagnostic {
        let value = crate::validate::constant_verdict(expr, decl).and_then(|(_, value)| value);
        let broken = crate::validate::broken(expr, decl);
        let whole: &Expr = decl.predicate.as_ref().unwrap();
        let pred = pred_summary(broken.map_or(whole, |r| r.holds));
        let name = &decl.name;
        match (value, broken.and_then(|r| r.name)) {
            (Some(cv), Some(rule)) => cerr!(line, ConstFailsRule, cv, rule, name, pred),
            (Some(cv), None) => cerr!(line, ConstFailsPredicate, cv, name, pred),
            (None, Some(rule)) => cerr!(line, ValueFailsRule, rule, name, pred),
            (None, None) => cerr!(line, ValueFailsPredicate, name, pred),
        }
    }

    /// Refuses `==` or `!=` between a constant and a value whose type's
    /// predicate the constant fails: the two are never equal.
    fn can_equal(&self, e: &Expr, other: &Type, op: BinOp, line: usize) -> Result<(), Diagnostic> {
        let Type::Named(n) = other else { return Ok(()) };
        let Some(decl) = self.decl(n) else {
            return Ok(());
        };
        match crate::validate::constant_verdict(e, decl) {
            Some((false, Some(cv))) => Err(cerr!(
                line,
                NeverEqual,
                cv,
                name = decl.name,
                pred = pred_summary(decl.predicate.as_ref().unwrap()),
                verdict = (op == BinOp::NotEq).to_string()
            )),
            _ => Ok(()),
        }
    }

    /// Refuses an interpolation or finite-string value that can fall outside
    /// the language of the validated string type it flows into, naming the
    /// shortest witness. Anything else keeps the runtime check.
    fn prove_string_interpolation(
        &self,
        expr: &Expr,
        to: &Type,
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let resolve = |e: &Expr| self.expr(e, scope, None, fn_ret).ok();
        match crate::finite::prove_string_flow(expr, to, self, &resolve) {
            crate::finite::Proof::Witness(witness) => {
                // A witness implies a named predicated target.
                let decl = match to {
                    Type::Named(n) => self.decl(n).unwrap(),
                    _ => unreachable!("witness implies a named target"),
                };
                let pred = decl.predicate.as_ref().unwrap();
                Err(cerr!(
                    line,
                    InterpolationFailsPredicate,
                    witness,
                    name = decl.name,
                    pred = pred_summary(pred)
                ))
            }
            crate::finite::Proof::Proven | crate::finite::Proof::NotApplicable => Ok(()),
        }
    }

    /// Whether `ty` names `Code`, `Name` or a prelude record that holds one,
    /// directly or through another prelude record. Each record is visited
    /// once. One met again on its own visit counts as none, so a visit that
    /// finds one drops the answers it found without it.
    fn gen_only(&self, ty: &Type) -> bool {
        let mut hit = false;
        crate::loader::type_heads(ty, &mut |n| {
            hit = hit
                || match self.decl(n) {
                    None => crate::ast::is_gen_handle(n),
                    Some(d) if d.line == 0 => {
                        let seen = self.gen_records.borrow().get(n).copied();
                        seen.unwrap_or_else(|| {
                            self.gen_records.borrow_mut().insert(n.clone(), false);
                            let holds = self.gen_only(&d.base);
                            let mut known = self.gen_records.borrow_mut();
                            if holds {
                                known.retain(|_, held| *held);
                            }
                            known.insert(n.clone(), holds);
                            holds
                        })
                    }
                    Some(_) => false,
                }
        });
        hit
    }

    fn ensure_type_exists(&self, ty: &Type, line: usize) -> Result<(), Diagnostic> {
        match ty {
            // `Code` and `Token` are builtin and generation-only, so no backend
            // sees them. A user declaration of the name wins.
            Type::Named(n) if crate::ast::is_gen_handle(n) && self.decl(n).is_none() => {
                if !self.frame.borrow().in_gen {
                    return Err(cerr!(line, GenOnlyType, name = n));
                }
                return Ok(());
            }
            Type::Named(n)
                if self.decl(n).is_some_and(|d| d.line == 0)
                    && !self.frame.borrow().in_gen
                    && self.gen_only(ty) =>
            {
                return Err(cerr!(line, GenOnlyType, name = n));
            }
            Type::Named(n) if crate::prelude::is_gen_record(n) && self.decl(n).is_none() => {
                if !self.frame.borrow().in_gen {
                    return Err(cerr!(line, GenOnlyType, name = n));
                }
                return Ok(());
            }
            // `Self` parses as an ordinary name and is not a type. Refused here,
            // so the diagnostic lands on the protocol, not on each impl. A
            // constructor protocol's `Self` takes one argument.
            Type::Named(n) if n == SELF && self.decl(SELF).is_none() => {
                return Err(match self.is_ctor(SELF) {
                    true => cerr!(line, CtorArity, tp = SELF),
                    false => cerr!(line, SelfNotType),
                });
            }
            Type::Param(n) if self.is_ctor(n) => {
                return Err(cerr!(line, CtorArity, tp = crate::ast::written_param(n)));
            }
            Type::App(Head::Param(n), args) => {
                let name = crate::ast::written_param(n);
                if !self.is_ctor(n) {
                    let got = args.len();
                    return Err(cerr!(line, TypeArity, name, want = 0usize, got));
                }
                if args.len() != 1 {
                    return Err(cerr!(line, CtorArity, tp = name));
                }
                for a in args {
                    match a {
                        Arg::Type(t) => self.ensure_type_exists(t, line)?,
                        _ => return Err(cerr!(line, CtorArity, tp = name)),
                    }
                }
            }
            Type::Named(n) => match self.decl(n) {
                None if crate::prelude::ambient_type(n).is_some() => {}
                None => return Err(cerr!(line; crate::spelled::refused(n, &[]))),
                Some(d) if !d.type_params.is_empty() => {
                    return Err(cerr!(line, GenericNeedsArgs, n))
                }
                _ => {}
            },
            Type::Param(n) if self.const_kind(n).is_some() => {
                return Err(cerr!(
                    line,
                    ConstAsType,
                    name = crate::ast::written_param(n)
                ));
            }
            Type::App(Head::Decl(name), args) => {
                let d = (self.decl(name))
                    .ok_or_else(|| cerr!(line; crate::spelled::refused(name, args)))?;
                if d.type_params.len() != args.len() {
                    return Err(cerr!(
                        line,
                        TypeArity,
                        name,
                        want = d.type_params.len(),
                        got = args.len()
                    ));
                }
                for (i, (tp, a)) in d.type_params.iter().zip(args).enumerate() {
                    self.check_kind(&DeclName(name), i, tp, a, line)?;
                }
                for a in args.iter().filter_map(Arg::ty) {
                    self.ensure_type_exists(a, line)?;
                }
                for (tp, a) in d.type_params.iter().zip(args) {
                    let bs = d.type_bounds.get(&tp.name).into_iter().flatten();
                    for (b, a) in bs.filter_map(|b| Some((b, a.ty()?))) {
                        if !self.satisfies(a, b) {
                            let shown = DeclName(name);
                            return Err(cerr!(
                                line,
                                BoundUnsatisfied,
                                shown,
                                tp = &tp.name,
                                b,
                                concrete = a
                            ));
                        }
                    }
                }
                let fault = crate::limits::fault(ty, self);
                if let Some(rule) = fault.or_else(|| crate::limits::within(ty, self)) {
                    return Err(cerr!(line; rule));
                }
            }
            // A key implements `Hashable`: a built-in type where std/types/builtins
            // says so, a parameter by its bound, or a user type by its impl.
            // A user key that owns heap or a payload also implements `Eq`,
            // and the emitter calls both impls. Floats are refused by name.
            ref map_ty if let Some((key, val)) = map_ty.map_of() => {
                self.ensure_type_exists(key, line)?;
                self.ensure_type_exists(val, line)?;
                let hashable = Role::Hashable.name();
                match crate::types::resolve(key, self) {
                    t if crate::prelude::built_in(hashable, &t) => {}
                    Type::Param(p) | Type::App(Head::Param(p), _)
                        if self.param_has_bound(&p, hashable) => {}
                    shape @ (Type::Float | Type::Float32 | Type::Record(_) | Type::Enum(_)) => {
                        let Some(packs) = crate::types::key_packs(&shape, self) else {
                            return Err(cerr!(line, MapKeyFloat, key));
                        };
                        let member = |r: Role| self.impls.method(r.name(), key, r.member(0));
                        let hash = member(Role::Hashable);
                        if hash.is_none() && !self.has_impl(hashable, key) {
                            let part = self.lacking(Role::Hashable, key, true);
                            return Err(match part == *key {
                                true => cerr!(line, MapKeyNeedsHashable, key),
                                false => cerr!(line, MapKeyPart, key, part),
                            });
                        }
                        if !packs {
                            let eq = member(Role::Eq);
                            if eq.is_none() && !self.has_impl(Role::Eq.name(), key) {
                                return Err(cerr!(line, MapKeyNeedsEq, key));
                            }
                            self.dispatch(hash.into_iter().chain(eq));
                        }
                    }
                    _ => {
                        return Err(cerr!(line, MapKeyType, key));
                    }
                }
            }
            Type::App(Head::Intrinsic(k), args) => {
                for (i, (tp, a)) in k.params().iter().zip(args).enumerate() {
                    self.check_kind(k, i, tp, a, line)?;
                }
                for c in ty.children() {
                    self.ensure_type_exists(c, line)?;
                }
                let fault = vector::fault(ty, self).or_else(|| crate::limits::fault(ty, self));
                if let Some(rule) = fault {
                    return Err(cerr!(line; rule));
                }
            }
            Type::Record(fields) => {
                for f in fields {
                    self.ensure_type_exists(&f.ty, line)?;
                }
            }
            Type::Omit(base, keys) | Type::Pick(base, keys) => {
                self.ensure_type_exists(base, line)?;
                let fields = crate::types::record_fields(base, self)
                    .ok_or_else(|| cerr!(line, TransformerBaseNotRecord))?;
                for k in keys {
                    if !fields.iter().any(|f| &f.name == k) {
                        return Err(cerr!(line, TransformerFieldMissing, k));
                    }
                }
            }
            Type::Merge(a, b) => {
                self.ensure_type_exists(a, line)?;
                self.ensure_type_exists(b, line)?;
                if crate::types::record_fields(a, self).is_none()
                    || crate::types::record_fields(b, self).is_none()
                {
                    return Err(cerr!(line, MergeNeedsRecords));
                }
                if [a, b].iter().any(|t| crate::types::is_tuple(t, self)) {
                    return Err(cerr!(line, MergeTuple));
                }
            }
            Type::Partial(base) => {
                self.ensure_type_exists(base, line)?;
                if crate::types::record_fields(base, self).is_none() {
                    return Err(cerr!(line, PartialNeedsRecord));
                }
            }
            Type::Enum(vs) => {
                for v in vs {
                    for p in &v.payload {
                        self.ensure_type_exists(p, line)?;
                    }
                }
            }
            Type::Literal(l) if !l.fits() => {
                return Err(cerr!(line, IntOutOfRange, text = l.to_string()))
            }
            Type::Union(ms) => {
                for m in ms {
                    self.ensure_type_exists(m, line)?;
                }
                use crate::types::UnionFault::*;
                match crate::types::canonical_union(ms, self) {
                    Ok(_) => {}
                    Err(Member(m)) => return Err(cerr!(line, UnionMember, m)),
                    Err(Bases(a, ab, b, bb)) => return Err(cerr!(line, UnionBases, a, ab, b, bb)),
                }
            }
            // A `lazy T` stores a T, so T's rules apply through it.
            Type::Lazy(inner) => self.ensure_type_exists(inner, line)?,
            // The parser tags only names declared in `<...>` as parameters.
            Type::Param(n) if self.frame.borrow().unfixed.iter().any(|u| n == u) => {
                return Err(cerr!(line, UnfixedNamed, name = n));
            }
            Type::Param(_) => {}
            Type::Order(o) => {
                for p in &o.params {
                    self.ensure_type_exists(p, line)?;
                }
            }
            // A function type may not take a function value. The `extern` and
            // `gen` signature refusals sit at their own sites.
            Type::Fn(ptys, ret) => {
                for p in ptys {
                    if self.contains_fn(p) {
                        return Err(cerr!(line, FnTypeTakesFn));
                    }
                    self.ensure_type_exists(p, line)?;
                }
                self.ensure_type_exists(ret, line)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Returns every unknown type in a protocol's method signatures. An
    /// associated type arrives as a [`Type::Param`], which is admitted.
    fn check_protocol_decl(&self, p: &ProtocolDecl) -> Vec<Diagnostic> {
        let mut errs = Vec::new();
        let ctor = p.is_ctor();
        for (name, ty) in &p.sizes {
            if Kind::of_type(ty).int_type().is_none() {
                errs.push(cerr!(p.line, AssocSizeType, name, ty));
            }
        }
        for m in &p.methods {
            let ctors = (ctor.then(|| SELF.to_string()).into_iter())
                .chain(ctors_of(&m.type_params))
                .collect();
            let outer = std::mem::replace(&mut self.frame.borrow_mut().ctors, ctors);
            // A constructor protocol's member takes `self: Self<..>` or no
            // receiver, so every impl names its constructor once.
            let mixed = match &m.recv {
                Some(r) => ctor != matches!(&r.ty, Some(Type::App(Head::Param(n), _)) if n == SELF),
                None => false,
            };
            if mixed {
                let (protocol, name) = (&p.name, &m.name);
                errs.push(cerr!(m.line, CtorMixedProtocol, protocol, name));
            }
            if let Err(e) = self.check_bounds(&m.type_params, &m.type_bounds, m.line) {
                errs.push(e);
            }
            for t in m.types() {
                // A bare `Self` is the implementing type, which exists.
                let replaced;
                let t = match mentions_named(t, SELF) {
                    true => {
                        replaced = crate::types::with_self(t.clone(), &Type::Unit);
                        &replaced
                    }
                    false => t,
                };
                if let Err(e) = self.ensure_type_exists(t, m.line) {
                    errs.push(e);
                }
                walk_type(t, &mut |t| match t {
                    Type::Param(n) if p.sizes.iter().any(|(s, _)| n == s) => {
                        errs.push(cerr!(m.line, ConstAsType, name = n));
                    }
                    _ => {}
                });
            }
            for (k, t) in m.params.iter().enumerate() {
                let bounded = m.param_effects[k].is_some();
                if bounded && !matches!(*crate::types::resolved(t, self), Type::Fn(..)) {
                    let (name, param) = (&m.name, &m.names[k]);
                    errs.push(cerr!(m.line, EffectsOfNoFn, name, param));
                }
            }
            self.frame.borrow_mut().ctors = outer;
        }
        errs
    }

    /// Refuses a constructor parameter with no bound: the bound's impl
    /// says which argument of a value's constructor is the hole.
    /// Refuses a clause's bound that no call can meet: one on a name that is
    /// no type parameter, or naming no protocol.
    /// A public function's clauses name only what its callers may read: a
    /// private field of a parameter, or of the result, is refused. An impl's
    /// member is public wherever its type reaches.
    fn check_clause_fields(&self, f: &Function) -> Result<(), Diagnostic> {
        let public =
            f.exported || !f.export_to.is_empty() || crate::ast::owner_of(&f.name).is_some();
        if !public {
            return Ok(());
        }
        let ty_of = |n: &str, value: &Type| match n {
            "value" => Some(value.clone()),
            _ => f
                .params
                .iter()
                .find(|p| p.name.as_str() == n)
                .map(|p| p.ty.clone()),
        };
        let clauses = (f.params.iter())
            .filter_map(|p| p.clause.as_ref().map(|c| (c, &p.ty)))
            .chain(f.ret_clause.as_ref().map(|c| (c, &f.ret)));
        for (clause, value) in clauses {
            let mut found = None;
            crate::ast::each_expr_in(clause, &mut |e| {
                if let Expr::Field { expr, field, .. } = e {
                    if let Expr::Var { name, .. } = &**expr {
                        let ty = ty_of(name, value).map(|t| self.base_named(&t));
                        if let Some(Some(d)) = ty.map(|t| t.and_then(|n| self.decl(&n))) {
                            // A root's declaration is read by no other module.
                            let private = d.module.is_some() && d.private_field(field);
                            if found.is_none() && private {
                                found = Some((field.clone(), d.name.clone()));
                            }
                        }
                    }
                }
                true
            });
            if let Some((field, ty)) = found {
                let name = self.spellings.written(f.name.as_str());
                let ty = ty
                    .rsplit_once('$')
                    .map_or(ty.as_str(), |(_, t)| t)
                    .to_string();
                return Err(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ClausePrivateField,
                    name,
                    field,
                    ty
                ));
            }
        }
        Ok(())
    }

    /// The declaration `t` names, if it names one.
    fn base_named(&self, t: &Type) -> Option<String> {
        match t {
            Type::Named(n) | Type::App(Head::Decl(n), _) => Some(n.to_string()),
            _ => None,
        }
    }

    fn check_clause_bounds(&self, f: &Function) -> Result<(), Diagnostic> {
        let name = self.spellings.written(f.name.as_str());
        if f.ret_clause.as_ref().is_some_and(|r| r.mixed) {
            let span = f.name_span(self.spellings);
            return Err(cerr_at!(f.line, span, ClauseGuardsDiffer, name));
        }
        for (tp, bs) in f.clause_bounds.iter() {
            if !f.type_params.iter().any(|p| p.name == *tp) {
                return Err(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ClauseBoundNotParam,
                    name,
                    tp
                ));
            }
            let known = |b: &str| self.is_protocol(b) || crate::proved::std_protocol(b);
            if let Some(b) = bs.iter().map(|b| &b.protocol).find(|b| !known(b)) {
                return Err(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ClauseBoundUnknown,
                    name,
                    b
                ));
            }
        }
        Ok(())
    }

    /// Refuses a constructor parameter with no bound, and a bound that fixes
    /// what its protocol does not declare, fixes it twice, or fixes a type
    /// that does not exist.
    fn check_bounds(
        &self,
        tps: &[TypeParam],
        bounds: &crate::ast::Bounds,
        line: usize,
    ) -> Result<(), Diagnostic> {
        for (tp, b) in (bounds.iter()).flat_map(|(tp, bs)| bs.iter().map(move |b| (tp, b))) {
            let Some((assoc, _)) = b.fixes.first() else {
                continue;
            };
            let proto = &b.protocol;
            if tps.iter().any(|p| p.name == *tp && p.kind == Kind::Ctor) {
                return Err(cerr!(line, CtorBoundFixes, tp, proto, assoc));
            }
            let p = crate::prelude::declared_or(self.protocols, proto);
            for (i, (assoc, t)) in b.fixes.iter().enumerate() {
                if !p.is_some_and(|p| p.assoc.iter().any(|(a, _)| a == assoc)) {
                    return Err(cerr!(line, BoundFixesUnknown, tp, proto, assoc));
                }
                if b.fixes[..i].iter().any(|(a, _)| a == assoc) {
                    return Err(cerr!(line, BoundFixesTwice, tp, proto, assoc));
                }
                if let Some(Err(rule)) = p.map(|p| crate::types::assoc_takes(p, assoc, t)) {
                    return Err(cerr!(line; rule));
                }
                let Arg::Type(t) = t else { continue };
                let t = crate::types::with_self(t.clone(), &Type::Int);
                self.ensure_type_exists(&t, line)?;
            }
        }
        let bare = |tp: &&TypeParam| !bounds.contains_key(&tp.name);
        match tps.iter().filter(|tp| tp.kind == Kind::Ctor).find(bare) {
            Some(tp) => Err(cerr!(line, CtorUnbounded, tp = tp.name)),
            None => Ok(()),
        }
    }

    /// Returns every problem in a contract's members: an unknown
    /// member type, or a default that does not have the member's type (a `fn`
    /// member's return type).
    fn check_contract_decl(&self, c: &ContractDecl) -> Vec<Diagnostic> {
        let mut errs = Vec::new();
        for m in &c.members {
            let where_ = format!("contract `{}` member `{}`", c.name, m.name);
            match &m.kind {
                ContractMemberKind::Value { ty, default } => {
                    if let Err(e) = self.ensure_type_exists(ty, m.line) {
                        errs.push(e);
                        continue;
                    }
                    self.check_member_default(default.as_deref(), ty, &where_, m.line, &mut errs);
                }
                ContractMemberKind::Fn {
                    params,
                    ret,
                    default,
                    ..
                } => {
                    for p in params {
                        if let Err(e) = self.ensure_type_exists(p, m.line) {
                            errs.push(e);
                        }
                    }
                    if *ret != Type::Unit {
                        if let Err(e) = self.ensure_type_exists(ret, m.line) {
                            errs.push(e);
                            continue;
                        }
                    }
                    self.check_member_default(default.as_deref(), ret, &where_, m.line, &mut errs);
                }
            }
        }
        errs
    }

    /// Checks a contract member's default in an empty scope against the member
    /// type. A member type with a type parameter (`Query<T>`) admits any
    /// instantiation, so the default is checked but not compared.
    fn check_member_default(
        &self,
        default: Option<&Expr>,
        ty: &Type,
        where_: &str,
        line: usize,
        errs: &mut Vec<Diagnostic>,
    ) {
        let Some(d) = default else { return };
        let scope = Scope::closed();
        let open = type_mentions_param(ty);
        let expected = if open { None } else { Some(ty) };
        match self.expr(d, &scope, expected, None) {
            Err(e) => errs.push(e),
            Ok(vty) if !open && !self.coercible(&vty, ty) => {
                errs.push(cerr!(line, DefaultMismatch, where_, vty, ty))
            }
            Ok(_) => {}
        }
    }

    /// One hole of a quote: `hole` starts at its value, then glued, indent,
    /// line, from and to ([`crate::ast::QUOTE`]). A hole means what its type
    /// says: `Code` and `Name` splice verbatim, anything else scalar is one
    /// literal. A hole glued to a word (`help\{n}`) writes part of an
    /// identifier, so it takes a `Name`.
    fn quote_hole(
        &self,
        hole: &[Expr],
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<(), Diagnostic> {
        let code = Type::Named("Code".into());
        let name = Type::Named("Name".into());
        let t = self.base(&self.expr(&hole[0], scope, None, fn_ret)?);
        let int = |e: &Expr| match e {
            Expr::Int(n, _) => *n as usize,
            _ => 0,
        };
        let (glued, line, span) = (
            int(&hole[1]) == 1,
            int(&hole[3]),
            (int(&hole[4]), int(&hole[5])),
        );
        if glued && t != name && t != Type::Err {
            return Err(cerr_at!(line, span, QuoteGlued, t));
        }
        let elem = match &t {
            t if let Some(e) = t.array_of() => Some((e, true)),
            _ => crate::types::option_payload(&t).map(|e| (e, false)),
        };
        match elem {
            Some((e, true)) if *e == code => return Err(cerr_at!(line, span, QuoteSpliceArray)),
            Some((e, false)) if *e == code => return Err(cerr_at!(line, span, QuoteSpliceOption)),
            _ => {}
        }
        if !(t.is_scalar() || t == Type::Err || t == code || t == name) {
            return Err(cerr_at!(line, span, QuoteSplice, t));
        }
        Ok(())
    }

    /// Refuses `a`, argument `i` of `name`, unless it is of the kind of
    /// `tp`, the parameter it binds; a literal must fit the parameter's type.
    /// A const parameter keeps its own integer type: no constant widens.
    fn check_kind(
        &self,
        name: &dyn crate::rules::IntoHole,
        i: usize,
        tp: &TypeParam,
        a: &Arg,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let refuse = |got: String| {
            let want = kind_text(tp);
            Err(cerr!(line, KindMismatch, name, i = i + 1, got, want))
        };
        let same = |k: &Kind, refined: Option<&str>| {
            *k == tp.kind && (*k != Kind::Enum || refined == tp.refined.as_deref())
        };
        match a {
            Arg::Type(_) if tp.kind == Kind::Type => Ok(()),
            Arg::Bool(_) if tp.kind == Kind::Bool => Ok(()),
            Arg::Variant(e, _) if same(&Kind::Enum, Some(e)) => Ok(()),
            Arg::Type(_) => refuse(Kind::Type.to_string()),
            Arg::Bool(_) => refuse(Kind::Bool.to_string()),
            Arg::Variant(e, _) => refuse(format!("a variant of `{e}`")),
            Arg::Const(n) => match n.as_param() {
                // A renamed-apart parameter of a callee is solved, not scoped.
                Some(p) => {
                    let got = {
                        let frame = self.frame.borrow();
                        let c = frame.consts.iter().find(|c| c.name == *p);
                        c.filter(|c| !same(&c.kind, c.refined.as_deref()))
                            .map(kind_text)
                    };
                    got.map_or(Ok(()), refuse)
                }
                None if tp.kind == Kind::Type => refuse("a constant".to_string()),
                None if tp.kind.int_type().is_none() => refuse("an integer constant".to_string()),
                None => match self.check_const(n, tp, line)? {
                    Some(k) => refuse(k.to_string()),
                    None => Ok(()),
                },
            },
        }
    }

    /// Refuses the constant `n` unless it is in the range of `tp`'s kind. A
    /// closed term that is no constant divides by zero or overflows. Over
    /// parameters, returns the kind of one in scope that is not `tp`'s.
    fn check_const(
        &self,
        n: &Norm,
        tp: &TypeParam,
        line: usize,
    ) -> Result<Option<Kind>, Diagnostic> {
        let want = &tp.kind;
        if let Some(r) = crate::types::const_fault(n, tp, self) {
            return Err(cerr!(line; r));
        }
        match n.constant() {
            Some(_) => Ok(None),
            None => {
                let (mut other, mut stray) = (None, None);
                n.each_param(&mut |p| match self.const_kind(p) {
                    Some(k) if k != *want => {
                        other.get_or_insert(k);
                    }
                    Some(_) => {}
                    // A renamed-apart parameter of a callee is solved, not scoped.
                    None if crate::ast::written_param(p) != p => {}
                    None => {
                        stray.get_or_insert_with(|| p.clone());
                    }
                });
                match stray {
                    Some(name) => Err(cerr!(line, ConstNotParam, name)),
                    None => Ok(other),
                }
            }
        }
    }

    /// The kind of `name` when it is a const parameter in scope.
    /// Whether `name` is a constructor parameter in scope.
    fn is_ctor(&self, name: &str) -> bool {
        self.frame.borrow().ctors.iter().any(|c| c == name)
    }

    fn const_kind(&self, name: &str) -> Option<Kind> {
        let frame = self.frame.borrow();
        frame
            .consts
            .iter()
            .find(|tp| tp.name == name)
            .map(|tp| tp.kind.clone())
    }

    /// Refuses a parameter without a default after one with a default, and
    /// a default outside its parameter's range or of another kind, as the
    /// argument `i` of `name` would be. The const parameters are in scope. An
    /// integer default over a parameter of another integer kind is held to
    /// the range where an instance names it.
    fn check_type_params(
        &self,
        name: &str,
        tps: &[TypeParam],
        line: usize,
    ) -> Result<(), Diagnostic> {
        let mut defaulted = false;
        for (i, tp) in tps.iter().enumerate() {
            match &tp.default {
                Some(d) => {
                    defaulted = true;
                    match d {
                        Arg::Const(n) if tp.kind.int_type().is_some() => {
                            self.check_const(n, tp, line)?;
                        }
                        d => self.check_kind(&DeclName(name), i, tp, d, line)?,
                    }
                }
                None if defaulted => return Err(cerr!(line, DefaultNotTrailing, tp = &tp.name)),
                None => {}
            }
        }
        // A default is an argument, held to its parameter's bounds as a
        // written one is.
        if tps
            .iter()
            .filter_map(|tp| tp.default.as_ref())
            .any(|d| d.ty().is_some())
        {
            let mut args: Vec<Arg> = Vec::new();
            for tp in tps {
                let own: QuickMap<String, Bound> = (tps.iter().zip(&args))
                    .map(|(tp, a)| (tp.name.clone(), a.clone().into()))
                    .collect();
                args.push(match &tp.default {
                    Some(d) => crate::types::substitute_arg(d, &own),
                    None => tp.bound().arg().expect("a parameter is an argument"),
                });
            }
            let whole = Type::App(Head::Decl(name.to_string().into()), args.into());
            self.ensure_type_exists(&whole, line)?;
        }
        Ok(())
    }

    /// Checks a type declaration in its module, with its const parameters and
    /// its bounds in scope. An implied impl its fields rest on reads the private
    /// fields of that module.
    fn check_type_decl(&self, t: &TypeDecl) -> Result<(), Diagnostic> {
        let outer = std::mem::replace(
            &mut self.frame.borrow_mut().consts,
            consts_of(&t.type_params),
        );
        for (tp, b) in (t.type_bounds.iter()).flat_map(|(tp, bs)| bs.iter().map(move |b| (tp, b))) {
            if !self.is_protocol(&b.protocol) {
                return Err(cerr!(t.line, KindNotInteger, tp, kind = &b.protocol));
            }
        }
        let bounds = std::mem::replace(&mut self.frame.borrow_mut().bounds, t.type_bounds.clone());
        let here = std::mem::replace(&mut self.frame.borrow_mut().here, t.module.clone());
        let r = (self.check_type_params(&t.name, &t.type_params, t.line))
            .and_then(|()| self.check_type_decl_body(t));
        let mut frame = self.frame.borrow_mut();
        (frame.consts, frame.bounds, frame.here) = (outer, bounds, here);
        r
    }

    fn check_type_decl_body(&self, t: &TypeDecl) -> Result<(), Diagnostic> {
        if let Some(rule) = crate::limits::unread(t).or_else(|| crate::limits::mixed(t)) {
            return Err(cerr!(t.line; rule));
        }
        if t.limit.is_some() && !matches!(t.base, Type::Record(_) | Type::Enum(_)) {
            return Err(cerr!(t.line, LimitAlias, name = DeclName(&t.name)));
        }
        if t.predicate.is_some() && self.contains_fn(&t.base) {
            return Err(cerr!(t.line, FnTypeWhere));
        }
        // A failure names a rule by its type and name, or by its type and field.
        if let Some(rules) = &t.predicate {
            let mut taken: QuickSet<&str> = match &t.base {
                Type::Record(fields) => fields.iter().map(|f| f.name.as_str()).collect(),
                _ => QuickSet::default(),
            };
            if let Some(name) = rules.names().find(|n| !taken.insert(n)) {
                return Err(cerr!(t.line, RuleNameTaken, name, ty = DeclName(&t.name)));
            }
        }
        // A value type's rule reads `value` and each value parameter; its
        // uses are clauses of the sites that name it (`ctor::erase_values`).
        if crate::ctor::valued(t) {
            self.ensure_type_exists(&t.base, t.line)?;
            // A value parameter whose kind is a protocol, `m: Contains`, is a
            // value of a type parameter it bounds.
            let protocol = |tp: &TypeParam| match &tp.kind {
                Kind::Value(Type::Named(p)) if self.is_protocol(p) => {
                    Some((tp.name.clone(), vec![Bounded::plain(p.as_str())]))
                }
                _ => None,
            };
            let bounded: crate::ast::Bounds = t.type_params.iter().filter_map(protocol).collect();
            let binds =
                crate::types::predicate_binds(t)
                    .into_iter()
                    .map(|(n, ty, _)| match bounded.contains_key(&n) {
                        true => (n.clone(), Type::Param(n.into())),
                        false => (n, ty),
                    });
            let outer = std::mem::replace(&mut self.frame.borrow_mut().bounds, bounded.clone());
            let r = self.check_predicate(t, "refinement", binds);
            self.frame.borrow_mut().bounds = outer;
            return r;
        }
        // A record's `where` clause names its fields: a cross-field invariant
        // checked at construction.
        if let Type::Record(fields) = &t.base {
            let mut seen = crate::hash::QuickSet::default();
            for f in fields {
                if !seen.insert(&f.name) {
                    return Err(cerr!(
                        t.line,
                        DuplicateField,
                        field = f.name,
                        record = t.name
                    ));
                }
                // A prelude record (line 0) may hold a generation-only type,
                // `TypeArgNode.code` or `TypeInfo.annotations`: only generation
                // makes or reads one.
                let gen = || {
                    let mut gen_record = false;
                    crate::loader::type_heads(&f.ty, &mut |n| {
                        gen_record |= crate::prelude::is_gen_record(n) && self.decl(n).is_none()
                    });
                    gen_record || self.gen_only(&f.ty)
                };
                if t.line != 0 || !gen() {
                    self.ensure_type_exists(&f.ty, t.line)?;
                }
            }
            if positional(fields) && t.predicate.is_some() {
                return Err(cerr!(t.line, TupleRule, name = &t.name));
            }
            let binds = fields.iter().map(|f| (f.name.clone(), f.ty.clone()));
            self.check_predicate(t, "cross-field", binds)?;
            return Ok(());
        }
        // A refinement type is one type with one rule and one constructor; a
        // type parameter would make one for each instance.
        if let (Some(tp), true) = (t.type_params.first(), t.predicate.is_some()) {
            let name = DeclName(&t.name);
            return Err(cerr!(t.line, GenericRefinement, name, param = tp.name));
        }
        // An alias of a sum of the prelude or of a constructor the compiler
        // supplies: `type Vec4 = Array<Float32, 4>`. No backend lowers the rule
        // of a `where` over the rest.
        let ruled = crate::types::is_sum_alias(&t.base)
            || matches!(
                t.base.intrinsic(),
                Some(Intrinsic::Array | Intrinsic::ArrayN | Intrinsic::Map)
            );
        if ruled || t.predicate.is_none() && t.base.intrinsic().is_some() {
            self.ensure_type_exists(&t.base, t.line)?;
            if t.predicate.is_some() {
                let value = std::iter::once(("value".to_string(), t.base.clone()));
                self.check_predicate(t, "refinement", value)?;
            }
            return Ok(());
        }
        // A literal or a union `ctor::name_unions` left forms no type, and this
        // refuses it; a `where` over one falls to the scalar base refusal.
        if matches!(t.base, Type::Union(_) | Type::Literal(_)) && t.predicate.is_none() {
            return self.ensure_type_exists(&t.base, t.line);
        }
        // A function type alias is interchangeable with its structural form.
        if matches!(t.base, Type::Fn(..)) {
            self.ensure_type_exists(&t.base, t.line)?;
            return Ok(());
        }
        if matches!(
            t.base,
            Type::Omit(..) | Type::Pick(..) | Type::Merge(..) | Type::Partial(..)
        ) {
            if t.predicate.is_some() {
                return Err(cerr!(t.line, RecordWhere));
            }
            self.ensure_type_exists(&t.base, t.line)?;
            if crate::types::record_fields(&t.base, self).is_none() {
                return Err(cerr!(t.line, NotRecord, name = DeclName(&t.name)));
            }
            return Ok(());
        }
        // `std/sorting`'s types are compiler-known, and an alias of an order is
        // the order (`order::name`).
        if self.orders.known(&t.name).is_some() || matches!(t.base, Type::Order(_) | Type::Err) {
            return Ok(());
        }
        if !t.base.is_scalar() {
            let name = DeclName(&t.name);
            self.ensure_type_exists(&t.base, t.line)?;
            // `ctor::name_unions` wrote every other alias of an alias out.
            let mut chain = vec![t];
            while let Some(d) =
                crate::types::decl_name(&chain[chain.len() - 1].base).and_then(|n| self.decl(n))
            {
                if chain.iter().any(|c| c.name == d.name) {
                    return Err(cerr!(t.line, AliasLoop, name));
                }
                if d.predicate.is_some() && d.members.is_empty() {
                    return Err(cerr!(t.line, AliasOfRule, name, base = DeclName(&d.name)));
                }
                chain.push(d);
            }
            return Err(cerr!(t.line, ValidatedBaseNotScalar, name));
        }
        // A refinement sees `value` at the base type.
        self.check_predicate(
            t,
            "refinement",
            std::iter::once(("value".to_string(), t.base.clone())),
        )?;
        if crate::finite::matches_nothing(t) {
            let name = DeclName(&t.name);
            return Err(cerr!(t.line, EmptyRefinement, name));
        }
        Ok(())
    }

    /// Checks annotation `a` on `on`: it sits on a member `on` declares, and it
    /// is a literal of constants of an imported record type whose fields have a
    /// JSON form, which one of `program`'s reflectors or a generator
    /// annotation beside it reads.
    fn check_annotation(
        &self,
        on: Annotated,
        a: &Annotation,
        program: &Program,
    ) -> Result<(), Diagnostic> {
        let refuse = |rule: Rule| Err(cerr!(a.line; rule).at(a.col, a.col));
        let name = DeclName(a.name());
        if let (Annotated::Type(t), Some(member)) = (on, &a.member) {
            let field = crate::types::record_fields(&t.base, self)
                .is_some_and(|fs| fs.iter().any(|f| &f.name == member));
            if !field {
                return refuse(rule!(
                    AnnotationMember,
                    name,
                    member,
                    decl = DeclName(&t.name)
                ));
            }
        }
        let Some((d, Type::Record(fields))) = self.decl(name.0).map(|d| (d, &d.base)) else {
            return refuse(rule!(AnnotationKind, name));
        };
        if d.module == *on.module() || d.line == 0 {
            return refuse(rule!(AnnotationLocal, name));
        }
        for f in fields {
            if let Err(ty) = crate::codec::decodable(&f.ty, self) {
                return refuse(rule!(AnnotationFieldType, name, field = f.name, ty));
            }
        }
        match &a.expr {
            Expr::StructLit {
                fields: written, ..
            } => {
                self.expr(&a.expr, &Scope::closed(), None, None)?;
                let constant = |(n, e): &&(String, Expr)| {
                    (fields.iter().find(|f| f.name == *n))
                        .is_some_and(|f| crate::codec::constant(e, &f.ty, self).is_some())
                };
                if let Some((field, e)) = written.iter().find(|w| !constant(w)) {
                    let line = e.line().max(a.line);
                    return Err(cerr!(line, AnnotationNotConstant, name, field));
                }
            }
            Expr::Var { .. } => {
                if let Some(f) = fields.first() {
                    return refuse(rule!(MissingField, field = f.name, name));
                }
            }
            _ => return refuse(rule!(AnnotationArgs, name)),
        }
        // The module declaring the record reads it: by a generator annotation
        // on the same type or on one that names it, whose generator is handed
        // both, or by a reflection of this module, which lists its exports.
        let Some(home) = &d.module else {
            return refuse(rule!(AnnotationUnread, name));
        };
        let beside = match on {
            Annotated::Type(t) => {
                let reads = |t: &TypeDecl| {
                    let mut gens = t.annotations.iter().filter_map(|a| a.generator.as_ref());
                    gens.any(|g| *g.module == **home)
                };
                let of = |u: &&TypeDecl| reads(u) && crate::types::names_type(u, &t.name, self);
                reads(t) || program.type_decls.iter().any(|u| of(&u))
            }
            // The editor reads one on a translator, a `gen fn` that takes a type of `home`
            // (`vyrn_lower::runs_on`).
            Annotated::Fn(f) => {
                f.is_gen
                    && f.params.first().is_some_and(|p| match &p.ty {
                        Type::Named(n) => self
                            .decl(n)
                            .is_some_and(|t| t.module.as_ref() == Some(home)),
                        _ => false,
                    })
            }
        };
        let reflected = program.reflectors.contains(home);
        match (beside || reflected && on.exported(), reflected) {
            (true, _) => Ok(()),
            (false, true) => refuse(rule!(AnnotationUnlisted, name, decl = DeclName(on.name()))),
            (false, false) => refuse(rule!(AnnotationUnread, name)),
        }
    }

    /// Checks a type's `where` predicate: Bool in a scope holding only
    /// `binds`, and each call one of a `-> Bool` function of the declaring
    /// module or a `-> Bool` intrinsic that reads its arguments, whose
    /// arguments are binds.
    /// `check_comptime_purity` holds the callee pure. `kind` names it in a
    /// refusal ("cross-field" or "refinement").
    fn check_predicate(
        &self,
        t: &TypeDecl,
        kind: &str,
        binds: impl Iterator<Item = (String, Type)>,
    ) -> Result<(), Diagnostic> {
        let Some(pred) = &t.predicate else {
            return Ok(());
        };
        let decl = DeclName(&t.name);
        let binds: Vec<(String, Type)> = binds.collect();
        let is_bind =
            |a: &Expr| matches!(a, Expr::Var { name, .. } if binds.iter().any(|(b, _)| b == name));
        let allowed = |c: &Expr| match c {
            Expr::Call { name, args, .. } => {
                let reads = |f: &Function| {
                    f.is_intrinsic && f.params.iter().all(|p| p.capability == Capability::Read)
                };
                (self.declared(name))
                    .is_some_and(|f| (f.module == t.module || reads(f)) && f.ret == Type::Bool)
                    && args.iter().all(is_bind)
            }
            _ => false,
        };
        if !consteval::calls(pred).is_some_and(|cs| cs.into_iter().all(allowed)) {
            return Err(cerr!(t.line, PredicateCalls, kind, name = decl));
        }
        let mut scope = Scope::closed();
        for (name, ty) in binds {
            scope[0].insert(
                name,
                Binding {
                    ty,
                    mutable: false,
                    at: (0, 0),
                },
            );
        }
        let pty = self.expr(pred, &scope, None, None)?;
        if self.base(&pty) != Type::Bool {
            return Err(cerr!(t.line, PredicateNotBool, kind, name = decl, pty));
        }
        Ok(())
    }

    // ---- functions / statements ----------------------------------------

    /// Whether the current function's parameter `t` carries a bound that
    /// grants `bound` ([`crate::prelude::grants`]), whatever it fixes.
    fn param_has_bound(&self, t: &str, bound: &str) -> bool {
        let frame = self.frame.borrow();
        let declared = self.protocol_methods.declared;
        (frame.bounds.get(t)).is_some_and(|bs| {
            bs.iter()
                .any(|b| crate::prelude::grants(declared, &b.protocol, bound))
        })
    }

    /// Whether no bound of the current function's parameter `t` that grants
    /// `protocol` fixes a type.
    fn grants_plainly(&self, t: &str, protocol: &str) -> bool {
        let grants = |b: &Bounded| crate::prelude::grants(self.protocols, &b.protocol, protocol);
        let frame = self.frame.borrow();
        let mut bounds = frame.bounds.get(t).into_iter().flatten();
        bounds.all(|b| b.fixes.is_empty() || !grants(b))
    }

    /// What each bound of the current function's parameter `t` that grants
    /// `protocol` fixes its associated types to ([`fixed_by`]), without
    /// repeats: `V: Mul + Mul<Other = K>` holds two.
    fn param_fixes(&self, t: &str, protocol: &str) -> Vec<QuickMap<String, Bound>> {
        let Some(p) = crate::prelude::declared_or(self.protocols, protocol) else {
            return Vec::new();
        };
        let me = Type::Param(t.into());
        let frame = self.frame.borrow();
        let mut out: Vec<QuickMap<String, Bound>> = Vec::new();
        for b in frame.bounds.get(t).into_iter().flatten() {
            if crate::prelude::grants(self.protocols, &b.protocol, protocol) {
                let fixes = fixed_by(&b.fixes, p, &me);
                if !out.contains(&fixes) {
                    out.push(fixes);
                }
            }
        }
        out
    }

    /// What each impl of `protocol` for `ty` fixes its associated types to:
    /// the program's impls, and std/types/builtins' for a built-in type.
    fn impl_fixes(&self, ty: &Type, protocol: &str) -> Vec<QuickMap<String, Bound>> {
        let Some(p) = crate::prelude::declared_or(self.protocols, protocol) else {
            return Vec::new();
        };
        let base = self.base(ty);
        let read = |imp: &ImplBlock, ty: &Type| {
            (crate::types::assoc_of(p, imp).into_iter())
                .filter_map(|(a, t)| match t {
                    Bound::Type(t) => Some((a, Bound::Type(crate::types::under_head(imp, ty, &t)))),
                    Bound::Const(n) => {
                        let n = crate::types::const_under_head(imp, ty, &n);
                        Some((a, Bound::Const(n)))
                    }
                    _ => None,
                })
                .collect()
        };
        let mut out: Vec<QuickMap<String, Bound>> = Vec::new();
        let on = match *ty == base {
            true => vec![ty],
            false => vec![ty, &base],
        };
        for t in on {
            let Some(k) = crate::types::type_key(t) else {
                continue;
            };
            let impls = self.impls.all(protocol, &k);
            out.extend(
                impls
                    .filter(|i| dispatches_on(&i.ty, self.types))
                    .map(|i| read(i, t)),
            );
        }
        let key =
            crate::types::built_in_key(&base).filter(|_| crate::prelude::built_in(protocol, &base));
        if let Some(key) = key {
            let of = |i: &&ImplBlock| i.protocol == protocol && crate::types::serves(&i.ty, key);
            let impls = crate::prelude::built_in_impls_of(protocol).iter();
            out.extend(impls.filter(of).map(|i| read(i, &base)));
        }
        out
    }

    /// Whether the constructor `c` implements the constructor protocol
    /// `bound`: by an impl of its head, or by a bound of the constructor
    /// parameter it is.
    fn ctor_satisfies(&self, c: &Ctor, bound: &str) -> bool {
        match &c.head {
            Head::Param(f) => self.param_has_bound(f, bound),
            h => crate::types::type_key(&Type::App(h.clone(), Args::NONE))
                .is_some_and(|k| self.implements(bound, &k)),
        }
    }

    /// Whether a type satisfies the bound `b`: it implements the protocol and
    /// each one that requires, with every associated type fixed as `b` fixes
    /// it.
    fn satisfies(&self, ty: &Type, b: &Bounded) -> bool {
        let base = self.base(ty);
        self.type_satisfies(ty, &base, &b.protocol, &b.fixes, self.protocols.len() + 64)
    }

    fn type_satisfies(
        &self,
        ty: &Type,
        base: &Type,
        bound: &str,
        fixes: &[(String, Arg)],
        fuel: usize,
    ) -> bool {
        let requires = || {
            fuel > 0
                && (crate::prelude::required(self.protocols, bound))
                    .all(|r| self.type_satisfies(ty, base, r, fixes, fuel - 1))
        };
        let param = matches!(base, Type::Param(_));
        let plain = match base {
            // Bounds that fix nothing grant each protocol at its defaults.
            Type::Param(p) => (self.frame.borrow().bounds.get(p))
                .is_some_and(|bs| bs.iter().all(|b| b.fixes.is_empty())),
            _ => crate::prelude::built_in(bound, base),
        };
        if fixes.is_empty() && (plain || !crate::prelude::fixes_any(self.protocols, bound)) {
            return self.implements_bound(ty, base, bound);
        }
        if fixes.is_empty() && !param {
            return self.implements_bound(ty, base, bound) && requires();
        }
        let Some(p) = crate::prelude::declared_or(self.protocols, bound) else {
            return self.implements_bound(ty, base, bound);
        };
        let wanted = fixed_by(fixes, p, ty);
        // `V: Mul<Other = V>` asks what `V: Mul` does.
        let defaults = wanted == fixed_by(&[], p, ty);
        let own = match base {
            Type::Param(t) => self.param_fixes(t, bound),
            _ if defaults => Vec::new(),
            _ => self.impl_fixes(ty, bound),
        };
        let agrees = |has: &QuickMap<String, Bound>| {
            wanted
                .iter()
                .all(|(a, t)| has.get(a).is_some_and(|h| h == t))
        };
        let met = match param || !defaults {
            true => own.iter().any(agrees),
            false => self.implements_bound(ty, base, bound),
        };
        met && requires()
    }

    /// Whether `ty`, of base `base`, implements `bound` at the defaults of
    /// its associated types.
    fn implements_bound(&self, ty: &Type, base: &Type, bound: &str) -> bool {
        let order = self.orders.known(bound) == Some(crate::order::Known::Order);
        match base {
            // A parameter satisfies the bounds it carries: the impl is
            // selected per specialization.
            Type::Param(p) => self.param_has_bound(p, bound),
            // Only `Asc`, `Desc` and `Then` make an order; no impl does.
            t if order => matches!(t, Type::Order(_)),
            // A protocol: satisfied if the type implements it, in the program
            // or, for a built-in type, in std/types/builtins. An impl's type has
            // what the protocol requires (`ImplLacksRequired`), which a
            // generic body may call, so an implied one is asked for here; a
            // `T: Hashable` key that owns heap or a payload is compared
            // through `Eq`, so such a user type needs both impls.
            _ => {
                let compares = bound == Role::Hashable.name()
                    && crate::types::key_packs(base, self) != Some(true);
                (bound != Role::Copy.name() && crate::prelude::built_in(bound, base))
                    || (self.conforms(ty, base, bound)
                        && (!compares || self.conforms(ty, base, Role::Eq.name())))
            }
        }
    }

    /// Whether `ty` has an impl of `bound`: a declared one whose own bounds
    /// `ty`'s arguments meet, or, where it declares none, an implied one.
    fn conforms(&self, ty: &Type, base: &Type, bound: &str) -> bool {
        // A tuple's implied impl is none of a type that names the tuple.
        let declared = [ty, base].into_iter().find_map(|t| {
            let key = crate::types::type_key(t)?;
            (self.impls.get(bound, &key)).filter(|i| t == ty || !i.implied)
        });
        match declared {
            Some(i) => {
                self.declares_an_impl(ty, base, bound)
                    && (i.type_bounds.iter().next().is_none() || self.has_impl(bound, ty))
                    && crate::prelude::required(self.protocols, bound).all(|r| self.has_impl(r, ty))
            }
            None => self.has_impl(bound, ty),
        }
    }

    /// Whether `ty` or its base declares an `impl <bound>`. The type's own key
    /// comes first: a record type resolves to a `Type::Record`, which has no
    /// key. The base serves a plain alias (`type Meters = Int64`), and a
    /// refinement where no member can make a value its rule does not hold for.
    fn declares_an_impl(&self, ty: &Type, base: &Type, bound: &str) -> bool {
        let declares = |t| {
            crate::types::type_key(t).is_some_and(|k| {
                let mut impls = self.impls.all(bound, &k);
                impls.any(|i| dispatches_on(&i.ty, self.types) && self.is_default(bound, i))
            })
        };
        let ruled = || crate::types::ruled(ty, self);
        declares(ty) || (declares(base) && (!ruled() || self.only_reads_self(bound)))
    }

    /// Whether each member of `protocol` takes `Self` to read or consume and
    /// answers it, if at all, as its whole result, which the call's boundary
    /// checks. A `modify` or a `Self` inside another type has no such check.
    fn only_reads_self(&self, protocol: &str) -> bool {
        let Some(p) = self.protocols.iter().find(|p| p.name == protocol) else {
            return true;
        };
        let own = |t: &Type| matches!(t, Type::Named(n) if n == SELF);
        let within = |t: &Type| mentions_named(t, SELF);
        p.methods.iter().all(|m| {
            let writes = |(t, c): (&Type, &Capability)| *c == Capability::Modify && within(t);
            m.recv_cap() != Capability::Modify
                && !m.params.iter().zip(&m.param_caps).any(writes)
                && m.params
                    .iter()
                    .chain([&m.ret])
                    .all(|t| own(t) || !within(t))
        })
    }

    /// Whether `imp` fixes each associated type of `protocol` with a default
    /// to that default: `T: Mul` grants `T * T`, a `T`, which `impl Mul for
    /// Vec3` by a `Float64` does not give.
    fn is_default(&self, protocol: &str, imp: &ImplBlock) -> bool {
        let Some(p) = crate::prelude::declared_or(self.protocols, protocol) else {
            return true;
        };
        if p.assoc.iter().all(|(_, d)| d.is_none()) {
            return true;
        }
        let fixed = crate::types::assoc_of(p, imp);
        p.assoc.iter().all(|(a, d)| match (d, fixed.get(a)) {
            (Some(d), Some(Bound::Type(t))) => *t == crate::types::with_self(d.clone(), &imp.ty),
            _ => true,
        })
    }

    /// Refuses a default before a parameter without one, and one of a `modify`
    /// parameter. Each default's type is its short function's to check.
    fn check_defaults(&self, f: &Function) -> Result<(), Diagnostic> {
        for (i, p) in f.params.iter().enumerate() {
            if p.default.is_none() {
                continue;
            }
            let (name, at) = (&p.name, (p.col, p.col + p.name.chars().count()));
            if p.capability == Capability::Modify {
                return Err(cerr_at!(p.line, at, DefaultModify, name));
            }
            if let Some(later) = f.params[i..].iter().find(|q| q.default.is_none()) {
                let later = &later.name;
                return Err(cerr_at!(p.line, at, DefaultBeforeRequired, name, later));
            }
        }
        Ok(())
    }

    /// Whether `ty`, or the type it is another name of, may cross an `extern` boundary.
    fn crosses(&self, ty: &Type, allow_unit: bool) -> bool {
        let named = crate::types::chained(ty, self);
        extern_abi_type_ok(named.as_ref().unwrap_or(ty), allow_unit)
    }

    /// Refuses an `extern` signature type outside the host ABI:
    /// integers, floats, `Bool`, `String`, `Array<UInt8>`, and `Unit` as a return. The first
    /// refusal is the `Err`; the rest stay in `errors`.
    fn check_extern_sig(&self, f: &Function) -> Result<(), Diagnostic> {
        self.errors.borrow_mut().clear();
        for p in &f.params {
            if !self.crosses(&p.ty, false) {
                self.errors.borrow_mut().push(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ExternParamType,
                    func = f.name,
                    param = p.name,
                    ty = p.ty
                ));
            }
            // The JS caller frees a byte block argument when the call returns
            // (`wasi-min.js`), so `consume` would deliver a dangling pointer.
            if matches!(p.capability, Capability::Consume) && p.ty.is_bytes() {
                self.errors.borrow_mut().push(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ExternConsume,
                    func = f.name,
                    param = p.name
                ));
            }
        }
        if !self.crosses(&f.ret, true) {
            self.errors.borrow_mut().push(cerr_at!(
                f.line,
                f.name_span(self.spellings),
                ExternReturnType,
                name = f.name,
                ret = f.ret
            ));
        }
        self.first_error()
    }

    /// Checks every global in declaration order and records its type in
    /// `self.globals`. An initializer sees only earlier globals. A failed one
    /// binds as `Type::Err` and joins `refused`. Returns how many diagnostics
    /// the initializers gave.
    fn check_globals(
        &self,
        program: &Program,
        out: &mut Vec<Diagnostic>,
        refused: &mut QuickSet<String>,
    ) -> usize {
        let before = out.len();
        // No initializer may call an `extern` function (the host is not ready
        // before `main`) or a protocol method. An ordinary function is legal
        // only from another module, which initializes first.
        let mut forbidden: QuickSet<String> = program
            .functions
            .iter()
            .filter(|f| f.is_extern || f.is_export_extern)
            .map(|f| f.name.to_string())
            .collect();
        for p in &program.protocols {
            for m in &p.methods {
                forbidden.insert(m.name.clone());
            }
        }
        let fn_module: QuickMap<&str, &Option<Name>> = program
            .functions
            .iter()
            .filter(|f| !f.is_extern && !f.is_export_extern)
            .map(|f| (f.name.as_str(), &f.module))
            .collect();
        let all_globals: QuickSet<&str> = program.globals.iter().map(|g| g.name.as_str()).collect();
        let mut ready: QuickSet<String> = QuickSet::default();
        for (i, g) in program.globals.iter().enumerate() {
            self.reading(SourceBody::Global(i as u32));
            // The initializer reads its own module's private fields.
            self.frame.borrow_mut().here = g.module.clone();
            // A literal initializer's range error names the global's line.
            *self.stmt_line.borrow_mut() = g.line;
            let bty = self.unit(|| -> Result<Type, Diagnostic> {
                if let (Some(_), None, Some(ty)) = (g.held, &g.module, &g.ty) {
                    self.ensure_type_exists(ty, g.line)?;
                    return match self.contains_scoped(ty) {
                        true => Err(cerr!(g.line, ScopedState, ty)),
                        false => Ok(ty.clone()),
                    };
                }
                // Before typing, so the refusal names the call or read.
                init_restrictions(
                    &g.init,
                    &forbidden,
                    &fn_module,
                    &g.module,
                    &all_globals,
                    &ready,
                    &g.name,
                    g.line,
                )?;
                if let Some(declared) = &g.ty {
                    self.ensure_type_exists(declared, g.line)?;
                }
                // `self.globals` holds exactly the earlier globals here.
                let scope = Scope::open();
                let vty = self.expr(&g.init, &scope, g.ty.as_ref(), None)?;
                if self.base(&vty) == Type::Unit {
                    return Err(cerr!(g.line, GlobalUnit, name = DeclName(&g.name)));
                }
                let held = g.ty.as_ref().unwrap_or(&vty);
                if self.contains_scoped(held) {
                    return Err(cerr!(g.line, ScopedState, ty = held));
                }
                if let Some(declared) = &g.ty {
                    if !self.coercible(&vty, declared) {
                        return Err(cerr!(
                            g.line,
                            InitMismatch,
                            name = DeclName(&g.name),
                            declared,
                            vty
                        ));
                    }
                    self.prove_coercion(&g.init, declared, g.line)?;
                    if g.setting {
                        let types = self.types;
                        if !crate::settings::settable(declared, &|n| {
                            Some(types.get(n)?.1.base.clone())
                        }) {
                            let ty = declared;
                            return Err(cerr!(g.line, SettingType, name = DeclName(&g.name), ty));
                        }
                        if !crate::settings::constant(&g.init) {
                            return Err(cerr!(g.line, SettingDefault, name = DeclName(&g.name)));
                        }
                    }
                }
                Ok(g.ty.clone().unwrap_or_else(|| self.slot(vty, g.mutable)))
            });
            let binding = match bty {
                Ok(t) => Binding {
                    ty: t,
                    mutable: g.mutable,
                    at: (0, 0),
                },
                Err(s) => {
                    out.extend(s.map(|d| d.in_file(g.module.clone())));
                    refused.insert(g.name.clone());
                    Binding {
                        ty: Type::Err,
                        mutable: g.mutable,
                        at: (0, 0),
                    }
                }
            };
            // A block lambda in the initializer checks its statements into
            // `errors`, which the first function's check clears (#554). A
            // refused statement there refuses the binding and drops its type.
            let lambda: Vec<Diagnostic> = self.errors.borrow_mut().drain(..).collect();
            if !lambda.is_empty() {
                refused.insert(g.name.clone());
                let key = g.init.id();
                if let Some(r) = &mut self.acc.borrow_mut().record {
                    r.node_types.remove(&key);
                }
            }
            out.extend(lambda.into_iter().map(|d| d.in_file(g.module.clone())));
            let decl = DeclId::nth(DeclKind::Global, i);
            self.globals
                .borrow_mut()
                .insert(g.name.clone(), (decl, binding));
            ready.insert(g.name.clone());
        }
        self.reader.set(None);
        out.len() - before
    }

    /// Types `f`'s signature and body as the reader `body`, and hands back
    /// what that added: its diagnostics, each in `f`'s file, its part of the
    /// record and its read rows. In a
    /// body, errors accumulate per statement in `errors`; `function` returns
    /// the first and this drains the rest. Within one expression the check
    /// is first-error.
    fn signature_and_body(&self, body: SourceBody, f: &Function) -> Typed {
        self.reading(body);
        // Signature validation runs outside `function()` and must accept a
        // `Code` type in a `gen fn` signature.
        self.enter(Frame::of(f, self.host));
        let r = (|| -> Result<(), Diagnostic> {
            self.check_type_params(&f.name, &f.type_params, f.line)?;
            self.check_bounds(&f.type_params, &f.type_bounds, f.line)?;
            self.check_clause_bounds(f)?;
            self.check_clause_fields(f)?;
            self.check_defaults(f)?;
            for p in &f.params {
                // A function value cannot cross the host boundary, nor a
                // generation-time signature.
                // `foreign::expand` wrote the one that a library calls.
                let host = f.is_extern && f.foreign.is_none() || f.is_export_extern;
                if host && self.contains_fn(&p.ty) {
                    return Err(cerr_at!(f.line, f.name_span(self.spellings), ExternTakesFn));
                }
                if f.is_gen && self.contains_fn(&p.ty) {
                    return Err(cerr_at!(f.line, f.name_span(self.spellings), GenTakesFn));
                }
                if p.effects.is_some()
                    && !matches!(
                        *crate::types::resolved(&p.ty, self),
                        Type::Fn(..) | Type::Param(_)
                    )
                {
                    return Err(cerr_at!(
                        f.line,
                        f.name_span(self.spellings),
                        EffectsOfNoFn,
                        name = DeclName(&f.name),
                        param = p.name
                    ));
                }
                // A value type's constructor takes each value argument at the
                // kind its declaration states, which a site's argument meets.
                if crate::ctor::valued_param(f, p) {
                    continue;
                }
                self.ensure_type_exists(&p.ty, f.line)?;
            }
            if (f.is_extern || f.is_export_extern) && self.contains_fn(&f.ret) {
                return Err(cerr_at!(
                    f.line,
                    f.name_span(self.spellings),
                    ExternReturnsFn
                ));
            }
            if f.is_gen && self.contains_fn(&f.ret) {
                return Err(cerr_at!(f.line, f.name_span(self.spellings), GenReturnsFn));
            }
            self.ensure_type_exists(&f.ret, f.line)?;
            crate::core::check::clauses(f, self, self.orders)
                .map_err(|(p, rule)| on_name(cerr!(p.line; rule), p.col))?;
            crate::core::check::Ensures::of(f, self, self.orders, &f.name)
                .map_err(|(line, rule)| cerr!(line; rule))?;
            let opaque = crate::core::check::opaques(f, self, self.orders)
                .map_err(|(line, rule)| cerr!(line; rule))?;
            for (k, o) in &opaque {
                let line = match k {
                    Some(k) => f.params[*k].line,
                    None => (f.ret_clause.as_ref()).map_or(f.line, |e| e.line().max(f.line)),
                };
                self.predicates(std::slice::from_ref(o), line)?;
            }
            let implied = crate::core::check::implications(f, self, self.orders)
                .map_err(|(line, rule)| cerr!(line; rule))?;
            for i in &implied {
                let line = (f.ret_clause.as_ref()).map_or(f.line, |e| e.line().max(f.line));
                self.predicates(&i.when, line)?;
                self.predicates(&i.then, line)?;
            }
            crate::core::check::requirements(f, self, self.orders)
                .map_err(|(line, rule)| cerr!(line; rule))?;
            crate::core::check::guarantees(f, self, self.orders)
                .map_err(|(line, rule)| cerr!(line; rule))?;
            // An `extern` import has no body; an `export extern` has one. Both
            // signatures must fit the host ABI.
            if f.is_extern {
                // `foreign::expand` judged a C signature as written.
                if f.foreign.is_none() {
                    self.check_extern_sig(f)?;
                }
            } else {
                if f.is_export_extern {
                    self.check_extern_sig(f)?;
                }
                self.function(f)?;
            }
            Ok(())
        })();
        let mut diags: Vec<Diagnostic> = r.err().into_iter().collect();
        diags.append(&mut self.errors.borrow_mut());
        let diags = (diags.into_iter()).map(|d| d.in_file(f.module.clone()));
        self.taken(diags.collect())
    }

    /// Refuses the first opaque atom of a clause on `line` whose call names no
    /// declared function that takes its arguments as `read` parameters and
    /// answers `Bool`.
    fn predicates(
        &self,
        opaque: &[crate::core::check::Stated],
        line: usize,
    ) -> Result<(), Diagnostic> {
        for o in opaque {
            let crate::core::check::Head::Call(name, _) = &o.atom.head else {
                continue;
            };
            let why = match self.declared(name) {
                None if name == crate::core::check::DECREASES.trim_start_matches('@') => {
                    return Err(cerr!(line, MeasureInside));
                }
                None => Some("which no function declares".to_string()),
                Some(g) if g.params.len() != o.atom.args.len() => Some(format!(
                    "with {} arguments, and it takes {}",
                    o.atom.args.len(),
                    g.params.len()
                )),
                Some(g) if ![Type::Bool, Type::PROP].contains(&self.base(&g.ret)) => {
                    Some(format!("which answers `{}`", g.ret))
                }
                Some(g) => (g.params.iter())
                    .find(|p| p.capability != Capability::Read)
                    .map(|p| format!("whose parameter `{}` is `{}`", p.name, p.capability.word())),
            };
            if let Some(why) = why {
                let name = DeclName(name);
                return Err(cerr!(line; rule!(OpaquePredicate, name, why)));
            }
        }
        Ok(())
    }

    /// Takes what this checker accumulated, as one body's [`Typed`] with
    /// `diags`, and leaves the accumulation empty.
    fn taken(&self, diags: Vec<Diagnostic>) -> Typed {
        let mut acc = self.acc.borrow_mut();
        let empty = Typed::empty(acc.record.is_some());
        Typed {
            diags,
            ..std::mem::replace(&mut *acc, empty)
        }
    }

    /// Puts back an accumulation [`Checker::taken`] took, over an empty one.
    fn put(&self, t: Typed) {
        *self.acc.borrow_mut() = t;
    }

    /// Adds one body's [`Typed`] to this checker's accumulation, as typing
    /// it here would have, and returns its diagnostics.
    fn absorb(&self, mut t: Typed) -> Vec<Diagnostic> {
        let diags = std::mem::take(&mut t.diags);
        self.acc.borrow_mut().extend(t);
        diags
    }

    /// Types `f`'s body. A given body was typed in its module's own load.
    fn function(&self, f: &Function) -> Result<(), Diagnostic> {
        match &f.body {
            Body::Written(b) => self.function_body(f, b),
            Body::Given(_) => Ok(()),
        }
    }

    /// Records the binder the root's name occurrence `id` at `line` names
    /// ([`Binders::uses`]), when the editor asked. A binder a desugar made
    /// has no position, and an expansion's node is spelled at its projection.
    fn note_use(&self, scope: &Scope, name: &str, line: usize, id: Id) {
        let expanded = id.0.unit() >= NodeId::EXPANDED;
        if !self.notes() || id.col() == 0 || expanded {
            return;
        }
        let at = match scope.iter().rev().find_map(|f| f.get(name)) {
            Some(b) if b.at.1 == 0 => return,
            Some(b) => Some(b.at),
            None => None,
        };
        self.acc
            .borrow_mut()
            .uses
            .entry((line, id.col()))
            .or_insert(at);
    }

    /// Whether the editor asked what the root's names stand for and the frame
    /// is one of its bodies.
    fn notes(&self) -> bool {
        self.record_uses && self.frame.borrow().in_root
    }

    /// Records that the member spelled at `line` and the slot `id` is read on
    /// `ty` ([`Members::on`]).
    fn note_member(&self, ty: &Type, line: usize, id: Id) {
        if self.notes() && id.col() != 0 && id.0.unit() < NodeId::EXPANDED {
            let on = &mut self.acc.borrow_mut().members.on;
            on.entry((line, id.col())).or_insert_with(|| ty.clone());
        }
    }

    /// Records what the dot call `e` is read on: its receiver's type, or the
    /// type whose impl answers for it.
    fn note_method(&self, e: &Expr) {
        let Expr::Call {
            name,
            args,
            form,
            line,
            id,
            ..
        } = e
        else {
            return;
        };
        if !self.notes() || !form.has_receiver() {
            return;
        }
        let acc = self.acc.borrow();
        let Some(r) = &acc.record else { return };
        let Some(ty) = args.first().and_then(|a| r.node_types.get(&a.id())) else {
            return;
        };
        let ty = ty.clone();
        let owned = r.owned.contains_key(&id.0);
        drop(acc);
        let via = match form {
            CallForm::Protocol(p) => Some(p.as_str()),
            _ => None,
        };
        let on = match owned {
            true => None,
            false => self.impls.read_as(&ty, self, name, via),
        };
        self.note_member(on.as_deref().unwrap_or(&ty), *line, *id);
    }

    /// Records that the value or binder at `at` stands for `field` of the
    /// record `of` ([`Members::fields`]).
    fn note_field(&self, of: &str, field: &str, at: (usize, usize)) {
        if self.notes() && at.1 != 0 {
            let fields = &mut self.acc.borrow_mut().members.fields;
            (fields.entry(at)).or_insert_with(|| (of.to_string(), field.to_string()));
        }
    }

    /// Binds `name` in the innermost frame at its binder's position `at`, and
    /// records its type for the editor.
    fn bind(&self, scope: &mut Scope, name: &str, ty: Type, mutable: bool, at: (usize, usize)) {
        self.bind_seen(Some(ty.clone()), at.0, at.1);
        let frame = scope.last_mut().expect("a scope has a frame");
        frame.insert(name.to_string(), Binding { ty, mutable, at });
    }

    /// The type an unannotated binding of a `ty` value holds. A `mut` one
    /// holds a union's base: an assignment is checked against a declared
    /// rule, and a union declares none.
    fn slot(&self, mut ty: Type, mutable: bool) -> Type {
        if mutable {
            crate::types::decay_unions(&mut ty, self);
        }
        ty
    }

    /// Makes `frame` the function being checked.
    fn enter(&self, frame: Frame) {
        *self.frame.borrow_mut() = frame;
    }

    /// Records a root-module binding's type for the editor, at its binder's
    /// position. The first answer stands: a desugar re-types a copy.
    fn bind_seen(&self, ty: Option<Type>, line: usize, col: usize) {
        let Some(ty) = ty else { return };
        if col == 0 || !self.frame.borrow().in_root {
            return;
        }
        (self.acc.borrow_mut().binders)
            .entry((line, col))
            .or_insert(ty);
    }

    /// Checks `f` with `body` as its body. A `test` or `bench` has a synthetic
    /// head and its real body node, because the record is keyed by address.
    fn function_body(&self, f: &Function, body: &Block) -> Result<(), Diagnostic> {
        if let Some(rules) = &f.rules {
            by_rules(f, rules, body)?;
        }
        self.array_lets.borrow_mut().clear();
        self.array_copies.borrow_mut().clear();
        if !binds_literal(body) || !may_grow(body) {
            return self.typed_body(f, body);
        }
        // A use that needs a growable array types its `let` as one, and what
        // was typed before that use read the name as an inline array.
        let made = self.acc.replace(Typed::empty(self.recording()));
        let result = loop {
            let grown = self.grown();
            let result = self.typed_body(f, body);
            if self.grown() == grown {
                // No use fixes the element of a `[]` left open, so its `let`
                // is refused.
                let mut open = false;
                for l in self.array_lets.borrow_mut().iter_mut() {
                    open |= std::mem::take(&mut l.open) && l.grown.is_none();
                }
                if !open {
                    break result;
                }
            }
            self.acc.replace(Typed::empty(made.record.is_some()));
        };
        let typed = self.acc.replace(made);
        self.acc.borrow_mut().extend(typed);
        result
    }

    /// How many of the body's array array_lets are growable.
    fn grown(&self) -> usize {
        (self.array_lets.borrow().iter())
            .filter(|l| l.grown.is_some())
            .count()
    }

    /// Makes the `let` that binds an array literal to `name` growable where
    /// `found` is the inline array it holds, or an open one for a `[]`, and
    /// `want` a growable one of its elements.
    ///
    /// Module state keeps the type its initializer gives, because every body
    /// reads it, so there the use is refused with the type to write.
    fn grow(&self, name: &str, found: &Type, want: &Type, scope: &Scope) -> Result<(), Diagnostic> {
        // Asked of every name with an expectation, so it answers most from here.
        let inline = matches!(found.as_intrinsic(), Some((Intrinsic::ArrayN, ..)));
        let state = || inline && scope.globals && self.globals.borrow().contains_key(name);
        if found.elem().is_none() || (self.array_lets.borrow().is_empty() && !state()) {
            return Ok(());
        }
        let want = self.base(want);
        let Some(w) = want.array_of() else {
            return Ok(());
        };
        // `let xs = []` fixes no element, so the use must.
        let settled = |t: &Type| {
            let mut err = false;
            walk_type(t, &mut |t| err |= *t == Type::Err);
            !err && !self.has_open(t)
        };
        let elem = match (found.as_intrinsic(), found.array_of()) {
            (Some((Intrinsic::ArrayN, e, _)), _) if e == w || self.is_open_param(w) => e,
            (_, Some(e)) if self.is_open_param(e) && settled(w) => w,
            _ => return Ok(()),
        };
        let Some(b) = self.lookup(scope, name) else {
            return Ok(());
        };
        if state() && !scope.iter().any(|f| f.contains_key(name)) {
            let (line, want) = (*self.stmt_line.borrow(), Type::array(elem.clone()));
            return Err(cerr!(line, StateLiteralInline, name, found, want));
        }
        let at = self.literal_at(name, b.at);
        let mut lets = self.array_lets.borrow_mut();
        if let Some(l) = lets.iter_mut().find(|l| l.at == at) {
            l.grown.get_or_insert_with(|| Type::array(elem.clone()));
        }
        Ok(())
    }

    /// The place of the `let` that binds the literal the name bound at `at` holds or copies.
    fn literal_at(&self, name: &str, at: (usize, usize)) -> (usize, usize) {
        let copies = self.array_copies.borrow();
        copies.get(&(name.to_string(), at)).copied().unwrap_or(at)
    }

    /// The type a use gave the `let` at `at` that binds the literal `value`:
    /// none for one that stays inline, and an open array for a `[]` whose
    /// element no use has fixed yet.
    fn array_let(&self, at: (usize, usize), value: &Expr) -> Option<Type> {
        let mut lets = self.array_lets.borrow_mut();
        let i = match lets.iter().position(|l| l.at == at) {
            Some(i) => i,
            None => {
                let open = matches!(value, Expr::ArrayLit { elems, .. } if elems.is_empty());
                let grown = None;
                lets.push(ArrayLet { at, grown, open });
                lets.len() - 1
            }
        };
        let open = lets[i].open.then(|| growable().clone());
        lets[i].grown.clone().or(open)
    }

    fn typed_body(&self, f: &Function, body: &Block) -> Result<(), Diagnostic> {
        self.enter(Frame::of(f, self.host));
        self.errors.borrow_mut().clear();
        // A local shadows a global of the same name.
        let mut scope = Scope::open();
        scope.push(QuickMap::default());
        for p in &f.params {
            let mutable = p.capability == Capability::Modify;
            self.bind(&mut scope, &p.name, p.ty.clone(), mutable, (p.line, p.col));
        }
        self.block(body, &f.ret, &mut scope);
        self.first_error()
    }

    /// Records that the function being checked calls the impl methods
    /// `to` ([`StoredFnEffects::dispatched`]).
    fn dispatch(&self, to: impl IntoIterator<Item = String>) {
        let from = self.frame.borrow();
        let edges = to.into_iter().map(|m| (from.name.to_string(), m));
        self.acc.borrow_mut().stored.dispatched.extend(edges);
    }

    /// The type a string literal expected as `ty` builds through its
    /// `FromString` impl, with the call recorded; `None` keeps a `String`.
    fn from_string(&self, ty: &Type) -> Option<Type> {
        let role = crate::prelude::Role::FromString;
        let (name, member) = (role.name(), role.member(0));
        // A type parameter's bound answers, and each instance calls its own
        // impl member, as `T.fromString(s)` does.
        if let Type::Param(t) = ty {
            if !self.param_has_bound(t, name) {
                return None;
            }
            let every = (self.impls.iter())
                .filter(|i| i.protocol == name)
                .filter_map(|i| i.member(member));
            self.dispatch(every);
            return Some(ty.clone());
        }
        if !self.impls.has_member(name, ty, member) {
            return None;
        }
        // The literal is the value such a member hands back, so no call
        // builds it.
        if self.impls.builds_nothing(name, ty, member) {
            return Some(ty.clone());
        }
        self.dispatch(self.impls.method(name, ty, member));
        Some(ty.clone())
    }

    /// The `fromItems` of the impl through which an array literal expected as
    /// `ty` builds it, and the impl's type arguments, up to the first that
    /// `ty` leaves open, and how many elements it takes if `ty` fixes that. `None` where no impl
    /// is for `ty`.
    #[allow(clippy::type_complexity)]
    fn from_items(&self, ty: &Type) -> Option<(String, Vec<Arg>, Option<i128>)> {
        let has = |r: &Role| self.impls.has_member(r.name(), ty, r.member(0));
        let role = crate::prelude::FROM_LITERAL.into_iter().find(has)?;
        let key = crate::types::type_key(ty)?;
        let imp = (self.impls.of_key(&key)).find(|i| i.protocol == role.name())?;
        let mut solved = QuickMap::default();
        crate::types::solve_param(&imp.ty, ty, &mut solved);
        let takes = imp.methods.iter().find(|m| m.name == role.member(0))?;
        let takes = match takes.params.first()?.ty.as_intrinsic() {
            Some((Intrinsic::ArrayN, _, n)) => match n.as_param() {
                Some(p) => match solved.get(p.as_str()) {
                    Some(Bound::Const(n)) => n.constant(),
                    _ => None,
                },
                None => n.constant(),
            },
            _ => None,
        };
        let given = |tp: &TypeParam| match solved.remove(&tp.name)? {
            Bound::Type(t) if !self.open_params(&t).is_empty() => None,
            b => b.arg(),
        };
        let args = imp.type_params.iter().map_while(given).collect();
        Some((imp.member(role.member(0))?, args, takes))
    }

    /// Whether an integer literal expected as `ty` builds it through its
    /// `FromNat` impl.
    fn from_nat(&self, ty: &Type) -> bool {
        let role = crate::prelude::Role::FromNat;
        self.impls.has_member(role.name(), ty, role.member(0))
    }

    /// Hands out the first recorded error as the `Err`; the rest stay in
    /// `errors`.
    fn first_error(&self) -> Result<(), Diagnostic> {
        let mut errs = self.errors.borrow_mut();
        match errs.is_empty() {
            true => Ok(()),
            false => Err(errs.remove(0)),
        }
    }

    /// Types an expansion (an inlined projection) in the caller's scope,
    /// recording its node types and nothing else. A shared
    /// [`crate::project::Expansions`] leaks each expansion once, so its node
    /// addresses are stable keys.
    ///
    /// Diagnostics, scope changes and [`Checker::pending_subst`] stay inside: an
    /// expansion fails only where its source already did, and the wrapper
    /// reads `pending_subst` for the access site's own node.
    fn record_desugar(&self, scope: &Scope, run: impl FnOnce(&Self, &mut Scope)) {
        let mark = self.errors.borrow().len();
        let ((stored, lent), trapped) = {
            let acc = self.acc.borrow();
            let s = &acc.stored;
            let at = (s.sources.len(), s.arg_sources.len(), s.dispatched.len());
            ((at, s.lent.len()), acc.trapped.len())
        };
        let saved = self.pending_subst.take();
        let mut sc = scope.clone();
        let outer = std::mem::replace(&mut self.frame.borrow_mut().expanding, true);
        run(self, &mut sc);
        self.frame.borrow_mut().expanding = outer;
        *self.pending_subst.borrow_mut() = saved;
        self.errors.borrow_mut().truncate(mark);
        let acc = &mut *self.acc.borrow_mut();
        acc.trapped.truncate(trapped);
        let s = &mut acc.stored;
        s.sources.truncate(stored.0);
        s.arg_sources.truncate(stored.1);
        s.dispatched.truncate(stored.2);
        s.lent.truncate(lent);
    }

    /// Types each statement of `block`. A statement that states a refusal no
    /// statement inside it states is trapped ([`Recorded::trapped`]).
    fn block(&self, block: &Block, ret: &Type, scope: &mut Scope) {
        scope.push(QuickMap::default());
        for stmt in &block.stmts {
            let said = self.errors.borrow().len();
            let inner = self.acc.borrow().trapped.len();
            if let Err(msg) = self.unit(|| self.stmt(stmt, ret, scope)) {
                self.errors.borrow_mut().extend(msg);
                self.recover_binding(stmt, scope);
            }
            let mut acc = self.acc.borrow_mut();
            if self.errors.borrow().len() > said && acc.trapped.len() == inner {
                acc.trapped.push(stmt.id());
            }
        }
        scope.pop();
    }

    /// Runs one unit of checking: a statement, a type declaration or a
    /// global's initializer. A refusal in a unit that typed a node
    /// [`Checker::judged`] or read a name typed `Type::Err` is `Err(None)`:
    /// the typed judgment or the binding statement states it.
    fn unit<T>(&self, f: impl FnOnce() -> Result<T, Diagnostic>) -> Result<T, Option<Diagnostic>> {
        let outer = self.unknown.replace(false);
        let r = f();
        let read = self.unknown.replace(outer);
        r.map_err(|d| Some(d).filter(|_| !read))
    }

    /// Types a node whose refusal the typed judgment states as `Err`, and marks
    /// the unit's other refusals as following from it.
    fn judged(&self) -> Result<Type, Diagnostic> {
        self.unknown.set(true);
        Ok(Type::Err)
    }

    /// Binds the name of a failed `let` or `for` to `Type::Err`, so later uses
    /// do not cascade "unknown variable".
    fn recover_binding(&self, stmt: &Stmt, scope: &mut Scope) {
        match stmt {
            Stmt::Let {
                name,
                mutable,
                ty,
                line,
                col,
                ..
            } => {
                // Hover still shows the annotation.
                self.bind_seen(ty.clone(), *line, *col);
                scope.last_mut().unwrap().insert(
                    name.clone(),
                    Binding {
                        ty: Type::Err,
                        mutable: *mutable,
                        at: (*line, *col),
                    },
                );
            }
            Stmt::ForIn { var, line, col, .. } => {
                // The failed arm never pushed the loop frame; bind in the block's.
                scope.last_mut().unwrap().insert(
                    var.clone(),
                    Binding {
                        ty: Type::Err,
                        mutable: false,
                        at: (*line, *col),
                    },
                );
            }
            _ => {}
        }
    }

    fn stmt(&self, stmt: &Stmt, ret: &Type, scope: &mut Scope) -> Result<(), Diagnostic> {
        *self.stmt_line.borrow_mut() = stmt.line();
        if let Some(
            e @ Expr::Call {
                name, args, line, ..
            },
        ) = stmt.stored_call()
        {
            let name = crate::prelude::method_surface(name);
            if self.owned.by.contains_key(name)
                && (self.owned_callee(name, &args[0], scope, Some(ret), *line)?).is_some()
            {
                return self.discarded(e, ret, scope);
            }
        }
        if let Stmt::Assign { name, line, id, .. }
        | Stmt::Store { name, line, id, .. }
        | Stmt::Drop { name, line, id } = stmt
        {
            self.note_use(scope, name, *line, *id);
        }
        match stmt {
            Stmt::Let {
                name,
                mutable,
                ty,
                value,
                line,
                col,
                clause,
                ..
            } => {
                if let Some(declared) = ty {
                    self.ensure_type_exists(declared, *line)?;
                }
                let names = clause
                    .as_ref()
                    .map_or(Vec::new(), |c| Self::local_names(c, scope));
                // A clause on a `let` without a type reads the value's type.
                let typed = match (ty, clause) {
                    (None, Some(_)) => Some(self.expr(value, scope, None, Some(ret))?),
                    _ => None,
                };
                let frame = self.frame.borrow();
                let bounds = Some(&frame.bounds);
                let promise = crate::core::check::Promise::of(
                    stmt,
                    typed.as_ref(),
                    bounds,
                    &names,
                    self,
                    self.orders,
                )
                .map_err(|(line, rule)| on_name(cerr!(line; rule), *col))?;
                drop(frame);
                if let Some(p) = promise {
                    self.predicates(&p.opaque, *line)?;
                }
                if let (Some(c), Some(t)) = (clause, &typed) {
                    self.value_calls(c, scope, t, *line)
                        .map_err(|d| on_name(d, *col))?;
                }
                let at = (*line, *col);
                let literal = ty.is_none() && clause.is_none() && is_literal(value);
                let grown = literal.then(|| self.array_let(at, value)).flatten();
                if ty.is_none() && !self.array_lets.borrow().is_empty() {
                    if let Some(b) =
                        copied_name(value).and_then(|n| Some((n, self.lookup(scope, n)?)))
                    {
                        let from = self.literal_at(b.0, b.1.at);
                        self.array_copies
                            .borrow_mut()
                            .insert((name.clone(), at), from);
                    }
                }
                let vty = match typed {
                    Some(t) => t,
                    None => self.expr(value, scope, ty.as_ref().or(grown.as_ref()), Some(ret))?,
                };
                // The typed judgment refuses a value its slot does not take,
                // and a Unit bound to a name.
                if let Some(declared) = ty.as_ref().filter(|d| self.coercible(&vty, d)) {
                    self.prove_coercion(value, declared, *line)?;
                    self.prove_string_interpolation(value, declared, scope, Some(ret), *line)?;
                }
                // A refused binding is typed `Err`, so its uses add no refusal.
                let bty = match ty {
                    Some(t) if self.coercible(&vty, t) => t.clone(),
                    Some(_) => Type::Err,
                    None if self.base(&vty) == Type::Unit => Type::Err,
                    None => self.slot(vty, *mutable),
                };
                self.bind(scope, name, bty, *mutable, (*line, *col));
                Ok(())
            }
            Stmt::Assign {
                name,
                value,
                line,
                id,
            } => {
                let Some(b) = self.lookup(scope, name) else {
                    self.unknown.set(true);
                    return Ok(());
                };
                let vty = self.expr(value, scope, Some(&b.ty), Some(ret))?;
                if let (false, Some(e)) = (self.coercible(&vty, &b.ty), self.base(&vty).elem()) {
                    self.grow(name, &b.ty, &Type::array(e.clone()), scope)?;
                }
                if self.coercible(&vty, &b.ty) {
                    self.prove_coercion(value, &b.ty, *line)?;
                    self.prove_string_interpolation(value, &b.ty, scope, Some(ret), *line)?;
                }
                self.region_store_guard(name, &b.ty, scope, *line, *id)?;
                Ok(())
            }
            // The typed judgment refuses a field or element store; where one
            // of its rules fails, this stops unrefused.
            Stmt::Store {
                name,
                base,
                leaf,
                value,
                line,
                id,
            } => {
                let Some(b) = self.lookup(scope, name) else {
                    self.unknown.set(true);
                    return Ok(());
                };
                // A name a failed statement bound: its refusals are that
                // statement's, and nothing types the parts of this one.
                if b.ty == Type::Err {
                    self.acc.borrow_mut().trapped.push(stmt.id());
                    return Ok(());
                }
                if let Some(stored) = self.store_parts(stmt, &b.ty, scope, ret)? {
                    return self.stmt(&stored, ret, scope);
                }
                let mut steps = base.iter().chain([leaf]);
                let member = steps.find_map(|s| match s {
                    Step::Member(at) => Some(at),
                    _ => None,
                });
                if let Some(at) = member {
                    let rest: Vec<Step> = steps.cloned().collect();
                    return self.store_member(at, &rest, value, ret, scope, *line);
                }
                // The type of the place before each step, then of the place the leaf writes into.
                let mut tys = vec![b.ty.clone()];
                for step in base {
                    let Some(next) =
                        self.store_step(&tys[tys.len() - 1], step, scope, ret, *line)?
                    else {
                        return Ok(());
                    };
                    tys.push(next);
                }
                let bty = tys[tys.len() - 1].clone();
                match leaf {
                    Step::Field(field, at) => {
                        self.note_member(&bty, *line, *at);
                        self.store_visible(&bty, field, *at, *line)?;
                        let ruled = crate::types::ruled(&bty, self);
                        let Some(fty) = crate::types::record_fields(&bty, self).and_then(|fs| {
                            fs.iter().find(|f| &f.name == field).map(|f| f.ty.clone())
                        }) else {
                            return Ok(());
                        };
                        let vty = self.expr(value, scope, Some(&fty), Some(ret))?;
                        if ruled {
                            return Ok(());
                        }
                        // A predicated field takes only a value of its own type.
                        let validated = crate::types::ruled(&fty, self);
                        if !(if validated {
                            self.assignable(&vty, &fty)
                        } else {
                            self.coercible(&vty, &fty)
                        }) {
                            return Ok(());
                        }
                        self.region_store_guard(name, &fty, scope, *line, *id)?;
                        self.record_store(name, base, leaf, value, &tys, ret, scope);
                        Ok(())
                    }
                    Step::Member(_) => unreachable!("typed above"),
                    // `name[index] = value`, in place.
                    Step::Index(index) => {
                        let Some((key, elem, entry)) = self.stored_by_index(&bty) else {
                            return Ok(());
                        };
                        let i = self.expr(index, scope, Some(&key), Some(ret))?;
                        let fits = match entry {
                            true => self.key_fits(&i, &key),
                            false => self.coercible(&i, &key),
                        };
                        if !fits && !matches!(self.base(&i), Type::Err) {
                            return Ok(());
                        }
                        if entry {
                            self.prove_coercion(index, &key, *line)?;
                        }
                        let vty = self.expr(value, scope, Some(&elem), Some(ret))?;
                        if !self.coercible(&vty, &elem) {
                            return Ok(());
                        }
                        self.prove_coercion(value, &elem, *line)?;
                        self.prove_string_interpolation(value, &elem, scope, Some(ret), *line)?;
                        self.region_store_guard(name, &elem, scope, *line, *id)?;
                        if entry {
                            self.region_store_guard(name, &key, scope, *line, *id)?;
                        }
                        self.record_store(name, base, leaf, value, &tys, ret, scope);
                        Ok(())
                    }
                }
            }
            Stmt::Return { value, line, id: _ } => {
                let vty = match value {
                    Some(e) => self.expr(e, scope, Some(ret), Some(ret))?,
                    None => Type::Unit,
                };
                if self.coercible(&vty, ret) {
                    if let Some(e) = value {
                        if let Err(msg) = self.prove_coercion(e, ret, *line) {
                            self.errors.borrow_mut().push(msg);
                            return Ok(());
                        }
                        if let Err(msg) =
                            self.prove_string_interpolation(e, ret, scope, Some(ret), *line)
                        {
                            self.errors.borrow_mut().push(msg);
                            return Ok(());
                        }
                    }
                }
                // The typed judgment refuses a value the result does not take.
                Ok(())
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.expr(cond, scope, None, Some(ret))?;
                self.block(then_block, ret, scope);
                if let Some(eb) = else_block {
                    self.block(eb, ret, scope);
                }
                Ok(())
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => Ok(()),
            Stmt::While {
                cond,
                invariant,
                body,
                line,
                ..
            } => {
                self.expr(cond, scope, None, Some(ret))?;
                if let Some(e) = invariant {
                    let names = self.invariant_names(e, body, scope, *line)?;
                    use crate::core::check::Invariant;
                    let proof = self.frame.borrow().proof;
                    let inv = Invariant::of(e, *line, 0, &names, proof, self, self.orders)
                        .map_err(|rule| cerr!(*line; rule))?;
                    self.predicates(&inv.opaque, *line)?;
                }
                self.block(body, ret, scope);
                Ok(())
            }
            Stmt::ForIn {
                var,
                iter,
                body,
                line,
                col,
                ..
            } => {
                let ity = self.expr(iter, scope, None, Some(ret))?;
                let base = self.base(&ity);
                let elem = match (base.elem(), &base) {
                    _ if iter.as_range().is_some() => ity.clone(),
                    // The loop consumes a stream; movecheck checks that.
                    (None, t) if t.stream_of().is_some() => {
                        t.stream_of().expect("a stream").clone()
                    }
                    // Where std/types/builtins implements `Iterate`: an array yields
                    // its elements, a Map its keys in order, a String its bytes.
                    (e, t) if crate::prelude::built_in(Role::Iterate.name(), t) => match (e, t) {
                        (Some(e), _) => e.clone(),
                        (None, t) if let Some((key, _)) = t.map_of() => key.clone(),
                        _ => Type::Int,
                    },
                    _ if crate::types::lanes_impl(self.impls, &ity).is_some() => Type::Int,
                    _ => {
                        // A user container's element is what its `nth` yields,
                        // looked up by the declared type.
                        match crate::types::iterate_impl(self.impls, &ity) {
                            Some((imp, _, nth)) => crate::types::under_head(imp, &ity, &nth.ret),
                            // The typed judgment refuses the loop.
                            None => Type::Err,
                        }
                    }
                };
                scope.push(QuickMap::default());
                self.bind(scope, var, elem, false, (*line, *col));
                self.block(body, ret, scope);
                scope.pop();
                // A `for` over a user container reads each element through its
                // `nth`; record that read.
                if self.recording() {
                    if let Ok(Some(p)) = self.expansions.for_element(self.impls, &ity, iter, *line)
                    {
                        self.record_desugar(scope, |c, sc| {
                            let bind = |ty| Binding {
                                ty,
                                mutable: false,
                                at: (0, 0),
                            };
                            sc.push(QuickMap::from_iter([
                                (crate::project::FOR_RECV.to_string(), bind(ity.clone())),
                                (crate::project::FOR_INDEX.to_string(), bind(Type::Int)),
                            ]));
                            for s in &p.prologue {
                                if c.stmt(s, ret, sc).is_err() {
                                    return;
                                }
                            }
                            let _ = c.expr(&p.place, sc, None, Some(ret));
                        });
                    }
                }
                Ok(())
            }
            // The dropped binding's type, which the lowering instantiates a
            // generic declared `release` at.
            Stmt::Drop { name, id, .. } => {
                let b = self.lookup(scope, name);
                if let (Some(b), Some(r)) = (b, &mut self.acc.borrow_mut().record) {
                    r.node_types.insert(id.0, b.ty);
                }
                Ok(())
            }
            Stmt::Expr(e, _) => self.discarded(e, ret, scope),
            Stmt::Region {
                open: Some(open),
                body,
                line,
                ..
            } => {
                self.allocator(open, body, ret, scope, *line)?;
                self.block(body, ret, scope);
                Ok(())
            }
            Stmt::Region { body, .. } => {
                self.region_floor.borrow_mut().push(scope.len());
                self.block(body, ret, scope);
                self.region_floor.borrow_mut().pop();
                Ok(())
            }
        }
    }

    /// Types `open`, the start of `region in a { body }`. Refuses `a` where it is no local
    /// place the region alone can hold, where `body` names it, and where `body` waits.
    fn allocator(
        &self,
        open: &Stmt,
        body: &Block,
        ret: &Type,
        scope: &mut Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        struct Uses<'a> {
            name: &'a str,
            found: Option<(usize, bool)>,
        }

        impl Uses<'_> {
            fn see(&mut self, path: &str, line: usize, locals: &QuickSet<String>) {
                let named = root_of(path) == self.name && !locals.contains(self.name);
                if named && self.found.is_none() {
                    self.found = Some((line, false));
                }
            }
        }

        impl BodyVisit<'_> for Uses<'_> {
            fn stmt(&mut self, s: &Stmt, locals: &QuickSet<String>) {
                match s {
                    Stmt::Assign { name, line, .. }
                    | Stmt::Store { name, line, .. }
                    | Stmt::Drop { name, line, .. } => self.see(name, *line, locals),
                    _ => {}
                }
            }

            fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
                match e {
                    Expr::Var { name, .. } => self.see(name, e.line(), locals),
                    Expr::Call {
                        mark: Mark::Await, ..
                    } if self.found.is_none() => self.found = Some((e.line(), true)),
                    _ => {}
                }
                true
            }
        }

        let no_local = |col| on_name(cerr!(line, RegionAllocator), col);
        let (name, col) = match open {
            Stmt::Expr(Expr::Call { args, .. }, _) => match args.as_slice() {
                [Expr::Var { name, id, .. }] => (name, id.col()),
                [e] => return Err(no_local(e.col())),
                _ => return Err(no_local(0)),
            },
            _ => return Err(no_local(0)),
        };
        let local = scope.iter().any(|frame| frame.contains_key(name));
        match self.lookup(scope, name) {
            Some(_) if !local => return Err(no_local(col)),
            Some(_) => {}
            None => return self.stmt(open, ret, scope),
        }
        self.stmt(open, ret, scope)?;
        // The region holds the allocator by its address, and a number has none.
        if let Some(b) = self.lookup(scope, name) {
            let ty = crate::types::resolved(&b.ty, self);
            if !matches!(
                *ty,
                Type::Record(_) | Type::Enum(_) | Type::Param(_) | Type::Err
            ) {
                return Err(cerr!(line, RegionAllocatorScalar, name, ty = b.ty));
            }
        }
        let mut v = Uses { name, found: None };
        body_block(body, &mut QuickSet::default(), &mut v);
        match v.found {
            Some((line, true)) => Err(cerr!(line, AwaitInRegion)),
            Some((line, false)) => Err(cerr!(line, RegionUsesAllocator, name)),
            None => Ok(()),
        }
    }

    /// Types the statement `e`, whose value nothing reads: refused where the
    /// value may be a failure.
    fn discarded(&self, e: &Expr, ret: &Type, scope: &Scope) -> Result<(), Diagnostic> {
        let ty = self.expr(e, scope, None, Some(ret))?;
        match self.failure_of(&ty) {
            None | Some(Type::Unit | Type::Never | Type::Err) => Ok(()),
            Some(failure) => Err(cerr!(e.line(), FailureUnread, ty, failure)),
        }
    }

    /// The type of `at[index]` on a builtin container, the item its
    /// std/types/builtins `at` states: a Map's is the `Option` of its value, because
    /// a missing key is `None`, never a trap. `Type::Err` where the typed
    /// judgment states why.
    fn builtin_at(
        &self,
        at: &Type,
        index: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let mut base = self.base(at);
        let (kp, item) = match crate::prelude::keyed(Role::Index, &base) {
            _ if base == Type::Err => return Ok(Type::Err),
            None => return Err(cerr!(line, IndexReceiver, other = base)),
            Some(parts) => parts,
        };
        let key = kp.take(&mut base);
        let k = self.base(&self.expr(index, scope, Some(&key), fn_ret)?);
        if matches!(k, Type::Err) {
            return Ok(Type::Err);
        }
        if !kp.names_entry() {
            return match k == key {
                true => Ok(item.take(&mut base)),
                false => Err(cerr!(line, IndexType, i = k)),
            };
        }
        if !self.key_fits(&k, &key) {
            return Err(cerr!(line, MapKeyMismatch, key, k));
        }
        self.prove_coercion(index, &key, line)?;
        Ok(item.take(&mut base))
    }

    /// What `name[index] = value` takes where `name` is a `ty`: the index, the value, and
    /// whether the index names an entry, which the store may insert. A builtin container is
    /// keyed as its std/types/builtins `atSet` states, a user one by what its `atSet` takes,
    /// looked up by the declared type, which the impl head names.
    fn stored_by_index(&self, ty: &Type) -> Option<(Type, Type, bool)> {
        let mut base = self.base(ty);
        if base == Type::Err {
            return None;
        }
        if let Some((k, i)) = crate::prelude::keyed(Role::IndexStore, &base) {
            return Some((k.take(&mut base), i.take(&mut base), k.names_entry()));
        }
        let (imp, f) = self.impls.place(ty, "atSet")?;
        let under = |t: &Type| crate::types::under_head(imp, ty, t);
        let key = f.params.get(1).map_or(Type::Int, |p| under(&p.ty));
        Some((key, under(&f.ret), false))
    }

    /// Types `y`, the place a `modify` projection returns, as a store into it takes
    /// a value: `self.m[k]` of a map reads as the `Option` a lookup answers, and a
    /// store there takes the value and inserts the key.
    fn stores_through(&self, y: &Expr) {
        let Expr::Call { name, args, .. } = y else {
            return;
        };
        if name != crate::project::AT {
            return;
        }
        let Some(mut on) = self.recorded_type(&args[0]) else {
            return;
        };
        let item = match self.impls.place(&on, "atSet") {
            Some((imp, f)) => crate::types::under_head(imp, &on, &f.ret),
            None => {
                on = self.base(&on);
                match crate::prelude::keyed(Role::IndexStore, &on) {
                    Some((_, item)) => item.take(&mut on),
                    None => return,
                }
            }
        };
        self.record_type(y, &item);
    }

    /// The type of the named part `field` of `recv`, a value of `ty`: the place its member
    /// returns, typed here and written for the node `at` ([`Recorded::parts`]). `None` where `ty`
    /// has none of the name.
    #[allow(clippy::too_many_arguments)]
    fn named_part(
        &self,
        ty: &Type,
        field: &str,
        at: NodeId,
        recv: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        let Some((_, part)) = self.impls.part(ty, field) else {
            return Ok(None);
        };
        let part = std::ptr::from_ref(part) as usize;
        if self.open_parts.borrow().contains(&part) {
            return Err(cerr!(line, PartOfItself, name = field));
        }
        let place = (self.expansions).part(self.impls, ty, field, at, recv, line);
        let Some(place) = place else { return Ok(None) };
        self.open_parts.borrow_mut().push(part);
        let mut found = Type::Err;
        let mut past = None;
        let mut itself = None;
        self.record_desugar(scope, |c, sc| match c.expr(place, sc, None, fn_ret) {
            Ok(t) => {
                found = t;
                past = c.past_end(place, sc, fn_ret);
            }
            Err(d) => itself = matches!(d.rule, Some(Rule::PartOfItself { .. })).then_some(d),
        });
        self.open_parts.borrow_mut().pop();
        if let Some(d) = itself {
            return Err(d);
        }
        if let Some(len) = past {
            return Err(cerr!(line, PartOutside, name = field, ty, len));
        }
        if let Some(r) = &mut self.acc.borrow_mut().record {
            r.parts.insert(at, place.clone());
        }
        Ok(Some(found))
    }

    /// The length of the inline array that `place` names an element past the end of, by a constant.
    fn past_end(&self, place: &Expr, scope: &Scope, fn_ret: Option<&Type>) -> Option<i128> {
        let Expr::Call { name, args, .. } = place else {
            return None;
        };
        let (crate::project::AT, [base, Expr::Int(i, ..)]) = (name.as_str(), args.as_slice())
        else {
            return None;
        };
        let t = self.expr(base, scope, None, fn_ret).ok()?;
        let t = self.base(&t);
        let (Intrinsic::ArrayN, _, n) = t.as_intrinsic()? else {
            return None;
        };
        n.constant().filter(|n| *n <= i128::from(*i))
    }

    /// The store `stmt`, through a place of type `ty`, with the first named part among its steps
    /// written as the place it is ([`Recorded::part_stores`]). `None` where no step names one.
    fn store_parts(
        &self,
        stmt: &Stmt,
        ty: &Type,
        scope: &Scope,
        ret: &Type,
    ) -> Result<Option<Stmt>, Diagnostic> {
        let Stmt::Store {
            name,
            base,
            leaf,
            value,
            line,
            id,
        } = stmt
        else {
            return Ok(None);
        };
        let parts =
            |s: &Step| matches!(s, Step::Field(f, _) if self.part_names.contains(f.as_str()));
        if !base.iter().chain([leaf]).any(parts) {
            return Ok(None);
        }
        let mut ty = ty.clone();
        let mut recv = Expr::var(name.clone(), *line);
        for (i, step) in base.iter().chain([leaf]).enumerate() {
            if let Step::Field(field, at) = step {
                let anchor = id.0;
                let found = self.named_part(&ty, field, anchor, &recv, scope, Some(ret), *line)?;
                if found.is_some() {
                    self.note_member(&ty, *line, *at);
                    let place = (self.expansions)
                        .part(self.impls, &ty, field, anchor, &recv, *line)
                        .expect("it was just expanded");
                    let (_, _, steps) =
                        crate::parser::place_steps(place).expect("a named part is a place");
                    // A step the part writes names no column: the part's module may name it.
                    let steps = steps.into_iter().map(|s| match s.to_step() {
                        Step::Field(f, _) => Step::Field(f, Id::NEW),
                        s => s,
                    });
                    let mut steps: Vec<Step> =
                        (steps.chain(base.iter().chain([leaf]).skip(i + 1).cloned())).collect();
                    let leaf = steps.pop().expect("a place has a step");
                    if let Some(r) = &mut self.acc.borrow_mut().record {
                        r.part_stores.insert(id.0, (steps.clone(), leaf.clone()));
                    }
                    return Ok(Some(Stmt::Store {
                        name: name.clone(),
                        base: steps,
                        leaf,
                        value: value.clone(),
                        line: *line,
                        id: *id,
                    }));
                }
            }
            if i < base.len() && !matches!(step, Step::Member(_)) {
                let Some(next) = self.store_step(&ty, step, scope, ret, *line)? else {
                    return Ok(None);
                };
                ty = next;
            }
            recv = match step {
                Step::Field(f, _) => Expr::field(recv, f.as_str(), *line),
                Step::Index(i) => Expr::call(crate::project::AT, vec![recv, i.clone()], *line),
                // [`Checker::store_member`] stores below what the member gives.
                Step::Member(_) => return Ok(None),
            };
        }
        Ok(None)
    }

    /// The type of the place `step` names inside a place of type `ty`, on the
    /// way to a store's leaf. `None` where the typed judgment states the
    /// refusal (a field the type has not, a part of an unjudged type). A map
    /// entry reads as the `Option` a lookup answers, which no store through it
    /// takes.
    fn store_step(
        &self,
        ty: &Type,
        step: &Step,
        scope: &Scope,
        ret: &Type,
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        let unjudged = |t: Type| Ok((t != Type::Err).then_some(t));
        if let Step::Field(field, at) = step {
            self.note_member(ty, line, *at);
            self.store_visible(ty, field, *at, line)?;
        }
        match step {
            Step::Field(field, _) => match self.base(ty) {
                Type::Record(fields) => match fields.iter().find(|f| &f.name == field) {
                    Some(f) => Ok(Some(crate::types::forced(&f.ty))),
                    None => self.judged().map(|_| None),
                },
                Type::Err => Ok(None),
                ref t
                    if let Some(of) = crate::prelude::column(t, field)
                        && self.at_home(t) =>
                {
                    Ok(Some(Type::array(of.clone())))
                }
                _ => self.judged().map(|_| None),
            },
            Step::Index(index) => match self.impls.place(ty, "atSet") {
                Some((imp, f)) => {
                    let key = (f.params.get(1))
                        .map_or(Type::Int, |p| crate::types::under_head(imp, ty, &p.ty));
                    let i = self.expr(index, scope, Some(&key), Some(ret))?;
                    if !self.coercible(&i, &key) && self.base(&i) != Type::Err {
                        return Err(cerr!(
                            line,
                            ProjectionArgType,
                            name = "atSet",
                            got = i,
                            want = key
                        ));
                    }
                    unjudged(crate::types::under_head(imp, ty, &f.ret))
                }
                None => unjudged(self.builtin_at(ty, index, scope, Some(ret), line)?),
            },
            Step::Member(_) => unreachable!("[`Checker::store_member`] types the store"),
        }
    }

    /// A store through the member call `at`, which gives a place, into the steps
    /// `rest` below it: the statements it runs as
    /// ([`crate::project::Expansions::store_member`]), typed in the source's place.
    fn store_member(
        &self,
        at: &Expr,
        rest: &[Step],
        value: &Expr,
        ret: &Type,
        scope: &Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let Some((member, args)) = crate::project::member_call(at) else {
            unreachable!("a member step is a member call")
        };
        let recv = self.expr(&args[0], scope, None, Some(ret))?;
        if self.base(&recv) == Type::Err {
            return Ok(());
        }
        self.member_gives(at, &recv, scope, line)?;
        self.place_mutable(&args[0], scope, line)?;
        if let Some(next) = rest.iter().find_map(|s| match s {
            Step::Member(next) => crate::project::member_call(next),
            _ => None,
        }) {
            return Err(cerr!(
                line,
                MemberOfGivenPlace,
                member = next.0,
                first = member
            ));
        }
        let Some(given) = self.place_result(&recv, member, args, scope, Some(ret), line)? else {
            return Err(cerr!(line, MemberGivesValue, member));
        };
        let before = self.errors.borrow().len();
        let source = self.given_store(member, &given, rest, value, ret, scope, line);
        let said = self.errors.borrow().len();
        let trapped = self.acc.borrow().trapped.len();
        // The impl of a named type, or of the type it names.
        let of = match self.impls.place(&recv, member) {
            Some(_) => recv,
            None => self.base(&recv),
        };
        match (self.expansions).store_member(self.impls, at, rest, value, &of) {
            Ok(Some(blk)) => {
                let outer = std::mem::replace(&mut self.frame.borrow_mut().expanding, true);
                self.block(blk, ret, &mut scope.clone());
                self.frame.borrow_mut().expanding = outer;
                // The expansion repeats what the source was refused for, and the source's
                // statement is the one that stops.
                if said > before || source.is_err() {
                    self.errors.borrow_mut().truncate(said);
                    self.acc.borrow_mut().trapped.truncate(trapped);
                }
                source
            }
            _ => Err(cerr!(line, MemberGivesValue, member)),
        }
    }

    /// Checks a store of `value` at the steps `rest` below the place of type `given` that
    /// `member` gives, as the source writes it: what stands in the source reads as the
    /// module that wrote it, and a refusal names the source's line. The statements of the
    /// expansion read as the member's module.
    #[allow(clippy::too_many_arguments)]
    fn given_store(
        &self,
        member: &str,
        given: &Type,
        rest: &[Step],
        value: &Expr,
        ret: &Type,
        scope: &Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let place = Expr::var(crate::project::GIVEN, line);
        let Some(store) = crate::project::stored_at(&place, rest, value, line) else {
            unreachable!("a name is a place")
        };
        let mut scope = scope.clone();
        let (ty, mutable, at) = (given.clone(), true, (line, 0));
        scope.push(QuickMap::from_iter([(
            crate::project::GIVEN.to_string(),
            Binding { ty, mutable, at },
        )]));
        let mut of = given.clone();
        // A named part is typed as the place it is, by the store itself.
        let mut part = false;
        for step in rest {
            let Step::Field(field, _) = step else { break };
            part = self.impls.part(&of, field).is_some();
            if part {
                break;
            }
            let found = match self.base(&of) {
                Type::Err => return Ok(()),
                Type::Record(fields) => fields.iter().find(|f| &f.name == field).cloned(),
                _ => None,
            };
            match found {
                Some(f) => of = crate::types::forced(&f.ty),
                None => return Err(cerr!(line, NoField, ty = of, field)),
            }
        }
        let said = self.errors.borrow().len();
        self.stmt(&store, ret, &mut scope)?;
        if part || self.errors.borrow().len() > said {
            return Ok(());
        }
        let mut to = given.clone();
        for (i, step) in rest.iter().enumerate() {
            let Some(read) = self.store_step(&to, step, &scope, ret, line)? else {
                return Ok(());
            };
            // The last step writes, and a map's entry reads as an `Option` of what it takes.
            to = match step {
                Step::Index(_) if i + 1 == rest.len() => match self.stored_by_index(&to) {
                    Some((_, elem, _)) => elem,
                    None => return Ok(()),
                },
                _ => read,
            };
        }
        let got = self.expr(value, &scope, Some(&to), Some(ret))?;
        if self.coercible(&got, &to) || self.base(&got) == Type::Err {
            return Ok(());
        }
        Err(cerr!(line, GivenPlaceHolds, member, want = to, got))
    }

    /// Refuses a place `e` to change where a member call on the way gives a value.
    fn place_given(&self, e: &Expr, scope: &Scope, line: usize) -> Result<(), Diagnostic> {
        let mut last: Option<&str> = None;
        let steps = crate::parser::place_steps(e).map_or(Vec::new(), |(_, _, steps)| steps);
        for step in steps.iter().rev() {
            let At::Member(at) = step else { continue };
            let Some((member, args)) = crate::project::member_call(at) else {
                continue;
            };
            let recv = self.expr(&args[0], scope, None, None)?;
            self.member_gives(at, &recv, scope, line)?;
            if let Some(after) = last.replace(member) {
                let first = member;
                return Err(cerr!(line, MemberOfGivenPlace, member = after, first));
            }
        }
        Ok(())
    }

    /// Whether the member `member` of `recv` gives a place to change.
    fn place_writes(&self, recv: &Type, member: &str) -> bool {
        (self.impls.place(recv, member))
            .or_else(|| self.impls.place(&self.base(recv), member))
            .and_then(|(_, f)| f.params.first())
            .is_some_and(|p| p.capability == Capability::Modify)
    }

    /// Refuses a change of the place `e` where its root was declared without `mut`.
    fn place_mutable(&self, e: &Expr, scope: &Scope, line: usize) -> Result<(), Diagnostic> {
        match crate::parser::place_steps(e) {
            Some((_, root, _)) if self.lookup(scope, root).is_some_and(|b| !b.mutable) => {
                Err(cerr!(line, FieldNotMut, name = root))
            }
            _ => Ok(()),
        }
    }

    /// Refuses a change of what the member call `at` on a `recv` gives, unless the member
    /// says `-> modify T`.
    fn member_gives(
        &self,
        at: &Expr,
        recv: &Type,
        scope: &Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let Some((member, _)) = crate::project::member_call(at) else {
            return Ok(());
        };
        match self.place_writes(recv, member) {
            true => Ok(()),
            // A call of no member at all has its own refusal.
            false => match self.expr(at, scope, None, None)? {
                Type::Err => Ok(()),
                _ => Err(cerr!(line, MemberGivesValue, member)),
            },
        }
    }

    /// Types the nodes a projection site lowers through: its body inlined
    /// at the site ([`Checker::record_desugar`]), then what `then` records in the
    /// scope of its place.
    fn record_projection(
        &self,
        p: &crate::project::Projection,
        scope: &Scope,
        fn_ret: Option<&Type>,
        then: impl FnOnce(&Self, &Scope),
    ) {
        let ret = fn_ret.cloned().unwrap_or(Type::Unit);
        self.record_desugar(scope, |c, sc| {
            sc.push(QuickMap::default());
            for s in &p.prologue {
                if c.stmt(s, &ret, sc).is_err() {
                    return;
                }
            }
            let _ = c.expr(&p.place, sc, None, fn_ret);
            then(c, sc);
        });
    }

    /// Records the `atSet` expansion a `modify` argument lowers through, and
    /// in turn the one the place it yields lowers through
    /// ([`crate::project::Expansions::modify_site`]).
    fn record_modify_place(&self, recv: &Expr, scope: &Scope, fn_ret: Option<&Type>, line: usize) {
        if !self.recording() {
            return;
        }
        let ty = |e: &Expr| self.expr(e, scope, None, fn_ret).ok();
        if let Ok(Some((_, p))) = self.expansions.modify_site(self.impls, recv, ty, line) {
            self.record_projection(p, scope, fn_ret, |c, sc| {
                for place in crate::project::arms(&p.place) {
                    c.record_modify_place(place, sc, fn_ret, line);
                }
            });
        }
    }

    /// Records the `atSet` expansion a store through a user container lowers
    /// by: the first projected step of the path, at any depth. `tys[k]` is the
    /// type of the place before step `k`.
    #[allow(clippy::too_many_arguments)]
    fn record_store(
        &self,
        name: &str,
        base: &[Step],
        leaf: &Step,
        value: &Expr,
        tys: &[Type],
        ret: &Type,
        scope: &Scope,
    ) {
        if !self.recording() {
            return;
        }
        let path: Vec<&Step> = base.iter().chain([leaf]).collect();
        for (k, step) in path.iter().enumerate() {
            let Step::Index(index) = step else {
                continue;
            };
            let rest: Vec<Step> = path[k + 1..].iter().map(|s| (*s).clone()).collect();
            let found = self.expansions.store_index(
                self.impls,
                name,
                &base[..k],
                index,
                &rest,
                value,
                &tys[k],
            );
            if let Ok(Some(blk)) = found {
                self.record_desugar(scope, |c, sc| {
                    c.block(blk, ret, sc);
                });
                return;
            }
        }
    }

    /// Whether a value of this type can carry a heap allocation, for the
    /// `region` escape guard.
    fn contains_heap(&self, ty: &Type) -> bool {
        self.reaches(ty, &|t| match t {
            ref t if t.is_string() => Reach::Yes,
            Type::App(Head::Intrinsic(Intrinsic::Map), _) => Reach::Yes,
            // A function value or `lazy T` may capture heap.
            Type::Fn(..) | Type::Lazy(_) => Reach::Yes,
            // An array or stream buffer is malloc'd, never in the arena, so
            // only its contents can dangle.
            _ => Reach::Parts,
        })
    }

    /// Refuses, inside a `region`, a store of a heap-carrying `stored_ty` into
    /// a binding that outlives the region: it would dangle.
    fn region_store_guard(
        &self,
        name: &str,
        stored_ty: &Type,
        scope: &Scope,
        line: usize,
        at: Id,
    ) -> Result<(), Diagnostic> {
        if let Some(&floor) = self.region_floor.borrow().last() {
            // Module state, which no frame holds, outlives every region.
            let idx = scope.iter().rposition(|f| f.contains_key(name));
            if idx.is_none_or(|i| i < floor) && self.contains_heap(stored_ty) {
                return Err(on_name(cerr!(line, RegionEscape, name), at.col()));
            }
        }
        Ok(())
    }

    /// Refuses, inside a `region`, a call of `callee` that may change both an array made
    /// there and a place that outlives the region: it can move an element from one to the
    /// other. Notes a call that changes such an array alone ([`StoredFnEffects::lent`]).
    fn region_modify_guard(
        &self,
        callee: &str,
        given: &[(&Expr, &Type)],
        scope: &Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let Some(&floor) = self.region_floor.borrow().last() else {
            return Ok(());
        };
        let gives = |t: &Type| {
            self.reaches(t, &|t| match t.elem().is_some_and(|e| self.contains_heap(e)) {
                true => Reach::Yes,
                false => Reach::Parts,
            })
        };
        let roots = given
            .iter()
            .filter_map(|(e, t)| Some((crate::project::place_root(e)?, *t)));
        let (made, outer): (Vec<_>, Vec<_>) =
            roots.partition(|(n, _)| scope[floor..].iter().any(|f| f.contains_key(n)));
        let Some((name, _)) = made.into_iter().find(|(_, t)| gives(t)) else {
            return Ok(());
        };
        if let Some((keeper, _)) = outer.iter().find(|(_, t)| self.contains_heap(t)) {
            let place = format!("`{keeper}`");
            return Err(cerr!(
                line,
                RegionLent,
                name,
                callee = DeclName(callee),
                place
            ));
        }
        let module = self.frame.borrow().here.clone();
        let callee = callee.to_string();
        let lent = Lent {
            callee,
            name,
            module,
            line,
        };
        self.acc.borrow_mut().stored.lent.push(lent);
        Ok(())
    }

    /// Refuses, inside a `region`, a heap-carrying argument to a `consume`
    /// parameter: the arena frees it at the closing brace, so no callee can
    /// own it. Judged by the argument's type. It also refuses a value made
    /// before the region, because the type cannot say which allocation is the
    /// arena's.
    fn region_consume_guard(
        &self,
        callee: &str,
        idx: usize,
        arg_ty: &Type,
        line: usize,
    ) -> Result<(), Diagnostic> {
        if self.region_floor.borrow().is_empty() || !self.contains_heap(arg_ty) {
            return Ok(());
        }
        let callee = DeclName(callee);
        Err(cerr!(line, RegionConsume, arg = idx + 1, callee))
    }

    // ---- expressions ----------------------------------------------------

    /// Types an expression and, while recording, records the answer against
    /// the node's address. All recording happens here.
    fn expr(
        &self,
        expr: &Expr,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        if let Some(ty) = is_dot_call(expr).then(|| self.received_as(expr)).flatten() {
            return Ok(ty);
        }
        if let Expr::Var { name, line, id }
        | Expr::Call {
            name,
            line,
            id,
            form: CallForm::Plain,
            ..
        } = expr
        {
            self.note_use(scope, name, *line, *id);
        }
        let mut typed = self.expr_inner(expr, scope, expected, fn_ret);
        if let (Expr::Var { name, .. }, Ok(found), Some(want)) = (expr, &typed, expected) {
            if let Err(d) = self.grow(name, found, want, scope) {
                typed = Err(d);
            }
        }
        let typed = typed.map_err(|d| on_start(d, expr.start()));
        if !self.recording() {
            return typed;
        }
        self.note_method(expr);
        let t = match typed {
            // What a call says of a receiver the typed judgment refuses
            // follows from that refusal.
            Err(_) if self.refused_receiver(expr) => self.judged()?,
            typed => typed?,
        };
        let key = expr.id();
        assert_ne!(
            key,
            NodeId::NONE,
            "the checker typed a node no numbering reached: {expr:?}"
        );
        let mut pending = self.pending_subst.take();
        let call = self.pending_call.take();
        let mut recorded = t.clone();
        crate::types::decay_unions(&mut recorded, self);
        for ty in (pending.iter_mut().flat_map(|(_, s)| s)).filter_map(|(_, a)| a.ty_mut()) {
            crate::types::decay_unions(ty, self);
        }
        if let Some(r) = &mut self.acc.borrow_mut().record {
            if let Some(d) = call {
                r.calls.insert(key, d);
            }
            if matches!(expr, Expr::Match { .. } | Expr::IfExpr { .. }) {
                r.joins.insert(key, recorded.clone());
            }
            r.node_types.insert(key, recorded);
            if let Some(call) = pending {
                r.node_substs.insert(key, call);
            }
        }
        Ok(t)
    }

    /// Whether `e` is a dot call on a receiver recorded as [`Type::Err`].
    fn refused_receiver(&self, e: &Expr) -> bool {
        let Expr::Call { args, form, .. } = e else {
            return false;
        };
        if !form.has_receiver() {
            return false;
        }
        let acc = self.acc.borrow();
        let types = acc.record.as_ref().map(|r| &r.node_types);
        (types.zip(args.first())).is_some_and(|(t, a)| t.get(&a.id()) == Some(&Type::Err))
    }

    /// Types an expression. `expected` is the type the context wants; `fn_ret`
    /// is the enclosing function's return type, for `?`.
    fn expr_inner(
        &self,
        expr: &Expr,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        // A slot whose own type is refused asks for nothing.
        let expected = expected.filter(|t| **t != Type::Err);
        // An expected function type is a stored function value position.
        // A lambda or bare function name there is a
        // defunctionalization source; a binding (`let g = h`) falls through.
        if let Some(exp) = expected {
            if matches!(*crate::types::resolved(exp, self), Type::Fn(..)) {
                match expr {
                    Expr::Lambda { .. } => return self.stored_fn_lambda(expr, exp, scope, fn_ret),
                    Expr::Var { name, line, id }
                        if self.lookup(scope, name).is_none() && self.sig(name).is_some() =>
                    {
                        return self
                            .stored_fn_named(name, exp, *line)
                            .map_err(|d| on_name(d, id.col()));
                    }
                    _ => {}
                }
            }
        }
        if expected == Some(&Type::PROP) {
            if let Some(t) = self.claim(expr, scope, fn_ret)? {
                return Ok(t);
            }
        }
        match expr {
            // Ownership is movecheck's question.
            Expr::Consume { place, .. } => self.expr(place, scope, expected, fn_ret),
            // A frame in a result clause is `core::check`'s; a body holds none.
            Expr::Forall { line, .. } | Expr::Bounded { line, .. } => Err(cerr!(*line, ForallForm)),
            // An integer literal takes the expected sized type or type with a
            // `FromNat` impl, else `Int`. The lexer wraps literals above
            // i64::MAX into the i64 bit pattern, so a negative `n` here is one,
            // valid only as a `UInt64`.
            Expr::Int(n, _) => match (
                expected.filter(|t| *n >= 0 && self.from_nat(t)),
                expected.and_then(|t| self.literal_int(t)),
            ) {
                (Some(t), _) => Ok(t.clone()),
                (_, Some(t)) if t != Type::Int => Ok(t),
                _ => {
                    if *n < 0 {
                        Err(cerr!(
                            *self.stmt_line.borrow(),
                            IntLiteralOverflow,
                            n = *n as u64
                        ))
                    } else {
                        Ok(Type::Int)
                    }
                }
            },
            // A byte literal takes the expected integer type, else
            // `UInt8`.
            Expr::Byte(_, _) => match expected.and_then(|t| self.literal_int(t)) {
                Some(t) => Ok(t),
                _ => Ok(Type::IntN {
                    bits: 8,
                    signed: false,
                }),
            },
            Expr::Float(_, _) => Ok(match expected.map(|t| self.base(t)) {
                Some(Type::Float32) => Type::Float32,
                _ => Type::Float,
            }),
            Expr::Bool(_, _) => Ok(Type::Bool),
            Expr::Str(_, _) => Ok(expected
                .and_then(|t| self.from_string(t))
                .unwrap_or(Type::string())),
            Expr::Var { name, line, id } => {
                if name == crate::sums::option().failure() {
                    // The expectation is resolved to find the Option, but the
                    // written type is returned, so an alias keeps its name.
                    return match expected.map(|t| self.base(t)) {
                        Some(b) if crate::types::option_payload(&b).is_some() => {
                            Ok(expected.unwrap().clone())
                        }
                        _ => Err(cerr!(line, InferNone)),
                    };
                }
                // A binding shadows a variant of its name, as the core reads it.
                if let Some(b) = self.lookup(scope, name) {
                    // A name a failed statement bound: its refusals are that
                    // statement's.
                    if b.ty == Type::Err {
                        self.unknown.set(true);
                    }
                    return Ok(b.ty);
                }
                // An integer const parameter is an `Int64` value, a `Bool` one
                // a `Bool` and a variant one its enum; each instance reads its
                // constant.
                let tp = (self.frame.borrow().consts.iter())
                    .find(|tp| tp.name == *name)
                    .cloned();
                if let Some(tp) = tp {
                    return Ok(match (tp.kind, tp.refined) {
                        (Kind::Bool, _) => Type::Bool,
                        (Kind::Enum, Some(e)) => Type::Named(e.into()),
                        _ => Type::Int,
                    });
                }
                // A bare function name as a value is a stored function value
                // source: `let g = double` takes its signature.
                if let Some((sptys, sret)) = self.sig(name) {
                    self.storable_named_fn(name, *line)
                        .map_err(|d| on_name(d, id.col()))?;
                    let sig = Type::Fn(sptys.to_vec(), Box::new(sret.clone()));
                    let source = StoredSource {
                        sig: self.base(&sig),
                        named: Some(name.clone()),
                        lambda: None,
                    };
                    self.acc.borrow_mut().stored.sources.push(source);
                    return Ok(sig);
                }
                self.judged()
            }
            Expr::Unary { op, expr, line, .. } => {
                // A negated integer literal is one literal: `-128` fits `Int8`
                // although `128` does not, and `-1` fits no unsigned type. It
                // takes the expected sized type, and the typed judgment checks
                // its value whole (`checker::misfit`).
                if *op == UnOp::Neg && matches!(**expr, Expr::Int(_, _)) {
                    return Ok(expected
                        .and_then(|t| self.literal_int(t))
                        .unwrap_or(Type::Int));
                }
                // Every unary operator preserves its type, so the expectation
                // flows through: `let a: Float32 = -0.5`.
                let written = self.expr(expr, scope, expected, fn_ret)?;
                if let Some(ret) = self.unary_member(*op, &written, *line)? {
                    return Ok(ret);
                }
                let t = self.base(&written);
                match op {
                    // `-v` on a float vector flips each lane's sign bit, unlike
                    // `0.0 - v`, which loses the sign of a zero. On integer
                    // lanes it wraps, as the scalar does.
                    UnOp::Neg
                        if t.is_numeric()
                            || vector::of(&t).is_some_and(|v| self.lane_number(v.0)) =>
                    {
                        Ok(t)
                    }
                    UnOp::Not if t == Type::Bool => Ok(Type::Bool),
                    // `~` complements an integer within its width, or
                    // a mask lane-wise. `!` stays the Bool operator.
                    UnOp::BitNot
                        if t.is_integral()
                            || vector::of(&t)
                                .is_some_and(|v| v.0.is_integral() || *v.0 == Type::Bool) =>
                    {
                        Ok(t)
                    }
                    UnOp::Neg | UnOp::Not | UnOp::BitNot => self.judged(),
                }
            }
            Expr::Binary {
                op,
                lhs,
                rhs,
                line,
                id: _,
            } => {
                if *op == BinOp::Implies {
                    return Err(cerr!(*line, ImpliesOutside));
                }
                // A literal operand takes the other operand's sized or
                // `FromNat` type, so the other is read first: `h ^
                // 14695981039346656037` is a `UInt64` where `h` is one.
                let reads_other = |e: &Expr| {
                    matches!(
                        e,
                        Expr::Int(..)
                            | Expr::StructLit { .. }
                            | Expr::ArrayLit { .. }
                            | Expr::MapLit { .. }
                    ) || is_none(e)
                        || vector::unsized_call(e)
                };
                let (lt, rt) = match (&**lhs, &**rhs) {
                    (l, r)
                        if reads_other(l)
                            && !is_none(r)
                            && (is_none(l)
                                || std::mem::discriminant(l) != std::mem::discriminant(r)) =>
                    {
                        let rt = self.expr(rhs, scope, None, fn_ret)?;
                        (self.literal(lhs, &rt, scope, fn_ret)?, rt)
                    }
                    _ => {
                        let lt = self.expr(lhs, scope, None, fn_ret)?;
                        let rt = self.literal(rhs, &lt, scope, fn_ret)?;
                        (lt, rt)
                    }
                };
                if let BinOp::Eq | BinOp::NotEq = op {
                    self.can_equal(lhs, &rt, *op, *line)?;
                    self.can_equal(rhs, &lt, *op, *line)?;
                }
                // An operator on a user type calls the member that states it.
                let operator = crate::prelude::operator(Sign::Bin(*op));
                if let Some(o) = operator {
                    let (x, y) = if o.swap { (&rt, &lt) } else { (&lt, &rt) };
                    let (proto, member) = (o.protocol, o.member);
                    if let Some((imp, _, ret)) = self.impls.taking(proto, member, x, y, self) {
                        let open = !imp.implied && imp.type_bounds.iter().next().is_none();
                        if open || self.has_impl(proto, x) {
                            return Ok(ret);
                        }
                    } else if let Some(ret) = self.implied_operator(o, x, y) {
                        return Ok(ret);
                    }
                    if let Some(ret) = self.bound_operator(o, x, Some(y)) {
                        return Ok(ret);
                    }
                    if !o.compares() {
                        let at = (&**rhs, scope, fn_ret);
                        if let Some(want) = self.read_literal(proto, member, &lt, at, *line)? {
                            self.record_type(rhs, &want);
                            let (_, _, ret) = (self.impls)
                                .taking(proto, member, &lt, &want, self)
                                .expect("an impl takes its own operand type");
                            return Ok(ret);
                        }
                    }
                }
                let mut l = self.operand(&lt);
                let mut r = self.operand(&rt);
                if l == Type::Int {
                    if let Some(t) = adapt_int_literal(lhs, &r) {
                        l = t;
                    }
                }
                if r == Type::Int {
                    if let Some(t) = adapt_int_literal(rhs, &l) {
                        r = t;
                    }
                }
                if let Some(t) = adapt_byte_literal(lhs, &r) {
                    l = t;
                }
                if let Some(t) = adapt_byte_literal(rhs, &l) {
                    r = t;
                }
                // The pattern of `=~` is a literal of `std/regex.syntax`.
                if *op == BinOp::Match {
                    let regex = self
                        .islands
                        .iter()
                        .find(|i| i.ty == crate::gen::REGEX_ISLAND);
                    if let Some(island) = regex {
                        self.note_site(rhs, island);
                    }
                }
                // A float literal adapts to a `Float32` sibling.
                if l == Type::Float && r == Type::Float32 && matches!(**lhs, Expr::Float(_, _)) {
                    l = Type::Float32;
                }
                if r == Type::Float && l == Type::Float32 && matches!(**rhs, Expr::Float(_, _)) {
                    r = Type::Float32;
                }
                let ty = self.binop_type(*op, l, r, *line);
                // A type with an impl of the operator is told which operands
                // its impls miss; `==` and `<` have refusals that say so.
                match operator {
                    Some(o)
                        if ty.is_err()
                            && !o.compares()
                            && !(self.impls).operands(o.protocol, o.member, &lt).is_empty() =>
                    {
                        let (proto, name) = (o.protocol, o.member);
                        Err(cerr!(
                            *line,
                            NoImplTakes,
                            recv = lt,
                            proto,
                            name,
                            operand = rt
                        ))
                    }
                    _ => ty,
                }
            }
            Expr::Call {
                form,
                given,
                mark,
                name,
                args,
                type_args,
                line,
                id,
            } => {
                let at = (expr.id(), form);
                let placed;
                let args = match given.names() {
                    [] => args,
                    names => {
                        placed = self
                            .place(name, at, (args, names), *line, scope, fn_ret)
                            .map_err(|d| spelled_at(d, *line, id.col(), name, self.spellings))?;
                        &placed
                    }
                };
                // `fork f(..)` is the task of the call, so the call answers inside it.
                let inner;
                let expected = match (mark, expected) {
                    (Mark::Fork, Some(e)) => {
                        inner = self.base(e).task_of().cloned();
                        inner.as_ref()
                    }
                    (Mark::Fork, None) => None,
                    _ => expected,
                };
                let t = self
                    .call(name, at, args, type_args, *line, scope, expected, fn_ret)
                    .map_err(|d| spelled_at(d, *line, id.col(), name, self.spellings))?;
                if *mark == Mark::Fork {
                    self.forkable(name, form, &t, *line, scope)
                        .map_err(|d| spelled_at(d, *line, id.col(), name, self.spellings))?;
                }
                let t = match mark {
                    Mark::Fork => Type::task(t),
                    _ => t,
                };
                // `schemaOf<T>()` lowers through the literal it stands for, so
                // the checker types those nodes too (`project::schema`).
                if let (
                    "schemaOf",
                    [Arg::Type(Type::Named(tn) | Type::App(Head::Decl(tn), _))],
                    true,
                ) = (name.as_str(), type_args.as_slice(), self.recording())
                {
                    if let Some(lit) = self.decl(tn).and_then(|d| self.expansions.schema(expr, d)) {
                        self.record_desugar(scope, |c, sc| {
                            let _ = c.expr(lit, sc, Some(&t), fn_ret);
                        });
                    }
                }
                Ok(t)
            }
            Expr::Match {
                scrutinee,
                arms,
                stmt_pos,
                nest,
                line,
                id: _,
            } => {
                if let Some(f) = nest.as_ref().and_then(|n| n.fault.as_ref()) {
                    let ((line, col), end) = (f.at, f.at.1 + f.width);
                    return Err(match &f.why {
                        Why::Unbound(name) => cerr_at!(line, (col, end), PatternUnbound, name),
                        Why::Twice(name) => cerr_at!(line, (col, end), PatternNameTwice, name),
                        Why::Empty => cerr_at!(line, (col, end), PatternEmptyRange),
                        Why::Unreached => cerr_at!(line, (col, end), PatternUnreached),
                        Why::Cases(count) => {
                            let limit = crate::patterns::CASES;
                            cerr_at!(line, (col, end), PatternCases, count, limit)
                        }
                    });
                }
                let whole = nest.as_ref().is_some_and(|n| n.within.is_none());
                let outer =
                    whole.then(|| std::mem::take(&mut self.frame.borrow_mut().alternatives));
                let t =
                    self.check_match(scrutinee, arms, *stmt_pos, *line, scope, expected, fn_ret);
                if let Some(outer) = outer {
                    self.frame.borrow_mut().alternatives = outer;
                }
                t
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch,
                line,
                id: _,
            } => self.check_if_expr(
                cond,
                then_branch,
                else_branch.as_deref(),
                *line,
                scope,
                expected,
                fn_ret,
            ),
            Expr::Try { expr, line, id: _ } => self.check_try(expr, *line, scope, fn_ret),
            Expr::StructLit {
                name,
                alias,
                fields,
                line,
                id: _,
            } => {
                // Where a union with a case of this name is wanted, the record
                // is that case. One with a rule is checked as a record first.
                let ruled = || self.decl(name).is_some_and(|d| d.predicate.is_some());
                let case = (expected.filter(|u| crate::types::decl_name(u) != Some(name)))
                    .and_then(|u| Some((u, crate::types::case_named(u, name, self)?)))
                    .filter(|_| !ruled());
                let want = case.as_ref().map(|(_, m)| m).or(expected);
                let got = self.check_struct_lit(
                    (expr, alias.as_deref()),
                    name,
                    fields,
                    *line,
                    scope,
                    want,
                    fn_ret,
                )?;
                Ok(match case {
                    Some((u, _)) if !self.has_open(u) && self.assignable(&got, u) => u.clone(),
                    _ => got,
                })
            }
            Expr::Field {
                expr,
                field,
                line,
                id,
            } => {
                let ety = self.expr(expr, scope, None, fn_ret)?;
                self.note_member(&ety, *line, *id);
                if let Some(t) = self.named_part(&ety, field, id.0, expr, scope, fn_ret, *line)? {
                    return Ok(t);
                }
                self.field_visible(&ety, field, "read", *line)?;
                // `x.length` on a type with an `impl Length` calls its member,
                // and the type has no field of that name (`LengthFieldAndImpl`).
                let length = Role::Length;
                let calls = field == crate::prelude::LENGTH
                    && self.impls.has_member(length.name(), &ety, field);
                if let Some(f) = calls
                    .then(|| self.impls.method(length.name(), &ety, field))
                    .flatten()
                {
                    let recv = (std::slice::from_ref(&**expr), false);
                    return self.call_declared(&f, recv, &[], *line, scope, None, fn_ret);
                }
                match self.base(&ety) {
                    Type::Err => Ok(Type::Err),
                    // Only where std/types/builtins implements the member's
                    // protocol, so a record's `length` field still reads.
                    t if (crate::prelude::measured_by(field))
                        .is_some_and(|r| crate::prelude::built_in(r.name(), &t)) =>
                    {
                        Ok(Type::Int)
                    }
                    ref t
                        if let Some(of) = crate::prelude::column(t, field)
                            && self.at_home(t) =>
                    {
                        Ok(Type::array(of.clone()))
                    }
                    // Reading a `lazy T` field forces it and yields `T`.
                    Type::Record(rfields) => rfields
                        .iter()
                        .find(|f| &f.name == field)
                        .map(|f| crate::types::forced(&f.ty))
                        .map_or_else(|| self.judged(), Ok),
                    _ => self.judged(),
                }
            }
            Expr::TryConstruct {
                name,
                type_args,
                args,
                line,
                ..
            } => {
                let base = match self.decl(name) {
                    Some(d) if crate::ctor::valued(d) => {
                        return Err(value_construct(d, type_args, *line));
                    }
                    Some(d) if !type_args.is_empty() => {
                        let (want, got) = (d.type_params.len(), type_args.len());
                        return Err(cerr!(*line, TypeArity, name = DeclName(&d.name), want, got));
                    }
                    Some(d) if d.members.is_empty() && d.base.is_scalar() => d.base.clone(),
                    _ => return self.judged(),
                };
                if args.len() != 1 {
                    return self.judged();
                }
                let aty = self.expr(&args[0], scope, Some(&base), fn_ret)?;
                if !self.assignable(&aty, &base) {
                    return self.judged();
                }
                Ok(Type::option(Type::Named(name.clone().into())))
            }
            Expr::ArrayLit { elems, line, id: _ } => {
                if let Some((ty, (callee, args, takes))) =
                    expected.and_then(|t| Some((t, self.from_items(t)?)))
                {
                    if let Some(takes) = takes.filter(|n| *n != elems.len() as i128) {
                        let has = elems.len();
                        return Err(cerr!(line, LiteralLength, ty, takes, has));
                    }
                    let call = self.expansions.from_items(expr, ty, callee, args);
                    return self.expr(call, scope, Some(ty), fn_ret);
                }
                // Match the resolved expectation: it may be an alias.
                let written = expected;
                let expected = expected.map(|t| self.base(t));
                let expected = expected.as_ref();
                // An empty `[]` takes its element type from the expectation;
                // against `Array<T, N>` it is an `Array<T, 0>`.
                if elems.is_empty() {
                    return match expected {
                        Some(t) if t.array_of().is_some() => Ok(t.clone()),
                        Some(t) => match t.as_intrinsic() {
                            Some((Intrinsic::BoundedArray, ..)) => Ok(t.clone()),
                            Some((k, e, _)) => Ok(Type::inline(k, e.clone(), 0)),
                            None => Err(cerr!(line, ArrayLiteralNotArray, ty = written.unwrap())),
                        },
                        None => Err(cerr!(line, InferEmptyArray)),
                    };
                }
                // Against `Array<T>` the literal is that growable array;
                // otherwise it is a fixed-size `Array<T, N>`.
                let (elem_expected, grows) = match expected {
                    Some(t) if t.array_of().is_some() => (t.array_of().cloned(), true),
                    Some(t) => (t.as_intrinsic().map(|(_, e, _)| e.clone()), false),
                    None => (None, false),
                };
                // Rows of several lengths share a type as growable arrays, whose
                // element the first row that has one fixes.
                let row = |e: &Expr| match e {
                    Expr::ArrayLit { elems, .. } => Some(elems.len()),
                    _ => None,
                };
                let free = elem_expected.is_none();
                let ragged = free
                    && elems.iter().all(is_literal)
                    && elems.iter().any(|e| row(e) != row(&elems[0]));
                let lead = match ragged {
                    true => elems.iter().position(|e| row(e) != Some(0)).unwrap_or(0),
                    false => 0,
                };
                let hint = match ragged {
                    true => Some(growable()),
                    false => elem_expected.as_ref(),
                };
                let first = self.expr(&elems[lead], scope, hint, fn_ret)?;
                // An open parameter settles nothing; the first element does.
                let settles = |t: &Type| type_still_open(t) && !type_still_open(&first);
                let mut elem_ty = match elem_expected {
                    Some(t) if self.is_open_param(&t) || settles(&t) => first.clone(),
                    other => other.unwrap_or(first.clone()),
                };
                // The lead is not typed twice: that doubles what it records.
                for (i, e) in elems.iter().enumerate() {
                    let t = if i == lead {
                        first.clone()
                    } else {
                        self.expr(e, scope, Some(&elem_ty), fn_ret)?
                    };
                    if free {
                        elem_ty = self.joined_part(elem_ty, &t, *line);
                    }
                    if !self.coercible(&t, &elem_ty) {
                        return Err(cerr!(line, ArrayElementMismatch, elem_ty, t));
                    }
                    self.prove_coercion(e, &elem_ty, *line)?;
                    self.prove_string_interpolation(e, &elem_ty, scope, fn_ret, *line)?;
                }
                if let Some((Intrinsic::BoundedArray, _, n)) = expected.and_then(Type::as_inline) {
                    Ok(Type::inline(Intrinsic::BoundedArray, elem_ty, n))
                } else if grows {
                    Ok(Type::array(elem_ty))
                } else {
                    Ok(Type::inline(Intrinsic::ArrayN, elem_ty, elems.len()))
                }
            }
            Expr::MapLit {
                entries,
                line,
                id: _,
            } => {
                // Match the resolved expectation: it may be an alias.
                let written = expected;
                let expected = expected.map(|t| self.base(t));
                let (key_ty, val_expected) = match &expected {
                    Some(t) if let Some((k, v)) = t.map_of() => (Some(k.clone()), Some(v.clone())),
                    _ => (None, None),
                };
                if entries.is_empty() {
                    return match (&key_ty, &val_expected) {
                        (Some(k), Some(v)) => Ok(Type::map(k.clone(), v.clone())),
                        _ if written.is_some() => {
                            Err(cerr!(line, MapLiteralNotMap, ty = written.unwrap()))
                        }
                        _ => Err(cerr!(line, InferEmptyMap)),
                    };
                }
                // The key type is the expected one, else `String`.
                let key_ty = key_ty.unwrap_or(Type::string());
                let first_val = self.expr(&entries[0].1, scope, val_expected.as_ref(), fn_ret)?;
                // An open parameter settles nothing; the first value does.
                let free = val_expected.is_none();
                let mut val_ty = match val_expected {
                    Some(t) if self.is_open_param(&t) => first_val.clone(),
                    other => other.unwrap_or_else(|| first_val.clone()),
                };
                for (i, (k, v)) in entries.iter().enumerate() {
                    let kt = self.expr(k, scope, Some(&key_ty), fn_ret)?;
                    if !self.key_fits(&kt, &key_ty) {
                        return Err(cerr!(line, MapLiteralKeyMismatch, key_ty, kt));
                    }
                    self.prove_coercion(k, &key_ty, *line)?;
                    self.prove_string_interpolation(k, &key_ty, scope, fn_ret, *line)?;
                    // Entry 0's value is not typed twice.
                    let vt = if i == 0 {
                        first_val.clone()
                    } else {
                        self.expr(v, scope, Some(&val_ty), fn_ret)?
                    };
                    if free {
                        val_ty = self.joined_part(val_ty, &vt, *line);
                    }
                    if !self.coercible(&vt, &val_ty) {
                        return Err(cerr!(line, MapValueMismatch, val_ty, vt));
                    }
                    self.prove_coercion(v, &val_ty, *line)?;
                    self.prove_string_interpolation(v, &val_ty, scope, fn_ret, *line)?;
                }
                Ok(Type::map(key_ty, val_ty))
            }
            // A lambda here has no function type from context: a legal one is
            // taken above or by `call`'s `fn`-typed parameter.
            Expr::Lambda {
                params, body, line, ..
            } => {
                // With each parameter's type written, the body fixes the rest.
                let written = params.iter().map(|p| p.ty.clone());
                let Some(ptys) = written.collect::<Option<Vec<_>>>() else {
                    if let Some(name) = crate::ast::generic_value(params, body) {
                        return Err(cerr!(line, GenericNeedsFnType, name = DeclName(name)));
                    }
                    return Err(cerr!(line, LambdaNeedsFnType));
                };
                let sig = Type::Fn(ptys, Box::new(Type::Unit));
                let ret = self.lambda_return(expr, &sig, scope)?;
                let Type::Fn(ptys, _) = sig else {
                    unreachable!()
                };
                let sig = Type::Fn(ptys, Box::new(ret));
                self.stored_fn_lambda(expr, &sig, scope, fn_ret)
            }
        }
    }

    /// [`Checker::field_visible`] of a step of a store, which a named part writes with no column.
    fn store_visible(&self, ty: &Type, field: &str, at: Id, line: usize) -> Result<(), Diagnostic> {
        match at.col() {
            0 => Ok(()),
            _ => self.field_visible(ty, field, "write", line),
        }
    }

    /// Refuses `verb` on field `field` of `ty` where the field is private and
    /// this module is not the one that declares `ty`. Code a generator wrote
    /// reads as its own module, which a banner names.
    fn field_visible(
        &self,
        ty: &Type,
        field: &str,
        verb: &str,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let (Type::Named(n) | Type::App(Head::Decl(n), _)) = ty else {
            return Ok(());
        };
        let Some(d) = self.decl(n).filter(|d| d.private_field(field)) else {
            return Ok(());
        };
        let (here, expanding) = {
            let frame = self.frame.borrow();
            (frame.here.clone(), frame.expanding)
        };
        let written = |m: &Option<Name>| m.as_deref().is_some_and(|m| m.contains("generated by "));
        // A declaration with no module is the root's, which no module reads,
        // or the prelude's, whose fields every module reads.
        if expanding
            || d.module.is_none()
            || here == d.module
            || written(&here)
            || written(&d.module)
        {
            return Ok(());
        }
        let ty = d.name.rsplit_once('$').map_or(d.name.as_str(), |(_, t)| t);
        Err(cerr!(line, FieldPrivate, field, ty, verb))
    }

    /// Whether the code being checked is in the module that declares the built-in type `ty`.
    fn at_home(&self, ty: &Type) -> bool {
        let frame = self.frame.borrow();
        frame.expanding || (self.home_of(ty)).is_some_and(|(_, home)| home == frame.here.as_deref())
    }

    /// Whether the function being checked is a member of `imp`.
    fn owns_frame(&self, imp: &ImplBlock) -> bool {
        let frame = self.frame.borrow();
        (imp.methods.iter()).any(|m| imp.member(&m.name).as_deref() == Some(frame.name.as_str()))
    }

    /// Checks `(a, b)`. Each part is read as the one the expected tuple has in its
    /// place, and has that type where it fits it.
    fn check_tuple(
        &self,
        fields: &[(String, Expr)],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let wanted = expected
            .and_then(|t| crate::types::record_fields(t, self))
            .filter(|fs| positional(fs) && fs.len() == fields.len());
        let mut parts = Vec::with_capacity(fields.len());
        for (i, (_, value)) in fields.iter().enumerate() {
            let want = wanted.as_ref().map(|fs| &fs[i].ty);
            let got = self.expr(value, scope, want, fn_ret)?;
            let Some(want) = want.filter(|w| !self.has_open(w)) else {
                parts.push(got);
                continue;
            };
            self.prove_coercion(value, want, line)?;
            self.prove_string_interpolation(value, want, scope, fn_ret, line)?;
            parts.push(match self.coercible(&got, want) {
                true => want.clone(),
                false => got,
            });
        }
        Ok(Type::tuple(parts))
    }

    /// Checks `Name { field: expr, ... }`, solving a generic record's
    /// parameters. An unknown or non-record type, or a field unknown, repeated
    /// or missing, is [`Checker::judged`]. A literal written by an alias of the record takes
    /// the arguments the alias writes.
    fn check_struct_lit(
        &self,
        (lit, alias): (&Expr, Option<&str>),
        name: &str,
        fields: &[(String, Expr)],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        if name == TUPLE {
            return self.check_tuple(fields, line, scope, expected, fn_ret);
        }
        let decl = self.decl(name);
        let private = decl.and_then(|d| d.first_private_field());
        if let Some(f) = private.filter(|_| !self.in_derived(scope)) {
            self.field_visible(&Type::Named(name.into()), f, "build", line)?;
        }
        // No program declares a generation record; `prelude::gen_record` does. A synthesized decoder builds one in generation code
        // (`vyrn_genwasm`'s `Decoders::materialize`).
        if decl.is_none() && !(crate::prelude::is_gen_record(name) && self.frame.borrow().in_gen) {
            return self.judged();
        }
        let named = Type::Named(name.into());
        let Some(rfields) = crate::types::record_fields(&named, self) else {
            return self.judged();
        };
        for (field, value) in fields {
            self.note_field(name, field, value.start());
        }
        let mut provided = crate::hash::QuickSet::default();
        let mut subst: QuickMap<String, Bound> = QuickMap::default();
        // The record's parameters are renamed apart from the enclosing
        // function's, as a callee's are ([`Checker::check_declared_call`]).
        let pairs = self.rename_apart(decl.map_or(&[][..], |d| &d.type_params));
        // What the alias applies the record to, its own parameters renamed apart too.
        let applied = (alias.and_then(|a| self.decl(a))).map(|a| {
            // An alias of a record is the union of it alone.
            let of = match &a.base {
                Type::Union(members) if members.len() == 1 => &members[0],
                of => of,
            };
            crate::types::substitute(of, &self.rename_apart(&a.type_params)[..])
        });
        if let Some(Type::App(_, args)) = &applied {
            let fixed = (pairs.iter().zip(args.iter()))
                .map(|((_, f), arg)| (f.clone(), Bound::from(arg.clone())))
                .filter(|(_, arg)| !self.mentions_open_param(arg));
            subst.extend(fixed);
        }
        // The expected type seeds the solve: a field may not determine its
        // parameter (`[]` for `Array<T>`, or `Handle<T>`, which stores no `T`).
        if !pairs.is_empty() {
            if let Some(want) = expected {
                let mine = Type::App(
                    Head::Decl(name.into()),
                    pairs
                        .iter()
                        .map(|(tp, f)| fresh_param(tp, f).of_param())
                        .collect(),
                );
                let _ = self.unify(&mine, want, &mut subst, line);
                // Keep only what the expectation settles: `T = T` from an
                // enclosing open literal would look solved.
                subst.retain(|_, arg| !self.mentions_open_param(arg));
            }
        }
        for (fname, _) in fields {
            if !rfields.iter().any(|f| &f.name == fname) || !provided.insert(fname.clone()) {
                return self.judged();
            }
        }
        // Solve in declared field order, the order the backends emit and
        // solve in; the literal's order would answer differently.
        for field in rfields.iter() {
            let Some((_, value)) = fields.iter().find(|(fname, _)| fname == &field.name) else {
                continue; // reported below as a missing field
            };
            let field_ty = crate::types::substitute(&field.ty, &pairs[..]);
            let fty = crate::types::substitute(&field_ty, &subst);
            let vty = self.expr(value, scope, Some(&fty), fn_ret)?;
            self.unify(&field_ty, &vty, &mut subst, line)?;
            // A value that echoes the open parameter (`[]` as `Array<T>`)
            // settles nothing.
            subst.retain(|_, arg| !self.mentions_open_param(arg));
            self.prove_coercion(value, &fty, line)?;
            self.prove_string_interpolation(value, &fty, scope, fn_ret, line)?;
        }
        if rfields.iter().any(|f| !provided.contains(&f.name)) {
            return self.judged();
        }
        // A literal of constants that violates the predicate is refused now.
        if let Some(d) = decl.filter(|d| d.predicate.is_some()) {
            if let Some((false, _)) = crate::validate::constant_verdict(lit, d) {
                let broken = crate::validate::broken(lit, d);
                let whole: &Expr = d.predicate.as_ref().unwrap();
                let mut pred = pred_summary(broken.map_or(whole, |r| r.holds));
                if let Some(rule) = broken.and_then(|r| r.name) {
                    pred = format!("{rule}: {pred}");
                }
                let name = alias.unwrap_or(name);
                return Err(cerr!(line, RecordFailsPredicate, name, pred));
            }
        }
        let Some(decl) = decl.filter(|d| !d.type_params.is_empty()) else {
            return Ok(Type::Named(name.into()));
        };
        for tp in &decl.type_params {
            if solved(&subst, &pairs, &tp.name).is_none() {
                let shape: Vec<String> = decl
                    .type_params
                    .iter()
                    .map(|p| match p == tp {
                        true => "..".to_string(),
                        false => p.name.clone(),
                    })
                    .collect();
                return Err(cerr!(
                    line,
                    InferRecordParam,
                    tp = &tp.name,
                    name,
                    shape = shape.join(", ")
                ));
            }
        }
        let args: Vec<Arg> = (decl.type_params.iter())
            .map(|tp| {
                solved(&subst, &pairs, &tp.name)
                    .expect("solved above")
                    .of_param()
            })
            .collect();
        // A field typed before `T` was solved recorded `Array<T>`; the
        // substitution lets the record's reader replace it.
        if self.recording() {
            self.note_subst(name, &subst, &pairs);
        }
        let built = Type::App(Head::Decl(name.into()), args.into());
        // An alias may write one parameter twice, `Square<T>` of `Pair<T, T>`.
        if let Some(applied) = applied {
            let mut own = QuickMap::default();
            crate::types::solve_param(&applied, &built, &mut own);
            if crate::types::substitute(&applied, &own) != built {
                return Err(cerr!(line, Expected, pty = applied, aty = built));
            }
        }
        Ok(built)
    }

    /// Checks `expr?` and returns the payload type. `expr`'s type implements
    /// `Fallible`, and so does the function's result, with a `Failure` the
    /// operand's is assignable to. An impl in std is intrinsic: the sum's tag 1
    /// succeeds with its payload and tag 0 fails with its payload, or `Unit`.
    fn check_try(
        &self,
        expr: &Expr,
        line: usize,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let ety = self.expr(expr, scope, None, fn_ret)?;
        let ret = fn_ret.ok_or_else(|| cerr!(line, TryOutsideFn))?;
        let failure = self
            .failure_of(&ety)
            .ok_or_else(|| cerr!(line, TryOperand, other = ety))?;
        // A lambda whose return type its body gives has none yet
        // ([`Checker::returned`]).
        let open = *ret == Type::Err;
        let rf = match open {
            true => failure.clone(),
            false => (self.failure_of(ret)).ok_or_else(|| cerr!(line, TryReturn, ret))?,
        };
        if !self.assignable(&failure, &rf) {
            return Err(cerr!(line, TryFailureMismatch, failure, ret, rf));
        }
        let fallible = Role::Fallible;
        // A `Unit` has no value to hand to `fail`, so only a result whose
        // failing variant carries nothing takes it.
        let fails_bare = matches!(ret, Type::Enum(vs)
            if crate::prelude::built_in(fallible.name(), ret) && vs[0].payload.is_empty());
        if failure == Type::Unit && !fails_bare && !open {
            return Err(cerr!(line, TryUnitFailure, ret));
        }
        if let Type::Enum(vs) = &ety {
            if crate::prelude::built_in(fallible.name(), &ety) {
                return Ok(vs[1].payload.first().cloned().unwrap_or(Type::Unit));
            }
        }
        // `Output` is the type of the `success` call the backends emit, so a
        // generic impl solves through the ordinary call path.
        let key = crate::types::type_key(&ety).expect("failure_of found an impl by its key");
        self.call_declared(
            &crate::types::impl_method_name(fallible.name(), &key, fallible.member(1)),
            (std::slice::from_ref(expr), false),
            &[],
            line,
            scope,
            None,
            fn_ret,
        )
    }

    /// The `Failure` of `ty`'s `Fallible` impl: the parameter of its `fail`,
    /// solved where `fail` returns `ty`. `None` where `ty` implements none.
    fn failure_of(&self, ty: &Type) -> Option<Type> {
        let fallible = Role::Fallible;
        if let Type::Enum(vs) = ty {
            if crate::prelude::built_in(fallible.name(), ty) {
                return Some(vs[0].payload.first().cloned().unwrap_or(Type::Unit));
            }
        }
        let key = crate::types::type_key(ty).filter(|k| self.implements(fallible.name(), k))?;
        let fail = crate::types::impl_method_name(fallible.name(), &key, fallible.member(3));
        let f = &self.functions[self.resolve_fn(&fail)?.index()];
        let mut solved = QuickMap::default();
        crate::types::solve_param(&f.ret, ty, &mut solved);
        Some(crate::types::substitute(&f.params.first()?.ty, &solved))
    }

    /// Checks a `match` over a union, a record, or a scalar.
    #[allow(clippy::too_many_arguments)]
    fn check_match(
        &self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        stmt_pos: bool,
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let if_let = stmt_pos && matches!(arms.last(), Some(a) if a.pattern == Pattern::Other);
        // An optional projection's one legal position, typed before
        // `place_result` can refuse it.
        let optional = match fn_ret {
            Some(ret) if if_let => {
                self.optional_scrutinee(scrutinee, &arms[0].pattern, scope, ret, line)?
            }
            _ => None,
        };
        let raw_sty = match optional {
            Some(t) => t,
            None => self.expr(scrutinee, scope, None, fn_ret)?,
        };
        // A transparent sum alias matches as its underlying shape.
        let sty = match &raw_sty {
            Type::Named(n) => match self.decl(n) {
                Some(d) if d.predicate.is_none() && crate::types::is_sum_alias(&d.base) => {
                    crate::types::resolve(&raw_sty, self)
                }
                _ => raw_sty.clone(),
            },
            _ => raw_sty.clone(),
        };
        // `base` answers `Enum` for `Option` and `Result` too.
        let base = self.base(&sty);
        if base.is_integral() || base == Type::Bool || base.is_string() {
            let of = |arm: &MatchArm| self.check_literals(&arm.pattern, &sty, &base, line);
            return self.check_arms(arms, line, scope, expected, fn_ret, stmt_pos, &of);
        }
        let base = match base {
            Type::Record(_) => crate::types::matched(&sty, self),
            base => base,
        };
        let Type::Enum(evs) = base else {
            let form = if if_let { "if let" } else { "match" };
            return Err(cerr!(line, MatchScrutinee, form, sty));
        };
        self.check_match_enum(&sty, &evs, arms, line, scope, expected, fn_ret, stmt_pos)
    }

    /// Checks a block arm, legal only in statement position.
    fn arm_block(
        &self,
        b: &Block,
        stmt_pos: bool,
        line: usize,
        inner_scope: &mut Scope,
        fn_ret: Option<&Type>,
    ) -> Result<(), Diagnostic> {
        if !stmt_pos {
            return Err(cerr!(line, BlockArmAsValue));
        }
        let Some(ret) = fn_ret else {
            return Err(cerr!(line, BlockArmOutsideFn));
        };
        self.block(b, ret, inner_scope);
        Ok(())
    }

    /// The refusal of `op`, which asks `role`, on two values of the `any P`
    /// that `ty` is; `None` where it is none.
    fn any_compared(&self, op: BinOp, role: Role, ty: &Type, line: usize) -> Option<Diagnostic> {
        let p = crate::any::of(ty)?;
        let op = crate::parser::binop_text(op);
        let reads = crate::prelude::declared_or(self.protocols, p);
        let member = match reads.and_then(|d| d.reads()) {
            Some(m) => format!("a.{}() {op} b.{}()", m.name, m.name),
            None => "one member of each".to_string(),
        };
        let role = role.name();
        Some(cerr!(line, AnyCompared, op, ty, p, role, member))
    }

    /// The refusal of a pattern naming `vname`, which is no variant of `sty`,
    /// at `at` where the pattern is spelled. A variant of `sty` written
    /// `vname` in a module that does not import `sty` needs that import.
    fn not_a_variant(
        &self,
        vname: &str,
        sty: &Type,
        evs: &[EnumVariant],
        line: usize,
        at: (usize, usize),
    ) -> Diagnostic {
        let (line, col) = match at {
            (l, c) if c > 0 => (l, c),
            _ => (line, 0),
        };
        if let Some(p) = crate::any::of(sty) {
            return Diagnostic {
                col,
                ..cerr!(line, AnyMatched, ty = sty, p)
            };
        }
        if vname == TUPLE {
            return match col {
                0 => cerr!(line, NotTuple, ty = sty),
                c => cerr_at!(line, (c, c + 1), NotTuple, ty = sty),
            };
        }
        let sp = self.spellings;
        let named = self.decl(vname).is_some();
        let vname = sp.written(vname);
        let hidden = (evs.iter()).find_map(|v| sp.decls.get(&v.name).filter(|(w, _)| w == vname));
        let enum_name = match sty {
            Type::App(Head::Decl(n), _) | Type::Named(n) => Some(n),
            _ => None,
        };
        let d = match (hidden, enum_name) {
            (Some((_, m)), Some(n)) => {
                let here = self.frame.borrow().here.clone();
                let module = sp.import_path(here.as_deref().unwrap_or(&sp.root), m);
                let ty = sp.written(n);
                match crate::types::is_union(sty, self) {
                    true if named => cerr!(line, MemberOfAnotherModule, vname, sty, module),
                    true => cerr!(line, VariantNotImported, vname, ty, name = vname, module),
                    false => cerr!(line, VariantNotImported, vname, ty, name = ty, module),
                }
            }
            _ => cerr!(line, NotAVariant, vname = DeclName(vname), sty),
        };
        match col {
            0 => d,
            c => d.at(c, c + vname.chars().count()),
        }
    }

    /// Binds the payload name `b`, unless it spells a variant of the payload's own
    /// enum: a lone name binds, so the reader who meant the variant would take
    /// every value.
    fn bind_payload(&self, scope: &mut Scope, b: &Binder, ty: Type) -> Result<(), Diagnostic> {
        if let Type::Enum(evs) = &*crate::types::resolved(&ty, self) {
            if evs
                .iter()
                .any(|v| self.spellings.written(&v.name) == b.name)
            {
                let span = (b.col, b.col + b.name.chars().count());
                return Err(cerr_at!(b.line, span, BinderIsVariant, name = &b.name, ty));
            }
        }
        self.bind(scope, &b.name, ty, false, (b.line, b.col));
        Ok(())
    }

    /// Refuses the alternatives of one arm that bind a name to two types: the
    /// arm is one body, read by one set of types.
    fn one_type(&self, shared: &Shared, scope: &Scope) -> Result<(), Diagnostic> {
        let bound = |n: &String| self.lookup(scope, n).map_or(Type::Err, |b| b.ty);
        let tys: Vec<Type> = shared.names.iter().map(bound).collect();
        let mut frame = self.frame.borrow_mut();
        let Some(first) = frame.alternatives.get(&shared.at) else {
            frame.alternatives.insert(shared.at, tys);
            return Ok(());
        };
        let differ = |(a, b): &(&Type, &Type)| a != b && **a != Type::Err && **b != Type::Err;
        match first.iter().zip(&tys).position(|p| differ(&p)) {
            Some(i) => {
                let (name, a, b) = (&shared.names[i], &first[i], &tys[i]);
                let (line, col) = shared.at;
                Err(cerr_at!(line, (col, col + 1), AlternativeTypes, name, a, b))
            }
            None => Ok(()),
        }
    }

    /// Checks a `match` over a sum: every arm a valid variant pattern, its
    /// bindings matching the payloads. Exhaustiveness is the core's rule,
    /// stated where it builds the switch.
    #[allow(clippy::too_many_arguments)]
    fn check_match_enum(
        &self,
        sty: &Type,
        evs: &[EnumVariant],
        arms: &[MatchArm],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
        stmt_pos: bool,
    ) -> Result<Type, Diagnostic> {
        let of = |arm: &MatchArm| {
            let (vname, bind, at) = match &arm.pattern {
                Pattern::Variant(n, b, at) => (n.clone(), b.clone(), at.start()),
                Pattern::Fields(p) => {
                    let Some(_) = evs.iter().find(|v| v.name == p.name) else {
                        return Err(self.not_a_variant(&p.name, sty, evs, line, p.at.start()));
                    };
                    return Err(self.unread_field(sty, p, line));
                }
                // The `??` desugar's patterns name a tag of an
                // `Option` or `Result`: variant 1 succeeds, variant 0 fails.
                // Another enum has no success side as a pattern.
                Pattern::Success(b) | Pattern::Failure(b)
                    if crate::types::option_payload(&Type::Enum(evs.to_vec())).is_some()
                        || crate::types::result_payloads(&Type::Enum(evs.to_vec())).is_some() =>
                {
                    let at = usize::from(matches!(arm.pattern, Pattern::Success(_)));
                    let v = &evs[at];
                    let bind = match v.payload.is_empty() {
                        true => Vec::new(),
                        false => vec![b.clone()],
                    };
                    (v.name.clone(), bind, (0, 0))
                }
                Pattern::Success(_) | Pattern::Failure(_) => {
                    return Err(cerr!(line, DefaultOperand, sty))
                }
                Pattern::Literals(ls, _) => {
                    return Err(cerr!(line, PatternLiteral, l = ls[0].to_string(), sty))
                }
                // Whether `_` may stand here is the core's rule too.
                Pattern::Wild(_) | Pattern::Other => return Ok((Vec::new(), &[][..])),
            };
            // `(a, b)` is the one case of a tuple, whose name the type may give.
            let tuple = vname == TUPLE && crate::types::is_tuple(sty, self);
            let Some(ev) = evs.iter().find(|v| v.name == vname || tuple) else {
                return Err(self.not_a_variant(&vname, sty, evs, line, at));
            };
            // Only a case of another module has a field this body may not bind.
            let hides = (self.decl(&vname))
                .is_some_and(|d| d.module.is_some() && d.first_private_field().is_some());
            let hiding = hides && !self.in_derived(scope);
            if let Some(m) = hiding.then(|| self.case_of(sty, &vname)).flatten() {
                let fields = crate::types::case_fields(&m, self);
                for (b, f) in bind.iter().zip(&fields).filter(|(b, _)| b.name != "_") {
                    let at = if b.line == 0 { line } else { b.line };
                    self.field_visible(&m, &f.name, "match", at)?;
                }
            }
            if self.notes() {
                if let Some(m) = self.case_of(sty, &vname) {
                    for (b, f) in bind.iter().zip(crate::types::case_fields(&m, self)) {
                        self.note_field(&vname, &f.name, (b.line, b.col));
                    }
                }
            }
            if tuple && ev.payload.len() != bind.len() {
                let (want, got) = (ev.payload.len(), bind.len());
                let (line, col) = at;
                return Err(cerr_at!(
                    line,
                    (col, col + 1),
                    TupleArity,
                    ty = sty,
                    want,
                    got
                ));
            }
            if ev.payload.len() != bind.len() {
                return Err(cerr!(
                    line,
                    PatternArity,
                    vname = DeclName(&vname),
                    want = ev.payload.len(),
                    got = bind.len()
                ));
            }
            Ok((bind, &ev.payload[..]))
        };
        self.check_arms(arms, line, scope, expected, fn_ret, stmt_pos, &of)
    }

    /// Checks the pattern of an arm over `sty`, whose base is the scalar
    /// `base`: each literal is a value of `sty`.
    fn check_literals(
        &self,
        p: &Pattern,
        sty: &Type,
        base: &Type,
        line: usize,
    ) -> Result<(Vec<Binder>, &'static [Type]), Diagnostic> {
        let decl = match sty {
            Type::Named(n) => self.decl(n),
            _ => None,
        };
        let refused = |l: &Literal| {
            let rule = decl.and_then(|d| crate::validate::constant_verdict(&l.expr(), d));
            !l.is_of(base) || rule.is_some_and(|(holds, _)| !holds)
        };
        match p {
            Pattern::Literals(ls, at) => match ls.iter().flat_map(Values::ends).find(refused) {
                Some(l) => {
                    let (at, col) = at.start();
                    let at = if at == 0 { line } else { at };
                    let d = cerr!(at, PatternLiteral, l = l.to_string(), sty);
                    Err(d.at(col, col))
                }
                None => Ok((Vec::new(), &[])),
            },
            Pattern::Variant(v, _, at) => Err(self.not_a_variant(v, sty, &[], line, at.start())),
            Pattern::Success(_) | Pattern::Failure(_) => Err(cerr!(line, DefaultOperand, sty)),
            Pattern::Fields(p) => Err(self.not_a_variant(&p.name, sty, &[], line, p.at.start())),
            Pattern::Wild(_) | Pattern::Other => Ok((Vec::new(), &[])),
        }
    }

    /// The record a pattern named `vname` matches in a value of `sty`: a member
    /// of the union, or the record `sty` itself.
    fn case_of(&self, sty: &Type, vname: &str) -> Option<Type> {
        match crate::types::decl_name(sty) == Some(vname) {
            true => Some(sty.clone()),
            false => crate::types::case_named(sty, vname, self),
        }
    }

    /// The refusal of the pattern `p` of a case of `sty`, which names a field
    /// twice, one the case does not have, or one with a single value.
    fn unread_field(&self, sty: &Type, p: &FieldPattern, line: usize) -> Diagnostic {
        let case = self.case_of(sty, &p.name);
        if case.is_none() {
            return cerr!(line, PatternNoFields, name = DeclName(&p.name));
        }
        let fields = case
            .as_ref()
            .and_then(|m| crate::types::record_fields(m, self));
        let name = DeclName(&p.name);
        let mut seen = crate::hash::QuickSet::default();
        for (f, b) in p.fields.iter().zip(&p.binds) {
            let ((line, col), width) = match b.line {
                0 => (p.at.start(), p.name.chars().count()),
                at => ((at, b.col), b.name.chars().count()),
            };
            let span = (col, col + width);
            if !seen.insert(f) {
                return cerr_at!(line, span, PatternFieldTwice, field = f);
            }
            let of = fields
                .iter()
                .flat_map(|fs| fs.iter())
                .find(|g| g.name == *f);
            let Some(field) = of else {
                return cerr_at!(line, span, RecordNoField, name, field = f);
            };
            if let Some(l) = crate::types::only_value(&field.ty, self) {
                return cerr_at!(
                    line,
                    span,
                    PatternOneValue,
                    field = f,
                    name,
                    l = l.to_string()
                );
            }
        }
        cerr!(line, NotAVariant, vname = name, sty)
    }

    /// Whether the body being checked is a member derived for the type of its
    /// `self`, which reads the private fields of every case.
    fn in_derived(&self, scope: &Scope) -> bool {
        self.lookup(scope, "self").is_some_and(|b| {
            let of = crate::types::type_key(&b.ty);
            let mut own = of.iter().flat_map(|k| self.impls.of_key(k));
            own.any(|i| i.derived && self.owns_frame(i))
        })
    }

    /// Checks the arms of a `match` and joins their types. `of` checks an
    /// arm's pattern and answers its binders and, in the same order,
    /// their types.
    #[allow(clippy::too_many_arguments)]
    fn check_arms<'t>(
        &self,
        arms: &[MatchArm],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
        stmt_pos: bool,
        of: &dyn Fn(&MatchArm) -> Result<(Vec<Binder>, &'t [Type]), Diagnostic>,
    ) -> Result<Type, Diagnostic> {
        let mut result: Option<Type> = expected.cloned();
        for arm in arms {
            let (bind, types) = of(arm)?;
            let mut inner = scope.clone();
            if !bind.is_empty() {
                inner.push(QuickMap::default());
                for (b, ty) in bind.iter().zip(types) {
                    self.bind_payload(&mut inner, b, ty.clone())?;
                }
            }
            if !arm.alias.is_empty() {
                inner.push(QuickMap::default());
                for (b, of) in &arm.alias {
                    let ty = self
                        .lookup(&inner, of)
                        .expect("an alias names a payload")
                        .ty;
                    self.bind_payload(&mut inner, b, ty)?;
                }
            }
            if let Some(shared) = &arm.shared {
                self.one_type(shared, &inner)?;
            }
            match &arm.body {
                ArmBody::Expr(e) => {
                    let bty = self.expr(e, &inner, result.as_ref(), fn_ret)?;
                    self.unify_arm(&mut result, expected, bty, line, "`match` arms")?;
                }
                ArmBody::Block(b) => {
                    self.arm_block(b, stmt_pos, line, &mut inner, fn_ret)?;
                }
            }
        }
        match result {
            Some(t) => Ok(t),
            None if stmt_pos => Ok(Type::Unit),
            // No arm and no expectation: the core refuses the missed variants.
            None => self.judged(),
        }
    }

    /// Checks an `if` expression: `else` is required, and the
    /// branches join as match arms do. An `else if` is a nested `IfExpr`.
    #[allow(clippy::too_many_arguments)]
    fn check_if_expr(
        &self,
        cond: &Expr,
        then_branch: &Expr,
        else_branch: Option<&Expr>,
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let Some(else_branch) = else_branch else {
            return Err(cerr!(line, IfNeedsElse));
        };
        self.expr(cond, scope, Some(&Type::Bool), fn_ret)?;
        let mut result: Option<Type> = expected.cloned();
        let tty = self.expr(then_branch, scope, result.as_ref(), fn_ret)?;
        self.unify_arm(&mut result, expected, tty, line, "`if` branches")?;
        let ety = self.expr(else_branch, scope, result.as_ref(), fn_ret)?;
        self.unify_arm(&mut result, expected, ety, line, "`if` branches")
    }

    /// Joins an arm's type into the result type of the arms `form` names and
    /// returns the join. A type the context wrote stands where the arm fits it.
    fn unify_arm(
        &self,
        result: &mut Option<Type>,
        expected: Option<&Type>,
        bty: Type,
        line: usize,
        form: &str,
    ) -> Result<Type, Diagnostic> {
        let joined = match result.take() {
            None => bty,
            // A type the caller has not solved, as the receiver of a member
            // of `SmallArray<T, N>` is expected, takes the arm's own.
            Some(rt)
                if crate::types::decl_name(&rt) == crate::types::decl_name(&bty)
                    && self.open_params(&bty).is_empty()
                    && !self.open_params(&rt).is_empty() =>
            {
                bty
            }
            // Two records of other names, and a record and a union, join by
            // name before one is read as the other by its fields.
            Some(rt) if self.by_name(&rt, &bty) => {
                let wide = expected == Some(&rt) || crate::types::cases(&rt, self).is_some();
                let fits = wide && self.assignable(&bty, &rt);
                let joined = match fits {
                    true => Some(rt.clone()),
                    false => (self.union(&rt, &bty)).and_then(|u| self.declared_union(u)),
                };
                match joined {
                    Some(u) => u,
                    None => return Err(cerr!(line, ArmMismatch, form, rt, bty)),
                }
            }
            Some(rt) if self.assignable(&bty, &rt) => rt,
            // The join is the wider type: keeping a validated `Age` would pass
            // a raw `Int` arm without its check.
            Some(rt) if self.assignable(&rt, &bty) => bty,
            Some(rt) => match self.union(&rt, &bty) {
                Some(u) => u,
                None => return Err(cerr!(line, ArmMismatch, form, rt, bty)),
            },
        };
        *result = Some(joined.clone());
        Ok(joined)
    }

    /// The type of a literal's parts with one of type `t` beside those of
    /// `parts`, where no type is written: they join as arms do, and `parts`
    /// stands where they do not, for the caller to refuse `t`.
    fn joined_part(&self, parts: Type, t: &Type, line: usize) -> Type {
        if self.coercible(t, &parts) {
            return parts;
        }
        let mut r = Some(parts.clone());
        (self.unify_arm(&mut r, None, t.clone(), line, "")).unwrap_or(parts)
    }

    /// Whether `a` and `b` are unions of records or declared records, and not
    /// two of one declaration.
    fn by_name(&self, a: &Type, b: &Type) -> bool {
        use crate::types::decl_name;
        let written = |t: &Type| matches!(t, Type::Union(_)) || decl_name(t).is_some();
        if a == b || !written(a) || !written(b) {
            return false;
        }
        let name = |t| match crate::types::cases(t, self) {
            Some(_) => Some(None),
            None => (crate::types::record_fields(t, self))
                .and_then(|_| decl_name(t))
                .map(Some),
        };
        match (name(a), name(b)) {
            (Some(None), Some(_)) | (Some(_), Some(None)) => true,
            (Some(x), Some(y)) => x != y,
            _ => false,
        }
    }

    /// The union of records `u` as this module or the module of a member
    /// declares it: the first declaration of the same cases, at the instance
    /// that gives them, or `u` itself where a declaration has more. `None`
    /// where neither joins its members, so two records nothing relates do not
    /// join by accident, nor by what another module declares.
    fn declared_union(&self, u: Type) -> Option<Type> {
        use crate::types::{cases, decl_name, solve_param, substitute};
        let Some(ms) = cases(&u, self) else {
            return Some(u);
        };
        let mut within = false;
        let home = |m: &Type| Some(self.decl(decl_name(m)?)?.module.clone());
        let mut homes: Vec<_> = ms.iter().filter_map(home).collect();
        homes.push(self.frame.borrow().here.clone());
        let mut unions: Vec<_> = (self.types.values())
            .filter(|(_, d)| matches!(d.base, Type::Union(_)) && homes.contains(&d.module))
            .collect();
        unions.sort_by_key(|(id, _)| id.index);
        for (_, d) in unions {
            let Some(cs) = cases(&d.base, self) else {
                continue;
            };
            let mut subst = QuickMap::default();
            let of = |m: &Type| cs.iter().find(|c| decl_name(c) == decl_name(m));
            for (m, c) in ms.iter().filter_map(|m| Some((m, of(m)?))) {
                solve_param(c, m, &mut subst);
            }
            if !(ms.iter()).all(|m| of(m).is_some_and(|c| substitute(c, &subst) == *m)) {
                continue;
            }
            within = true;
            let args: Option<Vec<Arg>> = (d.type_params.iter())
                .map(|p| subst.get(&p.name)?.arg())
                .collect();
            if let Some(args) = args.filter(|_| cs.len() == ms.len()) {
                return Some(match args.is_empty() {
                    true => Type::Named(d.name.as_str().into()),
                    false => Type::App(Head::Decl(d.name.as_str().into()), args.into()),
                });
            }
        }
        within.then_some(u)
    }

    /// The union of `a` and `b` ([`crate::types::canonical_union`]). A
    /// validated record or array stays out: a store into its part is checked
    /// against its declared rule, and a union declares none.
    fn union(&self, a: &Type, b: &Type) -> Option<Type> {
        crate::types::canonical_union(&[a.clone(), b.clone()], self).ok()
    }

    /// Whether the module being checked declares `name`, which the link may
    /// have renamed.
    fn declares_here(&self, name: &str) -> bool {
        let here = self.frame.borrow().here.clone();
        let here = here.as_deref().unwrap_or(&self.spellings.root);
        (self.spellings.decls.values()).any(|(written, module)| written == name && module == here)
    }

    /// The refusal of `name(..)` with `got` values, where no function has the
    /// name. A record is built from a value for each field whose type is no
    /// literal; a call with that many is [`crate::ctor`]'s to rewrite, but
    /// where it writes type arguments.
    fn built_from(&self, name: &str, got: usize, line: usize) -> Diagnostic {
        let Some(Type::Record(fields)) = self.decl(name).map(|d| &d.base) else {
            return cerr!(line, UnknownFunction, name = DeclName(name));
        };
        let one_value = |t: &Type| crate::types::one_value(t, self);
        let want = fields.iter().filter(|f| !one_value(&f.ty)).count();
        match want == got {
            true => cerr!(line, RecordTypeArgs, name = DeclName(name)),
            false => cerr!(line, CallArity, shown = DeclName(name), want, got),
        }
    }

    /// The type of the operand `e` beside one of type `other`: a literal
    /// takes `other` where it is sized or has a `FromNat` impl, a record
    /// literal where `other` is a union with a member of its name, an array
    /// or map literal where `other` is a list or a map, and `None` where it is
    /// an `Option`.
    fn literal(
        &self,
        e: &Expr,
        other: &Type,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let takes = match e {
            Expr::Int(..) => {
                (self.literal_int(other)).is_some_and(|t| t != Type::Int) || self.from_nat(other)
            }
            Expr::StructLit { name, .. } => crate::types::case_named(other, name, self).is_some(),
            Expr::ArrayLit { .. } => {
                self.base(other).elem().is_some() || self.from_items(other).is_some()
            }
            Expr::MapLit { .. } => self.base(other).map_of().is_some(),
            e if vector::unsized_call(e) => vector::of(&self.base(other)).is_some(),
            e if is_none(e) => crate::types::option_payload(&self.base(other)).is_some(),
            _ => false,
        };
        let expected = takes.then_some(other);
        self.expr(e, scope, expected, fn_ret)
    }

    /// The operand type the constant or array literal `e` takes in a call of `method` on
    /// `recv`, where no impl of `protocol` takes the type it has alone: the
    /// one type among the impls' whose values hold it, so `v * 2.0` runs the
    /// impl by `Float32` and `v + [3]` the one by `Array<Int64>`. `None` where no impl's operand is of its kind, and a
    /// refusal where two hold it, or where the only one of its kind does not.
    fn read_literal(
        &self,
        protocol: &str,
        method: &str,
        recv: &Type,
        (e, scope, fn_ret): (&Expr, &Scope, Option<&Type>),
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        let constant = |e: &Expr| matches!(e, Expr::Int(..) | Expr::Float(..) | Expr::Byte(..));
        let negated =
            |e: &Expr| matches!(e, Expr::Unary { op: UnOp::Neg, expr, .. } if constant(expr));
        let array = matches!(e, Expr::ArrayLit { .. });
        if !constant(e) && !negated(e) && !array {
            return Ok(None);
        }
        let (mut hold, mut miss) = (Vec::new(), Vec::new());
        for want in self.impls.operands(protocol, method, recv) {
            let base = self.base(&want);
            match self.expr(e, scope, Some(&want), fn_ret) {
                Ok(t) if t == base => {}
                // An array's elements may be of another kind than this impl's.
                Err(_) if array => continue,
                r => {
                    r?;
                    continue;
                }
            }
            let outside = match (int_literal_value(e), &base) {
                (Some(v), Type::IntN { bits, signed }) => misfit("integer", v, *bits, *signed),
                _ => None,
            };
            let held = match outside {
                Some(rule) => Err(cerr!(line; rule)),
                None => self.prove_coercion(e, &want, line),
            };
            match held {
                Ok(()) => hold.push(want),
                Err(d) => miss.push(d),
            }
        }
        if let [first, second, ..] = &hold[..] {
            let (proto, name) = (protocol, method);
            return Err(cerr!(
                line,
                LiteralAmbiguous,
                recv,
                proto,
                name,
                first,
                second
            ));
        }
        match (hold.pop(), miss.pop()) {
            (None, Some(d)) if miss.is_empty() => Err(d),
            (one, _) => Ok(one),
        }
    }

    /// The type recorded for `e`, where the check records.
    fn recorded_type(&self, e: &Expr) -> Option<Type> {
        let acc = self.acc.borrow();
        acc.record.as_ref()?.node_types.get(&e.id()).cloned()
    }

    /// Records `ty` as the type of `e`, for a constant whose place reads it at
    /// another type than its own.
    fn record_type(&self, e: &Expr, ty: &Type) {
        if let Some(r) = &mut self.acc.borrow_mut().record {
            r.node_types.insert(e.id(), ty.clone());
        }
    }

    /// The type of `op` on a `ty` whose own impl states it, or on a parameter
    /// whose bound does.
    fn unary_member(&self, op: UnOp, ty: &Type, line: usize) -> Result<Option<Type>, Diagnostic> {
        let Some(o) = crate::prelude::operator(Sign::Un(op)) else {
            return Ok(None);
        };
        match ty {
            Type::Param(_) if let Some(ret) = self.bound_operator(o, ty, None) => Ok(Some(ret)),
            Type::Param(t) => {
                let t = crate::ast::written_param(t);
                let (sign, bound) = (crate::parser::unop_text(op), o.protocol);
                Err(cerr!(line, ParamNeedsBound, t, sign, bound))
            }
            _ => Ok((self.impls.unary(o.protocol, o.member, ty, self)).map(|(_, _, ret)| ret)),
        }
    }

    /// The result of `o` on `recv` and `operand` by an implied impl
    /// ([`crate::implied`]), whose member takes two values of one type.
    fn implied_operator(
        &self,
        o: &crate::prelude::Operator,
        recv: &Type,
        operand: &Type,
    ) -> Option<Type> {
        if !crate::implied::may(&self.base(recv)) {
            return None;
        }
        // As a written impl's member does, it takes the operands' one type.
        let of =
            crate::types::first_reading(recv, operand, self, |r, o| (r == o).then(|| r.clone()))?;
        let sig = (crate::prelude::declared_or(self.protocols, o.protocol)?
            .methods
            .iter())
        .find(|m| m.name == o.member)?;
        self.has_impl(o.protocol, &of)
            .then(|| crate::types::with_self(sig.ret.clone(), &of))
    }

    /// The result of `o` on `recv`, a type parameter, and `operand`, by a
    /// bound of the parameter that grants the operator's protocol and takes
    /// the operand. `None` where none does.
    fn bound_operator(
        &self,
        o: &crate::prelude::Operator,
        recv: &Type,
        operand: Option<&Type>,
    ) -> Option<Type> {
        let Type::Param(t) = recv else {
            return None;
        };
        if !self.param_has_bound(t, o.protocol) {
            return None;
        }
        let takes = |want: &Type, y: &Type| *want == *y || *want == self.base(y);
        // Bounds that fix nothing read the prelude's table, which builds no
        // declaration.
        if let Some((want, ret)) = (self.grants_plainly(t, o.protocol).then_some(self.protocols))
            .and_then(|declared| crate::prelude::at_defaults(declared, o))
        {
            let fits = match (operand, want) {
                (Some(y), Some(want)) => takes(&want.of(recv), y),
                (None, None) => true,
                _ => false,
            };
            return fits.then(|| ret.of(recv).into_owned());
        }
        let p = crate::prelude::declared_or(self.protocols, o.protocol)?;
        let sig = p.methods.iter().find(|m| m.name == o.member)?;
        self.param_fixes(t, o.protocol).iter().find_map(|fixes| {
            let read = |ty| crate::types::with_self(crate::types::substitute(ty, fixes), recv);
            let fits = match (operand, sig.params.first()) {
                (Some(y), Some(p)) => takes(&read(p), y),
                (None, None) => true,
                _ => false,
            };
            fits.then(|| read(&sig.ret))
        })
    }

    /// The associated type the second operand of `o` is, by name; `None`
    /// where it is `Self`.
    fn operand_assoc(&self, o: &crate::prelude::Operator) -> Option<String> {
        let p = crate::prelude::declared_or(self.protocols, o.protocol)?;
        let sig = p.methods.iter().find(|m| m.name == o.member)?;
        match sig.params.first() {
            Some(Type::Param(a)) => Some(a.to_string()),
            _ => None,
        }
    }

    fn binop_type(&self, op: BinOp, l: Type, r: Type, line: usize) -> Result<Type, Diagnostic> {
        use BinOp::*;
        if matches!(l, Type::Err) || matches!(r, Type::Err) {
            return Ok(Type::Err);
        }
        // On a type parameter, no bound took the operands
        // ([`Checker::bound_operator`]).
        if let Type::Param(t) = &l {
            let operator = crate::prelude::operator(Sign::Bin(op));
            if &r != &l || operator.is_some_and(|o| self.param_has_bound(t, o.protocol)) {
                let t = crate::ast::written_param(t);
                return Err(
                    match operator.and_then(|o| Some((o, self.operand_assoc(o)?))) {
                        Some((o, assoc)) => {
                            let (sign, bound) = (crate::parser::binop_text(op), o.protocol);
                            cerr!(line, ParamTakes, t, sign, r, bound, assoc)
                        }
                        None => cerr!(line, ParamOperand, t, r),
                    },
                );
            }
            return match (op, operator) {
                (_, Some(o)) => {
                    let (sign, bound) = (crate::parser::binop_text(op), o.protocol);
                    Err(cerr!(line, ParamNeedsBound, t, sign, bound))
                }
                (And | Or, _) => Err(cerr!(line, ParamLogic)),
                (Implies, _) => Err(cerr!(line, ImpliesOutside)),
                (Match, _) => Err(cerr!(line, ParamMatch, t)),
                _ => Err(cerr!(line, RangeEnds, l, r)),
            };
        }
        let code = |t: &Type| matches!(t, Type::Named(n) if n == "Code");
        // A built-in type's `+`, `<` and `==` are its impls in std/types/builtins.
        let has = |role: Role, t: &Type| crate::prelude::built_in(role.name(), t);
        match op {
            Implies => Err(cerr!(line, ImpliesOutside)),
            Range if l == r && l.is_integral() => Ok(l),
            Range => Err(cerr!(line, RangeEnds, l, r)),
            // `Code + Code` concatenates fragments.
            Add if code(&l) && code(&r) => Ok(l),
            Add if l == r && has(Role::Add, &l) => Ok(l),
            // Lane-wise. Not in `numeric`, which also gates comparison: a
            // vector's comparison yields a mask, never a `Bool`.
            _ if l == r && vector::of(&l).is_some() => {
                let (lane, n) = vector::of(&l).expect("the guard found it");
                // A type parameter takes the operators its bounds grant.
                let number = match (lane, crate::prelude::operator(Sign::Bin(op))) {
                    (Type::Param(t), Some(o)) if self.param_has_bound(t, o.protocol) => true,
                    (Type::Param(t), Some(o)) if op != Div => {
                        let (sign, bound) = (crate::parser::binop_text(op), o.protocol);
                        return Err(cerr!(line, ParamNeedsBound, t, sign, bound));
                    }
                    _ => lane.is_numeric(),
                };
                match op {
                    Lt | LtEq | Gt | GtEq | Eq | NotEq if number => Ok(vector::mask(n)),
                    Add | Sub | Mul if number => Ok(l),
                    // Neither wasm nor the hardware has a vector integer divide.
                    Div if lane.is_integral() || matches!(lane, Type::Param(_)) => {
                        Err(cerr!(line, SimdIntDivide, ty = l))
                    }
                    Div if lane.is_numeric() => Ok(l),
                    // Masks combine with `&`, `|` and `^`, not `&&` and `||`, which
                    // short-circuit. No vector `<<` or `>>`: wasm masks the count,
                    // LLVM poisons past the width, and the scalar traps.
                    BitAnd | BitOr | BitXor if lane.is_integral() || *lane == Type::Bool => Ok(l),
                    _ => Err(cerr!(line, ArithOperands, l, r)),
                }
            }
            Add | Sub | Mul | Div => {
                if l == r && l.is_numeric() {
                    Ok(l)
                } else if op == Add
                    && [&l, &r]
                        .iter()
                        .any(|t| has(Role::Add, t) && !t.is_numeric())
                {
                    Err(cerr!(line, ConcatOperands, l, r))
                } else {
                    let some = |a: &Type, b: &Type| crate::types::option_payload(a) == Some(b);
                    match some(&l, &r) || some(&r, &l) {
                        true => Err(cerr!(line, ArithMissing, l, r)),
                        false => Err(cerr!(line, ArithOperands, l, r)),
                    }
                }
            }
            Rem => {
                if l == r && l.is_integral() {
                    Ok(l)
                } else if matches!(l, Type::Float | Type::Float32)
                    || matches!(r, Type::Float | Type::Float32)
                {
                    let f = if matches!(l, Type::Float | Type::Float32) {
                        &l
                    } else {
                        &r
                    };
                    Err(cerr!(line, FloatRemainder, f))
                } else {
                    Err(cerr!(line, RemainderOperands, l, r))
                }
            }
            Lt | LtEq | Gt | GtEq => {
                if l == r && has(Role::Ord, &l) {
                    Ok(Type::Bool)
                } else {
                    let any = self.any_compared(op, Role::Ord, &l, line);
                    Err(any.unwrap_or_else(|| cerr!(line, CompareOperands, l, r)))
                }
            }
            Eq | NotEq => {
                if l == r && has(Role::Eq, &l) {
                    Ok(Type::Bool)
                } else {
                    let part = (l == r).then(|| self.lacking(Role::Eq, &l, true));
                    let part = part.unwrap_or_else(|| l.clone());
                    let any = self.any_compared(op, Role::Eq, &part, line);
                    Err(any.unwrap_or_else(|| match part == l {
                        true => cerr!(line, EqualityOperands, l, r),
                        false => cerr!(
                            line,
                            EqualityPart,
                            op = crate::parser::binop_text(op),
                            ty = l,
                            part
                        ),
                    }))
                }
            }
            And | Or => {
                if l == Type::Bool && r == Type::Bool {
                    Ok(Type::Bool)
                } else {
                    Err(cerr!(line, LogicOperands, l, r))
                }
            }
            // A shift amount has the shifted value's type.
            BitAnd | BitOr | BitXor | Shl | Shr => {
                if l == r && l.is_integral() {
                    Ok(l)
                } else if l.is_integral() && r.is_integral() {
                    Err(cerr!(line, BitwiseMismatch, l, r))
                } else {
                    Err(cerr!(line, BitwiseOperands, l, r))
                }
            }
            Match => {
                if l.is_string() && r.is_string() {
                    Ok(Type::Bool)
                } else {
                    Err(cerr!(line, MatchOperands, l, r))
                }
            }
        }
    }

    /// Types a call to a builtin its row types alone ([`crate::prelude::Typed`]):
    /// each operand against its parameter, in the row's words. The count is
    /// checked before ([`crate::prelude::Arity`]).
    fn typed_row(
        &self,
        name: &str,
        row: &crate::prelude::Typed,
        args: &[Expr],
        line: usize,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        for (i, (a, want)) in args.iter().zip(&row.params).enumerate() {
            let t = self.base(&self.expr(a, scope, Some(want), fn_ret)?);
            match t {
                Type::Err if i < row.stops => return Ok(Type::Err),
                Type::Err => {}
                t if t != *want => return Err(cerr!(line; (row.wrong_type)(name, i, want, &t))),
                _ => {}
            }
        }
        Ok(row.ret.clone())
    }

    /// Types a call to a [`crate::prelude::Spec::Unary`] row: the operand at one
    /// of `admits`, which the expected type reaches as it reaches a unary
    /// operator's, and the result at the operand's type.
    #[allow(clippy::too_many_arguments)]
    fn unary_row(
        &self,
        name: &str,
        admits: &[Type],
        args: &[Expr],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let admitted = |t: &Type| admits.iter().any(|a| crate::types::admits(a, t));
        let want = expected.filter(|t| admitted(&self.base(t)));
        let t = self.base(&self.expr(&args[0], scope, want, fn_ret)?);
        if t == Type::Err || admitted(&t) {
            return Ok(t);
        }
        use crate::rules::Hole;
        let mut parts = Vec::new();
        for (i, a) in admits.iter().enumerate() {
            let sep = match i {
                0 => "",
                _ if i + 1 == admits.len() => " or ",
                _ => ", ",
            };
            parts.extend([Hole::Text(sep.to_string()), Hole::Type(a.clone())]);
        }
        let (what, admits) = (crate::prelude::method_surface(name), Hole::Parts(parts));
        Err(cerr!(line, UnaryOperand, what, admits, t))
    }

    /// The type of a call of `name`, which `std/validation`'s generator `g` writes for `t`, or
    /// `None` where `t` is a caller's parameter, or has no wire form: its row refuses those.
    fn validated(
        &self,
        name: &str,
        g: &str,
        t: &Type,
        args: &[Expr],
        (scope, fn_ret): (&Scope, Option<&Type>),
        line: usize,
    ) -> Result<Option<Type>, Diagnostic> {
        self.ensure_type_exists(t, line)?;
        if crate::types::mentions_param(t) || crate::codec::decodable(t, self).is_err() {
            return Ok(None);
        }
        let Some(raw) = crate::types::unruled(t, self) else {
            return Err(cerr!(line, NoRuleToCheck, name, t));
        };
        for a in args {
            let got = self.expr(a, scope, Some(&raw), fn_ret)?;
            if !matches!(got, Type::Err) && !self.assignable(&got, &raw) {
                return Err(cerr!(line, UnruledArg, name, got, raw));
            }
        }
        self.acc.borrow_mut().derive.push(crate::gen::Site {
            g: g.to_string(),
            ty: t.clone(),
        });
        let sig = crate::prelude::signature(name).expect("a row of the table");
        let subst = QuickMap::from_iter([("T".to_string(), Bound::Type(t.clone()))]);
        Ok(Some(crate::types::substitute(&sig.ret, &subst)))
    }

    /// Types a vector builtin. `load` and `store` check their index once per
    /// vector.
    #[allow(clippy::too_many_arguments)]
    fn vector_call(
        &self,
        name: &str,
        args: &[Expr],
        written: &[Arg],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        // A lane argument; a literal adapts to the lane type.
        let lane_arg = |e: &Expr, lane: &Type, what: &str| -> Result<Option<Type>, Diagnostic> {
            let t = self.base(&self.expr(e, scope, Some(lane), fn_ret)?);
            if matches!(t, Type::Err) {
                return Ok(Some(Type::Err));
            }
            if t != *lane {
                return Err(cerr!(line, LaneType, what, lane, t));
            }
            Ok(None)
        };
        match name {
            "@lane" => {
                let v = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                if matches!(v, Type::Err) {
                    return Ok(Type::Err);
                }
                let Some((lane, n)) = vector::of(&v) else {
                    return Err(cerr!(line, LaneReceiver, other = v));
                };
                self.lane_index(&args[1], n, scope, fn_ret, line)?;
                Ok(lane.clone())
            }
            // `v.replaceLane(k, x)`, on a vector only: masks come only from
            // comparison.
            "@replaceLane" => {
                let v = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                if matches!(v, Type::Err) {
                    return Ok(Type::Err);
                }
                let Some((lane, n)) = vector::of(&v).filter(|(l, _)| **l != Type::Bool) else {
                    return Err(cerr!(line, ReplaceLaneReceiver, v));
                };
                self.lane_index(&args[1], n, scope, fn_ret, line)?;
                if let Some(e) = lane_arg(&args[2], lane, "`replaceLane`")? {
                    return Ok(e);
                }
                Ok(v)
            }
            // A mask reduced to one `Bool`. Masks only: on a float vector it
            // would hide the NaN rule that `v != Simd.splat(0.0)` states.
            "@anyTrue" | "@allTrue" => {
                let what = &name[1..];
                let m = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                if matches!(m, Type::Err) {
                    return Ok(Type::Err);
                }
                if vector::of(&m).is_none_or(|v| *v.0 != Type::Bool) {
                    return Err(cerr!(line, MaskReceiver, what, m));
                }
                Ok(Type::Bool)
            }
            // The lanes added in order from the first, as a loop adds them.
            "@total" => {
                let v = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                match vector::of(&v) {
                    _ if v == Type::Err => Ok(v),
                    Some((lane, _)) if self.lane_number(lane) => Ok(lane.clone()),
                    _ => Err(cerr!(line, TotalReceiver, v)),
                }
            }
            // `m.select(a, b)`: the lane of `a` where `m` is set, else that of `b`.
            "@select" => {
                let m = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                if m == Type::Err {
                    return Ok(m);
                }
                let Some((_, n)) = vector::of(&m).filter(|v| *v.0 == Type::Bool) else {
                    return Err(cerr!(line, SelectReceiver, m));
                };
                let (i, k) = match vector::unsized_call(&args[1]) {
                    true => (2, 1),
                    false => (1, 2),
                };
                let a = self.base(&self.expr(&args[i], scope, expected, fn_ret)?);
                let b = self.base(&self.expr(&args[k], scope, Some(&a), fn_ret)?);
                if a == Type::Err || b == Type::Err {
                    return Ok(Type::Err);
                }
                let fits =
                    |t: &Type| vector::of(t).is_some_and(|v| self.lane_number(v.0) && v.1 == n);
                match (fits(&a), a == b) {
                    (true, true) => Ok(a),
                    (true, false) => Err(cerr!(line, SelectOperand, n, t = b)),
                    _ => Err(cerr!(line, SelectOperand, n, t = a)),
                }
            }
            _ => self.vector_static(name, args, written, line, scope, expected, fn_ret),
        }
    }

    /// Whether `lane` is a number, or a type parameter that is one. The instance a
    /// call builds has a vector of numbers or is refused.
    fn lane_number(&self, lane: &Type) -> bool {
        match lane {
            Type::Param(t) => [Role::Add, Role::Sub, Role::Mul, Role::Ord]
                .iter()
                .all(|r| self.param_has_bound(t, r.name())),
            _ => lane.is_numeric(),
        }
    }

    /// Checks the index `e` of a lane: a constant below `n`, where both are known
    /// here, or any `Int64`, which the core checks.
    fn lane_index(
        &self,
        e: &Expr,
        n: &Norm,
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let t = self.base(&self.expr(e, scope, Some(&Type::Int), fn_ret)?);
        if !matches!(t, Type::Int | Type::Err) {
            return Err(cerr!(line, LaneIndexType, t));
        }
        let at = crate::consteval::eval(e, &QuickMap::default());
        match (at, n.size()) {
            (Some(crate::consteval::ConstVal::Int(k)), Some(n))
                if !usize::try_from(k).is_ok_and(|k| k < n) =>
            {
                Err(cerr!(line, LaneIndex, max = n - 1))
            }
            _ => Ok(()),
        }
    }

    /// Types `Simd<T, N>.f(..)`. The vector is the one written, else the one
    /// expected, else the one an operand has.
    #[allow(clippy::too_many_arguments)]
    fn vector_static(
        &self,
        name: &str,
        args: &[Expr],
        written: &[Arg],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let op = vector::op(name).expect("the parser names it");
        let mut vec = match written {
            [] => (expected.map(|t| self.base(t))).filter(|t| vector::of(t).is_some()),
            _ => {
                let ty = Type::App(Head::Intrinsic(Intrinsic::Simd), written.into());
                self.ensure_type_exists(&ty, line)?;
                Some(self.base(&ty))
            }
        };
        let operand = |i: usize, want: Option<&Type>| -> Result<Type, Diagnostic> {
            Ok(self.base(&self.expr(&args[i], scope, want, fn_ret)?))
        };
        // `Simd.of([a, b])` has as many lanes as elements, and `min`, `store` and
        // the rest take a vector.
        if vec.is_none() {
            let t = match op {
                "of" if !args.is_empty() => Type::simd(operand(0, None)?, args.len()),
                "splat" | "load" | "of" => return Err(cerr!(line, VectorUnsized, op)),
                "store" => operand(args.len() - 1, None)?,
                _ => operand(0, None)?,
            };
            if t == Type::Err {
                return Ok(t);
            }
            self.ensure_type_exists(&t, line)?;
            vec = Some(t);
        }
        let vec = vec.expect("found above");
        let what = || vec.to_string();
        let Some((lane, n)) = vector::of(&vec) else {
            return Err(cerr!(line, VectorOpType, ty = "Simd", what = op, t = vec));
        };
        if !self.lane_number(lane) {
            return Err(cerr!(line, VectorNoMethod, ty = what(), m = op));
        }
        let count = |want: usize| match args.len() == want {
            true => Ok(()),
            false => {
                let (what, got) = (what(), args.len());
                Err(cerr!(line, VectorOpArity, what, op, want, got))
            }
        };
        match op {
            "of" | "splat" => {
                let got = args.len();
                if op == "splat" {
                    count(1)?;
                } else if n.size() != Some(got) {
                    return Err(cerr!(line, LaneCount, what = what(), lanes = n, got));
                }
                for i in 0..args.len() {
                    let t = operand(i, Some(lane))?;
                    if t == Type::Err {
                        return Ok(t);
                    }
                    if t != *lane {
                        let said = format!("`{vec}.{op}(..)`");
                        return Err(cerr!(line, LaneType, what = said, lane, t));
                    }
                }
                Ok(vec)
            }
            "load" | "store" => {
                let store = op == "store";
                count(2 + usize::from(store))?;
                // `store` writes through a binding; into a temporary it would
                // be lost, as for `xs.pop()`.
                if store && !matches!(&args[0], Expr::Var { .. }) {
                    return Err(cerr!(line, VectorStoreTarget, what = what()));
                }
                let a = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
                if matches!(a, Type::Err) {
                    return Ok(Type::Err);
                }
                match &a {
                    t if t.array_of().is_some_and(|inner| self.base(inner) == *lane) => {}
                    other => {
                        return Err(cerr!(
                            line,
                            VectorArrayType,
                            what = what(),
                            op = if store { "store" } else { "load" },
                            lane,
                            other
                        ))
                    }
                }
                let i = self.base(&self.expr(&args[1], scope, Some(&Type::Int), fn_ret)?);
                if matches!(i, Type::Err) {
                    return Ok(Type::Err);
                }
                if i != Type::Int {
                    return Err(cerr!(line, VectorIndexType, i));
                }
                if !store {
                    return Ok(vec);
                }
                let v = self.base(&self.expr(&args[2], scope, Some(&vec), fn_ret)?);
                if matches!(v, Type::Err) {
                    return Ok(Type::Err);
                }
                if v != vec {
                    return Err(cerr!(line, VectorStoreValue, what = what(), v));
                }
                Ok(Type::Unit)
            }
            _ => {
                let Some(want) = vector::lane_wise(op, lane) else {
                    return Err(cerr!(line, VectorNoMethod, ty = what(), m = op));
                };
                count(want)?;
                for i in 0..want {
                    let t = operand(i, Some(&vec))?;
                    if t == Type::Err {
                        return Ok(t);
                    }
                    if t != vec {
                        return Err(cerr!(line, VectorOpType, ty = what(), what = op, t));
                    }
                }
                Ok(vec)
            }
        }
    }

    /// The type inside `t`, which has no impl of `role`, that lacks one of its
    /// own: an array of `F` renders once `F` does. A declared type's fields are
    /// read where `fields` asks.
    fn lacking(&self, role: Role, t: &Type, fields: bool) -> Type {
        let mut t = t.clone();
        // A type inside itself lacks nothing its other fields have.
        let mut seen = Vec::new();
        while (fields || crate::types::decl_name(&t).is_none()) && !seen.contains(&t) {
            let base = self.base(&t);
            let parts: Vec<Type> = match (&base, base.map_of()) {
                _ if crate::any::of(&t).is_some() => break,
                (_, Some((k, v))) => vec![k.clone(), v.clone()],
                (Type::Enum(vs), _) => match crate::sums::of_variants(vs) {
                    Some(sum) => sum.args(vs).cloned().collect(),
                    None => break,
                },
                (Type::Record(fs), _) => fs.iter().map(|f| f.ty.clone()).collect(),
                (Type::Union(_), _) => crate::types::written_cases(&t, self).unwrap_or_default(),
                _ => base.elem().cloned().into_iter().collect(),
            };
            let lacks = |t: &Type| {
                !self.base(t).is_scalar()
                    && !self.base(t).is_string()
                    && !self.has_impl(role.name(), t)
            };
            match parts.into_iter().find(lacks) {
                Some(part) => seen.push(std::mem::replace(&mut t, part)),
                None => break,
            }
        }
        t
    }

    /// The parameters of what `name` calls, each with its name and, if it has a
    /// default, what its short function passes for it. `None` if no declaration names
    /// them, as for a function value.
    fn given_params(
        &self,
        name: &str,
        (node, form): (NodeId, &CallForm),
        args: &[Expr],
        line: usize,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Option<Vec<(Argument, Option<Option<Expr>>)>>, Diagnostic> {
        let of = |callee: &str| {
            let declared = self.resolve_fn(callee).map(|d| &self.functions[d.index()]);
            let f = declared
                .or_else(|| self.cx.intrinsics.iter().find(|f| f.name == callee))
                .or_else(|| crate::prelude::signature(callee))?;
            let params = f.params.iter().enumerate();
            let passed = |k: usize| {
                let short = self
                    .fn_decls
                    .get(crate::ast::short_name(callee, k).as_str())?;
                // Typed as the call's own node, whose type the call then writes: the
                // default's node is of another body.
                self.functions[short.index()].passes()?.scalar_literal(node)
            };
            let of = params.map(|(k, p)| {
                let site = (p.col != 0).then(|| (f.module.clone(), (p.line, p.col)));
                let (name, ty) = (p.name.to_string(), p.ty.clone());
                (
                    Argument { name, ty, site },
                    p.default.as_ref().map(|_| passed(k)),
                )
            });
            Some(of.collect())
        };
        let surface = crate::prelude::method_surface(name);
        let member = |via: Option<&str>| {
            let mut sigs =
                (self.protocol_methods.get(surface)).filter(|(p, _)| via.is_none_or(|v| v == *p));
            let (_, sig) = sigs.next()?;
            let of = |name: &str, ty: &Type| {
                let (name, ty) = (name.to_string(), ty.clone());
                let site = None;
                (Argument { name, ty, site }, None)
            };
            let recv = sig.recv.iter().map(|_| of("self", &Type::Err));
            let named = sig.names.iter().zip(&sig.params);
            Some(recv.chain(named.map(|(n, t)| of(n, t))).collect())
        };
        Ok(match form {
            CallForm::Plain if self.lookup(scope, name).is_some() => None,
            CallForm::Plain => of(name).or_else(|| member(None)),
            CallForm::Static(f)
                if self.is_ctor(f) || self.frame.borrow().bounds.contains_key(f) =>
            {
                member(None)
            }
            CallForm::Static(f) => of(&self.type_static(f, name, line)?),
            CallForm::Protocol(p) => {
                let home = self.home_of(&Type::Named(p.clone().into()));
                let owned = home.and_then(|(k, m)| self.owned_fn(&k, m, name));
                owned.and_then(of).or_else(|| member(Some(p)))
            }
            CallForm::Method => match self.owned.by.contains_key(surface) {
                true => (self.owned_callee(name, &args[0], scope, fn_ret, line)?).and_then(of),
                false => None,
            }
            .or_else(|| member(None))
            .or_else(|| of(name)),
        })
    }

    /// The arguments of the call `at` in the order of its parameters, where the
    /// last of them have the names `names`. A parameter left out before the last
    /// one given takes its default.
    fn place(
        &self,
        name: &str,
        (node, form): (NodeId, &CallForm),
        (args, names): (&[Expr], &[ArgName]),
        line: usize,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Vec<Expr>, Diagnostic> {
        let shown = || DeclName(crate::prelude::method_surface(name));
        if form.has_receiver() {
            // A receiver nothing declares is the better refusal.
            self.receiver(&args[0], scope, fn_ret)?;
        }
        let Some(params) = self.given_params(name, (node, form), args, line, scope, fn_ret)? else {
            let decl = self.decl(name);
            let case = decl.is_some() || crate::sums::of_variant(name).is_some();
            if case && self.lookup(scope, name).is_none() {
                let n = &names[0];
                let span = (n.id.col(), n.id.col() + n.name.chars().count());
                let fields = match decl.map(|d| &d.base) {
                    Some(Type::Record(fs)) => {
                        fs.iter().map(|f| format!("{}: ..", f.name)).collect()
                    }
                    _ => Vec::new(),
                };
                let fix = match fields.is_empty() {
                    true => "leave the names out".to_string(),
                    false => format!(
                        "leave the names out, or write them in braces, as in `{{ {} }}`",
                        fields.join(", ")
                    ),
                };
                return Err(cerr_at!(n.line, span, ArgNamesCase, name = shown(), fix));
            }
            // What the call lacks besides is the better refusal.
            self.call(name, (node, form), args, &[], line, scope, None, fn_ret)?;
            return Err(cerr!(line, ArgNamesNothing, name = shown()));
        };
        let first = args.len() - names.len();
        let mut slots: Vec<Option<usize>> = (0..params.len().max(first))
            .map(|i| (i < first).then_some(i))
            .collect();
        let mut runs: Vec<usize> = (0..first).collect();
        for (i, n) in names.iter().enumerate() {
            let (arg, span) = (
                n.name.as_str(),
                (n.id.col(), n.id.col() + n.name.chars().count()),
            );
            let Some(k) = params.iter().position(|(p, _)| p.name == arg) else {
                let quoted = params.iter().filter(|(p, _)| p.name != "self");
                let has: Vec<String> = quoted.map(|(p, _)| format!("`{}`", p.name)).collect();
                let has = match has.is_empty() {
                    true => "none".to_string(),
                    false => has.join(", "),
                };
                return Err(cerr_at!(n.line, span, ArgNoParam, name = shown(), arg, has));
            };
            if slots[k].replace(first + i).is_some() {
                return Err(cerr_at!(n.line, span, ArgGivenTwice, name = shown(), arg));
            }
            if self.notes() && span.0 != 0 {
                let labels = &mut self.acc.borrow_mut().members.args;
                (labels.entry((n.line, span.0))).or_insert_with(|| params[k].0.clone());
            }
            runs.push(k);
        }
        let bare = params.iter().zip(&slots);
        if let Some(((arg, _), _)) = bare.clone().find(|((_, d), s)| d.is_none() && s.is_none()) {
            return Err(cerr!(line, ArgLeftOut, name = shown(), arg = arg.name));
        }
        while slots.last() == Some(&None) {
            slots.pop();
        }
        let mut out = Vec::with_capacity(slots.len());
        for (k, slot) in slots.iter().enumerate() {
            let given = match slot {
                Some(i) => Some(args[*i].clone()),
                None => params[k].1.clone().flatten(),
            };
            let arg = || params[k].0.name.as_str();
            out.push(
                given.ok_or_else(|| cerr!(line, ArgSkipsDefault, name = shown(), arg = arg()))?,
            );
        }
        if let Some(r) = &mut self.acc.borrow_mut().record {
            r.placed.insert(node, Placed { slots, runs });
        }
        Ok(out)
    }

    /// Types the call `at` (its node, and how it is written).
    #[allow(clippy::too_many_arguments)]
    fn call(
        &self,
        name: &str,
        (node, form): (NodeId, &CallForm),
        args: &[Expr],
        written: &[Arg],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        // A short function names the next one, or the full one: no binding
        // answers for it ([`crate::ast::short_name`]).
        if let Some(full) = crate::ast::full_name(name) {
            let callee = if self.fn_decls.contains_key(name) {
                name
            } else {
                full
            };
            self.note_callee(node, callee);
            let call = (args, false);
            return self.call_declared(callee, call, written, line, scope, expected, fn_ret);
        }
        // `recv::P.name(..)` names its callee: no binding, builtin or
        // function answers for it.
        if let CallForm::Protocol(p) = form {
            let owned = (self.owned.by.contains_key(name))
                .then(|| self.home_of(&Type::Named(p.clone())))
                .flatten()
                .and_then(|(k, m)| Some((self.owned_fn(&k, m, name)?, k)));
            let Some((callee, key)) = owned else {
                // `x::Show.toString()` is typed as `x.toString()` is.
                let ours = crate::prelude::protocol_named(self.protocols, p).is_some();
                let row = crate::prelude::named_row(p, name).filter(|_| ours && !args.is_empty());
                return match row {
                    Some(row) => {
                        let call = (args, true);
                        self.call_declared(row, call, written, line, scope, expected, fn_ret)
                    }
                    None => self.method_call(
                        name,
                        Some(p),
                        written,
                        args,
                        scope,
                        expected,
                        fn_ret,
                        line,
                    ),
                };
            };
            self.owned_method(callee, &key, name, line)?;
            let short = self.shorter(callee, args.len());
            let callee = short.as_deref().unwrap_or(callee);
            self.note_callee(node, callee);
            return self.call_declared(
                callee,
                (args, true),
                written,
                line,
                scope,
                expected,
                fn_ret,
            );
        }
        if let CallForm::Static(f) = form {
            if !self.is_ctor(f) && self.frame.borrow().bounds.get(f).is_none() {
                // The parser writes `T.f(..)` for a type parameter in scope,
                // and the loader for a declared type: a name no type declares
                // is a parameter with no bound.
                let callee = (self.type_static(f, name, line)).map_err(|e| {
                    let named = Type::Named(f.into());
                    match self.decl(f).is_some() || self.ensure_type_exists(&named, line).is_ok() {
                        true => e,
                        false => cerr!(line, StaticUnbound, tp = f, name),
                    }
                })?;
                self.note_callee(node, &callee);
                let call = (args, false);
                return self.call_declared(&callee, call, written, line, scope, expected, fn_ret);
            }
            return self.static_call(f, name, args, scope, expected, fn_ret, line);
        }
        let dot = form.has_receiver();
        // A call resolves to the nearest binding in scope, before the builtins
        // and the declared functions: a binding of function type (parameter,
        // local or module state) is called through. A bare call that a local
        // of another type binds is refused; a dot call skips that local,
        // because no such local can be its target.
        if let Some(binding) = self.lookup(scope, name) {
            if let Type::Fn(ptys, ret) = self.base(&binding.ty) {
                if ptys.len() != args.len() {
                    return Err(cerr!(
                        line,
                        FnValueArity,
                        name,
                        want = ptys.len(),
                        got = args.len()
                    ));
                }
                // Every argument is `read` ([`Checker::reads_every_param`]).
                for (i, (arg, pty)) in args.iter().zip(&ptys).enumerate() {
                    let aty = self.expr(arg, scope, Some(pty), fn_ret)?;
                    if !self.coercible(&aty, pty) {
                        return Err(cerr!(line, FnValueArgType, name, arg = i + 1, pty, aty));
                    }
                    self.prove_coercion(arg, pty, line)?;
                }
                self.acc.borrow_mut().stored.through.insert(node);
                return Ok((*ret).clone());
            }
            if !dot && scope.iter().any(|f| f.contains_key(name)) {
                return match self.base(&binding.ty) {
                    // The binding's own refusal was stated where it was bound.
                    Type::Err => Ok(Type::Err),
                    ty => Err(cerr!(line, CallsLocal, name, ty)),
                };
            }
        }
        let held = self.received.borrow().len();
        let call = (args, dot);
        let ty = self.named_call(
            name,
            (node, form),
            call,
            written,
            line,
            scope,
            expected,
            fn_ret,
        );
        self.received.borrow_mut().truncate(held);
        ty
    }

    /// The type of `recv`, asked before the call that takes it is typed.
    fn receiver(
        &self,
        recv: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let ty = self.expr(recv, scope, None, fn_ret)?;
        if is_dot_call(recv) && self.received_as(recv).is_none() {
            self.received.borrow_mut().push((recv.id(), ty.clone()));
        }
        Ok(ty)
    }

    /// What [`Checker::receiver`] answered for `e` within the call being checked.
    fn received_as(&self, e: &Expr) -> Option<Type> {
        let (at, held) = (e.id(), self.received.borrow());
        let mut last = held.iter().rev().filter(|_| at != NodeId::NONE);
        last.find(|(id, _)| *id == at).map(|(_, t)| t.clone())
    }

    /// [`Checker::call`] of a name that no binding answers for.
    #[allow(clippy::too_many_arguments)]
    fn named_call(
        &self,
        name: &str,
        (node, form): (NodeId, &CallForm),
        (args, dot): (&[Expr], bool),
        written: &[Arg],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let owned = match form {
            CallForm::Method
                if self
                    .owned
                    .by
                    .contains_key(crate::prelude::method_surface(name)) =>
            {
                self.owned_callee(name, &args[0], scope, fn_ret, line)?
            }
            _ => None,
        };
        let called = owned.unwrap_or(name);
        let short = match owned.is_some() || !dot {
            true => self.shorter(called, args.len()),
            false => None,
        };
        let member = match form {
            CallForm::Method if owned.is_none() => {
                self.protocol_callee(name, &args[0], scope, fn_ret)?
            }
            _ => None,
        };
        if let Some(callee) = short.as_deref().or(owned).or(member) {
            self.note_callee(node, callee);
            return self.call_declared(callee, (args, dot), written, line, scope, expected, fn_ret);
        }
        // A built-in function of the same name is no candidate for a dot call that a
        // protocol's member answers.
        if *form == CallForm::Method
            && written.is_empty()
            && self.protocol_methods.contains(name)
            && crate::prelude::plain_row(name, self.intrinsics)
        {
            let recv = self.receiver(&args[0], scope, fn_ret)?;
            // The language's own member of the type is the built-in: `"x".bytes()`.
            let own = crate::prelude::gives(&crate::types::resolved(&recv, self), name)
                && self.protocol_methods.get(name).nth(1).is_none();
            if !own && self.calls_method(name, dot, Some(&recv)) {
                return self.method_call(name, None, written, args, scope, expected, fn_ret, line);
            }
        }
        self.call_declared(name, (args, dot), written, line, scope, expected, fn_ret)
    }

    /// Records that the call `node` calls `callee`, which its name does not say.
    fn note_callee(&self, node: NodeId, callee: &str) {
        if let Some(r) = &mut self.acc.borrow_mut().record {
            r.owned.insert(node, callee.to_string());
            return;
        }
        self.dispatch([callee.to_string()]);
    }

    /// The short function that a call of `name` with `got` arguments calls,
    /// where `name` takes more and gives the rest a default.
    fn shorter(&self, name: &str, got: usize) -> Option<String> {
        let f = &self.functions[self.fn_decls.get(name)?.index()];
        f.params.get(got)?.default.as_ref()?;
        Some(crate::ast::short_name(name, got)).filter(|s| self.fn_decls.contains_key(s.as_str()))
    }

    /// The type key of `ty` and the module that declares it: its declaration's,
    /// or its [`crate::prelude::TYPE_HOMES`] row's. `None` for a type no module
    /// declares, a parameter's included.
    fn home_of(&self, ty: &Type) -> Option<(std::borrow::Cow<'static, str>, Option<&str>)> {
        let key = crate::types::home_key(ty)?;
        let module = match self.types.get(&*key) {
            Some((_, d)) if d.line != 0 => d.module.as_deref(),
            _ => Some(self.homes.get(&*key)?.as_str()),
        };
        // A function of the root names no module.
        Some((key, module.filter(|m| *m != self.spellings.root)))
    }

    /// The linked name of `name` of the `impl T { .. }` of the type keyed
    /// `key`, declared in `module`; `None` where no block declares it.
    fn owned_fn(&self, key: &str, module: Option<&str>, name: &str) -> Option<&'a str> {
        let written = self.spellings.written(key);
        let mut fns = self.owned.by.get(name)?.iter();
        let &(.., f) = fns.find(|(m, t, _)| *m == module && *t == written)?;
        Some(f)
    }

    /// The callee of `recv.name(..)` where the type of `recv` has its own
    /// `name`, as `impl T { .. }` declares it, or the type it narrows has; `None`
    /// where neither has one. Refused where that function takes no `self`, or where
    /// a protocol the type implements declares `name` too.
    fn owned_callee(
        &self,
        name: &str,
        recv: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Option<&'a str>, Diagnostic> {
        let name = crate::prelude::method_surface(name);
        let ty = self.receiver(recv, scope, fn_ret)?;
        let Some((key, module)) = self.home_of(&ty) else {
            return Ok(None);
        };
        // A record without its own answers with its union's.
        let taken = |f: &str| {
            let f = &self.functions[self.resolve_fn(f)?.index()];
            Some(&f.params.first()?.ty)
        };
        let of_union = || {
            let fns = self.owned.by.get(name)?;
            let u = crate::types::one_union(&ty, fns.iter().filter_map(|f| taken(f.2)), self)?;
            let (key, module) = self.home_of(&u)?;
            Some((self.owned_fn(&key, module, name)?, key.into_owned()))
        };
        // A type over another without its own answers with that type's.
        let of_base = || {
            let (_, d) = self.types.get(&*key)?;
            if matches!(d.base, Type::Record(_) | Type::Enum(_)) {
                return None;
            }
            let (key, module) = self.home_of(&self.base(&ty))?;
            Some((self.owned_fn(&key, module, name)?, key.into_owned()))
        };
        let (callee, other) = match self.owned_fn(&key, module, name) {
            Some(f) => (f, None),
            None => match of_base().or_else(of_union) {
                Some((f, of)) => (f, Some(of)),
                None => return Ok(None),
            },
        };
        let of = other.as_deref().unwrap_or(&key);
        self.owned_method(callee, of, name, line)?;
        let answers = |key: &str| {
            (self.protocol_methods.get(name))
                .find(|(p, _)| self.implements(p, key))
                .filter(|_| {
                    let here = self.frame.borrow();
                    (self.spellings).reaches_method(self.protocols, here.here.as_deref(), name)
                })
        };
        let protocol = answers(of);
        // An impl for the type itself is nearer than a function of its base.
        if protocol.is_none() && other.is_some() && answers(&key).is_some() {
            return Ok(None);
        }
        if let Some((protocol, _)) = protocol {
            let recv = receiver_text(Some(recv));
            return Err(cerr!(line, AmbiguousOwned, recv, name, ty = of, protocol));
        }
        Ok(Some(callee))
    }

    /// The spelling of the method-form builtin `name` in `recv.name(..)`, where
    /// the type of `recv` answers it by a protocol of the program: the call is
    /// that protocol's member. `None` for any other name, and for the protocol
    /// whose member the builtin answers ([`crate::prelude::row_role`]).
    fn protocol_callee(
        &self,
        name: &str,
        recv: &Expr,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Option<&'static str>, Diagnostic> {
        let Some(member) = crate::prelude::surface_of(name) else {
            return Ok(None);
        };
        let role = crate::prelude::row_role(name).map(|r| r.name());
        // Only an impl or a bound gives a type the member: with neither, the
        // receiver is not typed again.
        let bounded = !self.frame.borrow().bounds.is_empty();
        let declares = |p: &str| Some(p) != role && (bounded || self.impls.any_of(p));
        if !self.protocol_methods.get(member).any(|(p, _)| declares(p)) {
            return Ok(None);
        }
        let ty = self.receiver(recv, scope, fn_ret)?;
        // A parameter has the members of its bounds alone.
        if let Some(t) = param_head(&ty) {
            let bound = |p: &str| Some(p) != role && self.param_has_bound(t, p);
            if !self.protocol_methods.get(member).any(|(p, _)| bound(p)) {
                return Ok(None);
            }
        }
        let here = self.frame.borrow();
        let answers = self.impls.answers_dot(&ty, member, self)
            && (self.spellings).reaches_method(self.protocols, here.here.as_deref(), member);
        Ok(answers.then_some(member))
    }

    /// Whether `args[0].name()` is a protocol's member rather than the builtin
    /// function `name`: a bound answers it, or an impl that writes a body for
    /// it. An intrinsic member is the builtin's row.
    fn written_member(
        &self,
        name: &str,
        args: &[Expr],
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<bool, Diagnostic> {
        let (Some(recv), true) = (args.first(), self.protocol_methods.contains(name)) else {
            return Ok(false);
        };
        let ty = self.receiver(recv, scope, fn_ret)?;
        let written = |i: &ImplBlock| (i.methods.iter()).any(|m| m.name == name && !m.is_intrinsic);
        Ok(param_head(&ty).is_some()
            || crate::types::type_key(&ty).is_some_and(|k| self.impls.of_key(&k).any(written)))
    }

    /// Refuses a dot call of `callee`, `ty.name`, where it takes no `self`.
    fn owned_method(
        &self,
        callee: &str,
        ty: &str,
        name: &str,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let method = (self.resolve_fn(callee)).is_some_and(|d| {
            self.functions[d.index()]
                .params
                .first()
                .is_some_and(|p| p.name == "self")
        });
        match method {
            true => Ok(()),
            false => Err(cerr!(line, StaticByDot, ty, name)),
        }
    }

    /// Whether a call of `name` a protocol declares dispatches to the method
    /// rather than the function of that name: where no function has it, or
    /// written `recv.name(..)` in a module that reaches the protocol
    /// ([`crate::ast::Spellings::reaches_method`]) on a receiver whose type
    /// answers it ([`crate::types::Impls::answers_dot`]); `recv` is `None`
    /// where the receiver is not typed here.
    fn calls_method(&self, name: &str, dot: bool, recv: Option<&Type>) -> bool {
        // An `intrinsic fn` has no `sig`, but answers its name as a declared
        // function does.
        let declared =
            self.sig(name).is_some() || self.cx.intrinsics.iter().any(|f| f.name == name);
        self.protocol_methods.contains(name)
            && (!declared
                || dot && recv.is_none_or(|t| self.impls.answers_dot(t, name, self)) && {
                    let here = self.frame.borrow();
                    (self.spellings).reaches_method(self.protocols, here.here.as_deref(), name)
                })
    }

    /// The impl member `ty.name(..)` calls: the static member `name` of the
    /// one impl of `ty` that supplies it. Refused where none does, or two.
    fn type_static(&self, ty: &str, name: &str, line: usize) -> Result<String, Diagnostic> {
        let named = Type::Named(ty.into());
        let key = crate::types::type_key(&named).unwrap_or_default();
        let mut hits = self.impls.statics(&key, name);
        match (hits.next(), hits.next()) {
            (Some(i), None) => Ok(i.member(name).expect("found by its key")),
            (Some(a), Some(b)) => {
                let (first, second) = (&a.protocol, &b.protocol);
                Err(cerr!(line, StaticAmbiguous, ty, name, first, second))
            }
            (None, _) => {
                let module = (self
                    .home_of(&named)
                    .and_then(|(_, m)| m.map(str::to_string)))
                .unwrap_or_else(|| self.spellings.root.clone());
                Err(cerr!(line, TypeLacksFunction, ty, name, module))
            }
        }
    }

    /// Types `f.name(args)`, a call of the static member `name` of the type
    /// or constructor parameter `f`'s bound. Refused where no bound of `f`
    /// declares one.
    #[allow(clippy::too_many_arguments)]
    fn static_call(
        &self,
        f: &str,
        name: &str,
        args: &[Expr],
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let mut found = (self.protocol_methods.get(name))
            .filter(|(p, sig)| sig.recv.is_none() && self.param_has_bound(f, p));
        let Some((proto, sig)) = found.next() else {
            let bound = (self.frame.borrow().bounds.get(f))
                .and_then(|bs| Some(bs.first()?.protocol.clone()))
                .unwrap_or_default();
            return Err(cerr!(line, ProtocolLacksMethod, protocol = bound, name));
        };
        if let Some((other, _)) = found.next() {
            let recv = f;
            let protocols = format!("{proto}, {other}");
            return Err(cerr!(
                line,
                AmbiguousBound,
                name,
                protocols,
                recv,
                first = proto
            ));
        }
        // `Self` is the type parameter `f`, or `Self<..>` applies the
        // constructor parameter `f`.
        let selfed =
            QuickMap::from_iter([(SELF.to_string(), Bound::Ctor(Ctor::param(f.to_string())))]);
        let own = Type::Param(f.into());
        let sub = |ty: &Type| crate::types::with_self(crate::types::substitute(ty, &selfed), &own);
        let params: Vec<Type> = sig.params.iter().map(sub).collect();
        let ret = sub(&sig.ret);
        let bounds = sig.type_bounds.map_types(sub);
        let caps = sig.caps();
        let every = (self.impls.iter())
            .filter(|i| i.protocol == proto)
            .filter_map(|i| i.member(name));
        self.dispatch(every);
        self.check_declared_call(
            &DeclaredCall {
                key: name,
                shown: name,
                params: &params,
                ret: &ret,
                type_params: Some(&sig.type_params).filter(|tps| !tps.is_empty()),
                caps: Some(&caps),
                bounds: Some(&bounds),
                recv: None,
                written: &[],
                dot: false,
            },
            args,
            scope,
            expected,
            fn_ret,
            line,
        )
    }

    /// Types the method call `recv.name(..)`, `args[0]` the receiver, by
    /// dispatch on the receiver's type among the protocols that declare
    /// `name`: only `via` where the call names it (`recv::P.name(..)`). A
    /// bounded type-parameter receiver uses the protocol's signature, and
    /// codegen dispatches.
    #[allow(clippy::too_many_arguments)]
    fn method_call(
        &self,
        name: &str,
        via: Option<&str>,
        given_types: &[Arg],
        args: &[Expr],
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let mut candidates: Vec<_> = self.protocol_methods.get(name).collect();
        let written = || receiver_text(args.first());
        if let Some(p) = via {
            candidates.retain(|(q, _)| *q == p);
            if candidates.is_empty() {
                let declared = (crate::prelude::protocols(self.protocols))
                    .chain(self.protocols)
                    .any(|d| d.name == p);
                return Err(match declared {
                    true => cerr!(line, ProtocolLacksMethod, protocol = p, name),
                    false => cerr!(
                        line,
                        ProtocolCallUnknown,
                        recv = written(),
                        protocol = p,
                        name
                    ),
                });
            }
        }
        if args.is_empty() {
            return Err(cerr!(line, NeedsReceiver, name));
        }
        // The raw receiver type, so an enum keeps its name. A literal
        // receiver is the growable array, as against an `Array<T>` parameter.
        let hint = matches!(args[0], Expr::ArrayLit { .. }).then(growable);
        let recv = self.expr(&args[0], scope, hint, fn_ret)?;
        // A member the growable array has and the inline one lacks grows it.
        if let (Expr::Var { name: held, .. }, Some(e)) = (&args[0], recv.elem()) {
            let grown = Type::array(e.clone());
            if !self.impls.answers_dot(&recv, name, self)
                && self.impls.answers_dot(&grown, name, self)
            {
                self.grow(held, &recv, &grown, scope)?;
            }
        }
        // A type with no impl of its own is read as its base, as a bound reads it, or as
        // its union.
        let on = match self.impls.read_as(&recv, self, name, via) {
            Some(on) if *on != recv => Some(on.into_owned()),
            _ => None,
        };
        let (recv, given) = match on {
            Some(base) => (base, Some(recv)),
            None => (recv, None),
        };
        // The language's own member of a type is the member, and a protocol this module
        // reaches may not take its name silently. A narrowed type's own impl may: it comes
        // before its base's members.
        if via.is_none() && candidates.len() > 1 && param_head(&recv).is_none() {
            if let Some(own) = crate::prelude::given_by(self.protocols, &recv, name) {
                let key = crate::types::type_key(&recv);
                let other = (candidates.iter()).find(|(p, _)| {
                    *p != own
                        && key.as_ref().is_some_and(|k| self.implements(p, k))
                        && self.reaches_protocol(p)
                });
                if let Some((p, _)) = other {
                    let protocols = format!("{own}, {p}");
                    return Err(cerr!(
                        line,
                        AmbiguousImpl,
                        name,
                        recv = written(),
                        first = own,
                        protocols
                    ));
                }
                candidates.retain(|(p, _)| *p == own);
            }
        }
        // The impl table picks between protocols that declare the same
        // name. With no impl, the first candidate reports below.
        let (proto, sig) = {
            let key = crate::types::type_key(&recv);
            let matching: Vec<_> = candidates
                .iter()
                .filter(|(p, _)| key.as_ref().is_some_and(|k| self.implements(p, k)))
                .collect();
            match matching.len() {
                1 => matching[0].clone(),
                // A parameter has no impl-table key, so its bound picks the
                // protocol, whichever candidate comes first.
                0 if param_head(&recv).is_some() => {
                    let t = param_head(&recv).expect("guarded by the match arm above");
                    let bounded: Vec<_> = candidates
                        .iter()
                        .filter(|(p, _)| self.param_has_bound(t, p))
                        .collect();
                    match bounded.len() {
                        1 => bounded[0].clone(),
                        0 => candidates[0].clone(),
                        _ => {
                            return Err(cerr!(
                                line,
                                AmbiguousBound,
                                name,
                                recv = written(),
                                first = bounded[0].0,
                                protocols = bounded
                                    .iter()
                                    .map(|(p, _)| *p)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        }
                    }
                }
                0 => (candidates.iter())
                    .find(|(p, _)| self.has_impl(p, &recv))
                    .unwrap_or(&candidates[0])
                    .clone(),
                _ => {
                    return Err(cerr!(
                        line,
                        AmbiguousImpl,
                        name,
                        recv = written(),
                        first = matching[0].0,
                        protocols = matching
                            .iter()
                            .map(|(p, _)| *p)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        };
        if let Some(t) = param_head(&recv) {
            if self.param_has_bound(t, &proto) {
                // No impl is selected, so an associated type is what the bound
                // fixes it to, which the bound asks of an impl. One it leaves
                // open is refused by name; typed as the bare parameter it
                // would reach codegen as `void`.
                let mut held = match self.grants_plainly(t, &proto) {
                    true => Vec::new(),
                    false => self.param_fixes(t, &proto),
                };
                // Two bounds that fix the operand apart are told apart by it.
                if let (true, Some(p), Some(e)) = (held.len() > 1, sig.params.first(), args.get(1))
                {
                    let given = self.expr(e, scope, None, fn_ret)?;
                    let takes = |fixes: &QuickMap<String, Bound>| {
                        let sub = crate::types::substitute(p, fixes);
                        let want = crate::types::with_self(sub, &recv);
                        want == given || want == self.base(&given)
                    };
                    if let Some(i) = held.iter().position(takes) {
                        held.swap(0, i);
                    }
                }
                let defaults = held.into_iter().next().unwrap_or_else(|| {
                    let decl = crate::prelude::declared_or(self.protocols, &proto);
                    decl.map_or_else(QuickMap::default, |p| fixed_by(&[], p, &recv))
                });
                let mut assoc = None;
                for ty in sig.params.iter().chain(std::iter::once(&sig.ret)) {
                    crate::types::each_param(ty, &mut |a| {
                        let own = sig.type_params.iter().any(|tp| tp.name == *a);
                        if !own && !defaults.contains_key(a) && a != SELF {
                            assoc.get_or_insert_with(|| Name::from(a));
                        }
                    });
                }
                if let Some(a) = assoc {
                    return Err(cerr!(line, BoundAssociatedType, name, proto, a, t));
                }
                // The protocol member is the declaration (conformance made
                // the impls agree with it), capabilities included. `Self<..>`
                // applies the receiver's constructor parameter.
                let mut selfed = defaults;
                selfed.insert(SELF.to_string(), Bound::Ctor(Ctor::param(t.to_string())));
                let sub = |ty: &Type| {
                    crate::types::with_self(crate::types::substitute(ty, &selfed), &recv)
                };
                let recv_ty = (sig.recv.as_ref()).and_then(|r| r.ty.as_ref());
                let mut params = vec![recv_ty.map_or_else(|| recv.clone(), sub)];
                params.extend(sig.params.iter().map(sub));
                let ret = sub(&sig.ret);
                let bounds = sig.type_bounds.map_types(sub);
                let caps = sig.caps();
                let tps = Some(&sig.type_params).filter(|tps| !tps.is_empty());
                let every = (self.impls.iter())
                    .filter(|i| i.protocol == proto)
                    .filter_map(|i| i.member(name));
                self.dispatch(every);
                return self.check_declared_call(
                    &DeclaredCall {
                        key: name,
                        shown: name,
                        params: &params,
                        ret: &ret,
                        type_params: tps,
                        caps: Some(&caps),
                        bounds: Some(&bounds),
                        recv: Some(&recv),
                        written: given_types,
                        dot: true,
                    },
                    args,
                    scope,
                    expected,
                    fn_ret,
                    line,
                );
            }
        }
        // No impl renders a type the language renders, so its `toString` is
        // the core's `@str` (`Builder::renders`).
        if proto == Role::Show.name()
            && crate::types::renders_written(self.impls, &recv, &self.base(&recv))
        {
            return self.check_signature_call(
                &sig,
                &recv,
                given_types,
                args,
                scope,
                (expected, fn_ret),
                line,
            );
        }
        match crate::types::type_key(&recv) {
            Some(key) if self.implements(&proto, &key) => {
                let mut impls = self.impls.all(&proto, &key);
                let mut literal = None;
                let imp = match (impls.next(), impls.next(), args.get(1)) {
                    (one, None, _) => one,
                    // The operand's type picks among several, as in `a * b`.
                    (_, Some(_), Some(arg)) => {
                        let operand = self.literal(arg, &recv, scope, fn_ret)?;
                        let taking = |t| self.impls.taking(&proto, name, &recv, t, self);
                        let by = match taking(&operand) {
                            None => {
                                let at = (arg, scope, fn_ret);
                                literal = self.read_literal(&proto, name, &recv, at, line)?;
                                literal.as_ref().and_then(taking)
                            }
                            by => by,
                        };
                        let (imp, ..) =
                            by.ok_or_else(|| cerr!(line, NoImplTakes, recv, proto, name, operand))?;
                        Some(imp)
                    }
                    (one, ..) => one,
                };
                let mangled = (imp.and_then(|i| i.member(name)))
                    .ok_or_else(|| cerr!(line, NotImplemented, recv, proto, name))?;
                self.dispatch([mangled.clone()]);
                // Dispatch ends here; the impl method is read as any
                // declaration, its receiver's capability at index 0.
                let (mparams, mret) = self
                    .sig(&mangled)
                    .ok_or_else(|| cerr!(line, NotImplemented, recv, proto, name))?;
                let mcaps = self.caps(&mangled);
                let modifies = mcaps.as_ref().is_some_and(|c| c[0] == Capability::Modify);
                if let Some(given) = given.filter(|_| modifies) {
                    self.check_refined_handoff((&mangled, name), 0, &given, &recv, line)?;
                    // The write would reach a copy of the case, not the case.
                    if crate::types::is_union(&recv, self) && !crate::types::is_union(&given, self)
                    {
                        let fname = DeclName(name);
                        return Err(cerr!(
                            line,
                            ModifyExactType,
                            fname,
                            arg = 1usize,
                            pty = &recv,
                            aty = &given
                        ));
                    }
                }
                let ret = self.check_declared_call(
                    &DeclaredCall {
                        key: mangled.as_str(),
                        shown: name,
                        params: mparams,
                        ret: mret,
                        type_params: self.type_params(&mangled),
                        caps: mcaps.as_ref(),
                        bounds: self.all_bounds.get(mangled.as_str()).copied(),
                        recv: Some(&recv),
                        written: given_types,
                        dot: true,
                    },
                    args,
                    scope,
                    expected,
                    fn_ret,
                    line,
                );
                if let Some(want) = &literal {
                    self.record_type(&args[1], want);
                }
                return ret;
            }
            // A member the language gives a built-in type is called by name
            // as its declaration in std/types/builtins types it; the core lowers
            // the call as the member's operator or form.
            _ if crate::prelude::built_in(&proto, &self.base(&recv)) => {
                if !given_types.is_empty() {
                    let shown = crate::prelude::method_surface(name);
                    return Err(cerr!(line, NoTypeParams, shown));
                }
                let base = self.base(&recv);
                let key = crate::types::built_in_key(&base);
                let f = key.and_then(|k| crate::prelude::built_in_member_of(&proto, k, name));
                let (imp, f) = f.ok_or_else(|| cerr!(line, NotImplemented, recv, proto, name))?;
                self.check_built_in_member((imp, f), &recv, args, scope, (expected, fn_ret), line)
            }
            // An implied impl's member is typed by the protocol's
            // declaration: its body is written once this check has asked.
            _ if self.has_impl(&proto, &recv) => self.check_signature_call(
                &sig,
                &recv,
                given_types,
                args,
                scope,
                (expected, fn_ret),
                line,
            ),
            // `any::declare` refused the type, so its members have no impl.
            _ if crate::any::of(&recv) == Some(&*proto) => Ok(Type::Err),
            _ => Err(cerr!(line, NotImplemented, recv, proto, name)),
        }
    }

    /// The call of the protocol member `sig` on `recv`, typed by its
    /// declaration, with no impl selected.
    fn check_signature_call(
        &self,
        sig: &crate::ast::MethodSig,
        recv: &Type,
        given_types: &[Arg],
        args: &[Expr],
        scope: &Scope,
        (expected, fn_ret): (Option<&Type>, Option<&Type>),
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let selfed = |t: &Type| crate::types::with_self(t.clone(), recv);
        let mut params = vec![recv.clone()];
        params.extend(sig.params.iter().map(selfed));
        self.check_declared_call(
            &DeclaredCall {
                key: &sig.name,
                shown: &sig.name,
                params: &params,
                ret: &selfed(&sig.ret),
                type_params: Some(&sig.type_params).filter(|tps| !tps.is_empty()),
                caps: Some(&sig.caps()),
                bounds: Some(&sig.type_bounds.map_types(selfed)),
                recv: Some(recv),
                written: given_types,
                dot: true,
            },
            args,
            scope,
            expected,
            fn_ret,
            line,
        )
    }

    /// Types `recv.f(..)`, `args[0]` the receiver, where `f` is the member
    /// a built-in impl declares, as `std/types/builtins` declares it, under the
    /// receiver's type arguments.
    fn check_built_in_member(
        &self,
        (imp, f): (&crate::ast::ImplBlock, &Function),
        recv: &Type,
        args: &[Expr],
        scope: &Scope,
        (expected, fn_ret): (Option<&Type>, Option<&Type>),
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let base = self.base(recv);
        let under =
            |t: &Type| crate::types::with_self(crate::types::under_head(imp, &base, t), &base);
        let params: Vec<Type> = f.params.iter().map(|p| under(&p.ty)).collect();
        let ret = under(&f.ret);
        let caps: Vec<Capability> = f.params.iter().map(|p| p.capability).collect();
        self.check_declared_call(
            &DeclaredCall {
                key: &f.name,
                shown: &f.name,
                params: &params,
                ret: &ret,
                type_params: None,
                caps: Some(&caps),
                bounds: None,
                recv: Some(recv),
                written: &[],
                dot: false,
            },
            args,
            scope,
            expected,
            fn_ret,
            line,
        )
    }

    /// Types a call that no binding answers for: a builtin, a constructor, a
    /// declared function, an impl method by its flattened name, or a method
    /// dispatched on its receiver.
    #[allow(clippy::too_many_arguments)]
    fn call_declared(
        &self,
        name: &str,
        (args, dot): (&[Expr], bool),
        written: &[Arg],
        line: usize,
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        // A protocol's member may declare types of its own. A built-in one takes every type from
        // its arguments, so one written would look honoured.
        if dot && !written.is_empty() && crate::ast::owner_of(name).is_none() {
            let recv = match self.protocol_methods.contains(name) {
                true => self.receiver(&args[0], scope, fn_ret).ok(),
                false => None,
            };
            if self.calls_method(name, dot, recv.as_ref()) {
                return self.method_call(name, None, written, args, scope, expected, fn_ret, line);
            }
            let shown = crate::prelude::method_surface(name);
            return Err(cerr!(line, NoTypeParams, shown));
        }
        // A dot call reaches a type's own function or a protocol member,
        // never a plain function ([`Checker::owned_callee`]).
        let plain = |d: DeclId| !self.functions[d.index()].is_intrinsic;
        let dot_fn =
            dot && crate::ast::owner_of(name).is_none() && !self.calls_method(name, dot, None);
        if dot_fn && self.resolve_fn(name).is_some_and(plain) {
            let recv = receiver_text(args.first());
            return Err(cerr!(line, DotCallsFunction, recv, name = DeclName(name)));
        }
        if !dot
            && matches!(name, "assert" | "assertEq")
            && self
                .resolve_fn(name)
                .is_some_and(|d| self.functions[d.index()].caller_line)
            && !*self.in_test.borrow()
            && !self.host.test
        {
            return Err(cerr!(line, TestOnly, name));
        }
        if name == "blackBox"
            && !*self.in_test.borrow()
            && !*self.in_bench.borrow()
            && !self.host.test
        {
            return Err(cerr!(line, BlackBoxOutsideBench));
        }
        // A `gen fn` runs while the program compiles, so no run reaches it.
        if self.gen_fns.contains(name)
            && !self.frame.borrow().in_gen
            && !*self.in_test.borrow()
            && !*self.in_bench.borrow()
            && !self.host.test
            && self.lookup(scope, name).is_none()
        {
            return Err(cerr!(line, GenFnCall, name = DeclName(name)));
        }
        // Every builtin whose whole contract is a row in `prelude::rows` is
        // typed at the fall-through (`prelude::checkable`). The arms here carry
        // what a row cannot: a gate on where the call stands, a type name as an
        // argument, a result taken from context, a union parameter, or a
        // refusal about the element type.

        // A row whose effect is generation's is refused anywhere else, since no
        // backend lowers it. Its name may be a protocol member's too: `w.at(1)` and
        // `at(w, 1)` are `Index`'s where the builtin takes another count. A call of
        // another count outside a generator names nothing.
        let row = crate::prelude::builtin(name);
        let gen_only = row.is_some_and(|r| r.effect == Some(crate::effects::Effect::GenOnly));
        let member = gen_only
            && (dot
                || (self.protocol_methods.contains(name) || !self.frame.borrow().in_gen)
                    && (row.and_then(|r| r.arity.as_ref()))
                        .is_some_and(|a| !a.counts.contains(&args.len())));
        let row = row.filter(|_| !member && (!gen_only || self.lookup(scope, name).is_none()));
        if gen_only && row.is_some() {
            if !self.frame.borrow().in_gen {
                return Err(match name == crate::ast::QUOTE {
                    true => cerr!(line, GenOnlyQuote),
                    false => cerr!(line, GenOnly, name),
                });
            }
            let code = || Type::Named("Code".into());
            if name == crate::ast::QUOTE {
                let q =
                    crate::ast::Quote::of(args).ok_or_else(|| cerr!(line, SkeletonUnparsable))?;
                for i in 0..q.parts() {
                    self.expr(&args[q.part(i)], scope, Some(&Type::string()), fn_ret)?;
                }
                for i in 0..q.parts() - 1 {
                    self.quote_hole(&args[q.hole(i)..], scope, fn_ret)?;
                }
                return Ok(code());
            }
        }
        let row = match row {
            Some(_) if dot && self.written_member(name, args, scope, fn_ret)? => None,
            row => row,
        };
        if let Some(row) = row {
            if let Some(a) = &row.arity {
                if !a.counts.contains(&args.len()) {
                    return Err(cerr!(line; (a.refuse)(name, a.counts[0], args.len())));
                }
            }
            if let Some(typed) = &row.typed {
                return self.typed_row(name, typed, args, line, scope, fn_ret);
            }
            if let Some(crate::prelude::Spec::Unary(admits)) = &row.spec {
                return self.unary_row(name, admits, args, line, scope, expected, fn_ret);
            }
        }
        // `std/assert`'s `assertEq<T>` compares at the operands' one base, so
        // a refined `String` meets a literal; its bounds alone would refuse
        // the pair. `T` is that base.
        if name == "assertEq" && args.len() == 2 {
            if let Some(d) = self
                .resolve_fn(name)
                .filter(|d| self.functions[d.index()].caller_line)
            {
                let a = self.operand(&self.expr(&args[0], scope, None, fn_ret)?);
                let b = self.operand(&self.expr(&args[1], scope, Some(&a), fn_ret)?);
                if matches!(a, Type::Err) || matches!(b, Type::Err) {
                    return Ok(Type::Unit);
                }
                let equal = || {
                    let bounds = &self.functions[d.index()].type_bounds;
                    (bounds.values().flatten()).all(|b| self.has_impl(&b.protocol, &a))
                };
                if a != b || !(a.is_scalar() || equal()) {
                    return Err(cerr!(line, AssertEqOperands, a, b));
                }
                if self.recording() {
                    let pairs = self.rename_apart(&self.functions[d.index()].type_params);
                    let subst = (pairs.iter())
                        .map(|(_, f)| (f.clone(), Bound::Type(a.clone())))
                        .collect();
                    self.note_subst(name, &subst, &pairs);
                }
                return Ok(Type::Unit);
            }
        }
        // `blackBox<T>(v: T) -> T`: identity the optimizer cannot see through,
        // so the work producing `v` survives and does not fold.
        if name == "blackBox" {
            return self.expr(&args[0], scope, expected, fn_ret);
        }

        if name == "@push" {
            let at = self.expr(&args[0], scope, None, fn_ret)?;
            if let Expr::Var { name, .. } = &args[0] {
                let open = at.array_of().is_some_and(|e| self.is_open_param(e));
                let elem = match open {
                    true => self.expr(&args[1], scope, None, fn_ret)?,
                    false => Type::Param("_".into()),
                };
                self.grow(name, &at, &Type::array(elem), scope)?;
            }
            // The result keeps the receiver's kind, so `xs = xs.push(v)` keeps
            // a `BoundedArray<T, N>` binding.
            let base = self.base(&at);
            let at_n = base.as_intrinsic();
            let (elem, rebuild): (Type, Box<dyn Fn(Type) -> Type>) = match (&base, at_n) {
                (t, _) if let Some(inner) = t.array_of() => (inner.clone(), Box::new(Type::array)),
                (_, Some((k @ Intrinsic::BoundedArray, inner, n))) => {
                    let n = Arg::Const(n.clone());
                    let head = Head::Intrinsic(k);
                    (
                        inner.clone(),
                        Box::new(move |e| {
                            Type::App(head.clone(), [Arg::Type(e), n.clone()].into())
                        }),
                    )
                }
                (other, _) => {
                    // A receiver built from a refused value (`[x]`, `x` typed
                    // `Err`) was refused where it was built.
                    let mut err = false;
                    crate::types::walk_type(other, &mut |t| err |= matches!(t, Type::Err));
                    if err {
                        return Ok(Type::Err);
                    }
                    let missing = crate::types::option_payload(other);
                    let list = |t: &Type| {
                        let t = self.base(t);
                        t.array_of().is_some() || t.as_intrinsic().is_some()
                    };
                    if missing.is_some_and(list) {
                        let entry = match &args[0] {
                            Expr::Call { args, .. } if args.len() == 2 => {
                                let on = self.expr(&args[0], scope, None, fn_ret)?;
                                self.impls.place(&on, "atSet").is_some()
                                    || crate::prelude::by_entry(&self.base(&on))
                            }
                            _ => false,
                        };
                        let target = crate::parser::store_target(&args[0]).filter(|_| entry);
                        if let Some((_, root, base, _)) = target {
                            let place = crate::project::path_text(&root, &base);
                            return Err(cerr!(line, PushMissing, place, other));
                        }
                    }
                    return Err(cerr!(line, PushReceiver, other));
                }
            };
            let v = self.expr(&args[1], scope, Some(&elem), fn_ret)?;
            if !self.coercible(&v, &elem) {
                return Err(cerr!(line, ArrayOpValue, op = "push", v, elem));
            }
            self.prove_coercion(&args[1], &elem, line)?;
            // Inside a `region`, a heap element pushed into an outer buffer
            // dies before the buffer. The Assign guard catches the rebind form;
            // this catches the statement form, which the call's name places.
            if let Some(aname) = crate::project::place_root(&args[0]) {
                self.region_store_guard(&aname, &elem, scope, line, Id::NEW)?;
            }
            return Ok(rebuild(elem));
        }
        // `a[i]` parses to `@at`, which dispatches to the receiver's `place at`.
        if name == crate::project::AT {
            if args.len() != 2 {
                return Err(cerr!(line, TakesTwo, name = "at", got = args.len()));
            }
            let at = self.expr(&args[0], scope, None, fn_ret)?;
            // A user container: the projection's declared return type, with
            // the impl head's type variables solved from the receiver.
            if let Some(t) = self.place_result(&at, "at", args, scope, fn_ret, line)? {
                // Record the nodes the site lowers through: the
                // projection's body inlined here ([`record_desugar`]).
                if self.recording() {
                    if let Ok(Some(p)) = self.expansions.site(
                        self.impls,
                        Some(&at),
                        "at",
                        &args[0],
                        &args[1..],
                        line,
                    ) {
                        self.record_projection(p, scope, fn_ret, |_, _| {});
                    }
                }
                return Ok(t);
            }
            return self.builtin_at(&at, &args[1], scope, fn_ret, line);
        }
        // `x.nth(i)` a projection returns ([`crate::project::positions`]).
        if name == crate::project::ELEM {
            let at = self.expr(&args[0], scope, None, fn_ret)?;
            let base = self.base(&at);
            let Some(item) = base.nth() else {
                let name = Role::Iterate.member(1);
                return match base {
                    Type::Err => Ok(Type::Err),
                    _ => Err(cerr!(line, ProjectionReturnsValue, name)),
                };
            };
            let i = self.expr(&args[1], scope, Some(&Type::Int), fn_ret)?;
            if !self.coercible(&i, &Type::Int) {
                return Err(cerr!(line, ArrayOpIndex, op = "nth", i));
            }
            return Ok(item.clone());
        }
        if name == "@pop" {
            let elem = self.mut_array_receiver(&args[0], scope, line, "pop", fn_ret)?;
            self.record_modify_place(&args[0], scope, fn_ret, line);
            return Ok(match elem {
                Type::Err => Type::Err,
                t => Type::option(t),
            });
        }
        // O(1) unordered remove: the last element moves into slot `i`. A
        // `replace` stores `v` there instead and hands back what it displaced.
        if name == "@swapRemove" || name == "@replace" {
            let op = &name[1..];
            let elem = self.mut_array_receiver(&args[0], scope, line, op, fn_ret)?;
            self.record_modify_place(&args[0], scope, fn_ret, line);
            let i = self.base(&self.expr(&args[1], scope, Some(&Type::Int), fn_ret)?);
            if !matches!(i, Type::Int | Type::Err) {
                return Err(cerr!(line, ArrayOpIndex, op, i));
            }
            if let [recv, _, value] = args {
                let v = self.expr(value, scope, Some(&elem), fn_ret)?;
                if !self.coercible(&v, &elem) {
                    return Err(cerr!(line, ArrayOpValue, op, v, elem));
                }
                self.prove_coercion(value, &elem, line)?;
                if let Some(aname) = crate::project::place_root(recv) {
                    self.region_store_guard(&aname, &elem, scope, line, Id::NEW)?;
                }
            }
            return Ok(elem);
        }
        // An interpolation's join (`parser::template`): every piece is a
        // `String`, at any count.
        if name == "@concat" {
            for a in args {
                self.expr(a, scope, Some(&Type::string()), fn_ret)?;
            }
            return Ok(Type::string());
        }
        // `x.copy()`: a deep copy the caller owns, by `impl Copy` where the type
        // declares one and structurally otherwise. A scalar is accepted, so one
        // generic `x.copy()` serves every instance.
        if name == "@copy" {
            let t = self.expr(&args[0], scope, None, fn_ret)?;
            if matches!(self.base(&t), Type::Err) {
                return Ok(Type::Err);
            }
            // A declared `impl Copy` answers first and overrides every refusal
            // below.
            if let Some(callee) = self.declared_role(name, &t) {
                return self.call_declared(
                    &callee,
                    (args, false),
                    &[],
                    line,
                    scope,
                    expected,
                    fn_ret,
                );
            }
            self.structural_copy(&t, line)?;
            return Ok(t);
        }
        // `a.copyFrom(xs)` copies each element of `xs` as `xs.copy()` would.
        if name == "@copyFrom" && args.len() == 2 {
            let t = self.expr(&args[1], scope, None, fn_ret)?;
            if !matches!(self.base(&t), Type::Err) {
                self.structural_copy(&t, line)?;
            }
        }
        if name == "@has" || name == "@remove" {
            let op = &name[1..];
            let mt = self.expr(&args[0], scope, None, fn_ret)?;
            if let Some(callee) = self.declared_role(name, &mt) {
                return self.call_declared(
                    &callee,
                    (args, false),
                    &[],
                    line,
                    scope,
                    expected,
                    fn_ret,
                );
            }
            // A parameter bounded by the row's role answers it per instance.
            let role = crate::prelude::row_role(name).map(|r| r.name());
            if let (Type::Param(p), Some(role)) = (self.base(&mt), role) {
                if self.param_has_bound(&p, role) {
                    self.expr(&args[1], scope, None, fn_ret)?;
                    return Ok(Type::Bool);
                }
            }
            let key_ty = match self.base(&mt) {
                ref map_ty if let Some((k, _)) = map_ty.map_of() => k.clone(),
                Type::Err => return Ok(Type::Err),
                other => return Err(cerr!(line, MapOpReceiver, op, other)),
            };
            if args.len() != 2 {
                return Err(cerr!(line, MapOpArity, op));
            }
            if name == "@remove" {
                // A receiver declared without `mut` is refused as for `pop`.
                let Some((_, root, _)) = crate::parser::place_steps(&args[0]) else {
                    return Err(cerr!(line, MapRemoveReceiver));
                };
                self.place_given(&args[0], scope, line)?;
                if self.lookup(scope, root).is_some_and(|b| !b.mutable) {
                    return self.judged();
                }
                self.record_modify_place(&args[0], scope, fn_ret, line);
            }
            let k = self.base(&self.expr(&args[1], scope, Some(&key_ty), fn_ret)?);
            if !matches!(k, Type::Err) && !self.key_fits(&k, &key_ty) {
                return Err(cerr!(line, MapKeyMismatch, key = key_ty, k));
            }
            self.prove_coercion(&args[1], &key_ty, line)?;
            return Ok(Type::Bool);
        }
        let target = match crate::types::sized_call(name, written) {
            Some(open) => {
                self.ensure_type_exists(&open, line)?;
                Some(open)
            }
            None => crate::types::numeric_conv_target(name),
        };
        if let Some(target) = target {
            let name = &target.to_string();
            if args.len() != 1 {
                return Err(cerr!(line, ConversionArity, name, got = args.len()));
            }
            let src = self.base(&self.expr(&args[0], scope, None, fn_ret)?);
            if matches!(src, Type::Err) {
                return Ok(Type::Err);
            }
            if !src.is_numeric() {
                return Err(cerr!(line, ConversionType, name, src));
            }
            return Ok(target);
        }
        // Vector builtins. The methods arrive under internal names
        // the parser assigns, so a user `fn min` or `fn lane` is untouched.
        if matches!(
            name,
            "@lane" | "@replaceLane" | "@anyTrue" | "@allTrue" | "@total" | "@select"
        ) || name.starts_with(vector::CALL)
        {
            return self.vector_call(name, args, written, line, scope, expected, fn_ret);
        }
        // The reflection builtins are rewritten at the call site, so the
        // emitters need the target type written on the node; an expected type
        // would reach only the checker.
        let validates = crate::loader::VALIDATORS.iter().any(|(n, _)| *n == name);
        if written.is_empty()
            && (validates || matches!(name, "schemaOf" | "jsonSchema" | "fromJson"))
        {
            // Name the spelling; the row's arity refusal would not.
            let was = match args.first() {
                Some(Expr::Var { name: tn, .. }) if self.decl(tn).is_some() => tn.clone(),
                _ => "Type".to_string(),
            };
            let takes = crate::prelude::builtin(name).and_then(|b| b.sig.as_ref()?.params.first());
            let suffix = takes.map_or("", |p| &p.name);
            return Err(cerr!(line, TargetAsTypeArg, name, was, suffix));
        }
        // The answer is computed from the declaration where the check reads
        // the call, and a type parameter names none there.
        if let ("schemaOf" | "jsonSchema", [Arg::Type(t)]) = (name, written) {
            if crate::types::mentions_param(t) {
                return Err(cerr!(line, SchemaOfParam, name, t));
            }
        }
        // No schema keyword states a call.
        if let ("schemaOf" | "jsonSchema", [Arg::Type(Type::Named(n))]) = (name, written) {
            let calls = |p: &Expr| consteval::calls(p).is_some_and(|cs| !cs.is_empty());
            if self
                .decl(n)
                .and_then(|d| d.predicate.as_deref())
                .is_some_and(calls)
            {
                return Err(cerr!(line, SchemaOfCall, name, t = n));
            }
        }
        // A `Schema` describes one declaration, and a union is none of its own.
        if let ("schemaOf", [Arg::Type(t)]) = (name, written) {
            if crate::types::union_of(t, self).is_some() {
                return Err(cerr!(line, SchemaOfUnion, t));
            }
        }
        // `contractOf(C)`: the argument is a contract name, not a value.
        if name == "contractOf" {
            if args.len() != 1 {
                return Err(cerr!(line, ContractOfArity, got = args.len()));
            }
            match &args[0] {
                Expr::Var { name: cn, .. } if self.contracts.contains_key(cn) => {
                    return Ok(Type::Named("ContractInfo".into()))
                }
                Expr::Var { name: cn, .. } => return Err(cerr!(line, ContractOfUnknown, cn)),
                _ => return Err(cerr!(line, ContractOfName)),
            }
        }
        if name == "toJson" {
            let at = self.expr(&args[0], scope, None, fn_ret)?;
            if matches!(at, Type::Err) {
                return Ok(Type::string());
            }
            if let Err(off) = crate::codec::encodable(&at, self) {
                if let Some(p) = crate::any::inside(&at, self) {
                    return Err(cerr!(line, AnyUncoded, shown = name, p, ty = at));
                }
                return Err(cerr!(line, ToJsonUncodable, off));
            }
            self.acc.borrow_mut().derive.push(crate::gen::Site {
                g: crate::loader::JSON_ENCODERS.to_string(),
                ty: at,
            });
            return Ok(Type::string());
        }
        // A `T` for `validate` comes with the fields of `T` and none of its rules, so no
        // boundary traps before the rules are asked.
        if let (Some((_, g)), [Arg::Type(t)]) = (
            crate::loader::VALIDATORS.iter().find(|(n, _)| *n == name),
            written,
        ) {
            if let Some(ty) = self.validated(name, g, t, args, (scope, fn_ret), line)? {
                return Ok(ty);
            }
        }
        // Tagged-template desugar: a fixed array as a growable one.
        if name == "@list" {
            if args.len() != 1 {
                return Err(cerr!(line, TakesOne, name = "@list", got = args.len()));
            }
            let a = self.expr(&args[0], scope, None, fn_ret)?;
            match self.base(&a) {
                t if t.array_of().is_some() => return Ok(t),
                Type::Err => return Ok(Type::Err),
                other => match other.as_intrinsic() {
                    Some((Intrinsic::ArrayN, e, _)) => return Ok(Type::array(e.clone())),
                    _ => return Err(cerr!(line, ListType, other)),
                },
            }
        }

        if name == crate::sums::option().success() {
            if args.len() != 1 {
                return Err(cerr!(line, TakesOne, name, got = args.len()));
            }
            // Resolved, as `Ok`/`Err` below do: `type MaybeAge = Option<Age>` is
            // a named Option, and the payload's refinement rides on `Age`.
            let inner_expected = expected
                .map(|t| self.base(t))
                .and_then(|b| crate::types::option_payload(&b).cloned());
            let aty = self.expr(&args[0], scope, inner_expected.as_ref(), fn_ret)?;
            // An unsolved-parameter expectation still guides the payload but is
            // not the answer; the payload's type is.
            let inner_expected = inner_expected.filter(|want| !self.is_open_param(want));
            if let Some(want) = &inner_expected {
                if !self.coercible(&aty, want) {
                    return Err(cerr!(line, SomePayload, aty, want));
                }
                self.prove_coercion(&args[0], want, line)?;
                return Ok(Type::option(want.clone()));
            }
            return Ok(Type::option(aty));
        }

        // `Ok(x)` and `Err(e)` need the other type parameter from context.
        let result = crate::sums::result();
        let ok = name == result.success();
        if ok || name == result.failure() {
            if args.len() != 1 {
                return Err(cerr!(line, TakesOne, name, got = args.len()));
            }
            // Resolved, so an alias of `Result<T, E>` informs the payload.
            let expected_res = expected.map(|e| crate::types::resolve(e, self));
            let res_pair = expected_res
                .as_ref()
                .and_then(crate::types::result_payloads)
                .map(|(t, e)| (t.clone(), e.clone()));
            let want = res_pair
                .as_ref()
                .map(|(t, e)| if ok { t.clone() } else { e.clone() });
            // An open half says nothing: an `if` would join its branches to it.
            let want = want.filter(|w| !self.is_open_param(w));
            let aty = self.expr(&args[0], scope, want.as_ref(), fn_ret)?;
            let (mut t, mut e) = match res_pair {
                Some(pair) => pair,
                _ => return Err(cerr!(line, InferVariant, name = DeclName(name))),
            };
            // An open half the payload carries takes the payload's type; the
            // other half stays open for the enclosing literal to report.
            let carried = if ok { &mut t } else { &mut e };
            if self.is_open_param(carried) {
                *carried = aty.clone();
            }
            let want_ty = if ok { &t } else { &e };
            self.prove_coercion(&args[0], want_ty, line)?;
            if !self.coercible(&aty, want_ty) {
                return Err(cerr!(
                    line,
                    VariantPayload,
                    name = DeclName(name),
                    aty,
                    want_ty
                ));
            }
            return Ok(Type::result(t, e));
        }

        // Only a validated type constructs; an alias has no constructor, and
        // the typed judgment refuses a union's.
        if self.decl(name).is_some_and(|d| !d.members.is_empty()) {
            return self.judged();
        }
        if let Some(decl) = self.decl(name).filter(|d| d.predicate.is_some()) {
            if crate::ctor::valued(decl) {
                return Err(value_construct(decl, written, line));
            }
            return self.check_construction(decl, args, line, scope, fn_ret);
        }

        // The receiver's type decides between a method and a function of one
        // name, so it is typed first only where both exist.
        let recv = (dot && self.sig(name).is_some() && self.protocol_methods.contains(name))
            .then(|| self.expr(args.first()?, scope, None, fn_ret).ok())
            .flatten();
        // Of a built-in function and a member, type arguments name the function: `schemaOf<T>()`.
        let built_in = !written.is_empty() && crate::prelude::plain_row(name, self.intrinsics);
        if !built_in && self.calls_method(name, dot, recv.as_ref()) {
            return self.method_call(name, None, written, args, scope, expected, fn_ret, line);
        }

        // `x.f(..)` naming a projection on `x`'s type is an access, typed as
        // `x[i]` is. Asked only when no function has the name, so
        // a function always wins.
        if self.sig(name).is_none()
            && !args.is_empty()
            && self
                .impls
                .iter()
                .any(|i| i.places.iter().any(|p| p.name == *name))
        {
            let recv = self.expr(&args[0], scope, None, fn_ret)?;
            if self.place_writes(&recv, name) {
                self.place_mutable(&args[0], scope, line)?;
            }
            if let Some(t) = self.place_result(&recv, name, args, scope, fn_ret, line)? {
                if self.recording() {
                    if let Ok(Some(p)) = self.expansions.site(
                        self.impls,
                        Some(&recv),
                        name,
                        &args[0],
                        &args[1..],
                        line,
                    ) {
                        self.record_projection(p, scope, fn_ret, |_, _| {});
                    }
                }
                return Ok(t);
            }
        }
        // A projection inlines at its access site, and a bounded type
        // variable has no body to inline.
        if self.sig(name).is_none() && !args.is_empty() && self.protocol_places.contains(name) {
            let recv = self.expr(&args[0], scope, None, fn_ret)?;
            if param_head(&self.base(&recv)).is_some() {
                return Err(cerr!(line, ProjectionOnBound, name));
            }
        }
        // A projection a built-in impl declares, called by name: `xs.nth(i)`.
        if dot && self.sig(name).is_none() && !args.is_empty() && crate::prelude::projects(name) {
            let recv = self.expr(&args[0], scope, None, fn_ret)?;
            let key = crate::types::built_in_key(&self.base(&recv));
            if let Some((_, imp, f)) = key.and_then(|k| crate::prelude::built_in_place(k, name)) {
                return self.check_built_in_member(
                    (imp, f),
                    &recv,
                    args,
                    scope,
                    (expected, fn_ret),
                    line,
                );
            }
        }
        if let Some(t) = gen_host_primitive(name, args.len(), self.host) {
            for a in args {
                self.expr(a, scope, None, fn_ret)?;
            }
            return Ok(t);
        }
        // A seeded builtin's row is its declaration. A row that
        // cannot type its call answers `None` from `prelude::checkable`, and an
        // arm above holds that name. A user declaration shadows the row.
        let seeded = match self.sig(name).is_some() {
            true => None,
            false => (self.cx.intrinsics.iter().find(|f| f.name == name))
                .or_else(|| crate::prelude::checkable(name).filter(|_| !member)),
        };
        let seeded_sig = seeded.map(|f| {
            (
                f.params.iter().map(|p| p.ty.clone()).collect::<Vec<Type>>(),
                &f.ret,
            )
        });
        let (params, ret) = match (self.sig(name), &seeded_sig) {
            (Some(sig), _) => sig,
            (None, Some((params, ret))) => (params.as_slice(), *ret),
            (None, None) if dot && self.declares_here(name) => {
                let recv = receiver_text(args.first());
                return Err(cerr!(line, DotCallsFunction, recv, name = DeclName(name)));
            }
            (None, None) => return Err(self.built_from(name, args.len(), line)),
        };
        let seeded_generics = seeded.map(|f| &f.type_params).filter(|tps| !tps.is_empty());
        let seeded_caps = seeded.map(|f| {
            f.params
                .iter()
                .map(|p| p.capability)
                .collect::<Vec<Capability>>()
        });
        // A refusal names what the reader can write: `@str` prints as
        // `toString` (`prelude::method_surface`), and other `@` names lose the
        // `@`, which no source can lex.
        let shown = crate::prelude::method_surface(name).trim_start_matches('@');
        let caps = self.caps(name);
        self.check_declared_call(
            &DeclaredCall {
                key: name,
                shown,
                params,
                ret,
                type_params: self.type_params(name).or(seeded_generics),
                caps: caps.as_ref().or(seeded_caps.as_ref()),
                bounds: (self.all_bounds.get(name).copied())
                    .or_else(|| seeded.map(|f| &f.type_bounds)),
                recv: None,
                written,
                dot,
            },
            args,
            scope,
            expected,
            fn_ret,
            line,
        )
    }

    /// Types a call against a declaration: a user function, a seeded builtin
    /// row, an impl method or a protocol member. The one path that reads a
    /// declaration at a call site; the dispatcher picks the impl.
    #[allow(clippy::too_many_arguments)]
    fn check_declared_call(
        &self,
        d: &DeclaredCall,
        args: &[Expr],
        scope: &Scope,
        expected: Option<&Type>,
        fn_ret: Option<&Type>,
        line: usize,
    ) -> Result<Type, Diagnostic> {
        let unspelled = d.key.starts_with('@');
        let DeclaredCall {
            shown,
            params,
            ret,
            recv,
            caps,
            ..
        } = *d;
        // Arity, type-argument count and argument types are refused by the
        // typed judgment (`core::judged`) from the declaration recorded here.
        let refused = || {
            if self.recording() {
                let decl = CallDecl {
                    shown: shown.to_string(),
                    params: params.to_vec(),
                    defaults: (self.fn_decls.get(d.key)).map_or(0, |f| {
                        let ps = &self.functions[f.index()].params;
                        ps.iter().filter(|p| p.default.is_some()).count()
                    }),
                    type_params: d.writable().count(),
                    recv: recv.is_some(),
                };
                *self.pending_call.borrow_mut() = Some(decl);
            }
            self.judged()
        };
        if params.len() != args.len() {
            return refused();
        }
        if !d.written.is_empty() && d.type_params.is_none_or(|tps| tps.is_empty()) {
            return refused();
        }
        if let Some(type_params) = d.type_params {
            let pairs = self.rename_apart(type_params);
            for (tp, (_, f)) in type_params.iter().zip(&pairs) {
                let bs = d.bounds.and_then(|b| b.get(&tp.name));
                if let (Kind::Ctor, Some(bs)) = (&tp.kind, bs) {
                    let names = bs.iter().map(|b| b.protocol.clone()).collect();
                    self.ctor_bounds.borrow_mut().insert(f.clone(), names);
                }
            }
            let params: &[Type] = &(params.iter())
                .map(|p| crate::types::substitute(p, &pairs[..]))
                .collect::<Vec<_>>();
            let ret = &crate::types::substitute(ret, &pairs[..]);
            let mut subst: QuickMap<String, Bound> = QuickMap::default();
            // Written type arguments seed the solve in declaration order; the
            // arguments infer the rest. They are the only source for a
            // parameter only in the result, such as `fromJson<T>`'s.
            if !d.written.is_empty() && d.written.len() > d.writable().count() {
                return refused();
            }
            for (i, ((at, tp), a)) in d.writable().zip(d.written).enumerate() {
                let f = &pairs[at].1;
                self.check_kind(&DeclName(shown), i, tp, a, line)?;
                if let Arg::Type(ty) = a {
                    self.ensure_type_exists(ty, line)?;
                }
                subst.insert(f.clone(), a.clone().into());
            }
            let mut atys: Vec<Type> = vec![Type::Err; args.len()];
            // What the call is for, which an array literal is read at where no argument says
            // more: `let b: Box<Float32, 3> = Box.around([0.0, 0.0, 1.0])`.
            let asked = std::cell::OnceCell::new();
            let asked_for = || {
                let want = expected.filter(|t| !type_still_open(t))?;
                let mut from: QuickMap<String, Bound> = QuickMap::default();
                self.unify(ret, want, &mut from, line).ok()?;
                from.retain(|_, t| !still_open(t));
                Some(from)
            };
            // Pass 1: the non-`fn` arguments bind first, so the lambda in
            // `map<T, U>(xs: Array<T>, f: fn(T) -> U)` sees a concrete `T` and
            // its body infers `U`.
            for (i, (arg, pty)) in args.iter().zip(params).enumerate() {
                if matches!(pty, Type::Fn(..)) {
                    continue;
                }
                // A dispatched receiver is solved, not typed again: its type
                // chose the impl, and typing it twice doubles every record.
                if let (0, Some(r)) = (i, recv) {
                    crate::types::solve_param(pty, r, &mut subst);
                    atys[0] = r.clone();
                    continue;
                }
                // The parameter type is the expectation, so a bare `None`,
                // `Ok`, `Err` or `[]` types from it.
                let mut want = crate::types::substitute(pty, &subst);
                if is_literal(arg) && type_still_open(&want) {
                    if let Some(from) = asked.get_or_init(asked_for) {
                        want = crate::types::substitute(&want, from);
                    }
                }
                // An unsolved bare parameter is no expectation: a `match`
                // would unify its arms against `T`. Other shapes still name
                // their constructor.
                // A literal against an unsolved constructor is the growable
                // array, as a literal receiver is (`Checker::method_call`).
                let want_hint = match want {
                    Type::App(Head::Param(_), _) if matches!(arg, Expr::ArrayLit { .. }) => {
                        Some(growable())
                    }
                    Type::Param(_) | Type::App(Head::Param(_), _) => None,
                    ref w => Some(w),
                };
                let aty = self.expr(arg, scope, want_hint, fn_ret)?;
                // A `[]` no use has fixed solves nothing; what the other
                // arguments solve fixes it below.
                if aty.array_of() == growable().array_of() {
                    atys[i] = aty;
                    continue;
                }
                (self.unify(pty, &aty, &mut subst, line)).map_err(|d| argued(d, shown, i))?;
                // Proved against the solved type, so `f(0)` against a
                // parameter already pinned to a validated type is refused here.
                self.prove_coercion(arg, &want, line)?;
                self.prove_string_interpolation(arg, &want, scope, fn_ret, line)?;
                atys[i] = aty;
            }
            for ((arg, pty), aty) in args.iter().zip(params).zip(&atys) {
                if let (Expr::Var { name, .. }, Some(_)) = (arg, aty.array_of()) {
                    self.grow(name, aty, &crate::types::substitute(pty, &subst), scope)?;
                }
            }
            self.solve_bounds(d.bounds, &pairs, &mut subst, line);
            // Pass 2: each `fn`-typed argument, against its parameter type with
            // pass 1's solution substituted; its return type binds `U`. A lambda
            // waits if it writes no type for a parameter that is still open.
            let open = |arg: &Expr, pty: &Type, subst: &QuickMap<String, Bound>| {
                let (Expr::Lambda { params: ps, .. }, Type::Fn(ptys, _)) = (arg, pty) else {
                    return None;
                };
                let in_lambda = |n: &str| {
                    (ps.iter().zip(ptys))
                        .any(|(p, t)| p.ty.is_none() && mentions_param(t, |m| m == n))
                };
                (pairs.iter())
                    .find(|(_, f)| !subst.contains_key(f) && in_lambda(f))
                    .map(|(tp, _)| tp.name.clone())
            };
            let fns = || {
                (args.iter().zip(params).enumerate())
                    .filter(|(_, (_, p))| matches!(p, Type::Fn(..)))
            };
            let waits: Vec<usize> = (fns())
                .filter(|(_, (arg, pty))| open(arg, pty, &subst).is_some())
                .map(|(i, _)| i)
                .collect();
            let first = fns().map(|(i, _)| i).filter(|i| !waits.contains(i));
            for i in first.chain(waits.iter().copied()) {
                let (arg, pty) = (&args[i], &params[i]);
                // Such a lambda reads the parameter from what the call is for:
                // `let hs: Array<Html> = made(kids -> p(kids))`.
                if let (Some(_), Some(want)) = (open(arg, pty, &subst), expected) {
                    let mut from: QuickMap<String, Bound> = QuickMap::default();
                    if self.unify(ret, want, &mut from, line).is_ok() {
                        from.retain(|f, t| !still_open(t) && !subst.contains_key(f));
                        subst.extend(from);
                    }
                }
                if let Some(tp) = open(arg, pty, &subst) {
                    return Err(cerr!(line, InferParam, tp = &tp, name = DeclName(shown)));
                }
                let want = crate::types::substitute(pty, &subst);
                if !self.check_fn_arg(shown, i, arg, &want, scope, fn_ret, &mut subst, line)? {
                    if self.recording() {
                        self.note_subst(d.key, &subst, &pairs);
                    }
                    return self.judged();
                }
            }
            let changed = |i: usize| caps.and_then(|c| c.get(i)) == Some(&Capability::Modify);
            let given = args.iter().zip(&atys).enumerate();
            let given: Vec<_> = given.filter(|(i, _)| changed(*i)).map(|(_, g)| g).collect();
            self.region_modify_guard(d.key, &given, scope, line)?;
            for (i, (arg, pty)) in args.iter().zip(params).enumerate() {
                match caps.and_then(|c| c.get(i)) {
                    Some(&Capability::Modify) => {
                        let concrete_pty = crate::types::substitute(pty, &subst);
                        let names = (d.key, shown);
                        self.check_modify_arg(names, i, arg, &atys[i], &concrete_pty, scope, line)?;
                        self.record_modify_place(arg, scope, fn_ret, line);
                    }
                    Some(&Capability::Consume) => {
                        self.region_consume_guard(shown, i, &atys[i], line)?
                    }
                    _ => {}
                }
            }
            // An impl's parameter has the default of the parameter of its type
            // it stands for. That one may name the type's other parameters, so
            // it is read at the impl's.
            let of = (d.key.rsplit_once('.')).and_then(|(of, _)| self.decl(of));
            let default = |tp: &TypeParam| {
                tp.default.clone().or_else(|| {
                    let tps = &of?.type_params;
                    let own: QuickMap<String, Bound> = (type_params.iter())
                        .filter_map(|p| Some((tps.get(p.of?)?.name.clone(), p.bound())))
                        .collect();
                    let d = tps.get(tp.of?)?.default.as_ref()?;
                    Some(crate::types::substitute_arg(d, &own))
                })
            };
            // A parameter no argument mentions (`fn Slots.new<T>() -> Slots<T>`)
            // is solved from the expected type, and only then.
            if pairs.iter().any(|(_, f)| !subst.contains_key(f)) {
                if let Some(want) = expected {
                    let mut from_ctx: QuickMap<String, Bound> = QuickMap::default();
                    if self.unify(ret, want, &mut from_ctx, line).is_ok() {
                        let mut late: Vec<&String> = Vec::new();
                        for (tp, f) in &pairs {
                            // What an outer call still solves fixes nothing, so
                            // the default stands: `size(made())`.
                            let open = |t: &Bound| still_open(t) && default(tp).is_some();
                            let t = from_ctx.get(f).filter(|t| !open(t));
                            if let (false, Some(t)) = (subst.contains_key(f), t) {
                                subst.insert(f.clone(), t.clone());
                                late.push(f);
                            }
                        }
                        // A lambda that left one open, as `n -> Err("no")` does,
                        // is typed again with it solved.
                        for (i, (arg, pty)) in args.iter().zip(params).enumerate() {
                            let left = |n: &str| late.iter().any(|f| *f == n);
                            if matches!(pty, Type::Fn(..)) && mentions_param(pty, left) {
                                let want = crate::types::substitute(pty, &subst);
                                self.check_fn_arg(
                                    shown, i, arg, &want, scope, fn_ret, &mut subst, line,
                                )?;
                            }
                        }
                    }
                }
            }
            self.solve_bounds(d.bounds, &pairs, &mut subst, line);
            // A type parameter no parameter, result or bound names is fixed by no
            // call: only a clause names it, where it ranges over the facts
            // at the call (`core::check::Implied`). The instance takes it at
            // `Never`, which no body may name (`Function::unfixed`).
            let named = |tp: &str| {
                let mut found = false;
                for t in params.iter().chain(std::iter::once(ret)) {
                    walk_type(t, &mut |x| {
                        found |= matches!(x, Type::Param(n) | Type::Named(n) if n == tp);
                    });
                }
                for t in d.bounds.into_iter().flat_map(|b| b.types()) {
                    walk_type(t, &mut |x| {
                        let own = |n: &str| pairs.iter().any(|(p, f)| p.name == n && f == tp);
                        found |= matches!(x, Type::Param(n) if n == tp || own(n));
                    });
                }
                found
            };
            // Arithmetic solves nothing, so an argument under it is held to
            // the solution once the other arguments have solved it.
            for (i, pty) in params.iter().enumerate() {
                let held = !matches!(pty, Type::Fn(..) | Type::Err)
                    && !matches!(atys[i], Type::Err)
                    && under_arithmetic(std::iter::once(pty), |_| true);
                if held {
                    let mut solved = subst.clone();
                    (self.unify(pty, &atys[i], &mut solved, line))
                        .map_err(|d| argued(d, shown, i))?;
                }
            }
            // A parameter nothing fixed takes its default.
            for (tp, (_, f)) in type_params.iter().zip(&pairs) {
                if subst.contains_key(f) {
                    continue;
                }
                if let Some(d) = default(tp) {
                    let d = crate::types::substitute_arg(&d, &pairs[..]);
                    subst.insert(f.clone(), crate::types::substitute_arg(&d, &subst).into());
                }
            }
            // `B.SIZE` is the constant the impl of `B`'s solution binds. An
            // argument that proposed another is held to it.
            let mut moved = false;
            for (tp, (_, f)) in type_params.iter().zip(&pairs) {
                let Some((owner, name)) = tp.name.split_once('.') else {
                    continue;
                };
                let solved =
                    (pairs.iter().find(|(p, _)| p.name == owner)).and_then(|(_, fo)| subst.get(fo));
                let Some(Bound::Type(t)) = solved else {
                    continue;
                };
                let passed = match t {
                    Type::Param(c) => Some(format!("{c}.{name}"))
                        .filter(|n| self.frame.borrow().consts.iter().any(|tp| tp.name == *n))
                        .map(Norm::param),
                    _ => self
                        .impls
                        .assoc_const(t, name)
                        .and_then(Result::ok)
                        .map(Norm::lit),
                };
                if let Some(v) = passed {
                    let v = Bound::Const(v);
                    moved |= subst.get(f).is_some_and(|a| *a != v);
                    subst.insert(f.clone(), v);
                }
            }
            for (i, pty) in params.iter().enumerate().filter(|_| moved) {
                if !matches!(pty, Type::Fn(..)) && !matches!(atys[i], Type::Err) {
                    let mut solved = subst.clone();
                    (self.unify(pty, &atys[i], &mut solved, line))
                        .map_err(|d| argued(d, shown, i))?;
                }
            }
            let mut unfixed: Vec<&str> = Vec::new();
            for (tp, f) in pairs.iter().filter(|(tp, _)| tp.kind == Kind::Type) {
                let tp = tp.name.as_str();
                if !subst.contains_key(f) && !named(f) && !named(tp) {
                    // Where no clause ranges over it, the body may name it, and so may the default
                    // a short function passes: the call has to say.
                    let declared = self.fn_decls.get(d.key).map(|i| &self.functions[i.index()]);
                    if declared.is_some_and(|g| !g.ranges(tp)) {
                        return Err(cerr!(line, InferParam, tp, name = DeclName(shown)));
                    }
                    subst.insert(f.clone(), Bound::Type(Type::Never));
                    unfixed.push(tp);
                }
            }
            let solved = |name: &str| solved(&subst, &pairs, name);
            for (i, tp) in type_params.iter().enumerate() {
                let Some(a) = subst.get(&pairs[i].1) else {
                    // An argument already refused leaves its parameter open;
                    // answer `Err` rather than a second sentence. `B.SIZE` is
                    // open where `B`'s solution has no impl: the bound says so.
                    // A function's type is not among `atys`: its refused body
                    // solved the parameter to `Err`.
                    let refused = |(t, p): (&Type, &Type)| {
                        matches!(t, Type::Err) && !matches!(p, Type::Fn(..))
                    };
                    if atys.iter().zip(params).any(refused) {
                        return Ok(Type::Err);
                    }
                    if tp.name.contains('.') {
                        continue;
                    }
                    let (tp, name) = (&tp.name, DeclName(shown));
                    if under_arithmetic(params.iter().chain([ret]), |q| q == pairs[i].1) {
                        return Err(cerr!(line, ConstOnlyUnderArithmetic, tp, name));
                    }
                    return Err(cerr!(line, InferParam, tp, name));
                };
                // A constant an argument's type carried is held to the
                // callee's parameter as a written one is.
                if let Kind::Const { .. } = tp.kind {
                    self.check_kind(&DeclName(shown), i, tp, &a.of_param(), line)?;
                }
            }
            if let Some(bounds) = d.bounds {
                for (tp, bs) in bounds {
                    if let Some(Bound::Ctor(c)) = solved(tp) {
                        if let Some(b) = bs.iter().find(|b| !self.ctor_satisfies(c, &b.protocol)) {
                            let (shown, concrete) = (DeclName(shown), c.to_string());
                            return Err(cerr!(line, BoundUnsatisfied, shown, tp, b, concrete));
                        }
                        continue;
                    }
                    let Some(Bound::Type(concrete)) = solved(tp) else {
                        continue;
                    };
                    // An unfixed parameter's `Never` is no argument.
                    if unfixed.contains(&tp.as_str()) {
                        continue;
                    }
                    // No second sentence for an argument already refused.
                    if matches!(self.base(concrete), Type::Err) {
                        continue;
                    }
                    // The typed judgment holds a call to a bound no protocol
                    // declares, `fromJson`'s.
                    for b in bs.iter().filter(|b| !b.protocol.starts_with('@')) {
                        let solved = (!b.fixes.is_empty()).then(|| {
                            b.map_args(&|a| {
                                let a = crate::types::substitute_arg(a, &pairs[..]);
                                crate::types::substitute_arg(&a, &subst)
                            })
                        });
                        let b = solved.as_ref().unwrap_or(b);
                        if !self.satisfies(concrete, b) {
                            // A user `T: Show` bound is the union `print` and
                            // `toString` take, in their words.
                            if b.protocol == Role::Show.name() {
                                let lacks = self.lacking(Role::Show, concrete, false);
                                let here = self.frame.borrow().here.clone();
                                let hidden = crate::implied::hidden(&lacks, &here, self);
                                // No source spells the call of a template's hole.
                                let shown = if unspelled {
                                    Role::Show.member(0)
                                } else {
                                    shown
                                };
                                let d = cerr!(line; crate::types::needs_show(shown, concrete, &lacks, hidden));
                                return Err(match args {
                                    [hole] if unspelled => on_start(d, hole.start()),
                                    _ => d,
                                });
                            }
                            let shown = DeclName(shown);
                            return Err(cerr!(line, BoundUnsatisfied, shown, tp, b, concrete));
                        }
                    }
                }
            }
            // Each order the callee writes over its `Order` parameters
            // compares one type in this instance; one that joins a caller's
            // parameter to another key is the caller's to answer for, so it
            // must write it too.
            for o in self.cx.param_orders.get(d.key).into_iter().flatten() {
                let order = Type::Order(Box::new(o.clone()));
                let fresh = crate::types::substitute(&order, &pairs[..]);
                // A parameter no call fixes stands in a clause alone.
                let open = |i: &crate::order::Order| {
                    let p =
                        |t: &Type| matches!(t, Type::Param(n) if pairs.iter().any(|(_, f)| f == n));
                    i.params.iter().any(p)
                };
                match crate::types::substitute(&fresh, &subst) {
                    Type::Order(i) if open(&i) => {}
                    Type::Err => {
                        let call = DeclName(shown);
                        return Err(cerr!(line, OrderInstance, call, order));
                    }
                    Type::Order(i) if i.joins() => {
                        let caller = self.frame.borrow().name.to_string();
                        let own = self.cx.param_orders.get(&caller);
                        if !own.is_some_and(|os| os.contains(&i)) {
                            let (call, caller) = (DeclName(shown), DeclName(&caller));
                            let order = Type::Order(i);
                            return Err(cerr!(line, OrderUnwritten, call, order, caller));
                        }
                    }
                    _ => {}
                }
            }
            let rty = crate::types::substitute(ret, &subst);
            // A constant argument builds the instance's types, which the
            // declaration's own check never saw: `BoundedArray<T, N>` at `N = 0`.
            if (type_params.iter()).any(|tp| !matches!(tp.kind, Kind::Type | Kind::Ctor)) {
                for t in params.iter().chain([ret]) {
                    self.ensure_type_exists(&crate::types::substitute(t, &subst), line)?;
                }
            }
            // `fromJson<T>(s)` calls what `std/json/decoder`'s generator writes for
            // `T`, and the solve is the one place `T` is known. A type
            // parameter has no decoder; the bound refuses it per instance.
            if d.key == "fromJson" {
                let concrete =
                    (solved("T").and_then(Bound::ty)).filter(|t| !crate::types::mentions_param(t));
                if let Some(t) = concrete {
                    self.acc.borrow_mut().derive.push(crate::gen::Site {
                        g: crate::loader::JSON_DECODERS.to_string(),
                        ty: t.clone(),
                    });
                }
            }
            // The one place a generic call's type arguments exist; recorded
            // for the backends.
            if self.recording() {
                self.note_subst(d.key, &subst, &pairs);
            }
            return Ok(rty);
        }

        let changed = args.iter().zip(params).enumerate();
        let changed: Vec<_> = changed
            .filter(|(i, _)| caps.and_then(|c| c.get(*i)) == Some(&Capability::Modify))
            .map(|(_, g)| g)
            .collect();
        self.region_modify_guard(d.key, &changed, scope, line)?;
        for (i, (arg, pty)) in args.iter().zip(params).enumerate() {
            let aty = match (i, recv) {
                // The dispatched receiver is already typed; its capability
                // still applies.
                (0, Some(r)) => r.clone(),
                _ => {
                    if let Type::Fn(..) = pty {
                        let mut ignored: QuickMap<String, Bound> = QuickMap::default();
                        if !self.check_fn_arg(
                            shown,
                            i,
                            arg,
                            pty,
                            scope,
                            fn_ret,
                            &mut ignored,
                            line,
                        )? {
                            return self.judged();
                        }
                        continue;
                    }
                    let aty = self.expr(arg, scope, Some(pty), fn_ret)?;
                    if !self.coercible(&aty, pty) {
                        return refused();
                    }
                    self.prove_coercion(arg, pty, line)?;
                    self.prove_string_interpolation(arg, pty, scope, fn_ret, line)?;
                    aty
                }
            };
            match caps.and_then(|c| c.get(i)) {
                Some(&Capability::Modify) => {
                    self.check_modify_arg((d.key, shown), i, arg, &aty, pty, scope, line)?;
                    self.record_modify_place(arg, scope, fn_ret, line);
                }
                Some(&Capability::Consume) => self.region_consume_guard(shown, i, &aty, line)?,
                _ => {}
            }
        }
        Ok(ret.clone())
    }

    /// Solves a `fn` parameter's own parameter type against the function
    /// value's and returns what the caller will pass. The only source for `P`
    /// in `paramQuery(run: fn(P) -> T)`.
    ///
    /// A unification failure is swallowed: the assignability check that
    /// follows names two concrete types, which reads better.
    fn solve_fn_param(
        &self,
        want: &Type,
        actual: &Type,
        subst: &mut QuickMap<String, Bound>,
        line: usize,
    ) -> Type {
        let _ = self.unify(want, actual, subst, line);
        crate::types::substitute(want, subst)
    }

    /// Checks a `fn`-typed argument against `expected_fn` (its parameter types
    /// already substituted) and unifies the value's return type into `subst`
    /// against `R`. Answers whether the value fits; if not, the core states
    /// the refusal, reading `subst` as it stands.
    #[allow(clippy::too_many_arguments)]
    fn check_fn_arg(
        &self,
        callee: &str,
        i: usize,
        arg: &Expr,
        expected_fn: &Type,
        scope: &Scope,
        fn_ret: Option<&Type>,
        subst: &mut QuickMap<String, Bound>,
        line: usize,
    ) -> Result<bool, Diagnostic> {
        let (ptys, ret) = match expected_fn {
            Type::Fn(ps, r) => (ps.clone(), (**r).clone()),
            _ => return Ok(true),
        };
        // Contravariant: the value's parameter type must accept what the
        // callee passes. The reverse check would let the callee pass a
        // narrower record than the value reads. Both sit inside a function
        // type, so a record matches only an interchangeable one.
        let params_accept = |vptys: &[Type],
                             vret: &Type,
                             subst: &mut QuickMap<String, Bound>|
         -> Result<bool, Diagnostic> {
            for (a, b) in vptys.iter().zip(&ptys) {
                let b = &self.solve_fn_param(b, a, subst, line);
                if !crate::types::interchangeable(b, a, self) {
                    return Ok(false);
                }
            }
            (self.unify_at(&ret, vret, false, subst, line))
                .map(|()| true)
                .map_err(|d| argued(d, callee, i))
        };
        let value_matches = |vptys: &[Type],
                             vret: &Type,
                             subst: &mut QuickMap<String, Bound>|
         -> Result<bool, Diagnostic> {
            if vptys.len() != ptys.len() {
                return Ok(false);
            }
            params_accept(vptys, vret, subst)
        };
        match arg {
            Expr::Lambda {
                params,
                body,
                line: lline,
                col: lcol,
                ..
            } => {
                if params.len() != ptys.len() {
                    return Ok(false);
                }
                // A written type solves the callee's parameter it stands for.
                for (p, pty) in params.iter().zip(&ptys) {
                    if let Some(t) = &p.ty {
                        self.solve_fn_param(pty, t, subst, line);
                    }
                }
                let ptys: Vec<Type> = (ptys.iter())
                    .map(|t| crate::types::substitute(t, subst))
                    .collect();
                let mut inner = self.lambda_scope(params, &ptys, scope)?;
                let mut locals: QuickSet<String> = params.iter().map(|p| p.name.clone()).collect();
                self.check_lambda_body_captures(body, scope, &mut locals, *lline)?;
                let ret_known = !self.has_open(&ret);
                let bare = matches!(ret, Type::Param(_) | Type::App(Head::Param(_), _));
                let body_ty = match body {
                    LambdaBody::Expr(e) => {
                        let exp = (ret_known || !bare).then_some(&ret);
                        let t = self.expr(e, &inner, exp, fn_ret)?;
                        if ret == Type::Unit {
                            Type::Unit
                        } else {
                            t
                        }
                    }
                    LambdaBody::Block(b) => {
                        let ret = match ret_known {
                            true => ret.clone(),
                            false if bare => self.returned(b, &inner, &Type::Err),
                            false => self.returned(b, &inner, &ret),
                        };
                        self.block(b, &ret, &mut inner);
                        ret
                    }
                };
                // `Ok(x)` of a refused `x` is a `Result<Err, E>`.
                let mut refused = false;
                walk_type(&body_ty, &mut |t| refused |= *t == Type::Err);
                if ret_known && ret != Type::Unit {
                    if !self.coercible(&body_ty, &ret) {
                        return Ok(false);
                    }
                    if let LambdaBody::Expr(e) = body {
                        self.prove_coercion(e, &ret, *lline)?;
                    }
                } else if refused {
                    walk_type(&ret, &mut |t| match t {
                        Type::Param(n) if self.is_open_param(t) => {
                            subst.insert(n.to_string(), Bound::Type(Type::Err));
                        }
                        _ => {}
                    });
                } else if !ret_known && !self.has_open(&body_ty) {
                    self.unify(&ret, &body_ty, subst, *lline)?;
                }
                let mut sig = crate::types::substitute(expected_fn, subst);
                crate::types::decay_unions(&mut sig, self);
                self.record_arg_fn(&sig, None, Some((*lline, *lcol)));
                // The core types the literal's closure from this row (a
                // `consume` position names no target).
                if let Some(r) = &mut self.acc.borrow_mut().record {
                    r.node_types.insert(arg.id(), sig);
                }
                Ok(true)
            }
            // A `fn`-typed binding or a named top-level function.
            Expr::Var { name: vn, .. } => {
                // Typed only so the node is recorded: `vyrn_lower` reads
                // `node_types`, and an untyped argument is invisible to the
                // ownership rules (a `consume` fn argument was released twice).
                // The error is discarded: a function name is not a binding.
                let _ = self.expr(arg, scope, None, fn_ret);
                // `base`, so a value under a named fn-type alias passes.
                if let Some(Type::Fn(vptys, vret)) =
                    self.lookup(scope, vn).map(|b| self.base(&b.ty))
                {
                    return value_matches(&vptys, &vret, subst);
                }
                let sig = self.sig(vn).ok_or_else(|| {
                    cerr!(line, ArgNotFn, callee = DeclName(callee), arg = i + 1, vn)
                })?;
                // A generic function is no value: its type parameters have
                // nothing to solve against.
                if self.type_params(vn).is_some()
                    || sig.0.len() != ptys.len()
                    || !params_accept(&sig.0, &sig.1, subst)?
                {
                    return Ok(false);
                }
                self.reads_every_param(vn, line)?;
                self.record_arg_fn(
                    &crate::types::substitute(expected_fn, subst),
                    Some(vn),
                    None,
                );
                Ok(true)
            }
            // Any other `fn`-typed expression: a stored value carries its own
            // tag, and the instance dispatches on it.
            other => {
                let aty = self.expr(other, scope, None, fn_ret)?;
                let Type::Fn(vptys, vret) = self.base(&aty) else {
                    return Ok(false);
                };
                value_matches(&vptys, &vret, subst)
            }
        }
    }

    /// The scope of a lambda's body, its parameters typed by `ptys`. A type the
    /// lambda writes must be the one the slot passes.
    fn lambda_scope(
        &self,
        params: &[crate::ast::LambdaParam],
        ptys: &[Type],
        scope: &Scope,
    ) -> Result<Scope, Diagnostic> {
        let mut inner = scope.clone();
        inner.push(QuickMap::default());
        for (p, pty) in params.iter().zip(ptys) {
            let mut ty = pty;
            if let Some(t) = &p.ty {
                self.ensure_type_exists(t, p.line)?;
                if !crate::types::interchangeable(pty, t, self) {
                    let name = &p.name;
                    return Err(on_name(cerr!(p.line, LambdaParamType, name, t, pty), p.col));
                }
                ty = t;
            }
            self.bind(&mut inner, &p.name, ty.clone(), false, (p.line, p.col));
        }
        Ok(inner)
    }

    /// The type the body of `lambda` gives where no slot asks for one, with
    /// its parameters typed by `sig`.
    fn lambda_return(&self, lambda: &Expr, sig: &Type, scope: &Scope) -> Result<Type, Diagnostic> {
        let (Expr::Lambda { params, body, .. }, Type::Fn(ptys, _)) = (lambda, sig) else {
            unreachable!()
        };
        let inner = self.lambda_scope(params, ptys, scope)?;
        match body {
            LambdaBody::Block(b) => Ok(self.returned(b, &inner, &Type::Err)),
            LambdaBody::Expr(e) => self.unrecorded(|| self.expr(e, &inner, None, None)),
        }
    }

    /// The type the `return`s of `b` join to, as the arms of a `match` do. `want`
    /// is what the place says of it, `Type::Err` for nothing: against
    /// `Result<T, E>` with `T` open, `Ok(x)` takes its `E`, and an `Err(e)` says
    /// nothing of `T`. The caller types `b` again against the answer, so nothing
    /// of this pass is kept.
    fn returned(&self, b: &Block, scope: &Scope, want: &Type) -> Type {
        let grown = self.grown();
        let mut joined: Option<Type> = None;
        let says = |t: &Type| *t != Type::Err && !self.has_open(t);
        self.unrecorded(|| {
            self.block(b, want, &mut scope.clone());
            // Joining two members reads declarations, which writes `acc`.
            let pass = self.acc.borrow_mut().record.take();
            let types = pass.expect("a recorded pass").node_types;
            crate::ast::each_return(b, &mut |value, line| {
                let t = match value {
                    Some(e) => types.get(&e.id()).unwrap_or(&Type::Err),
                    None => &Type::Unit,
                };
                joined = Some(match joined.take() {
                    None => t.clone(),
                    Some(j) if !says(&j) => t.clone(),
                    Some(j) if !says(t) => j,
                    Some(j) => self.joined_part(j, t, line),
                });
            });
        });
        // A use in `b` gave a literal its type after a line that read it.
        if self.grown() != grown {
            return self.returned(b, scope, want);
        }
        joined.unwrap_or(Type::Unit)
    }

    /// Runs `f` with a record of its own, and drops what it records and refuses.
    /// The declarations it reads stay, since its answer rests on them.
    fn unrecorded<T>(&self, f: impl FnOnce() -> T) -> T {
        let made = self.acc.replace(Typed::empty(true));
        let said = self.errors.borrow().len();
        let unknown = self.unknown.get();
        let out = f();
        self.unknown.set(unknown);
        self.errors.borrow_mut().truncate(said);
        let read = self.acc.replace(made).reads;
        self.acc.borrow_mut().reads.extend(read);
        out
    }

    /// Checks a lambda literal stored as a function value of concrete type
    /// `exp`. Captures are a read-only snapshot. Records the source for
    /// defunctionalization (one variant per source) with its effect summary.
    fn stored_fn_lambda(
        &self,
        expr: &Expr,
        exp: &Type,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let Expr::Lambda {
            params,
            body,
            line,
            col,
            ..
        } = expr
        else {
            unreachable!()
        };
        let sig = self.base(exp);
        let Type::Fn(ptys, ret) = &sig else {
            unreachable!()
        };
        let ret = (**ret).clone();
        if params.len() != ptys.len() {
            if let Some((ty, names)) = crate::types::takes_parts(params, ptys, self) {
                return Err(cerr!(line, LambdaTuple, got = params.len(), ty, names));
            }
            return Err(cerr!(
                line,
                LambdaArity,
                got = params.len(),
                exp,
                want = ptys.len()
            ));
        }
        let mut inner = self.lambda_scope(params, ptys, scope)?;
        let mut locals: QuickSet<String> = params.iter().map(|p| p.name.clone()).collect();
        self.check_lambda_body_captures(body, scope, &mut locals, *line)?;
        match body {
            LambdaBody::Expr(e) => {
                // The core refuses a body the slot does not take.
                let t = self.expr(e, &inner, Some(&ret), fn_ret)?;
                if ret != Type::Unit && self.coercible(&t, &ret) {
                    self.prove_coercion(e, &ret, *line)?;
                }
            }
            LambdaBody::Block(b) => self.block(b, &ret, &mut inner),
        }
        self.acc.borrow_mut().stored.sources.push(StoredSource {
            sig: sig.clone(),
            named: None,
            lambda: Some(StoredLambda {
                defined_in: self.frame.borrow().name.to_string(),
                line: *line,
                col: *col,
            }),
        });
        Ok(exp.clone())
    }

    /// Checks a function name stored as a function value of type `exp` and
    /// records it as a source. The core refuses a signature that does not
    /// match.
    fn stored_fn_named(&self, name: &str, exp: &Type, line: usize) -> Result<Type, Diagnostic> {
        let sig = self.base(exp);
        self.storable_named_fn(name, line)?;
        // An unannotated generic record literal (`G { width: widthOf }`)
        // arrives with open parameters: `fn(T) -> Int64`. A comparison against
        // an unsolved `T` would print a sentence no reader can act on, so ask
        // for an annotation. A rigid parameter is a real type and passes.
        let open = self.open_params(&sig);
        if let Some(first) = open.first() {
            let names: Vec<String> = open.iter().map(|p| format!("`{p}`")).collect();
            return Err(cerr!(
                line,
                FnValueUnsolved,
                name,
                exp,
                params = names.join(" or "),
                first
            ));
        }
        self.acc.borrow_mut().stored.sources.push(StoredSource {
            sig: sig.clone(),
            named: Some(name.to_string()),
            lambda: None,
        });
        Ok(exp.clone())
    }

    /// Records the function a `fn`-typed argument hands its callee: a lambda
    /// literal or a function name (any other `fn` expression forwards a value
    /// already collected). `sig` is the parameter type under the call's
    /// solution, so the concrete signature the instance calls through.
    fn record_arg_fn(&self, sig: &Type, named: Option<&str>, lambda_at: Option<(usize, usize)>) {
        let source = StoredSource {
            sig: self.base(sig),
            named: named.map(str::to_string),
            lambda: lambda_at.map(|(line, col)| StoredLambda {
                defined_in: self.frame.borrow().name.to_string(),
                line,
                col,
            }),
        };
        self.acc.borrow_mut().stored.arg_sources.push(source);
    }

    /// Refuses a generic, `extern` or `gen` function used as a value.
    fn storable_named_fn(&self, name: &str, line: usize) -> Result<(), Diagnostic> {
        if self.type_params(name).is_some() {
            if crate::ast::claimed(&self.frame.borrow().name).is_some_and(|f| *f == *name) {
                return Err(cerr!(line, ClaimGeneric, name = DeclName(name)));
            }
            return Err(cerr!(line, GenericFnValue, name));
        }
        if self.extern_fns.contains(name) {
            return Err(cerr!(line, ExternFnValue));
        }
        if self.gen_fns.contains(name) {
            return Err(cerr!(line, GenFnValue));
        }
        self.reads_every_param(name, line)
    }

    /// Refuses a function value whose target takes a parameter by other than
    /// `read`. A `Type::Fn` carries no capabilities, so a call through a
    /// value passes every argument as `read`. A clause about the function itself
    /// ([`crate::ast::claim_name`]) runs nothing, so it may name any.
    fn reads_every_param(&self, name: &str, line: usize) -> Result<(), Diagnostic> {
        if crate::ast::claimed(&self.frame.borrow().name) == Some(name) {
            return Ok(());
        }
        let Some(d) = self.resolve_fn(name) else {
            return Ok(());
        };
        let params = &self.functions[d.index()].params;
        if let Some(p) = params.iter().find(|p| p.clause.is_some()) {
            let (name, param) = (DeclName(name), p.name.as_str());
            return Err(cerr!(line, FnValueClause, name, param));
        }
        match params.iter().find(|p| p.capability != Capability::Read) {
            Some(p) => Err(cerr!(
                line,
                FnValueCapability,
                name = DeclName(name),
                param = p.name.as_str(),
                cap = p.capability.word()
            )),
            None => Ok(()),
        }
    }

    /// Refuses a lambda body that assigns, `drop`s or `consume`s a captured
    /// binding, or holds a nested lambda literal. A capture is read-only;
    /// names bound inside the lambda (`locals`) are exempt. Reports the first
    /// violation in source order.
    fn check_lambda_body_captures(
        &self,
        body: &LambdaBody,
        outer: &Scope,
        locals: &mut QuickSet<String>,
        line: usize,
    ) -> Result<(), Diagnostic> {
        /// A capture is a binding visible outside and not shadowed by `locals`.
        struct Captures<'a, 'b> {
            ck: &'a Checker<'b>,
            outer: &'a Scope,
            err: Option<Rule>,
        }

        impl Captures<'_, '_> {
            fn is_capture(&self, n: &str, locals: &QuickSet<String>) -> bool {
                !locals.contains(n) && self.ck.lookup(self.outer, n).is_some()
            }

            fn fail(&mut self, m: Rule) {
                if self.err.is_none() {
                    self.err = Some(m);
                }
            }

            /// Whether the call `name(args)` takes argument `k` by `consume`.
            /// A call through a function value reads every argument. A method
            /// is each protocol's that declares it, narrowed by the type of a
            /// receiver bound outside the lambda.
            fn consumes(&self, name: &str, form: &CallForm, args: &[Expr], k: usize) -> bool {
                let ck = self.ck;
                let typed = |n: &str| ck.lookup(self.outer, n).map(|b| b.ty);
                let via = match form {
                    CallForm::Protocol(p) => Some(p),
                    _ => None,
                };
                if via.is_none() && typed(name).is_some_and(|t| matches!(ck.base(&t), Type::Fn(..)))
                {
                    return false;
                }
                let recv = match args.first() {
                    Some(Expr::Var { name: r, .. }) => typed(r),
                    _ => None,
                };
                let method =
                    via.is_some() || ck.calls_method(name, form.has_receiver(), recv.as_ref());
                if let Some(cs) = ck.caps(name).filter(|_| !method) {
                    return cs.get(k) == Some(&Capability::Consume);
                }
                let key = match args.first() {
                    Some(Expr::Var { name: r, .. }) => {
                        typed(r).and_then(|t| Some(crate::types::type_key(&t)?.into_owned()))
                    }
                    _ => None,
                };
                (ck.protocol_methods.get(name).into_iter())
                    .filter(|(p, _)| via.is_none_or(|v| p == v))
                    .filter(|(p, _)| key.as_ref().is_none_or(|key| ck.implements(p, key)))
                    .any(|(_, m)| m.caps().get(k) == Some(&Capability::Consume))
            }
        }

        impl BodyVisit<'_> for Captures<'_, '_> {
            fn stmt(&mut self, s: &Stmt, locals: &QuickSet<String>) {
                match s {
                    Stmt::Assign { name, line, .. } if self.is_capture(name, locals) => {
                        self.fail(rule!(LambdaAssignsCapture, name, line));
                    }
                    Stmt::Store {
                        name,
                        base,
                        leaf,
                        line,
                        ..
                    } if self.is_capture(name, locals) => {
                        self.fail(match base.first().unwrap_or(leaf) {
                            Step::Field(..) => rule!(LambdaMutatesCapture, name, line),
                            Step::Index(_) | Step::Member(_) => {
                                rule!(LambdaStoresIntoCapture, name, line)
                            }
                        });
                    }
                    Stmt::Drop { name, line, id: _ } if self.is_capture(name, locals) => {
                        self.fail(rule!(LambdaDropsCapture, name, line));
                    }
                    _ => {}
                }
            }

            fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
                if self.err.is_some() {
                    return false;
                }
                match e {
                    Expr::Call {
                        form,
                        given: _,
                        mark: _,
                        name,
                        args,
                        line,
                        type_args: _,
                        id: _,
                    } => {
                        // Each argument is checked before it is walked, so the
                        // first violation in source order is reported.
                        for (k, a) in args.iter().enumerate() {
                            if self.consumes(name, form, args, k) {
                                if let Expr::Var { name: vn, .. } = a {
                                    if self.is_capture(vn, locals) {
                                        self.fail(rule!(LambdaConsumesCapture, name = vn, line));
                                        return false;
                                    }
                                }
                            }
                            body_expr(a, locals, self);
                            if self.err.is_some() {
                                return false;
                            }
                        }
                        false
                    }
                    // Nesting would compound monomorphization.
                    Expr::Lambda { line, .. } => {
                        self.fail(rule!(LambdaNestsLambda, line));
                        false
                    }
                    _ => true,
                }
            }
        }

        let mut v = Captures {
            ck: self,
            outer,
            err: None,
        };
        let mut locals = locals.clone();
        match body {
            LambdaBody::Expr(e) => body_expr(e, &locals, &mut v),
            LambdaBody::Block(b) => body_block(b, &mut locals, &mut v),
        }
        match v.err {
            Some(m) => Err(cerr!(line; m)),
            None => Ok(()),
        }
    }

    /// Checks a `modify` argument: a mutable variable, or a field or an element
    /// of one, of exactly the parameter type. Width subtyping is unsound here: a whole
    /// reassignment written back through a wider record drops its extra
    /// fields. The kernel states exclusivity, by path (`Kernel::exclusive`).
    fn check_modify_arg(
        &self,
        (key, fname): (&str, &str),
        i: usize,
        arg: &Expr,
        aty: &Type,
        pty: &Type,
        scope: &Scope,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let fname = DeclName(fname);
        match crate::parser::place_steps(arg) {
            Some((_, vn, _)) => {
                if self.lookup(scope, vn).is_some_and(|b| !b.mutable) {
                    return Err(cerr!(line, ModifyNotMut, fname, arg = i + 1, vn));
                }
            }
            None => return Err(cerr!(line, ModifyTemporary, fname, arg = i + 1)),
        }
        self.place_given(arg, scope, line)?;
        if self.refinement_over(aty, pty).is_some() {
            return self.check_refined_handoff((key, fname.0), i, aty, pty, line);
        }
        let known = !matches!(aty, Type::Err) && !matches!(pty, Type::Err);
        if known && !crate::types::same(aty, pty, self) {
            return Err(cerr!(line, ModifyExactType, fname, arg = i + 1, pty, aty));
        }
        Ok(())
    }

    /// The rule of `aty` where it is a refinement type whose base is `pty`.
    fn refinement_over(&self, aty: &Type, pty: &Type) -> Option<&Expr> {
        let Type::Named(n) = aty else { return None };
        let d = self.decl(n)?;
        (&d.base == pty).then_some(d.predicate.as_ref()?)
    }

    /// Refuses handing `aty`, a refinement type, to a `modify` parameter of
    /// its base, where a write could break its rule, unless the callee's
    /// result clause states each conjunct of the rule with the parameter for
    /// `value`: then each return proves the rule again. A `consume` argument
    /// is not refused: the caller holds no value of `aty` after the call.
    fn check_refined_handoff(
        &self,
        (key, fname): (&str, &str),
        i: usize,
        aty: &Type,
        pty: &Type,
        line: usize,
    ) -> Result<(), Diagnostic> {
        let Some(rule) = self.refinement_over(aty, pty) else {
            return Ok(());
        };
        let callee = self.resolve_fn(key).map(|id| &self.functions[id.index()]);
        let restated = callee.is_some_and(|f| {
            let (Some(param), Some(clause)) = (written_params(f).nth(i), &f.ret_clause) else {
                return false;
            };
            let stated = crate::laws::conjuncts(clause).collect::<Vec<_>>();
            crate::laws::conjuncts(rule)
                .all(|c| stated.contains(&rename_word(&c, "value", &param.name)))
        });
        if restated {
            return Ok(());
        }
        let fname = DeclName(fname);
        Err(cerr!(line, RefinedHandoff, fname, arg = i + 1, aty, pty))
    }

    /// Solves the parameters in `pairs` that only a bound's fixed type names,
    /// `T` in `C: Iterate<Item = T>`, from what the solution of the bounded
    /// parameter fixes: its one impl, or its one bound, that fits what is
    /// solved so far.
    fn solve_bounds(
        &self,
        bounds: Option<&crate::ast::Bounds>,
        pairs: &[(&TypeParam, String)],
        subst: &mut QuickMap<String, Bound>,
        line: usize,
    ) {
        let fixes = |b: &&crate::ast::Bounds| b.values().flatten().any(|b| !b.fixes.is_empty());
        let Some(bounds) = bounds.filter(fixes) else {
            return;
        };
        let fixing = || {
            (bounds.iter())
                .flat_map(|(tp, bs)| bs.iter().map(move |b| (tp, b)))
                .filter(|(_, b)| !b.fixes.is_empty())
        };
        // One solution may bind the parameter another bound is on.
        for _ in fixing() {
            if pairs.iter().all(|(_, f)| subst.contains_key(f)) {
                return;
            }
            for (tp, b) in fixing() {
                let owner = pairs.iter().find(|(p, _)| p.name == *tp);
                let Some(Bound::Type(t)) = owner.and_then(|(_, f)| subst.get(f)) else {
                    continue;
                };
                let held = match t {
                    Type::Param(p) => self.param_fixes(p, &b.protocol),
                    t => self.impl_fixes(t, &b.protocol),
                };
                let mut fits = held.iter().filter_map(|has| {
                    let mut solved = subst.clone();
                    for (a, want) in &b.fixes {
                        match (crate::types::substitute_arg(want, pairs), has.get(a)?) {
                            (Arg::Type(want), Bound::Type(t)) => {
                                self.unify(&want, t, &mut solved, line).ok()?
                            }
                            (Arg::Const(want), Bound::Const(n)) => match want.as_param() {
                                Some(p) if self.open_const(&want) => {
                                    let held = solved.entry(p.clone());
                                    let held = held.or_insert(Bound::Const(n.clone()));
                                    (*held == Bound::Const(n.clone())).then_some(())?
                                }
                                _ => (want == *n).then_some(())?,
                            },
                            _ => return None,
                        }
                    }
                    Some(solved)
                });
                if let (Some(solved), None) = (fits.next(), fits.next()) {
                    *subst = solved;
                }
            }
        }
    }

    /// Matches a parameter type against an argument type, binding type
    /// parameters in `subst`.
    fn unify(
        &self,
        pty: &Type,
        aty: &Type,
        subst: &mut QuickMap<String, Bound>,
        line: usize,
    ) -> Result<(), Diagnostic> {
        self.unify_at(pty, aty, true, subst, line)
    }

    /// [`Self::unify`] at the top of a value (`top`) or below it, where a
    /// record matches only an [`crate::types::interchangeable`] one.
    fn unify_at(
        &self,
        pty: &Type,
        aty: &Type,
        top: bool,
        subst: &mut QuickMap<String, Bound>,
        line: usize,
    ) -> Result<(), Diagnostic> {
        // The sentence names what the arguments before this one solved.
        let expected = |subst: &QuickMap<String, Bound>| {
            cerr!(
                line,
                Expected,
                pty = crate::types::substitute(pty, subst),
                aty
            )
        };
        let fits = |from: &Type, to: &Type| match top {
            true => self.assignable(from, to),
            false => crate::types::interchangeable(from, to, self),
        };
        // `Err` and `Never` unify with anything: `f(panic(".."))` places no
        // demand on `T`, and `T = Never` would fit no value.
        if matches!(pty, Type::Err) || matches!(aty, Type::Err) || matches!(aty, Type::Never) {
            return Ok(());
        }
        match pty {
            // `[]` typed against `Array<T>` says nothing of `T`: another argument
            // or the expected type solves it.
            Type::Param(_) if aty == pty => Ok(()),
            Type::Param(t) => match subst.get(t.as_str()) {
                Some(Bound::Type(bound)) if fits(aty, bound) => Ok(()),
                Some(bound) => {
                    let t = crate::ast::written_param(t);
                    Err(cerr!(line, ParamConflict, t, bound, aty))
                }
                None => {
                    subst.insert(t.to_string(), Bound::Type(aty.clone()));
                    Ok(())
                }
            },
            // A record or a smaller union binds a union's parameters by the
            // cases it has.
            _ if crate::types::decl_name(pty) != crate::types::decl_name(aty)
                && type_mentions_param(pty)
                && self.by_name(pty, aty) =>
            {
                use crate::types::{cases, decl_name};
                let given = cases(aty, self);
                let given = given.as_deref().unwrap_or(std::slice::from_ref(aty));
                let wanted = cases(pty, self).unwrap_or_default();
                for g in given {
                    match wanted.iter().find(|w| decl_name(w) == decl_name(g)) {
                        Some(w) if top => self.unify_at(w, g, false, subst, line)?,
                        _ => return Err(expected(subst)),
                    }
                }
                Ok(())
            }
            _ if crate::types::option_payload(pty).is_some() => {
                let inner = crate::types::option_payload(pty).expect("an Option payload");
                match crate::types::option_payload(aty) {
                    Some(a) => self.unify_at(inner, a, false, subst, line),
                    None => Err(cerr!(line, ExpectedOption, aty)),
                }
            }
            _ if crate::types::result_payloads(pty).is_some() => {
                let (pt, pe) = crate::types::result_payloads(pty).expect("Result payloads");
                match crate::types::result_payloads(aty) {
                    Some((at, ae)) => {
                        self.unify_at(pt, at, false, subst, line)?;
                        self.unify_at(pe, ae, false, subst, line)
                    }
                    None => Err(cerr!(line, ExpectedResult, aty)),
                }
            }
            // `Elem<O>` binds nothing, because a call writes its order: it is
            // the order's element once `O` is solved, and else matches `Elem`
            // of the caller's own order parameter.
            Type::Elem(o) => match (&**o, aty) {
                (Type::Param(p), _)
                    if matches!(subst.get(p.as_str()), Some(Bound::Type(Type::Order(_)))) =>
                {
                    let Some(Bound::Type(Type::Order(ord))) = subst.get(p.as_str()) else {
                        unreachable!("matched above")
                    };
                    let elem = ord.elem().clone();
                    self.unify_at(&elem, aty, top, subst, line)
                }
                (_, Type::Elem(a)) => self.unify_at(o, a, false, subst, line),
                _ => Err(cerr!(line, ArgExpected, pty, aty)),
            },
            // A callee's constructor parameter binds the constructor the
            // argument's type applies, its hole where the head's impls write
            // one, and its argument binds through the hole.
            Type::App(Head::Param(f), pargs) if !self.is_ctor(f) => {
                let tp = crate::ast::written_param(f);
                let Some((ctor, hole)) = self.ctor_of(aty, f) else {
                    return Err(cerr!(line, CtorNoHead, ty = aty, tp));
                };
                match subst.get(f.as_str()) {
                    Some(Bound::Ctor(c)) if *c == ctor => {}
                    Some(bound) => return Err(cerr!(line, ParamConflict, t = tp, bound, aty)),
                    None => _ = subst.insert(f.to_string(), Bound::Ctor(ctor)),
                }
                match (pargs.as_slice(), hole) {
                    ([Arg::Type(p)], Arg::Type(a)) => self.unify_at(p, &a, false, subst, line),
                    _ => Err(cerr!(line, CtorArity, tp)),
                }
            }
            // `Int64` is an `Int<N>` whose `N` is 64.
            _ if let Some(signed) = pty.open_int() => {
                let given = self.base(aty).int_size().filter(|(s, _)| *s == signed);
                let (Some((_, want)), Some((_, got))) = (pty.int_size(), given) else {
                    return Err(expected(subst));
                };
                let open =
                    (want.as_param()).filter(|p| self.open_const(&want) && !subst.contains_key(*p));
                if let Some(p) = open {
                    subst.insert(p.clone(), Bound::Const(got));
                    return Ok(());
                }
                match crate::types::substitute(pty, subst) {
                    t if t.int_size().is_some_and(|(_, n)| n == got) => Ok(()),
                    _ => Err(expected(subst)),
                }
            }
            // A const parameter binds from the argument's constant; two
            // constants must be equal.
            Type::App(pn, pargs) if !pargs.is_empty() => {
                let resolved;
                let shape = match pn {
                    Head::Intrinsic(_) => {
                        resolved = crate::types::resolved(aty, self);
                        &*resolved
                    }
                    _ => aty,
                };
                match shape {
                    Type::App(an, aargs) if pn == an && pargs.len() == aargs.len() => {
                        for (p, a) in pargs.iter().zip(aargs) {
                            match (p, a) {
                                (Arg::Type(p), Arg::Type(a)) => {
                                    self.unify_at(p, a, false, subst, line)?
                                }
                                (Arg::Const(p), a)
                                    if !matches!(a, Arg::Type(_))
                                        && p.as_param().is_some()
                                        && self.open_const(p) =>
                                {
                                    let Some(n) = p.as_param() else { continue };
                                    match subst.get(n) {
                                        Some(b) if *b == Bound::from(a.clone()) => {}
                                        Some(b) => {
                                            let t = crate::ast::written_param(n);
                                            return Err(cerr!(
                                                line,
                                                ParamConflict,
                                                t,
                                                bound = b,
                                                aty = a
                                            ));
                                        }
                                        None => {
                                            subst.insert(n.clone(), a.clone().into());
                                        }
                                    }
                                }
                                // Arithmetic is checked once its parameters
                                // are solved; it solves none itself.
                                (Arg::Const(p), Arg::Const(a)) if p != a && !p.is_plain() => {
                                    let want =
                                        crate::types::substitute_arg(&Arg::Const(p.clone()), subst);
                                    match want {
                                        Arg::Const(w) if self.open_const(&w) || w == *a => {}
                                        want => {
                                            return Err(cerr!(line, ConstUnequal, want, got = a))
                                        }
                                    }
                                }
                                (p, a) if p == a => {}
                                _ => return Err(expected(subst)),
                            }
                        }
                        Ok(())
                    }
                    _ => Err(expected(subst)),
                }
            }
            // A generic function type binds through the value's signature. Two
            // concrete function types keep the assignability rule below.
            Type::Fn(pps, pr) if type_mentions_param(pty) => {
                match crate::types::resolve(aty, self) {
                    Type::Fn(aps, ar) if aps.len() == pps.len() => {
                        for (p, a) in pps.iter().zip(&aps) {
                            self.unify_at(p, a, false, subst, line)?;
                        }
                        self.unify_at(pr, &ar, false, subst, line)
                    }
                    _ => Err(expected(subst)),
                }
            }
            // A record's parameters bind by the fields of the argument's shape,
            // under a name of its own or none.
            Type::Record(pfs) if type_mentions_param(pty) => {
                let Some(afs) = crate::types::record_fields(aty, self) else {
                    return Err(cerr!(line, ArgExpected, pty, aty));
                };
                if !(top && !positional(&afs) || afs.len() == pfs.len()) {
                    return Err(cerr!(line, ArgExpected, pty, aty));
                }
                for p in pfs {
                    let Some(a) = afs.iter().find(|a| a.name == p.name) else {
                        return Err(cerr!(line, ArgExpected, pty, aty));
                    };
                    self.unify_at(&p.ty, &a.ty, false, subst, line)?;
                }
                Ok(())
            }
            // `lazy T` takes what `fn() -> T` takes (`types::assignable`), so a
            // generic one binds as that. Any other argument keeps the rule below.
            Type::Lazy(_)
                if type_mentions_param(pty)
                    && matches!(&*crate::types::resolved(aty, self),
                        Type::Fn(ps, _) if ps.is_empty()
                    ) =>
            {
                self.unify_at(&crate::types::resolve(pty, self), aty, top, subst, line)
            }
            _ => {
                let ok = match top {
                    true => self.coercible(aty, pty),
                    false => fits(aty, pty),
                };
                if !ok {
                    Err(cerr!(line, ArgExpected, pty, aty))
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The constructor a value of `ty` carries with one argument left open,
    /// and that argument, as the constructor parameter `f` takes it: the hole
    /// the impl of its head for a bound of `f` writes, or its last argument
    /// where none does, so the bound refuses it. `None` for a type with no
    /// head ([`crate::types::head_of`]).
    fn ctor_of(&self, ty: &Type, f: &str) -> Option<(Ctor, Arg)> {
        let (head, args) = crate::types::head_of(ty, self)?;
        let last = args.len().checked_sub(1)?;
        let bare = Type::App(head.clone(), Args::NONE);
        let key = crate::types::type_key(&bare);
        let bounds = self.ctor_bounds.borrow();
        let bound = |p: &str| bounds.get(f).is_some_and(|bs| bs.iter().any(|b| b == p));
        let impls = key.iter().flat_map(|k| self.impls.of_key(k));
        let hole = (impls.filter(|i| bound(&i.protocol)))
            .filter_map(|i| Ctor::of_head(&i.ty))
            .map(|c| c.hole())
            .next();
        Some(Ctor::split(head, args, hole.unwrap_or(last)))
    }

    /// Checks `TypeName(arg)`. A constant `arg` is validated now; any other
    /// is checked at run time. Arity and base type are the typed judgment's
    /// refusals.
    fn check_construction(
        &self,
        decl: &TypeDecl,
        args: &[Expr],
        line: usize,
        scope: &Scope,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        if args.len() != 1 {
            return self.judged();
        }
        let aty = self.expr(&args[0], scope, Some(&decl.base), fn_ret)?;
        if !self.assignable(&aty, &decl.base) {
            return self.judged();
        }
        if let Some((false, Some(_))) = crate::validate::constant_verdict(&args[0], decl) {
            return Err(self.broken_rule(&args[0], decl, line));
        }
        Ok(Type::Named(decl.name.clone().into()))
    }

    /// The locals in `scope` the invariant `e` of the `while` on `line` names,
    /// with their types. A name the loop's `body` binds is refused: it names no
    /// value at the head.
    fn invariant_names(
        &self,
        e: &Expr,
        body: &Block,
        scope: &Scope,
        line: usize,
    ) -> Result<Vec<(String, Type)>, Diagnostic> {
        let mut bound = crate::hash::QuickSet::default();
        crate::ast::each_binding(body, &mut |n| _ = bound.insert(n.to_string()));
        let mut unbound = None;
        crate::ast::each_expr_in(e, &mut |x| {
            if let Expr::Var { name, .. } = x {
                let local = scope.iter().any(|f| f.get(name).is_some());
                if !local && bound.contains(name) {
                    unbound.get_or_insert_with(|| name.clone());
                }
            }
            true
        });
        match unbound {
            Some(name) => Err(cerr!(line, InvariantBinds, line, name)),
            None => {
                let mut names = Self::local_names(e, scope);
                for p in crate::core::check::olds_in(e) {
                    let f = self.declared(&self.frame.borrow().name);
                    let param = f.and_then(|f| f.params.iter().find(|q| q.name == p));
                    if let Some(q) = param.filter(|q| q.capability == Capability::Modify) {
                        names.push((crate::core::check::old_name(&p), q.ty.clone()));
                    }
                }
                Ok(names)
            }
        }
    }

    /// The local names in `scope` that `e` reads, each once, in the order
    /// `e` first reads them, with their types: what a `let` clause or an
    /// invariant may name besides `value`.
    fn local_names(e: &Expr, scope: &Scope) -> Vec<(String, Type)> {
        let mut names: Vec<(String, Type)> = Vec::new();
        crate::ast::each_expr_in(e, &mut |x| {
            if let Expr::Var { name, .. } = x {
                let local = scope.iter().rev().find_map(|f| f.get(name));
                if let Some(b) = local.filter(|_| names.iter().all(|(n, _)| n != name)) {
                    names.push((name.clone(), b.ty.clone()));
                }
            }
            true
        });
        names
    }

    /// The innermost frame's binding of `name`, else module state when the
    /// scope is open.
    fn lookup(&self, scope: &Scope, name: &str) -> Option<Binding> {
        for frame in scope.iter().rev() {
            if let Some(b) = frame.get(name) {
                return Some(b.clone());
            }
        }
        // A const parameter shadows module state of its name.
        if scope.globals && self.const_kind(name).is_none() {
            return self.resolve_global(name);
        }
        None
    }

    /// Starts on `body`: the reader of every lookup until the next call, when the
    /// check records read rows ([`Cx::record_reads`]). Its fresh names count from
    /// 0, so its record is the same whatever bodies this checker typed before.
    fn reading(&self, body: SourceBody) {
        self.fresh.set(0);
        self.ctor_bounds.borrow_mut().clear();
        self.reader.set(self.record_reads.then_some(body));
    }

    /// Records that the body being checked read `hit` under `name`, or
    /// missed it in this module ([`Key`]).
    fn read<T>(&self, name: &str, hit: Option<(DeclId, T)>) -> Option<T> {
        if let Some(f) = self.reader.get() {
            let key = match &hit {
                Some((d, _)) => Key::Decl(*d),
                None => Key::Miss(
                    ScopeId {
                        module: self.frame.borrow().here.clone(),
                    },
                    name.to_string(),
                ),
            };
            self.acc.borrow_mut().reads.push((f, key));
        }
        hit.map(|(_, t)| t)
    }

    /// The function declared as `name`.
    fn resolve_fn(&self, name: &str) -> Option<DeclId> {
        let hit = self.fn_decls.get(name).map(|d| (*d, *d));
        self.read(name, hit)
    }

    /// The module state named `name`, once its initializer is checked.
    fn resolve_global(&self, name: &str) -> Option<Binding> {
        let hit = self.globals.borrow().get(name).cloned();
        self.read(name, hit)
    }

    /// The parameter types and result of the function named `name`.
    fn sig(&self, name: &str) -> Option<(&'a [Type], &'a Type)> {
        let sigs = self.sigs;
        self.resolve_fn(name).map(|d| sigs.get(d.index()))
    }

    /// The parameter capabilities of the function named `name`.
    fn caps(&self, name: &str) -> Option<Vec<Capability>> {
        let f = &self.functions[self.resolve_fn(name)?.index()];
        Some(written_params(f).map(|p| p.capability).collect())
    }

    /// The type parameters of the generic function named `name`.
    fn type_params(&self, name: &str) -> Option<&'a Vec<TypeParam>> {
        let f = &self.functions[self.resolve_fn(name)?.index()];
        Some(&f.type_params).filter(|ps| !ps.is_empty())
    }

    /// The element type of the array a `pop`, `swapRemove` or `replace`
    /// receiver names; `op` is the spelling a diagnostic quotes.
    ///
    /// The receiver is a variable, or a field or element of one, in any
    /// position. An unknown or non-`mut` root is the typed judgment's refusal
    /// (`typed::stores`), typed `Err` before its type is read because a
    /// literal bound without `mut` is a fixed-size array. A shrinking call on
    /// a receiver that is no growable array is `Builder::shrink_of`'s refusal.
    fn mut_array_receiver(
        &self,
        recv: &Expr,
        scope: &Scope,
        line: usize,
        op: &str,
        fn_ret: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let Some((_, root, _)) = crate::parser::place_steps(recv) else {
            return Err(cerr!(line, ArrayOpReceiver, op));
        };
        self.place_given(recv, scope, line)?;
        let Some(b) = self.lookup(scope, root).filter(|b| b.mutable) else {
            return self.judged();
        };
        let ty = match recv {
            Expr::Var { .. } => b.ty,
            _ => self.expr(recv, scope, None, fn_ret)?,
        };
        match self.base(&ty) {
            Type::Err => Ok(Type::Err),
            t => match t.elem() {
                Some(e) => Ok(e.clone()),
                None => self.judged(),
            },
        }
    }
}

/// The `where` of each rule with its name, a space before each, as a hover shows them.
pub fn rules_summary(rules: &Rules) -> String {
    let mut out = String::new();
    for rule in rules.each() {
        out.push_str(" where ");
        out.extend(rule.name.iter().flat_map(|n| [*n, ": "]));
        out.push_str(&pred_summary(rule.holds));
    }
    out
}

/// A one-line rendering of a predicate for diagnostics.
pub fn pred_summary(expr: &Expr) -> String {
    match expr {
        Expr::Int(n, _) => n.to_string(),
        Expr::Byte(b, _) => b.to_string(),
        Expr::Float(x, _) => x.to_string(),
        Expr::Bool(b, _) => b.to_string(),
        Expr::Str(s, _) => format!("{s:?}"),
        Expr::Forall { var, ty, body, .. } => format!("forall {var}: {ty}, {}", pred_summary(body)),
        Expr::Bounded {
            any,
            var,
            lo,
            hi,
            body,
            ..
        } => format!(
            "{}({var} in {}..{}, {})",
            if *any { "any" } else { "all" },
            pred_summary(lo),
            pred_summary(hi),
            pred_summary(body)
        ),
        Expr::Var { name, .. } => name.clone(),
        Expr::Unary { op, expr, .. } => {
            let s = pred_summary(expr);
            match op {
                UnOp::Neg => format!("-{s}"),
                UnOp::Not => format!("!{s}"),
                UnOp::BitNot => format!("~{s}"),
            }
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let o = crate::parser::binop_text(*op);
            format!("{} {o} {}", pred_summary(lhs), pred_summary(rhs))
        }
        Expr::Call { name, args, .. } if name == crate::project::AT && args.len() == 2 => {
            format!("{}[{}]", pred_summary(&args[0]), pred_summary(&args[1]))
        }
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } if !type_args.is_empty() => {
            let tys: Vec<String> = type_args.iter().map(|t| t.to_string()).collect();
            let args: Vec<String> = args.iter().map(pred_summary).collect();
            format!("{name}<{}>({})", tys.join(", "), args.join(", "))
        }
        Expr::Call { name, .. } => format!("{}(..)", crate::core::check::written(name)),
        Expr::Match { .. } => "match { .. }".to_string(),
        Expr::IfExpr { .. } => "if .. { .. } else { .. }".to_string(),
        Expr::Try { expr, .. } => format!("{}?", pred_summary(expr)),
        Expr::StructLit { name, .. } => format!("{name} {{ .. }}"),
        Expr::Field { expr, field, .. } => format!("{}.{field}", pred_summary(expr)),
        Expr::TryConstruct { name, .. } => format!("{name}?(..)"),
        Expr::ArrayLit { .. } => "[..]".to_string(),
        Expr::MapLit { .. } => "[..:..]".to_string(),
        Expr::Consume { place, .. } => format!("consume {}", pred_summary(place)),
        Expr::Lambda { params, .. } => format!(
            "|{}| ..",
            params
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Whether `ty` names the declaration `name`, without allocating.
fn mentions_named(ty: &Type, name: &str) -> bool {
    let mut found = false;
    walk_type(ty, &mut |t| {
        found |= matches!(t, Type::Named(n) if n == name)
    });
    found
}

/// Whether `ty` names a type parameter `is` accepts, without allocating.
fn mentions_param(ty: &Type, is: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk_type(ty, &mut |t| {
        if matches!(t, Type::Param(n) if is(n)) {
            found = true;
        }
    });
    found
}

/// Whether `b` mentions a parameter that a call or a literal around it renamed
/// apart ([`Checker::rename_apart`]) and has not solved.
fn still_open(b: &Bound) -> bool {
    match b {
        Bound::Type(t) => type_still_open(t),
        Bound::Const(n) => {
            let mut found = false;
            n.each_param(&mut |p| found |= p.contains('\''));
            found
        }
        _ => false,
    }
}

/// [`still_open`] of a type.
fn type_still_open(t: &Type) -> bool {
    let mut found = false;
    crate::types::each_param(t, &mut |p| found |= p.contains('\''));
    found
}

/// The value an integer literal `n` was written as. The lexer wraps u64-range
/// literals into the i64 bit pattern, so a negative `n` is a literal above
/// `i64::MAX`, and its unsigned reading is what was written.
pub fn literal_value(n: i64) -> i128 {
    if n < 0 {
        i128::from(n as u64)
    } else {
        i128::from(n)
    }
}

/// Returns the refusal of a `kind` literal whose value `v` falls outside a
/// sized integer type, or `None` when it fits. The one statement of the fit
/// rule.
pub fn misfit(kind: &str, v: i128, bits: u8, signed: bool) -> Option<Rule> {
    (!int_value_fits(v, bits, signed)).then(|| {
        let (ty, range) = (intn_name(bits, signed), intn_range(bits, signed));
        rule!(LiteralMisfit, kind, v, ty, range)
    })
}

/// Returns the value an integer literal or its negation denotes (`-5` parses
/// as `Neg(Int(5))`), or `None` for any other expression.
pub fn int_literal_value(e: &Expr) -> Option<i128> {
    match e {
        Expr::Int(n, _) => Some(literal_value(*n)),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => Some(-literal_value(*n)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a literal value (already negated) fits the sized type.
fn int_value_fits(v: i128, bits: u8, signed: bool) -> bool {
    if signed {
        let shift = 128 - u32::from(bits);
        (i128::MIN >> shift..=i128::MAX >> shift).contains(&v)
    } else {
        (0..(1i128 << bits)).contains(&v)
    }
}

/// The type an integer literal takes from a sized sibling operand, or `None`
/// when the sibling is not sized. The value must still fit ([`misfit`]), or
/// `x < 300` on a `UInt8` would compare against 44.
fn adapt_int_literal(lit: &Expr, sibling: &Type) -> Option<Type> {
    if !sibling.is_integral() || *sibling == Type::Int {
        return None;
    }
    int_literal_value(lit)?;
    Some(sibling.clone())
}

/// The type a byte literal (a `UInt8` by default) takes from an integer
/// sibling it fits, or `None` when the operator's own arm answers.
fn adapt_byte_literal(lit: &Expr, sibling: &Type) -> Option<Type> {
    let Expr::Byte(b, _) = lit else {
        return None;
    };
    match sibling {
        _ if *sibling == Type::Int || sibling.open_int().is_some() => Some(sibling.clone()),
        Type::IntN { bits, signed } if int_value_fits(i128::from(*b), *bits, *signed) => {
            Some(sibling.clone())
        }
        _ => None,
    }
}

fn intn_name(bits: u8, signed: bool) -> String {
    format!("{}Int{bits}", if signed { "" } else { "U" })
}

fn intn_range(bits: u8, signed: bool) -> String {
    if signed {
        let shift = 64 - u32::from(bits);
        format!("{}..={}", i64::MIN >> shift, i64::MAX >> shift)
    } else {
        let max: u64 = if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        format!("0..={max}")
    }
}

/// Whether a type may cross an `extern` boundary: a scalar by value, a
/// `String` or an `Array<UInt8>` as `(ptr, len)`. `allow_unit` is for the return position.
fn extern_abi_type_ok(ty: &Type, allow_unit: bool) -> bool {
    ty.is_scalar() || ty.is_bytes() || (allow_unit && *ty == Type::Unit)
}

/// Refuses each call of `effects.lent` whose callee reaches module state that holds heap,
/// where it could keep an element that dies with the region.
fn check_lent<'a>(
    program: &'a Program,
    effects: &'a StoredFnEffects,
    dispatched: impl Iterator<Item = &'a (String, String)>,
    owned: Vec<&'a NodeMap<String>>,
    keeps: impl Fn(&str) -> bool,
    out: &mut Vec<Diagnostic>,
) {
    let fns = by_name(program);
    let mut cx = FenceCx::new(program, &fns, &effects.through, dispatched, owned);
    cx.globals.retain(|g| keeps(g));
    for l in &effects.lent {
        let mut open = vec![Name::from(l.callee.as_str())];
        let mut seen: QuickSet<Name> = open.iter().cloned().collect();
        while let Some(at) = open.pop() {
            // std keeps no element of an array that it is lent.
            let Some(f) = fns.get(at.as_str()) else {
                continue;
            };
            let Some(body) = f.body.written() else {
                continue;
            };
            if touches_globals(&f.params, body, &cx.globals, cx.through) {
                let (name, callee) = (&l.name, DeclName(&l.callee));
                let place = "module state";
                let d = cerr!(l.line, RegionLent, name, callee, place);
                out.push(d.in_file(l.module.clone()));
                break;
            }
            let calls = cx.row(f, body).calls;
            open.extend(calls.into_iter().filter(|c| seen.insert(c.clone())));
        }
    }
}

/// Refuses a `gen fn`, or a function a `where` predicate calls, that reaches,
/// through any call chain, module state or a declaration
/// [`crate::effects::decl_gen_refusal`] refuses, naming the effect and the chain.
/// Every `gen fn` is checked, even one called only at run time, because any
/// may be an import target.
fn check_comptime_purity<'a>(
    program: &'a Program,
    through: &'a NodeSet,
    dispatched: impl Iterator<Item = &'a (String, String)>,
    owned: Vec<&'a NodeMap<String>>,
    out: &mut Vec<Diagnostic>,
) {
    let fn_map = by_name(program);
    let written = |f: &&Function| matches!(f.body, Body::Written(_));
    // A given function's verdict is its module's own load's.
    let gen_fns = (program.functions.iter().filter(|f| f.is_gen))
        .filter(written)
        .map(|g| (g, None));
    let predicated = (program.type_decls.iter()).filter(|t| t.line != 0);
    let fns = &fn_map;
    let callees = predicated.flat_map(|t| {
        let calls = t.predicate.as_deref().and_then(consteval::calls);
        (calls.into_iter().flatten()).filter_map(move |c| match c {
            // Another module's callee is refused by `check_predicate`.
            Expr::Call { name, .. } => (fns.get(name.as_str()).copied())
                .filter(|f| written(f) && f.module == t.module)
                .map(|f| (f, Some(t))),
            _ => None,
        })
    });
    let roots: Vec<(&Function, Option<&TypeDecl>)> = gen_fns.chain(callees).collect();
    if roots.is_empty() {
        return;
    }
    let cx = FenceCx::new(program, &fn_map, through, dispatched, owned);
    // A function's own violation and call edges depend on its body alone, so
    // they are computed once and shared by every root's search.
    let mut facts: QuickMap<String, Fenced> = QuickMap::default();

    for (g, pred) in roots {
        // Breadth-first, so the reported chain is the shortest.
        let mut queue: std::collections::VecDeque<Vec<&str>> =
            std::collections::VecDeque::from([vec![g.name.as_str()]]);
        let mut seen: crate::hash::QuickSet<&str> =
            crate::hash::QuickSet::from_iter([g.name.as_str()]);
        while let Some(path) = queue.pop_front() {
            let cur = *path.last().unwrap();
            let Some(f) = fn_map.get(cur) else { continue };
            if !facts.contains_key(cur) {
                let row = match &f.body {
                    Body::Written(body) => cx.row(f, body),
                    Body::Given(_) => (program.given.fenced(&f.name).cloned())
                        .unwrap_or_else(|| panic!("the given `{}` has no stored row", f.name)),
                };
                facts.insert(cur.to_string(), row);
            }
            let Fenced { impure, calls } = &facts[cur];
            if let Some(reason) = impure.clone() {
                // Each hop is named as a declaration is (`Q.describe`).
                let chain = |tick: &str| {
                    let sep = |i| match i {
                        0 => tick.to_string(),
                        _ => format!("{tick} -> {tick}"),
                    };
                    let hops = path.iter().enumerate();
                    let parts =
                        hops.flat_map(|(i, n)| [Hole::Text(sep(i)), Hole::Decl(n.to_string())]);
                    Hole::Parts(parts.chain([Hole::Text(tick.to_string())]).collect())
                };
                let msg = match pred {
                    Some(t) => {
                        let (name, chain) = (DeclName(&t.name), chain("`"));
                        cerr!(t.line, PredicateImpure, name, chain, reason)
                            .in_file(t.module.clone())
                    }
                    None if path.len() == 1 => {
                        let msg = cerr!(g.line, GenImpure, name = DeclName(&g.name), reason);
                        on_name(msg, g.col).in_file(g.module.clone())
                    }
                    None => {
                        let (name, cur, chain) = (DeclName(&g.name), DeclName(cur), chain(""));
                        let msg = cerr!(g.line, GenImpureVia, name, cur, chain, reason);
                        on_name(msg, g.col).in_file(g.module.clone())
                    }
                };
                out.push(msg);
                break;
            }
            for callee in calls.clone() {
                if let Some(next) = fn_map.get(callee.as_str()) {
                    if seen.insert(next.name.as_str()) {
                        let mut np: Vec<&str> = path.clone();
                        np.push(next.name.as_str());
                        queue.push_back(np);
                    }
                }
            }
        }
    }
}

/// The functions of `program`, by name.
fn by_name(program: &Program) -> QuickMap<&str, &Function> {
    let fns = program.functions.iter();
    fns.map(|f| (f.name.as_str(), f)).collect()
}

/// What the generation fence reads of each function of `program` with a
/// body, by name, from `record`: the row a std module's own load stores for
/// the functions its importers take as given.
pub fn fenced(program: &Program, record: &Recorded) -> QuickMap<String, Fenced> {
    let fns = by_name(program);
    let cx = FenceCx::new(
        program,
        &fns,
        &record.stored.through,
        record.stored.dispatched.iter(),
        vec![&record.owned],
    );
    (program.functions.iter())
        .filter_map(|f| Some((f.name.to_string(), cx.row(f, f.body.written()?))))
        .collect()
}

/// What the generation fence asks of every body: the program's externs and
/// module state, the calls through a function value, and the impls each
/// function's method calls dispatch to.
struct FenceCx<'p, 'm> {
    /// A call to a declared extern is refused by its declaration, so a
    /// function spelled like a host-boundary extern is an ordinary one.
    extern_refusals: QuickMap<&'p str, String>,
    globals: QuickSet<String>,
    through: &'p NodeSet,
    impls_called: QuickMap<&'p str, Vec<Name>>,
    /// The function each dot call of a type's own function reaches
    /// ([`Recorded::owned`]). A check that keeps no record has them in
    /// `impls_called`.
    owned: Vec<&'p NodeMap<String>>,
    fns: &'m QuickMap<&'p str, &'p Function>,
}

impl<'p, 'm> FenceCx<'p, 'm> {
    fn new(
        program: &'p Program,
        fns: &'m QuickMap<&'p str, &'p Function>,
        through: &'p NodeSet,
        dispatched: impl Iterator<Item = &'p (String, String)>,
        owned: Vec<&'p NodeMap<String>>,
    ) -> Self {
        let mut impls_called: QuickMap<&str, Vec<Name>> = QuickMap::default();
        for (from, to) in dispatched {
            impls_called.entry(from).or_default().push(to.into());
        }
        FenceCx {
            extern_refusals: (program.functions.iter().chain(program.intrinsics()))
                .filter_map(|f| {
                    let written = program.spellings.written(&f.name);
                    Some((
                        f.name.as_str(),
                        crate::effects::decl_gen_refusal(f, written)?,
                    ))
                })
                .collect(),
            // A setting is one constant for the whole build, so a generator may read it.
            globals: (program.globals.iter().filter(|g| !g.setting))
                .map(|g| g.name.clone())
                .collect(),
            through,
            impls_called,
            owned,
            fns,
        }
    }

    /// The fence's row of `f`, whose body is `body`. Its calls are sorted, so
    /// the reason and the chain a sentence prints do not hang on hash order.
    fn row(&self, f: &Function, body: &Block) -> Fenced {
        let (calls, owned) = calls(body, self.through, self.fns, &self.owned);
        let mut calls: Vec<Name> = calls.into_iter().collect();
        calls.sort_unstable();
        let impure = match touches_globals(&f.params, body, &self.globals, self.through) {
            true => Some("reads or writes module state".to_string()),
            false => (calls.iter()).find_map(|c| self.extern_refusals.get(c.as_str()).cloned()),
        };
        // A method call edge reaches the impl the check dispatched it to.
        calls.extend(
            self.impls_called
                .get(f.name.as_str())
                .into_iter()
                .flatten()
                .cloned(),
        );
        calls.extend(owned);
        Fenced { impure, calls }
    }
}

/// What the generation fence reads of one function: why its body is impure on
/// its own, and every function it calls, the impls it dispatches to included.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fenced {
    /// The sentence's reason, from the first impure call in `calls` order or a
    /// read or write of module state.
    pub impure: Option<String>,
    pub calls: Vec<Name>,
}

/// One source of a stored function value: a named function or a lambda
/// literal, one defunctionalization variant each, in collection order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StoredSource {
    /// The `fn(P..) -> R` signature, aliases resolved.
    pub sig: Type,
    pub named: Option<String>,
    pub lambda: Option<StoredLambda>,
}

/// A lambda source, by the key its frame is found under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StoredLambda {
    /// The function whose body contains the literal.
    pub defined_in: String,
    pub line: usize,
    pub col: usize,
}

/// Whole-program call facts a call name does not carry: stored function
/// values and dispatched protocol methods.
#[derive(Debug, Clone, Default)]
pub struct StoredFnEffects {
    pub sources: Vec<StoredSource>,
    /// The functions handed to a `fn`-typed parameter at a call site.
    ///
    /// Kept apart from `sources` because an argument carries no
    /// defunctionalization tag; the effect judgment reads both.
    pub arg_sources: Vec<StoredSource>,
    /// Every call node resolved through a binding of `fn` type, parameter
    /// calls included ([`Checker::call`]); [`fn_calls`] leaves them out.
    pub through: NodeSet,
    /// `(function, impl method)` for each protocol method call the check
    /// dispatched: the impl a concrete receiver selects, or every impl of the
    /// protocol for a bounded type parameter. A call names the method, which
    /// two protocols may share.
    pub dispatched: Vec<(String, String)>,
    /// The calls inside a `region` that change an array made there, for [`check_lent`].
    pub lent: Vec<Lent>,
}

/// A call inside a `region` that hands `callee` the array `name`, made there, to change.
#[derive(Debug, Clone)]
pub struct Lent {
    callee: String,
    name: String,
    module: Option<Name>,
    line: usize,
}

impl StoredFnEffects {
    /// Adds `tail`'s facts after `self`'s.
    fn extend(&mut self, tail: StoredFnEffects) {
        self.sources.extend(tail.sources);
        self.arg_sources.extend(tail.arg_sources);
        self.through.extend(tail.through);
        self.dispatched.extend(tail.dispatched);
        self.lent.extend(tail.lent);
    }

    /// Returns every function a `fn`-typed value may be, stored or passed.
    pub fn every_source(&self) -> impl Iterator<Item = &StoredSource> {
        self.sources.iter().chain(self.arg_sources.iter())
    }
}

/// Whether two collected fn signatures could describe the same stored value:
/// structural equality where a `Type::Param` matches anything, because a
/// generic function's signatures are collected before substitution.
pub fn fn_sigs_match(a: &Type, b: &Type) -> bool {
    if param_head(a).is_some() || param_head(b).is_some() {
        return true;
    }
    match (a, b) {
        (Type::Fn(ap, ar), Type::Fn(bp, br)) => {
            ap.len() == bp.len()
                && ap.iter().zip(bp).all(|(x, y)| fn_sigs_match(x, y))
                && fn_sigs_match(ar, br)
        }
        _ if let (Some(x), Some(y)) = (a.array_of(), b.array_of()) => fn_sigs_match(x, y),
        _ if let (Some((x1, x2)), Some((y1, y2))) = (a.map_of(), b.map_of()) => {
            fn_sigs_match(x1, y1) && fn_sigs_match(x2, y2)
        }
        _ if a.stream_of().is_some() && b.stream_of().is_some() => fn_sigs_match(
            a.stream_of().expect("a stream"),
            b.stream_of().expect("a stream"),
        ),
        _ if a.task_of().is_some() && b.task_of().is_some() => {
            fn_sigs_match(a.task_of().expect("a task"), b.task_of().expect("a task"))
        }
        // Option and Result match through their payloads; a declared enum
        // compares equal.
        _ if crate::types::option_payload(a).is_some()
            && crate::types::option_payload(b).is_some() =>
        {
            fn_sigs_match(
                crate::types::option_payload(a).expect("an Option payload"),
                crate::types::option_payload(b).expect("an Option payload"),
            )
        }
        _ if crate::types::result_payloads(a).is_some()
            && crate::types::result_payloads(b).is_some() =>
        {
            let (x1, x2) = crate::types::result_payloads(a).expect("Result payloads");
            let (y1, y2) = crate::types::result_payloads(b).expect("Result payloads");
            fn_sigs_match(x1, y1) && fn_sigs_match(x2, y2)
        }
        _ => a == b,
    }
}

/// Whether `f` reads or writes a global no local of the same name shadows.
/// Conservative: a name shadowed in one scope and global in another counts.
fn touches_globals(
    params: &[Param],
    body: &Block,
    globals: &QuickSet<String>,
    through: &NodeSet,
) -> bool {
    if globals.is_empty() {
        return false;
    }
    let params: QuickSet<String> = params.iter().map(|p| p.name.to_string()).collect();
    global_ref_block(body, globals, through, &params)
}

/// A name a global answers to and no local shadows is a reference, whether
/// read, written, dropped or called.
struct GlobalRef<'a> {
    globals: &'a QuickSet<String>,
    /// The calls of a value of `fn` type ([`StoredFnEffects::through`]).
    through: &'a NodeSet,
    found: bool,
}

impl GlobalRef<'_> {
    fn hit(&mut self, n: &str, locals: &QuickSet<String>) {
        if self.globals.contains(n) && !locals.contains(n) {
            self.found = true;
        }
    }
}

impl BodyVisit<'_> for GlobalRef<'_> {
    fn stmt(&mut self, s: &Stmt, locals: &QuickSet<String>) {
        match s {
            Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } => {
                self.hit(name, locals)
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
        if self.found {
            return false;
        }
        match e {
            Expr::Var { name, .. } => self.hit(name, locals),
            // Calling a fn-typed global reads it. Functions and module state
            // share one namespace, so a declared function never collides. A dot
            // call may mean a member with the name of module state.
            Expr::Call { name, form, .. }
                if *form == CallForm::Plain || self.through.contains(&e.id()) =>
            {
                self.hit(name, locals)
            }
            _ => {}
        }
        !self.found
    }
}

/// Whether a block references a global that no local shadows where it is
/// read. `local` holds the names bound outside the block; the walk adds each
/// binder of the block for the scope it starts.
fn global_ref_block(
    b: &Block,
    globals: &crate::hash::QuickSet<String>,
    through: &NodeSet,
    local: &crate::hash::QuickSet<String>,
) -> bool {
    let mut locals = local.clone();
    let mut v = GlobalRef {
        globals,
        through,
        found: false,
    };
    body_block(b, &mut locals, &mut v);
    v.found
}

/// Holds the first violation of [`init_restrictions`].
struct InitRules<'a> {
    forbidden: &'a QuickSet<String>,
    fn_module: &'a QuickMap<&'a str, &'a Option<Name>>,
    own_module: &'a Option<Name>,
    all_globals: &'a QuickSet<&'a str>,
    ready: &'a QuickSet<String>,
    own_name: &'a str,
    line: usize,
    err: Option<Diagnostic>,
}

impl InitRules<'_> {
    fn fail(&mut self, d: Diagnostic) {
        if self.err.is_none() {
            self.err = Some(d);
        }
    }
}

impl BodyVisit<'_> for InitRules<'_> {
    fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
        if self.err.is_some() {
            return false;
        }
        let (own_name, line) = (DeclName(self.own_name), self.line);
        match e {
            // A binder of the initializer shadows module state and a function
            // of its name.
            Expr::Var { name, .. } | Expr::Call { name, .. } if locals.contains(name) => true,
            Expr::Var { name, .. }
                if self.all_globals.contains(name.as_str()) && !self.ready.contains(name) =>
            {
                if name == self.own_name {
                    self.fail(cerr!(line, GlobalReadsItself, own_name));
                } else {
                    self.fail(cerr!(line, GlobalReadsLater, own_name, name = DeclName(name)));
                }
                false
            }
            Expr::Call { name, .. }
                // Only imported modules are initialized first, so a
                // same-module function is forbidden with the externs.
                if self.forbidden.contains(name)
                    || matches!(self.fn_module.get(name.as_str()), Some(m) if *m == self.own_module) =>
            {
                self.fail(cerr!(line, GlobalCalls, own_name, name));
                false
            }
            // No valid initializer holds a lambda. An expression body is
            // walked so the deeper diagnostic fires; a block body is not.
            Expr::Lambda {
                body: LambdaBody::Block(_),
                ..
            } => false,
            _ => true,
        }
    }
}

/// Returns the first violation of a module-state initializer's rules: it
/// reads no later global and not itself, and calls only builtins,
/// constructors and functions imported from another module, which
/// initialize first.
#[allow(clippy::too_many_arguments)]
fn init_restrictions(
    e: &Expr,
    forbidden: &QuickSet<String>,
    fn_module: &QuickMap<&str, &Option<Name>>,
    own_module: &Option<Name>,
    all_globals: &QuickSet<&str>,
    ready: &QuickSet<String>,
    own_name: &str,
    line: usize,
) -> Result<(), Diagnostic> {
    let mut v = InitRules {
        forbidden,
        fn_module,
        own_module,
        all_globals,
        ready,
        own_name,
        line,
        err: None,
    };
    body_expr(e, &QuickSet::default(), &mut v);
    match v.err {
        Some(d) => Err(d),
        None => Ok(()),
    }
}

// Every reader here that asks one thing of a body, without typing it, is an
// impl of `BodyVisit`.
crate::body_scope_descent!(BodyVisit, body_block, body_stmt, body_expr);

/// Collects the names a call or a `try`-construct reaches, except each call
/// node in `through`, and each dot call of a name `fns` gives a function of no
/// type and no protocol, which it does not reach. A call inside a lambda counts
/// for the enclosing function, its monomorphization site.
struct Calls<'a> {
    named: QuickSet<Name>,
    /// What `owners` says the dot calls reach, each once.
    owned: Vec<Name>,
    through: &'a NodeSet,
    fns: &'a QuickMap<&'a str, &'a Function>,
    owners: &'a [&'a NodeMap<String>],
}

impl Calls<'_> {
    /// `n` as a name, its function's own where one has it.
    fn name(&self, n: &str) -> Name {
        (self.fns.get(n)).map_or_else(|| n.into(), |f| f.name.clone())
    }
}

impl BodyVisit<'_> for Calls<'_> {
    const SCOPED: bool = false;

    fn expr(&mut self, e: &Expr, _: &QuickSet<String>) -> bool {
        match e {
            Expr::Call { .. } if self.through.contains(&e.id()) => {}
            Expr::Call { form, name, .. } => {
                let method = *form == CallForm::Method;
                if method {
                    let to = self.owners.iter().find_map(|o| o.get(&e.id()));
                    let new = to.filter(|t| self.owned.iter().all(|o| o != t.as_str()));
                    self.owned.extend(new.map(|t| self.name(t)));
                }
                let plain = |f: &&Function| !f.is_extern && crate::ast::owner_of(&f.name).is_none();
                if !method || !self.fns.get(name.as_str()).is_some_and(plain) {
                    self.named.insert(self.name(name));
                }
            }
            Expr::TryConstruct { name, .. } => {
                self.named.insert(name.into());
            }
            _ => {}
        }
        true
    }
}

/// The names `b` calls, and what `owners` says its dot calls reach ([`Calls`]).
fn calls(
    b: &Block,
    through: &NodeSet,
    fns: &QuickMap<&str, &Function>,
    owners: &[&NodeMap<String>],
) -> (QuickSet<Name>, Vec<Name>) {
    let mut out = Calls {
        named: QuickSet::default(),
        owned: Vec::new(),
        through,
        fns,
        owners,
    };
    body_block(b, &mut QuickSet::default(), &mut out);
    (out.named, out.owned)
}

/// Every function name called anywhere in `b`, by its name.
pub fn fn_calls(b: &Block) -> QuickSet<Name> {
    calls(b, &NodeSet::default(), &QuickMap::default(), &[]).0
}

/// Collects what a body calls and every name it reads or assigns that is not a
/// local: the functions and module state it reaches.
struct Refs<'a>(&'a mut QuickSet<String>);

impl BodyVisit<'_> for Refs<'_> {
    fn stmt(&mut self, s: &Stmt, locals: &QuickSet<String>) {
        if let Stmt::Assign { name, .. } | Stmt::Store { name, .. } = s {
            if !locals.contains(name) {
                self.0.insert(name.clone());
            }
        }
    }

    fn expr(&mut self, e: &Expr, locals: &QuickSet<String>) -> bool {
        match e {
            Expr::Call { name, .. } | Expr::TryConstruct { name, .. } => {
                self.0.insert(name.clone());
            }
            Expr::Var { name, .. } if !locals.contains(name) => {
                self.0.insert(name.clone());
            }
            _ => {}
        }
        true
    }
}

/// Returns the functions and module state `f` reaches (see [`Refs`]).
pub fn fn_refs(f: &Function) -> QuickSet<String> {
    let mut out = QuickSet::default();
    let mut locals = f.params.iter().map(|p| p.name.to_string()).collect();
    if let Some(b) = f.body.written() {
        body_block(b, &mut locals, &mut Refs(&mut out));
    }
    out
}

/// Returns the functions and module state `e` reaches (see [`Refs`]).
pub fn expr_refs(e: &Expr) -> QuickSet<String> {
    let mut out = QuickSet::default();
    body_expr(e, &QuickSet::default(), &mut Refs(&mut out));
    out
}

/// Whether the rules of the proposition `f`, whose claims `body` holds, are
/// rules of it: it answers `Prop`, no two share a name, and each concludes it.
fn by_rules(f: &Function, rules: &[crate::ast::PropRule], body: &Block) -> Result<(), Diagnostic> {
    let name = DeclName(&f.name);
    if f.ret != Type::PROP {
        let why = format!("it answers `{}`, and only a `Prop` has rules", f.ret);
        return Err(cerr!(f.line; rule!(PropByRules, name, why)));
    }
    for (i, (rule, claim)) in rules.iter().zip(&body.stmts).enumerate() {
        if rules[..i].iter().any(|r| r.name == rule.name) {
            let why = format!("two of its rules are named `{}`", rule.name);
            return Err(cerr!(rule.line; rule!(PropByRules, name, why)));
        }
        let mut end = match claim {
            Stmt::Return { value, .. } => value.as_ref(),
            _ => None,
        };
        while let Some(
            Expr::Forall { body: next, .. }
            | Expr::Binary {
                op: BinOp::Implies,
                rhs: next,
                ..
            },
        ) = end
        {
            end = Some(next);
        }
        if !matches!(end, Some(Expr::Call { name, .. }) if *name == *f.name) {
            let why = format!("its rule `{}` concludes another claim", rule.name);
            return Err(cerr!(rule.line; rule!(PropByRules, name, why)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{lexer::lex, parser::parse};

    fn check_src(s: &str) -> Result<(), String> {
        let program = parse(lex(s).unwrap()).unwrap();
        match check_accum_inner(&program, false, 0, None).0.first() {
            Some(d) => Err(d.render()),
            None => Ok(()),
        }
    }

    #[test]
    fn a_literal_builds_a_type_with_a_from_nat_impl() {
        let nat = "export type Zero = {} export type Succ = { export value: Nat } export type Nat = Zero | Succ\n\n\
                   impl FromNat for Nat {\n    fn fromNat(n: Nat) -> Nat {\n        return Zero\n    }\n}\n\n\
                   impl Add for Nat {\n    fn add(self, other: Nat) -> Nat {\n        return Zero\n    }\n}\n\n";
        let two = format!("{nat}fn two() -> Nat {{\n    return 2\n}}\n");
        assert_eq!(check_src(&two), Ok(()));
        let next = format!("{nat}fn next(n: Nat) -> Nat {{\n    return 1 + n\n}}\n");
        assert_eq!(check_src(&next), Ok(()));
    }

    /// The sink is off until [`record`] turns it on.
    #[test]
    fn recording_keeps_the_type_of_every_node_and_the_type_arguments_of_a_call() {
        let p = parse(
            lex("fn id<T>(x: T) -> T {\n    return x\n}\n\n\
                 fn main() -> Int64 {\n    let n: Int64 = id(1)\n    return n\n}\n")
            .unwrap(),
        )
        .unwrap();

        let r = record(&p);

        let types: Vec<String> = {
            let mut v: Vec<String> = r.node_types.values().map(|t| t.to_string()).collect();
            v.sort();
            v
        };
        assert_eq!(types, vec!["Int64", "Int64", "Int64", "T"], "{types:?}");

        let calls: Vec<&(String, Vec<(String, Bound)>)> = r.node_substs.values().collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "id");
        let [(p, t)] = &calls[0].1[..] else {
            panic!("one solved argument: {:?}", calls[0].1)
        };
        assert_eq!(
            (crate::ast::written_param(p), t),
            ("T", &Bound::Type(Type::Int))
        );
    }

    /// Each width or shape coercion is one edge, and an exact type none.
    #[test]
    fn recording_keeps_each_record_coercion_as_an_edge() {
        let src = "type Big = { n: Int64, m: Int64 }
                   type Small = { n: Int64 }
                   type Twin = { n: Int64 }
                   fn f(s: Small) -> Int64 {
    return s.n
}
                   fn main() -> Int64 {
    let b = Big { n: 1, m: 2 }
                       let t: Array<Twin> = [Small { n: 3 }]
    return f(b) + t[0].n
}
";
        let r = record(&parse(lex(src).unwrap()).unwrap());
        let edges: Vec<(&str, &str)> = (r.coercions.iter())
            .flat_map(|(a, bs)| bs.iter().map(move |b| (a.as_str(), b.as_str())))
            .collect();
        assert_eq!(edges, [("Big", "Small"), ("Small", "Twin")]);
    }

    /// A container with an optional projection.
    const OPT: &str = "type Row = {{ n: Int64 }}\n\
                       type B = {{ rows: Array<Row> }}\n\
                       impl Index for B {{\n\
                           fn tryAt(read self, i: Int64) -> read Option<Row> {{\n\
                               if i < 0 || i >= self.rows.length {{\n\
                                   return None\n\
                               }}\n\
                               return Some(self.rows[i])\n\
                           }}\n\
                           fn at(read self, i: Int64) -> read Row {{\n\
                               return self.rows[i]\n\
                           }}\n\
                       }}\n";

    #[test]
    fn an_optional_projection_is_read_where_it_is_tested() {
        let head = format!(
            "{}fn main() -> Int64 {{\n    let b = B {{ rows: [] }}\n",
            OPT.replace("{{", "{").replace("}}", "}")
        );
        assert!(check_src(&format!(
            "{head}    if let Some(r) = b.tryAt(0) {{ return r.n }}\n    return 0\n}}"
        ))
        .is_ok());
        let e = check_src(&format!("{head}    let o = b.tryAt(0)\n    return 0\n}}")).unwrap_err();
        assert!(e.contains("read where it is tested"), "{e}");
        // The miss has no place to bind, so only `Some` tests it.
        let e = check_src(&format!(
            "{head}    if let None = b.tryAt(0) {{ return 1 }}\n    return 0\n}}"
        ))
        .unwrap_err();
        assert!(e.contains("tested for its hit"), "{e}");
    }

    /// Five expressions take their type from the annotation, which may be an
    /// alias.
    #[test]
    fn an_alias_supplies_a_contextual_literals_type() {
        let decls = "type IntMap = Map<String, Int64> \
                     type Nums = Array<Int64> \
                     type Age = Int64 where value >= 18 \
                     type MaybeAge = Option<Age> ";
        let ok = |body: &str| {
            let src = format!("{decls} fn main() -> Int64 {{ {body} return 0 }}");
            check_src(&src).map_err(|e| format!("{body}: {e}")).unwrap();
        };
        ok("let m: IntMap = [:]");
        ok("let a: Nums = []");
        // A filled array literal takes the alias, not a fixed `Array<Int64, 3>`.
        ok("let a: Nums = [1, 2, 3]");
        ok("let m: IntMap = [\"a\": 1]");
        ok("let m: MaybeAge = None");
        ok("let m: MaybeAge = Some(21)");
        // The payload's refinement travels with the alias: this is a predicate
        // failure naming `Age`, not "expected MaybeAge, found Option<Int64>".
        let e = check_src(&format!(
            "{decls} fn main() -> Int64 {{ let m: MaybeAge = Some(3) return 0 }}"
        ))
        .unwrap_err();
        assert!(e.contains("`Age`"), "{e}");
    }

    /// A file with exports is a library and needs no `main`; a file with
    /// neither is refused.
    #[test]
    fn library_modules_do_not_need_main() {
        assert!(check_src("export fn double(x: Int64) -> Int64 { return x * 2 }").is_ok());
        assert!(check_src("export type Age = Int64 where value >= 18").is_ok());
        let e = check_src("fn helper(x: Int64) -> Int64 { return x }").unwrap_err();
        assert!(e.contains("no `main` function found"), "{e}");
    }

    // The clock and the entropy seed are host effects; the seeded PRNG is
    // arithmetic and usable anywhere, generators included.

    #[test]
    fn extern_with_body_is_a_parse_error() {
        let toks =
            lex("extern fn f() -> Int64 { return 1; } fn main() -> Int64 { return 0; }").unwrap();
        let e = parse(toks).unwrap_err();
        assert!(
            e.message.contains("an `extern fn` has no body"),
            "{}",
            e.message
        );
    }

    #[test]
    fn export_extern_without_a_body_is_a_parse_error() {
        // An exported extern needs a body; a body-less form is an import.
        let toks = lex("export extern fn f() -> Int64 fn main() -> Int64 { return 0 }").unwrap();
        let e = parse(toks).unwrap_err();
        assert!(
            e.message.contains("an exported extern needs a body"),
            "{}",
            e.message
        );
    }

    #[test]
    fn export_extern_with_body_checks_and_enforces_the_abi_domain() {
        let src = "export extern fn vyrnAdd(a: Int64, b: Int64) -> Int64 { return a + b } \
                   export extern fn greet(name: String) -> String { return name } \
                   fn main() -> Int64 { return vyrnAdd(1, 2) }";
        assert!(check_src(src).is_ok(), "{:?}", check_src(src));

        // The signature obeys the import's ABI domain.
        let e = check_src(
            "export extern fn bad(xs: Array<Int64>) -> Int64 { return 0 } \
             fn main() -> Int64 { return 0 }",
        )
        .unwrap_err();
        assert!(e.contains("cannot cross the JS boundary"), "{e}");
    }

    #[test]
    fn export_extern_body_is_checked_like_any_fn() {
        let e = check_src(
            "export extern fn f(a: Int64) -> Int64 { return a + \"x\" } \
             fn main() -> Int64 { return 0 }",
        )
        .unwrap_err();
        assert!(
            !e.is_empty(),
            "a type error in the body must be reported: {e}"
        );
    }

    #[test]
    fn pop_yields_option_swapremove_yields_element() {
        // `pop()` is `Option<T>` (must be unwrapped); `swapRemove` is `T`.
        let src = "fn main() -> Int64 { let mut a: Array<Int64> = [1, 2, 3]; \
                   let g: Int64 = a.swapRemove(0); \
                   let p: Int64 = match a.pop() { Some(x) => x, None => 0 }; \
                   return g + p; }";
        assert!(check_src(src).is_ok());
    }

    #[test]
    fn free_pop_is_not_callable() {
        // `pop`/`swapRemove` are method-only; a free `pop(a)` is not a builtin.
        let e = check_src(
            "fn main() -> Int64 { let mut a: Array<Int64> = [1]; let p = pop(a); return 0; }",
        )
        .unwrap_err();
        assert!(e.contains("pop"), "{e}");
    }

    #[test]
    fn a_union_spelled_with_a_sums_cases_is_refused() {
        for src in [
            "type None = {} type Some = { value: Int64 } type Maybe = None | Some\n",
            "type Err = { value: String } type Ok = { value: Int64 } type Outcome = Err | Ok\n",
        ] {
            let err = check_src(src).expect_err(src);
            assert!(err.contains("cannot redefine built-in type"), "{err}");
        }
    }

    /// Inference may produce an `Option<Option<..>>`: `T` solves to
    /// `Option<Int64>` here. `examples/nestedsum.vyrn` runs the shape.
    #[test]
    fn accepts_nested_option_via_generic_inference() {
        let src = "fn wrap<T>(x: T) -> Option<T> { return Some(x) } \
                   fn main() -> Int64 { \
                       let o = wrap(Some(1)) \
                       return 0 }";
        assert!(check_src(src).is_ok());
    }

    #[test]
    fn accepts_generic_function() {
        let src = "fn id<T>(x: T) -> T { return x; } \
                   fn main() -> Int64 { print(id(\"hi\")); return id(5); }";
        assert!(check_src(src).is_ok());
    }

    /// A worker types several bodies with one checker, and which ones is up to the
    /// scheduler.
    #[test]
    fn a_refusal_does_not_depend_on_the_bodies_before_it() {
        let refused = "type G<T> = { width: fn(T) -> Int64 } \
                       fn w(s: String) -> Int64 { return 1 } \
                       fn main() -> Int64 { let g = G { width: w } return 0 }";
        // The heaviest body is the first.
        let before = "fn id<T>(x: T) -> T { return x } \
                      fn sum() -> Int64 { return id(1) + id(2) + id(3) + id(4) + id(5) } ";
        let rule = |src: &str| {
            let program = parse(lex(src).unwrap()).unwrap();
            let all = check_accum_inner(&program, false, 0, None).0;
            format!("{:?}", all.first().map(|d| &d.rule))
        };
        assert_eq!(rule(refused), rule(&format!("{before}{refused}")));
    }

    #[test]
    fn generic_calls_generic() {
        let src = "fn id<T>(x: T) -> T { return x; } \
                   fn wrap<U>(x: U) -> U { return id(x); } \
                   fn main() -> Int64 { return wrap(7); }";
        assert!(check_src(src).is_ok());
    }

    #[test]
    fn constrained_generic_operators() {
        let src = "fn max<T: Ord>(a: T, b: T) -> T { if a > b { return a; } return b; } \
                   fn main() -> Int64 { return max(3, 9); }";
        assert!(check_src(src).is_ok());
    }

    #[test]
    fn accepts_generic_record() {
        let src = "type Box<T> = { value: T }; \
                   fn open<T>(b: Box<T>) -> T { return b.value; } \
                   fn main() -> Int64 { let n = Box { value: 41 }; return open(n); }";
        assert!(check_src(src).is_ok());
    }

    #[test]
    fn a_string_alias_assigns_both_ways() {
        let ok = "type UserId = String; \
                  fn show(id: UserId) -> String { print(id); return id; } \
                  fn main() -> Int64 { let s: String = show(\"a\"); print(s); return 0; }";
        assert!(check_src(ok).is_ok());
    }

    #[test]
    fn to_string_renders_scalar_receivers() {
        // `x.toString()` on Int64, a sized int, Float64, Bool, and String.
        let src = "fn main() -> Int64 { \
                       let a = (42).toString(); let b: Int8 = 3; let c = b.toString(); \
                       let d = (1.5).toString(); let e = true.toString(); let f = \"hi\".toString(); \
                       return a.byteLength + c.byteLength + d.byteLength + e.byteLength + f.byteLength; }";
        assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    }

    #[test]
    fn byte_literal_defaults_to_uint8_and_coerces() {
        // Default (unconstrained) type is `UInt8`.
        assert!(check_src("fn main() -> Int64 { let b = 'a' return 0 }").is_ok());
        // It coerces to an annotated integer type exactly like `97` does.
        assert!(check_src("fn main() -> Int64 { let x: Int64 = 'a' return x }").is_ok());
        // It compares against a byte from `bytes(..)` (both UInt8).
        assert!(check_src(
            "fn main() -> Int64 { if bytes(\"{\")[0] == '{' { return 1 } return 0 }"
        )
        .is_ok());
    }

    #[test]
    fn global_inferred_and_annotated_types_check() {
        let ok = "let mut hits = 0\n\
                  let banner: String = \"hi\"\n\
                  fn bump() -> Int64 { hits = hits + 1 return hits }\n\
                  fn name() -> String { return banner }\n\
                  fn main() -> Int64 { return bump() }";
        assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    }

    #[test]
    fn fn_types_are_storable() {
        // `fn(..) -> ..` is legal in returns, `let` annotations, record
        // fields, array elements, Option payloads and module state.
        let ret = "fn dbl(n: Int64) -> Int64 { return n * 2 }\n\
             fn pick() -> fn(Int64) -> Int64 { return dbl }\n\
             fn main() -> Int64 { let f = pick()  return f(21) }";
        assert!(check_src(ret).is_ok(), "{:?}", check_src(ret));
        let letb = "fn main() -> Int64 { let g: fn(Int64) -> Int64 = x -> x * 2  return g(3) }";
        assert!(check_src(letb).is_ok(), "{:?}", check_src(letb));
        let rec = "type R = { f: fn(Int64) -> Int64 }\n\
             fn main() -> Int64 { let r = R { f: x -> x + 1 }  let g = r.f  return g(1) }";
        assert!(check_src(rec).is_ok(), "{:?}", check_src(rec));
        let arr = "fn main() -> Int64 {\n\
             let mut xs: Array<fn(Int64) -> Int64> = []\n\
             xs.push(x -> x * 2)\n\
             let f = xs[0]\n\
             return f(4) }";
        assert!(check_src(arr).is_ok(), "{:?}", check_src(arr));
        let opt = "fn main() -> Int64 {\n\
             let o: Option<fn(Int64) -> Int64> = Some(x -> x - 1)\n\
             return match o { Some(f) => f(1), None => 0 } }";
        assert!(check_src(opt).is_ok(), "{:?}", check_src(opt));
        let state = "type Middleware = fn(Int64) -> Int64\n\
             let mut chain: Array<Middleware> = []\n\
             fn add() { chain.push(x -> x + 1) }\n\
             fn main() -> Int64 { add()  let m = chain[0]  return m(1) }";
        assert!(check_src(state).is_ok(), "{:?}", check_src(state));
        // Composition: value-to-value flow creates no new source and stays legal.
        let compose = "fn dbl(n: Int64) -> Int64 { return n * 2 }\n\
             fn main() -> Int64 { let g = dbl  let h = g  return h(5) }";
        assert!(check_src(compose).is_ok(), "{:?}", check_src(compose));
    }

    #[test]
    fn a_bounded_arrays_basic_surface_type_checks() {
        let src = "fn main() -> Int64 {\n\
             let mut xs: BoundedArray<Int64, 4> = []\n\
             xs.push(1)\n\
             xs.push(2)\n\
             xs[0] = 9\n\
             let p = match xs.pop() { Some(v) => v, None => 0 }\n\
             let r = xs.swapRemove(0)\n\
             return xs.length + p + r }";
        assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    }

    #[test]
    fn contract_of_types_as_contract_info() {
        let src = "contract Page { let head: String = \"\" }\n\
                   gen fn g(p: String) -> String { let c = contractOf(Page)  return c.name }\n\
                   fn main() -> Int64 { return 0 }";
        assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    }

    /// An impl demands at most the receiver capability its protocol declares:
    /// inside `fn f<T: Bump>(x: T)` no impl is visible, so an impl's `modify
    /// self` against the protocol's `self` would mutate unseen.
    #[test]
    fn an_impl_demands_at_most_the_receiver_capability_its_protocol_declared() {
        let src = |proto: &str, imp: &str| {
            format!(
                "type C = {{ n: Int64 }}\n\
                 protocol Bump {{ fn bump({proto} self) -> Unit }}\n\
                 impl Bump for C {{ fn bump({imp} self) -> Unit {{ self.n = 1 }} }}\n\
                 fn main() -> Int64 {{ let mut c = C {{ n: 0 }} c.bump() return c.n }}"
            )
        };
        assert!(check_src(&src("modify", "modify")).is_ok());
        assert!(check_src(&src("consume", "modify")).is_ok());
        let e = check_src(&src("", "modify")).unwrap_err();
        assert!(e.contains("`impl Bump for C` demands more"), "{e}");
        // A `modify` receiver demands a `mut` binding, as a `modify` parameter
        // does.
        let imm = check_src(
            "type C = { n: Int64 }\n\
             protocol Bump { fn bump(modify self) -> Unit }\n\
             impl Bump for C { fn bump(modify self) -> Unit { self.n = 1 } }\n\
             fn main() -> Int64 { let c = C { n: 0 } c.bump() return c.n }",
        )
        .unwrap_err();
        assert!(imm.contains("declared `mut`"), "{imm}");
    }

    /// The rule admits an impl head's type variables and an associated type.
    /// The second is unprovable here: after parsing, `Output` is the bound
    /// type and `ImplBlock::assoc` keeps only the name.
    #[test]
    fn conformance_admits_generic_impls_and_associated_types() {
        let ok = check_src(
            "protocol Unwrap { type Output  fn valueOr(self, f: Output) -> Output }\n\
             impl<T> Unwrap for Option<T> {\n\
               type Output = T\n\
               fn valueOr(self, f: T) -> T { return match self { Some(v) => v, None => f } } }\n\
             fn main() -> Int64 { let n: Option<Int64> = Some(7)  return n.valueOr(0) }",
        );
        assert!(ok.is_ok(), "{ok:?}");
    }

    /// A generic call passes its parameter type as the argument's expectation,
    /// so `Ok(1)` types from the parameter.
    #[test]
    fn a_generic_call_types_a_literal_from_its_parameter() {
        let src = "fn unwrapOr<T>(r: Result<T, String>, d: T) -> T { \
                   return match r { Ok(v) => v, Err(m) => d } } \
                   fn main() -> Int64 { return unwrapOr(Ok(1), 5) }";
        assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    }

    /// `Option<M>` for `type M = Option<Int64>` is an accepted nesting, the one
    /// spelling where it is invisible until `resolve` runs.
    #[test]
    fn a_transparent_alias_may_name_a_nested_option() {
        let src = "type M = Option<Int64> \
                   fn wrap<T>(x: T) -> Option<T> { return Some(x) } \
                   fn main() -> Int64 { let m: M = None let w = wrap(m) return 0 }";
        assert!(check_src(src).is_ok());
    }

    /// The owned-container walk under `copy` is unbounded (cycle-guarded): an
    /// `impl Owned` type twelve wrappers deep is still refused, because a
    /// structural copy would run its `release` over two owners.
    #[test]
    fn copy_finds_an_owned_container_past_eight_wrappers() {
        let mut decls = String::from(
            "protocol Owned { fn release(self) } \
             type Ring = { buf: Array<Int64> } \
             impl Owned for Ring { fn release(self) { print(1) } } \
             type W0 = { r: Ring }",
        );
        for i in 1..12 {
            decls.push_str(&format!(" type W{i} = {{ w: W{} }}", i - 1));
        }
        let src = format!(
            "{decls} fn f(x: W11) -> Int64 {{ let q = x.copy() return 0 }} \
             fn main() -> Int64 {{ return 0 }}"
        );
        let e = check_src(&src).unwrap_err();
        assert!(e.contains("copies a value of `Ring`"), "{e}");
    }

    /// A top-level fn may share a protocol method's name: `frob(5)` is the
    /// function and `t.frob()` the method.
    #[test]
    fn a_top_level_fn_may_take_a_protocol_methods_name() {
        let src = "type T = { v: Int64 } \
                   protocol P { fn frob(self) -> Int64 } \
                   impl P for T { fn frob(self) -> Int64 { return self.v } } \
                   fn frob(x: Int64) -> Int64 { return x * 2 } \
                   fn main() -> Int64 { let t = T { v: 1 } return frob(5) + t.frob() }";
        assert_eq!(check_src(src).map(|_| ()), Ok(()));
    }

    /// Two distinct recursive records compared by width subtyping answer "not
    /// assignable": the capped field walk does not diverge.
    #[test]
    fn recursive_records_compare_to_a_type_error_not_a_crash() {
        let src = "type NodeA = { v: Int64, next: Option<NodeA> } \
                   type NodeB = { v: Int64, next: Option<NodeB> }";
        let decls = crate::types::decl_map(&parse(lex(src).unwrap()).unwrap());
        let named = |n: &str| Type::Named(n.into());
        assert!(!crate::types::coercible(
            &named("NodeA"),
            &named("NodeB"),
            &decls
        ));
    }
}

/// `s` with each identifier `from` written `to`.
fn rename_word(s: &str, from: &str, to: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(from) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + from.len()..].chars().next();
        out.push_str(&rest[..at]);
        out.push_str(match (before, after) {
            (b, a) if !b.is_some_and(word) && !a.is_some_and(word) => to,
            _ => from,
        });
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}
