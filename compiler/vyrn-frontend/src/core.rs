//! The core's data: the names, places, values, rows and bodies every pass
//! between the checker and an emitter reads. The passes that build, judge
//! and emit them live in `vyrn-lower` and `vyrn-codegen`.

use crate::ast::{BinOp, Capability, FnId, NodeId, NodeMap, NodeSet, Type, UnOp};
use crate::own::{DropKind, EdgeRow, Exit, Linear};
use crate::rules::Rule;

pub mod check;

/// A name in a body: an index into [`Body::names`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(pub u32);

impl Name {
    /// The name's slot in [`Body::names`] and in every table sized by it.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Prints the bare index, so a `{:?}` dump of the core shows a name as a number.
impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

#[derive(Debug, Clone)]
pub struct NameInfo {
    /// The source spelling, or `@tN` for a temporary the naming pass minted.
    pub source: String,
    /// How many names in scope where this one is bound have its spelling. With
    /// it, the spelling says which binding a row is of, in every build of the
    /// body.
    pub hides: u32,
    pub ty: Type,
    /// Whether a held value of this name owes a release at an exit: its type
    /// owns heap or carries a must-use obligation, and the name is not a
    /// borrow. This differs from ownership: a value with no heap has no
    /// release and is still owned (`kernel::Kernel::releases`, `owned`).
    pub releases: bool,
    pub heap: bool,
    /// Whether the name is a borrow: its type owns heap,
    /// the body does not own it, and it is not static data. The kernel keeps
    /// what a borrow bound to a place reads, and refuses a take of it.
    pub borrow: bool,
    /// The borrow a `read` or `modify` parameter, or a second name for one,
    /// makes, in the checker's words (`movecheck::Borrow::what`). A borrow
    /// bound by a place read carries none: the kernel's alias table words it
    /// from the place. The kernel needs this to refuse a take of a parameter.
    pub borrow_kind: Option<BorrowKind>,
    /// For a parameter with an `effects` clause, and a lambda's capture of one: the
    /// most a call through it does.
    pub most: Option<crate::effects::Effects>,
    pub line: usize,
    /// Where the reader spelled the binder of a `let` or a parameter, or
    /// where a must-use temporary's expression starts; `None` for any other
    /// name. An obligation row names it.
    pub binder: Option<Spelled>,
    /// The 1-based column where the expression a `let` or a statement binds
    /// this name to starts, where a removal's refusal sits; 0 for any other
    /// name.
    pub value_col: usize,
    /// Where the expression the name is bound to stands; [`Span::NONE`] where no source
    /// expression spells it. A cost row of the binding points at it.
    pub value_span: Span,
    /// The statement the name was made under, [`NodeId::NONE`] outside one.
    /// With the name, it keys [`Body::ends`].
    pub stmt: NodeId,
    /// The node the plan keys this binding by (a `Stmt::Let`, a parameter).
    /// `None` for a temporary this pass minted.
    pub binding: Option<NodeId>,
    /// For the unnamed receiver of a field read (`parse(q).sels`): the
    /// `Expr::Field` node that keys the plan's receiver-free row. The placer
    /// frees the receiver right after the read, minus the field it took.
    pub receiver: Option<NodeId>,
    /// For the unnamed receiver of a heap field or element read the consumer
    /// borrows (`f(x).rhs.startsWith("{")`): the producing node, which keys
    /// the argument-temporary drop. Set only where the consumer is a call or
    /// an operator, the two sites the compiled backends drain temporaries at.
    pub producer: Option<NodeId>,
    /// For a call-argument temporary the caller releases after the call: the
    /// argument's node, the key of the plan's `arg_drops` row. The release is
    /// the `St::Drop` the binding after the call queues.
    pub arg_drop: Option<NodeId>,
    /// What the value was read out of, where the binding is a read of a place
    /// or of a name.
    pub read_from: ReadFrom,
    /// The holes the plan's release walk skips for this binding, spelled
    /// `.f.g`. A `Drop` of the name walks around exactly these; a placed row
    /// may carry its own.
    pub holes: Vec<String>,
    /// For a payload binder read out of its scrutinee ([`Arm::reads`]): what a
    /// `consume` handed the binder leaves in the scrutinee.
    pub payload: Option<Payload>,
    /// The `match` that lent this payload binder, and its scrutinee.
    pub lent: Option<(NodeId, Name)>,
    /// For a receiver ([`NameInfo::receiver`]): whether a callee allocated
    /// the block. A callee's block is malloc-side whatever `region` is open
    /// at the call site, so its free stands there; the `@`-spelled producers
    /// (`@concat`, `@str`, `@copy`) use the arena and stay region-gated.
    pub receiver_malloc: bool,
    /// A String accumulator `vyrn_lower::append::append_candidates` admits:
    /// `s = s + e` on it is one `@strAppend` row ([`crate::prelude::Spec::Rebuilds`]). A read
    /// of a module-state accumulator
    /// (`vyrn_lower::append::global_append_candidates`) is that row's receiver
    /// for `g = g + e`.
    pub grows: bool,
    /// For a temporary holding a place read: the path the reader wrote
    /// (`p.name`, `xs[i]`), which a refusal about the temporary quotes. `None`
    /// for a name the program spells, whose `source` is the reader's.
    pub path: Option<String>,
    /// The temporary a loop that takes its container binds it to: `for x in
    /// consume xs`, or a `for` over a stream, which closes it. The core keeps
    /// no statement kinds, so the refusal's wording of that loop and the
    /// kernel's reading of its release as a disposal ride on the name.
    pub for_consume: bool,
    /// For the variable of a `for` that owns each element, and a binder of a
    /// `match consume` arm: it owns the part its container hands it, so a
    /// must-use one owes a disposal on every path of the body or the arm.
    pub owns_part: bool,
    /// For the temporary that releases an element no turn reached when a
    /// `break` or a `return` leaves `for v in consume xs`: `xs` as the reader
    /// wrote it. Its [`NameInfo::path`] is `v`, so a refusal of a must-use one
    /// names the loop, not the temporary.
    pub unreached: Option<String>,
    /// For a name a record literal binds: where each part goes (`R.s`), one
    /// per field in order.
    /// `Rhs::Make` carries no names. Empty for an array, a map and a variant.
    pub fields: Vec<String>,
    /// For the variable of a `for` over a container the loop does not own:
    /// the container's root, which the way out names. This is not a
    /// [`BorrowKind`] on purpose: a kind refuses every take, which refuses
    /// `std/vyx.vyrn`'s `for s in kids`; this only words a refusal the alias
    /// table already found.
    pub loop_var: Option<String>,
    /// The loop that walks this borrow, if one does. A `modify` argument over
    /// the container ends it whatever the container holds (`vyrn_lower::kernel`).
    pub walked: Option<Walk>,
    /// The `impl MustUse` row that makes the type linear, its own or a held
    /// type's, or `None`. Its disposing builtin (`close`, `@join`,
    /// `boxStream`) takes no move, so a use after it is worded as a `consume`
    /// parameter's, not as a move into a sink.
    pub linear: Option<crate::own::Linear>,
    /// Whether a `let` the reader wrote bound this name, which makes it a
    /// binding the memory report is about.
    pub bound_by_let: bool,
    /// The type the `let` that binds this name declares, as written: before an
    /// instance's substitution. `None` where it is [`NameInfo::ty`], the
    /// value's type, for an unannotated `let` and for every other name.
    pub annotation: Option<Type>,
    /// Whether this name holds a copy the core made where the reader wrote
    /// none (`vyrn_lower::core::Builder::copy_rhs`).
    pub implicit_copy: bool,
    /// Whether the reader may store into the name: a `let mut` or a `modify`
    /// parameter (`vyrn_lower::typed::stores`).
    pub mutable: bool,
    /// For a name a lambda literal binds: the captures the closure reads as
    /// values, where the closure may outlive its call. `None`
    /// where it may not, and for a name no lambda binds.
    ///
    /// A lambda at an argument whose parameter only borrows it
    /// (`map(xs, x -> ..)`) cannot outlive the call and captures freely. A
    /// capture the body only calls is not a held value: it names a function
    /// (`examples/capturefn.vyrn`, `std/stream.vyrn`).
    pub closure_reads: Option<Vec<Name>>,
    /// Why the frame does not own the value this name binds, as
    /// `vyrn_lower::core::Builder::owned_binding` decides it. `None` for an owned name and
    /// every temporary. Only the memory report reads it, so the report and
    /// the ownership rule are one statement.
    pub not_owned: Option<NotOwned>,
    /// The declared `release` bodies a release of this name may call
    /// ([`crate::declared::Owned::declared_releases`]). The effect
    /// judgment joins them for every name the frame does not borrow, since a
    /// row the placer has yet to write may release it; the kernel reads them
    /// where a row releases the name (`vyrn_lower::core::runs`).
    pub runs: Vec<String>,
    /// The functions a copy of this name's value runs
    /// ([`crate::declared::Owned::declared_copies`]). The rows that copy one
    /// are `vyrn_lower::core::copied`'s.
    pub copies: Vec<String>,
}

impl NameInfo {
    /// A name of `ty` bound on `line` that owns nothing and of which nothing
    /// else is known.
    pub fn plain(source: String, ty: Type, line: usize) -> NameInfo {
        NameInfo {
            source,
            ty,
            line,
            releases: false,
            heap: false,
            borrow: false,
            linear: None,
            runs: Vec::new(),
            copies: Vec::new(),
            hides: 0,
            borrow_kind: None,
            most: None,
            binder: None,
            value_col: 0,
            value_span: Span::NONE,
            stmt: NodeId::NONE,
            binding: None,
            receiver: None,
            producer: None,
            arg_drop: None,
            read_from: ReadFrom::Unstated,
            holes: Vec::new(),
            payload: None,
            lent: None,
            receiver_malloc: false,
            grows: false,
            path: None,
            for_consume: false,
            owns_part: false,
            unreached: None,
            fields: Vec::new(),
            loop_var: None,
            walked: None,
            bound_by_let: false,
            annotation: None,
            implicit_copy: false,
            mutable: false,
            closure_reads: None,
            not_owned: None,
        }
    }

    /// Whether this name is a `modify` parameter itself: the caller keeps its
    /// slot, and a store into it replaces the value the caller sees.
    pub fn is_modify_param(&self) -> bool {
        matches!(&self.borrow_kind,
            Some(BorrowKind::Param { cap: "modify", of, .. }) if *of == self.source)
    }

