//! The lowered form: the checker's answers as a value that one
//! lowering builds and every backend reads without deciding again. It holds one
//! [`Instance`] per instantiation, the checker's types for its expressions
//! ([`NodeTypes`]), and the release steps at every exit of a body. The types
//! are the checker's answers, substituted through the instantiation;
//! [`NodeTypes::produced`] is the one thing the form derives ([`has_of`]),
//! because the checker types every expression against its destination.

pub mod answers;
pub mod bodyproof;
pub mod canon;
pub mod check;
mod claims;
mod clash;
pub mod core;
pub mod effects;
pub mod elide;
mod fact_flow;
mod factcert;
pub use factcert::{Modeled, MODELED};
pub mod attempts;
pub mod decide;
pub mod facts;
mod fixpoint;
mod held;
mod idle;
pub mod insight;
mod join;
pub mod kernel;
pub mod lanes;
mod laws;
pub mod model;
mod pipeline;
pub mod profile;
pub mod provenance;
pub mod rules;
pub mod runs_on;
pub mod sends;
pub mod stdrows;
mod swaps;
pub mod theorem;
pub mod totals;
pub mod typed;
pub mod vcgen;
pub mod verdict;
mod world;

pub use pipeline::{
    check_and_synthesize, gen_engine, gen_refusal, load, load_admitting, load_warned, refusals,
    without_main, JUDGE, JUDGE_COST, JUDGE_PROOFS, JUDGE_ROWS,
};

pub use world::{analyze, FnRow, Fns, World};

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::{
    Arg, BinOp, Bound, CallForm, Expr, FnId, Function, Intrinsic, LambdaBody, NodeId, NodeMap,
    NodeSet, Program, Sign, SourceBody, Stmt, Type, UnOp,
};
use vyrn_frontend::checker;
use vyrn_frontend::own::DropKind;
use vyrn_frontend::session::locked;
use vyrn_frontend::types::{
    expanded_size, mentions_param, substitute, type_depth, MONO_COPIES_LIMIT, MONO_DEPTH_LIMIT,
    MONO_SIZE_LIMIT,
};

/// The version line `vyrn emit-lowered` prints above the named core. It
/// promises no stability.
const VERSION: &str = "v2";

/// What the checker decided about the expressions of one body, under the
/// substitution the body is lowered for. The core builder reads these and
/// derives no type of its own.
#[derive(Debug, Clone, Default)]
pub struct NodeTypes<'a> {
    /// The type each expression must END UP as: the destination the checker
    /// validated it against, or [`NodeTypes::produced`] where it recorded none.
    pub types: NodeMap<Type>,
    /// The type each expression HAS when its code has run, before the coercion
    /// to its destination.
    pub produced: NodeMap<Type>,
    /// At a generic call or a `?` on a generic `Fallible`, the type arguments
    /// the checker solved, by parameter name in the callee's order.
    pub solved: NodeMap<Vec<(String, Bound)>>,
    /// Every expression the body holds, expansions included, in reading
    /// order, each with its line. A literal has no line of its own and takes
    /// the line of the statement or binding around it.
    pub exprs: Vec<(&'a Expr, u32)>,
}

/// What an expression is, in one word: the axis a disagreement or a gap is
/// classified on.
pub fn kind(e: &Expr) -> &'static str {
    match e {
        Expr::Int(_, _) => "int",
        Expr::Byte(_, _) => "byte",
        Expr::Float(_, _) => "float",
        Expr::Bool(_, _) => "bool",
        Expr::Str(_, _) => "str",
        Expr::Var { .. } => "var",
        Expr::Unary { .. } => "unary",
        Expr::Binary { .. } => "binary",
        Expr::Call { .. } => "call",
        Expr::Match { .. } => "match",
        Expr::IfExpr { .. } => "ifexpr",
        Expr::Try { .. } => "try",
        Expr::StructLit { .. } => "record",
        Expr::Field { .. } => "field",
        Expr::TryConstruct { .. } => "tryconstruct",
        Expr::ArrayLit { .. } => "array",
        Expr::MapLit { .. } => "map",
        Expr::Lambda { .. } => "lambda",
        Expr::Forall { .. } => "forall",
        Expr::Bounded { .. } => "bounded",
        Expr::Consume { .. } => "consume",
    }
}

/// Which exit a release step belongs to. It lives in `own` because the
/// interpreter reports against it and cannot import this crate.
pub use vyrn_frontend::own::Exit;

/// One reclamation the language places at an exit. The placement lives in
/// `own` for the same reason as [`Exit`]; an [`Instance`] carries it
/// substituted ([`Instance::releases`]).
pub use vyrn_frontend::own::Release;

/// One function, instantiated: no type parameter survives, and the identity
/// is the type arguments, never a mangled string (#165).
#[derive(Debug, Clone)]
pub struct Instance<'a> {
    pub func: &'a Function,
    /// `func`'s id, which the plan's rows are keyed by: every instance of a
    /// generic shares it.
    pub func_id: FnId,
    /// The type arguments, in the function's own type-parameter order.
    pub type_args: Vec<Bound>,
    pub subst: BTreeMap<String, Bound>,
    pub facts: NodeTypes<'a>,
    /// [`vyrn_frontend::own::Ownership::releases`] for this body, in `own`'s
    /// order, with this instance's substitution applied to each step's type.
    ///
    /// A step can still name a type parameter: `own` records a declared type's
    /// base record shape with the declaration's parameters, so
    /// `examples/fnvalarg.vyrn` carries `Deep({ run: fn(P) -> T })` in a
    /// non-generic function. [`lint`] does not check steps for that reason.
    pub releases: Vec<Release>,
    /// Each call the body's walk found, release dispatches included, with the
    /// callee's solved type parameters: what the worklist followed.
    pub calls: Vec<(String, QuickMap<String, Bound>)>,
}

/// The name an instance of `name` at `type_args` is built and emitted under:
/// `name` alone, or `map<Int64, String>`. It is the key of [`World::body_of`].
pub fn spell(name: &str, type_args: &[Bound]) -> String {
    if type_args.is_empty() {
        return name.to_string();
    }
    let args: Vec<String> = type_args.iter().map(|t| t.to_string()).collect();
    format!("{name}<{}>", args.join(", "))
}

/// The const parameters of `f` that one body serves for every constant: no
/// type of its signature or body names one, so the body reads it as a hidden
/// `Int64` argument after the written ones. Every other const parameter
/// sets a layout or a callee's type argument, and has an instance per
/// constant, and so does one a `where` clause of `f` names: the clause holds
/// its number, and a check of it runs in the caller. A function that takes a `fn` value shares none, because its
/// specializations are keyed by the solution too. A parameter passed bare to
/// a callee's shared one stays shared: the call passes it on.
pub fn shared_consts(recorded: &checker::Recorded, program: &Program, f: &Function) -> Vec<String> {
    shared_in(recorded, program, f, &mut Vec::new())
}

/// [`shared_consts`] of `f`, where each function on `open` counts every
/// parameter as shared: a recursive call passes its own constant on.
fn shared_in<'a>(
    recorded: &checker::Recorded,
    program: &'a Program,
    f: &'a Function,
    open: &mut Vec<&'a str>,
) -> Vec<String> {
    // Only an integer constant travels as a hidden `Int64`; a `Bool` or a
    // variant has an instance per constant.
    let consts = (f.type_params.iter()).filter(|tp| tp.kind.int_type().is_some());
    let sig = || (f.params.iter().map(|p| &p.ty)).chain([&f.ret]);
    let mut shared: Vec<String> = consts
        .filter(|tp| !sig().any(|t| names_const(t, &tp.name)) && !in_clause(f, &tp.name))
        .map(|tp| tp.name.clone())
        .collect();
    let Some(body) = f.body.written() else {
        return Vec::new();
    };
    if shared.is_empty() || sig().any(|t| matches!(t, Type::Fn(..))) {
        return Vec::new();
    }
    let w = walk(recorded, program, body, QuickMap::default(), Some(&f.ret));
    open.push(&f.name);
    let mut passed_on = |callee: &str, p: &str| {
        let g = program.functions.iter().find(|g| g.name == callee);
        open.contains(&callee)
            || g.is_some_and(|g| shared_in(recorded, program, g, open).iter().any(|s| s == p))
    };
    shared.retain(|n| {
        let named = |a: &Bound| match a {
            Bound::Type(t) => names_const(t, n),
            Bound::Const(c) => norm_names(c, n),
            Bound::Bool(_) | Bound::Variant(..) | Bound::Ctor(_) => false,
        };
        let facts = &w.facts;
        let mut typed = facts.types.values().chain(facts.produced.values());
        let bare = |a: &Bound| a.norm().and_then(|c| c.as_param()) == Some(n);
        !(typed.any(|t| names_const(t, n))
            || (w.calls.iter()).any(|(callee, solved)| {
                (solved.iter()).any(|(p, a)| named(a) && !(bare(a) && passed_on(callee, p)))
            }))
    });
    open.pop();
    shared
}

/// Whether a `where` clause of a parameter or of the result of `f` reads `n`.
fn in_clause(f: &Function, n: &str) -> bool {
    let mut clauses = (f.params.iter().filter_map(|p| p.clause.as_ref())).chain(&f.ret_clause);
    clauses.any(|e| {
        let mut found = false;
        vyrn_frontend::ast::each_expr_in(e, &mut |x| {
            found |= matches!(x, Expr::Var { name, .. } if name.as_str() == n);
            !found
        });
        found
    })
}

/// Whether a constant argument in `ty` names the const parameter `n`.
fn names_const(ty: &Type, n: &str) -> bool {
    let mut found = false;
    vyrn_frontend::types::walk_type(ty, &mut |t| {
        if let Type::App(_, args) = t {
            found |= (args.iter().filter_map(Arg::norm)).any(|c| norm_names(c, n));
        }
    });
    found
}

fn norm_names(c: &vyrn_frontend::norm::Norm, n: &str) -> bool {
    let mut found = false;
    c.each_param(&mut |p| found |= p == n);
    found
}

