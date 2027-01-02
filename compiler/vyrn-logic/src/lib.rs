//! The logic kernel: checks declarations of Lean 4's type theory.
//!
//! The theory is the one Lean 4's kernel implements: universes `Sort u` with
//! an impredicative `Prop`, dependent functions, `let`, constants with
//! universe parameters, inductive families (mutual and nested) with the
//! recursors the kernel derives, structure projections and structure eta,
//! definitional proof irrelevance, and natural-number
//! literals. The axiom is std/logic's [`EXTENSIONAL`]; `Env::add` refuses any
//! other. Strings, quotients and Lean's axioms are in an [`Env::lean`] alone.
//!
//! # Data model
//!
//! - `Store` (module `expr`) interns every `Name`, `Level` and `Expr`; ids
//!   are indices in insertion order, and equal ids mean equal terms up to
//!   binder names. Bound variables are de Bruijn indices. The checker opens a
//!   binder by instantiating it with a fresh `FVar`, a local of its context
//!   (locally nameless), and closes it with `abstract_fvars`.
//! - `Decl` is what a caller submits. An inductive block carries its types
//!   and constructors only: recursors are derived, never supplied.
//! - `Env` holds the store and every accepted constant (`Const`), in the
//!   order added.
//!
//! # Invariants
//!
//! - A constant in `Env` was checked: its type is a type, its value has its
//!   type, its universe parameters are distinct and the only ones it uses.
//! - A stored type or value is closed: no loose bound variable, no `FVar`.
//! - Nothing is ordered by a hash map: maps only intern and cache.
//!
//! # Entry points
//!
//! `Env::add` checks a declaration and adds it. `export::check` reads Lean's
//! NDJSON export format and adds each declaration it holds. `Env::session`
//! answers types and reductions of open terms to an untrusted client, the
//! tactics of `vyrn-prove`, and adds nothing.
//!
//! # Trusted beyond the rules
//!
//! Nothing by its name alone: Vyrn's operations on literals ([`NAT_OPS`]) are
//! accepted only where their definitions satisfy their equations, which fix
//! the value at every pair of literals, and the axiom only with its statement,
//! over an equality that has the one rule `Equal(a, a)`.
//! An [`Env::lean`] alone trusts, as Lean's kernel does, that `Nat.add` and
//! its siblings compute what their names say.

pub mod export;
mod expr;
pub mod image;
mod inductive;
mod level;
mod tc;

pub use expr::{Expr, ExprId, FxMap, FxSet, Level, LevelId, LevelsId, Mark, Name, NamePart, Store};
pub use num_bigint::BigUint;

use std::fmt;
use tc::Tc;

/// The order in which lazy delta reduction unfolds a definition: the greater
/// height unfolds first, `Opaque` last.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hint {
    Opaque,
    Abbrev,
    Regular(u32),
}

/// A declaration submitted to `Env::add`.
pub enum Decl {
    Axiom {
        name: Name,
        params: Vec<Name>,
        ty: ExprId,
    },
    Def {
        name: Name,
        params: Vec<Name>,
        ty: ExprId,
        value: ExprId,
        hint: Hint,
    },
    Theorem {
        name: Name,
        params: Vec<Name>,
        ty: ExprId,
        value: ExprId,
    },
    /// A definition that never unfolds.
    Opaque {
        name: Name,
        params: Vec<Name>,
        ty: ExprId,
        value: ExprId,
    },
    /// `Quot`, `Quot.mk`, `Quot.lift` and `Quot.ind`; needs `Eq`.
    Quot,
    Inductive(Inductive),
}

/// A block of mutual inductive types sharing universe parameters and the
/// first `num_params` binders of every type.
pub struct Inductive {
    pub params: Vec<Name>,
    pub num_params: u32,
    pub types: Vec<IndType>,
}

pub struct IndType {
    pub name: Name,
    pub ty: ExprId,
    pub ctors: Vec<(Name, ExprId)>,
}