    /// Whether a `.copy()` of this name's value exists ([`crate::own::Linear::copies`]).
    pub fn copies(&self) -> bool {
        self.linear.as_ref().is_none_or(|l| l.copies)
    }

    /// Whether the naming pass minted this name for a temporary (`@tN`).
    pub fn is_temp(&self) -> bool {
        self.source.starts_with("@t")
    }
}

/// A loop that reads its container through a borrow ([`NameInfo::walked`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    /// A `for` reads its container through the borrow from head to end.
    For,
    /// A `while` reads the header of a container it indexes and never
    /// rebuilds (`vyrn_lower::core::Builder::hoist_headers`). An element store moves no
    /// header, so it ends no such borrow.
    While,
}

/// Why a `let` binds a value the frame does not own, in the order
/// `vyrn_lower::core::Builder::owned_binding` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOwned {
    /// The type releases nothing. `heap` separates "nothing to reclaim" from
    /// "no release rule yet".
    NoRelease { heap: bool },
    /// The type carries a must-use obligation, and the construct that
    /// discharges it reclaims the value.
    MustUse(Linear),
    /// A literal in the module's data segment.
    Static,
    /// Somebody else owns the storage; the words are
    /// `movecheck::Borrow::what`'s.
    Borrow(String),
}

/// What a name's value was read out of ([`NameInfo::read_from`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadFrom {
    /// No binding says: a parameter, a binder, or a value a call or a join
    /// handed over.
    #[default]
    Unstated,
    /// Module state.
    Module,
    Name(Name),
}

/// A borrow the surface named, rather than one the kernel reads out of a
/// place (`movecheck::Borrow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BorrowKind {
    /// A `read` or `modify` parameter, or a second name for one: the
    /// capability, and the parameter's own spelling. `lambda` marks a
    /// lambda's parameter, which is always `read` and has no spelling for
    /// another capability.
    Param {
        cap: &'static str,
        of: String,
        lambda: bool,
    },
    /// A name of the enclosing frame that a lambda frame reads.
    /// The closure observes it; the frame that made it still owns it.
    Capture,
    /// The variable of a `for` over a container the loop does not own. `of`
    /// is the container's root, which the way out names
    /// (`movecheck::Borrow::Element`).
    LoopVar { of: String },
    /// A payload binder of a non-consuming `match` whose scrutinee reads a
    /// place (`movecheck::Borrow::Projection`). The alias beside it names the
    /// place; this lets a refusal quote the binder instead.
    Place,
}

impl BorrowKind {
    /// What this borrow is, in words, for a refusal about the name `at`, as
    /// `movecheck::Borrow::what` words it.
    pub fn what(&self, at: &str) -> String {
        // A path under the parameter (`h.meta[0]`) is the parameter; a name
        // bound to one (`let t = r.s`) is a second name. Compare roots, as
        // `movecheck::Borrow::what` does.
        let at = crate::ast::root_of(at);
        match self {
            BorrowKind::Param { cap, of, .. } if at == of => format!("a `{cap}` parameter"),
            BorrowKind::Param { cap, of, .. } => {
                format!("a second name for the `{cap}` parameter `{of}`")
            }
            BorrowKind::Capture => "a captured binding".to_string(),
            BorrowKind::LoopVar { .. } => "a loop variable".to_string(),
            BorrowKind::Place => "read out of a place that owns it".to_string(),
        }
    }

    /// The named ways out. `path` is what was read out of the binding, and
    /// `copies` says whether its value has a `.copy()` to offer. A capture
    /// has none: the checker answers that shape at the capture.
    pub fn fixes(&self, path: &str, copies: bool) -> Vec<Rule> {
        use crate::rules::rule;
        let copy = || copies.then(|| rule!(CopyBoth, path));
        let fixes = match self {
            // A `fn` type reads every argument, so the function that takes
            // ownership must be a named one, called directly.
            BorrowKind::Param {
                of, lambda: true, ..
            } => {
                vec![copy(), Some(rule!(ConsumeNamedFn, of))]
            }
            BorrowKind::Param { of, .. } => vec![Some(rule!(ConsumeParam, of)), copy()],
            BorrowKind::Capture => Vec::new(),
            // `for .. in consume` helps only when the whole element is handed
            // on; a field of one is a partial move, so a path gets the copy.
            BorrowKind::LoopVar { of } if crate::ast::root_of(path) == path => {
                vec![Some(rule!(ForInConsume, path, of)), copy()]
            }
            BorrowKind::LoopVar { .. } | BorrowKind::Place => vec![copy()],
        };
        fixes.into_iter().flatten().collect()
    }
}

/// The AST node the ownership plan keys a statement's row by, so a reader
/// holding the node can look the row up. Not a source position.
///
/// Carried by [`St::Store`], a [`St::Drop`] of a discarded result, of a
/// reader's `drop`, or owed by a join edge ([`Site::Edge`]), [`St::Row`],
/// [`St::If`], [`St::Block`], [`St::Break`], [`St::Continue`], [`St::Return`]
/// and [`Arm`]. An argument temporary's key rides on the name
/// ([`NameInfo::arg_drop`]). Every other statement states [`Site::None`], and
/// a reader falls back to the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Site {
    #[default]
    None,
    Node(NodeId),
    /// The join whose edge owes this release, and the edge: 0/1 for an
    /// `if`'s then/else, the arm's source index for a `match`.
    Edge(NodeId, u32),
}

impl Site {
    /// The node of a [`Site::Node`], [`NodeId::NONE`] for any other site.
    pub fn node(self) -> NodeId {
        match self {
            Site::Node(n) => n,
            _ => NodeId::NONE,
        }
    }
}

/// The value of a literal. The width is not here: an integer literal's type
/// is its destination's, which `vyrn_lower::NodeTypes::types` states.
#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    Int(i64),
    /// A byte literal `'c'`.
    Byte(u8),
    Float(f64),
    Bool(bool),
    /// A string literal, decoded. Where the bytes land is the emitter's
    /// question; the two compiled backends answer it differently.
    Str(String),
    /// A constant of an open instance, `N / 8`, which a clause states over its
    /// function's const parameters. [`Lit::closed`] of an instance is an
    /// [`Lit::Int`], so no emitted body holds one.
    Const(crate::ast::Norm),
    /// Not a value a reader wrote, and nothing an emitter loads.
    Opaque(Opaque),
}

impl Lit {
    /// The literal with the constants of `subst` in place of its parameters.
    pub fn closed(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        let Lit::Const(n) = self else { return };
        let of = |p: &str| subst.get(p).and_then(|b| b.norm().cloned());
        let n = n.substitute(&of);
        *self = match n.constant().and_then(|n| i64::try_from(n).ok()) {
            Some(n) => Lit::Int(n),
            None => Lit::Const(n),
        };
    }
}

/// What a row stands on where it names no value; one producer per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opaque {
    /// A function's name used as a value, or a type's name as an argument
    /// (`fromJson(Bag, src)`). A `fn`-typed argument is monomorphized and no
    /// value stands there; a stored fn value is the tag the
    /// defunctionalizer chose, which the emitter holds.
    Static,
    /// The result of a call that traps (`panic`). Only a row after the
    /// `St::Trap` reads it, and no finished body holds one (`vyrn_lower::core::cut`).
    Trapped,
    /// The `Unit` a `?` binds nothing for: the success its ok arm stores, or
    /// the failure its failing arm returns.
    Unbound,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Name(Name),
    /// A literal: nothing to own. A string literal is static data
    /// ([`NotOwned::Static`]).
    Lit(Lit),
}

/// One argument of a call: a value, or the place a `modify` parameter
/// writes.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Val(Val),
    Place(Place),
}

impl Arg {
    /// The name the argument reads or writes through; `None` for a literal
    /// and for module state.
    pub fn root(&self) -> Option<Name> {
        match self {
            Arg::Val(Val::Name(n)) => Some(*n),
            Arg::Val(Val::Lit(_)) => None,
            Arg::Place(p) => p.root(),
        }
    }