/// Opens each of `f`'s [`shared_consts`] in a call's type arguments, in
/// `f`'s parameter order, and returns what each held in that order: the
/// hidden arguments the call passes, a constant or the caller's own shared
/// parameter. Other arguments open nothing.
pub(crate) fn share(
    recorded: &checker::Recorded,
    program: &Program,
    f: &Function,
    args: &mut [Bound],
) -> Vec<vyrn_frontend::norm::Norm> {
    let held = |a: &Bound| {
        let n = a.norm()?;
        let fits = n.constant().is_some_and(|c| i64::try_from(c).is_ok());
        (fits || n.as_param().is_some()).then(|| n.clone())
    };
    if !args.iter().any(|a| held(a).is_some()) {
        return Vec::new();
    }
    let shared = shared_consts(recorded, program, f);
    let mut hidden = Vec::new();
    for (tp, a) in f.type_params.iter().zip(args) {
        if let Some(n) = held(a).filter(|_| shared.contains(&tp.name)) {
            hidden.push(n);
            *a = Bound::Const(vyrn_frontend::norm::Norm::param(tp.name.clone()));
        }
    }
    hidden
}

impl<'a> Instance<'a> {
    pub fn spelling(&self) -> Cow<'a, str> {
        match self.type_args.is_empty() {
            true => Cow::Borrowed(&self.func.name),
            false => Cow::Owned(spell(&self.func.name, &self.type_args)),
        }
    }

    /// Whether the kernel judges this body and no emitter reads it: a `gen fn`
    /// in the program that holds it. The generator's own compile clears
    /// `is_gen` and emits the body there.
    pub fn judged_only(&self) -> bool {
        self.func.is_gen
    }

    /// The module this instance's function was declared in; `""` for the root.
    pub fn module(&self) -> &str {
        self.func.module.as_deref().unwrap_or("")
    }
}

/// Why a generic call did not become an instantiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The name is not a function of this linked program.
    NotAFunction,
    /// The checker left a type parameter unsolved at the call.
    UnsolvedParameter,
    /// [`MONO_DEPTH_LIMIT`] or [`MONO_SIZE_LIMIT`] refused the instantiation.
    PastTheLimit,
    /// The callee has [`MONO_COPIES_LIMIT`] copies already. The worklist ends
    /// there, and the lowering holds no generic instance.
    TooManyCopies,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Why::NotAFunction => "the callee is not a function of this program",
            Why::UnsolvedParameter => "the checker left a type parameter for a backend to solve",
            Why::PastTheLimit => "the instantiation passes the monomorphization limit",
            Why::TooManyCopies => "the callee has as many copies as a function may",
        })
    }
}

/// A generic call the lowering could not turn into an instantiation.
#[derive(Debug, Clone)]
pub struct Unresolved {
    pub caller: String,
    pub callee: String,
    /// The line the callee is declared on, which a refusal names: the author
    /// changes the generic, not the call.
    pub line: usize,
    /// The type arguments the call solved; a refusal is worded from these.
    /// Empty when the checker left a parameter open.
    pub args: Vec<Bound>,
    pub why: Why,
}

/// The checked program with the answers written on it and the sugar gone.
#[derive(Debug, Clone)]
pub struct Lowered<'a> {
    /// Sorted by module, then name, then rendered type arguments, never in
    /// `QuickMap` order.
    pub instances: Vec<Instance<'a>>,
    /// The module-state initializers, in declaration order. Both
    /// backends emit them into a synthesized function.
    pub globals: NodeTypes<'a>,
    /// Where the worklist stopped, and why.
    pub unresolved: Vec<Unresolved>,
    /// Every refined type's `where` predicate, typed once. A predicate lives
    /// on a declaration, which has no type parameters, so a reader keyed by
    /// `(node, instantiation)` looks one up under the empty substitution.
    /// Its calls are not followed into the worklist: that would add instances
    /// the backends' own worklists do not have.
    pub predicates: NodeTypes<'a>,
    /// Every `Block` that is a lambda's body, by node, so an engine
    /// can tell those blocks apart without a second AST walk.
    pub lambda_bodies: NodeSet,
    /// The `test` and `bench` bodies, in declaration order. Not followed into
    /// the worklist, like [`Lowered::predicates`]: a generic only a test calls
    /// is an instantiation no backend emits.
    pub bodies: Vec<OutsideBody<'a>>,
    /// Every `impl` projection's body. No instance covers one, yet
    /// the core lowers an access site as a call by the projection's name. Not
    /// followed into the worklist: a projection is inlined at its site.
    pub places: Vec<PlaceBody<'a>>,
    /// The checker's record every [`NodeTypes`] here was read off.
    pub recorded: std::sync::Arc<checker::Recorded>,
    /// [`Program::source_names`]: the World's function table starts with
    /// these rows.
    pub source: Vec<vyrn_frontend::ast::Name>,
}

#[derive(Debug, Clone)]
pub struct PlaceBody<'a> {
    pub func: &'a Function,
    pub id: FnId,
    pub facts: NodeTypes<'a>,
}

/// One body that is no function of the program: a `test` or a `bench`.
#[derive(Debug, Clone)]
pub struct OutsideBody<'a> {
    /// `test@<i>` or `bench@<i>`: the name the checker keys it by.
    pub name: String,
    pub id: FnId,
    pub block: &'a vyrn_frontend::ast::Block,
    pub line: usize,
    pub facts: NodeTypes<'a>,
}

impl<'a> Lowered<'a> {
    /// The instances declared in the root module, which `vyrn emit-lowered`
    /// prints by default.
    pub fn root(&self) -> impl Iterator<Item = &Instance<'a>> {
        (self.instances.iter()).filter(|i| i.func.module.is_none() && !i.func.is_side())
    }

    pub fn exprs(&self) -> usize {
        self.instances
            .iter()
            .map(|i| i.facts.exprs.len())
            .sum::<usize>()
            + self.globals.exprs.len()
            + self.predicates.exprs.len()
    }
}

/// The named core of `program`'s root-module instances, as `vyrn emit-lowered`
/// prints it: the version line, then each body the emitter reads
/// ([`World::body_of`]) as [`vyrn_frontend::core::Body::render`] spells it, or
/// the gap that stopped it. Root-module only, as `vyrn why --cost`: a linked
/// program's imports are another file's answer. `world` is `program`'s.
pub fn render(program: &Program, world: &World, source: &str) -> String {
    let own = &world.ownership;
    let lowered = lower_with(program, own);
    let mut out = format!("; vyrn lowered {VERSION} -- {source}\n");
    for inst in lowered.root() {
        out.push('\n');
        if let Some(body) = world.emitted_of(&inst.spelling()) {
            out.push_str(&body.render());
            continue;
        }
        // The World holds no body for a gap. The gap's words need the build.
        match core::build(program, world, inst) {
            Ok(_) => out.push_str(&format!("; {}: no body is emitted\n", inst.spelling())),
            Err(g) => out.push_str(&format!(
                "; {}: not lowered at line {}: {} {}\n",
                inst.spelling(),
                g.line,
                g.what,
                g.detail
            )),
        }
    }
    out
}

/// Lowers a checked program.
///
/// `program` must already be through `check_and_synthesize`, so the
/// synthesized JSON codecs are lowered like any other function.
pub fn lower(program: &Program) -> Lowered<'_> {
    let _p = vyrn_frontend::prof::phase("lower");
    let own_span = vyrn_frontend::prof::phase("lower: own::analyze");
    let world = analyze(program);
    drop(own_span);
    lower_with(program, &world.ownership)
}

/// The lowered form against an ownership analysis already made, for the
/// placer, which runs inside [`analyze`].
pub fn lower_with<'a>(
    program: &'a Program,
    ownership: &vyrn_frontend::own::Ownership,
) -> Lowered<'a> {
    lowered(program, ownership, false)
}

/// [`lower_with`] for the placer. With `reuse`, for a host
/// that runs no emitter, an instance whose walk [`Walks`] holds takes the
/// calls the walk found, and adds no facts and no lambda body; [`walked`]
/// gives the facts to a reader that builds it.
pub(crate) fn lowered<'a>(
    program: &'a Program,
    ownership: &vyrn_frontend::own::Ownership,
    reuse: bool,
) -> Lowered<'a> {
    let recorded = ownership.record.clone();
    let build_span = vyrn_frontend::prof::phase("lower: build");
    let given = crate::stdrows::Given::of(program);
    let mut lowered = build(program, &recorded, ownership, reuse, &given);
    drop(build_span);
    // A spelling allocates, so only the instances of one generic, which tie on
    // the name, spell their type arguments, each once.
    let named =
        |a: &Instance, b: &Instance| (a.module(), &a.func.name).cmp(&(b.module(), &b.func.name));
    lowered.instances.sort_by(named);
    for run in lowered.instances.chunk_by_mut(|a, b| named(a, b).is_eq()) {
        run.sort_by_cached_key(Instance::spelling);
    }
    lowered
}

/// The substitutions in scope at a node, outermost first.
///
/// A generic call's arguments are checked against the callee's parameter types,
/// so the checker's answer on `[]` in `push(xs, [])` is `Array<T'n>` with the
/// callee's `T` renamed apart. The solution recorded on the call node applies
/// to its subtree. It names only the callee's renamed parameters, so it never
/// rewrites a caller's `T`.
type Chain = Vec<QuickMap<String, Bound>>;

fn apply(ty: &Type, chain: &Chain) -> Type {
    // A substitution rewrites a parameter it binds and resolves an `Elem`, so
    // a type with no `Elem` passes an empty one unchanged, and a type with
    // neither passes every one.
    let moves = |t: &Type, s: &QuickMap<String, Bound>| {
        let mut elem = false;
        vyrn_frontend::types::walk_type(t, &mut |x| elem |= matches!(x, Type::Elem(_)));
        elem || !s.is_empty() && vyrn_frontend::types::mentions_param(t)
    };
    let mut t = Cow::Borrowed(ty);
    for s in chain {
        if moves(&t, s) {
            t = Cow::Owned(substitute(&t, s));
        }
    }
    t.into_owned()
}

/// [`apply`] over a type argument.
fn apply_arg(a: &Bound, chain: &Chain) -> Bound {
    (chain.iter()).fold(a.clone(), |a, s| {
        vyrn_frontend::types::substitute_bound(&a, s)
    })
}