/// An accepted constant.
pub struct Const {
    pub name: Name,
    pub params: Box<[Name]>,
    pub ty: ExprId,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuotKind {
    Type,
    Mk,
    Lift,
    Ind,
}

pub enum Kind {
    Axiom,
    /// `height` orders lazy unfolding; a theorem unfolds with height 0.
    Def {
        value: ExprId,
        height: u32,
    },
    Theorem {
        value: ExprId,
    },
    Opaque {
        value: ExprId,
    },
    Quot(QuotKind),
    Inductive {
        num_params: u32,
        num_indices: u32,
        all: Box<[Name]>,
        ctors: Box<[Name]>,
        is_rec: bool,
    },
    Ctor {
        induct: Name,
        cidx: u32,
        num_params: u32,
        num_fields: u32,
    },
    Rec(Rec),
}

pub struct Rec {
    pub all: Box<[Name]>,
    /// The inductive type of the major premise.
    pub major: Name,
    pub num_params: u32,
    pub num_indices: u32,
    pub num_motives: u32,
    pub num_minors: u32,
    pub rules: Box<[Rule]>,
    /// Whether a major premise reduces as its one field-less constructor
    /// whatever its form (`Eq`).
    pub k: bool,
}

/// `rhs` is closed over the parameters, motives, minor premises and fields.
pub struct Rule {
    pub ctor: Name,
    pub num_fields: u32,
    pub rhs: ExprId,
}

/// Why `Env::add` refused a declaration. Terms are printed with de Bruijn
/// indices (`#0`) and locals (`x3`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum KernelError {
    Unknown(String),
    AlreadyDeclared(String),
    DuplicateLevel(String),
    UnknownLevel(String),
    LevelCount(String),
    /// A stored term has a loose bound variable or a free variable.
    NotClosed(String),
    NotAType(String),
    NotAFunction(String),
    Mismatch {
        expected: String,
        found: String,
    },
    TheoremNotProp(String),
    Axiom(String),
    BadProj(String),
    NotPositive {
        ctor: String,
        arg: u32,
    },
    Universe {
        ctor: String,
        arg: u32,
    },
    Inductive {
        name: String,
        reason: &'static str,
    },
    Quot(&'static str),
    /// A name of [`NAT_OPS`] whose definition is another operation, or a name
    /// the kernel computes on literals given to a type or a constructor.
    Operation(String),
    /// A name of [`NAT`] given to anything but that type.
    Literals(String),
    /// A check that needs more calls inside one another than the kernel allows.
    Deep,
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use KernelError::*;
        match self {
            Unknown(n) => write!(f, "unknown constant `{n}`"),
            AlreadyDeclared(n) => write!(f, "`{n}` is already declared"),
            DuplicateLevel(n) => write!(f, "universe parameter `{n}` is declared twice"),
            UnknownLevel(n) => write!(f, "universe parameter `{n}` is not declared"),
            LevelCount(n) => write!(f, "`{n}` is given the wrong number of universe levels"),
            NotClosed(n) => write!(f, "the type or value of `{n}` has a free or loose variable"),
            NotAType(e) => write!(f, "`{e}` is not a type"),
            NotAFunction(e) => write!(f, "`{e}` is not a function"),
            Mismatch { expected, found } => {
                write!(f, "expected type `{expected}`, found `{found}`")
            }
            TheoremNotProp(n) => write!(f, "the type of theorem `{n}` is not a proposition"),
            Axiom(n) => write!(
                f,
                "`{n}` is not an axiom of the logic, or not with this statement"
            ),
            BadProj(e) => write!(f, "invalid projection `{e}`"),
            NotPositive { ctor, arg } => {
                write!(f, "argument {arg} of `{ctor}` has a non-positive occurrence of the types being declared")
            }
            Universe { ctor, arg } => {
                write!(
                    f,
                    "argument {arg} of `{ctor}` lives in a universe above its inductive type's"
                )
            }
            Inductive { name, reason } => write!(f, "inductive `{name}`: {reason}"),
            Quot(reason) => write!(f, "quotient: {reason}"),
            Literals(n) => write!(
                f,
                "`{n}` is a name of the literals' type, `Zero` and `Succ`"
            ),
            Deep => write!(f, "a check goes too deep"),
            Operation(n) => write!(f, "`{n}` does not satisfy the equations of its operation"),
        }
    }
}