    pub fn val(&self) -> Option<&Val> {
        match self {
            Arg::Val(v) => Some(v),
            Arg::Place(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Name(Name),
    Global(String),
    Field(Box<Place>, String),
    Elem(Box<Place>, Val),
    /// A map's entry at a key. A store into it takes the key: the map keeps
    /// it, or releases the surplus one when an equal key is there.
    /// A read borrows the key.
    Key(Box<Place>, Val),
}

/// A right-hand side: what produced the value a `let` binds or a store puts
/// away.
///
/// `Call::ret` and `Prim`'s last field are the producer type: the checker's
/// type for the value before any coercion the destination asks for
/// (`vyrn_lower::NodeTypes::produced`). The typed judgment
/// (`typed.rs`) reads it; without it `a + b` and `UInt8(n)` read alike.
#[derive(Debug, Clone)]
pub enum Rhs {
    /// The value of a name: a move when the name is owned, a copy otherwise.
    Val(Val),
    /// A read of a place that yields a value the kernel does not own: a scalar
    /// field, an element of a heapless type, a borrowed payload.
    Read(Place),
    /// A move out of a sub-place (`consume x.f`; the receiver a
    /// rebuilding builtin hands back). The base keeps a hole: a later release
    /// of the base walks the rest, and a later read of the hole is refused.
    Take(Place),
    Call {
        callee: String,
        args: Vec<(Arg, Capability)>,
        /// Argument 0 is the receiver of a rebuilding builtin passed by name
        /// (`out.push(v)`): the store after the call puts the buffer back, so
        /// the take changes no owner. Only the kernel reads it
        /// (`vyrn_lower::kernel::Kernel::take_arg`). Which builtins rebuild is
        /// [`crate::prelude::rebuilds`].
        write_back: bool,
        kind: Callee,
        /// The producer type, with the call's type arguments substituted.
        /// `None` for a call the checker did not type.
        ret: Option<Type>,
        /// A generic callee's type arguments as the checker solved them here,
        /// by parameter name in the callee's order (`vyrn_lower::NodeTypes::solved`).
        /// Empty for a non-generic callee or an unsolved call.
        solved: Vec<(String, crate::ast::Bound)>,
        /// For a callee with `fn`-typed parameters: the target each
        /// is bound to, in the callee's order. An argument no [`Target`] names
        /// stays in `args`.
        targets: Vec<Target>,
        /// The source marked the call `await`: its cancellation edge. The effect judgment refuses a mark on a call that
        /// does not wait and a waiting call without one.
        awaits: Option<Box<Await>>,
    },
    /// Arithmetic, comparison, interpolation, conversion: reads its operands.
    /// The last field is the producer type: the operator's own result.
    Prim(Op, Vec<Val>, Option<Type>),
    /// A record, array, map or variant literal: takes its parts.
    Make(Ctor, Vec<Val>),
}

/// What an awaited call waits on. Its cancellation edge: a cancelled wait
/// runs `rows`, the releases the placer put there, and then the frame exits
/// with no value, as a `return` does ([`crate::own::Exit::Cancel`]). The edge
/// leaves after the call took its arguments and before the row binds its
/// result, so no row on it names the result.
#[derive(Debug, Clone)]
pub struct Await {
    pub rows: Vec<St>,
    /// The `await`'s call, the plan's key for the edge's releases.
    pub site: NodeId,
    pub line: usize,
    /// Whether the call is of a bound's member, so the type decides whether it
    /// waits ([`crate::effects::Mark::AwaitBound`]).
    pub bound: bool,
}

/// A `fn` parameter position that reads its argument. A pass-through
/// forwards the caller's value as a borrow, so one at a `consume` position
/// would release that value in the callee and again in the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtRead(());

impl AtRead {
    /// `None` at a `consume` position.
    pub fn of(cap: Capability) -> Option<AtRead> {
        (cap != Capability::Consume).then_some(AtRead(()))
    }
}

/// What a `fn`-typed parameter of a specialization calls: one
/// instance per target, and a call through the parameter is a direct call
/// (`vyrn_lower::core::specialize`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A function the program declares, called with no captures.
    Fn(String),
    /// The target this body's own `fn`-typed parameter is bound to: a
    /// pass-through, which `vyrn_lower::core::specialize` replaces by the instance's target.
    /// Only a `read` position passes one through ([`AtRead`]).
    Param(Name, AtRead),
    /// A lambda lifted under this key (`vyrn_lower::core::lambda_spelling`), called with its
    /// captures first. Each capture is the instance parameter that carries
    /// it, by name and type, in forwarding order. The type is the callee's
    /// `fn` parameter under the call's solved instance; it may name a type
    /// parameter where the call solved none. Last, each captured function an
    /// instance knows, by the capture's name: its frame is specialized over
    /// them, and their own captures stand among the lambda's.
    Lambda(String, Vec<(String, Type)>, Type, Vec<(String, Target)>),
    /// A stored value, taken as the named parameter: a call
    /// through it stays a call through the value. A call site passes the
    /// value after its own arguments, as a lambda's captures.
    Value(String),
}

impl Target {
    /// The lambda a [`Callee::Bound`] row calls: the row's `targets` hold it, and no
    /// function the callee takes.
    pub fn called<'t>(callee: &str, targets: &'t [Target]) -> Option<&'t Target> {
        match targets {
            [t @ Target::Lambda(key, ..)] if key == callee => Some(t),
            _ => None,
        }
    }
}

/// Who a [`Rhs::Call`]'s name resolves to, one case per branch of
/// `vyrn_lower::core::Builder::call`. The kernel asks [`Callee::declared`] and
/// [`Callee::ctor`]; an emitter asks which case it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee {
    /// A function this program declares, an `impl` function or an `extern`
    /// included, resolved once where the core names it.
    Fn(FnId),
    /// A call by the emitted name alone, which only an emitter makes: through
    /// a `fn`-typed parameter a specialization bound to a declared function
    /// or a lambda frame (`vyrn_lower::core::specialize`), or to the function
    /// a routed builtin's row names.
    Bound,
    /// A method of an `impl` block, dispatched on its receiver's concrete
    /// type.
    Method,
    /// A projection, dispatched through the places table.
    Projection,
    /// A seeded builtin: a row of [`crate::prelude::signature`].
    Builtin,
    /// A variant of an enum, or `Some`, `Ok`, `Err`.
    Ctor,
    /// A declared type's constructor: `T(v)` for a record or a
    /// `where`-checked type. Its arguments are taken.
    Named,
    /// A validated type's constructor at a crossing the checker proved
    /// (`vyrn_lower::core::Builder::proven`): its argument is taken at the base, unchecked.
    Proven,
    /// A reserved name with no seeded row: `fromJson`, `value`, a log level,
    /// a generation-time surface builtin, a `@`-spelled operation, `print`.
    Reserved,
    /// A call through a function value in scope. The call reads
    /// the name, so every walker that counts a row's names counts it
    /// ([`Callee::value`]).
    Value(Name),
    /// `fork f(..)`: the call starts in a task of its own, and the row's value
    /// is the task. Every argument is taken as a `consume` parameter takes it.
    Fork(Forked),
}

/// The call a [`Callee::Fork`] starts: one a task can resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forked {
    Fn(FnId),
    Bound,
    Method,
}

impl Forked {
    /// The started call of a call to `kind`, or `None` for a callee no task can run.
    pub fn of(kind: Callee) -> Option<Forked> {
        Some(match kind {
            Callee::Fn(id) => Forked::Fn(id),
            Callee::Bound => Forked::Bound,
            Callee::Method => Forked::Method,
            _ => return None,
        })
    }
}

impl From<Forked> for Callee {
    fn from(f: Forked) -> Callee {
        match f {
            Forked::Fn(id) => Callee::Fn(id),
            Forked::Bound => Callee::Bound,
            Forked::Method => Callee::Method,
        }
    }
}

impl Callee {
    /// The name a call through a value reads.
    pub fn value(self) -> Option<Name> {
        match self.run() {
            Callee::Value(n) => Some(n),
            _ => None,
        }
    }

    /// The callee the call runs: a fork's started call, or the callee itself.
    pub fn run(self) -> Callee {
        match self {
            Callee::Fork(f) => f.into(),
            c => c,
        }
    }

    /// Whether the author wrote the callee's capabilities, so a `consume`
    /// takes whatever it is handed, heap or not. A callee
    /// whose capabilities `vyrn_lower::core::Builder::call` synthesizes stores its argument
    /// instead, and storing a heapless value copies it.
    pub fn declared(self) -> bool {
        self.direct() || matches!(self, Callee::Method | Callee::Projection)
    }

    /// Whether an emitter calls the callee's name directly: a declared
    /// function, or the target a specialization bound.
    pub fn direct(self) -> bool {
        matches!(self, Callee::Fn(_) | Callee::Bound)
    }

    /// Whether the callee is a constructor: it puts its argument into the
    /// value it makes, where a builtin stores it. The refusals word the two
    /// apart.
    pub fn ctor(self) -> bool {
        matches!(self, Callee::Ctor)
    }

    /// Whether the callee stores what it is handed: neither declared nor a
    /// constructor.
    pub fn stores(self) -> bool {
        !self.declared() && !self.ctor()
    }
}

/// The operation a [`Rhs::Prim`] row performs: the source's operator, not an
/// opcode. The operand's type, which the checker states at the operand's
/// node, picks the instruction.
///
/// `&&` and `||` short-circuit, so an emitter runs the right operand under a
/// branch. The row reads both operands because neither read owns anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Un(UnOp),
    Bin(BinOp),
    /// A conversion between two scalars (`Int32(n)`, `UInt8(n)`): the target;
    /// the source is the operand's type. Which names convert is
    /// [`crate::types::numeric_conv_target`]; what a conversion does
    /// between a pair is the coercion plan's (`vyrn_codegen::Rung`).
    Conv(Type),
    /// A lambda literal. Its operands are the captures the closure
    /// snapshots, read rather than taken, so it is a prim and not a [`Ctor`].
    /// The key names its lifted body (`vyrn_lower::core::lambda_spelling`).
    Closure(String),
}

/// What a [`Rhs::Make`] row constructs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ctor {
    /// A record literal `T { f: .. }`: the type, and the field each part
    /// fills, in the order the reader wrote them. An emitter joins this to
    /// the declaration's (layout) order by name.
    Record(String, Vec<String>),
    Array,
    /// A map literal `{k: v}`: key then value, one pair per entry, in
    /// insertion order.
    Map,
    /// `T?(v)`: the constructor of a `where`-checked type, which
    /// answers an `Option<T>` rather than a `T`.
    Try(String),
    /// A function value made for storage: the variant of the
    /// signature's closure enum its target names, with the captures as parts.
    Closure(Target),
}

/// What a store displaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Old {
    /// The place held nothing that owns heap.
    Nothing,
    /// The plan placed a release of the old value before this store.
    Released,
    /// The stored value was built from the place's own value
    /// (`xs = xs.push(v)`), so the name keeps holding without a release.
    Transferred,
    /// The first build's word at every other store: the place may hold a
    /// value, and its release row is still to be written. `old` decides a
    /// refusal and never a state, so a first build that refuses nothing here
    /// leaves every later statement's judgment unchanged. The kernel reports
    /// the store (`vyrn_lower::kernel::MissingKind::Store`), the placer writes
    /// the row, and the second build states [`Old::Released`] or
    /// [`Old::Nothing`].
    Pending,
}

/// Where the allocations of a source block come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// Wherever those around the block come from.
    Around,
    /// `region { .. }`: an arena, whose mark an emitter takes on entry and
    /// returns on exit.
    Arena,
    /// `region in a { .. }`: the allocator the statement before the block
    /// opened, which the exit closes.
    Placed,
}

/// A loop over a value that implements `Lanes`: the name of a turn's number, the counter it
/// is read from, the count of turns, and how many threads may run them (`Lanes.jobs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lanes {
    pub turn: Name,
    pub counter: Name,
    pub count: Name,
    pub jobs: Name,
    /// Whether the program waits for them after the loop ([`crate::ast::Turns::Awaited`]), or
    /// for the turns around it, so a device may run them.
    pub awaited: bool,
}

