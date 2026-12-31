//! Theorems: each theorem of the root module and the logic functions it
//! reads, as logic kernel terms, proved by its tactics ([`vyrn_prove`]) and
//! added to the kernel, whose acceptance alone counts.
//!
//! A logic function's body is `return e`, where `e` is built from its
//! parameters, literals, constructors, calls of logic functions, `+` and `*`
//! through `Add` and `Mul` impls, and `match` on a parameter whose arms call
//! the function again only on a field of the arm's constructor, with every
//! other argument its own parameter: the type's recursor, with the
//! recursive call as the induction hypothesis. A literal `n` at type `T` is
//! `T.fromNat(n)`, and an order operator on `T` is an equation of `T`'s
//! `less` ([`order`]), each by the type's impl. A declaration the prover's
//! image ([`PROVE`]) already holds is read from it: the kernel decides that
//! the program's source is definitionally the image's.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use vyrn_frontend::ast::{self, BinOp, Expr, Function, Program, Stmt, Type};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::movecheck;
use vyrn_frontend::prelude::Role;
use vyrn_frontend::rules::{Hole, Rule};
use vyrn_frontend::symbols::{After, ShownGoal, TacticGoals, TheoremNote, TheoremState};
use vyrn_logic::{image, Decl, Env, ExprId, Hint, Kind, Level, LevelId, Name, Session};
use vyrn_prove::{Metas, Open, Seen};

/// What the tactics read, as the image of it the kernel checked: [`PROOFS`]
/// with each theorem by its statement alone, less the lemmas only std/arith's
/// own proofs cite. Loaded only for a program with a theorem.
static PROVE: &[u8] = include_bytes!("../../vyrn-logic/logic/prove.image");

/// std/arith with what it reads, proved from their Vyrn source:
/// loaded in place of [`PROVE`] where proof terms are read, to export them or
/// to list their axioms.
static PROOFS: &[u8] = include_bytes!("../../vyrn-logic/logic/proofs.image");

/// What the theorems of [`PROVE`] take by their bounds, and what each type
/// proved there gives them ([`vyrn_prove::Dicts::text`]).
static LAWS: &str = include_str!("../../vyrn-logic/logic/prove.laws");

/// std/logic proved from its Vyrn source.
static LOGIC: &[u8] = include_bytes!("../../vyrn-logic/logic/logic.image");

/// The logic the theorems of the module `root` are proved in: `held`, which
/// is [`PROVE`] or [`PROOFS`], or where `root` is one of the modules they
/// hold, whose own source may differ from it, what that module is proved on:
/// [`LOGIC`], and nothing for std/logic itself.
fn ground(root: &str, held: &[u8]) -> Env {
    if root == vyrn_logic::LOGIC {
        return Env::default();
    }
    let env = image::load(held).expect("the image is one vyrn_logic::image wrote");
    let own = |c: &vyrn_logic::Const| {
        let n = env.store.show_name(c.name);
        n.strip_prefix(root).is_some_and(|r| r.starts_with('.'))
    };
    if root == ROOT || !env.consts().iter().any(own) {
        return env;
    }
    image::load(LOGIC).expect("the image is one vyrn_logic::image wrote")
}

/// The kernel path of a root module outside std.
const ROOT: &str = "root";

/// What a program's own module paths start with in the logic. Without it a
/// file `Nat.vyrn` that declares `add` would name it `Nat.add`, which the
/// kernel computes as Lean's addition, and a file `std/logic.vyrn` of a
/// program would name std's declarations.
const LOCAL: &str = "local";

/// The type declarations of `program` as the logic reads them: a union of
/// records is its sum, and a member's record the case, in the order the
/// declaration writes them, so `Zero | Succ` is the inductive with `Zero`
/// first.
fn summed(program: &Program) -> Vec<Cow<'_, ast::TypeDecl>> {
    let index = vyrn_frontend::types::decl_index(&program.type_decls);
    let sum = |d: &ast::TypeDecl| {
        let ms = vyrn_frontend::types::written_cases(&d.base, &index)?;
        Some(ast::TypeDecl {
            base: vyrn_frontend::types::sum_of_cases(&ms, &index),
            ..d.clone()
        })
    };
    (program.type_decls.iter())
        .map(|d| match d.base {
            Type::Union(_) => sum(d).map_or(Cow::Borrowed(d), Cow::Owned),
            _ => Cow::Borrowed(d),
        })
        .collect()
}

/// Whether `d` declares the cases of its base: a union [`summed`] or an ambient
/// sum's own declaration, and no alias of one, as `type R = Option<Nat>`.
fn declares_cases(d: &ast::TypeDecl) -> bool {
    matches!(&d.base, Type::Enum(vs)
        if vyrn_frontend::sums::of_variants(vs).is_none_or(|s| s.name == d.name))
}

/// Every theorem of `program` its tactics do not prove, as a refusal at the
/// theorem's name, and where `traced`, the goals at each tactic and arm.
///
/// The editor's judgment memo serves a traced theorem whose key it holds
/// ([`movecheck::proof_keys`]), unless a theorem it does not hold cites it:
/// the citing proof reads the cited theorem's declaration in the logic.
pub fn check(program: &Program, traced: bool) -> (Vec<Diagnostic>, Vec<TacticGoals>) {
    let by_rules = |f: &&Function| f.rules.is_some() && f.module.is_none();
    let ruled: Vec<&Function> = program.functions.iter().filter(by_rules).collect();
    if program.theorems.is_empty() && ruled.is_empty() {
        return Default::default();
    }
    let decls = summed(program);
    let _p = vyrn_frontend::prof::phase("theorems");
    let memo = traced
        .then(|| movecheck::Judgments::open(program))
        .flatten();
    let keys = memo.as_ref().map(|_| movecheck::proof_keys(program));
    let mut held = memo.as_ref().map(|m| m.take_proofs()).unwrap_or_default();
    let mut served: Vec<Option<movecheck::Proved>> = (0..program.theorems.len())
        .map(|i| held.remove(keys.as_ref()?.get(i)?))
        .collect();
    for i in (0..served.len()).rev().filter(|_| memo.is_some()) {
        if served[i].is_none() {
            for j in movecheck::cited(program, i) {
                served[j] = None;
            }
        }
    }
    let mut e = None;
    let (mut diags, mut goals, mut kept) = (Vec::new(), Vec::new(), HashMap::new());
    for f in ruled {
        let e = e.get_or_insert_with(|| Elab::new(program, &decls, PROVE));
        if let Err(why) = e.func(f) {
            let rule = vyrn_frontend::rule!(PropByRules, name = f.name, why);
            let end = f.col + f.name.as_str().len();
            diags.push(Diagnostic::refusal(f.line, f.col, "check", rule).at(f.col, end));
        }
    }
    for (i, t) in program.theorems.iter().enumerate() {
        let by = t.line as isize;
        let was_served = served[i].is_some();
        let proved = match served[i].take() {
            Some(p) => p.moved(by),
            None => {
                let e = e.get_or_insert_with(|| Elab::new(program, &decls, PROVE));
                let mut goals = Vec::new();
                let refusal = e.judge(t, traced, &mut goals);
                movecheck::Proved { refusal, goals }
            }
        };
        if let (Some(m), Some(ks)) = (&memo, &keys) {
            m.tally(was_served);
            kept.insert(ks[i], proved.clone().moved(-by));
        }
        diags.extend(proved.refusal);
        goals.extend(proved.goals);
    }
    if let Some(m) = memo {
        m.put_proofs(kept);
    }
    (diags, goals)
}

/// How [`check`] left each theorem of `program`, where `refused` is what it
/// answered.
pub fn notes(program: &Program, refused: &[Diagnostic]) -> Vec<TheoremNote> {
    let mut cited = vec![0; program.theorems.len()];
    for i in 0..cited.len() {
        for j in movecheck::cited(program, i) {
            cited[j] += 1;
        }
    }
    (program.theorems.iter().zip(cited))
        .map(|(t, cited)| {
            let name = program.spellings.written(t.name.as_str()).to_string();
            let of_it = |d: &Diagnostic| match &d.rule {
                Some(Rule::TheoremUnproved { name, .. }) => {
                    matches!(name, Hole::Text(n) if n == t.name.as_str())
                }
                _ => false,
            };
            let unproved = refused.iter().any(of_it);
            let state = match (unproved, t.is_intrinsic) {
                (true, _) => TheoremState::Refused,
                (false, true) => TheoremState::Axiom,
                (false, false) => TheoremState::Proved,
            };
            TheoremNote {
                line: t.line,
                name,
                state,
                cited,
            }
        })
        .collect()
}

/// The axioms the theorem `t` of `program` rests on, sorted, as Lean's
/// `#print axioms`: each axiom a declaration reaches from its statement and
/// proof, through the types and values of what they name.
///
/// # Errors
///
/// The refusal of `t` where its tactics do not prove it.
pub fn axioms(program: &Program, t: &ast::Theorem) -> Result<Vec<String>, Diagnostic> {
    let own = |of: &ast::Theorem| std::ptr::eq(of, t);
    let last = program.theorems.iter().position(own);
    let decls = summed(program);
    let mut e = Elab::new(program, &decls, PROOFS);
    // The theorems before `t` are those it may cite.
    for (i, before) in program.theorems.iter().enumerate() {
        let refused = e.judge(before, false, &mut Vec::new());
        if Some(i) == last {
            refused.map_or(Ok(()), Err)?;
            break;
        }
    }
    let root = e.theorem_name(t);
    let st = &e.env.store;
    let (mut named, mut walked) = (HashSet::new(), HashSet::new());
    let mut todo = vec![root];
    let mut out = BTreeSet::new();
    while let Some(n) = todo.pop() {
        let Some(c) = e.env.get(n).filter(|_| named.insert(n)) else {
            continue;
        };
        let mut terms = vec![c.ty];
        match &c.kind {
            Kind::Axiom => {
                out.insert(st.show_name(n));
            }
            Kind::Def { value, .. } | Kind::Theorem { value } | Kind::Opaque { value } => {
                terms.push(*value)
            }
            Kind::Inductive { ctors, .. } => todo.extend(ctors.iter()),
            _ => {}
        }
        while let Some(x) = terms.pop() {
            if !walked.insert(x) {
                continue;
            }
            match st.node(x) {
                vyrn_logic::Expr::Const(k, _) => todo.push(k),
                vyrn_logic::Expr::App(a, b)
                | vyrn_logic::Expr::Lam(a, b)
                | vyrn_logic::Expr::Pi(a, b) => terms.extend([a, b]),
                vyrn_logic::Expr::Let(a, b, v) => terms.extend([a, b, v]),
                vyrn_logic::Expr::Proj(_, _, a) => terms.push(a),
                _ => {}
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// Writes every theorem of `program` and each declaration it reaches, those
/// of std/logic's export included, in Lean's export format
/// ([`vyrn_logic::export::write`]), so a checker independent of the logic
/// kernel can re-check them. Answers what it wrote.
///
/// # Errors
///
/// The refusal of the first theorem its tactics do not prove, or the
/// writer's error as text.
pub fn export(
    program: &Program,
    out: &mut impl std::io::Write,
) -> Result<vyrn_logic::export::Written, String> {
    let decls = summed(program);
    let mut e = Elab::new(program, &decls, PROOFS);
    for t in &program.theorems {
        if let Some(refusal) = e.judge(t, false, &mut Vec::new()) {
            return Err(refusal.message);
        }
    }
    let roots: Vec<Name> = (program.theorems.iter())
        .map(|t| e.theorem_name(t))
        .collect();
    vyrn_logic::export::write(&e.env, &roots, out).map_err(|e| e.to_string())
}

/// The logic of `program`'s theorems, with the root read as
/// the module `path` (`std.mapmodel`): each declaration's kernel name is
/// `path` and its written name, as where a program imports the root. The
/// compiler's own uses of a std module's theorems read them from here.
///
/// # Errors
///
/// The refusal of the first theorem its tactics do not prove.
pub fn library(program: &Program, path: &str) -> Result<vyrn_logic::Env, String> {
    library_laws(program, path).map(|l| l.0)
}

/// [`library`], and what its theorems take by their bounds with what each
/// type gives them, as [`vyrn_prove::Dicts::text`].
///
/// # Errors
///
/// The refusal of the first theorem its tactics do not prove.
pub fn library_laws(program: &Program, path: &str) -> Result<(vyrn_logic::Env, String), String> {
    let decls = summed(program);
    let mut e = Elab::new(program, &decls, PROOFS);
    e.root = path.into();
    e.env = ground(path, PROOFS);
    for t in &program.theorems {
        if let Some(refusal) = e.judge(t, false, &mut Vec::new()) {
            return Err(refusal.message);
        }
    }
    e.arithmetic();
    let laws = e.dicts.text(&e.env.store);
    Ok((e.env, laws))
}

/// Each step of `steps`, under the case `case`, in the preorder
/// [`vyrn_prove::Seen`] counts from 1, with its case: the script's 0th tactic
/// introduces the parameters, and no step spells it.
fn preorder<'t>(
    steps: &'t [ast::TacticAt],
    case: &str,
    out: &mut Vec<(&'t ast::TacticAt, String)>,
) {
    for s in steps {
        out.push((s, case.to_string()));
        if let ast::Tactic::Induction(_, arms) | ast::Tactic::Cases(_, arms) = &s.tactic {
            for a in arms {
                preorder(&a.tactics, &format!("{case}.{}", a.ctor), out);
            }
        }
    }
}

/// What a term's locals are called where it is shown.
#[derive(Clone)]
struct Shown {
    locals: Vec<(ExprId, String)>,
    /// The locals that are types.
    types: Vec<ExprId>,
    /// The names of the binders around the term, the innermost last.
    bound: Vec<String>,
}

impl Shown {
    /// A name nothing here has, and these names under a binder of it.
    fn under(&self) -> (String, Shown) {
        let taken = |n: &String| self.bound.contains(n) || self.locals.iter().any(|(_, m)| m == n);
        let letters = || "xyzuvw".chars();
        let mut names = letters()
            .map(String::from)
            .chain((1..).flat_map(|i| letters().map(move |c| format!("{c}{i}"))));
        let var = names.find(|n| !taken(n)).expect("the names have no end");
        let mut inner = self.clone();
        inner.bound.push(var.clone());
        (var, inner)
    }
}

/// Calls `f` with each name `steps` bind: an `intro`'s and an arm's.
fn binds(steps: &[ast::TacticAt], f: &mut dyn FnMut(&str)) {
    for s in steps {
        match &s.tactic {
            ast::Tactic::Intro(names) => names.iter().for_each(|n| f(n)),
            ast::Tactic::Induction(_, arms) | ast::Tactic::Cases(_, arms) => {
                for a in arms {
                    a.names.iter().for_each(|n| f(n));
                    binds(&a.tactics, f);
                }
            }
            _ => {}
        }
    }
}

type Res<T> = Result<T, String>;

/// Why a theorem is not proved: its statement or a function it reads has no
/// meaning in the logic, or its tactics leave a goal open.
enum Fail {
    Elab(String),
    Open(vyrn_prove::Unsolved),
}

impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail::Elab(why)
    }
}

/// The protocol and member an operator calls on a logic type: `+` is
/// `Add`'s `add`, and `<` is `Ord`'s `less`, whose equation a claim reads
/// ([`order`]). The elaborator and the printer read this one table.
fn op_member(op: BinOp) -> Option<(&'static str, &'static str)> {
    let o = vyrn_frontend::prelude::operator(ast::Sign::Bin(op))?;
    (!o.swap && !o.negate && o.protocol != Role::Eq.name()).then_some((o.protocol, o.member))
}

/// The logic's constant for a connective of propositions; `""` for `==>`,
/// which is a function type. The elaborator and the printer read this one
/// table.
fn connective(op: BinOp) -> Option<&'static str> {
    match op {
        BinOp::And => Some(vyrn_logic::AND),
        BinOp::Or => Some(vyrn_logic::OR),
        BinOp::Implies => Some(""),
        _ => None,
    }
}

/// The equation of `Ord`'s `less` an order operator is: whether `less` takes
/// the operands swapped, and what it answers. `x <= y` is `y.less(x) ==
/// false`. The elaborator and the printer read this one table.
fn order(op: BinOp) -> Option<(bool, bool)> {
    let o = vyrn_frontend::prelude::operator(ast::Sign::Bin(op))?;
    (o.protocol == Role::Ord.name()).then_some((o.swap, !o.negate))
}

/// The connectives [`connective`] answers.
const CONNECTIVES: [BinOp; 3] = [BinOp::And, BinOp::Or, BinOp::Implies];

/// The operators [`op_member`] answers.
const OPS: [BinOp; 3] = [BinOp::Add, BinOp::Mul, BinOp::Lt];

/// The most types [`Elab::compares`] looks at in one type.
const COMPARED: usize = 1 << 10;

struct Elab<'a> {
    program: &'a Program,
    /// The program's type declarations ([`summed`]).
    decls: &'a [Cow<'a, ast::TypeDecl>],
    env: Env,
    /// Each logic function elaborated, by its linked name.
    fns: HashMap<String, Sig>,
    /// Each std/logic type elaborated, by its inductive: its linked name.
    types: HashMap<Name, String>,
    /// Each declaration declared, by its address, and its inductive.
    declared: HashMap<*const ast::TypeDecl, Name>,
    /// Each module's path in kernel names, by its key.
    paths: std::cell::RefCell<HashMap<Option<ast::Name>, std::rc::Rc<str>>>,
    /// The types whose laws of `==` [`Elab::lawful`] is proving: a law
    /// states `==` on the type, which has none until then.
    deciding: Vec<Name>,
    /// What a bound gives a type parameter's local: each member and theorem
    /// by its name.
    granted: HashMap<ExprId, Vec<(String, ExprId)>>,
    /// The bounds of the theorem last given to the prover, which its goals
    /// show.
    stated: ast::Bounds,
    /// The propositions whose rules are being read, each with the local it
    /// is until then.
    reading: Vec<(ExprId, String)>,
    /// The propositions by rules a premise check is within.
    ruling: Vec<ExprId>,
    /// The claims [`Elab::over_waiting`] has looked in.
    waited: std::collections::HashSet<ExprId>,
    /// The terms [`Elab::over_claims`] has met. A claim among them may wait
    /// for an argument, and is then still to look in.
    met: std::collections::HashSet<ExprId>,
    /// What each function and theorem takes by its bounds, and what each
    /// type has to give.
    dicts: vyrn_prove::Dicts,
    /// The type parameters of the theorem being proved.
    bounded: Vec<String>,
    /// The names it or a tactic of it binds that a theorem or a function
    /// also has: where one is in scope, a tactic names it.
    shadows: Vec<String>,
    /// Each impl [`Elab::provide`] read, by its address.
    provided: Vec<*const ast::ImplBlock>,
    /// How many of `types` there were when `dicts` last read [`LAWS`].
    counted: usize,
    /// The type key of the impl whose theorem is being proved: a tactic's
    /// `Self.m` names its member.
    me: Option<String>,
    /// The module of the theorem whose tactics are read, `None` for the root.
    within: Option<ast::Name>,
    /// Each program function the logic made opaque, by its linked name, and
    /// why its body has no meaning there.
    opaque: HashMap<String, String>,
    /// The root's module path: `root`, or the module [`library`] reads it as.
    root: std::rc::Rc<str>,
    /// The std root: a module under it is named by its std path.
    std: Option<String>,
    /// `root` interned, once a theorem is named.
    root_name: Option<Name>,
    /// Whether [`Elab::found`] has run.
    founded: bool,
    /// The type of each local the elaboration made: `FVar(i)` has type
    /// `lctx[i]`, in every session, across the declarations added between.
    lctx: Vec<ExprId>,
    /// The universe parameters made for the constants instantiated so far.
    fresh: u64,
    /// The logic functions being elaborated, outermost first. A call of one
    /// is a recursion outside its structural `match`.
    open: Vec<String>,
}

/// A logic function's constant at its own universe parameters, one per type
/// parameter, and how many type parameters lead its parameters.
#[derive(Clone, Copy)]
struct Sig {
    c: ExprId,
    types: usize,
}

/// The names in scope of an expression: each local and its term, and the
/// recursion being elaborated, if any.
#[derive(Clone, Default)]
struct Scope<'s> {
    locals: Vec<(String, ExprId)>,
    /// Each type parameter and its local, of type `Type u`.
    types: Vec<(String, ExprId)>,
    /// The type being declared, by its Vyrn name, as its inductive applied
    /// to its parameters: a field of that type is a recursive one.
    declaring: Vec<(String, ExprId)>,
    rec: Option<&'s Rec>,
}

/// A structural recursion: the function's name, its parameters' names, the
/// one it recurses on, those some recursive call changes, which the motive
/// generalizes, and each field local of the matched constructor with its
/// induction hypothesis.
struct Rec {
    name: String,
    params: Vec<String>,
    on: usize,
    general: Vec<usize>,
    ihs: Vec<(ExprId, ExprId)>,
}

impl Scope<'_> {
    /// The names a signature or a theorem of `p` reads: `Self` and each
    /// associated type are `me`.
    fn of(p: &ast::ProtocolDecl, me: ExprId) -> Self {
        let own = [ast::SELF.to_string()];
        Scope {
            types: (own
                .into_iter()
                .chain(p.assoc.iter().map(|(a, _)| a.clone())))
            .map(|n| (n, me))
            .collect(),
            ..Scope::default()
        }
    }
}