/// The walk that gathers one body's [`NodeTypes`], and the generic calls it makes.
///
/// It reads the checker's record through the substitutions in scope, and it
/// walks the expansions every engine walks: a `place at` projection inlined at
/// its access site, an optional projection under `if let`, a `place atSet`
/// under `a[i] = v`, a `for` over a user container and `schemaOf`'s literal.
struct Walk<'a, 'r> {
    recorded: &'r checker::Recorded,
    impls: &'a vyrn_frontend::types::Impls,
    decls: &'a Vec<vyrn_frontend::ast::TypeDecl>,
    expansions: &'a vyrn_frontend::project::Expansions,
    functions: &'a [Function],
    facts: NodeTypes<'a>,
    /// `(callee, its solved type arguments by name)`, already concrete.
    calls: Vec<(String, QuickMap<String, Bound>)>,
    lambda_bodies: NodeSet,
    chain: Chain,
    /// Per open expression: its recorded type, and whether it pushed a
    /// substitution onto `chain`.
    open: Vec<(Option<Type>, bool)>,
    /// The line of each open statement or module-state binding, innermost last.
    lines: Vec<u32>,
    /// The scrutinee of each open `if let`, innermost last. An optional
    /// projection there expands after the scrutinee and before the blocks.
    scrutinees: Vec<NodeId>,
    /// How many open statements the checker trapped
    /// ([`checker::Recorded::trapped`]). The core builds none of their nodes,
    /// so the walk reads none.
    trapped: u32,
    /// The body's result type as written, and the result type of each open
    /// lambda, innermost last: the type a `?` returns its failure in. Only a
    /// program with a declared `Fallible` impl keeps the lambdas'.
    ret: Option<&'a Type>,
    lambda_rets: Vec<Type>,
}

impl<'a, 'r> Walk<'a, 'r> {
    fn new(
        recorded: &'r checker::Recorded,
        program: &'a Program,
        subst: QuickMap<String, Bound>,
        ret: Option<&'a Type>,
    ) -> Self {
        Walk {
            recorded,
            impls: &program.impls,
            decls: &program.type_decls,
            expansions: &program.expansions,
            functions: &program.functions,
            facts: NodeTypes::default(),
            calls: Vec::new(),
            lambda_bodies: Default::default(),
            chain: vec![subst],
            open: Vec::new(),
            lines: Vec::new(),
            scrutinees: Vec::new(),
            trapped: 0,
            ret,
            lambda_rets: Vec::new(),
        }
    }

    /// Whether the program declares a `Fallible` impl, whose `fail` a `?` may
    /// instantiate.
    fn declares_fallible(&self) -> bool {
        self.impls
            .any_of(vyrn_frontend::prelude::Role::Fallible.name())
    }

    fn recorded(&self, e: &Expr) -> Option<Type> {
        let key = e.id();
        self.recorded
            .node_types
            .get(&key)
            .map(|t| apply(t, &self.chain))
    }

    /// Closes the innermost open expression: its has-type, from its
    /// children's, and the substitution it pushed.
    fn close(&mut self, e: &Expr) {
        let Some((ty, pushed)) = self.open.pop() else {
            unreachable!("every closed expression was opened");
        };
        let key = e.id();
        let has = has_of(e, |k| self.facts.produced.get(&k.id()).cloned());
        if let Some(t) = ty.clone().or_else(|| has.clone()) {
            self.facts.types.insert(key, t);
        }
        if let Some(t) = has.or(ty) {
            self.facts.produced.insert(key, t);
        }
        if pushed {
            self.chain.pop();
        }
    }

    /// The expansion of a `place` projection at the call `e`, if the receiver
    /// has a user one. `project::site` expands once, so every engine walks
    /// the same nodes.
    fn site(&mut self, e: &Expr, method: &str, args: &[Expr]) {
        // A store through a member runs as its own expansion, which the statement follows.
        if args.is_empty() || self.impls.is_empty() || self.expansions.stored(e).is_some() {
            return;
        }
        let Some(recv) = self.recorded(&args[0]) else {
            return;
        };
        let Ok(Some(p)) = self.expansions.site(
            self.impls,
            self.decls,
            Some(&recv),
            method,
            &args[0],
            &args[1..],
            e.line(),
        ) else {
            return;
        };
        self.projection(p);
    }

    /// Follows the declared `release` a `drop` of the statement `at` calls,
    /// instantiated at the dropped binding's type.
    fn release_call(&mut self, at: NodeId) {
        let owned = vyrn_frontend::prelude::Role::Owned;
        let Some(ty) = self
            .recorded
            .node_types
            .get(&at)
            .map(|t| apply(t, &self.chain))
        else {
            return;
        };
        self.member_instance(owned, 0, &ty);
    }

    /// Follows the `Hashable` and `Eq` members a map `e` calls on its keys,
    /// where the key's impls are generic: an instance is reached by no
    /// written call.
    fn key_calls(&mut self, e: &Expr) {
        use vyrn_frontend::prelude::Role::{Eq, Hashable};
        if !self.impls.any_of(Hashable.name()) {
            return;
        }
        let key = (self.recorded.node_types.get(&e.id())).and_then(|t| t.map_of());
        let Some(key) = key.map(|(k, _)| apply(k, &self.chain)) else {
            return;
        };
        // A key that is its bytes is hashed and compared inline.
        let base = vyrn_frontend::types::resolve(&key, self.decls);
        if vyrn_frontend::types::key_packs(&base, self.decls) == Some(true) {
            return;
        }
        for role in [Hashable, Eq] {
            let imp = (self.impls.get(role.name(), &key, self.decls))
                .filter(|i| !i.type_params.is_empty());
            if imp.is_some() {
                self.member_instance(role, 0, &key);
            }
        }
    }

    /// Follows the member of its role a builtin's call runs on its argument
    /// `a`, where the impl is generic: only that member has an instance.
    fn argument_member(&mut self, role: vyrn_frontend::prelude::Role, a: &Expr) {
        let own = |t: &Type| self.impls.get(role.name(), t, self.decls);
        // A type over another without the impl answers with that type's.
        let base = |t: &Type| match t {
            Type::Named(_) if own(t).is_none() => {
                Some(vyrn_frontend::types::resolved(t, self.decls).into_owned())
            }
            _ => None,
        };
        let generic = |t: &Type| {
            let over = base(t);
            own(over.as_ref().unwrap_or(t)).is_some_and(|i| !i.type_params.is_empty())
        };
        // The written type answers without a copy unless a parameter heads it.
        let ty = match self.recorded.node_types.get(&a.id()) {
            Some(Type::Param(_) | Type::App(vyrn_frontend::ast::Head::Param(_), _)) => {
                self.recorded(a).filter(generic)
            }
            Some(t) if generic(t) => self.recorded(a),
            _ => None,
        };
        if let Some(ty) = ty {
            let ty = base(&ty).unwrap_or(ty);
            self.member_instance(role, 0, &ty);
        }
    }

    /// Follows member `m` of `role`'s impl for `ty`, instantiated at `ty`,
    /// where the impl exists.
    fn member_instance(&mut self, role: vyrn_frontend::prelude::Role, m: usize, ty: &Type) {
        // A member that hands back its parameter is never called.
        if self
            .impls
            .builds_nothing(role.name(), ty, role.member(m), self.decls)
        {
            return;
        }
        let imp = self.impls.get(role.name(), ty, self.decls);
        let (Some(f), Some(imp)) = (
            self.impls
                .method(role.name(), ty, role.member(m), self.decls),
            imp,
        ) else {
            return;
        };
        let mut solved = QuickMap::default();
        vyrn_frontend::types::solve_param(&imp.ty, ty, &mut solved);
        self.calls.push((f, solved));
    }

    /// Follows the impl member `lhs op rhs` calls, instantiated at the types of
    /// both operands, where an impl takes them.
    fn operator_call(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) {
        let sign = Sign::Bin(op);
        self.operator_row(vyrn_frontend::prelude::operator(sign), lhs, rhs);
        self.operator_row(vyrn_frontend::prelude::in_place(sign), lhs, rhs);
    }

    fn operator_row(
        &mut self,
        o: Option<&'static vyrn_frontend::prelude::Operator>,
        lhs: &Expr,
        rhs: &Expr,
    ) {
        let Some(o) = o.filter(|o| self.impls.any_of(o.protocol)) else {
            return;
        };
        let (Some(l), Some(r)) = (self.recorded(lhs), self.recorded(rhs)) else {
            return;
        };
        let (l, r) = if o.swap { (r, l) } else { (l, r) };
        let Some((imp, f, _)) = (self.impls).taking(o.protocol, o.member, &l, &r, self.decls)
        else {
            return;
        };
        let mut solved = QuickMap::default();
        let mut solve = |p, a| {
            let a = vyrn_frontend::types::taken_as(p, a, self.decls);
            vyrn_frontend::types::solve_param(p, &a, &mut solved);
        };
        solve(&imp.ty, &l);
        for p in f.operands() {
            solve(&p.ty, &r);
        }
        if let Some(callee) = imp.member(&f.name) {
            self.calls.push((callee, solved));
        }
    }

    /// Follows the impl member `op x` calls, as [`Reach::operator_call`] does
    /// for two operands.
    fn unary_call(&mut self, op: UnOp, x: &Expr) {
        let sign = Sign::Un(op);
        self.unary_row(vyrn_frontend::prelude::operator(sign), x);
        self.unary_row(vyrn_frontend::prelude::in_place(sign), x);
    }

    fn unary_row(&mut self, o: Option<&'static vyrn_frontend::prelude::Operator>, x: &Expr) {
        let Some(o) = o.filter(|o| self.impls.any_of(o.protocol)) else {
            return;
        };
        let Some(ty) = self.recorded(x) else { return };
        let Some((imp, f, _)) = self.impls.unary(o.protocol, o.member, &ty, self.decls) else {
            return;
        };
        let mut solved = QuickMap::default();
        let on = vyrn_frontend::types::taken_as(&imp.ty, &ty, self.decls);
        vyrn_frontend::types::solve_param(&imp.ty, &on, &mut solved);
        if let Some(callee) = imp.member(&f.name) {
            self.calls.push((callee, solved));
        }
    }