#[derive(Debug, Clone)]
pub enum St {
    Let(Name, Rhs),
    Store {
        place: Place,
        value: Val,
        old: Old,
        /// The source line, which a refusal names as the checker does.
        line: usize,
        /// The 1-based column of the name the store writes through, which a
        /// refusal names; 0 for a store this pass made up.
        col: usize,
        /// The statement the plan keys its store decision by. [`Site::None`]
        /// for a store this pass made up (a global's initializer, a desugar's
        /// temporary) and for a user container's `c[i] = v`, whose store
        /// statements the `place at` rewrite builds; a reader falls
        /// back to the plan there.
        site: Site,
        /// Whether an emitter releases the displaced value: the plan's
        /// decision, with the mention guard and its exceptions folded in for a
        /// name store. `old` is what the kernel sees at the place instead: a
        /// place holding nothing that owns heap displaces nothing, whatever
        /// the plan decided.
        releases: bool,
        /// The holes inside the place, relative to it (`.f`), which the
        /// release of the displaced value walks around: a `consume` took
        /// them, so the store fills them without freeing them again.
        holes: Vec<String>,
    },
    /// A release. `site` is the plan's key where it has one: the `Stmt::Expr`
    /// of a discarded result, the `drop` statement, or the join and edge of a
    /// Rule N release. [`Site::None`] for a scope's own release, an argument
    /// temporary and a payload binder ([`NameInfo::arg_drop`],
    /// [`NameInfo::receiver`], [`Arm::frees`]).
    ///
    /// The line is the reader's `drop` statement's, 0 for a placed release,
    /// which a refusal cannot name.
    ///
    /// The holes are the parts that left the value on this path
    /// ([`Body::drop_holes`]). `None` means the name's own set
    /// ([`NameInfo::holes`]); an edge release carries its edge's set, because
    /// one name is holed on one arm and whole on the next.
    Drop(Name, Site, usize, Option<Vec<String>>),
    /// A release row the plan placed at an exit, walking the name around
    /// `holes`. The kernel checks the set against its state: a row that skips
    /// a held place is a leak, and one that walks a taken place is a double
    /// free.
    Row {
        name: Name,
        holes: Vec<String>,
        exit: Exit,
        site: NodeId,
    },
    If {
        cond: Val,
        then: Vec<St>,
        els: Vec<St>,
        /// The `if` statement, the plan's key for its edge releases; 0 for
        /// an `if` this pass made up.
        site: NodeId,
    },
    /// A loop, and the `while` or `for` it came from; `0` for a loop this pass
    /// made up. A `while`'s exit is a two-way branch at the head.
    Loop {
        body: Vec<St>,
        site: NodeId,
        /// A `while`'s invariant; `vyrn_lower::check::state` states its proof
        /// rows.
        invariant: Option<Box<check::Invariant>>,
        /// The loop's turns, where they may run at once (`vyrn_lower::lanes`).
        lanes: Option<Lanes>,
    },
    /// A source block: its own scope, and the site the plan keys its
    /// fall-through release rows by.
    Block {
        site: NodeId,
        body: Vec<St>,
        /// The memory the block's allocations come from. The kernel judges every
        /// kind as a plain block.
        memory: Memory,
    },
    /// `site` is the statement's node and `line` its line; both 0 for a break
    /// this pass made up.
    Break {
        site: NodeId,
        line: usize,
    },
    Continue {
        site: NodeId,
        line: usize,
    },
    Return {
        value: Option<Val>,
        /// The exit its releases are keyed by: the `return` statement, the value of the
        /// arm the lowering ended with one, or the `?` expression when `is_try`.
        site: NodeId,
        is_try: bool,
        line: usize,
    },
    Switch {
        on: Val,
        arms: Vec<Arm>,
        /// The construct took the value: its payloads moved into the arms'
        /// binders, so nothing releases the scrutinee itself afterwards.
        consuming: bool,
        /// Every arm ends with the `return` this `match` was the operand of
        /// (`vyrn_lower::core::Builder::return_through`), and the switch has no join. What is
        /// held there is one arm's, so the kernel keys the row by the arm.
        carries: bool,
        /// The scrutinee is a value the frame made, not a place it reads (a
        /// `consume`, a call's result, a literal, a taken name, a `Map`
        /// lookup), so the boxes the binders come out of are the construct's
        /// to free. `consuming` is about the name; this is about the boxes.
        owns: bool,
        /// The node the plan keys this switch and its [`Arm`]s by: the `if
        /// let` statement, or the `match` or `?` expression. `0` for a switch
        /// this pass made up.
        site: NodeId,
        line: usize,
    },
    /// An expression for its effect, its line, and the statement it came
    /// from; `0` for a row this pass made up (the `panic` call before a
    /// [`St::Trap`]).
    Do {
        rhs: Rhs,
        line: usize,
        /// The 1-based column the expression starts at, where a removal's
        /// refusal sits; 0 for a row this pass made up.
        col: usize,
        /// The line and column just past the expression ([`crate::ast::Expr::end`]); `(0, 0)`
        /// for a row this pass made up.
        end: (usize, usize),
        site: NodeId,
    },
    /// A refusal or a `panic`: the path ends here and owes nothing.
    Trap,
    /// A runtime check of the row after it ([`crate::check`]). Only
    /// `vyrn_lower::check::state` writes one, into the bodies an emitter reads;
    /// the kernel never judges one.
    Check(check::Check),
}

#[derive(Debug, Clone)]
pub struct Arm {
    /// The payload binders. Owned when the match consumed its scrutinee.
    pub binds: Vec<Name>,
    /// The binders this arm releases at its end, in order. Each is a
    /// `St::Drop` at the end of `body` with the binder's own holes; the list
    /// names them because the join's edge drops follow and a position is not
    /// a key. `None` where this pass states no answer.
    pub frees: Option<Vec<Name>>,
    pub body: Vec<St>,
    pub test: Test,
    /// The `match`, `if let` or `?` this arm belongs to, and which arm: the
    /// plan's key for an arm payload free and an edge release.
    pub site: NodeId,
    pub index: u32,
}

impl Arm {
    /// The rows at the head of the arm that bind a binder as a read out of
    /// the scrutinee `on`. The kernel judges each binder so bound as a read
    /// binding for the arm's extent, and an emitter writes nothing for them.
    pub fn reads(&self, on: &Val) -> &[St] {
        let n = self
            .body
            .iter()
            .take_while(|s| {
                matches!(s, St::Let(b, Rhs::Read(Place::Name(m)))
                    if self.binds.contains(b) && matches!(on, Val::Name(o) if o == m))
            })
            .count();
        &self.body[..n]
    }
}

/// What a payload binder read out of its scrutinee leaves there when a
/// `consume` parameter takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    /// A hole the scrutinee's release walks around, spelled `.Variant.i`.
    Hole(String),
    /// Nothing may leave: another module declares the release of this type,
    /// spelled here, which reads every payload.
    Sealed(String),
}

/// How one [`Arm`] of a [`St::Switch`] is chosen. Arms are tried in order.
/// The arm index is the source's order and the tag is the variant's position
/// in its enum; the two differ in general.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    Tag(u64),
    /// No arm before it was chosen: `_`, and the `else` of an `if let`.
    Else,
    /// The `Bool` this name holds is true: a predicate the program states,
    /// called before the switch. `?` on a declared `Fallible` asks
    /// the impl's `isSuccess`.
    Holds(Name),
}

impl Test {
    pub fn reads(&self) -> Option<Name> {
        match self {
            Test::Holds(n) => Some(*n),
            Test::Tag(_) | Test::Else => None,
        }
    }
}

/// What a row does with a value it names ([`St::operands`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// Reads the value and leaves it where it is.
    Read,
    /// Hands the value on: a `consume` argument, a part of a literal, a
    /// stored or returned value.
    Hand,
    /// The key a store writes at, which the container keeps.
    Key,
    /// The name a place is rooted at.
    Root,
    /// An index or a key that selects a place.
    Index,
    Bind,
    Release,
}

/// The body of [`St::lists`] and [`St::lists_mut`], which differ only in the
/// reference they take: `&` or `&mut`.
macro_rules! lists {
    ($s:expr, $iter:ident, $($ref_:tt)+) => {{
        let (a, b, arms): (Option<$($ref_)+ Vec<St>>, Option<$($ref_)+ Vec<St>>, $($ref_)+ [Arm]) =
            match $s {
                St::If { then, els, .. } => (Some(then), Some(els), $($ref_)+ []),
                St::Loop { body, .. } | St::Block { body, .. } => (Some(body), None, $($ref_)+ []),
                St::Switch { arms, .. } => (None, None, arms),
                St::Let(_, Rhs::Call { awaits: Some(c), .. })
                | St::Do {
                    rhs: Rhs::Call { awaits: Some(c), .. },
                    ..
                } => (Some($($ref_)+ c.rows), None, $($ref_)+ []),
                St::Let(..)
                | St::Store { .. }
                | St::Drop(..)
                | St::Row { .. }
                | St::Break { .. }
                | St::Continue { .. }
                | St::Return { .. }
                | St::Do { .. }
                | St::Trap
                | St::Check(_) => (None, None, $($ref_)+ []),
            };
        a.into_iter().chain(b).chain(arms.$iter().map(|a| $($ref_)+ a.body))
    }};
}

/// Where an expression stands in the source: the 1-based line and column of its first
/// character and of the position just past its last. [`Span::NONE`] for a row no source
/// expression spells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    pub start: (usize, usize),
    pub end: (usize, usize),
}

impl Span {
    pub const NONE: Span = Span {
        start: (0, 0),
        end: (0, 0),
    };

    /// Where the parser placed `e`.
    pub fn of(e: &crate::ast::Expr) -> Span {
        Span {
            start: e.start(),
            end: e.end(),
        }
    }
}

impl St {
    /// The span of the expression a `let` binds or a statement evaluates, over the body's
    /// `names`; [`Span::NONE`] for any other row and for a row this pass made up.
    pub fn span(&self, names: &[NameInfo]) -> Span {
        let (start, end) = match self {
            St::Let(n, _) => {
                let s = names[n.index()].value_span;
                (s.start, s.end)
            }
            St::Do { line, col, end, .. } => ((*line, *col), *end),
            _ => return Span::NONE,
        };
        match start.1 > 0 && end.0 > 0 {
            true => Span { start, end },
            false => Span::NONE,
        }
    }

    /// The lists of rows this row holds, in program order: an `if`'s then
    /// and else, a loop's or a block's body, each arm's body, an awaited
    /// call's cancellation edge.
    pub fn lists(&self) -> impl Iterator<Item = &Vec<St>> {
        lists!(self, iter, &)
    }