pub type Res<T> = Result<T, KernelError>;

/// std/logic's `Nat`, `Nat.Zero` and `Nat.Succ`: the type of the kernel's
/// literals, declared from its Vyrn source, which an export reads through
/// [`LEAN_LINKS`].
pub const NAT: [&str; 3] = ["std.logic.Nat", "std.logic.Nat.Zero", "std.logic.Nat.Succ"];

/// std/logic's `+`, `*`, `==` and `<` on `Nat` and std/logic/arithmetic's difference of
/// two, an `Int`, which the kernel computes on literals once their definitions
/// satisfy their equations.
pub const NAT_OPS: [&str; 5] = [
    "std.logic.Nat.add",
    "std.logic.Nat.mul",
    "std.logic.Nat.eq",
    "std.logic.Nat.less",
    "std.logic.arithmetic.apart",
];

/// The path the logic names each run-time scalar type under: `Int64` is
/// `std.types.builtins.Int64`, a definition whose value is its model.
pub const BUILTINS: &str = "std.types.builtins";

/// The logic's equality, its one rule, and the lemmas a rewrite applies.
pub const EQ: &str = "std.logic.Equal";
pub const REFL: &str = "std.logic.Equal.refl";
pub const EQ_SYMM: &str = "std.logic.flipped";
pub const EQ_MPR: &str = "std.logic.carried";
pub const NE_SYMM: &str = "std.logic.turned";
pub const CONGR: &str = "std.logic.moved";

/// The connectives.
pub const AND: &str = "std.logic.And";
pub const AND_INTRO: &str = "std.logic.And.intro";
pub const OR: &str = "std.logic.Or";
pub const NOT: &str = "std.logic.not";
pub const TRUE: &str = "std.logic.True";
pub const TRUE_INTRO: &str = "std.logic.True.intro";
pub const FALSE: &str = "std.logic.False";
pub const FALSE_REC: &str = "std.logic.False.rec";

/// std/logic's axiom that two claims which give each other are equal, which
/// `Env::add` takes with that statement and no other.
pub const EXTENSIONAL: &str = "std.logic.extensional";

/// `Bool`, `false` and `true`, and its recursor.
pub const BOOL: &str = "Bool";
pub const OFF: &str = "Bool.false";
pub const ON: &str = "Bool.true";
pub const BOOL_REC: &str = "Bool.rec";

/// std/logic/lawful-equality's `LawfulEq`: an impl of it proves its type's `==` is
/// equality, so the logic decides equality on that type by `==`.
pub const LAWFUL_EQ: &str = "std.logic.lawful-equality.LawfulEq";

/// The two theorems of [`LAWFUL_EQ`]: a value equals itself, and two values
/// `==` calls equal are one.
pub const LAWS: [&str; 2] = ["reflexive", "sound"];

/// std/logic, the module every other of the logic reads.
pub const LOGIC: &str = "std.logic";

/// std/logic/lawful-equality, which gives the logic's types their `==`.
pub const LAWFUL: &str = "std.logic.lawful-equality";

/// std/logic/arithmetic, whose theorems `ring` and `omega` apply.
pub const ARITH: &str = "std.logic.arithmetic";

/// std/logic's `List`, a run-time `String`'s model: its bytes in order.
pub const LIST: &str = "std.logic.List";
pub const NIL: &str = "std.logic.List.Nil";
pub const CONS: &str = "std.logic.List.Cons";

/// std/logic's `append`, which an array's `push` is.
pub const APPEND: &str = "std.logic.append";

/// std/logic's `Int` and its two constructors, which Lean's `Int` links to
/// ([`LEAN_LINKS`]).
pub const INT: [&str; 3] = [
    "std.logic.Int",
    "std.logic.Int.OfNat",
    "std.logic.Int.NegSucc",
];