    /// Follows the generic impl member the method call `e` runs on its
    /// receiver's type, where a bound dispatched it: the checker recorded
    /// the protocol member, which has no body.
    fn dispatched(&mut self, e: &Expr, name: &str, args: &[Expr], form: &CallForm) {
        let via = match form {
            CallForm::Method | CallForm::Plain => None,
            CallForm::Protocol(p) => Some(p.as_str()),
            CallForm::Static(f) => return self.static_call(e, f, name, args),
        };
        // Only a receiver whose type is a parameter waits for the walk, and
        // only a generic impl member has an instance to follow.
        let written = args
            .first()
            .and_then(|r| self.recorded.node_types.get(&r.id()));
        if !matches!(
            written,
            Some(Type::Param(_) | Type::App(vyrn_frontend::ast::Head::Param(_), _))
        ) {
            return;
        }
        let generic = |m: &Function| m.name == name && !m.type_params.is_empty();
        if !(self.impls.iter()).any(|i| i.methods.iter().any(generic)) {
            return;
        }
        let plain = matches!(form, CallForm::Plain);
        if plain && self.functions.iter().any(|f| f.name == name) {
            return;
        }
        let Some(recv) = args.first().and_then(|r| self.recorded(r)) else {
            return;
        };
        let Some(on) = self.impls.read_as(&recv, self.decls, name, via) else {
            return;
        };
        let operand = || self.recorded(args.get(1)?);
        let Some(imp) = self.impls.answering(&on, name, via, operand, self.decls) else {
            return;
        };
        let Some(f) = imp.member(name) else { return };
        let Some(target) = self.functions.iter().find(|g| g.name == f) else {
            return;
        };
        if target.type_params.is_empty() {
            return;
        }
        let rest = args[1..].iter().map(|a| self.recorded(a).map(Cow::Owned));
        let tys = std::iter::once(Some(on)).chain(rest);
        let checked: Vec<(String, Bound)> = (self.recorded.node_substs.get(&e.id()))
            .map(|(_, s)| {
                s.iter()
                    .map(|(p, t)| (p.clone(), apply_arg(t, &self.chain)))
                    .collect()
            })
            .unwrap_or_default();
        let mut solved = member_args(
            target,
            tys.collect::<Vec<_>>(),
            self.recorded(e).as_ref(),
            &checked,
            self.decls,
        );
        solve_consts(target, self.impls, self.decls, &mut solved);
        self.calls.push((f, solved));
    }

    /// Follows the impl member the static call `f.name(args)` of `e` runs
    /// under this walk's constructor for `f`.
    fn static_call(&mut self, e: &Expr, f: &str, name: &str, args: &[Expr]) {
        // `f` is a constructor parameter where the chain fixes it as one, and
        // a type parameter otherwise.
        let ctor = Bound::Ctor(vyrn_frontend::types::Ctor::param(f.to_string()));
        let fixed = match apply_arg(&ctor, &self.chain) {
            Bound::Ctor(c) if !matches!(c.head, vyrn_frontend::ast::Head::Param(_)) => {
                Bound::Ctor(c)
            }
            _ => apply_arg(&Bound::Type(Type::Param(f.into())), &self.chain),
        };
        let Some((callee, on)) = self.impls.static_member(&fixed, name, self.decls) else {
            return;
        };
        let Some(target) = self.functions.iter().find(|g| g.name == callee) else {
            return;
        };
        let tys = args.iter().map(|a| self.recorded(a).map(Cow::Owned));
        let mut solved = member_args(
            target,
            tys.collect::<Vec<_>>(),
            self.recorded(e).as_ref(),
            &[],
            self.decls,
        );
        solved.extend(on);
        solve_consts(target, self.impls, self.decls, &mut solved);
        self.calls.push((callee, solved));
    }

    /// The `atSet` expansions a `modify` argument lowers through, outermost
    /// first: the check made one for no other argument.
    fn modify_place(&mut self, arg: &Expr) {
        let ty = |e: &Expr| self.recorded(e);
        if let Some(p) = self.expansions.modified(self.impls, self.decls, arg, ty) {
            self.projection(p);
            for place in vyrn_frontend::project::arms(&p.place) {
                self.modify_place(place);
            }
        }
    }

    fn projection(&mut self, p: &'static vyrn_frontend::project::Projection) {
        for s in &p.prologue {
            facts_stmt(s, &mut Default::default(), self);
        }
        facts_expr(&p.place, &Default::default(), self);
    }

    /// The expansion of an OPTIONAL projection as an `if let` scrutinee.
    fn optional_site(&mut self, scrutinee: &Expr, line: usize) {
        let Expr::Call { name, args, .. } = scrutinee else {
            return;
        };
        if args.is_empty() || self.impls.is_empty() {
            return;
        }
        let Some(recv) = self.recorded(&args[0]) else {
            return;
        };
        let Ok(Some(p)) = self.expansions.optional_site(
            self.impls,
            self.decls,
            Some(&recv),
            name,
            &args[0],
            &args[1..],
            line,
        ) else {
            return;
        };
        for ps in &p.prologue {
            facts_stmt(ps, &mut Default::default(), self);
        }
        facts_expr(&p.miss, &Default::default(), self);
        for hs in &p.hit {
            facts_stmt(hs, &mut Default::default(), self);
        }
        facts_expr(&p.place, &Default::default(), self);
    }
}

vyrn_frontend::body_scope_descent!(FactsVisit, facts_block, facts_stmt, facts_expr);

impl<'a> FactsVisit<'a> for Walk<'a, '_> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &'a Stmt, _: &vyrn_frontend::hash::QuickSet<String>) {
        self.lines.push(s.line() as u32);
        self.trapped += u32::from(self.recorded.trapped.contains(&s.id()));
        if self.trapped > 0 {
            return;
        }
        if let Some((_, scrutinee, ..)) = match s {
            Stmt::Expr(e, _) => e.as_if_let(),
            _ => None,
        } {
            self.scrutinees.push(scrutinee.id());
        }
    }

    fn after_stmt(&mut self, s: &'a Stmt, _: &vyrn_frontend::hash::QuickSet<String>) {
        let trapped = self.trapped > 0;
        self.trapped -= u32::from(self.recorded.trapped.contains(&s.id()));
        match s {
            _ if trapped => {}
            // The writing half of a projection: `a[i] = v` on a receiver with
            // a user `place atSet`, as the checker built and shared it.
            Stmt::Store { base, leaf, .. } => {
                if let Some((_, blk)) = self.expansions.stored_step(base, leaf) {
                    facts_block(blk, &mut Default::default(), self);
                }
            }
            // A `drop` calls the declared `release` of the binding's type, and
            // a generic one is instantiated there, as at a placed release row
            // ([`dispatched`]).
            Stmt::Drop { id, .. } => self.release_call(id.0),
            // A `for` over a user container calls its `size` and reads each
            // element through its `place nth`.
            Stmt::ForIn { iter, line, .. } if !self.impls.is_empty() => {
                if let Some(ty) = self.recorded(iter) {
                    let impls = self.impls;
                    if let Some((imp, size, _)) =
                        vyrn_frontend::types::iterate_impl(impls, &ty, self.decls)
                    {
                        let mut solved = QuickMap::default();
                        vyrn_frontend::types::solve_param(&imp.ty, &ty, &mut solved);
                        self.calls.push((size, solved));
                    }
                    if let Some((imp, members)) =
                        vyrn_frontend::types::lanes_impl(impls, &ty, self.decls)
                    {
                        let mut solved = QuickMap::default();
                        vyrn_frontend::types::solve_param(&imp.ty, &ty, &mut solved);
                        let calls = members.map(|m| (m, solved.clone()));
                        self.calls.extend(calls);
                    }
                    if let Ok(Some(p)) = self
                        .expansions
                        .for_element(impls, self.decls, &ty, iter, *line)
                    {
                        self.projection(p);
                    }
                }
            }
            _ => {}
        }
        self.lines.pop();
    }

    fn expr(&mut self, e: &'a Expr, locals: &vyrn_frontend::hash::QuickSet<String>) -> bool {
        if self.trapped > 0 {
            return false;
        }
        let key = e.id();
        let line = match e.line() {
            0 => self.lines.last().copied().unwrap_or(0),
            l => l as u32,
        };
        self.facts.exprs.push((e, line));
        let ty = self.recorded(e);
        // A generic call solves its callee's parameters, and the answer
        // governs the subtree it was solved from (see [`Chain`]). The subtree
        // names them renamed apart (`T'n`); the instance names them as written.
        let pushed = match self.recorded.node_substs.get(&key) {
            Some((callee, args)) => {
                let at: Vec<(String, Bound)> = args
                    .iter()
                    .map(|(p, t)| (p.clone(), apply_arg(t, &self.chain)))
                    .collect();
                // A record literal solves parameters too, and it is not a call:
                // only a call, or a `?` on a `Fallible` operand, which the
                // checker types as a call of `Fallible$Key$success`, adds an
                // instance to the worklist.
                if matches!(e, Expr::Call { .. } | Expr::Try { .. }) {
                    let mut written: Vec<(String, Bound)> = (at.iter())
                        .map(|(p, t)| (vyrn_frontend::ast::written_param(p).to_string(), t.clone()))
                        .collect();
                    // The chain fixes a caller's `V`, and its impl then `V.SIZE`.
                    for i in 0..written.len() {
                        let of = |o: &str| written.iter().find(|(p, _)| p == o).map(|(_, t)| t);
                        if let Some(size) = const_of(&written[i].0, of, self.impls, self.decls) {
                            written[i].1 = size;
                        }
                    }
                    self.calls
                        .push((callee.clone(), written.iter().cloned().collect()));
                    if !written.is_empty() {
                        self.facts.solved.insert(key, written);
                    }
                }
                self.chain.push(at.into_iter().collect());
                true
            }
            None => false,
        };
        if matches!(e, Expr::Lambda { .. }) && self.declares_fallible() {
            let ret = match &ty {
                Some(Type::Fn(_, r)) => (**r).clone(),
                _ => Type::Unit,
            };
            self.lambda_rets.push(ret);
        }
        self.open.push((ty, pushed));
        match e {
            Expr::Lambda {
                body: LambdaBody::Block(b),
                ..
            } => {
                self.lambda_bodies.insert(b.id());
            }
            // `schemaOf<T>()` lowers through the literal the checker expanded
            // for it, and has no arguments of its own to walk.
            Expr::Call {
                name,
                form: CallForm::Plain,
                ..
            } if name == "schemaOf" => {
                if let Some(lit) = self.expansions.schema_at(e) {
                    facts_expr(lit, locals, self);
                }
                self.close(e);
                return false;
            }
            // The literal of a type with a `FromItems` or a `FromArray` impl is a call.
            Expr::ArrayLit { .. }
                if vyrn_frontend::prelude::FROM_LITERAL
                    .iter()
                    .any(|r| self.impls.any_of(r.name())) =>
            {
                let ty = self.recorded(e);
                if let Some(call) = ty.and_then(|t| self.expansions.from_items_at(e, &t)) {
                    facts_expr(call, locals, self);
                    self.close(e);
                    return false;
                }
            }
            _ => {}
        }
        true
    }

    fn after_expr(&mut self, e: &'a Expr, _: &vyrn_frontend::hash::QuickSet<String>) {
        // An operator on a user type calls its `Eq`, `Ord`, `Add` or `Mul`
        // member, `x.length` its `Length` member, and a string literal of a
        // user type its `FromString` member: no written call records them.
        if let Expr::Binary { op, lhs, rhs, .. } = e {
            self.operator_call(*op, lhs, rhs);
        }
        if let Expr::Unary { op, expr, .. } = e {
            self.unary_call(*op, expr);
        }
        let member = match e {
            Expr::Field { expr, field, .. } if field == vyrn_frontend::prelude::LENGTH => {
                Some((vyrn_frontend::prelude::Role::Length, &**expr))
            }
            Expr::Str(..) => Some((vyrn_frontend::prelude::Role::FromString, e)),
            _ => None,
        };
        if let Some((role, recv)) = member.filter(|(r, _)| self.impls.any_of(r.name())) {
            if let Some(ty) = self.recorded(recv) {
                self.member_instance(role, 0, &ty);
            }
        }
        self.key_calls(e);
        // `?` on a failure returns the frame's result through its `fail`.
        if matches!(e, Expr::Try { .. }) && self.declares_fallible() {
            let rt = match self.lambda_rets.last() {
                Some(t) => Some(t.clone()),
                None => self.ret.map(|t| apply(t, &self.chain)),
            };
            if let Some(rt) = rt {
                self.member_instance(vyrn_frontend::prelude::Role::Fallible, 3, &rt);
            }
        }
        if matches!(e, Expr::Lambda { .. }) && self.declares_fallible() {
            self.lambda_rets.pop();
        }
        if let Expr::Call {
            name, args, form, ..
        } = e
        {
            self.dispatched(e, name, args, form);
            let row = match form {
                CallForm::Protocol(p) => vyrn_frontend::prelude::named_row(p, name),
                _ => None,
            };
            if let Some((role, a)) = argument_role(row.unwrap_or(name)).zip(args.first()) {
                self.argument_member(role, a);
            }
            // A named projection is the same site as `x[i]` under
            // its own method name, where no function has the name.
            if name == vyrn_frontend::project::AT {
                self.site(e, "at", args);
            } else if self
                .impls
                .iter()
                .any(|i| i.places.iter().any(|p| p.name == *name))
                && !self.functions.iter().any(|f| f.name == *name)
            {
                self.site(e, name, args);
            }
            if !self.impls.is_empty() {
                args.iter().for_each(|a| self.modify_place(a));
            }
        }
        self.close(e);
        if self.scrutinees.last() == Some(&e.id()) {
            self.scrutinees.pop();
            let line = self.lines.last().copied().unwrap_or(0) as usize;
            self.optional_site(e, line);
        }
    }
}