    /// [`St::lists`], to write to.
    pub fn lists_mut(&mut self) -> impl Iterator<Item = &mut Vec<St>> {
        lists!(self, iter_mut, &mut)
    }

    /// What an awaited call row waits on.
    pub fn awaits(&self) -> Option<&Await> {
        match self {
            St::Let(_, Rhs::Call { awaits, .. })
            | St::Do {
                rhs: Rhs::Call { awaits, .. },
                ..
            } => awaits.as_deref(),
            _ => None,
        }
    }

    /// This row and every row under it, as [`rows`] walks them.
    pub fn rows(&self) -> Rows<'_> {
        rows(std::slice::from_ref(self))
    }

    /// Every value this row names, in the order it evaluates them, with what
    /// it does with each. The rows it holds name their own, and an arm's
    /// binders are the arm's ([`Arm::binds`]).
    pub fn operands(&self, f: &mut dyn FnMut(&Val, Use)) {
        match self {
            St::Let(n, rhs) => {
                rhs.operands(f);
                f(&Val::Name(*n), Use::Bind);
            }
            St::Do { rhs, .. } => rhs.operands(f),
            St::Store { place, value, .. } => {
                place.stored(f);
                f(value, Use::Hand);
            }
            St::Drop(n, ..) | St::Row { name: n, .. } => f(&Val::Name(*n), Use::Release),
            St::If { cond, .. } => f(cond, Use::Read),
            St::Switch { on, arms, .. } => {
                for n in arms.iter().filter_map(|a| a.test.reads()) {
                    f(&Val::Name(n), Use::Read);
                }
                f(on, Use::Read);
            }
            St::Return { value: Some(v), .. } => f(v, Use::Hand),
            St::Return { value: None, .. }
            | St::Loop { .. }
            | St::Block { .. }
            | St::Break { .. }
            | St::Continue { .. }
            | St::Trap => {}
            // A check reads what the row it guards reads, so no walker counts
            // its guard as a second read.
            St::Check(_) => {}
        }
    }
}

/// What a row makes fresh ([`Rhs::allocates`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made<'a> {
    /// A primitive's owned result: a String concatenation or a closure.
    Prim(&'a Op),
    Make(&'a Ctor),
    /// A call's owned result. A callee that is a user body makes its own
    /// blocks, which that body's rows state.
    Call(&'a str),
}

/// What a row copies ([`Rhs::copies`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    /// `@copy` or a type's `impl Copy`.
    Value,
    /// The render of a String, which copies the String (`"\{s}"`).
    Render,
}

impl Rhs {
    /// The callee and kind of the call a row runs, if it is one.
    fn calls(&self) -> Option<(&str, Callee)> {
        match self {
            Rhs::Call { callee, kind, .. } => Some((callee.as_str(), *kind)),
            _ => None,
        }
    }

    /// The callee name a call row runs.
    pub fn callees(&self) -> impl Iterator<Item = &str> {
        self.calls().map(|(c, _)| c).into_iter()
    }

    /// The function value a call row runs through.
    pub fn called(&self) -> impl Iterator<Item = Name> + '_ {
        self.calls().and_then(|(_, k)| k.value()).into_iter()
    }

    /// Returns what this row makes when it binds `bound`, an owned name, or
    /// `None` when it makes no block: the row binds nothing owned, it moves
    /// or reads a value, it is a proven crossing, or it is an empty array literal.
    ///
    /// The effect judgment's `alloc` and the cost report's allocating rows
    /// both read it.
    pub fn allocates(&self, names: &[NameInfo], bound: Option<Name>) -> Option<Made<'_>> {
        if !bound.is_some_and(|n| names[n.index()].releases) {
            return None;
        }
        match self {
            Rhs::Prim(op, ..) => Some(Made::Prim(op)),
            Rhs::Make(Ctor::Array, parts) if parts.is_empty() => None,
            Rhs::Make(ctor, _) => Some(Made::Make(ctor)),
            // A proven crossing takes its operand's block as it is.
            Rhs::Call {
                kind: Callee::Proven,
                ..
            } => None,
            Rhs::Call { callee, .. } => Some(Made::Call(callee)),
            Rhs::Val(_) | Rhs::Read(_) | Rhs::Take(_) => None,
        }
    }

    /// Returns what this row copies, or `None`.
    pub fn copies(&self, names: &[NameInfo]) -> Option<Copied> {
        let Rhs::Call { callee, args, .. } = self else {
            return None;
        };
        // `types::impl_method_name` spells an impl function `Protocol$Key$method`.
        if matches!(callee.as_str(), "@copy" | "@copyParts")
            || (callee.starts_with("Copy$") && callee.ends_with("$copy"))
        {
            return Some(Copied::Value);
        }
        match args.as_slice() {
            [(Arg::Val(Val::Name(n)), _)]
                if callee == "@str" && names[n.index()].ty.is_string() =>
            {
                Some(Copied::Render)
            }
            _ => None,
        }
    }

    /// The record name this call checks against its type's `where` rule:
    /// `T(read c)` for a name `c` of type `T`, the call the core writes after
    /// a record literal and after a group of stores into a record's fields.
    pub fn checks_rule(&self, names: &[NameInfo]) -> Option<Name> {
        let Rhs::Call {
            callee,
            args,
            kind: Callee::Named,
            ..
        } = self
        else {
            return None;
        };
        let [(Arg::Val(Val::Name(c)), Capability::Read)] = args.as_slice() else {
            return None;
        };
        (crate::types::decl_name(&names[c.index()].ty) == Some(callee)).then_some(*c)
    }

    pub fn operands(&self, f: &mut dyn FnMut(&Val, Use)) {
        match self {
            Rhs::Val(v) => f(v, Use::Read),
            Rhs::Read(p) | Rhs::Take(p) => p.operands(f),
            Rhs::Call { args, .. } => {
                for n in self.called() {
                    f(&Val::Name(n), Use::Read);
                }
                for (a, c) in args {
                    match a {
                        Arg::Place(p) => p.operands(f),
                        Arg::Val(v) if *c == Capability::Consume => f(v, Use::Hand),
                        Arg::Val(v) => f(v, Use::Read),
                    }
                }
            }
            Rhs::Prim(_, vs, _) => vs.iter().for_each(|v| f(v, Use::Read)),
            Rhs::Make(_, vs) => vs.iter().for_each(|v| f(v, Use::Hand)),
        }
    }
}

impl Place {
    /// The name the place is rooted in; `None` for module state.
    pub fn root(&self) -> Option<Name> {
        match self {
            Place::Name(n) => Some(*n),
            Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => b.root(),
            Place::Global(_) => None,
        }
    }

    /// The module state the place is rooted in; `None` for a name.
    pub fn global(&self) -> Option<&str> {
        match self {
            Place::Global(g) => Some(g),
            Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => b.global(),
            Place::Name(_) => None,
        }
    }

    fn operands(&self, f: &mut dyn FnMut(&Val, Use)) {
        match self {
            Place::Name(n) => f(&Val::Name(*n), Use::Root),
            Place::Global(_) => {}
            Place::Field(b, _) => b.operands(f),
            Place::Elem(b, v) | Place::Key(b, v) => {
                b.operands(f);
                f(v, Use::Index);
            }
        }
    }

    /// [`Place::operands`] of a place a store writes: the key it writes at,
    /// below any fields and elements, is [`Use::Key`].
    fn stored(&self, f: &mut dyn FnMut(&Val, Use)) {
        match self {
            Place::Key(b, v) => {
                b.operands(f);
                f(v, Use::Key);
            }
            Place::Field(b, _) => b.stored(f),
            Place::Elem(b, v) => {
                b.stored(f);
                f(v, Use::Index);
            }
            Place::Name(_) | Place::Global(_) => self.operands(f),
        }
    }
}

/// Every row of `ss` and every row under it, in program order, each before
/// the rows it holds, with the number of loops between the row and `ss`.
pub fn rows(ss: &[St]) -> Rows<'_> {
    Rows(ss.iter(), Vec::new())
}

/// The iterator [`rows`] returns: the outermost list, then a stack of the
/// lists under it still being walked, the innermost last, each with its loop
/// depth. A walk that meets no list under the outermost allocates nothing.
pub struct Rows<'a>(
    std::slice::Iter<'a, St>,
    Vec<(std::slice::Iter<'a, St>, u32)>,
);

impl<'a> Iterator for Rows<'a> {
    type Item = (&'a St, u32);

    fn next(&mut self) -> Option<(&'a St, u32)> {
        loop {
            let (list, depth) = match self.1.last_mut() {
                Some((list, depth)) => (list, *depth),
                None => (&mut self.0, 0),
            };
            let Some(s) = list.next() else {
                // The outermost list is done once the stack is empty.
                self.1.pop().is_some().then_some(())?;
                continue;
            };
            crate::prof::visit();
            let inner = depth + u32::from(matches!(s, St::Loop { .. }));
            let at = self.1.len();
            for l in s.lists() {
                self.1.push((l.iter(), inner));
            }
            self.1[at..].reverse();
            return Some((s, depth));
        }
    }
}

/// A rule a pass refuses a construct with, at the construct's line and the
/// 1-based column of the name it spells, else of where it starts: 0 where
/// neither is on that line.
#[derive(Debug, Clone)]
pub struct Said {
    pub line: usize,
    col: usize,
    end: usize,
    pub rule: Rule,
}

/// Equal where they print the same sentence at the same place.
impl PartialEq for Said {
    fn eq(&self, o: &Said) -> bool {
        (self.line, self.col) == (o.line, o.col) && self.rule.render() == o.rule.render()
    }
}

impl Said {
    pub fn col(&self) -> usize {
        self.col
    }

    /// The column past the part it is about, 0 where that is the token at `col`.
    pub fn end(&self) -> usize {
        self.end
    }

    /// `rule` at `line`, on the name `e` spells when `e` starts on that line,
    /// else where `e` starts when that is on `line`. A callee with no spelling
    /// of its own (`@at`, whose column is its `]`) spells none.
    pub fn of(line: usize, e: &crate::ast::Expr, rule: Rule) -> Said {
        let unspelled =
            matches!(e, crate::ast::Expr::Call { name, .. } if name == crate::project::AT);
        let col = match e.start() {
            _ if e.line() == line && !unspelled && e.col() > 0 => e.col(),
            (l, col) if l == line => col,
            _ => 0,
        };
        Said {
            line,
            col,
            end: 0,
            rule,
        }
    }

