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
use vyrn_frontend::checker::{Fence, Recorded};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::movecheck;
use vyrn_frontend::prelude::Role;
use vyrn_frontend::rules::{Hole, Rule};
use vyrn_frontend::symbols::{After, ShownGoal, TacticGoals, TheoremNote, TheoremState};
use vyrn_logic::{image, Decl, Env, ExprId, Hint, Kind, Level, LevelId, Name, Session};
use vyrn_prove::{Metas, Open, Seen};

mod exprs;
mod functions;
mod goals;
mod laws;
mod members;
mod shown;
mod types;

use shown::*;

/// What the tactics read, as the image of it the kernel checked: [`PROOFS`]
/// with each theorem by its statement alone, less the lemmas only std/logic/arithmetic's
/// own proofs cite. Loaded only for a program with a theorem.
static PROVE: &[u8] = include_bytes!("../../vyrn-logic/logic/prove.image");

/// std/logic/arithmetic with what it reads, proved from their Vyrn source:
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
///
/// `record` is the checker's of `program`: what it says each function calls decides
/// whether the function answers by its arguments alone.
pub fn check(
    program: &Program,
    record: &Recorded,
    traced: bool,
) -> (Vec<Diagnostic>, Vec<TacticGoals>) {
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
        let e = e.get_or_insert_with(|| Elab::proving(program, &decls, record));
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
                let e = e.get_or_insert_with(|| Elab::proving(program, &decls, record));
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

/// Whether the logic kernel accepts the proof of each of `ts`, theorems of imported
/// modules, which [`check`] proves only where a theorem of the root cites one.
pub(crate) fn proves(program: &Program, record: &Recorded, ts: &[&ast::Theorem]) -> Vec<bool> {
    let decls = summed(program);
    let mut e = Elab::proving(program, &decls, record);
    (ts.iter())
        .map(|t| e.judge(t, false, &mut Vec::new()).is_none())
        .collect()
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
/// the module `path` (`std.logic.map-model`): each declaration's kernel name is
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
    /// The declarations being declared, outermost first.
    declaring: Vec<*const ast::TypeDecl>,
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
    /// What tells whether an opaque function answers by its arguments alone; `None`
    /// where the theorems are proved already.
    fence: Option<Fence<'a>>,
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

/// What runs after a block of statements.
enum Next<'n> {
    /// Nothing: the function ends, which only a `return` does.
    End,
    /// The statements after it in the block around it, which binds the first
    /// `within` names, then what follows that block.
    Then {
        stmts: &'n [Stmt],
        within: usize,
        next: &'n Next<'n>,
    },
    /// The turns after this one of a loop whose body it is: `ih` at the
    /// values of the names at `state`. `out` is what follows the loop.
    Turn {
        ih: ExprId,
        state: &'n [usize],
        out: &'n Next<'n>,
    },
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
    /// Where the local `name` stands, which a statement writes.
    fn place(&self, name: &str) -> Res<usize> {
        (self.locals.iter().rposition(|(n, _)| n == name))
            .ok_or_else(|| format!("`{name}` is no local, and the logic writes no other name"))
    }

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
    /// An elaboration that proves `program`'s theorems.
    fn proving(
        program: &'a Program,
        decls: &'a [Cow<'a, ast::TypeDecl>],
        record: &'a Recorded,
    ) -> Elab<'a> {
        let mut e = Elab::new(program, decls, PROVE);
        e.fence = Some(Fence::of_answers(program, record));
        e
    }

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
            declaring: Vec::new(),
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
            fence: None,
            root,
            std,
            root_name: None,
            founded: false,
            lctx: Vec::new(),
            fresh: 0,
            open: Vec::new(),
        }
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
}

/// Each name a statement of `stmts` or of a block in it writes.
fn written(stmts: &[Stmt], on: &mut impl FnMut(&str)) {
    for s in stmts {
        match s {
            Stmt::Assign { name, .. } => on(name),
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                written(&then_block.stmts, on);
                else_block.iter().for_each(|b| written(&b.stmts, on));
            }
            Stmt::ForIn { body, .. } => written(&body.stmts, on),
            Stmt::Expr(Expr::Match { arms, .. }, _) => {
                for a in arms {
                    if let ast::ArmBody::Block(b) = &a.body {
                        written(&b.stmts, on);
                    }
                }
            }
            _ => {}
        }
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