/// The default an unconstrained position gets. Both compiled backends write
/// `Int64` there: the element of an empty container, the unused side of a
/// `Result`, a `None` whose payload nothing names.
const UNCONSTRAINED: Type = Type::Int;

/// The type this node's own code produces, ignoring the destination
/// from what `kid` says each child
/// produces.
///
/// The checker cannot answer this: it types an expression against the type the
/// context wants. So it is derived here, from the node's own shape, in one
/// closed table: every arm is a node whose form settles its type without asking
/// the context, and everything else answers `None`.
fn has_of<'e>(e: &'e Expr, kid: impl Fn(&'e Expr) -> Option<Type>) -> Option<Type> {
    Some(match e {
        // A numeric literal is its own width, and the destination is a coercion
        // away. `Byte` too: both backends spell `'a'` as an `i64` immediate and
        // narrow at the use, which the checker does not; it answers `UInt8`.
        Expr::Int(_, _) | Expr::Byte(_, _) => Type::Int,
        Expr::Float(_, _) => Type::Float,
        // A pass-through: the node emits its child's value.
        Expr::Consume { place: inner, .. } | Expr::Unary { expr: inner, .. } => kid(inner)?,
        // A join carries the type of a branch, not of its destination. `panic`
        // in the then-branch makes it `Never`, and the else answers.
        Expr::IfExpr {
            then_branch,
            else_branch,
            ..
        } => match kid(then_branch)? {
            Type::Never => kid(else_branch.as_deref()?)?,
            t => t,
        },
        // A `match` is typed by its first arm that yields a value, and one whose
        // every arm leaves the function has the bottom type. A block arm yields
        // nothing, so the arms are counted against the expression arms alone.
        Expr::Match { arms, .. } => {
            let bodies: Vec<&Expr> = arms.iter().filter_map(|a| a.body.as_expr()).collect();
            let mut t = Type::Never;
            for i in 0..arms.len() {
                match bodies.get(i).and_then(|b| kid(b)) {
                    Some(Type::Never) => {}
                    Some(x) => {
                        t = x;
                        break;
                    }
                    None => return None,
                }
            }
            t
        }
        // A literal container is its elements' type, and an empty one has no
        // element to be typed by. A written array is a FIXED-size one until
        // something stores it somewhere growable.
        Expr::ArrayLit { elems, .. } => match elems.first() {
            None => Type::array(UNCONSTRAINED),
            Some(first) => Type::inline(Intrinsic::ArrayN, kid(first)?, elems.len()),
        },
        Expr::MapLit { entries, .. } => Type::map(
            Type::string(),
            match entries.first() {
                None => UNCONSTRAINED,
                Some((_, v)) => kid(v)?,
            },
        ),
        // A sum constructor names one side, and the other is unconstrained.
        Expr::Var { name, .. } if vyrn_frontend::sums::nullary(name) => {
            vyrn_frontend::sums::of_variant(name)?.at(name, None, &UNCONSTRAINED)
        }
        Expr::Call { name, args, .. } if args.len() == 1 => {
            let sum = vyrn_frontend::sums::of_variant(name)?;
            sum.at(name, Some(kid(&args[0])?), &UNCONSTRAINED)
        }
        _ => return None,
    })
}

/// One walk of a body under a substitution: its facts, the generic calls it
/// makes and its lambda bodies.
struct Walked<'a> {
    facts: NodeTypes<'a>,
    calls: Vec<(String, QuickMap<String, Bound>)>,
    lambda_bodies: NodeSet,
}

/// `func`'s type parameters by name, each at its argument.
fn subst_of(func: &Function, type_args: &[Bound]) -> BTreeMap<String, Bound> {
    (func.type_params.iter().map(|tp| tp.name.clone()))
        .zip(type_args.iter().cloned())
        .collect()
}

/// [`walk`] of `f`'s body at the type arguments `args`, or for a given body the calls its stored row
/// keeps, with no facts and no lambda body.
fn walk_of<'a>(
    recorded: &checker::Recorded,
    program: &'a Program,
    f: &'a Function,
    args: &[Bound],
    given: &crate::stdrows::Given,
) -> Walked<'a> {
    match &f.body {
        vyrn_frontend::ast::Body::Written(b) => {
            let subst = subst_of(f, args).into_iter().collect();
            walk(recorded, program, b, subst, Some(&f.ret))
        }
        vyrn_frontend::ast::Body::Given(_) => Walked {
            facts: NodeTypes::default(),
            calls: given.calls(f, args),
            lambda_bodies: Default::default(),
        },
    }
}

fn walk<'a>(
    recorded: &checker::Recorded,
    program: &'a Program,
    body: &'a vyrn_frontend::ast::Block,
    subst: QuickMap<String, Bound>,
    ret: Option<&'a Type>,
) -> Walked<'a> {
    let mut w = Walk::new(recorded, program, subst, ret);
    facts_block(body, &mut Default::default(), &mut w);
    Walked {
        facts: w.facts,
        calls: w.calls,
        lambda_bodies: w.lambda_bodies,
    }
}

/// `inst` with its facts: `inst` itself, or its body walked again where
/// [`lower_reusing`] left the facts out. A body with no expression walks to
/// the same empty facts.
pub(crate) fn walked<'i, 'a>(
    program: &'a Program,
    recorded: &checker::Recorded,
    inst: &'i Instance<'a>,
) -> Cow<'i, Instance<'a>> {
    if !inst.facts.exprs.is_empty() {
        return Cow::Borrowed(inst);
    }
    let Some(body) = inst.func.body.written() else {
        return Cow::Borrowed(inst);
    };
    let subst = inst.subst.clone().into_iter().collect();
    let facts = walk(recorded, program, body, subst, Some(&inst.func.ret)).facts;
    Cow::Owned(Instance {
        facts,
        ..inst.clone()
    })
}

/// How many lowerings a kept walk outlives unused, so an edit undone at the
/// next keystroke finds its walk.
const WALK_STALE: u64 = 2;

/// The walks a lowering reuses, out of the program's session, keyed by the
/// serial of the recheck entry that holds the body's record
/// ([`checker::Recorded::entries`]) and the type arguments. Besides the record and the substitution, a walk reads `impls`
/// and the expansions. An entry answers only under the recheck world, which
/// holds every `impl`. A body whose typing expanded a site names a node of
/// another unit, so no entry holds it.
struct Walks<'a> {
    now: u64,
    kept: QuickMap<(u64, Vec<Bound>), (Vec<(String, QuickMap<String, Bound>)>, u64)>,
    /// The session's slot, which holds no walk while this lowering has them.
    slot: &'a std::sync::Mutex<vyrn_frontend::session::Walks>,
    /// Each function body's serial in this check.
    serials: QuickMap<FnId, u64>,
}