    /// `rule` about `part` of the node it is stated at, which starts on `line`.
    pub fn part(line: usize, node: &crate::ast::Expr, part: &crate::ast::Expr, rule: Rule) -> Said {
        let Some((line, col, end)) = part.span() else {
            return Said::of(line, node, rule);
        };
        Said {
            line,
            col,
            end,
            rule,
        }
    }

    /// `rule` at `line` on the name spelled at 1-based column `col`, as a
    /// binder or an assignment records it; 0 is the whole line.
    pub fn at(line: usize, col: usize, rule: Rule) -> Said {
        Said {
            line,
            col,
            end: 0,
            rule,
        }
    }

    /// `rule` about the whole of `line`: a construct that spells no name.
    pub fn line(line: usize, rule: Rule) -> Said {
        Said::at(line, 0, rule)
    }
}

/// A name or a path the reader spelled on one line: the 1-based column of its
/// first name, 0 where that name sits on another line, and the column just
/// past its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spelled {
    pub line: usize,
    pub col: usize,
    pub end: usize,
}

impl Spelled {
    /// The binder `name` spelled at `col` of `line`; `None` for a binder no
    /// source token spells (`col` 0).
    pub fn binder(line: usize, col: usize, name: &str) -> Option<Spelled> {
        (col > 0).then(|| Spelled {
            line,
            col,
            end: col + name.chars().count(),
        })
    }

    /// The edit that copies the path where it is spelled.
    pub fn copy(self) -> crate::diagnostics::Fix {
        crate::diagnostics::Fix::Copy {
            line: self.line,
            col: self.end,
        }
    }
}

/// A function whose `proof` holds its result clause and whose body is one
/// step on a `modify` array parameter: a call runs the step and holds the
/// clause's implications, its arguments in place of the parameters.
#[derive(Debug, Clone)]
pub struct Law {
    pub id: FnId,
    pub step: Step,
    pub implied: Vec<check::Implied>,
    /// The function's type parameters' names, in order.
    pub params: Vec<String>,
}

/// What theorems show of a function `p(xs, ys)` of two lists to `Prop`, read
/// off their statements.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Claims {
    /// `p(xs, xs)`.
    pub same: bool,
    /// `p(xs, ys)` gives `p` of `xs` with two of its elements traded and `ys`.
    pub trade: bool,
}

/// The one step of a [`Law`]'s body, by parameter index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// `a.push(v)`.
    Push(usize, usize),
    /// `a.pop()`.
    Pop(usize),
    /// No step: an empty body over parameters it only reads, whose clause
    /// is a theorem of their values as they stand.
    Hold,
}

/// A term of a loop head's facts ([`Body::heads`]), in a flat list: each
/// fact is its terms up to and including a [`HeadTerm::Ge`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeadTerm {
    /// The factor times the integer name's value, or times each element of
    /// the integer array the name holds.
    Val(i64, Name),
    /// The factor times the array or String name's length.
    Len(i64, Name),
    /// The terms since the last `Ge`, plus the constant, are `>= 0`.
    Ge(i64),
}

#[derive(Debug, Clone)]
pub struct Body {
    pub name: String,
    /// The frame's row in the World's function table. `None` until the
    /// table has a row under the frame's name: a lambda frame a worker built
    /// before `vyrn_lower::core::augment` numbered it, or a frame built
    /// outside `augment`. A frame without a row was not judged, so it has no
    /// effect row ([`crate::own::StateCallees`]).
    pub id: Option<FnId>,
    /// The module file the function came from; `None` for the root.
    pub file: Option<crate::ast::Name>,
    /// The program's [`crate::ast::Spellings`]. A refusal quotes a
    /// declaration through [`Body::speech`].
    pub spellings: std::sync::Arc<crate::ast::Spellings>,
    /// `export extern fn`: the JS caller releases every String the call hands
    /// back, so returning a borrow has its own refusal
    /// and `.copy()` is the only way out. A lambda frame carries its holder's
    /// flag, as `movecheck::refuse_return` reads it.
    pub export: bool,
    pub names: Vec<NameInfo>,
    pub params: Vec<Name>,
    /// What every entry guarantees besides the parameters' promises: a
    /// const parameter's refined kind and a proved record parameter's rule.
    pub assumes: Vec<check::Atom>,
    /// The receiver of a declared release, `impl Owned`'s `self`, under the
    /// type its own stands for: the body owes what it holds. A new owner
    /// would call the release again, so the kernel refuses every whole take
    /// except a `match consume self`.
    pub released: Option<Name>,
    /// What every return guarantees: the result's `where` clause. A check
    /// row before each return states it, and a direct caller assumes it
    /// over its arguments.
    pub ensures: Option<check::Ensures>,
    /// Where the result clause holds only under a bound
    /// (`where K: LawfulHash => ..`) that the instance's types do not meet:
    /// the type and the protocol no impl gives it. The clause then states
    /// nothing, and the editor and `vyrn why --cost` name the missing impl.
    pub unmet: Option<(crate::ast::Type, String)>,
    /// The bounded quantifiers of the result's `where` clause, numbered as
    /// [`check::Ensures`] numbers its comparisons. Nothing checks them at run
    /// time; only `vyrn_lower::vcgen` reads them.
    pub post: Vec<check::Bounded>,
    /// The bounded quantifiers of the result clause of each function the
    /// body calls that states one, by its id: `vyrn_lower::vcgen` assumes
    /// them over a call's arguments and result.
    pub called: Vec<(crate::ast::FnId, Vec<check::Bounded>)>,
    /// The result clause of each declared function the body calls, by its id
    /// and the call's type arguments, but one whose bound they do not meet:
    /// `vyrn_lower::vcgen` assumes its comparisons and products after the
    /// call. Empty where nothing asks `vcgen` for a proof of the body.
    pub ensured: Vec<Ensured>,
    /// The implications of the result's `where` clause, `P ==> Q` of opaque
    /// atoms, and the function each atom's call names, with its type
    /// parameters' names: `vyrn_lower::vcgen` proves them where a body has a
    /// `proof` block.
    pub implied: Vec<check::Implied>,
    /// The opaque atoms the parameters' `where` clauses state, over
    /// [`check::clauses`]' names: they hold where the body starts.
    pub needs: Vec<check::Stated>,
    /// The opaque atoms each declared function the body calls requires of
    /// its parameters, over [`check::clauses`]' names, by its id:
    /// `vyrn_lower::vcgen` proves each at each call where a body has a
    /// `proof` block.
    pub requires: Vec<(crate::ast::FnId, Vec<check::Stated>)>,
    /// The laws the body calls ([`Law`]).
    pub laws: Vec<Law>,
    /// Per loop, by its site, the facts the elide walk holds at its head:
    /// `vyrn_lower::vcgen` tries them as invariants.
    pub heads: Vec<(NodeId, Vec<HeadTerm>)>,
    pub implied_fns: Vec<(String, crate::ast::FnId, Vec<String>)>,
    /// Each `modify` parameter a loop's rule reads as `old(xs)`, with the
    /// name that stands for its value where the body starts. No row reads or
    /// writes that name.
    pub starts: Vec<(Name, Name)>,
    /// Each function to `Prop` of two lists that an atom of the body calls,
    /// with what its module's theorems show of it.
    pub claims: Vec<(crate::ast::FnId, Claims)>,
    /// The name `std/sorting`'s `before` links under, where the program links
    /// it: `vyrn_lower::model` gives each relation of it an order's laws.
    pub before: Option<String>,
    /// Whether the result clause or a loop invariant states a bounded
    /// quantifier, so that only `vyrn_lower::vcgen` proves the body.
    pub bounded: bool,
    /// The name bound where the body starts to each `old(..)` operand of
    /// `ensures`, in [`check::Ensures::olds`] order.
    pub olds: Vec<Name>,
    /// Each parameter with a `where` clause, whose promise holds at entry,
    /// then each `let` binding with one, in source order, and its promise.
    pub promises: Vec<(Name, check::Promise)>,
    pub stmts: Vec<St>,
    /// The bodies of the lambdas this body holds, each its own frame: its
    /// parameters and captures are borrowed inputs, and the plan keys its
    /// rows by its own nodes under the enclosing function's name.
    pub lambdas: Vec<Body>,
    /// The functions this body's own calls give parameters with an `effects` clause.
    pub bounds: Vec<crate::effects::Bound>,
    /// Each `a[i]` of a type with its own `at`, by its line, its column and the name
    /// `vyrn_lower::core::projection_id` gives that function: empty in a build,
    /// which has the projection's own rows here. The editor expands none.
    pub indexed: Vec<((usize, usize), String)>,
    /// Every construct that may take the value it was handed: its node, the
    /// value's name here, and its shape. `vyrn_lower::core::last_owner` decides whether it
    /// does, and the second build acts on that.
    pub cands: Vec<(NodeId, Name, Cand)>,
    /// The `for` statements whose container release frees the buffer alone,
    /// keyed by the loop's node: every element left through the loop
    /// variable ([`Cand::Elem`]), so a deep walk would free values somebody
    /// else owns. The buffer is field 0 of the growable array's triple.
    pub loop_buffers: Vec<NodeId>,
    /// A `drop` whose name no binding in scope answers: the name and the
    /// line. The core has no row for it; `vyrn_lower::typed::drops` refuses it.
    pub unbound_drops: Vec<(String, usize)>,
    /// A rule the checker let through that the builder met while lowering
    /// its construct. An unknown name is one; the builder binds the checker's
    /// `Err` there. `vyrn_lower::typed::refused` refuses each.
    pub refused: Vec<Said>,
    /// The same for a rule about the checker's types that holds as written,
    /// not per instance: a non-Bool condition, a `for` over what no loop walks.
    pub mistyped: Vec<Said>,
    /// Where the reader spelled a take of a heap name, keyed by the statement
    /// and the name ([`Spelled`]). Where the statement takes the name twice,
    /// the first take is kept: the kernel walks the rows in the order the
    /// builder wrote them, and the first take of a name is the one it moves or
    /// refuses. A name read out of a place is the temporary that read made. A
    /// `let` that binds a name to a place read keys that read by the bound
    /// name.
    pub ends: std::collections::HashMap<(NodeId, Name), Spelled>,
    /// The edits that turn a prefix `consume` of a place into a copy, keyed by
    /// the statement, the root name and the hole path the take leaves: empty
    /// where the reader's text does not place the take on one line.
    pub consumes: std::collections::HashMap<(NodeId, Name, String), Vec<crate::diagnostics::Fix>>,
    /// Where the reader spelled a name a prefix `consume` takes whole, keyed
    /// like [`Body::ends`], which does not hold it: its copy also deletes the
    /// keyword.
    pub consumed: std::collections::HashMap<(NodeId, Name), Spelled>,
}