/// What [`Elab::open_types`] opened: each universe, each local with its
/// name, and which locals a caller fills by its own type.
#[derive(Default)]
struct Opened {
    levels: Vec<Name>,
    xs: Vec<ExprId>,
    names: Vec<String>,
    given: Vec<vyrn_prove::Given>,
}

impl<'a> Elab<'a> {
    /// An elaboration of `program`'s theorems over std/logic's export.
    fn new(program: &'a Program, decls: &'a [Cow<'a, ast::TypeDecl>], held: &[u8]) -> Elab<'a> {
        // A std module checked on its own is named by its std path, as when
        // a program imports it: std/logic's `Nat` is `std.logic.Nat`.
        // The loader's std root holds the std/logic it linked, which the
        // playground keeps in memory.
        let std = match &program.logic {
            Some(Some(m)) => m.as_str().rsplit_once('/').map(|(dir, _)| dir.to_string()),
            _ => vyrn_frontend::manifest::std_root(),
        };
        let key = std::path::Path::new(&program.spellings.root).canonicalize();
        let key = key.map_or_else(
            |_| program.spellings.root.clone(),
            |k| k.display().to_string(),
        );
        // Under the std root, the specifier is the module's std one.
        let spec = vyrn_frontend::loader::import_specifier("", &key, std.as_deref());
        let root: std::rc::Rc<str> =
            match spec != vyrn_frontend::loader::import_specifier("", &key, None) {
                true => spec.replace('/', ".").into(),
                false => ROOT.into(),
            };
        Elab {
            program,
            decls,
            env: ground(&root, held),
            fns: HashMap::new(),
            types: HashMap::new(),
            declared: HashMap::new(),
            paths: Default::default(),
            deciding: Vec::new(),
            granted: HashMap::new(),
            stated: Default::default(),
            reading: Vec::new(),
            ruling: Vec::new(),
            waited: Default::default(),
            met: Default::default(),
            dicts: vyrn_prove::Dicts::default(),
            bounded: Vec::new(),
            shadows: Vec::new(),
            provided: Vec::new(),
            counted: 0,
            me: None,
            within: None,
            opaque: HashMap::new(),
            root,
            std,
            root_name: None,
            founded: false,
            lctx: Vec::new(),
            fresh: 0,
            open: Vec::new(),
        }
    }

    /// Proves `t` and adds it to the logic, or answers its refusal at its
    /// name. Where `traced`, appends the goals at its tactics and arms to
    /// `goals`.
    fn judge(
        &mut self,
        t: &ast::Theorem,
        traced: bool,
        goals: &mut Vec<TacticGoals>,
    ) -> Option<Diagnostic> {
        // A proof the protocol gives has its tactics in the protocol's source.
        let traced = traced && t.given_by.is_none();
        let mut seen = Vec::new();
        let proved = self.theorem(t, traced.then_some(&mut seen));
        if traced {
            goals.extend(self.goals(t, &seen));
        }
        let why = match proved.err()? {
            Fail::Elab(why) => why,
            Fail::Open(u) => self.unsolved(u),
        };
        let rule = vyrn_frontend::rule!(TheoremUnproved, name = t.name, why);
        // An impl's proof is written by its own name, `reflexive` of
        // `Point.reflexive`.
        let written = match t.of {
            Some(_) => t.name.rsplit('.').next().unwrap_or_default(),
            None => t.name.as_str(),
        };
        let end = t.col + written.len();
        Some(Diagnostic::refusal(t.line, t.col, "check", rule).at(t.col, end))
    }

    fn s(&mut self) -> Session<'_> {
        self.env.session_in(&self.lctx)
    }

    fn local(&mut self, ty: ExprId) -> ExprId {
        let x = self.s().local(ty);
        self.lctx.push(ty);
        x
    }

    /// The protocols the type parameter `tp`'s bounds grant, each after the
    /// ones it requires. A bound that fixes an associated type grants none: a
    /// law reads each one as the type itself ([`Scope::of`]).
    fn granting(&self, bounds: &ast::Bounds, tp: &str) -> Vec<&'a ast::ProtocolDecl> {
        fn go<'a>(e: &Elab<'a>, name: &str, out: &mut Vec<&'a ast::ProtocolDecl>, fuel: usize) {
            let program = e.program;
            let found = (program.protocols.iter())
                .chain(vyrn_frontend::prelude::protocols(&program.protocols))
                .find(|p| p.name == name);
            let (Some(p), Some(fuel)) = (found, fuel.checked_sub(1)) else {
                return;
            };
            if out.iter().any(|q| q.name == p.name) {
                return;
            }
            p.requires.iter().for_each(|r| go(e, r, out, fuel));
            out.push(p);
        }
        let mut out = Vec::new();
        let bounds = bounds.get(tp).into_iter().flatten();
        for b in bounds.filter(|b| b.fixes.is_empty()) {
            go(
                self,
                &b.protocol,
                &mut out,
                self.program.protocols.len() + 64,
            );
        }
        out
    }

    /// The type of the member `sig` of `p` on the type `me`, whose associated
    /// types are `me` itself.
    fn member_type(
        &mut self,
        p: &ast::ProtocolDecl,
        sig: &ast::MethodSig,
        me: ExprId,
    ) -> Res<ExprId> {
        if !sig.type_params.is_empty() {
            return Err(format!("`{}` takes type parameters", sig.name));
        }
        let scope = Scope::of(p, me);
        let mut xs = Vec::new();
        if sig.recv.is_some() {
            xs.push(self.local(me));
        }
        for t in &sig.params {
            let t = self.ty(t, &scope)?;
            xs.push(self.local(t));
        }
        let ret = self.ty(&sig.ret, &scope)?;
        Ok(self.s().bind(true, &xs, ret))
    }

    /// The theorem `t` of the protocol `p`, stated of the type `me`.
    fn law(&mut self, p: &ast::ProtocolDecl, t: &ast::Theorem, me: ExprId) -> Res<ExprId> {
        let mut scope = Scope::of(p, me);
        let mut xs = Vec::new();
        for q in &t.params {
            let ty = self.ty(&q.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((q.name.as_str().to_string(), x));
            xs.push(x);
        }
        let claim = self.prop(&t.claim, &scope)?;
        Ok(self.s().bind(true, &xs, claim))
    }

    /// A universe parameter and a local of type `Type u` for each of `tps`,
    /// into `scope`. After the types, a local for each member the bounds
    /// grant, `T.add`, and, if `laws`, one for each theorem they state,
    /// `T.comm`. A bound that grants `Eq` states `LawfulEq`'s two as well: a
    /// claim `a == b` is equality itself, so a theorem over `T: Eq` is one
    /// over the types whose `==` decides it. A caller passes its own type's.
    /// A member or a theorem with no meaning in the logic is left out.
    fn open_types(
        &mut self,
        tps: &[ast::TypeParam],
        bounds: &ast::Bounds,
        laws: bool,
        scope: &mut Scope,
    ) -> Res<Opened> {
        let mut o = Opened::default();
        for tp in tps {
            let st = &mut self.env.store;
            let u = st.name(&format!("u_{}", tp.name));
            let l = st.param(u);
            let l = st.succ(l);
            let sort = st.sort(l);
            let x = self.local(sort);
            scope.types.push((tp.name.clone(), x));
            o.levels.push(u);
            o.xs.push(x);
            // Only a theorem's goals name them.
            if laws {
                o.names.push(tp.name.clone());
            }
        }
        if bounds.is_empty() {
            return Ok(o);
        }
        for laws in [false, true].into_iter().filter(|l| laws || !l) {
            for (of, tp) in tps.iter().enumerate() {
                let x = o.xs[of];
                let ps = self.granting(bounds, &tp.name);
                if laws {
                    self.lawful_bound(&ps, &tp.name, of, x, &mut o)?;
                }
                for p in ps {
                    let what: Vec<(&str, Res<ExprId>)> = match laws {
                        false => (p.methods.iter())
                            .map(|m| (m.name.as_str(), self.member_type(p, m, x)))
                            .collect(),
                        true => (p.theorems.iter())
                            .map(|t| {
                                let n = self.program.spellings.written(t.name.as_str());
                                (n, self.law(p, t, x))
                            })
                            .collect(),
                    };
                    for (m, ty) in what {
                        let Ok(ty) = ty else { continue };
                        let y = self.local(ty);
                        self.granted.entry(x).or_default().push((m.to_string(), y));
                        let path = self.protocol_path(p);
                        o.given.push(vyrn_prove::Given {
                            at: o.xs.len(),
                            of,
                            protocol: self.env.store.name(&path),
                            member: self.env.store.name(m),
                        });
                        o.names.push(format!("{}.{m}", tp.name));
                        o.xs.push(y);
                    }
                }
            }
        }
        Ok(o)
    }

    /// Adds to `o` what [`Elab::open_types`] states of `T: Eq`'s `==` on the
    /// type parameter `x`, its `of`th, where the bounds grant `Eq` and none
    /// of them states it itself.
    fn lawful_bound(
        &mut self,
        ps: &[&ast::ProtocolDecl],
        tp: &str,
        of: usize,
        x: ExprId,
        o: &mut Opened,
    ) -> Res<()> {
        let stated = |p: &&&ast::ProtocolDecl| self.protocol_path(p) == vyrn_logic::LAWFUL_EQ;
        let Some(f) = self.granted(x, Role::Eq.member(0)) else {
            return Ok(());
        };
        if !ps.iter().any(|p| p.name == Role::Eq.name()) || ps.iter().any(|p| stated(&p)) {
            return Ok(());
        }
        let (a, b) = (self.local(x), self.local(x));
        let same = self.env.store.apps(f, &[a, a]);
        let same = self.is_bool(same, true);
        let reflexive = self.s().bind(true, &[a], same);
        let level = self.universe(x)?;
        let eq = self.env.eq();
        let st = &mut self.env.store;
        let eq = st.cnst(eq, &[level]);
        let equal = st.apps(eq, &[x, a, b]);
        let found = st.apps(f, &[a, b]);
        let found = self.is_bool(found, true);
        let sound = self.env.store.pi(found, equal);
        let sound = self.s().bind(true, &[a, b], sound);
        for (m, ty) in vyrn_logic::LAWS.into_iter().zip([reflexive, sound]) {
            let y = self.local(ty);
            self.granted.entry(x).or_default().push((m.into(), y));
            o.given.push(vyrn_prove::Given {
                at: o.xs.len(),
                of,
                protocol: self.env.store.name(vyrn_logic::LAWFUL_EQ),
                member: self.env.store.name(m),
            });
            o.names.push(format!("{tp}.{m}"));
            o.xs.push(y);
        }
        Ok(())
    }

    /// The member `m` a type parameter's bound gives `ty`, where `ty` is one.
    fn granted(&self, ty: ExprId, m: &str) -> Option<ExprId> {
        let given = self.granted.get(&ty)?;
        (given.iter().rev().find(|g| g.0 == m)).map(|g| g.1)
    }

    /// The kernel path of the protocol `p`: its module's and its written name,
    /// or its name alone for one every program has.
    fn protocol_path(&self, p: &ast::ProtocolDecl) -> String {
        let name = self.program.spellings.written(&p.name);
        match self.program.protocols.iter().any(|q| std::ptr::eq(p, q)) {
            true => format!("{}.{name}", self.module_path(&p.module)),
            false => name.to_string(),
        }
    }

    /// Readies `ring` and `omega`: what std/arith's theorems take, and what
    /// each type that implements its protocols gives them, the program's own
    /// where it imports std/arith.
    fn arithmetic(&mut self) {
        let arith = vyrn_logic::ARITH;
        let own = &*self.root == arith;
        if self.counted < self.types.len() && !own {
            self.counted = self.types.len();
            let named = |ty| self.types.contains_key(&ty);
            (self.dicts.read(LAWS, &mut self.env.store, named))
                .expect("prove.laws holds what vyrn_prove::Dicts wrote");
        }
        // std/arith's own proofs use the tactics once it has proved what they
        // apply.
        for name in vyrn_prove::APPLIED.iter().filter(|_| own) {
            self.cited(name);
        }
        let program = self.program;
        for p in &program.protocols {
            let path = self.protocol_path(p);
            if path.strip_prefix(arith).is_some_and(|n| n.starts_with('.')) {
                let mut bounds = ast::Bounds::default();
                bounds.insert("T".to_string(), vec![ast::Bounded::plain(p.name.as_str())]);
                let ps = self.granting(&bounds, "T");
                self.provide(&ps);
            }
        }
    }

    /// Gives the prover each type that implements a protocol of `ps`
    /// what a theorem under them takes: its members and its proofs of the
    /// protocol's theorems. A type that proves one of them now is left out.
    fn provide(&mut self, ps: &[&'a ast::ProtocolDecl]) {
        let program = self.program;
        for b in program.impls.iter() {
            if !ps.iter().any(|p| p.name == b.protocol) || !b.type_params.is_empty() {
                continue;
            }
            let at = std::ptr::from_ref(b);
            let Some(key) = vyrn_frontend::types::owner_key(&b.ty).map(|k| k.to_string()) else {
                continue;
            };
            if self.provided.contains(&at) {
                continue;
            }
            // While its own laws are proved, an impl gives none of them.
            self.provided.push(at);
            let mut whole = true;
            let Ok(ty) = self.ty(&b.ty, &Scope::default()) else {
                continue;
            };
            let Some((tn, _)) = self.env.store.head_const(ty) else {
                continue;
            };
            let p = ps
                .iter()
                .find(|p| p.name == b.protocol)
                .expect("found above");
            let path = self.protocol_path(p);
            let path = self.env.store.name(&path);
            for m in &p.methods {
                if let Ok(Some(sig)) = self.member_fn(&key, &m.name) {
                    let (n, _) = self.env.store.head_const(sig.c).expect("a constant");
                    let m = self.env.store.name(&m.name);
                    self.dicts.have.insert((tn, path, m), n);
                }
            }
            let ty = program.spellings.written(&key).to_string();
            let me = self.me.take();
            for law in &p.theorems {
                let law = program.spellings.written(law.name.as_str());
                if let Some(Ok(vyrn_prove::Term::Const(n))) = self.cited(&format!("{ty}.{law}")) {
                    let law = self.env.store.name(law);
                    self.dicts.have.insert((tn, path, law), n);
                } else {
                    whole = false;
                }
            }
            self.me = me;
            if !whole {
                self.provided.retain(|p| *p != at);
            }
        }
    }

    /// What `seen` saw of `t`, placed at its steps and printed.
    fn goals(&self, t: &ast::Theorem, seen: &[Seen]) -> Vec<TacticGoals> {
        let mut steps = Vec::new();
        preorder(
            &t.tactics,
            self.program.spellings.written(t.name.as_str()),
            &mut steps,
        );
        let shown = |gs: &[Open]| gs.iter().map(|g| self.shown(g)).collect::<Vec<_>>();
        (seen.iter())
            .filter_map(|s| match s {
                Seen::Step { at: 0, .. } => None,
                Seen::Step { at, before, after } => {
                    let (step, case) = &steps[at - 1];
                    Some(TacticGoals {
                        case: self.program.spellings.unlinked(case.clone()),
                        from: step.from,
                        to: step.to,
                        before: shown(before),
                        after: after
                            .as_deref()
                            .map_or(After::Fails, |a| After::Goals(shown(a))),
                    })
                }
                Seen::Arm { at, arm, goal } => {
                    let (step, case) = &steps[at - 1];
                    let (ast::Tactic::Induction(_, arms) | ast::Tactic::Cases(_, arms)) =
                        &step.tactic
                    else {
                        unreachable!("an arm's split is an induction or cases")
                    };
                    let a = &arms[*arm];
                    Some(TacticGoals {
                        case: self
                            .program
                            .spellings
                            .unlinked(format!("{case}.{}", a.ctor)),
                        from: a.from,
                        to: a.to,
                        before: vec![self.shown(goal)],
                        after: After::Arm,
                    })
                }
            })
            .collect()
    }

    fn theorem(&mut self, t: &ast::Theorem, trace: Option<&mut Vec<Seen>>) -> Result<(), Fail> {
        self.found()?;
        let mut scope = Scope::default();
        let Opened {
            levels,
            mut xs,
            mut names,
            given,
        } = self.open_types(&t.type_params, &t.type_bounds, true, &mut scope)?;
        // A theorem an impl proves names the impl's type `Self`, over the
        // impl's type parameters.
        if let Some(of) = &t.of {
            let me = self.ty(of, &scope)?;
            scope.types.push((ast::SELF.to_string(), me));
        }
        self.me = (t.of.as_ref())
            .and_then(|of| vyrn_frontend::types::type_key(of).map(|k| k.to_string()));
        for p in &t.params {
            let ty = self.ty(&p.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
        }
        let claim = self.prop(&t.claim, &scope)?;
        let ty = self.s().bind(true, &xs, claim);
        if t.is_intrinsic {
            let decl = Decl::Axiom {
                name: self.theorem_name(t),
                params: levels,
                ty,
            };
            return (self.env.add(decl))
                .map_err(|e| Fail::Elab(format!("the logic kernel takes no such axiom: {e:?}")));
        }
        if let Some(of) = self.over_many(ty)? {
            return Err(Fail::Elab(format!(
                "a premise or a rule that quantifies over `{of}`, or equates functions of it, ranges over every value of its model, more than a run holds: quantify over a type of the logic, or over a type parameter"
            )));
        }
        names.extend(t.params.iter().map(|p| p.name.as_str().to_string()));
        let mut script = vec![vyrn_prove::Tactic::Intro(names)];
        let bounded = match t.type_bounds.is_empty() {
            true => Vec::new(),
            false => t.type_params.iter().map(|p| p.name.clone()).collect(),
        };
        let outer = std::mem::replace(&mut self.bounded, bounded);
        let cites = std::mem::replace(
            &mut self.within,
            t.given_by.as_ref().unwrap_or(&t.module).clone(),
        );
        let mut shadows = Vec::new();
        let mut bind = |n: &str| {
            if self.in_scope(n).is_some() || self.function(n).is_some() {
                shadows.push(n.to_string());
            }
        };
        t.params.iter().for_each(|p| bind(p.name.as_str()));
        binds(&t.tactics, &mut bind);
        let shadowed = std::mem::replace(&mut self.shadows, shadows);
        let steps: Res<Vec<_>> = (t.tactics.iter())
            .map(|step| self.tactic(&step.tactic, &scope))
            .collect();
        (self.bounded, self.within, self.shadows) = (outer, cites, shadowed);
        script.extend(steps?);
        self.stated.clone_from(&t.type_bounds);
        let value = vyrn_prove::prove(&mut self.env, ty, &script, &self.dicts, trace)
            .map_err(Fail::Open)?;
        let name = self.theorem_name(t);
        if !given.is_empty() {
            self.dicts.takes.insert(name, given);
        }
        let decl = Decl::Theorem {
            name,
            params: levels,
            ty,
            value,
        };
        (self.env.add(decl))
            .map_err(|e| Fail::Elab(format!("the logic kernel refuses the proof: {e:?}")))
    }

    /// A type a premise of the statement `ty` quantifies over that holds only
    /// some of its model's values, where there is one. A claim proved of all
    /// the model's values holds of a run's, but a premise that asks for all
    /// of them asks more than a run does: `(forall x: UInt8, x < 256) ==> p`
    /// would prove every `p`.
    fn over_many(&mut self, ty: ExprId) -> Res<Option<String>> {
        let names: Vec<Name> = self.types.keys().copied().collect();
        let narrowed = |e: &mut Self, n: Name| {
            let c = e.env.store.cnst(n, &[]);
            e.narrowed(c).is_some()
        };
        match names.into_iter().any(|n| narrowed(self, n)) {
            true => {
                self.ruling.clear();
                self.waited.clear();
                self.met.clear();
                self.over_many_in(ty, false)
            }
            false => Ok(None),
        }
    }

    /// [`Elab::over_many`] of the proposition `p`, a premise if `premise`.
    fn over_many_in(&mut self, p: ExprId, premise: bool) -> Res<Option<String>> {
        let node = self.env.store.node(p);
        if let vyrn_logic::Expr::Pi(d, b) = node {
            let of_props = self.is_claim(d)?;
            let found = match of_props {
                true => self.over_many_in(d, !premise)?,
                false if premise => self.held_part(d),
                false => None,
            };
            if found.is_some() {
                return Ok(found);
            }
            let x = self.local(d);
            let b = self.env.store.instantiate(b, &[x]);
            return self.over_many_in(b, premise);
        }
        let (head, args) = self.env.store.spine(p);
        let of = self.env.store.head_const(head).map(|h| h.0);
        let of = of.map(|n| self.env.store.show_name(n));
        match of.as_deref() {
            Some(vyrn_logic::NOT) => return self.over_many_in(args[0], !premise),
            Some(vyrn_logic::AND | vyrn_logic::OR) => {
                let l = self.over_many_in(args[0], premise)?;
                return match l {
                    Some(l) => Ok(Some(l)),
                    None => self.over_many_in(args[1], premise),
                };
            }
            _ => {}
        }
        if self.env.store.head_const(head).map(|h| h.0) == Some(self.env.eq()) {
            return self.over_many_equal(p, &args, premise);
        }
        let q = self.s().whnf(p).map_err(|e| format!("{e:?}"))?;
        if q != p {
            return self.over_many_in(q, premise);
        }
        if let Some(found) = self.over_rules(p, &args)? {
            return Ok(Some(found));
        }
        self.over_waiting(p)
    }

    /// [`Elab::over_many`] of the claims within `p`, which waits for an
    /// argument: a branch, an arm, a step of a recursion, an argument.
    /// Nothing tells the side of one, so each is a premise and a conclusion.
    fn over_waiting(&mut self, p: ExprId) -> Res<Option<String>> {
        if !self.waited.insert(p) {
            return Ok(None);
        }
        if self.quantifies(p, &mut Vec::new())? {
            let found = self.held_part(p);
            if found.is_some() {
                return Ok(found);
            }
        }
        let args = self.env.store.spine(p).1;
        self.over_claims(args)
    }

    /// [`Elab::over_many`] of each claim within the terms `todo`, as a
    /// premise and as a conclusion.
    fn over_claims(&mut self, mut todo: Vec<ExprId>) -> Res<Option<String>> {
        while let Some(e) = todo.pop() {
            if !self.met.insert(e) {
                continue;
            }
            match self.env.store.node(e) {
                vyrn_logic::Expr::Lam(d, b) => {
                    let x = self.local(d);
                    todo.push(self.env.store.instantiate(b, &[x]));
                    continue;
                }
                vyrn_logic::Expr::Let(_, v, b) => {
                    todo.push(self.env.store.instantiate(b, &[v]));
                    continue;
                }
                vyrn_logic::Expr::Proj(_, _, v) => todo.push(v),
                vyrn_logic::Expr::Sort(_) | vyrn_logic::Expr::Nat(_) | vyrn_logic::Expr::Str(_) => {
                    continue
                }
                _ => {}
            }
            // A claim, or a function that gives one.
            let (mut claim, mut ty) = (e, self.s().infer(e).map_err(|e| format!("{e:?}"))?);
            loop {
                ty = self.s().whnf(ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) else {
                    break;
                };
                let x = self.local(d);
                claim = self.env.store.app(claim, x);
                ty = self.env.store.instantiate(b, &[x]);
            }
            if self.is_prop(ty) {
                for premise in [true, false] {
                    let found = self.over_many_in(claim, premise)?;
                    if found.is_some() {
                        return Ok(found);
                    }
                }
                continue;
            }
            let (head, args) = self.env.store.spine(e);
            if let Some((n, ls)) = self.env.store.head_const(head) {
                if let Some(c) = self.env.get(n) {
                    if let Kind::Def { value, .. } = c.kind {
                        let own = c.params.to_vec();
                        let ls = self.env.store.levels(ls).to_vec();
                        let mut value = self.env.store.inst_params(value, &own, &ls);
                        let mut given = args.iter();
                        while let vyrn_logic::Expr::Lam(_, b) = self.env.store.node(value) {
                            let Some(&a) = given.next() else { break };
                            value = self.env.store.instantiate(b, &[a]);
                        }
                        todo.push(value);
                    }
                }
            }
            todo.extend(args);
        }
        Ok(None)
    }

    /// [`Elab::over_many`] of `p`, a proposition by its rules at `args`,
    /// whichever side it is on. A rule holds of more values in the model than
    /// in a run where it takes one of a type that holds only some of them, so
    /// `Big(x: UInt8) where x > 255 ==> Big()` would prove `Big()`. Only a
    /// value its conclusion is about is the claim's own.
    fn over_rules(&mut self, p: ExprId, args: &[ExprId]) -> Res<Option<String>> {
        let of = self.env.store.head_const(p);
        let kind = of.and_then(|(n, _)| self.env.get(n)).map(|c| &c.kind);
        let (
            Some((_, ls)),
            Some(Kind::Inductive {
                ctors, num_params, ..
            }),
        ) = (of, kind)
        else {
            return Ok(None);
        };
        let (ctors, params) = (ctors.to_vec(), &args[..*num_params as usize]);
        let (head, _) = self.env.store.spine(p);
        let me = self.env.store.apps(head, params);
        if self.ruling.contains(&me) {
            return Ok(None);
        }
        // Rules that reach ever larger propositions have no last one.
        if self.ruling.len() > COMPARED {
            return Ok(self.held_part(p));
        }
        self.ruling.push(me);
        let ls = self.env.store.levels(ls).to_vec();
        for k in ctors {
            let c = self.env.get(k).expect("a constructor of the logic");
            let (own, ty) = (c.params.to_vec(), c.ty);
            let mut ty = self.env.store.inst_params(ty, &own, &ls);
            let mut given = params.iter().copied();
            let mut takes = Vec::new();
            while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) {
                let x = match given.next() {
                    Some(a) => a,
                    None => {
                        takes.push(self.local(d));
                        takes[takes.len() - 1]
                    }
                };
                ty = self.env.store.instantiate(b, &[x]);
            }
            let (_, about) = self.env.store.spine(ty);
            for x in takes {
                let d = self.s().local_type(x);
                let found = match self.is_claim(d)? {
                    true => match self.over_many_in(d, true)? {
                        None => self.over_many_in(d, false)?,
                        found => found,
                    },
                    false if about.contains(&x) => None,
                    false => self.held_part(d),
                };
                if found.is_some() {
                    return Ok(found);
                }
            }
        }
        Ok(None)
    }

    /// [`Elab::over_many`] of the equality `p` of `args`, its type and its
    /// sides. Two equal claims prove each other, so each side is a premise
    /// and a conclusion. Two functions are equal where they agree on every
    /// value of the model, so their equality quantifies over their domain.
    fn over_many_equal(
        &mut self,
        p: ExprId,
        args: &[ExprId],
        premise: bool,
    ) -> Res<Option<String>> {
        let (over, claims) = self.compares(args[0])?;
        if premise && over.is_some() {
            return Ok(over);
        }
        if !claims {
            // A value a function gives may still turn on a claim it takes.
            return self.over_claims(args[1..].to_vec());
        }
        let of = self.s().whnf(args[0]).map_err(|e| format!("{e:?}"))?;
        if self.is_prop(of) {
            for (side, premise) in [(1, true), (1, false), (2, true), (2, false)] {
                let found = self.over_many_in(args[side], premise)?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            return Ok(None);
        }
        self.over_waiting(p)
    }

    /// What an equality at the type `t` compares, in `t` or in a field of a
    /// value of it: a type a function takes that holds only some of its
    /// model's values, and whether there is a claim.
    fn compares(&mut self, t: ExprId) -> Res<(Option<String>, bool)> {
        let (mut over, mut claims) = (None, false);
        let (mut todo, mut seen) = (vec![t], Vec::new());
        while let Some(t) = todo.pop() {
            let t = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            // A type whose fields hold ever larger ones of its own has no
            // last one to look at.
            if seen.len() > COMPARED {
                return Ok((over.or_else(|| self.held_part(t)), true));
            }
            match self.env.store.node(t) {
                vyrn_logic::Expr::Pi(d, b) => {
                    over = over.or_else(|| self.held_part(d));
                    let x = self.local(d);
                    todo.push(self.env.store.instantiate(b, &[x]));
                }
                vyrn_logic::Expr::Sort(_) => claims |= self.is_prop(t),
                _ => {
                    let (head, args) = self.env.store.spine(t);
                    let of = self.env.store.head_const(head).map(|h| h.0);
                    let of = of.and_then(|n| self.env.get(n)).map(|c| &c.kind);
                    let Some(Kind::Inductive {
                        ctors, num_params, ..
                    }) = of
                    else {
                        continue;
                    };
                    let (ctors, params) = (ctors.to_vec(), *num_params as usize);
                    for k in ctors {
                        let Some(mut c) = self.env.get(k).map(|c| c.ty) else {
                            continue;
                        };
                        let mut given = args.iter().take(params).copied();
                        while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(c) {
                            let x = match given.next() {
                                Some(a) => a,
                                None => {
                                    todo.push(d);
                                    self.local(d)
                                }
                            };
                            c = self.env.store.instantiate(b, &[x]);
                        }
                    }
                }
            }
        }
        Ok((over, claims))
    }

    /// Whether `t` is a proposition.
    fn is_claim(&mut self, t: ExprId) -> Res<bool> {
        let sort = self.sort_level(t)?;
        let zero = self.env.store.zero();
        Ok(self.env.store.level_eq(sort, zero))
    }

    /// Whether `e`, or a definition it names, quantifies over a type.
    fn quantifies(&mut self, e: ExprId, seen: &mut Vec<Name>) -> Res<bool> {
        let (mut found, mut names) = (false, Vec::new());
        let node = |st: &vyrn_logic::Store, e| st.node(e);
        (self.env.store).replace(e, &mut |st, y, _| {
            match node(st, y) {
                vyrn_logic::Expr::Pi(..) => found = true,
                vyrn_logic::Expr::Const(n, _) => names.push(n),
                _ => {}
            }
            None
        });
        for n in names {
            if found || seen.contains(&n) {
                continue;
            }
            seen.push(n);
            if let Some(Kind::Def { value, .. }) = self.env.get(n).map(|c| &c.kind) {
                let value = *value;
                found = self.quantifies(value, seen)?;
            }
        }
        Ok(found)
    }

    /// A built-in type that holds only some of its model's values and that
    /// `e` names, itself or within a type it names or a local's type.
    fn held_part(&mut self, e: ExprId) -> Option<String> {
        let (mut todo, mut seen) = (vec![e], Vec::new());
        while let Some(e) = todo.pop() {
            let mut names = Vec::new();
            let mut locals = Vec::new();
            (self.env.store).replace(e, &mut |st, y, _| {
                match st.node(y) {
                    vyrn_logic::Expr::Const(n, _) => names.push(n),
                    vyrn_logic::Expr::FVar(_) => locals.push(y),
                    _ => {}
                }
                None
            });
            for x in locals {
                let t = self.s().local_type(x);
                if !seen.contains(&t) {
                    seen.push(t);
                    todo.push(t);
                }
            }
            for n in names {
                let c = self.env.store.cnst(n, &[]);
                if seen.contains(&c) {
                    continue;
                }
                seen.push(c);
                if let Some(key) = self.narrowed(c) {
                    return Some(key);
                }
                match self.env.get(n).map(|c| &c.kind) {
                    Some(Kind::Def { value, .. }) => todo.push(*value),
                    Some(Kind::Inductive { ctors, .. }) => {
                        let ctors = ctors.to_vec();
                        let tys = ctors.iter().filter_map(|&k| self.env.get(k));
                        todo.extend(tys.map(|c| c.ty));
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// `u` in Vyrn: the reason, then its goal.
    fn unsolved(&self, mut u: vyrn_prove::Unsolved) -> String {
        if let (Some(g), Some((n, at, got))) = (&u.goal, u.unfit) {
            let names = self.names(g);
            let [at, got] = [at, got].map(|t| self.spelled(t, &names));
            u.reason = format!("argument {n} is `{got}`, and the term takes `{at}`");
        }
        match u.goal {
            Some(g) => format!("{}, at the goal `{}`", u.reason, self.shown(&g)),
            None => u.reason,
        }
    }

    /// `g` in Vyrn: each hypothesis and the target, each local by its name. A
    /// type parameter shows its bounds in place of what they give, which are
    /// the hypotheses with a `.` in their names.
    fn shown(&self, g: &Open) -> ShownGoal {
        let names = self.names(g);
        ShownGoal {
            hyps: (g.hyps.iter())
                .filter(|(n, ..)| !n.contains('.'))
                .map(|(n, _, ty)| match self.stated.get(n).map(|bs| &bs[..]) {
                    None | Some([]) => format!("{n}: {}", self.spelled(*ty, &names)),
                    Some(bs) => {
                        let written = |b: &ast::Bounded| {
                            let protocol = self.program.spellings.written(&b.protocol);
                            let fixes = b.fixes.clone();
                            let protocol = protocol.to_string();
                            ast::Bounded { protocol, fixes }.to_string()
                        };
                        let bs: Vec<String> = bs.iter().map(written).collect();
                        format!("{n}: {}", bs.join(" + "))
                    }
                })
                .collect(),
            target: self.spelled(g.target, &names),
        }
    }

    fn spelled(&self, e: ExprId, names: &Shown) -> String {
        vyrn_frontend::core::check::spelled(&self.unelab(e, names))
    }

    /// What a goal's hypotheses name.
    fn names(&self, g: &Open) -> Shown {
        let st = &self.env.store;
        let sort =
            |ty: ExprId| matches!(st.node(ty), vyrn_logic::Expr::Sort(l) if !st.level_is_zero(l));
        let types = g.hyps.iter().filter(|(.., ty)| sort(*ty));
        Shown {
            locals: g.hyps.iter().map(|(n, x, _)| (*x, n.clone())).collect(),
            types: types.map(|(_, x, _)| *x).collect(),
            bound: Vec::new(),
        }
    }

    /// Whether `e` is a type of values, and no claim.
    fn is_type(&self, e: ExprId, names: &Shown) -> bool {
        let st = &self.env.store;
        let answer = |mut e: ExprId| {
            while let vyrn_logic::Expr::Pi(_, b) = st.node(e) {
                e = b;
            }
            e
        };
        let e = answer(e);
        if let vyrn_logic::Expr::Sort(_) = st.node(e) {
            return true;
        }
        let (head, _) = st.spine(e);
        let of = st.head_const(head).and_then(|(n, _)| self.env.get(n));
        match of.map(|c| st.node(answer(c.ty))) {
            Some(vyrn_logic::Expr::Sort(l)) => !st.level_is_zero(l),
            _ => names.types.contains(&head),
        }
    }

    /// `x.member(xs)` in Vyrn.
    fn member_call(&self, x: ExprId, member: &str, xs: &[ExprId], names: &Shown) -> Expr {
        let mut on = self.spelled(x, names);
        if on.contains(' ') {
            on = format!("({on})");
        }
        let rest: Vec<String> = xs.iter().map(|x| self.spelled(*x, names)).collect();
        Expr::var(format!("{on}.{member}({})", rest.join(", ")), 0)
    }

    /// The Vyrn expression the elaborator maps to `e`, where `names` names
    /// each local: the inverse of [`Elab::expr`]. A term no Vyrn expression
    /// maps to is spelled as the kernel prints it.
    fn unelab(&self, e: ExprId, names: &Shown) -> Expr {
        let st = &self.env.store;
        let local = |x: ExprId| {
            names
                .locals
                .iter()
                .find(|(l, _)| *l == x)
                .map(|(_, n)| n.clone())
        };
        let named = |x: ExprId| match st.node(x) {
            vyrn_logic::Expr::BVar(i) => names.bound.iter().rev().nth(i as usize).cloned(),
            _ => local(x),
        };
        if let Some(n) = named(e) {
            return Expr::var(n, 0);
        }
        // The kernel's print, each local by its name.
        let kernel = |x: ExprId| st.show_named(x, &local);
        match st.node(e) {
            vyrn_logic::Expr::Nat(i) => return Expr::var(st.nat_value(i).to_string(), 0),
            vyrn_logic::Expr::Sort(_) => return Expr::var("Type", 0),
            vyrn_logic::Expr::Const(n, _) => match st.show_name(n).as_str() {
                vyrn_logic::BOOL => return Expr::var("Bool", 0),
                vyrn_logic::ON => return Expr::var("true", 0),
                vyrn_logic::OFF => return Expr::var("false", 0),
                _ => {}
            },
            vyrn_logic::Expr::Proj(ind, i, x) => {
                if let Some(Type::Record(fs)) = self.declared_of(ind).map(|d| &d.base) {
                    return Expr::Field {
                        expr: Box::new(self.unelab(x, names)),
                        field: fs[i as usize].name.clone(),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
            }
            _ => {}
        }
        let binary = |op, l, r| Expr::Binary {
            op,
            lhs: Box::new(l),
            rhs: Box::new(r),
            line: 0,
            id: ast::Id::NEW,
        };
        match st.node(e) {
            vyrn_logic::Expr::Pi(d, b) => {
                let (var, inner) = names.under();
                let (of, body) = (self.unelab(d, names), self.unelab(b, &inner));
                if st.mentions_bvar(b, 0) {
                    return Expr::Forall {
                        var,
                        ty: Type::Named(vyrn_frontend::core::check::spelled(&of).into()),
                        body: Box::new(body),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
                if !self.is_type(b, names) {
                    return binary(BinOp::Implies, of, body);
                }
                let [of, to] = [of, body].map(|e| vyrn_frontend::core::check::spelled(&e));
                return Expr::var(format!("fn({of}) -> {to}"), 0);
            }
            vyrn_logic::Expr::Lam(_, b) => {
                let (var, inner) = names.under();
                return Expr::var(format!("{var} -> {}", self.spelled(b, &inner)), 0);
            }
            _ => {}
        }
        let (head, args) = st.spine(e);
        // A member of a type parameter: its operator, or a method of its
        // first argument.
        let member = named(head);
        if let (Some((tp, m)), [x, xs @ ..]) = (
            member.as_deref().and_then(|n| n.rsplit_once('.')),
            &args[..],
        ) {
            let unbound = |p: &&ast::ProtocolDecl| {
                (p.methods.iter()).any(|s| s.name == m && s.recv.is_none())
            };
            if self.granting(&self.stated, tp).iter().any(unbound) {
                let of = ast::CallForm::Static(tp.to_string());
                let args = args.iter().map(|a| self.unelab(*a, names)).collect();
                return match (st.node(*x), m == Role::FromNat.member(0)) {
                    (vyrn_logic::Expr::Nat(_), true) => self.unelab(*x, names),
                    _ => Expr::Call {
                        name: m.to_string(),
                        args,
                        form: of,
                        mark: ast::Mark::Plain,
                        type_args: Vec::new(),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                };
            }
            let op = OPS
                .into_iter()
                .find(|op| op_member(*op).is_some_and(|(_, o)| o == m));
            return match (op, xs) {
                (Some(op), [y]) => binary(op, self.unelab(*x, names), self.unelab(*y, names)),
                _ => self.member_call(*x, m, xs, names),
            };
        }
        let Some((n, _)) = st.head_const(head) else {
            return match named(head) {
                Some(f) => {
                    let args = args.iter().map(|a| self.unelab(*a, names)).collect();
                    Expr::call(f, args, 0)
                }
                None => Expr::var(format!("({})", kernel(e)), 0),
            };
        };
        let shown_name = st.show_name(n);
        if let [p] = &args[..] {
            if shown_name == vyrn_logic::NOT {
                return match self.unelab(*p, names) {
                    Expr::Binary {
                        op: BinOp::Eq,
                        lhs,
                        rhs,
                        ..
                    } => binary(BinOp::NotEq, *lhs, *rhs),
                    p => Expr::Unary {
                        op: ast::UnOp::Not,
                        expr: Box::new(p),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                };
            }
        }
        if let Some(e) = self.boolean_shown(&shown_name, &args, names) {
            return e;
        }
        if let [a, b] = &args[..] {
            if let Some(op) = CONNECTIVES
                .into_iter()
                .find(|op| connective(*op) == Some(&shown_name))
            {
                let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
                return binary(op, a, b);
            }
        }
        if let (true, [_, a, b]) = (n == self.env.eq(), &args[..]) {
            let l = self.unelab(*a, names);
            // An equation of `less` is the order operator it elaborates.
            let truth = st.head_const(*b).map(|h| st.show_name(h.0));
            return match (l, truth.as_deref()) {
                (
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    },
                    Some(vyrn_logic::ON),
                ) => binary(BinOp::Lt, *lhs, *rhs),
                (
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    },
                    Some(vyrn_logic::OFF),
                ) => binary(BinOp::LtEq, *rhs, *lhs),
                (l, _) => binary(BinOp::Eq, l, self.unelab(*b, names)),
            };
        }
        let written = |linked: &str| self.program.spellings.written(linked).to_string();
        let (prefix, last) = match st.name_part(n) {
            vyrn_logic::NamePart::Str(p, s) => (*p, s.to_string()),
            _ => return Expr::var(format!("({})", kernel(e)), 0),
        };
        let shown = |args: &[ExprId]| -> Vec<Expr> {
            args.iter().map(|a| self.unelab(*a, names)).collect()
        };
        if let Some(ty) = self.types.get(&n) {
            let args: Vec<String> = shown(&args)
                .iter()
                .map(vyrn_frontend::core::check::spelled)
                .collect();
            return match args.is_empty() {
                true => Expr::var(written(ty), 0),
                false => Expr::var(format!("{}<{}>", written(ty), args.join(", ")), 0),
            };
        }
        let spelled = if let (Some(_), true, [x]) = (
            self.types.get(&prefix),
            last == Role::FromNat.member(0),
            &args[..],
        ) {
            if let vyrn_logic::Expr::Nat(i) = st.node(*x) {
                return Expr::var(st.nat_value(i).to_string(), 0);
            }
            None
        } else if let (true, Some(&Kind::Ctor { num_params, .. })) = (
            self.types.contains_key(&prefix),
            self.env.get(n).map(|c| &c.kind),
        ) {
            let variant = (self.variants(prefix).ok())
                .and_then(|vs| vs.into_iter().find(|v| v.0 == n))
                .map_or(last, |v| v.1);
            let d = self.declared_of(prefix);
            if let (Some(d), Type::Record(fs)) = (d, d.map(|d| &d.base).unwrap_or(&Type::Unit)) {
                let vals = shown(&args[(num_params as usize).min(args.len())..]);
                if vals.len() == fs.len() {
                    return Expr::StructLit {
                        name: written(&d.name),
                        fields: fs.iter().map(|f| f.name.clone()).zip(vals).collect(),
                        line: 0,
                        id: ast::Id::NEW,
                    };
                }
            }
            Some((variant, num_params as usize))
        } else {
            let linked = (self.fns.iter())
                .find(|(_, sig)| st.head_const(sig.c).map(|h| h.0) == Some(n))
                .map(|(l, sig)| (l.clone(), sig.types));
            match linked {
                Some((l, types)) => {
                    let op = OPS.into_iter().find(|op| {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        (self.types.values()).any(|key| {
                            l == vyrn_frontend::types::impl_method_name(role, key, member)
                        })
                    });
                    if let (Some(op), [a, b]) = (op, &args[..]) {
                        let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
                        return binary(op, a, b);
                    }
                    // An impl's member is a method of its first argument.
                    if let (Some((_, rest)), [x, xs @ ..]) = (l.split_once('$'), &args[types..]) {
                        if let Some((_, member)) = rest.rsplit_once('$') {
                            let literal = member == Role::FromNat.member(0);
                            if let (true, vyrn_logic::Expr::Nat(i)) = (literal, st.node(*x)) {
                                return Expr::var(st.nat_value(i).to_string(), 0);
                            }
                            return self.member_call(*x, member, xs, names);
                        }
                    }
                    // What its bounds take comes after its types.
                    let given = self.dicts.takes.get(&n).map_or(0, Vec::len);
                    Some((written(&l), types + given))
                }
                None => None,
            }
        };
        let Some((name, types)) = spelled.filter(|(_, types)| *types <= args.len()) else {
            return Expr::var(format!("({})", kernel(e)), 0);
        };
        match args.len() == types {
            true => Expr::var(name, 0),
            false => Expr::call(name, shown(&args[types..]), 0),
        }
    }

    /// A call of one of std/logic's functions of a `Bool` in Vyrn: an `if`,
    /// or the connective it is.
    fn boolean_shown(&self, f: &str, args: &[ExprId], names: &Shown) -> Option<Expr> {
        let st = &self.env.store;
        let binary = |op, lhs, rhs| Expr::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            line: 0,
            id: ast::Id::NEW,
        };
        let shown = |x: ExprId| self.unelab(x, names);
        // A `Bool` that a type's `==` answers is written with it.
        let cond = |x: ExprId| {
            let (h, args) = st.spine(x);
            let member = format!(".{}", Role::Eq.member(0));
            let own = match st.head_const(h) {
                Some((n, _)) => st.show_name(n).ends_with(&member),
                None => (names.locals.iter()).any(|(y, n)| *y == h && n.ends_with(&member)),
            };
            match (own, &args[..]) {
                (true, [a, b]) => binary(BinOp::Eq, shown(*a), shown(*b)),
                _ => shown(x),
            }
        };
        let op = match (f, args) {
            (vyrn_prove::CHOOSE, [_, c, a, b]) => {
                let [c, a, b] = [cond(*c), shown(*a), shown(*b)]
                    .map(|e| vyrn_frontend::core::check::spelled(&e));
                return Some(Expr::var(format!("(if {c} {{ {a} }} else {{ {b} }})"), 0));
            }
            (vyrn_prove::FLIP, [c]) => {
                return Some(match cond(*c) {
                    // `a <= b` is no `b < a`.
                    Expr::Binary {
                        op: BinOp::Lt,
                        lhs,
                        rhs,
                        ..
                    } => binary(BinOp::LtEq, *rhs, *lhs),
                    c => Expr::Unary {
                        op: ast::UnOp::Not,
                        expr: Box::new(c),
                        line: 0,
                        id: ast::Id::NEW,
                    },
                });
            }
            (vyrn_prove::BOTH, _) => BinOp::And,
            (vyrn_prove::ANY, _) => BinOp::Or,
            (vyrn_prove::IMPLIES, _) => BinOp::Implies,
            _ => return None,
        };
        match args {
            [a, b] => Some(binary(op, cond(*a), cond(*b))),
            _ => None,
        }
    }

    fn tactic(&mut self, t: &ast::Tactic, scope: &Scope) -> Res<vyrn_prove::Tactic> {
        use vyrn_prove::Tactic as T;
        Ok(match t {
            ast::Tactic::Intro(xs) => T::Intro(xs.clone()),
            ast::Tactic::Exact(e) => T::Exact(self.term(e, scope)?),
            ast::Tactic::Apply(e) => T::Apply(self.term(e, scope)?),
            ast::Tactic::Rw(es) => {
                T::Rw(es.iter().map(|e| self.term(e, scope)).collect::<Res<_>>()?)
            }
            ast::Tactic::Simp(es) => {
                T::Simp(es.iter().map(|e| self.term(e, scope)).collect::<Res<_>>()?)
            }
            ast::Tactic::Ring => {
                self.arithmetic();
                T::Ring
            }
            ast::Tactic::Rfl => T::Rfl,
            ast::Tactic::Omega => {
                self.arithmetic();
                T::Omega
            }
            ast::Tactic::Decide => T::Decide,
            ast::Tactic::Bounds => {
                return Err("`bounds` closes the goals of a body's `proof` block".into())
            }
            ast::Tactic::Induction(x, arms) => {
                T::Induction(x.clone(), self.split_arms(x, arms, scope)?)
            }
            ast::Tactic::Cases(Expr::Var { name, .. }, arms) => T::Cases(
                vyrn_prove::Term::Name(name.clone()),
                self.split_arms(name, arms, scope)?,
            ),
            ast::Tactic::Cases(e, arms) => {
                T::Cases(self.open(e, false, None, scope)?, self.arms(arms, scope)?)
            }
        })
    }

    /// The arms of a split on the local `x`: each arm's tactics read the
    /// names its constructor binds, at the types of the constructor's fields.
    /// A split on no local of an inductive type binds none.
    fn split_arms(
        &mut self,
        x: &str,
        arms: &[ast::TacticArm],
        scope: &Scope,
    ) -> Res<Vec<vyrn_prove::Case>> {
        // Only a `cases` proposition and an argument a term states read an
        // arm's names (`Elab::open`).
        fn splits(ts: &[ast::TacticAt]) -> bool {
            let states = |e: &Expr| matches!(e, Expr::Call { .. });
            ts.iter().any(|t| match &t.tactic {
                ast::Tactic::Cases(..) => true,
                ast::Tactic::Exact(e) | ast::Tactic::Apply(e) => states(e),
                ast::Tactic::Rw(es) | ast::Tactic::Simp(es) => es.iter().any(states),
                ast::Tactic::Induction(_, arms) => arms.iter().any(|a| splits(&a.tactics)),
                _ => false,
            })
        }
        if !arms.iter().any(|a| splits(&a.tactics)) {
            return self.arms(arms, scope);
        }
        let Some(&(_, local)) = scope.locals.iter().rev().find(|(n, _)| n == x) else {
            return self.arms(arms, scope);
        };
        let t = self.type_of(local)?;
        let Some((ind, ls)) = self.env.store.head_const(t) else {
            return self.arms(arms, scope);
        };
        let Some(Kind::Inductive { num_params, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return self.arms(arms, scope);
        };
        let num_params = *num_params as usize;
        let (_, targs) = self.env.store.spine(t);
        // A type no Vyrn source declares, such as `Bool`, binds no names.
        let Ok(variants) = self.variants(ind) else {
            return self.arms(arms, scope);
        };
        let mut out = Vec::new();
        for a in arms {
            let mut inner = scope.clone();
            if let Some(&(ctor, _)) = variants.iter().find(|(_, v)| *v == a.ctor) {
                let c = self.env.get(ctor).ok_or("a constructor the logic lost")?;
                let (own, cty) = (c.params.to_vec(), c.ty);
                let levels = self.env.store.levels(ls).to_vec();
                let mut ty = self.env.store.inst_params(cty, &own, &levels);
                let mut fields = Vec::new();
                for i in 0.. {
                    let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty) else {
                        break;
                    };
                    let arg = match i < num_params {
                        true => *targs.get(i).ok_or("a type applied to too few arguments")?,
                        false => {
                            let f = self.local(d);
                            fields.push(f);
                            f
                        }
                    };
                    ty = self.env.store.instantiate(b, &[arg]);
                }
                for (n, f) in a.names.iter().zip(fields) {
                    inner.locals.push((n.clone(), f));
                }
            }
            out.extend(self.arms(std::slice::from_ref(a), &inner)?);
        }
        Ok(out)
    }

    fn arms(&mut self, arms: &[ast::TacticArm], scope: &Scope) -> Res<Vec<vyrn_prove::Case>> {
        (arms.iter())
            .map(|a| {
                Ok(vyrn_prove::Case {
                    ctor: self.case_name(&a.ctor),
                    names: a.names.clone(),
                    tactics: a
                        .tactics
                        .iter()
                        .map(|s| self.tactic(&s.tactic, scope))
                        .collect::<Res<_>>()?,
                })
            })
            .collect()
    }

    /// The proposition `e`, or if `value` its value, of the type `want` where
    /// that is known, as a closed function of the theorem's parameters
    /// and arm-bound fields it reads, which the prover applies to the
    /// hypotheses of their names. A proof an arm binds has no type here.
    fn open(
        &mut self,
        e: &Expr,
        value: bool,
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<vyrn_prove::Term> {
        let mut free = Vec::new();
        walk(e, &mut |e| match e {
            Expr::Var { name, .. } | Expr::Call { name, .. } => free.push(name.clone()),
            _ => {}
        });
        let params = scope.types.iter().chain(&scope.locals);
        let known = |n: &String| params.clone().any(|(p, _)| p == n);
        if let Some(n) = free.iter().find(|n| !known(n) && !self.names_logic(n)) {
            return Err(format!(
                "a tactic's expression reads the theorem's parameters and the names a constructor's arm binds, and `{n}` is neither"
            ));
        }
        let p = match value {
            false => self.prop(e, scope)?,
            true => self.expr(e, want, scope)?,
        };
        let (mut xs, mut names) = (Vec::new(), Vec::new());
        // What each type parameter's bounds give comes after the types.
        let given = scope.types.iter().flat_map(|(n, x)| {
            let of = self.granted.get(x).into_iter().flatten();
            of.map(move |(m, y)| (format!("{n}.{m}"), *y))
        });
        let types = scope.types.iter().cloned().chain(given);
        let read: Vec<(String, ExprId)> = types.chain(scope.locals.iter().cloned()).collect();
        for (n, x) in &read {
            let mut found = false;
            self.env.store.replace(p, &mut |s, y, _| {
                found |= y == *x;
                (found || !s.has_fvar(y)).then_some(y)
            });
            if found {
                xs.push(*x);
                names.push(n.clone());
            }
        }
        let f = self.s().bind(false, &xs, p);
        Ok(vyrn_prove::Term::Open(f, names))
    }

    /// Whether `n` names a logic function, a theorem or a constructor.
    fn names_logic(&self, n: &str) -> bool {
        self.function(n).is_some() || self.in_scope(n).is_some() || self.with_variant(n).is_some()
    }

    /// A tactic's argument: a hypothesis by its name, or a logic function,
    /// which the tactic unfolds or applies by its constant.
    /// Applied to arguments, `f(x, h)`, it is that term at them, each a name,
    /// such a term or a value.
    fn term(&mut self, e: &Expr, scope: &Scope) -> Res<vyrn_prove::Term> {
        if let Expr::Call {
            name, args, form, ..
        } = e
        {
            let method = *form == ast::CallForm::Method;
            let (head, args) = match &args[..] {
                [of, args @ ..] if method => (self.member(of, name)?, args),
                _ => (self.named_term(name)?, &args[..]),
            };
            let wants = self.stated_types(name, scope);
            let args = (args.iter().enumerate())
                .map(|(i, a)| self.argument(a, wants.get(i).copied().flatten(), scope))
                .collect::<Res<_>>()?;
            return Ok(vyrn_prove::Term::App(Box::new(head), args));
        }
        if let Expr::Field { expr, field, .. } = e {
            return self.member(expr, field);
        }
        let Expr::Var { name, .. } = e else {
            return Err("a tactic's argument is a name, or one applied to arguments".into());
        };
        self.named_term(name)
    }

    /// An argument a tactic's term states: a term of its own where it is a
    /// name or calls one the prover reads, else the value of `e`.
    fn argument(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<vyrn_prove::Term> {
        let of_type = |e: &Expr| match e {
            Expr::Var { name, .. } => !scope.locals.iter().any(|(n, _)| n == name),
            _ => false,
        };
        match e {
            Expr::Var { .. } => self.term(e, scope),
            Expr::Call { form, .. } if *form != ast::CallForm::Method => self.term(e, scope),
            Expr::Call { args, name, .. } if args.first().is_some_and(of_type) => {
                let Some(Expr::Var { name: of, .. }) = args.first() else {
                    unreachable!("a type is a name")
                };
                let of = self.program.spellings.written(of);
                match self.in_scope(&format!("{of}.{name}")).is_some() {
                    true => self.term(e, scope),
                    false => self.value(e, want, scope),
                }
            }
            _ => self.value(e, want, scope),
        }
    }

    /// The value `e` a term states. Where no type is known for it, why it has
    /// no meaning waits: the term may take no such argument.
    fn value(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<vyrn_prove::Term> {
        match self.open(e, true, want, scope) {
            Err(why) if want.is_none() => {
                let e = vyrn_frontend::core::check::spelled(e);
                Ok(vyrn_prove::Term::Hyp(e, why))
            }
            v => v,
        }
    }

    /// The type of each parameter of the theorem or function `name` that
    /// names no type parameter, which a number written for it has.
    fn stated_types(&mut self, name: &str, scope: &Scope) -> Vec<Option<ExprId>> {
        let of = match (self.in_scope(name), self.function(name)) {
            (Some(t), _) => (&t.type_params, &t.params),
            (None, Some(f)) => (&f.type_params, &f.params),
            (None, None) => return Vec::new(),
        };
        if !of.0.is_empty() {
            return Vec::new();
        }
        of.1.iter().map(|p| self.ty(&p.ty, scope).ok()).collect()
    }

    /// The constant `n`, or the hypothesis `name` where a tactic bound one.
    fn constant(&self, name: &str, n: Name) -> vyrn_prove::Term {
        match self.shadows.iter().any(|s| s == name) {
            true => vyrn_prove::Term::Local(name.into(), n),
            false => vyrn_prove::Term::Const(n),
        }
    }

    fn named_term(&mut self, name: &str) -> Res<vyrn_prove::Term> {
        if let Some(t) = self.cited(name) {
            return Ok(match t? {
                vyrn_prove::Term::Const(n) => self.constant(name, n),
                t => t,
            });
        }
        match self.function(name) {
            Some(f) => {
                let c = self.func(f)?.c;
                // A tactic names a function to read its body.
                if let Some(why) = self.opaque.get(f.name.as_str()) {
                    return Err(why.clone());
                }
                let (n, _) = self
                    .env
                    .store
                    .head_const(c)
                    .expect("a function is a constant");
                Ok(self.constant(name, n))
            }
            None if self.with_variant(name).is_some() => Ok(match self.ctor(name) {
                Ok((c, _)) => {
                    let (n, _) = (self.env.store.head_const(c)).expect("a constructor");
                    vyrn_prove::Term::Variant(name.into(), n)
                }
                Err(_) => vyrn_prove::Term::Name(name.into()),
            }),
            None => Ok(match self.elsewhere(name) {
                Some(why) => vyrn_prove::Term::Hyp(name.into(), why),
                None => vyrn_prove::Term::Name(name.into()),
            }),
        }
    }

    /// The theorem `written` names where the module at hand cites it: what an
    /// import binds, then the module's own. `T.law` is the law an impl proves
    /// for `T`, which every module that names `T` may cite.
    fn in_scope(&self, written: &str) -> Option<&'a ast::Theorem> {
        let p = self.program;
        let bound = (p.theorem_imports.iter())
            .find(|i| i.into == self.within && i.local == written)
            .map(|i| (&i.from, i.name.as_str()));
        let (from, name) = bound.unwrap_or((&self.within, written));
        let law = bound.is_none() && written.contains('.');
        let same = |t: &&ast::Theorem| p.spellings.written(t.name.as_str()) == name;
        let mut all = p.theorems.iter().chain(&p.lemmas).filter(same);
        all.find(|t| law || t.module == *from)
    }

    /// Why `written` is no theorem here, where it is another module's.
    fn elsewhere(&self, written: &str) -> Option<String> {
        let p = self.program;
        let t = (p.lemmas.iter()).find(|t| t.name.as_str() == written)?;
        let key = t.module.as_deref()?;
        let from = vyrn_frontend::loader::import_specifier("", key, self.std.as_deref());
        let (name, what) = (written, "theorem");
        let rule = match t.exported {
            true => vyrn_frontend::rule!(NotImported, what, name, def_module = from),
            false => vyrn_frontend::rule!(NotExported, name, target = from),
        };
        Some(rule.render())
    }

    /// The theorem a tactic cites by its written name, `None` where none
    /// has it. The root's are proved in order, so a later one has no
    /// constant yet, and the prover's refusal names it as written. An
    /// imported module's is proved where it is first cited.
    fn cited(&mut self, written: &str) -> Option<Res<vyrn_prove::Term>> {
        let t = self.in_scope(written)?;
        if t.module.is_none() {
            let n = self.theorem_name(t);
            self.taken(t, n);
            return Some(Ok(match self.env.get(n) {
                Some(_) => vyrn_prove::Term::Const(n),
                None => vyrn_prove::Term::Name(t.name.as_str().to_string()),
            }));
        }
        let n = self.theorem_name(t);
        self.taken(t, n);
        if self.env.get(n).is_none() {
            // The cited theorem's `Self` is its own impl's; the citing one's
            // comes back after it.
            let me = self.me.take();
            let proved = self.theorem(t, None);
            self.me = me;
            let why = match proved {
                Ok(()) => None,
                Err(Fail::Elab(why)) => Some(why),
                Err(Fail::Open(u)) => Some(self.unsolved(u)),
            };
            if let Some(why) = why {
                return Some(Err(format!(
                    "the theorem `{written}` it cites is not proved: {why}"
                )));
            }
        }
        Some(Ok(vyrn_prove::Term::Const(n)))
    }

    /// Readies the theorem `t`, named `n`, for a tactic that cites it: what
    /// its bounds take, which the prover's image does not record, and what
    /// each type has to give them.
    fn taken(&mut self, t: &'a ast::Theorem, n: Name) {
        if t.type_bounds.is_empty() || self.env.get(n).is_none() && !self.is_lemma(t) {
            return;
        }
        if !self.dicts.takes.contains_key(&n) {
            let o = self.open_types(&t.type_params, &t.type_bounds, true, &mut Scope::default());
            match o {
                Ok(o) if !o.given.is_empty() => drop(self.dicts.takes.insert(n, o.given)),
                _ => return,
            }
        }
        for tp in &t.type_params {
            let mut ps = self.granting(&t.type_bounds, &tp.name);
            let all = ps.len();
            ps.retain(|p| {
                p.name != Role::Eq.name() && self.protocol_path(p) != vyrn_logic::LAWFUL_EQ
            });
            // `==` is given for the types the theorem at hand names.
            if ps.len() < all {
                let named: Vec<Name> = self.types.keys().copied().collect();
                named.into_iter().for_each(|n| self.lawful(n));
            }
            self.provide(&ps);
        }
    }

    /// Whether `t` is an imported module's theorem.
    fn is_lemma(&self, t: &ast::Theorem) -> bool {
        self.program.lemmas.iter().any(|l| std::ptr::eq(l, t))
    }

    /// `T.m`, a tactic's argument: the theorem `T.m` an impl proves, or the
    /// member `m` an impl gives the type `T`, such as `Nat.add`, the
    /// definition `+` on `Nat` reads.
    fn member(&mut self, ty: &Expr, m: &str) -> Res<vyrn_prove::Term> {
        let Expr::Var { name: tn, .. } = ty else {
            return Err("a tactic's argument is a name or a type's member".into());
        };
        // `Self` is the type whose impl the theorem is proved for.
        let tn = match &self.me {
            Some(me) if tn == ast::SELF => self.program.spellings.written(me).to_string(),
            _ => tn.clone(),
        };
        let tn = &tn;
        // A type parameter's member or law is a hypothesis of that name.
        if self.bounded.iter().any(|b| b == tn) {
            return Ok(vyrn_prove::Term::Name(format!("{tn}.{m}")));
        }
        if let Some(t) = self.cited(&format!("{}.{m}", self.program.spellings.written(tn))) {
            return t;
        }
        let key = match (self.named(tn), &self.me) {
            (_, Some(me)) if self.program.spellings.written(me) == tn => me.clone(),
            (Some(d), _) => d.name.to_string(),
            _ => tn.clone(),
        };
        let c = (self.member_fn(&key, m)?)
            .ok_or_else(|| format!("no impl gives `{tn}` a member `{m}`"))?
            .c;
        // A tactic names a member to read its body.
        if let Some(why) = (self.linked_member(&key, m)).and_then(|l| self.opaque.get(&l)) {
            return Err(format!("`{tn}.{m}` has no meaning in the logic: {why}"));
        }
        let (n, _) = self
            .env
            .store
            .head_const(c)
            .expect("a function is a constant");
        Ok(vyrn_prove::Term::Const(n))
    }

    /// The function `recv.m(..)` calls: the member `m` an impl gives the
    /// receiver's type.
    fn method(&mut self, m: &str, recv: &Expr, scope: &Scope) -> Res<Sig> {
        let key = self.receiver_key(recv, scope)?;
        (self.member_fn(&key, m)?).ok_or_else(|| format!("no impl gives `{key}` a member `{m}`"))
    }

    /// The program's name of the function the impl for the type keyed
    /// `key` gives as its member `m`, where a program impl gives one.
    fn linked_member(&self, key: &str, m: &str) -> Option<String> {
        let named = |f: &Function| f.name.ends_with(&format!("${m}")) || f.name == m;
        let block = self.program.impls.iter().find(|b| {
            vyrn_frontend::types::owner_key(&b.ty).as_deref() == Some(key)
                && b.methods.iter().any(named)
        })?;
        block.member(m)
    }

    /// The key of the type of the receiver `recv`, by its own type.
    fn receiver_key(&mut self, recv: &Expr, scope: &Scope) -> Res<String> {
        let r = self.expr(recv, None, scope)?;
        self.key_of(r)
    }

    /// The key of the type of the term `r`, by its own type.
    fn key_of(&mut self, r: ExprId) -> Res<String> {
        // The receiver's own type names its impl: `Int8`'s, not the `Int`
        // it unfolds to.
        let t = self.type_of(r)?;
        let (tn, _) = (self.env.store.head_const(t)).ok_or("a receiver of no named type")?;
        let key = self.types.get(&tn).ok_or("a receiver of no logic type")?;
        Ok(key.clone())
    }

    /// The member `m` an impl gives the type keyed `key`: the program's
    /// impl's function, or a built-in type's intrinsic, which the logic
    /// reads as its model's member of the same protocol and name where the
    /// model has one, and as a function it knows nothing of otherwise.
    fn member_fn(&mut self, key: &str, m: &str) -> Res<Option<Sig>> {
        let sig = self.member_sig(key, m)?;
        // A type's `==` comes with the proofs that it is equality, so a
        // tactic reads one as a claim wherever it meets it.
        if m == Role::Eq.member(0) {
            let of = self.types.iter().find(|(_, k)| *k == key).map(|(n, _)| *n);
            of.into_iter().for_each(|n| self.lawful(n));
        }
        Ok(sig)
    }

    fn member_sig(&mut self, key: &str, m: &str) -> Res<Option<Sig>> {
        if let Some(linked) = self.linked_member(key, m) {
            let f = (self.function(&linked))
                .ok_or_else(|| format!("`{key}.{m}` has no meaning in the logic"))?;
            return self.func(f).map(Some);
        }
        let program = self.program;
        let sig = (program.protocols.iter())
            .chain(vyrn_frontend::prelude::protocols(&program.protocols))
            .filter(|p| vyrn_frontend::prelude::BUILT_IN.contains(&(p.name.as_str(), key)))
            .find_map(|p| Some((p, p.methods.iter().find(|s| s.name == m)?)));
        let Some((p, sig)) = sig else {
            return Ok(None);
        };
        self.intrinsic(&p.assoc, sig, key, m).map(Some)
    }

    /// The built-in type `key`'s intrinsic member `m`, of the protocol's
    /// signature `sig`: its model's member `m` where the model's type has
    /// one and the answer is no built-in type's value, so `Int64`'s `eq` is
    /// `Int`'s, else a constant of its type the logic knows nothing of.
    fn intrinsic(
        &mut self,
        assoc: &[(String, Option<Type>)],
        sig: &ast::MethodSig,
        key: &str,
        m: &str,
    ) -> Res<Sig> {
        let linked = format!("{}.{key}.{m}", vyrn_logic::BUILTINS);
        if let Some(sig) = self.fns.get(&linked) {
            return Ok(*sig);
        }
        let me = (vyrn_frontend::types::numeric_conv_target(key))
            .or_else(|| {
                Some(Type::string()).filter(|t| vyrn_frontend::types::built_in_key(t) == Some(key))
            })
            .ok_or_else(|| format!("`{key}` is no built-in type"))?;
        let scope = Scope::default();
        let mut xs = Vec::new();
        let recv = sig.recv.as_ref().map(|_| me.clone());
        // A built-in impl binds each associated type to the type itself:
        // `Int64`'s `Eq` compares with `Int64`.
        let own = |t: &Type| {
            let mut t = vyrn_frontend::types::with_self(t.clone(), &me);
            vyrn_frontend::types::walk_type_mut(&mut t, &mut |x| {
                if matches!(x, Type::Param(n) | Type::Named(n) if assoc.iter().any(|(a, _)| *a == **n))
                {
                    *x = me.clone();
                }
            });
            t
        };
        for t in recv.iter().chain(&sig.params) {
            let t = own(t);
            let ty = self.ty(&t, &scope)?;
            xs.push(self.local(ty));
        }
        let ret = self.ty(&own(&sig.ret), &scope)?;
        let ty = self.s().bind(true, &xs, ret);
        let st = &mut self.env.store;
        let n = st.name(&linked);
        let c = st.cnst(n, &[]);
        if self.env.get(n).is_none() {
            // A built-in type holds only some of its model's values: a sum
            // of `Int`s can leave `UInt8`, whose own sum wraps. So the
            // model's member speaks for one that answers `Bool`, never for
            // one that answers a built-in type.
            let value = match self.narrowed(ret) {
                Some(_) => None,
                None => self.modeled(key, m, &xs)?,
            };
            let decl = match value {
                Some(value) => Decl::Def {
                    name: n,
                    params: Vec::new(),
                    ty,
                    value,
                    hint: self.env.regular(value),
                },
                // No axiom: an opaque function of a value of its result
                // type, which no proof sees through.
                None => {
                    let w = (self.inhabitant(ret, 4)).ok_or_else(|| {
                        format!("`{key}.{m}` answers a type with no value in the logic")
                    })?;
                    Decl::Opaque {
                        name: n,
                        params: Vec::new(),
                        ty,
                        value: self.s().bind(false, &xs, w),
                    }
                }
            };
            // Its model's own laws may have read it since.
            if self.env.get(n).is_none() {
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{key}.{m}`: {e:?}"))?;
            }
        }
        let sig = Sig { c, types: 0 };
        self.fns.insert(linked, sig);
        Ok(sig)
    }

    /// A value of the logic type `ty`: its first constructor whose fields
    /// all have one, within `depth` constructors deep.
    fn inhabitant(&mut self, ty: ExprId, depth: u32) -> Option<ExprId> {
        let ty = self.s().whnf(ty).ok()?;
        let (head, args) = self.env.store.spine(ty);
        let (ind, ls) = self.env.store.head_const(head)?;
        let Some(Kind::Inductive {
            num_params, ctors, ..
        }) = self.env.get(ind).map(|c| &c.kind)
        else {
            return None;
        };
        let (num_params, ctors) = (*num_params as usize, ctors.to_vec());
        let ls = self.env.store.levels(ls).to_vec();
        'ctor: for k in ctors {
            let c = self.env.get(k)?;
            let (own, cty) = (c.params.to_vec(), c.ty);
            let st = &mut self.env.store;
            let mut t = st.inst_params(cty, &own, &ls);
            let mut v = st.cnst(k, &ls);
            for a in args.iter().take(num_params) {
                let vyrn_logic::Expr::Pi(_, b) = self.env.store.node(t) else {
                    continue 'ctor;
                };
                let st = &mut self.env.store;
                t = st.instantiate(b, &[*a]);
                v = st.app(v, *a);
            }
            while let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(t) {
                let field = match depth {
                    0 => None,
                    _ => self.inhabitant(d, depth - 1),
                };
                let Some(f) = field else {
                    continue 'ctor;
                };
                let st = &mut self.env.store;
                t = st.instantiate(b, &[f]);
                v = st.app(v, f);
            }
            return Some(v);
        }
        None
    }

    /// The built-in type `key`'s member `m` over the locals `xs` of its
    /// signature, as its model's member: `a.eq(b)` on the model's values,
    /// where the model has an `m`.
    fn modeled(&mut self, key: &str, m: &str, xs: &[ExprId]) -> Res<Option<ExprId>> {
        let Some(k) = self.model_of(key)? else {
            return Ok(None);
        };
        if k == key || self.member_fn(&k, m)?.is_none() {
            return Ok(None);
        }
        let n = self
            .env
            .store
            .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
        let Some(Kind::Def { value: model, .. }) = self.env.get(n).map(|c| &c.kind) else {
            return Ok(None);
        };
        let (model, me) = (*model, self.env.store.cnst(n, &[]));
        let mut scope = Scope::default();
        let mut ys = Vec::new();
        for (i, &x) in xs.iter().enumerate() {
            let t = self.s().local_type(x);
            let t = (self.env.store).replace(t, &mut |_, y, _| (y == me).then_some(model));
            let y = self.local(t);
            scope.locals.push((format!("{i}"), y));
            ys.push(y);
        }
        let args: Vec<Expr> = (0..xs.len())
            .map(|i| Expr::var(format!("{i}"), 0))
            .collect();
        let mut call = Expr::call(m, args, 0);
        if let Expr::Call { form, .. } = &mut call {
            *form = ast::CallForm::Method;
        }
        let v = self.expr(&call, None, &scope)?;
        Ok(Some(self.s().bind(false, &ys, v)))
    }

    /// The program key of the model of the built-in type `key`, the type
    /// its definition in the logic unfolds to.
    fn model_of(&mut self, key: &str) -> Res<Option<String>> {
        let n = self
            .env
            .store
            .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
        let value = match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Def { value, .. }) => *value,
            _ => return Ok(None),
        };
        let head = self.env.store.head_const(value).map(|h| h.0);
        Ok(head.and_then(|h| self.types.get(&h).cloned()))
    }

    fn function(&self, name: &str) -> Option<&'a Function> {
        (self.program.functions.iter()).find(|f| f.name.as_str() == name)
    }

    /// The kernel name of std/logic's declaration `linked`: `std.logic.`,
    /// then its written name.
    fn logic_name(&self, linked: &str) -> String {
        let spec = vyrn_frontend::loader::LOGIC_SPEC.replace('/', ".");
        format!("{spec}.{}", self.program.spellings.written(linked))
    }

    /// The logic's type for `t`: a type parameter's local, or a std/logic
    /// type's inductive applied to its arguments.
    fn ty(&mut self, t: &Type, scope: &Scope) -> Res<ExprId> {
        let (k, args): (&str, &[ast::Arg]) = match t {
            // A claim's type: the logic's sort of propositions.
            _ if *t == Type::PROP => return Ok(self.env.store.sort(self.env.store.zero())),
            Type::Bool => {
                let b = self.env.store.name(vyrn_logic::BOOL);
                return Ok(self.env.store.cnst(b, &[]));
            }
            // A run-time scalar is its own type, whose definition is its
            // model: an integer of any width an `Int`, a `String` a list.
            _ if t.is_string() || matches!(t, Type::Int | Type::IntN { .. }) => {
                let key = vyrn_frontend::types::built_in_key(t).ok_or("a scalar of no name")?;
                let n = self
                    .env
                    .store
                    .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
                if self.env.get(n).is_none() {
                    let int = self.model(t)?;
                    let st = &mut self.env.store;
                    let one = st.succ(st.zero());
                    let ty = st.sort(one);
                    let decl = Decl::Def {
                        name: n,
                        params: Vec::new(),
                        ty,
                        value: int,
                        hint: Hint::Abbrev,
                    };
                    (self.env.add(decl))
                        .map_err(|e| format!("the logic kernel refuses `{key}`: {e:?}"))?;
                    self.types.insert(n, key.to_string());
                }
                return Ok(self.env.store.cnst(n, &[]));
            }
            Type::Named(k) | Type::Param(k) => (k, &[]),
            Type::App(ast::Head::Decl(k) | ast::Head::Param(k), args) => (k, args),
            Type::Fn(params, ret) => {
                let mut xs = Vec::new();
                for t in params {
                    let t = self.ty(t, scope)?;
                    xs.push(self.local(t));
                }
                let ret = self.ty(ret, scope)?;
                return Ok(self.s().bind(true, &xs, ret));
            }
            Type::Enum(_) | Type::Record(_) => {
                let (d, args) = self.declared(t)?;
                let args: Vec<ast::Arg> = args.into_iter().map(ast::Arg::Type).collect();
                let named = Type::App(ast::Head::Decl(d.name.as_str().into()), args.into());
                return self.ty(&named, scope);
            }
            _ => return Err(format!("`{t}` has no meaning in the logic")),
        };
        if let Some((_, x)) = scope.types.iter().find(|(n, _)| n == k) {
            return Ok(*x);
        }
        if let Some((_, me)) = scope.declaring.iter().find(|(n, _)| n == k) {
            return Ok(*me);
        }
        let d = (self.named(k)).ok_or_else(|| format!("`{k}` names no declared type"))?;
        let n = self.declare(d)?;
        let mut targs = Vec::new();
        let mut levels = Vec::new();
        for a in args {
            let ast::Arg::Type(a) = a else {
                return Err(format!(
                    "`{t}` has an argument no type, which the logic has not"
                ));
            };
            let a = self.ty(a, scope)?;
            levels.push(self.universe(a)?);
            targs.push(a);
        }
        let c = self.env.store.cnst(n, &levels);
        Ok(self.env.store.apps(c, &targs))
    }

    /// Every type the program declares. An ambient sum, `Option` or
    /// `Result`, whose home's copy the link drops, is reached only by its
    /// name ([`Elab::named`]), a variant ([`Elab::with_variant`]) or its
    /// shape, so a compile parses its home only when a theorem reads it.
    fn decls(&self) -> impl Iterator<Item = &'a ast::TypeDecl> {
        self.decls.iter().map(|d| &**d)
    }

    /// The kernel name of the program's declaration `d`: its module's path
    /// and its written name.
    fn kernel_name(&self, d: &ast::TypeDecl) -> String {
        let path = self.module_path(&d.module);
        format!("{path}.{}", self.program.spellings.written(&d.name))
    }

    /// std/logic's `Int`, the model of a run-time integer.
    /// The logic type the run-time scalar type `t` stands for: an integer
    /// of any width is an `Int`, and a `String` the `List` of its bytes.
    fn model(&mut self, t: &Type) -> Res<ExprId> {
        if !t.is_string() {
            return self.int();
        }
        let d = (self.decls())
            .find(|d| self.kernel_name(d) == vyrn_logic::LIST)
            .ok_or_else(|| {
                let logic = vyrn_frontend::loader::LOGIC_SPEC;
                format!("a `String` is a list of the logic where {logic} is imported")
            })?;
        let byte = Type::IntN {
            bits: 8,
            signed: false,
        };
        let list = Type::App(
            ast::Head::Decl(d.name.as_str().into()),
            [ast::Arg::Type(byte)].into(),
        );
        self.ty(&list, &Scope::default())
    }

    fn int(&mut self) -> Res<ExprId> {
        let int = vyrn_logic::INT[0];
        let d = (self.decls())
            .find(|d| self.kernel_name(d) == int)
            .ok_or_else(|| {
                let logic = vyrn_frontend::loader::LOGIC_SPEC;
                format!("a run-time integer is an integer of the logic where {logic} is imported")
            })?;
        let n = self.declare(d)?;
        Ok(self.env.store.cnst(n, &[]))
    }

    /// Gives the prover the type `tn`'s `==` and its proofs that it is
    /// equality ([`vyrn_logic::LAWFUL_EQ`]), where the program proves them. A
    /// law not proved yet, as while the impl proves it, is given once it is.
    fn lawful(&mut self, tn: Name) {
        let st = &mut self.env.store;
        let of = st.name(vyrn_logic::LAWFUL_EQ);
        let laws = vyrn_logic::LAWS.map(|l| st.name(l));
        if self.dicts.have.contains_key(&(tn, of, laws[1])) || self.deciding.contains(&tn) {
            return;
        }
        let Some(key) = self.types.get(&tn).cloned() else {
            return;
        };
        let program = self.program;
        let lawful = (program.protocols.iter())
            .find(|p| self.protocol_path(p) == vyrn_logic::LAWFUL_EQ)
            .map(|p| &p.name);
        let proves = |b: &ast::ImplBlock| {
            Some(&b.protocol) == lawful
                && vyrn_frontend::types::owner_key(&b.ty).as_deref() == Some(key.as_str())
        };
        if !program.impls.iter().any(proves) {
            // The prover's image holds the proofs of the types it names.
            let ring = self
                .env
                .store
                .name(&format!("{}.ringOf", vyrn_logic::ARITH));
            if self.env.get(ring).is_some() {
                (self.dicts.read(LAWS, &mut self.env.store, |ty| ty == tn))
                    .expect("prove.laws holds what vyrn_prove::Dicts wrote");
            }
            return;
        }
        self.deciding.push(tn);
        let me = self.me.take();
        let found = vyrn_logic::LAWS.map(|l| {
            let ty = self.program.spellings.written(&key).to_string();
            match self.cited(&format!("{ty}.{l}")) {
                Some(Ok(vyrn_prove::Term::Const(n))) => Some(n),
                _ => None,
            }
        });
        self.me = me;
        self.deciding.retain(|d| *d != tn);
        let member = Role::Eq.member(0);
        let (Ok(Some(eq)), [Some(refl), Some(sound)]) = (self.member_sig(&key, member), found)
        else {
            return;
        };
        let (eq, _) = self.env.store.head_const(eq.c).expect("a constant");
        let st = &mut self.env.store;
        let (eq_of, member) = (st.name(Role::Eq.name()), st.name(member));
        let have = &mut self.dicts.have;
        have.insert((tn, eq_of, member), eq);
        have.insert((tn, of, laws[0]), refl);
        have.insert((tn, of, laws[1]), sound);
    }

    /// The declaration named `key`: the program's, else an ambient sum's.
    fn named(&self, key: &str) -> Option<&'a ast::TypeDecl> {
        let sums = vyrn_frontend::sums::all().iter();
        (self.decls().find(|d| d.name == key))
            .or_else(|| sums.filter(|s| s.name == key).map(|s| s.decl()).next())
    }

    /// The sum with a case `name`: the program's, else an ambient sum's.
    fn with_variant(&self, name: &str) -> Option<&'a ast::TypeDecl> {
        let sums = vyrn_frontend::sums::all().iter();
        (self.decls())
            .filter(|d| declares_cases(d))
            .find(|d| matches!(&d.base, Type::Enum(vs) if vs.iter().any(|v| v.name == name)))
            .or_else(|| {
                sums.filter(|s| s.variants.iter().any(|v| v.0 == name))
                    .map(|s| s.decl())
                    .next()
            })
    }

    /// The kernel's name for the case `linked`: as its module wrote it, unless
    /// another case of a union that holds it is written alike.
    fn case_name(&self, linked: &str) -> String {
        let written = self.program.spellings.written(linked);
        let alike = |d: &ast::TypeDecl| match &d.base {
            Type::Enum(vs) => {
                vs.iter().any(|v| v.name == linked)
                    && (vs.iter()).any(|v| {
                        v.name != linked && self.program.spellings.written(&v.name) == written
                    })
            }
            _ => false,
        };
        match written != linked && self.decls().any(alike) {
            true => linked.to_string(),
            false => written.to_string(),
        }
    }

    /// The declaration a resolved enum or record `t` instantiates, and its
    /// type arguments: the checker writes `Option<Nat>` as its variants. A
    /// shape two declarations instantiate names neither.
    fn declared(&self, t: &Type) -> Res<(&'a ast::TypeDecl, Vec<Type>)> {
        let mut found = Vec::new();
        let sums = (vyrn_frontend::sums::all().iter())
            .filter(|s| matches!(t, Type::Enum(vs) if s.is(vs)))
            .map(|s| s.decl());
        for d in self.decls().chain(sums) {
            let ps: Vec<&str> = d.type_params.iter().map(|p| p.name.as_str()).collect();
            let mut args = vec![None; ps.len()];
            let shaped = match (&d.base, t) {
                (Type::Enum(_), Type::Enum(_)) => declares_cases(d),
                (Type::Record(_), Type::Record(_)) => true,
                _ => false,
            };
            if shaped && d.predicate.is_none() && unify(&ordered(&d.base, t), t, &ps, &mut args) {
                if let Some(args) = args.into_iter().collect::<Option<Vec<Type>>>() {
                    found.push((d, args));
                }
            }
        }
        match found.len() {
            1 => Ok(found.pop().expect("one")),
            0 => Err(format!("`{t}` has no meaning in the logic")),
            _ => Err(format!("`{t}` is the shape of more than one declared type")),
        }
    }

    /// The kernel name of the program's type `d`: its module's path, then
    /// its written name, so a program's own `Nat` is never std/logic's.
    fn type_name(&self, d: &ast::TypeDecl) -> String {
        let home = vyrn_frontend::sums::all().iter().find(|s| s.name == d.name);
        let path = match home {
            Some(s) => s.home.replace('/', "."),
            None => self.module_path(&d.module).to_string(),
        };
        format!("{path}.{}", self.program.spellings.written(&d.name))
    }

    /// The kernel path of the module `module`: `std.logic` for std/logic,
    /// `root` for the root file, computed once per module.
    fn module_path(&self, module: &Option<ast::Name>) -> std::rc::Rc<str> {
        if let Some(p) = self.paths.borrow().get(module) {
            return p.clone();
        }
        let path: std::rc::Rc<str> = match module {
            None => self.root.clone(),
            Some(key) => {
                let spec =
                    vyrn_frontend::loader::import_specifier("", key.as_str(), self.std.as_deref());
                let path = spec.trim_start_matches("./").replace('/', ".");
                // A local module's specifier is relative.
                match spec.starts_with('.') {
                    true => format!("{LOCAL}.{path}").into(),
                    false => path.into(),
                }
            }
        };
        self.paths.borrow_mut().insert(module.clone(), path.clone());
        path
    }

    /// The kernel name of the theorem `t`: its module's path and
    /// its written name, as every declaration's.
    fn theorem_name(&mut self, t: &ast::Theorem) -> Name {
        let pre = match (&t.module, self.root_name) {
            (Some(_), _) => {
                let path = self.module_path(&t.module);
                self.env.store.name(&path)
            }
            (None, Some(n)) => n,
            (None, None) => {
                let path = self.root.clone();
                *self.root_name.insert(self.env.store.name(&path))
            }
        };
        // An impl's theorem is `Nat.assoc`: its type's part, then its own.
        (t.name.as_str().split('.')).fold(pre, |of, part| self.env.store.name_str(of, part))
    }

    /// The inductive of the program's enum or record `d`, declared from its
    /// Vyrn source: a universe parameter per type parameter, and a
    /// constructor per variant, or one taking a record's fields in order.
    /// Where the logic already holds an inductive of its name, each
    /// constructor must have the type the source gives it, in order.
    fn declare(&mut self, d: &ast::TypeDecl) -> Res<Name> {
        if let Some(&n) = self.declared.get(&std::ptr::from_ref(d)) {
            return Ok(n);
        }
        let n = self.declare_new(d)?;
        self.declared.insert(std::ptr::from_ref(d), n);
        Ok(n)
    }

    fn declare_new(&mut self, d: &ast::TypeDecl) -> Res<Name> {
        let name = self.type_name(d);
        let n = self.env.store.name(&name);
        if self.types.contains_key(&n) {
            return Ok(n);
        }
        let variants: Vec<(&str, Vec<&Type>)> = match &d.base {
            Type::Enum(vs) if declares_cases(d) && d.predicate.is_none() => (vs.iter())
                .map(|v| (v.name.as_str(), v.payload.iter().collect()))
                .collect(),
            Type::Record(fs) if d.predicate.is_none() => {
                vec![("mk", fs.iter().map(|f| &f.ty).collect())]
            }
            _ => return Err(format!("`{}` is no type of the logic", d.name)),
        };
        let mut scope = Scope::default();
        let Opened { levels, xs: ps, .. } =
            self.open_types(&d.type_params, &ast::Bounds::default(), false, &mut scope)?;
        let st = &mut self.env.store;
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let top = (ls.iter().copied())
            .reduce(|m, l| st.level(Level::Max(m, l)))
            .unwrap_or(st.zero());
        let top = st.succ(top);
        let sort = st.sort(top);
        let me = st.cnst(n, &ls);
        let me = st.apps(me, &ps);
        scope.declaring.push((d.name.clone(), me));
        let mut ctors = Vec::new();
        for (ctor, fields) in variants {
            let ctor = self.case_name(ctor);
            let mut xs = Vec::new();
            for t in fields {
                let t = self.ty(t, &scope)?;
                xs.push(self.local(t));
            }
            let mut s = self.s();
            let ty = s.bind(true, &xs, me);
            let ty = s.bind(true, &ps, ty);
            ctors.push((self.env.store.name_str(n, &ctor), ty));
        }
        let held = match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => Some(ctors.to_vec()),
            Some(_) => return Err(format!("the logic's `{name}` is no inductive")),
            None => None,
        };
        match held {
            Some(held) => {
                let same = held.len() == ctors.len()
                    && held.iter().zip(&ctors).all(|(&k, &(_, ty))| {
                        let c = self.env.get(k).expect("a constructor of the logic");
                        let (own, known) = (c.params.to_vec(), c.ty);
                        let known = self.env.store.inst_params(known, &own, &ls);
                        own.len() == ls.len() && self.s().is_def_eq(known, ty).unwrap_or(false)
                    });
                if !same {
                    return Err(format!("`{}` is not the logic's `{name}`", d.name));
                }
            }
            None => {
                let ty = self.s().bind(true, &ps, sort);
                let decl = Decl::Inductive(vyrn_logic::Inductive {
                    params: levels,
                    num_params: ps.len() as u32,
                    types: vec![vyrn_logic::IndType { name: n, ty, ctors }],
                });
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{}`: {e:?}", d.name))?;
            }
        }
        self.types.insert(n, d.name.clone());
        Ok(n)
    }

    /// The declaration of the logic type `ind`, where the program has one.
    fn declared_of(&self, ind: Name) -> Option<&'a ast::TypeDecl> {
        let key = self.types.get(&ind)?;
        self.named(key)
    }

    /// The constructors of the inductive `ind`, each by the name of the
    /// variant it is, in order: a record's one constructor is `mk`.
    fn variants(&self, ind: Name) -> Res<Vec<(Name, String)>> {
        let Some(Kind::Inductive { ctors, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Err("a type of the logic that is no inductive".into());
        };
        let ctors = ctors.to_vec();
        let key = self
            .types
            .get(&ind)
            .ok_or("a type the logic did not declare")?;
        let d = self.named(key).ok_or("a type no program declares")?;
        let names: Vec<String> = match &d.base {
            Type::Enum(vs) => vs.iter().map(|v| v.name.clone()).collect(),
            _ => vec!["mk".into()],
        };
        Ok(ctors.iter().copied().zip(names).collect())
    }

    /// The constructors of an inductive no Vyrn source declares, such as `Bool`,
    /// each by the last part of its own name.
    fn own_ctors(&self, ind: Name) -> Vec<(Name, String)> {
        let Some(Kind::Inductive { ctors, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Vec::new();
        };
        let short = |c: &Name| {
            let name = self.env.store.show_name(*c);
            (*c, name.rsplit('.').next().unwrap_or(&name).to_string())
        };
        ctors.iter().map(short).collect()
    }

    /// The level `u` of the type `ty : Type u`.
    fn universe(&mut self, ty: ExprId) -> Res<LevelId> {
        let l = self.sort_level(ty)?;
        (self.env.store.level_below(l))
            .ok_or_else(|| "a type argument that is a proposition".into())
    }

    /// Declares what every claim and tactic reads where std/logic is the
    /// root: `Bool`, equality and the connectives. Every other program has
    /// them of the image std/logic was proved into.
    fn found(&mut self) -> Res<()> {
        let equal = self.env.eq();
        if self.founded || self.env.get(equal).is_some() {
            return Ok(());
        }
        self.founded = true;
        let st = &mut self.env.store;
        let one = st.succ(st.zero());
        let ty = st.sort(one);
        let [name, off, on] =
            [vyrn_logic::BOOL, vyrn_logic::OFF, vyrn_logic::ON].map(|n| st.name(n));
        let boolean = st.cnst(name, &[]);
        let ctors = vec![(off, boolean), (on, boolean)];
        let decl = Decl::Inductive(vyrn_logic::Inductive {
            params: Vec::new(),
            num_params: 0,
            types: vec![vyrn_logic::IndType { name, ty, ctors }],
        });
        (self.env.add(decl)).map_err(|e| format!("the logic kernel refuses `Bool`: {e:?}"))?;
        for name in [
            vyrn_logic::EQ,
            vyrn_logic::AND,
            vyrn_logic::OR,
            vyrn_logic::TRUE,
            vyrn_logic::FALSE,
            vyrn_logic::NOT,
        ] {
            let f = self.logic_fn(name)?;
            self.func(f)?;
        }
        Ok(())
    }

    /// The constant of the logic function `f`, elaborated once.
    fn func(&mut self, f: &Function) -> Res<Sig> {
        self.found()?;
        if let Some(sig) = self.fns.get(f.name.as_str()) {
            return Ok(*sig);
        }
        let shown = f.name.as_str();
        if self.open.iter().any(|n| n == shown) {
            return Err(format!(
                "`{shown}` calls itself outside a `match` on a parameter that is its whole body"
            ));
        }
        let stmts = f.body.written().map(|b| &b.stmts[..]).unwrap_or_default();
        let mut scope = Scope::default();
        let Opened {
            levels,
            mut xs,
            given,
            ..
        } = self.open_types(&f.type_params, &f.type_bounds, false, &mut scope)?;
        for p in &f.params {
            let ty = self.ty(&p.ty, &scope)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
        }
        let ret = self.ty(&f.ret, &scope)?;
        if let Some(rules) = &f.rules {
            let heads = xs.len() - f.params.len();
            return self.ruled(f, rules, stmts, (levels, xs, heads), given, &scope);
        }
        self.open.push(shown.to_string());
        let value = match stmts {
            [Stmt::Return {
                value: Some(Expr::Match {
                    scrutinee, arms, ..
                }),
                ..
            }] => self.matched(f, scrutinee, arms, ret, &scope, true),
            _ => self.block(f, stmts, ret, &scope),
        };
        self.open.pop();
        // A body the logic has no meaning for makes the function opaque, as
        // a built-in's intrinsic is: a proof may rewrite its calls, never
        // read through one. A recursive call outside its `match` stays an
        // error, as does a result type with no value.
        let (value, opaque) = match value {
            Ok(v) => (v, false),
            Err(why) if why.contains("calls itself") => return Err(why),
            Err(why) => {
                let w = self.inhabitant(ret, 4).ok_or_else(|| why.clone())?;
                self.opaque.insert(shown.to_string(), why);
                (w, true)
            }
        };
        let mut s = self.s();
        let value = s.bind(false, &xs, value);
        let ty = s.bind(true, &xs, ret);
        let name = self.linked_name(f);
        let st = &mut self.env.store;
        let n = st.name(&name);
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let c = st.cnst(n, &ls);
        match self.env.get(n) {
            // The export defines it: the Vyrn body must be that definition.
            Some(_) => {
                let mut s = self.s();
                let known = s.infer(c).map_err(|e| format!("{e:?}"))?;
                if !s.is_def_eq(known, ty).unwrap_or(false)
                    || !s.is_def_eq(c, value).unwrap_or(false)
                {
                    return Err(format!("`{shown}` is not the logic's `{name}`"));
                }
            }
            None => {
                let decl = match opaque {
                    true => Decl::Opaque {
                        name: n,
                        params: levels,
                        ty,
                        value,
                    },
                    false => Decl::Def {
                        name: n,
                        params: levels,
                        ty,
                        value,
                        hint: self.env.regular(value),
                    },
                };
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{shown}`: {e:?}"))?;
            }
        }
        let sig = Sig {
            c,
            types: f.type_params.len(),
        };
        if !given.is_empty() {
            self.dicts.takes.insert(n, given);
        }
        self.fns.insert(f.name.as_str().to_string(), sig);
        Ok(sig)
    }

    /// The proposition `f`, given by its rules: an inductive family of
    /// proofs with a constructor for each rule. Its first `heads` of `xs` are
    /// its parameters, the types it is over; its own arguments are indices,
    /// which each rule's claim fixes.
    fn ruled(
        &mut self,
        f: &Function,
        rules: &[ast::PropRule],
        claims: &[Stmt],
        (levels, xs, heads): (Vec<Name>, Vec<ExprId>, usize),
        given: Vec<vyrn_prove::Given>,
        scope: &Scope,
    ) -> Res<Sig> {
        let shown = f.name.as_str().to_string();
        let name = self.linked_name(f);
        let n = self.env.store.name(&name);
        let prop = self.env.store.sort(self.env.store.zero());
        let ty = self.s().bind(true, &xs, prop);
        let types = f.type_params.len();
        // While its rules are read the proposition is a local, which the
        // constant then replaces.
        let open = self.local(ty);
        self.fns.insert(shown.clone(), Sig { c: open, types });
        self.reading.push((open, shown.clone()));
        let read: Res<Vec<ExprId>> = (claims.iter())
            .map(|s| match s {
                Stmt::Return {
                    value: Some(claim), ..
                } => self.prop(claim, scope),
                _ => Err("a rule with no claim".into()),
            })
            .collect();
        self.fns.remove(&shown);
        self.reading.pop();
        let read = read?;
        for (other, name) in self.reading.clone() {
            let mut named = false;
            for &claim in &read {
                (self.env.store).replace(claim, &mut |_, y, _| {
                    named |= y == other;
                    None
                });
            }
            if named {
                return Err(format!(
                    "the rules of `{shown}` and of `{name}` name each other"
                ));
            }
        }
        let held = heads + self.held_by_rules(open, (&xs, heads), &f.params, &read)?;
        let st = &mut self.env.store;
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let c = st.cnst(n, &ls);
        let mut ctors = Vec::new();
        for (rule, claim) in rules.iter().zip(read) {
            let st = &mut self.env.store;
            let claim = st.replace(claim, &mut |_, y, _| (y == open).then_some(c));
            let claim = self.s().bind(true, &xs[..held], claim);
            ctors.push((self.env.store.name_str(n, &rule.name), claim));
        }
        if let Some(held) = self.env.get(n) {
            // The image declares it: the rules here must be its own.
            let held = match &held.kind {
                Kind::Inductive { ctors, .. } => ctors.to_vec(),
                _ => Vec::new(),
            };
            let mut same = held.len() == ctors.len();
            for (&k, &(own, claim)) in held.iter().zip(&ctors) {
                let known = self.env.get(k).expect("a constructor of the logic");
                let (params, ty) = (known.params.to_vec(), known.ty);
                let ty = self.env.store.inst_params(ty, &params, &ls);
                same &= k == own
                    && params.len() == ls.len()
                    && self.s().is_def_eq(ty, claim).unwrap_or(false);
            }
            if !same {
                return Err(format!("`{shown}` is not the logic's `{name}`"));
            }
        } else {
            let decl = Decl::Inductive(vyrn_logic::Inductive {
                params: levels,
                num_params: held as u32,
                types: vec![vyrn_logic::IndType { name: n, ty, ctors }],
            });
            (self.env.add(decl)).map_err(|e| match e {
                vyrn_logic::KernelError::NotPositive { ctor, .. } => format!(
                    "its rule `{}` has a premise that takes a proof of `{shown}`, \
                     and a rule may only be given one",
                    ctor.rsplit('.').next().unwrap_or_default()
                ),
                e => format!("the logic kernel refuses `{shown}`: {e:?}"),
            })?;
        }
        if !given.is_empty() {
            self.dicts.takes.insert(n, given);
        }
        let sig = Sig { c, types };
        self.fns.insert(shown, sig);
        Ok(sig)
    }

    /// How many of the parameters past `heads` the rules of the proposition
    /// `open` hold fixed: those up to the last one a claim names. Every claim passes
    /// each on as it is, or the rules give no family over them. The rest are
    /// indices, which each rule sets.
    fn held_by_rules(
        &mut self,
        open: ExprId,
        (xs, heads): (&[ExprId], usize),
        written: &[ast::Param],
        claims: &[ExprId],
    ) -> Res<usize> {
        let (mut held, params) = (0, &xs[heads..]);
        for &claim in claims {
            self.env.store.replace(claim, &mut |_, y, _| {
                if let Some(i) = params.iter().position(|&x| x == y) {
                    held = held.max(i + 1);
                }
                None
            });
        }
        let mut moved = None;
        for &claim in claims {
            self.env.store.replace(claim, &mut |st, y, _| {
                let (f, args) = st.spine(y);
                if f == open && args.len() == xs.len() {
                    let mut own = args[heads..].iter().zip(params).take(held);
                    moved = moved.or(own.position(|(a, x)| a != x));
                }
                None
            });
        }
        match moved {
            None => Ok(held),
            Some(i) => Err(format!(
                "a rule names its parameter `{}`, so each rule passes `{}` on as it is",
                written[held - 1].name,
                written[i].name
            )),
        }
    }

    /// `f`'s kernel name: a std/logic impl member's is its type's, then the
    /// member, and any other std/logic function's is its logic name; any
    /// other function's is its linked name.
    fn linked_name(&self, f: &Function) -> String {
        let name = f.name.as_str();
        match (name.split_once('$'), name.rsplit_once('$')) {
            _ if !self.program.logic_only(&f.module) => {
                format!(
                    "{}.{}",
                    self.module_path(&f.module),
                    self.program.spellings.written(name)
                )
            }
            (Some((_, rest)), Some((_, member))) => {
                let ty = &rest[..rest.len() - member.len() - 1];
                format!("{}.{member}", self.logic_name(ty))
            }
            _ => self.logic_name(name),
        }
    }

    /// The value `e` of a statement or an arm of `f`, of type `ret`: a
    /// `match` splits on a local without recursing ([`Self::matched`]);
    /// anything else is an expression.
    fn body(&mut self, f: &Function, e: &Expr, ret: ExprId, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Match {
                scrutinee, arms, ..
            } => self.matched(f, scrutinee, arms, ret, scope, false),
            // A `Prop` function's value is a claim, a `Bool` one included.
            _ if self.is_prop(ret) => self.prop(e, scope),
            _ => self.expr(e, Some(ret), scope),
        }
    }

    /// Whether `ty` is `Prop`, the sort of claims, however its level is
    /// written.
    fn is_prop(&mut self, ty: ExprId) -> bool {
        let zero = self.env.store.zero();
        match self.env.store.node(ty) {
            vyrn_logic::Expr::Sort(l) => self.env.store.level_eq(l, zero),
            _ => false,
        }
    }

    /// `match x { arms }` of type `ret`, `x` a local: the recursor of its
    /// type. If `recursive`, the `match` is `f`'s whole body, `x` is one of
    /// its parameters, and the recursor is `f`'s structural recursion as
    /// Lean's equation compiler builds it: each parameter some recursive
    /// call changes is generalized in the motive, and a call on a field of
    /// `x` is that field's induction hypothesis applied to the changed
    /// arguments.
    fn matched(
        &mut self,
        f: &Function,
        scrutinee: &Expr,
        arms: &[ast::MatchArm],
        ret: ExprId,
        scope: &Scope,
        recursive: bool,
    ) -> Res<ExprId> {
        let Expr::Var { name: x, .. } = scrutinee else {
            return Err("a `match` in the logic is on a local".into());
        };
        let major = (scope.locals.iter().rev())
            .find(|(n, _)| n == x)
            .map(|p| p.1)
            .ok_or_else(|| format!("`{x}` is no local of `{}`", f.name.as_str()))?;
        let names: Vec<String> = (f.params.iter())
            .map(|p| p.name.as_str().to_string())
            .collect();
        let on = (names.iter().position(|p| p == x)).filter(|_| recursive);
        let mut changed = vec![false; names.len()];
        for e in arms.iter().filter_map(|a| a.body.as_expr()) {
            ast::each_expr_in(e, &mut |e| {
                match e {
                    Expr::Call {
                        name, args, form, ..
                    } if name == f.name.as_str()
                        || (*form == ast::CallForm::Method
                            && f.name.ends_with(&format!("${name}"))) =>
                    {
                        for (i, (a, p)) in args.iter().zip(&names).enumerate() {
                            changed[i] |= !matches!(a, Expr::Var { name, .. } if name == p);
                        }
                    }
                    // An operator is its member, whose operands it may swap.
                    Expr::Binary { op, .. }
                        if vyrn_frontend::prelude::operator(ast::Sign::Bin(*op))
                            .is_some_and(|o| f.name.ends_with(&format!("${}", o.member))) =>
                    {
                        changed.fill(true);
                    }
                    _ => {}
                }
                true
            });
        }
        let general: Vec<usize> = match on {
            Some(on) => (0..names.len())
                .filter(|&i| i != on && changed[i])
                .collect(),
            None => Vec::new(),
        };
        let gen: Vec<ExprId> = general.iter().map(|&i| scope.locals[i].1).collect();
        let ind_ty = self.s().local_type(major);
        let (head, params) = self.env.store.spine(ind_ty);
        let (ind, ils) =
            (self.env.store.head_const(head)).expect("a parameter's type is a constant");
        let Some(Kind::Inductive { .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Err(format!("`{x}`'s type is no inductive"));
        };
        let ctors = match self.types.contains_key(&ind) {
            true => self.variants(ind)?,
            false => self.own_ctors(ind),
        };
        // A `Bool`'s literals are its constructors; no other type's are.
        if let Some(l) = (arms.iter()).find_map(|a| match &a.pattern {
            ast::Pattern::Literals(ls, _) => ls.iter().find(|l| !l.is_of(&Type::Bool)),
            _ => None,
        }) {
            return Err(format!("the logic matches constructors, and `{l}` is none"));
        }
        let ils = self.env.store.levels(ils).to_vec();
        let target = self.s().bind(true, &gen, ret);
        let level = self.sort_level(target)?;
        let rec = self.env.store.name_str(ind, "rec");
        let rec = self.env.store.cnst(rec, &[&[level][..], &ils].concat());
        let motive = self.env.store.lam(ind_ty, target);
        let mut minors = Vec::new();
        let decl = self.types.get(&ind).and_then(|key| self.named(key));
        let record = decl.is_some_and(|d| matches!(d.base, Type::Record(_)));
        for (k, short) in ctors {
            // The arm of the constructor, else the arm of every other.
            let arm = (arms.iter())
                .find(|a| match &a.pattern {
                    // The one arm of a `match` on a record names the record.
                    ast::Pattern::Variant(v, ..) => record || *v == short,
                    ast::Pattern::Literals(ls, _) => ls.iter().any(|l| l.to_string() == short),
                    _ => false,
                })
                .or_else(|| {
                    (arms.iter())
                        .find(|a| matches!(a.pattern, ast::Pattern::Wild(_) | ast::Pattern::Other))
                })
                .ok_or_else(|| format!("no arm matches `{short}`"))?;
            let binders = match &arm.pattern {
                ast::Pattern::Variant(_, binders, _) => &binders[..],
                _ => &[],
            };
            // The constructor's fields after the type's parameters, then an
            // induction hypothesis for each field of the matched type.
            let ctor = self.env.store.cnst(k, &ils);
            let mut ctor_ty = self.s().infer(ctor).map_err(|e| format!("{e:?}"))?;
            for p in &params {
                let ctor_whnf = self.s().whnf(ctor_ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(_, body) = self.env.store.node(ctor_whnf) else {
                    return Err(format!("`{short}` takes fewer parameters than its type"));
                };
                ctor_ty = self.env.store.instantiate(body, &[*p]);
            }
            let r: Rec;
            let mut fields = Vec::new();
            let mut inner = scope.clone();
            // Each field of the constructor; the arm names those it binds.
            loop {
                let ctor_whnf = self.s().whnf(ctor_ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, body) = self.env.store.node(ctor_whnf) else {
                    break;
                };
                let x = self.local(d);
                ctor_ty = self.env.store.instantiate(body, &[x]);
                if let Some(b) = binders.get(fields.len()) {
                    inner.locals.push((b.name.clone(), x));
                }
                fields.push(x);
            }
            if record && fields.len() > binders.len() {
                return Err("the logic matches no record with a field of one value".into());
            }
            if fields.len() < binders.len() {
                return Err(format!("`{short}` has fewer fields than the arm binds"));
            }
            for (b, of) in &arm.alias {
                let of = (inner.locals.iter().rev()).find(|(n, _)| n == of);
                let x = of.expect("an alias names a payload").1;
                inner.locals.push((b.name.clone(), x));
            }
            // In the arm the matched local is its pattern, as Lean's match
            // generalizes its discriminant: a minor premise that read the
            // local itself would differ at each step of the recursion.
            let pattern = self.env.store.apps(ctor, &params);
            let pattern = self.env.store.apps(pattern, &fields);
            inner.locals.push((x.clone(), pattern));
            let mut ihs = Vec::new();
            for &x in &fields {
                let t = self.s().local_type(x);
                if self.env.store.head_const(t).map(|h| h.0) == Some(ind) {
                    let ih_ty = self.env.store.app(motive, x);
                    let ih_ty = self.s().whnf_core(ih_ty).map_err(|e| format!("{e:?}"))?;
                    let ih = self.local(ih_ty);
                    ihs.push((x, ih));
                }
            }
            let mut ys = Vec::new();
            for &i in &general {
                let t = self.s().local_type(scope.locals[i].1);
                let y = self.local(t);
                inner.locals.push((names[i].clone(), y));
                ys.push(y);
            }
            if let Some(on) = on {
                r = Rec {
                    name: f.name.as_str().to_string(),
                    params: names.clone(),
                    on,
                    general: general.clone(),
                    ihs: ihs.clone(),
                };
                inner.rec = Some(&r);
            }
            let v = match &arm.body {
                ast::ArmBody::Expr(e) => self.body(f, e, ret, &inner)?,
                ast::ArmBody::Block(b) => self.block(f, &b.stmts, ret, &inner)?,
            };
            let bound: Vec<ExprId> = (fields.iter().copied())
                .chain(ihs.iter().map(|p| p.1))
                .chain(ys)
                .collect();
            minors.push(self.s().bind(false, &bound, v));
        }
        let mut args = params;
        args.push(motive);
        args.extend(minors);
        args.push(major);
        args.extend(gen);
        Ok(self.env.store.apps(rec, &args))
    }

    /// The value of `f`'s statements `stmts`, of type `ret`: `return e`
    /// ends it, `let` puts its value in place of its name in the statements
    /// after it, and `if` is std/logic's `choose`, each branch followed by the statements after the `if`.
    fn block(&mut self, f: &Function, stmts: &[Stmt], ret: ExprId, scope: &Scope) -> Res<ExprId> {
        match stmts {
            [Stmt::Return { value: Some(e), .. }, ..] => self.body(f, e, ret, scope),
            // A `match` that ends the body: each arm's block returns.
            [Stmt::Expr(
                Expr::Match {
                    scrutinee, arms, ..
                },
                _,
            )] => self.matched(f, scrutinee, arms, ret, scope, false),
            [Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            }, rest @ ..] => {
                // The statements after the `if` are read in each branch's scope, so a name a
                // branch declares and goes on with would stand for the outer one there.
                let blocks = std::iter::once(then_block).chain(else_block);
                let kept = blocks.filter(|b| !matches!(b.stmts.last(), Some(Stmt::Return { .. })));
                for s in kept.flat_map(|b| &b.stmts) {
                    if let (Stmt::Let { name, line, .. }, false) = (s, rest.is_empty()) {
                        return Err(format!(
                            "`{}` binds `{name}` at line {line} in a block it goes on from, and the logic reads such a block only where it returns",
                            f.name.as_str()
                        ));
                    }
                }
                let then: Vec<Stmt> = then_block.stmts.iter().chain(rest).cloned().collect();
                let other = else_block.iter().flat_map(|b| &b.stmts);
                let other: Vec<Stmt> = other.chain(rest).cloned().collect();
                let x = self.block(f, &then, ret, scope)?;
                let y = self.block(f, &other, ret, scope)?;
                self.ite(cond, x, y, ret, scope)
            }
            [Stmt::Let {
                name,
                mutable: false,
                ty,
                value,
                ..
            }, rest @ ..] => {
                let want = ty.as_ref().map(|t| self.ty(t, scope)).transpose()?;
                let x = self.expr(value, want, scope)?;
                let mut inner = scope.clone();
                // A value whose own type is not the declared one, a literal
                // `Int` of a `let n: Int64`, is the argument of a function of
                // the declared type, so a member call names that type's impl.
                if let Some(w) = want.filter(|w| self.type_of(x).is_ok_and(|t| t != *w)) {
                    let y = self.local(w);
                    inner.locals.push((name.clone(), y));
                    let body = self.block(f, rest, ret, &inner)?;
                    let lam = self.s().bind(false, &[y], body);
                    return Ok(self.env.store.app(lam, x));
                }
                inner.locals.push((name.clone(), x));
                self.block(f, rest, ret, &inner)
            }
            [Stmt::Let { name, line, .. }, ..] => Err(format!(
                "`{}` binds `{name}` with `let mut` at line {line}, and the logic binds each name once",
                f.name.as_str()
            )),
            [s, ..] => Err(format!(
                "`{}`'s body holds a statement at line {} the logic has no meaning for: it reads `let`, `if` and `return`",
                f.name.as_str(),
                s.line()
            )),
            [] => Err(format!("`{}`'s body ends in no `return`", f.name.as_str())),
        }
    }

    /// `if cond { x } else { y }` of type `ty`: std/logic's `choose`, whose
    /// own `if` is `Bool`'s recursor.
    fn ite(&mut self, cond: &Expr, x: ExprId, y: ExprId, ty: ExprId, scope: &Scope) -> Res<ExprId> {
        let c = self.truth(cond, scope)?;
        self.choose(c, x, y, ty)
    }

    fn choose(&mut self, c: ExprId, x: ExprId, y: ExprId, ty: ExprId) -> Res<ExprId> {
        let level = self.sort_level(ty)?;
        let choose = self.env.store.name(vyrn_prove::CHOOSE);
        if self.env.get(choose).is_none() {
            let f = self.logic_fn(vyrn_prove::CHOOSE)?;
            if self.open.last().is_some_and(|n| n == f.name.as_str()) {
                let st = &mut self.env.store;
                let (rec, boolean) = (st.name(vyrn_logic::BOOL_REC), st.name(vyrn_logic::BOOL));
                let (rec, boolean) = (st.cnst(rec, &[level]), st.cnst(boolean, &[]));
                let motive = st.lam(boolean, ty);
                return Ok(st.apps(rec, &[motive, y, x, c]));
            }
            self.func(f)?;
        }
        let u = self
            .env
            .store
            .level_below(level)
            .ok_or("an `if` between proofs")?;
        let choose = self.env.store.cnst(choose, &[u]);
        Ok(self.env.store.apps(choose, &[ty, c, x, y]))
    }

    /// std/logic's function of the kernel name `name`, private to it.
    fn logic_fn(&self, name: &str) -> Res<&'a Function> {
        let own = |f: &&Function| self.linked_name(f) == name;
        let f = self.program.functions.iter().find(own);
        f.ok_or_else(|| format!("the logic needs `{name}`"))
    }

    /// std/logic's `name`, a function of `Bool`s, applied to `args`.
    fn on_bools(&mut self, name: &str, args: &[ExprId]) -> Res<ExprId> {
        let n = self.env.store.name(name);
        if self.env.get(n).is_none() {
            let f = self.logic_fn(name)?;
            self.func(f)?;
        }
        let f = self.env.store.cnst(n, &[]);
        Ok(self.env.store.apps(f, args))
    }

    fn boolean(&mut self) -> ExprId {
        let b = self.env.store.name(vyrn_logic::BOOL);
        self.env.store.cnst(b, &[])
    }

    fn bit(&mut self, b: bool) -> ExprId {
        let n = if b { vyrn_logic::ON } else { vyrn_logic::OFF };
        let n = self.env.store.name(n);
        self.env.store.cnst(n, &[])
    }

    /// `e` as a proposition: a `Bool` value `b` is `b == true`.
    fn prop(&mut self, e: &Expr, scope: &Scope) -> Res<ExprId> {
        let prop = self.env.store.sort(self.env.store.zero());
        // A call or a local has its own type, a `Bool` one included.
        let want = match e {
            Expr::Call { .. } | Expr::Var { .. } => None,
            _ => Some(prop),
        };
        let p = self.expr(e, want, scope)?;
        let t = self.type_of(p)?;
        let boolean = self.env.store.name(vyrn_logic::BOOL);
        if self.env.store.head_const(t).map(|h| h.0) != Some(boolean) {
            return Ok(p);
        }
        Ok(self.is_bool(p, true))
    }

    /// The `Bool` `v` as the proposition that it is `holds`.
    fn is_bool(&mut self, v: ExprId, holds: bool) -> ExprId {
        let eq = self.env.eq();
        let st = &mut self.env.store;
        let zero = st.zero();
        let eq = st.cnst(eq, &[zero]);
        let [ty, b] = [
            vyrn_logic::BOOL,
            if holds {
                vyrn_logic::ON
            } else {
                vyrn_logic::OFF
            },
        ]
        .map(|n| {
            let n = st.name(n);
            st.cnst(n, &[])
        });
        st.apps(eq, &[ty, v, b])
    }

    /// `x.less(y)`, by the `Ord` impl of `x`'s type.
    fn less(&mut self, x: ExprId, y: ExprId, scope: &Scope) -> Res<ExprId> {
        if !self.granted.is_empty() {
            let t = self.type_of(x)?;
            if let Some(f) = self.granted(t, Role::Ord.member(0)) {
                return Ok(self.env.store.apps(f, &[x, y]));
            }
        }
        let key = self.key_of(x)?;
        let less = Role::Ord.member(0);
        let linked = vyrn_frontend::types::impl_method_name(Role::Ord.name(), &key, less);
        if let Some(r) = scope.rec.filter(|r| r.name == linked) {
            return self.ih(r, &[x, y], scope);
        }
        let sig = (self.member_fn(&key, less)?).ok_or_else(|| {
            let ty = self.program.spellings.written(&key);
            format!("no `{}` impl of `{ty}` is in scope", Role::Ord.name())
        })?;
        Ok(self.env.store.apps(sig.c, &[x, y]))
    }

    /// The level `u` of `Sort u`, the type of `ty`.
    fn sort_level(&mut self, ty: ExprId) -> Res<vyrn_logic::LevelId> {
        let mut s = self.s();
        let sort = s.infer(ty).map_err(|e| format!("{e:?}"))?;
        let sort = s.whnf(sort).map_err(|e| format!("{e:?}"))?;
        match self.env.store.node(sort) {
            vyrn_logic::Expr::Sort(l) => Ok(l),
            _ => Err("a type whose type is no sort".into()),
        }
    }

    /// `e` as a term of type `want` where it is known.
    fn expr(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<ExprId> {
        let relation = matches!(
            e,
            Expr::Binary { .. }
                | Expr::Unary {
                    op: ast::UnOp::Not,
                    ..
                }
        );
        let boolean = self.env.store.name(vyrn_logic::BOOL);
        match want {
            Some(w) if relation && self.env.store.head_const(w).map(|h| h.0) == Some(boolean) => {
                self.truth(e, scope)
            }
            _ => self.written(e, want, scope),
        }
    }

    /// `e` as a `Bool`, as a body and a condition read it: `==` is its type's
    /// `eq`, `<` its `less`, and a connective std/logic's function of it.
    fn truth(&mut self, e: &Expr, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Unary {
                op: ast::UnOp::Not,
                expr,
                ..
            } => {
                let b = self.truth(expr, scope)?;
                self.negate(b)
            }
            Expr::Binary { op, lhs, rhs, .. } if connective(*op).is_some() => {
                let (l, r) = (self.truth(lhs, scope)?, self.truth(rhs, scope)?);
                let f = match op {
                    BinOp::And => vyrn_prove::BOTH,
                    BinOp::Or => vyrn_prove::ANY,
                    _ => vyrn_prove::IMPLIES,
                };
                self.on_bools(f, &[l, r])
            }
            Expr::Binary {
                op: op @ (BinOp::Eq | BinOp::NotEq),
                lhs,
                rhs,
                ..
            } => {
                let (l, r) = self.operands(*op, lhs, rhs, None, scope)?;
                let same = self.same(l, r, scope).map_err(|why| {
                    let shown = vyrn_frontend::core::check::spelled(e);
                    format!("`{shown}` has no decision in the logic: {why}")
                })?;
                match op {
                    BinOp::Eq => Ok(same),
                    _ => self.negate(same),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } if order(*op).is_some() => {
                let (l, r) = self.operands(*op, lhs, rhs, None, scope)?;
                let (swap, holds) = order(*op).expect("an operator of the table");
                let (x, y) = if swap { (r, l) } else { (l, r) };
                let less = self.less(x, y, scope)?;
                match holds {
                    true => Ok(less),
                    false => self.negate(less),
                }
            }
            _ => {
                let boolean = self.boolean();
                let v = self.written(e, Some(boolean), scope)?;
                if self.type_of(v)? == boolean {
                    return Ok(v);
                }
                let shown = vyrn_frontend::core::check::spelled(e);
                Err(format!("`{shown}` has no decision in the logic"))
            }
        }
    }

    /// `!b`.
    fn negate(&mut self, b: ExprId) -> Res<ExprId> {
        self.on_bools(vyrn_prove::FLIP, &[b])
    }

    /// `l == r` as a `Bool`: the `eq` of the operands' type, by its model's
    /// where the type is one of numbers.
    fn same(&mut self, l: ExprId, r: ExprId, scope: &Scope) -> Res<ExprId> {
        let (on, off) = (self.bit(true), self.bit(false));
        for (x, y) in [(l, r), (r, l)] {
            if y == on {
                return Ok(x);
            }
            if y == off {
                return self.negate(x);
            }
        }
        let member = Role::Eq.member(0);
        let own = self.type_of(l)?;
        // `a == b` in the body of its own type's `eq` is the recursion.
        if let (Some(rec), Ok(key)) = (scope.rec, self.key_of(l)) {
            let linked = vyrn_frontend::types::impl_method_name(Role::Eq.name(), &key, member);
            if linked == rec.name {
                return self.ih(rec, &[l, r], scope);
            }
        }
        let model = self.s().whnf(own).map_err(|e| format!("{e:?}"))?;
        let f = match self.member_of(model, member) {
            Ok(f) => f,
            Err(_) => self.member_of(own, member)?,
        };
        Ok(self.env.store.apps(f, &[l, r]))
    }

    /// The operands of `lhs op rhs`: a literal takes the other's type.
    fn operands(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<(ExprId, ExprId)> {
        let truth = matches!(op, BinOp::Eq | BinOp::NotEq);
        if matches!(lhs, Expr::Int(..)) {
            let r = self.expr(rhs, want, scope)?;
            let t = self.type_of(r)?;
            return Ok((self.expr(lhs, Some(t), scope)?, r));
        }
        if truth && matches!(rhs, Expr::Bool(..)) {
            // Against a `Bool` literal, the other side is a `Bool`:
            // `(x || y) == true` is what `x || y` answers.
            let b = self.boolean();
            let l = self.expr(lhs, Some(b), scope)?;
            return Ok((l, self.expr(rhs, Some(b), scope)?));
        }
        let relation = truth || order(op).is_some();
        let l = self.expr(lhs, want.filter(|_| !relation), scope)?;
        let t = self.type_of(l)?;
        Ok((l, self.expr(rhs, Some(t), scope)?))
    }

    fn written(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Int(n, _) => {
                let t = want.ok_or("a literal needs a type the context gives")?;
                let lit = self.env.store.nat_lit((*n as u64).into());
                // A type defined as `Int`, as each run-time integer is,
                // takes the literal as `Int`'s natural number.
                let model = self.s().whnf(t).map_err(|e| format!("{e:?}"))?;
                if let Some(f) = self.granted(model, Role::FromNat.member(0)) {
                    return Ok(self.env.store.app(f, lit));
                }
                let own = self.narrowed(t);
                let own = own.and_then(|k| vyrn_frontend::types::numeric_conv_target(&k));
                let fits = match own {
                    Some(Type::Int) => Some((64, true)),
                    Some(Type::IntN { bits, signed }) => Some((bits, signed)),
                    _ => None,
                };
                if let Some((bits, signed)) = fits {
                    let v = vyrn_frontend::checker::literal_value(*n);
                    if let Some(no) = vyrn_frontend::checker::misfit("integer", v, bits, signed) {
                        return Err(no.render());
                    }
                }
                let int = self.env.store.name(vyrn_logic::INT[0]);
                let of = match self.env.store.head_const(model) {
                    Some((h, _)) if h == int => {
                        let of = self.env.store.name(vyrn_logic::INT[1]);
                        self.env.store.cnst(of, &[])
                    }
                    Some((h, _)) => {
                        let key = (self.types.get(&h).cloned())
                            .ok_or("a literal at a type of no literals")?;
                        (self.member_fn(&key, Role::FromNat.member(0))?)
                            .ok_or_else(|| format!("no impl gives `{key}` a literal"))?
                            .c
                    }
                    None => return Err("a literal at no named type".into()),
                };
                Ok(self.env.store.app(of, lit))
            }
            Expr::Bool(b, _) => {
                let b = self
                    .env
                    .store
                    .name(if *b { vyrn_logic::ON } else { vyrn_logic::OFF });
                Ok(self.env.store.cnst(b, &[]))
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch: Some(other),
                ..
            } => {
                let x = self.expr(then_branch, want, scope)?;
                let t = self.type_of(x)?;
                let y = self.expr(other, Some(t), scope)?;
                self.ite(cond, x, y, t, scope)
            }
            Expr::Var { name, .. } => {
                if let Some((_, x)) = scope.locals.iter().rev().find(|(n, _)| n == name) {
                    return Ok(*x);
                }
                self.call(name, &[], want, scope)
            }
            // `Length.none()`: the member the type's impl gives.
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Method,
                ..
            } if self.owner(args, scope).is_some() => {
                let of = self.owner(args, scope).expect("just found");
                self.member_named(of, name, &args[1..], scope)
            }
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Method,
                ..
            } => {
                // A call of the member being elaborated, on a field of its
                // matched parameter, is that field's induction hypothesis.
                if let Some(r) = scope.rec.filter(|r| r.name.ends_with(&format!("${name}"))) {
                    let key = self.receiver_key(&args[0], scope)?;
                    if self.linked_member(&key, name).as_deref() == Some(r.name.as_str()) {
                        let xs = (args.iter())
                            .map(|a| self.expr(a, None, scope))
                            .collect::<Res<Vec<_>>>()?;
                        return self.ih(r, &xs, scope);
                    }
                }
                if !self.granted.is_empty() {
                    let recv = self.expr(&args[0], None, scope)?;
                    let t = self.type_of(recv)?;
                    if let Some(f) = self.granted(t, name) {
                        let mut xs = vec![recv];
                        for a in &args[1..] {
                            xs.push(self.expr(a, Some(t), scope)?);
                        }
                        return Ok(self.env.store.apps(f, &xs));
                    }
                }
                let sig = self.method(name, &args[0], scope)?;
                self.instance(name, sig.c, sig.types, args, want, scope)
            }
            // `T.fromNat(n)`: the member `T`'s bound gives.
            Expr::Call {
                name,
                args,
                form: ast::CallForm::Static(of),
                ..
            } => self.member_named(of, name, args, scope),
            Expr::Call { name, args, .. } => self.call(name, args, want, scope),
            Expr::Binary { op, lhs, rhs, .. } if connective(*op).is_some() => {
                let l = self.prop(lhs, scope)?;
                let r = self.prop(rhs, scope)?;
                Ok(match connective(*op).expect("a connective") {
                    "" => self.env.store.pi(l, r),
                    c => {
                        let c = self.env.store.name(c);
                        let c = self.env.store.cnst(c, &[]);
                        self.env.store.apps(c, &[l, r])
                    }
                })
            }
            Expr::Unary {
                op: ast::UnOp::Not,
                expr,
                ..
            } => {
                // A `Bool` operand is `b == true`, as a condition reads one.
                let p = self.prop(expr, scope)?;
                Ok(self.not(p))
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (l, r) = self.operands(*op, lhs, rhs, want, scope)?;
                match op {
                    BinOp::Eq | BinOp::NotEq => {
                        // `==` compares values, which are the model's.
                        let own = self.type_of(l)?;
                        let t = self.s().whnf(own).map_err(|e| format!("{e:?}"))?;
                        for t in [own, t] {
                            if let Some((n, _)) = self.env.store.head_const(t) {
                                self.lawful(n);
                            }
                        }
                        let level = self.universe(t)?;
                        let eq = self.env.eq();
                        let eq = self.env.store.cnst(eq, &[level]);
                        let eq = self.env.store.apps(eq, &[t, l, r]);
                        Ok(match op {
                            BinOp::Eq => eq,
                            _ => self.not(eq),
                        })
                    }
                    op if order(*op).is_some() => {
                        let (swap, holds) = order(*op).expect("an operator of the table");
                        let (x, y) = if swap { (r, l) } else { (l, r) };
                        let less = self.less(x, y, scope)?;
                        Ok(self.is_bool(less, holds))
                    }
                    op if op_member(*op).is_some() => {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        let t = self.type_of(l)?;
                        if let Some(f) = self.granted(t, member) {
                            return Ok(self.env.store.apps(f, &[l, r]));
                        }
                        // A literal is a term of the model, so the built-in
                        // type is the one either operand or the context has.
                        let of = [Some(t), Some(self.type_of(r)?), want];
                        let of = of.into_iter().flatten().find_map(|t| self.narrowed(t));
                        if let Some(key) = of {
                            let sig = (self.member_fn(&key, member)?).ok_or_else(|| {
                                format!("no `{role}` impl of `{key}` is in scope")
                            })?;
                            return Ok(self.env.store.apps(sig.c, &[l, r]));
                        }
                        let (tn, _) = self
                            .env
                            .store
                            .head_const(t)
                            .ok_or("an operand of a type whose bounds give no such operator")?;
                        let key = self.types.get(&tn).ok_or("an operand of no logic type")?;
                        let linked = vyrn_frontend::types::impl_method_name(role, key, member);
                        let recurses = scope.rec.is_some_and(|r| r.name == linked);
                        if !recurses && self.function(&linked).is_none() {
                            let ty = self.program.spellings.written(key);
                            return Err(format!("no `{role}` impl of `{ty}` is in scope"));
                        }
                        self.apply(&linked, &[l, r], scope)
                    }
                    _ => Err(format!(
                        "the operator {op:?} has no meaning in the logic yet"
                    )),
                }
            }
            Expr::StructLit { name, fields, .. } => {
                let d = self
                    .decls()
                    .find(|d| d.name == *name)
                    .ok_or_else(|| format!("`{name}` names no declared type"))?;
                let Type::Record(fs) = &d.base else {
                    return Err(format!("`{name}` is no record"));
                };
                // A union's case stores no field whose type has one value.
                let case = self.with_variant(name).is_some();
                let stored = |f: &&ast::Field| {
                    !(case && vyrn_frontend::types::one_value(&f.ty, &self.program.type_decls))
                };
                let args = (fs.iter().filter(stored))
                    .map(|f| {
                        let v = fields.iter().find(|(n, _)| *n == f.name);
                        v.map(|(_, e)| e.clone())
                            .ok_or_else(|| format!("`{name}` needs its field `{}`", f.name))
                    })
                    .collect::<Res<Vec<_>>>()?;
                let (head, types) = self.ctor(name)?;
                self.instance(name, head, types, &args, want, scope)
            }
            Expr::Forall { var, ty, body, .. } => {
                let t = self.ty(ty, scope)?;
                let x = self.local(t);
                let mut inner = scope.clone();
                inner.locals.push((var.clone(), x));
                let p = self.prop(body, &inner)?;
                Ok(self.s().bind(true, &[x], p))
            }
            Expr::Lambda {
                params,
                body: ast::LambdaBody::Expr(body),
                ..
            } => {
                let mut t = want.ok_or("a lambda needs a function type the context gives")?;
                let mut inner = scope.clone();
                let mut xs = Vec::new();
                for p in params {
                    let (d, b) = self.pi(t, "a lambda")?;
                    let x = self.local(d);
                    t = self.env.store.instantiate(b, &[x]);
                    inner.locals.push((p.name.clone(), x));
                    xs.push(x);
                }
                let v = self.expr(body, Some(t), &inner)?;
                Ok(self.s().bind(false, &xs, v))
            }
            // The logic has no ownership: a moved value is the value.
            Expr::Consume { place, .. } => self.expr(place, want, scope),
            Expr::Field { expr, field, .. } => {
                let x = self.expr(expr, None, scope)?;
                let t = self.type_of(x)?;
                let (ind, _) = (self.env.store.head_const(t)).ok_or("a field of no named type")?;
                let key = self.types.get(&ind).ok_or("a field of no logic type")?;
                let d =
                    (self.named(key)).ok_or_else(|| format!("`{key}` names no declared type"))?;
                let Type::Record(fs) = &d.base else {
                    return Err(format!("`{key}` has no field `{field}`"));
                };
                let i = (fs.iter().position(|f| f.name == *field))
                    .ok_or_else(|| format!("`{key}` has no field `{field}`"))?;
                Ok(self.env.store.mk(vyrn_logic::Expr::Proj(ind, i as u32, x)))
            }
            _ => Err("this expression has no meaning in the logic yet".into()),
        }
    }

    /// `name(args)`: the induction hypothesis of the recursion being
    /// elaborated, a logic function, or a constructor of a logic type.
    fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<ExprId> {
        if let Some(r) = scope.rec.filter(|r| r.name == name) {
            // A lambda takes its type from the parameter it is passed for.
            let own = |p: &String| scope.locals.iter().rev().find(|(n, _)| n == p);
            let xs = (args.iter().enumerate())
                .map(|(i, a)| {
                    let own = r.params.get(i).and_then(own).map(|p| p.1);
                    let want = match (a, own) {
                        (Expr::Lambda { .. }, Some(x)) => Some(self.type_of(x)?),
                        _ => None,
                    };
                    self.expr(a, want, scope)
                })
                .collect::<Res<Vec<_>>>()?;
            return self.ih(r, &xs, scope);
        }
        // A function a parameter holds, applied to each argument in turn.
        if let Some(&(_, mut f)) = scope.locals.iter().rev().find(|(n, _)| n == name) {
            for a in args {
                let ft = self.type_of(f)?;
                let (d, _) = self.pi(ft, name)?;
                let x = self.expr(a, Some(d), scope)?;
                f = self.env.store.app(f, x);
            }
            return Ok(f);
        }
        let (head, types) = match self.function(name) {
            Some(f) => {
                let sig = self.func(f)?;
                (sig.c, sig.types)
            }
            None => self.ctor(name)?,
        };
        self.instance(name, head, types, args, want, scope)
    }

    /// The function being elaborated applied to `xs`: called on a field
    /// with its fixed parameters unchanged, it is the field's induction
    /// hypothesis applied to the generalized arguments.
    fn ih(&mut self, r: &Rec, xs: &[ExprId], scope: &Scope) -> Res<ExprId> {
        let own = |i: usize| {
            (scope.locals.iter().rev())
                .find(|(n, _)| *n == r.params[i])
                .map(|p| p.1)
        };
        let fixed = xs.len() == r.params.len()
            && (0..xs.len()).all(|i| i == r.on || r.general.contains(&i) || own(i) == Some(xs[i]));
        match (fixed, r.ihs.iter().find(|(x, _)| xs.get(r.on) == Some(x))) {
            (true, Some(&(_, ih))) => {
                let ys: Vec<ExprId> = r.general.iter().map(|&i| xs[i]).collect();
                Ok(self.env.store.apps(ih, &ys))
            }
            _ => Err(format!(
                "`{}` recurses on no field of its matched parameter",
                r.name
            )),
        }
    }

    /// The logic function `name`, which has no type parameter, applied to
    /// `xs`.
    fn apply(&mut self, name: &str, xs: &[ExprId], scope: &Scope) -> Res<ExprId> {
        if let Some(r) = scope.rec.filter(|r| r.name == name) {
            return self.ih(r, xs, scope);
        }
        let f = self
            .function(name)
            .ok_or_else(|| format!("`{name}` names no function"))?;
        match self.func(f)? {
            Sig { c, types: 0 } => Ok(self.env.store.apps(c, xs)),
            _ => Err(format!(
                "`{name}` has type parameters, which an operator does not infer"
            )),
        }
    }

    /// `head` applied to `args`, its first `types` parameters inferred: its
    /// universe parameters and those arguments are metavariables, matched
    /// against each argument's type and then against `want`.
    fn instance(
        &mut self,
        name: &str,
        head: ExprId,
        types: usize,
        args: &[Expr],
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<ExprId> {
        let kernel = |e: vyrn_logic::KernelError| format!("{e:?}");
        let mut m = Metas::default();
        // A proposition whose rules are being read is a local yet.
        let n = self.env.store.head_const(head).map(|h| h.0);
        let own = (n.and_then(|n| self.env.get(n)))
            .map(|c| c.params.to_vec())
            .unwrap_or_default();
        let st = &mut self.env.store;
        let root = st.name("_v");
        let fresh: Vec<Name> = (0..own.len() as u64)
            .map(|i| st.name_num(root, self.fresh + i))
            .collect();
        self.fresh += own.len() as u64;
        let levels: Vec<LevelId> = fresh.iter().map(|u| st.param(*u)).collect();
        fresh.iter().for_each(|u| m.level(*u));
        let head = st.inst_params(head, &own, &levels);
        let mut ty = self.s().infer(head).map_err(kernel)?;
        let mut vars = Vec::new();
        for _ in 0..types {
            let (d, b) = self.pi(ty, name)?;
            let x = self.local(d);
            m.var(x);
            vars.push(x);
            ty = self.env.store.instantiate(b, &[x]);
        }
        // The members its bounds take, filled once the types are known.
        let given = n.and_then(|n| self.dicts.takes.get(&n)).cloned();
        let given = given.unwrap_or_default();
        for _ in &given {
            let (d, b) = self.pi(ty, name)?;
            let x = self.local(d);
            ty = self.env.store.instantiate(b, &[x]);
        }
        // Each argument's domain, a hole standing for each earlier argument:
        // a lambda is elaborated last, once the others fix its types.
        let mut holes = Vec::new();
        let mut doms = Vec::new();
        for _ in args {
            let (d, b) = self.pi(ty, name)?;
            let hole = self.local(d);
            doms.push(d);
            holes.push(hole);
            ty = self.env.store.instantiate(b, &[hole]);
        }
        let lambda = |a: &Expr| matches!(a, Expr::Lambda { .. });
        let order = (0..args.len())
            .filter(|&i| !lambda(&args[i]))
            .chain((0..args.len()).filter(|&i| lambda(&args[i])));
        let mut xs: Vec<Option<ExprId>> = vec![None; args.len()];
        for i in order {
            let filled: Vec<(ExprId, ExprId)> = (holes.iter().zip(&xs))
                .filter_map(|(&h, x)| Some((h, (*x)?)))
                .collect();
            let d = (self.env.store).replace(doms[i], &mut |_, y, _| {
                filled.iter().find(|(h, _)| *h == y).map(|p| p.1)
            });
            let solved = m.solved();
            let known = m.subst(&mut self.env.store, d);
            let want = (solved || lambda(&args[i])).then_some(known);
            let x = self.expr(&args[i], want, scope)?;
            let xt = self.type_of(x)?;
            if !m.matches(&self.env.store, d, xt)
                && !(solved && self.s().is_def_eq(known, xt).map_err(kernel)?)
            {
                return Err(format!("an argument of `{name}` has another type"));
            }
            // A type argument's universe is the one its value's type is in.
            for &v in &vars {
                if let Some(val) = m.get(v) {
                    let (vt, at) = (self.s().local_type(v), self.type_of(val)?);
                    m.matches(&self.env.store, vt, at);
                }
            }
            xs[i] = Some(x);
        }
        let xs: Vec<ExprId> = xs.into_iter().map(|x| x.expect("each argument")).collect();
        let filled: Vec<(ExprId, ExprId)> = holes.iter().copied().zip(xs.iter().copied()).collect();
        ty = (self.env.store).replace(ty, &mut |_, y, _| {
            filled.iter().find(|(h, _)| *h == y).map(|p| p.1)
        });
        if let Some(w) = want {
            m.matches(&self.env.store, ty, w);
        }
        if !m.solved() {
            return Err(format!("the type arguments of `{name}` are not known here"));
        }
        let head = m.subst(&mut self.env.store, head);
        let targs: Vec<ExprId> = vars.iter().filter_map(|v| m.get(*v)).collect();
        let mut out = self.env.store.apps(head, &targs);
        for g in given {
            let m = self.env.store.show_name(g.member);
            let x = self.member_of(targs[g.of], &m)?;
            out = self.env.store.app(out, x);
        }
        Ok(self.env.store.apps(out, &xs))
    }

    /// The declared type a member call's first argument names, where no local
    /// has that name.
    fn owner<'e>(&self, args: &'e [Expr], scope: &Scope) -> Option<&'e str> {
        let Some(Expr::Var { name, .. }) = args.first() else {
            return None;
        };
        let local = scope.locals.iter().any(|(n, _)| n == name);
        (!local && self.decls().any(|d| d.name == *name)).then_some(name)
    }

    /// The member `name`, which takes no receiver, of the type or type
    /// parameter `of`, applied to `args`.
    fn member_named(&mut self, of: &str, name: &str, args: &[Expr], scope: &Scope) -> Res<ExprId> {
        let param = scope.types.iter().rev().find(|(n, _)| n == of).map(|t| t.1);
        let ty = match param {
            Some(t) => t,
            None => self.ty(&Type::Named(of.into()), scope)?,
        };
        let mut f = self.member_of(ty, name)?;
        for a in args {
            let ft = self.type_of(f)?;
            let (d, _) = self.pi(ft, name)?;
            let x = self.expr(a, Some(d), scope)?;
            f = self.env.store.app(f, x);
        }
        Ok(f)
    }

    /// The member `m` of the type `ty`, by its bound or its impl.
    fn member_of(&mut self, ty: ExprId, m: &str) -> Res<ExprId> {
        if let Some(x) = self.granted(ty, m) {
            return Ok(x);
        }
        if ty == self.boolean() && m == Role::Eq.member(0) {
            return self.on_bools(vyrn_prove::AGREE, &[]);
        }
        let key = (self.env.store.head_const(ty)).and_then(|(n, _)| self.types.get(&n).cloned());
        let key = key.ok_or_else(|| format!("a type with no member `{m}`"))?;
        match self.member_fn(&key, m)? {
            Some(Sig { c, types: 0 }) => Ok(c),
            _ => Err(format!("no impl gives `{key}` a member `{m}`")),
        }
    }

    fn not(&mut self, p: ExprId) -> ExprId {
        let not = self.env.store.name(vyrn_logic::NOT);
        let not = self.env.store.cnst(not, &[]);
        self.env.store.app(not, p)
    }

    /// The binder of the function type `ty`: its domain and body.
    fn pi(&mut self, ty: ExprId, name: &str) -> Res<(ExprId, ExprId)> {
        let whnf = self.s().whnf(ty).map_err(|e| format!("{e:?}"))?;
        match self.env.store.node(whnf) {
            vyrn_logic::Expr::Pi(d, b) => Ok((d, b)),
            _ => Err(format!("`{name}` takes fewer arguments")),
        }
    }

    /// The constructor `name`: a variant, or the one of the record `name`, at
    /// its own universe parameters, and how many parameters of its type it takes first.
    fn ctor(&mut self, name: &str) -> Res<(ExprId, usize)> {
        let record = |d: &&ast::TypeDecl| d.name == name && matches!(d.base, Type::Record(_));
        let d = (self.with_variant(name))
            .or_else(|| self.decls().find(record))
            .ok_or_else(|| format!("`{name}` names no logic function or constructor"))?;
        let ind = self.declare(d)?;
        let n = (self.variants(ind)?.into_iter())
            .find(|(_, v)| !declares_cases(d) || v == name)
            .map(|p| p.0)
            .ok_or_else(|| format!("`{name}` is no variant of `{}`", d.name))?;
        let k = self.env.store.show_name(n);
        let (params, kind) = match self.env.get(n) {
            Some(c) => (c.params.to_vec(), &c.kind),
            None => return Err(format!("the logic's export has no constructor `{k}`")),
        };
        let &Kind::Ctor { num_params, .. } = kind else {
            return Err(format!("the logic's export has no constructor `{k}`"));
        };
        let st = &mut self.env.store;
        let levels: Vec<LevelId> = params.iter().map(|u| st.param(*u)).collect();
        Ok((st.cnst(n, &levels), num_params as usize))
    }

    /// The type of `e`, unfolded to one the program names: `UInt8` stays
    /// `UInt8`, whose sum is not the sum of the `Int` it unfolds to.
    fn type_of(&mut self, e: ExprId) -> Res<ExprId> {
        let t = self.s().infer(e).map_err(|e| format!("{e:?}"))?;
        match self.env.store.head_const(t) {
            Some((n, _)) if self.types.contains_key(&n) => Ok(t),
            _ => self.s().whnf(t).map_err(|e| format!("{e:?}")),
        }
    }

    /// The built-in type `t` is, whose values are only some of its model's.
    fn narrowed(&mut self, t: ExprId) -> Option<String> {
        let (n, _) = self.env.store.head_const(t)?;
        let key = self.types.get(&n)?;
        let own = format!("{}.{key}", vyrn_logic::BUILTINS);
        (self.env.store.name(&own) == n).then(|| key.clone())
    }
}

/// The enum `base` with its variants in the order of `t`'s, where both have the
/// same names: a resolved union lists its members by name, its declaration as
/// they are written.
fn ordered<'t>(base: &'t Type, t: &Type) -> Cow<'t, Type> {
    let (Type::Enum(vs), Type::Enum(of)) = (base, t) else {
        return Cow::Borrowed(base);
    };
    if vs.len() != of.len() || vs.iter().zip(of).all(|(v, o)| v.name == o.name) {
        return Cow::Borrowed(base);
    }
    let found = of
        .iter()
        .map(|o| vs.iter().find(|v| v.name == o.name).cloned());
    match found.collect() {
        Some(vs) => Cow::Owned(Type::Enum(vs)),
        None => Cow::Borrowed(base),
    }
}

/// Whether `t` is `pattern` with each of `params` replaced by a type,
/// recording each replacement in `args`.
fn unify(pattern: &Type, t: &Type, params: &[&str], args: &mut [Option<Type>]) -> bool {
    match (pattern, t) {
        (Type::Param(p) | Type::Named(p), _) if params.contains(&p.as_str()) => {
            let i = params
                .iter()
                .position(|q| *q == p.as_str())
                .expect("a parameter");
            match &args[i] {
                Some(a) => a == t,
                None => {
                    args[i] = Some(t.clone());
                    true
                }
            }
        }
        (Type::Enum(xs), Type::Enum(ys)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| {
                    x.name == y.name
                        && x.payload.len() == y.payload.len()
                        && (x.payload.iter().zip(&y.payload))
                            .all(|(a, b)| unify(a, b, params, args))
                })
        }
        (Type::Record(xs), Type::Record(ys)) => {
            xs.len() == ys.len()
                && (xs.iter().zip(ys))
                    .all(|(x, y)| x.name == y.name && unify(&x.ty, &y.ty, params, args))
        }
        (Type::App(h, xs), Type::App(g, ys)) => {
            h == g
                && xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| match (x, y) {
                    (ast::Arg::Type(a), ast::Arg::Type(b)) => unify(a, b, params, args),
                    _ => x == y,
                })
        }
        _ => pattern == t,
    }
}

fn walk<'e>(e: &'e Expr, visit: &mut impl FnMut(&'e Expr)) {
    visit(e);
    match e {
        Expr::Call { args, .. } => args.iter().for_each(|a| walk(a, visit)),
        Expr::Binary { lhs, rhs, .. } => {
            walk(lhs, visit);
            walk(rhs, visit);
        }
        Expr::Unary { expr, .. } => walk(expr, visit),
        Expr::IfExpr {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            walk(cond, visit);
            walk(then_branch, visit);
            else_branch.iter().for_each(|e| walk(e, visit));
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            walk(scrutinee, visit);
            (arms.iter().filter_map(|a| a.body.as_expr())).for_each(|e| walk(e, visit));
        }
        _ => {}
    }
}