impl<'a> Walks<'a> {
    fn open(
        recorded: &checker::Recorded,
        slot: &'a std::sync::Mutex<vyrn_frontend::session::Walks>,
    ) -> Walks<'a> {
        let serials = (recorded.entries.iter())
            .filter_map(|(body, serial)| match body {
                SourceBody::Fn(i) => Some((FnId::nth(*i as usize), *serial)),
                _ => None,
            })
            .collect();
        let (now, kept) = std::mem::take(&mut *locked(slot));
        Walks {
            now: now + 1,
            kept,
            slot,
            serials,
        }
    }

    /// The calls the kept walk of `f`'s body at `type_args` found.
    fn reuse(&mut self, f: FnId, type_args: &[Bound]) -> Option<Walked<'static>> {
        let serial = *self.serials.get(&f)?;
        let (calls, used) = self.kept.get_mut(&(serial, type_args.to_vec()))?;
        *used = self.now;
        Some(Walked {
            facts: NodeTypes::default(),
            calls: calls.clone(),
            lambda_bodies: Default::default(),
        })
    }

    fn keep(&mut self, f: FnId, type_args: &[Bound], w: &Walked) {
        if let Some(&serial) = self.serials.get(&f) {
            let kept = (w.calls.clone(), self.now);
            self.kept.insert((serial, type_args.to_vec()), kept);
        }
    }

    /// Drops every walk unused for [`WALK_STALE`] lowerings and hands the rest
    /// to the session's next lowering.
    fn close(mut self) {
        let now = self.now;
        self.kept.retain(|_, (_, used)| *used + WALK_STALE >= now);
        *locked(self.slot) = (now, self.kept);
    }
}

fn build<'a>(
    program: &'a Program,
    recorded: &std::sync::Arc<checker::Recorded>,
    ownership: &vyrn_frontend::own::Ownership,
    reuse: bool,
    given: &crate::stdrows::Given,
) -> Lowered<'a> {
    // Typing expanded every site a walk reads, so the lowering makes no
    // expansion tree, and its walks run on many threads.
    let _sealed = program.expansions.seal();
    let mut walks = (program.session.get())
        .filter(|_| reuse)
        .map(|s| Walks::open(recorded, &s.walks));
    let no_steps: Vec<Release> = Vec::new();
    let by_name = by_name(program);
    let decls = ownership.proto.types();

    // The roots are every non-generic function with a body, given or
    // written. An `extern` has none, and only the logic reads a logic
    // function's ([`Program::is_logic`]).
    let mut queue: VecDeque<(FnId, &Function, Vec<Bound>)> = (program.functions.iter())
        .enumerate()
        .filter(|(_, f)| f.type_params.is_empty() && !f.is_extern && !program.is_logic(f))
        .map(|(i, f)| (FnId::nth(i), f, Vec::new()))
        .collect();
    let mut seen = Seen {
        keys: (queue.iter())
            .map(|(_, f, _)| (f.name.clone(), String::new()))
            .collect(),
        copies: QuickMap::default(),
    };

    let mut instances: Vec<Instance<'a>> = Vec::new();
    let mut unresolved: Vec<Unresolved> = Vec::new();
    let mut lambda_bodies: NodeSet = Default::default();

    // Module state is the second root: an initializer instantiates generics
    // like any body. It is an expression, so it has no exit to place a release
    // at.
    let mut gw = Walk::new(recorded, program, QuickMap::default(), None);
    for g in &program.globals {
        gw.lines.push(g.line as u32);
        facts_expr(&g.init, &Default::default(), &mut gw);
        gw.lines.pop();
    }
    let globals = std::mem::take(&mut gw.facts);
    // Predicates, test and bench bodies, and projections are walked but their
    // calls are not followed ([`Lowered::predicates`]).
    let mut pw = Walk::new(recorded, program, QuickMap::default(), None);
    for d in &program.type_decls {
        if let Some(p) = &d.predicate {
            facts_expr(p, &Default::default(), &mut pw);
        }
    }
    let predicates = pw.facts;
    let id = |body| program.source_id(body);
    let place_fns: Vec<&Function> = (vyrn_frontend::project::all(program))
        .map(|(_, f)| f)
        .collect();
    let blocks: Vec<&vyrn_frontend::ast::Block> = (place_fns.iter())
        .map(|f| f.body.written().expect("a projection is written"))
        .chain(program.tests.iter().map(|t| &t.body))
        .chain(program.benches.iter().map(|b| &b.body))
        .collect();
    let mut facts = vyrn_frontend::par::in_parallel(
        &blocks,
        |b| b.stmts.len(),
        || (),
        |_, b| walk(recorded, program, b, QuickMap::default(), None).facts,
    )
    .into_iter();
    let places: Vec<PlaceBody<'a>> = ((0..).zip(place_fns).zip(&mut facts))
        .map(|((i, f), facts)| PlaceBody {
            func: f,
            id: id(SourceBody::Place(i)),
            facts,
        })
        .collect();
    let mut outside: Vec<OutsideBody<'a>> = Vec::new();
    for ((i, t), facts) in (0..).zip(&program.tests).zip(&mut facts) {
        outside.push(OutsideBody {
            id: id(SourceBody::Test(i)),
            name: format!("test@{i}"),
            block: &t.body,
            line: t.line,
            facts,
        });
    }
    for ((i, b), facts) in (0..).zip(&program.benches).zip(&mut facts) {
        outside.push(OutsideBody {
            id: id(SourceBody::Bench(i)),
            name: format!("bench@{i}"),
            block: &b.body,
            line: b.line,
            facts,
        });
    }
    follow(
        "<module state>",
        &gw.calls,
        &by_name,
        program,
        recorded,
        decls,
        &mut seen,
        &mut queue,
        &mut unresolved,
    );
    // An audited build's leak-check teardown drops every module-state binding
    // after `main`, so a generic declared release it reaches is
    // an instantiation. It is solved from the declared type, which the
    // teardown drops by; an unannotated global of such a type fails the gate
    // as a missing instantiation. Only an audited build emits the teardown.
    if vyrn_frontend::loader::audit_build(program.host.gen) {
        let mut teardown_calls: Vec<(String, QuickMap<String, Bound>)> = Vec::new();
        for g in &program.globals {
            let Some(gty) = &g.ty else { continue };
            let Some(vyrn_frontend::own::DropKind::Release(f, _)) =
                ownership.proto.release_kind(gty)
            else {
                continue;
            };
            let Some((_, target)) = by_name.get(f.as_str()) else {
                continue;
            };
            if target.type_params.is_empty() {
                continue;
            }
            let mut solved: QuickMap<String, Bound> = QuickMap::default();
            if let Some(p) = target.params.first() {
                vyrn_frontend::types::solve_param(&p.ty, gty, &mut solved);
            }
            teardown_calls.push((target.name.to_string(), solved));
        }
        follow(
            "<teardown>",
            &teardown_calls,
            &by_name,
            program,
            recorded,
            decls,
            &mut seen,
            &mut queue,
            &mut unresolved,
        );
    }

    let copies: Vec<(String, QuickMap<String, Bound>)> = copies(ownership, &by_name)
        .into_iter()
        .map(|(f, solved)| (f.to_string(), solved))
        .collect();
    follow(
        "<copies>",
        &copies,
        &by_name,
        program,
        recorded,
        decls,
        &mut seen,
        &mut queue,
        &mut unresolved,
    );

    // The walks run ahead of the worklist in waves. When `ahead` is empty, the
    // body just taken and every body queued behind it are walked at once, on
    // every thread; then each body's calls are followed in queue order, as one
    // thread would. `ahead` holds a walk for each of the first bodies in the
    // queue, so a body queued after the wave waits for the next one.
    let mut ahead: VecDeque<Walked> = VecDeque::new();
    let swaps = swaps::Patterns::of(program, |f| walk_of(recorded, program, f, &[], given).calls);
    let full = |u: &[Unresolved]| u.last().is_some_and(|u| u.why == Why::TooManyCopies);
    while let Some((func_id, func, type_args)) = queue.pop_front() {
        if full(&unresolved) {
            break;
        }
        let subst = subst_of(func, &type_args);
        let flat: QuickMap<String, Bound> = subst.clone().into_iter().collect();

        if ahead.is_empty() {
            let wave: Vec<_> = std::iter::once((func_id, func, &type_args[..]))
                .chain(queue.iter().map(|(id, f, args)| (*id, *f, &args[..])))
                .map(|(id, f, args)| {
                    (
                        id,
                        f,
                        args,
                        walks.as_mut().and_then(|ws| ws.reuse(id, args)),
                    )
                })
                .collect();
            let fresh = vyrn_frontend::par::in_parallel(
                &wave,
                |(_, f, _, kept)| match (kept, f.body.written()) {
                    (None, Some(b)) => b.stmts.len(),
                    _ => 0,
                },
                || (),
                |_, (_, f, args, kept)| {
                    kept.is_none()
                        .then(|| walk_of(recorded, program, f, args, given))
                },
            );
            for ((id, f, args, kept), fresh) in wave.into_iter().zip(fresh) {
                ahead.push_back(match (kept, fresh) {
                    (Some(w), _) => w,
                    // `fresh` holds a walk for every body `kept` does not.
                    (None, fresh) => {
                        let w = fresh.unwrap_or_else(|| walk_of(recorded, program, f, args, given));
                        if let Some(ws) = &mut walks {
                            ws.keep(id, args, &w);
                        }
                        w
                    }
                });
            }
        }
        let w = (ahead.pop_front()).expect("a wave walks the body that starts it");
        // `own` decides against the declaration; an engine emits against the
        // instance, so a step's type is substituted here.
        let releases: Vec<Release> = ownership
            .releases
            .get(&func_id)
            .unwrap_or(&no_steps)
            .iter()
            .map(|r| match &r.kind {
                DropKind::Deep(t) => Release {
                    kind: DropKind::Deep(substitute(t, &flat)),
                    ..r.clone()
                },
                DropKind::Release(f, t) => Release {
                    kind: DropKind::Release(f.clone(), substitute(t, &flat)),
                    ..r.clone()
                },
                _ => r.clone(),
            })
            .collect();

        let mut calls = w.calls;
        calls.extend(
            dispatched(&releases, &ownership.proto, &by_name)
                .into_iter()
                .map(|(f, s)| (f.to_string(), s)),
        );
        if !swaps.is_empty() && !swaps.states(func_id) {
            // An instance of a theorem's sides the limits refuse is a theorem not used.
            follow(
                &func.name,
                &swaps.met(&calls),
                &by_name,
                program,
                recorded,
                decls,
                &mut seen,
                &mut queue,
                &mut Vec::new(),
            );
        }
        follow(
            &func.name,
            &calls,
            &by_name,
            program,
            recorded,
            decls,
            &mut seen,
            &mut queue,
            &mut unresolved,
        );

        lambda_bodies.extend(w.lambda_bodies);
        instances.push(Instance {
            func,
            func_id,
            type_args,
            subst,
            facts: w.facts,
            releases,
            calls,
        });
    }

    if let Some(ws) = walks {
        ws.close();
    }
    if full(&unresolved) {
        // The program is refused, so no pass after this one builds the copies.
        instances.retain(|i| i.type_args.is_empty());
    }
    Lowered {
        instances,
        globals,
        predicates,
        unresolved,
        lambda_bodies,
        bodies: outside,
        places,
        recorded: recorded.clone(),
        source: program.source_names(),
    }
}