/// The result clause of a declared function at the type arguments of a call
/// ([`Body::ensured`]).
#[derive(Debug, Clone)]
pub struct Ensured {
    pub id: crate::ast::FnId,
    pub solved: Vec<(String, crate::ast::Bound)>,
    pub clause: check::Ensures,
}

/// The shape of a candidate construct, which `vyrn_lower::core::last_owner` asks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cand {
    /// A `match`, an `if let` or a `?`: the last owner where nothing reads
    /// the name after the switch.
    Switch,
    /// A `for`: the last owner where the name's last read is inside the loop.
    Loop,
    /// A `for`'s variable handed on in the body (into a `consume` position,
    /// a literal, a store, a map key or a `return`), not only read: each turn
    /// owns its element and the container's release frees the buffer alone.
    Elem,
    /// A join of an owned value and a payload the switch at this site lent:
    /// the join takes the payload, unless something reads the scrutinee after
    /// the switch.
    Join(NodeId),
}

impl Body {
    /// This body of module-state initializers with the rows of the bindings `keep` picks alone.
    /// A row belongs to the next binding stored, and a release to the one whose rows bind the
    /// name.
    pub fn storing(&self, keep: impl Fn(&str) -> bool) -> Body {
        let mut stmts = Vec::new();
        let mut made = std::collections::HashSet::new();
        for rows in self.stmts.split_inclusive(
            |s| matches!(s, St::Store { place, .. } if matches!(place, Place::Global(_))),
        ) {
            let kept = matches!(
                rows.last(),
                Some(St::Store { place: Place::Global(g), .. }) if keep(g)
            );
            for s in rows {
                let of = match s {
                    St::Drop(n, ..) | St::Row { name: n, .. } => made.contains(n),
                    _ => kept,
                };
                if let (true, St::Let(n, _)) = (of, s) {
                    made.insert(*n);
                }
                stmts.extend(of.then(|| s.clone()));
            }
        }
        Body {
            stmts,
            ..self.clone()
        }
    }

    /// The check rows of this body and of its lambdas that a pass removed.
    pub fn checks_removed(&self) -> usize {
        let own = rows(&self.stmts)
            .filter(|(s, _)| matches!(s, St::Check(c) if c.verdict == check::Verdict::Proved));
        own.count() + self.lambdas.iter().map(Body::checks_removed).sum::<usize>()
    }

    /// Keeps each removed check row `which` picks, of this body and of its
    /// lambdas, and returns how many it kept. A proof row is left out: no
    /// build runs one ([`check::Raises::proof`]).
    pub fn keep_checks(&mut self, which: impl Fn(&check::Check) -> bool) -> usize {
        fn walk(ss: &mut [St], which: &impl Fn(&check::Check) -> bool, kept: &mut usize) {
            for s in ss {
                if let St::Check(c) = s {
                    if c.verdict == check::Verdict::Proved && c.rule.runs() && which(c) {
                        c.verdict = check::Verdict::Kept;
                        c.why = check::Why::NoProof;
                        *kept += 1;
                    }
                }
                for l in s.lists_mut() {
                    walk(l, which, kept);
                }
            }
        }
        let mut kept = 0;
        self.each_frame_mut(&mut |b| walk(&mut b.stmts, &which, &mut kept));
        kept
    }