/// Each name an export of Lean's spells and the std/logic declaration it
/// stands for.
pub const LEAN_LINKS: [(&str, &str); 8] = [
    ("Nat", NAT[0]),
    ("Nat.zero", NAT[1]),
    ("Nat.succ", NAT[2]),
    ("Nat.rec", "std.logic.Nat.rec"),
    ("Int", INT[0]),
    ("Int.ofNat", INT[1]),
    ("Int.negSucc", INT[2]),
    ("Int.rec", "std.logic.Int.rec"),
];

/// The names the kernel's rules refer to.
pub(crate) struct Known {
    pub nat: Name,
    pub nat_zero: Name,
    pub nat_succ: Name,
    /// The constants [`NAT_OPS`] names.
    pub own_ops: [Name; 5],
    /// `Int`'s two constructors.
    pub int: [Name; 2],
    pub bool_true: Name,
    pub bool_false: Name,
    /// [`EQ`], the logic's equality.
    pub equal: Name,
    pub extensional: Name,
    /// Lean's own rules, in an [`Env::lean`] alone.
    pub lean: Option<Box<Lean>>,
}

/// The names Lean's kernel has rules for and the logic does not.
pub(crate) struct Lean {
    /// `Nat.add` through `Nat.pow`, in the order `tc::reduce_nat` reads them.
    pub nat_ops: [Name; 14],
    pub nat_log2: Name,
    pub string: Name,
    pub string_of_list: Name,
    pub char: Name,
    pub char_of_nat: Name,
    pub list_nil: Name,
    pub list_cons: Name,
    /// `Eq`, which `Quot` takes.
    pub eq: Name,
    pub quot: [Name; 4],
    pub axioms: [Name; 3],
    /// The elaborator's annotations on a binder's type, each with how many
    /// arguments it takes.
    pub marks: [(Name, usize); 4],
}

impl Lean {
    fn new(s: &mut Store) -> Lean {
        let ops = [
            "add",
            "sub",
            "mul",
            "div",
            "mod",
            "gcd",
            "beq",
            "ble",
            "land",
            "lor",
            "xor",
            "shiftLeft",
            "shiftRight",
            "pow",
        ];
        Lean {
            nat_ops: ops.map(|o| s.name(&format!("Nat.{o}"))),
            nat_log2: s.name("Nat.log2"),
            string: s.name("String"),
            string_of_list: s.name("String.ofList"),
            char: s.name("Char"),
            char_of_nat: s.name("Char.ofNat"),
            list_nil: s.name("List.nil"),
            list_cons: s.name("List.cons"),
            eq: s.name("Eq"),
            quot: ["Quot", "Quot.mk", "Quot.lift", "Quot.ind"].map(|q| s.name(q)),
            axioms: ["propext", "Quot.sound", "Classical.choice"].map(|a| s.name(a)),
            marks: [
                ("outParam", 1),
                ("semiOutParam", 1),
                ("optParam", 2),
                ("autoParam", 2),
            ]
            .map(|(m, takes)| (s.name(m), takes)),
        }
    }
}

impl Known {
    /// [`NAT`]'s names.
    pub fn literals(&self) -> [Name; 3] {
        [self.nat, self.nat_zero, self.nat_succ]
    }

    /// Whether the kernel reduces `n` applied to literals to its value.
    pub fn computed(&self, n: Name) -> bool {
        self.own_ops.contains(&n)
            || (self.lean.as_ref()).is_some_and(|l| l.nat_ops.contains(&n) || l.nat_log2 == n)
    }
}

/// The accepted constants and the store their terms live in.
pub struct Env {
    pub store: Store,
    index: Vec<u32>,
    consts: Vec<Const>,
    pub(crate) k: Known,
}

impl Default for Env {
    fn default() -> Self {
        let mut s = Store::default();
        let k = Known {
            nat: s.name(NAT[0]),
            nat_zero: s.name(NAT[1]),
            nat_succ: s.name(NAT[2]),
            own_ops: NAT_OPS.map(|o| s.name(o)),
            int: [INT[1], INT[2]].map(|o| s.name(o)),
            bool_true: s.name(ON),
            bool_false: s.name(OFF),
            equal: s.name(EQ),
            extensional: s.name(EXTENSIONAL),
            lean: None,
        };
        Env {
            store: s,
            index: Vec::new(),
            consts: Vec::new(),
            k,
        }
    }
}