/// Every program function by name, with its id.
pub(crate) fn by_name(program: &Program) -> QuickMap<&str, (FnId, &Function)> {
    (program.functions.iter().enumerate())
        .map(|(i, f)| (f.name.as_str(), (FnId::nth(i), f)))
        .collect()
}

/// Every generic function but a logic one that `keep` admits, as one instance whose type
/// parameters stand for themselves, as the checker typed it. The typed judgment reads these;
/// no emitter does. Each instance walks its body, so a caller that reads a few passes `keep`.
pub fn as_written<'a>(
    program: &'a Program,
    ownership: &vyrn_frontend::own::Ownership,
    keep: impl Fn(FnId, &Function) -> bool,
) -> Vec<Instance<'a>> {
    let recorded = &ownership.record;
    (program.functions.iter().enumerate())
        .filter(|(_, f)| !f.type_params.is_empty() && !f.is_extern && !program.is_logic(f))
        .filter(|(i, f)| keep(FnId::nth(*i), f))
        // A given one was judged so in the load that wrote its rows.
        .filter_map(|(i, func)| Some((i, func, func.body.written()?)))
        .map(|(i, func, body)| {
            let func_id = FnId::nth(i);
            let type_args: Vec<Bound> = func.type_params.iter().map(|tp| tp.bound()).collect();
            let facts = walk(
                &recorded,
                program,
                body,
                QuickMap::default(),
                Some(&func.ret),
            )
            .facts;
            Instance {
                func,
                func_id,
                subst: (func.type_params.iter().map(|tp| tp.name.clone()))
                    .zip(type_args.iter().cloned())
                    .collect(),
                type_args,
                facts,
                releases: ownership
                    .releases
                    .get(&func_id)
                    .cloned()
                    .unwrap_or_default(),
                calls: Vec::new(),
            }
        })
        .collect()
}

/// The generic calls the language writes at this body's exits: a placed
/// [`DropKind::Release`] step calls a declared release, and a generic one is
/// instantiated at the step's receiver, solved by
/// [`vyrn_frontend::types::solve_param`] like a written call. A
/// [`DropKind::Deep`] step calls the release of each part that declares one,
/// as in `Array<Slots<String>>`, so its parts are walked for the same calls.
/// The lowering, not the emitter, owns the worklist.
pub(crate) fn dispatched<'f>(
    releases: &[Release],
    proto: &vyrn_frontend::declared::Owned,
    by_name: &QuickMap<&str, (FnId, &'f Function)>,
) -> Vec<(&'f str, QuickMap<String, Bound>)> {
    let mut out = Vec::new();
    let mut run = |f: &str, at: &Type| run_at(f, at, by_name, &mut out);
    for r in releases {
        match &r.kind {
            DropKind::Release(f, at) => run(f, at),
            DropKind::Deep(t) if proto.may_hold_generic_release(t) => {
                proto.parts(vyrn_frontend::declared::Walk::Release, t, &mut run);
            }
            _ => {}
        }
    }
    out
}

/// Adds to `out` the instance of the declared function `f` that a walk runs on a
/// value of `at`. A function that is not generic is a root of the worklist
/// already, and a value whose type does not say what it holds names no instance.
fn run_at<'f>(
    f: &str,
    at: &Type,
    by_name: &QuickMap<&str, (FnId, &'f Function)>,
    out: &mut Vec<(&'f str, QuickMap<String, Bound>)>,
) {
    let Some((_, target)) = by_name.get(f).filter(|(_, t)| !t.type_params.is_empty()) else {
        return;
    };
    let mut solved = QuickMap::default();
    if let Some(p) = target.params.first() {
        vyrn_frontend::types::solve_param(&p.ty, at, &mut solved);
    }
    let whole = (target.type_params.iter()).all(|p| solved.contains_key(&p.name));
    if whole && !out.iter().any(|(g, s)| *g == target.name && *s == solved) {
        out.push((target.name.as_str(), solved));
    }
}

/// The generic instances the program's copies run
/// ([`vyrn_frontend::own::Ownership::copied`]), the releases of its values
/// ([`vyrn_frontend::own::Ownership::owned`]), and the ones that check a `where`
/// rule ([`vyrn_frontend::own::Ownership::ruled`]). A function value names none: what
/// it captures is listed where the lambda is written.
fn copies<'f>(
    own: &vyrn_frontend::own::Ownership,
    by_name: &QuickMap<&str, (FnId, &'f Function)>,
) -> Vec<(&'f str, QuickMap<String, Bound>)> {
    let mut out: Vec<(&'f str, QuickMap<String, Bound>)> = Vec::new();
    for ty in &own.copied {
        (own.proto).parts(vyrn_frontend::declared::Walk::Copy, ty, &mut |f, at| {
            run_at(f, at, by_name, &mut out)
        });
    }
    for ty in &own.owned {
        (own.proto).parts(vyrn_frontend::declared::Walk::Release, ty, &mut |f, at| {
            run_at(f, at, by_name, &mut out)
        });
    }
    for ty in &own.ruled {
        let name = vyrn_frontend::types::decl_name(ty).expect("a declared type");
        run_at(&vyrn_frontend::ctor::ctor_name(name), ty, by_name, &mut out);
    }
    out
}

/// Whether `releases` or the copies of `own` dispatch to an instance of a generic
/// declared function that `had` does not spell, by [`Instance::spelling`]. A type
/// parameter [`dispatched`] leaves unsolved, or one solved to a type that still
/// names a parameter, spells no instance, so it counts as new.
pub(crate) fn dispatches_new(
    releases: &[Release],
    own: &vyrn_frontend::own::Ownership,
    by_name: &QuickMap<&str, (FnId, &Function)>,
    had: &vyrn_frontend::hash::QuickSet<Cow<str>>,
) -> bool {
    (dispatched(releases, &own.proto, by_name).iter())
        .chain(&copies(own, by_name))
        .any(|(name, solved)| {
            let params = &by_name[name].1.type_params;
            let args: Option<Vec<Bound>> = (params.iter())
                .map(|p| solved.get(&p.name).cloned())
                .collect();
            args.is_none_or(|args| !had.contains(spell(name, &args).as_str()))
        })
}

/// The `isSuccess` and `failure` twins of a `Fallible$Key$success` call: `?`
/// on a declared `Fallible` emits all three, and the checker records only
/// `success`. All are the same impl at the same instantiation.
fn fallible_twins(callee: &str) -> impl Iterator<Item = String> + '_ {
    let fallible = vyrn_frontend::prelude::Role::Fallible;
    let key = vyrn_frontend::types::impl_method_key(callee, fallible.name(), fallible.member(1));
    (key.into_iter()).flat_map(move |key| {
        [0, 2].map(|m| {
            vyrn_frontend::types::impl_method_name(fallible.name(), key, fallible.member(m))
        })
    })
}

/// The role whose member a call of the builtin `internal` runs on its first
/// argument where that argument's type has an impl: a row's own role, and
/// `Show` for the builtins that render their argument.
pub(crate) fn argument_role(internal: &str) -> Option<vyrn_frontend::prelude::Role> {
    use vyrn_frontend::prelude::{builtin, intrinsic_op, row_role, Role, Spec};
    row_role(internal).or_else(|| {
        let op = || intrinsic_op(internal).map(|op| &op.spec);
        let spec = builtin(internal).and_then(|b| b.spec.as_ref()).or_else(op);
        let renders = spec.is_some_and(|s| matches!(s, Spec::Renders(_)));
        renders.then_some(Role::Show)
    })
}

/// Solves each parameter `B.SIZE` of `target` from what `solved` gives `B` ([`const_of`]). No
/// argument's type names such a parameter.
pub(crate) fn solve_consts(
    target: &Function,
    impls: &vyrn_frontend::types::Impls,
    decls: &dyn vyrn_frontend::types::Decls,
    solved: &mut QuickMap<String, Bound>,
) {
    for p in &target.type_params {
        if let Some(size) = const_of(&p.name, |o| solved.get(o), impls, decls) {
            solved.insert(p.name.clone(), size);
        }
    }
}

/// What the parameter `p` is if it is a `B.SIZE` and `of` gives `B`: the constant that the impl of
/// `B`'s type binds ([`vyrn_frontend::types::Impls::assoc_const`]), or the caller's own `C.SIZE` if
/// `B` is the caller's parameter `C`.
fn const_of<'b>(
    p: &str,
    of: impl Fn(&str) -> Option<&'b Bound>,
    impls: &vyrn_frontend::types::Impls,
    decls: &dyn vyrn_frontend::types::Decls,
) -> Option<Bound> {
    use vyrn_frontend::norm::Norm;
    let (owner, name) = p.split_once('.')?;
    Some(Bound::Const(match of(owner)? {
        Bound::Type(Type::Param(c)) => Norm::param(format!("{c}.{name}")),
        Bound::Type(t) => Norm::lit(impls.assoc_const(t, name, decls)?.ok()?),
        _ => return None,
    }))
}