    /// `n` as a sentence says it: the source spelling, or `the value of line
    /// N` for a temporary the naming pass minted.
    pub fn spoken(&self, n: Name) -> std::borrow::Cow<'_, str> {
        let i = &self.names[n.index()];
        match i.source.starts_with('@') {
            true => format!("the value of line {}", i.line).into(),
            false => i.source.as_str().into(),
        }
    }

    /// The name the reader wrote for the declaration `linked`.
    pub fn spelled<'a>(&'a self, linked: &'a str) -> &'a str {
        self.spellings.written(linked)
    }

    /// How a sentence in this body's module spells a declaration.
    pub fn speech(&self) -> crate::ast::Speech<'_> {
        self.spellings.speech(self.file.as_deref())
    }

    /// The must-use row a linear value this body owns owes: the reader
    /// disposes of it exactly once on every path. A `let`, a `consume`
    /// parameter, a temporary and a name that owns a part
    /// ([`NameInfo::owns_part`]) own their value. A `read` or `modify`
    /// parameter borrows it, and the caller keeps the obligation. A receiver
    /// owes none, since `fn release(self)` is the disposal.
    pub fn owes(&self, n: Name) -> Option<&crate::own::Linear> {
        let i = &self.names[n.index()];
        let owner = match self.params.contains(&n) {
            true => i.source != "self" && i.borrow_kind.is_none(),
            false => !i.borrow && (i.bound_by_let || (i.releases && (i.is_temp() || i.owns_part))),
        };
        i.linear.as_ref().filter(|_| owner)
    }

    /// The promises a row proves again: each `let`'s, and each parameter's
    /// that reads a `modify` parameter, the only parameter a body writes.
    pub fn rechecked(&self) -> impl Iterator<Item = &(Name, check::Promise)> {
        let written = |a: &check::Atom| {
            (self.params.iter()).any(|m| self.names[m.index()].mutable && a.reads(*m))
        };
        (self.promises.iter())
            .filter(move |(n, p)| !self.params.contains(n) || p.atoms.iter().any(written))
    }

    /// This body and every lambda body under it, outermost first. A body with no lambda
    /// allocates nothing.
    pub fn frames(&self) -> impl Iterator<Item = &Body> {
        let mut open = Vec::new();
        let mut next = Some(self);
        std::iter::from_fn(move || {
            let b = next.take()?;
            if !b.lambdas.is_empty() {
                open.push(b.lambdas.iter());
            }
            while let Some(top) = open.last_mut() {
                next = top.next();
                if next.is_some() {
                    break;
                }
                open.pop();
            }
            Some(b)
        })
    }

    /// Calls `f` on every frame in [`Body::frames`] order.
    pub fn each_frame_mut(&mut self, f: &mut impl FnMut(&mut Body)) {
        f(self);
        for l in &mut self.lambdas {
            l.each_frame_mut(f);
        }
    }

    /// The holes a release row of `n` walks around: the row's own set, else
    /// the name's.
    pub fn drop_holes<'b>(&'b self, n: Name, row: &'b Option<Vec<String>>) -> &'b [String] {
        row.as_deref().unwrap_or(&self.names[n.index()].holes)
    }

    /// Whether the body holds an awaited call. In a program that waits, its
    /// frame waits, instance by instance, even where each awaited callee it
    /// was given finishes at its start.
    pub fn waits(&self) -> bool {
        fn any(ss: &[St]) -> bool {
            (ss.iter()).any(|s| s.awaits().is_some() || s.lists().any(|l| any(l)))
        }
        any(&self.stmts)
    }

    /// How many times each name is read, which decides whether an emitter
    /// may leave a value on the operand stack rather than in a local.
    pub fn reads(&self) -> Vec<u32> {
        let mut out = vec![0u32; self.names.len()];
        count_reads(&self.stmts, &mut out);
        out
    }

    /// How many times a row names each name, bindings and releases included.
    /// `vyrn_lower::core::extent_ends` compares a list against it to know that no row outside
    /// the list names a name.
    pub fn occurrences(&self) -> Vec<u32> {
        let mut ns = Vec::new();
        self.stmts.iter().for_each(|s| names_in(s, &mut ns));
        let mut out = vec![0u32; self.names.len()];
        for n in ns {
            out[n.index()] += 1;
        }
        out
    }

    /// The body as text, one statement per line, for reading a refusal.
    pub fn render(&self) -> String {
        let mut out = format!("fn {}(", self.name);
        for (i, p) in self.params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&self.spell(*p));
        }
        out.push_str(")\n");
        self.render_stmts(&self.stmts, 1, &mut out);
        for l in &self.lambdas {
            out.push('\n');
            out.push_str(&l.render());
        }
        out
    }

    fn spell(&self, n: Name) -> String {
        let i = &self.names[n.index()];
        if i.releases {
            format!("{}!", i.source)
        } else {
            i.source.clone()
        }
    }

    fn val(&self, v: &Val) -> String {
        match v {
            Val::Name(n) => self.spell(*n),
            Val::Lit(l) => match l {
                Lit::Int(v) => format!("lit {v}"),
                Lit::Byte(v) => format!("lit byte {v}"),
                Lit::Float(v) => format!("lit {v:?}"),
                Lit::Bool(v) => format!("lit {v}"),
                Lit::Str(s) => format!("lit {s:?}"),
                Lit::Const(n) => n.to_string(),
                Lit::Opaque(_) => "lit".into(),
            },
        }
    }

    fn place(&self, p: &Place) -> String {
        match p {
            Place::Name(n) => self.spell(*n),
            Place::Global(g) => format!("global {g}"),
            Place::Field(b, f) => format!("{}.{f}", self.place(b)),
            Place::Elem(b, i) => format!("{}[{}]", self.place(b), self.val(i)),
            Place::Key(b, k) => format!("{}[key {}]", self.place(b), self.val(k)),
        }
    }

    fn check(&self, c: &check::Check) -> String {
        use check::Guard as G;
        let what = match &c.guard {
            G::Index(p, i) => format!("{}[{}]", self.place(p), self.val(i)),
            G::Span(p, i, n) => format!("{}[{} +{n}]", self.place(p), self.val(i)),
            G::Range(s, a, b) => format!("{}[{}..{}]", self.val(s), self.val(a), self.val(b)),
            G::NonZero(d) => format!("{} != 0", self.val(d)),
            G::NoOverflow(n, d, bits) => {
                format!("({}, {}) != (min{bits}, -1)", self.val(n), self.val(d))
            }
            G::Below(k, bits) => format!("{} in 0..{bits}", self.val(k)),
            G::Rule(n) => format!("{} holds its rule", self.spell(*n)),
            G::Scalar(n, t) => format!("{} holds the rule of {t}", self.spell(*n)),
            G::Clause { atoms, or, .. } => {
                let operand = |o: &check::Operand| match &o.part {
                    Some(f) => format!("{}.{f}", self.val(&o.of)),
                    None => self.val(&o.of),
                };
                let side = |s: &check::Side| {
                    let term = |(k, o): &(i64, check::Operand)| match k {
                        1 => operand(o),
                        k => format!("{k} * {}", operand(o)),
                    };
                    s.terms().map(term).collect::<Vec<_>>().join(" + ")
                };
                let one = |a: &check::Atom| {
                    let op = crate::parser::binop_text(a.op);
                    format!("{} {op} {}", side(&a.l), side(&a.r))
                };
                let all = |c: &[check::Atom]| c.iter().map(one).collect::<Vec<_>>().join(" && ");
                let cases = or.iter().map(|c| format!("({})", all(c)));
                match or.is_empty() {
                    true => all(atoms),
                    false => cases.collect::<Vec<_>>().join(" || "),
                }
            }
        };
        let at = c.site;
        // A proof row runs nowhere, and a body is lowered only once every
        // one of them is proved, by the integer prover or the logic kernel.
        let word = match c.verdict {
            _ if !c.rule.runs() => "proof",
            // The fact walk shows it, and the logic kernel has no proof.
            check::Verdict::Kept if matches!(c.why, check::Why::NoProof) => "unproven",
            check::Verdict::Kept => "check",
            check::Verdict::Proved => "proved",
        };
        format!(
            "{word} {} {what}  (line {} #{})",
            c.rule.census(),
            at.line,
            at.ordinal
        )
    }

    fn rhs(&self, r: &Rhs) -> String {
        match r {
            Rhs::Val(v) => self.val(v),
            Rhs::Read(p) => format!("read {}", self.place(p)),
            Rhs::Take(p) => format!("take {}", self.place(p)),
            Rhs::Call {
                callee, args, kind, ..
            } => format!(
                "{} {callee}({})",
                match kind {
                    Callee::Fn(_) | Callee::Bound => "fn".to_string(),
                    k => format!("{k:?}").to_lowercase(),
                },
                args.iter()
                    .map(|(a, c)| {
                        let a = match a {
                            Arg::Val(v) => self.val(v),
                            Arg::Place(p) => self.place(p),
                        };
                        format!("{c:?} {a}").to_lowercase()
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Rhs::Prim(op, vs, _) => format!(
                "prim {}({})",
                match op {
                    Op::Un(o) => format!("{o:?}").to_lowercase(),
                    Op::Bin(o) => format!("{o:?}").to_lowercase(),
                    Op::Conv(t) => format!("conv {t}"),
                    Op::Closure(_) => "closure".into(),
                },
                vs.iter()
                    .map(|v| self.val(v))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Rhs::Make(c, vs) => format!(
                "make {}({})",
                match c {
                    Ctor::Record(t, fs) => format!("{t} {{{}}}", fs.join(", ")),
                    Ctor::Array => "array".into(),
                    Ctor::Map => "map".into(),
                    Ctor::Try(t) => format!("{t}?"),
                    Ctor::Closure(t) => format!("closure {t:?}"),
                },
                vs.iter()
                    .map(|v| self.val(v))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn render_cancel(&self, r: &Rhs, depth: usize, out: &mut String) {
        if let Rhs::Call {
            awaits: Some(c), ..
        } = r
        {
            let pad = "  ".repeat(depth + 1);
            out.push_str(&format!("{pad}cancelled:\n"));
            self.render_stmts(&c.rows, depth + 2, out);
        }
    }

    fn render_stmts(&self, stmts: &[St], depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth);
        for s in stmts {
            match s {
                St::Let(n, r) => {
                    out.push_str(&format!("{pad}let {} = {}\n", self.spell(*n), self.rhs(r)));
                    self.render_cancel(r, depth, out);
                }
                St::Store {
                    place,
                    value,
                    old,
                    holes,
                    ..
                } => out.push_str(&format!(
                    "{pad}{} = {}  ({:?}{})\n",
                    self.place(place),
                    self.val(value),
                    old,
                    if holes.is_empty() {
                        String::new()
                    } else {
                        format!(" minus {holes:?}")
                    }
                )),
                St::Drop(n, _, _, _) => out.push_str(&format!("{pad}drop {}\n", self.spell(*n))),
                St::Row { name, holes, .. } => out.push_str(&format!(
                    "{pad}drop {} minus {:?}\n",
                    self.spell(*name),
                    holes
                )),
                St::If {
                    cond, then, els, ..
                } => {
                    out.push_str(&format!("{pad}if {}\n", self.val(cond)));
                    self.render_stmts(then, depth + 1, out);
                    out.push_str(&format!("{pad}else\n"));
                    self.render_stmts(els, depth + 1, out);
                }
                St::Loop { body: b, .. } => {
                    out.push_str(&format!("{pad}loop\n"));
                    self.render_stmts(b, depth + 1, out);
                }
                St::Block { body, .. } => {
                    out.push_str(&format!("{pad}{{\n"));
                    self.render_stmts(body, depth + 1, out);
                    out.push_str(&format!("{pad}}}\n"));
                }
                St::Break { .. } => out.push_str(&format!("{pad}break\n")),
                St::Continue { .. } => out.push_str(&format!("{pad}continue\n")),
                St::Return { value, is_try, .. } => out.push_str(&format!(
                    "{pad}return {}{}\n",
                    value.as_ref().map(|v| self.val(v)).unwrap_or_default(),
                    if *is_try { "  (?)" } else { "" }
                )),
                St::Switch {
                    on,
                    arms,
                    consuming,
                    ..
                } => {
                    out.push_str(&format!(
                        "{pad}switch {}{}\n",
                        self.val(on),
                        if *consuming { " (taken)" } else { "" }
                    ));
                    for a in arms {
                        out.push_str(&format!(
                            "{pad}  arm({})\n",
                            a.binds
                                .iter()
                                .map(|b| self.spell(*b))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                        self.render_stmts(&a.body, depth + 2, out);
                    }
                }
                St::Do { rhs: r, .. } => {
                    out.push_str(&format!("{pad}do {}\n", self.rhs(r)));
                    self.render_cancel(r, depth, out);
                }
                St::Trap => out.push_str(&format!("{pad}trap\n")),
                St::Check(c) => out.push_str(&format!("{pad}{}\n", self.check(c))),
            }
        }
    }
}

/// The core's statements folded into side tables keyed by AST node, as the
/// plan keys them, so an emitter walking the AST can look them up. Built once
/// per compile; `compiler/vyrn-cli/tests/all/coretables.rs` counts every row over
/// the corpus.
#[derive(Default, Clone, Debug)]
pub struct Facts {
    /// The `Expr::Field` node of an unnamed receiver the core releases after
    /// the read, and the holes the release walks around.
    pub receivers: NodeMap<Vec<String>>,
    /// `(match, arm) -> [(binder, holes, kind)]`: the payload binders the
    /// arm's body releases at its end. The kind is the binder type's release
    /// rule, which the interpreter needs; the compiled backends read the type.
    pub arms:
        std::collections::HashMap<(NodeId, u32), Vec<(String, Vec<String>, Option<DropKind>)>>,
    /// The store statements and whether each releases its old value: a
    /// `St::Store`'s `releases` at a [`Site::Node`]. An absent site has no
    /// answer here, and a reader falls back to the plan.
    pub stores: NodeMap<bool>,
    /// The stores the core stands down at whatever the judgment says: the
    /// value hands the place back (`xs = xs.push(v)`), or the place owns no
    /// heap (`w = 2`). No emitter reads it (`stores` folds both in); the
    /// corpus test uses it to check that every plan row is either released
    /// or stood down.
    pub stood_down: NodeSet,
    /// The statement-position calls whose unbound owned result the core
    /// releases: a `St::Drop` at the statement's [`Site::Node`].
    pub discarded: NodeSet,
    /// The `for x in consume xs` loops that release their container where the
    /// loop ends: a `St::Drop` of a `for_consume` name at the loop's
    /// [`Site::Node`]. No row names this release, and it excludes an exit row
    /// for the container.
    pub loop_gives_back: NodeSet,
    /// The `for` statements whose container release frees the buffer alone
    /// ([`Body::loop_buffers`]), keyed by the loop's node. The release is a
    /// placed row at the loop, or [`Facts::loop_gives_back`].
    pub loop_buffer_only: NodeSet,
    /// The call-argument nodes whose temporary the caller releases after the
    /// call ([`NameInfo::arg_drop`]).
    pub arg_drops: NodeSet,
    /// Per join node, the `(name, edge, holes)` releases one edge owes
    /// because another edge took the name: a `St::Drop` at
    /// a [`Site::Edge`].
    pub edges: NodeMap<Vec<EdgeRow>>,
    /// The receivers a callee allocated ([`NameInfo::receiver_malloc`]). An
    /// emitter still asks its own region depth.
    pub receiver_malloc: NodeSet,
    /// Per `match`, `if let` or `?` node: whether the construct took its
    /// scrutinee ([`St::Switch`]'s `consuming`). An absent site has no
    /// answer here.
    pub consuming: NodeMap<bool>,
    /// The `match`, `if let` or `?` nodes that own the boxes their binders
    /// come out of ([`St::Switch`]'s `owns`, `vyrn_lower::core::Builder::owns_boxes`).
    pub owns_scrutinee: NodeSet,
}

pub fn count_reads(ss: &[St], out: &mut [u32]) {
    // A release reads the name, so the name holds a place until then. A
    // release row (`St::Row`) and a place's names are not counted.
    for (s, _) in rows(ss).filter(|(s, _)| !matches!(s, St::Row { .. })) {
        s.operands(&mut |v, u| {
            if let (Val::Name(n), Use::Read | Use::Hand | Use::Release) = (v, u) {
                out[n.index()] += 1;
            }
        });
    }
}

/// Every name a statement names, itself and everything under it: what it binds
/// and what it reads.
pub fn names_in(s: &St, out: &mut Vec<Name>) {
    for (r, _) in s.rows() {
        r.operands(&mut |v, _| {
            if let Val::Name(n) = v {
                out.push(*n);
            }
        });
    }
}