impl Env {
    /// An environment that also has the rules Lean's kernel has and the
    /// logic does not: arithmetic on `Nat` literals under Lean's names,
    /// `String` literals, `Quot` and Lean's three axioms. It re-checks what
    /// Lean exports, which is how this kernel is tested; no proof of Vyrn's
    /// is checked in one.
    pub fn lean() -> Env {
        let mut env = Env::default();
        env.k.lean = Some(Box::new(Lean::new(&mut env.store)));
        env
    }

    /// The name of the logic's equality, std/logic's [`EQ`].
    pub fn eq(&self) -> Name {
        self.k.equal
    }

    /// `(p ==> q) ==> (q ==> p) ==> p == q` over two claims, the statement
    /// of [`EXTENSIONAL`].
    fn extensional(&mut self) -> ExprId {
        let equal = self.k.equal;
        let s = &mut self.store;
        let zero = s.zero();
        let prop = s.sort(zero);
        let b: Vec<ExprId> = (0..4).map(|i| s.bvar(i)).collect();
        let equal = s.cnst(equal, &[zero]);
        let same = s.apps(equal, &[prop, b[3], b[2]]);
        let (there, back) = (s.pi(b[1], b[1]), s.pi(b[1], b[3]));
        [back, there, prop, prop]
            .into_iter()
            .fold(same, |to, d| s.pi(d, to))
    }

    /// Whether [`EQ`] is the family of its one rule, `Equal(a, a)`. Over
    /// another family of that name [`EXTENSIONAL`] would state another axiom.
    fn equality_is_least(&mut self) -> bool {
        let Some(c) = self.get(self.k.equal) else {
            return false;
        };
        let (Kind::Inductive { ctors, .. }, [u]) = (&c.kind, &c.params[..]) else {
            return false;
        };
        let (&[refl], u, ty) = (&ctors[..], *u, c.ty) else {
            return false;
        };
        let Some(rule) = self.get(refl) else {
            return false;
        };
        let ([v], rule) = (&rule.params[..], rule.ty) else {
            return false;
        };
        let v = *v;
        let (equal, s) = (self.k.equal, &mut self.store);
        let (u, v, zero) = (s.param(u), s.param(v), s.zero());
        let (of, over) = (s.succ(u), s.succ(v));
        let (prop, of, over) = (s.sort(zero), s.sort(of), s.sort(over));
        let b: Vec<ExprId> = (0..2).map(|i| s.bvar(i)).collect();
        let family = s.pi(b[1], prop);
        let family = s.pi(b[0], family);
        let equal = s.cnst(equal, &[v]);
        let same = s.apps(equal, &[b[1], b[0], b[0]]);
        let same = s.pi(b[0], same);
        ty == s.pi(of, family) && rule == s.pi(over, same)
    }