/// The type arguments of `target`, an impl member, at a call whose
/// arguments, the receiver first, have the types `args` and whose result
/// has the type `ret`.
pub(crate) fn member_args<'t>(
    target: &Function,
    args: impl IntoIterator<Item = Option<Cow<'t, Type>>>,
    ret: Option<&Type>,
    checked: &[(String, Bound)],
    decls: &dyn vyrn_frontend::types::Decls,
) -> QuickMap<String, Bound> {
    use vyrn_frontend::types::{solve_param, taken_as};
    // No argument's type names a constructor parameter alone (`traverse`'s
    // `G` stands under a function's result), so each takes the checker's
    // solution of the protocol member's, the k-th for the k-th.
    let ctors = checked.iter().filter(|(_, b)| matches!(b, Bound::Ctor(_)));
    let own = (target.type_params.iter()).filter(|p| p.kind == vyrn_frontend::ast::Kind::Ctor);
    let mut solved: QuickMap<String, Bound> = own
        .zip(ctors)
        .map(|(p, (_, b))| (p.name.clone(), b.clone()))
        .collect();
    // `G<B>` under `G = Option<_>` is `Option<B>`, which binds `B`.
    let ctors = solved.clone();
    let applied =
        |t: &Type| (!ctors.is_empty()).then(|| vyrn_frontend::types::substitute(t, &ctors));
    for (p, a) in target.params.iter().zip(args) {
        if let Some(a) = a {
            let bound = applied(&p.ty);
            let p = bound.as_ref().unwrap_or(&p.ty);
            solve_param(p, &taken_as(p, &a, decls), &mut solved);
        }
    }
    if let Some(r) = ret {
        solve_param(
            applied(&target.ret).as_ref().unwrap_or(&target.ret),
            r,
            &mut solved,
        );
    }
    // A parameter no argument fixes, an order's or one the body alone names,
    // is the call's to write. The member's own parameters are its last, and
    // the checker's solution ends with them.
    let declared = (target.type_params.iter()).filter(|p| !p.name.contains('.'));
    let given = checked.iter().filter(|(p, _)| !p.contains('.'));
    for (p, (_, b)) in declared.rev().zip(given.rev()) {
        solved.entry(p.name.clone()).or_insert_with(|| b.clone());
    }
    solved
}

/// What the worklist has queued.
struct Seen {
    keys: vyrn_frontend::hash::QuickSet<(vyrn_frontend::ast::Name, String)>,
    /// How many lists of type arguments each generic function has in `keys`.
    copies: QuickMap<FnId, usize>,
}

/// Turns the generic calls one body made into instantiations on the worklist,
/// for every root.
#[allow(clippy::too_many_arguments)]
fn follow<'a>(
    caller: &str,
    calls: &[(String, QuickMap<String, Bound>)],
    by_name: &QuickMap<&str, (FnId, &'a Function)>,
    program: &Program,
    recorded: &checker::Recorded,
    decls: &QuickMap<String, vyrn_frontend::ast::TypeDecl>,
    seen: &mut Seen,
    queue: &mut VecDeque<(FnId, &'a Function, Vec<Bound>)>,
    unresolved: &mut Vec<Unresolved>,
) {
    // A call to a `Fallible` impl's `success` also calls its `isSuccess` and
    // its `failure`, which the worklist follows first.
    let twinned = (calls.iter()).flat_map(|(c, s)| {
        let twins = fallible_twins(c).map(move |t| (Cow::Owned(t), s));
        twins.chain([(Cow::Borrowed(c.as_str()), s)])
    });
    for (callee, solved) in twinned {
        let callee: &str = &callee;
        let mut stop = |why, line, args: Vec<Bound>| {
            unresolved.push(Unresolved {
                caller: caller.to_string(),
                callee: callee.to_string(),
                line,
                args,
                why,
            })
        };
        let Some(&(id, target)) = by_name.get(callee) else {
            // A generic seeded builtin (`@join`, `close`, `fromArray`) or
            // intrinsic (`print`, `std/runtime/memory`'s `adopt`) records a solution like a user call, but
            // its row is a signature with no body to instantiate.
            // A protocol member a bound dispatches has no body either: the walk
            // follows the impl member it runs ([`Walk::dispatched`]).
            if vyrn_frontend::prelude::signature(callee).is_some()
                || program.intrinsics().iter().any(|f| f.name == callee)
                || (program.protocols.iter()).any(|p| p.methods.iter().any(|m| m.name == callee))
                || (vyrn_frontend::prelude::PROTOCOLS.iter())
                    .filter(|p| {
                        vyrn_frontend::prelude::protocol_named(&program.protocols, p.name).is_some()
                    })
                    .any(|p| p.members.iter().any(|m| m.name == callee))
            {
                continue;
            }
            stop(Why::NotAFunction, 0, Vec::new());
            continue;
        };
        if target
            .type_params
            .iter()
            .any(|p| !solved.contains_key(&p.name))
        {
            stop(Why::UnsolvedParameter, target.line, Vec::new());
            continue;
        }
        let mut next: Vec<Bound> = (target.type_params.iter())
            .map(|p| solved[&p.name].clone())
            .collect();
        share(recorded, program, target, &mut next);
        // Polymorphic recursion (`f<T>` calling `f<P<T>>`) has no fixed point;
        // without this bound the worklist never ends
        // (`examples/polyrecursion.vyrn`).
        if next.iter().filter_map(Bound::ty).any(|t| {
            type_depth(t) > MONO_DEPTH_LIMIT || expanded_size(t, decls, MONO_SIZE_LIMIT).is_none()
        }) {
            stop(Why::PastTheLimit, target.line, next);
            continue;
        }
        let key = (
            target.name.clone(),
            next.iter()
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        if seen.keys.contains(&key) || program.is_logic(target) {
            continue;
        }
        if !next.is_empty() {
            let copies = seen.copies.entry(id).or_default();
            if *copies == MONO_COPIES_LIMIT {
                stop(Why::TooManyCopies, target.line, next);
                return;
            }
            *copies += 1;
        }
        seen.keys.insert(key);
        queue.push_back((id, target, next));
    }
}

/// Checks the form's structural invariants and returns one sentence per
/// violation: instances in order, concrete, and typed without `<type error>`.
/// It runs on the corpus gate and in the
/// `debug_assert` in [`core::augment`]. It does not re-derive types, which
/// would be a second derivation.
pub fn lint(l: &Lowered) -> Vec<String> {
    let mut bad = Vec::new();
    let mut prev: Option<(String, vyrn_frontend::ast::Name, Cow<str>)> = None;
    for i in &l.instances {
        let key = (i.module().to_string(), i.func.name.clone(), i.spelling());
        if let Some(p) = &prev {
            if *p > key {
                bad.push(format!(
                    "instances are out of order: `{}` follows `{}`",
                    key.2, p.2
                ));
            }
        }
        prev = Some(key);

        if i.type_args.len() != i.func.type_params.len() {
            bad.push(format!(
                "{}: {} type arguments for {} type parameters",
                i.spelling(),
                i.type_args.len(),
                i.func.type_params.len()
            ));
        }
        for (tp, a) in i.func.type_params.iter().zip(&i.type_args) {
            // A shared constant stays open: the body reads its hidden argument.
            let open = a.norm().and_then(|n| n.as_param()) == Some(&tp.name);
            if !open && vyrn_frontend::types::bound_mentions_param(a) {
                bad.push(format!(
                    "{}: type argument `{a}` still names a type parameter \u{2014} an \
                     instance is concrete or it is not an instance",
                    i.spelling()
                ));
            }
        }
        let concrete = [&i.facts.types, &i.facts.produced];
        for (e, line) in &i.facts.exprs {
            let key = e.id();
            for t in concrete.iter().filter_map(|m| m.get(&key)) {
                if matches!(t, Type::Err) {
                    bad.push(format!(
                        "{} @{line}: the {} is typed `<type error>`, and a \
                         program the typed judgment accepts has none",
                        i.spelling(),
                        kind(e)
                    ));
                }
                if mentions_param(t) {
                    bad.push(format!(
                        "{} @{line}: the {} is typed `{t}`, which still names a type \
                         parameter after substitution",
                        i.spelling(),
                        kind(e)
                    ));
                }
            }
        }
        // A release step is not checked for concreteness; see
        // `Instance::releases`.
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(src: &str) -> Program {
        let mut p = vyrn_frontend::check(src).expect("the fixture checks");
        // The type check alone: the kernel refuses `id`'s return of a `read`
        // parameter, and these tests are about the lowering.
        let (diags, _, _, _) = vyrn_frontend::check_and_synthesize(&mut p, None, None);
        assert!(diags.is_empty(), "{diags:?}");
        p
    }

    #[test]
    fn a_generic_is_lowered_once_per_instantiation_with_concrete_types() {
        let src = "fn id<T>(x: T) -> T {\n    return x\n}\n\nfn main() -> Int64 {\n    \
                   let a: Int64 = id(1)\n    let b: String = id(\"s\")\n    \
                   print(b)\n    return a\n}\n";
        let p = program(src);
        let l = lower(&p);
        let spelled: Vec<String> = l
            .instances
            .iter()
            .map(|i| i.spelling().into_owned())
            .collect();
        assert_eq!(spelled, vec!["id<Int64>", "id<String>", "main"]);
        assert!(lint(&l).is_empty(), "{:?}", lint(&l));

        // The body is `return x`, and `x` is the parameter: concrete in each
        // instance, which is what monomorphizing before the split buys.
        for (inst, want) in l.instances.iter().zip([Type::Int, Type::string()]) {
            let tys: Vec<&Type> = inst
                .facts
                .exprs
                .iter()
                .filter_map(|(e, _)| inst.facts.types.get(&e.id()))
                .collect();
            assert_eq!(tys, vec![&want], "{}", inst.spelling());
        }
    }

    /// [A16]: a node carries what the value HAS and what it must END UP as.
    /// `1` under an `Int32` destination is the smallest program where they
    /// are two.
    #[test]
    fn a_literal_under_a_sized_destination_carries_both_types() {
        let p =
            program("fn main() -> Int64 {\n    let a: Int32 = 1\n    let b = 2\n    return 0\n}\n");
        let l = lower(&p);
        let f = &l.instances[0].facts;
        let pairs: Vec<(String, String)> = f
            .exprs
            .iter()
            .filter(|(e, _)| matches!(e, Expr::Int(_, _)))
            .map(|(e, _)| {
                let key = e.id();
                (f.produced[&key].to_string(), f.types[&key].to_string())
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("Int64".to_string(), "Int32".to_string()),
                ("Int64".to_string(), "Int64".to_string()),
                ("Int64".to_string(), "Int64".to_string()),
            ]
        );
    }

    #[test]
    fn the_lint_refuses_an_instance_that_is_not_concrete() {
        let p = program("fn main() -> Int64 {\n    return 0\n}\n");
        let mut l = lower(&p);
        l.instances[0]
            .type_args
            .push(Bound::Type(Type::Param("T".into())));
        assert!(!lint(&l).is_empty());
    }
}