    pub fn get(&self, n: Name) -> Option<&Const> {
        match self.index.get(n.0 as usize) {
            Some(&i) if i > 0 => Some(&self.consts[i as usize - 1]),
            _ => None,
        }
    }
    /// The hint of a definition whose value is `value`: above every regular
    /// definition it names, as Lean gives one. A comparison then unfolds the
    /// definition built on the other first, and meets the other's operands
    /// before it unfolds that.
    pub fn regular(&self, value: ExprId) -> Hint {
        let mut seen = std::collections::HashSet::new();
        let mut todo = vec![value];
        let mut above = 0;
        while let Some(e) = todo.pop() {
            match self.store.node(e) {
                Expr::Const(n, _) => {
                    if let Some(Kind::Def { height, .. }) = self.get(n).map(|c| &c.kind) {
                        above = above.max(if *height == u32::MAX { 0 } else { *height });
                    }
                }
                Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) if seen.insert(e) => {
                    todo.extend([a, b]);
                }
                Expr::Let(a, b, v) if seen.insert(e) => todo.extend([a, b, v]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        Hint::Regular(above)
    }
    /// Every accepted constant, in the order added.
    pub fn consts(&self) -> &[Const] {
        &self.consts
    }
    pub(crate) fn get_mut(&mut self, n: Name) -> Option<&mut Const> {
        match self.index.get(n.0 as usize) {
            Some(&i) if i > 0 => Some(&mut self.consts[i as usize - 1]),
            _ => None,
        }
    }
    /// Removes and returns the constants added after the first `len`.
    pub(crate) fn truncate_consts(&mut self, len: usize) -> Vec<Const> {
        let gone: Vec<Const> = self.consts.drain(len..).collect();
        for c in &gone {
            self.index[c.name.0 as usize] = 0;
        }
        gone
    }
    /// `e` with the universe parameters of constant `n` replaced by `levels`.
    pub(crate) fn inst_const(&mut self, n: Name, e: ExprId, levels: &[LevelId]) -> ExprId {
        let i = self.index[n.0 as usize] as usize - 1;
        self.store.inst_params(e, &self.consts[i].params, levels)
    }
    pub(crate) fn insert(&mut self, c: Const) {
        let at = c.name.0 as usize;
        if self.index.len() <= at {
            self.index.resize(at + 1, 0);
        }
        self.consts.push(c);
        self.index[at] = self.consts.len() as u32;
    }

    pub(crate) fn fresh(&self, n: Name) -> Res<()> {
        match self.get(n) {
            Some(_) => Err(KernelError::AlreadyDeclared(self.store.show_name(n))),
            None => Ok(()),
        }
    }
    pub(crate) fn distinct(&self, params: &[Name]) -> Res<()> {
        let mut seen = FxSet::default();
        match params.iter().find(|p| !seen.insert(**p)) {
            Some(&p) => Err(KernelError::DuplicateLevel(self.store.show_name(p))),
            None => Ok(()),
        }
    }
    pub(crate) fn closed(&self, n: Name, e: ExprId) -> Res<()> {
        match self.store.bvars(e) > 0 || self.store.has_fvar(e) {
            true => Err(KernelError::NotClosed(self.store.show_name(n))),
            false => Ok(()),
        }
    }

    /// Checks that the closed term `value` has the type `ty`, with no
    /// universe parameters, and adds nothing.
    pub fn check(&mut self, ty: ExprId, value: ExprId) -> Res<()> {
        let anon = Name::ANON;
        self.closed(anon, ty)?;
        self.closed(anon, value)?;
        let mut tc = Tc::new(self, Vec::new());
        tc.check_type(ty)?;
        let found = tc.infer(value, false)?;
        match tc.is_def_eq(found, ty)? {
            true => Ok(()),
            false => Err(tc.mismatch(ty, found)),
        }
    }

    /// The weak head normal form of the closed term `e`.
    pub fn whnf(&mut self, e: ExprId) -> Res<ExprId> {
        Tc::new(self, Vec::new()).whnf(e)
    }

    /// A checker with a local context over this environment.
    pub fn session(&mut self) -> Session<'_> {
        self.session_in(&[])
    }

    /// A checker whose local context starts as `lctx`: `FVar(i)` has type
    /// `lctx[i]`. A client that adds declarations between sessions keeps its
    /// locals so. A session's terms may name any universe parameter: those
    /// of the declaration the client builds, which [`Env::add`] checks, and
    /// those its matching stands in for.
    pub fn session_in(&mut self, lctx: &[ExprId]) -> Session<'_> {
        let mut tc = Tc::new(self, Vec::new());
        tc.params = None;
        tc.lctx = lctx.to_vec();
        Session(tc)
    }

    /// Checks `d` and adds the constants it declares, or adds nothing.
    pub fn add(&mut self, d: Decl) -> Res<()> {
        let (name, params, ty, kind, value) = match d {
            Decl::Quot => return inductive::add_quot(self),
            Decl::Inductive(ind) => return inductive::add(self, ind),
            Decl::Axiom { name, params, ty } => {
                let stated = name == self.k.extensional
                    && ty == self.extensional()
                    && self.equality_is_least();
                let lean = self.k.lean.as_ref();
                if !stated && !lean.is_some_and(|l| l.axioms.contains(&name)) {
                    return Err(KernelError::Axiom(self.store.show_name(name)));
                }
                (name, params, ty, Kind::Axiom, None)
            }
            Decl::Def {
                name,
                params,
                ty,
                value,
                hint,
            } => {
                let height = match hint {
                    Hint::Opaque => 0,
                    Hint::Regular(h) => h.saturating_add(1),
                    Hint::Abbrev => u32::MAX,
                };
                (name, params, ty, Kind::Def { value, height }, Some(value))
            }
            Decl::Theorem {
                name,
                params,
                ty,
                value,
            } => (name, params, ty, Kind::Theorem { value }, Some(value)),
            Decl::Opaque {
                name,
                params,
                ty,
                value,
            } => (name, params, ty, Kind::Opaque { value }, Some(value)),
        };
        self.fresh(name)?;
        if self.k.literals().contains(&name) {
            return Err(KernelError::Literals(self.store.show_name(name)));
        }
        self.distinct(&params)?;
        self.closed(name, ty)?;
        if let Some(v) = value {
            self.closed(name, v)?;
        }
        let mark = self.store.mark();
        let checked = (|| {
            let mut tc = Tc::new(self, params.clone());
            let level = tc.check_type(ty)?;
            if matches!(kind, Kind::Theorem { .. }) && !tc.env.store.level_is_zero(level) {
                return Err(KernelError::TheoremNotProp(tc.env.store.show_name(name)));
            }
            if let Some(v) = value {
                let found = tc.infer(v, false)?;
                if !tc.is_def_eq(found, ty)? {
                    return Err(tc.mismatch(ty, found));
                }
                if let Some(op) = tc.env.k.own_ops.iter().position(|o| *o == name) {
                    if !tc.computes(op, v)? {
                        return Err(KernelError::Operation(tc.env.store.show_name(name)));
                    }
                }
            } else if self.k.own_ops.contains(&name) {
                return Err(KernelError::Operation(self.store.show_name(name)));
            }
            Ok(())
        })();
        self.store.release(mark);
        checked?;
        self.insert(Const {
            name,
            params: params.into(),
            ty,
            kind,
        });
        Ok(())
    }
}

/// A checker with a growing local context, for a client that builds terms
/// and asks about them. Its answers cache on term ids, so a client must not
/// release a store mark while the session lives.
pub struct Session<'a>(Tc<'a>);

impl Session<'_> {
    pub fn env(&self) -> &Env {
        self.0.env
    }
    pub fn store(&mut self) -> &mut Store {
        &mut self.0.env.store
    }
    /// A fresh local of type `ty`.
    pub fn local(&mut self, ty: ExprId) -> ExprId {
        self.0.local(ty)
    }
    /// The type of the local `f`.
    ///
    /// # Panics
    ///
    /// If `f` is no local of this session.
    pub fn local_type(&self, f: ExprId) -> ExprId {
        self.0.local_type(f)
    }
    /// The latest local of type `ty`, where the session has one.
    pub fn local_of_type(&mut self, ty: ExprId) -> Option<ExprId> {
        let i = (self.0.lctx.iter()).rposition(|t| *t == ty)?;
        Some(self.0.env.store.mk(Expr::FVar(i as u32)))
    }
    /// `forall fvars, body`, or `fun` where `pi` is false.
    pub fn bind(&mut self, pi: bool, fvars: &[ExprId], body: ExprId) -> ExprId {
        self.0.bind(pi, fvars, body)
    }
    /// The type of `e`, checking every application in it.
    pub fn infer(&mut self, e: ExprId) -> Res<ExprId> {
        self.0.infer(e, false)
    }
    pub fn whnf(&mut self, e: ExprId) -> Res<ExprId> {
        self.0.whnf(e)
    }
    /// The weak head normal form of `e` without unfolding a definition.
    pub fn whnf_core(&mut self, e: ExprId) -> Res<ExprId> {
        self.0.whnf_core(e, false)
    }
    pub fn is_def_eq(&mut self, a: ExprId, b: ExprId) -> Res<bool> {
        self.0.is_def_eq(a, b)
    }
}
