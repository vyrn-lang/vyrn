//! Abstract syntax tree for Vyrn source.

/// The internal name of a `panic` stamped with its file: `@panicAt(msg, "file")`.
/// The lowering appends the call's line to the site.
///
/// The loader stamps every `panic`, because only it knows both the file and the
/// line. `@` does not lex, so no source can write this call; the same reason
/// [`crate::project::ELEM`] is spelled `@slot`.
pub const PANIC_AT: &str = "@panicAt";

/// The name of the last parameter of a std function that reports its
/// caller's line ([`Function::caller_line`]): `assert(c, callerLine)`.
pub const CALLER_LINE: &str = "callerLine";

/// A name the tree and the stored rows hold. A clone shares the text, so it
/// never allocates, and a name moves between threads.
#[derive(Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(std::sync::Arc<str>);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for Name {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&*self.0, f)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Name {
        Name(s.into())
    }
}

impl From<String> for Name {
    fn from(s: String) -> Name {
        Name(s.into())
    }
}

impl From<&String> for Name {
    fn from(s: &String) -> Name {
        Name(s.as_str().into())
    }
}

impl From<std::sync::Arc<str>> for Name {
    fn from(s: std::sync::Arc<str>) -> Name {
        Name(s)
    }
}

impl From<Name> for String {
    fn from(n: Name) -> String {
        n.0.to_string()
    }
}

impl From<&Name> for String {
    fn from(n: &Name) -> String {
        n.0.to_string()
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        *self.0 == *other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        *self.0 == **other
    }
}

impl PartialEq<String> for Name {
    fn eq(&self, other: &String) -> bool {
        *self.0 == **other
    }
}

impl PartialEq<Name> for str {
    fn eq(&self, other: &Name) -> bool {
        *self == *other.0
    }
}

impl PartialEq<Name> for &str {
    fn eq(&self, other: &Name) -> bool {
        **self == *other.0
    }
}

impl PartialEq<Name> for String {
    fn eq(&self, other: &Name) -> bool {
        **self == *other.0
    }
}

/// Returns whether a call name is a `panic`, stamped or not.
///
/// Both spellings stay live: the single-file `analyze` path the LSP uses never
/// runs the loader, so its `panic` calls are unstamped.
pub fn is_panic(name: &str) -> bool {
    name == "panic" || name == PANIC_AT
}

/// A map from nodes. Every pass asks one at every node, so it hashes quickly.
pub type NodeMap<V> = crate::hash::QuickMap<NodeId, V>;
pub type NodeSet = std::collections::HashSet<NodeId, crate::hash::Quickly>;

/// Names one syntax node for the side tables that passes key by node.
///
/// An id is the node's unit and its index in that unit. [`Program::number`]
/// makes each declaration it walks a unit, in declaration order, and numbers
/// a unit's nodes from 1 in pre-order. So an edit inside one unit renumbers no
/// other, and no numbered node is [`NodeId::NONE`]. An id survives a clone and
/// a move of the tree. It is a storage index, never an order, so it has no
/// `Ord`. A projection expansion is not in the program: [`crate::project`]
/// numbers it in its site's [`NodeId::expansion_unit`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NodeId {
    unit: u32,
    local: u32,
}

impl NodeId {
    /// No node: the site of a row the core synthesizes.
    pub const NONE: NodeId = NodeId { unit: 0, local: 0 };

    /// The first unit of the expansion range, above every program's own units.
    pub const EXPANDED: u32 = 1 << 31;

    /// The unit the expansions anchored at this node are numbered in: its own
    /// unit's image in the expansion range. An expansion's node maps to its
    /// own unit, so a nested site shares its outer site's unit.
    pub fn expansion_unit(self) -> u32 {
        Self::EXPANDED | self.unit
    }

    /// The unit bit of the ids [`NodeId::made`] answers, below the expansion range
    /// and above every program's own units.
    const MADE: u32 = 1 << 30;

    /// The key of the value the core makes beside this node, which no node has.
    pub fn made(self) -> NodeId {
        self.in_unit(self.unit | Self::MADE)
    }

    /// Whether [`NodeId::made`] answered this key.
    pub fn is_made(self) -> bool {
        self.unit & Self::MADE != 0
    }

    /// The unit the node was numbered in ([`Numbering::unit`]).
    pub fn unit(self) -> u32 {
        self.unit
    }

    /// The node's number within its unit.
    pub fn local(self) -> u32 {
        self.local
    }

    /// The same node of its body numbered as unit `unit`. A body's local
    /// numbering depends on its text alone.
    pub fn in_unit(self, unit: u32) -> NodeId {
        NodeId { unit, ..self }
    }
}

/// Names one function for the tables keyed by function: an index into
/// `vyrn_lower::World`'s function rows, never reused within one World.
/// [`Program::source_id`] numbers the source bodies, `Program::functions[i]`
/// first as `FnId(i)`; the lowering numbers its instances and lambda frames
/// after them. A storage index, never an order, so it has no `Ord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u32);

impl FnId {
    /// The id of row `i`.
    ///
    /// # Panics
    ///
    /// Past `u32::MAX` rows, more functions than a program's memory holds.
    pub fn nth(i: usize) -> FnId {
        FnId(u32::try_from(i).expect("more than u32::MAX functions"))
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One source body of a linked program, by its position in its own list.
/// [`Program::source_id`] numbers it. Stable when synthesis appends
/// functions, which the id of every body after the functions is not, so the
/// checker records a read against this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceBody {
    /// `Program::functions[i]`.
    Fn(u32),
    /// The `i`th `impl` projection, in [`crate::project::all`] order.
    Place(u32),
    /// `Program::tests[i]`.
    Test(u32),
    /// `Program::benches[i]`.
    Bench(u32),
    /// The initializer of `Program::globals[i]`.
    Global(u32),
    /// The check of `Program::type_decls[i]`: its base, the types it names
    /// and its predicate.
    TypeDecl(u32),
}

/// Names one declaration of a linked program: its kind and its position in
/// that kind's list, which the loader fixes when it links. A function's
/// index is its [`FnId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeclId {
    pub kind: DeclKind,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeclKind {
    /// `Program::functions`.
    Fn,
    /// `Program::type_decls`.
    Type,
    /// `Program::globals`.
    Global,
    /// `Program::protocols`.
    Protocol,
}

impl DeclId {
    /// Declaration `i` of `kind`.
    ///
    /// # Panics
    ///
    /// Past `u32::MAX` declarations of one kind.
    pub fn nth(kind: DeclKind, i: usize) -> DeclId {
        let index = u32::try_from(i).expect("more than u32::MAX declarations");
        DeclId { kind, index }
    }

    pub fn index(self) -> usize {
        self.index as usize
    }
}

/// What one name lookup read: the declaration it found, or the scope and
/// name it missed in. A miss is a dependency too: a declaration of that name
/// turns it into a hit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Decl(DeclId),
    Miss(ScopeId, String),
}

/// Where a lookup that missed looked: the reading module, `None` for the
/// root. Every table a lookup records is module-scoped, so no block path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ScopeId {
    pub module: Option<Name>,
}

/// Names one protocol member: `Program::protocols[protocol].methods[member]`,
/// or from `protocols.len()` on a prelude protocol's ([`Program::protocol_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MethodId {
    pub protocol: u32,
    pub member: u32,
}

/// A node's slot for its [`NodeId`], [`NodeId::NONE`] until numbered, the
/// 1-based column of the name the node spells, 0 when a desugar built it, and
/// where the node starts and ends. Any two slots compare equal, so two trees compare by
/// structure alone. `{:?}` prints every slot alike, so a fingerprint over a
/// tree's debug text ignores ids too; `{:#?}` prints the id as `#unit.local`.
#[derive(Clone, Copy, Default)]
pub struct Id(pub NodeId, u32, Start, Start);

/// The 1-based line and column of a node's first token. The parser gives it
/// to every node it builds, and [`Numbering`] gives a node a desugar built
/// its parent's, the construct it stands for. Only a node synthesized outside
/// any parsed construct, such as a function the loader writes, starts at
/// `(0, 0)`. As an end, the line and column just past an expression's last
/// token, `(0, 0)` for a node the parser did not build.
#[derive(Clone, Copy, Default)]
struct Start {
    line: u32,
    col: u32,
}

impl Id {
    /// The slot a node is built with.
    pub const NEW: Id = Id(
        NodeId::NONE,
        0,
        Start { line: 0, col: 0 },
        Start { line: 0, col: 0 },
    );

    /// The slot of a node whose name is spelled at column `col`.
    pub fn at(col: usize) -> Id {
        Id(NodeId::NONE, col as u32, Start::default(), Start::default())
    }

    /// The slot of the node numbered `node`, which spells no name.
    pub fn of(node: NodeId) -> Id {
        Id(node, 0, Start::default(), Start::default())
    }

    /// The column of the name the node spells, 0 for none.
    pub fn col(self) -> usize {
        self.1 as usize
    }

    /// The line and column the node starts at; `(0, 0)` for a node synthesized
    /// outside any parsed construct.
    pub fn start(self) -> (usize, usize) {
        (self.2.line as usize, self.2.col as usize)
    }

    /// The slot of a node that starts at `at` and spells no name.
    pub fn started(at: (usize, usize)) -> Id {
        let mut id = Id::NEW;
        id.starts(at);
        id
    }

    /// Sets where the node starts, unless it has a start already.
    pub fn starts(&mut self, (line, col): (usize, usize)) {
        if self.2.line == 0 {
            self.2 = Start {
                line: line as u32,
                col: col as u32,
            };
        }
    }

    /// The line and column just past the node's last token; `(0, 0)` for a node the parser
    /// did not build.
    pub fn end(self) -> (usize, usize) {
        (self.3.line as usize, self.3.col as usize)
    }

    /// Sets where the node ends, unless it has an end already.
    pub fn ends(&mut self, (line, col): (usize, usize)) {
        if self.3.line == 0 {
            self.3 = Start {
                line: line as u32,
                col: col as u32,
            };
        }
    }
}

impl PartialEq for Id {
    fn eq(&self, _: &Id) -> bool {
        true
    }
}

impl std::fmt::Debug for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if f.alternate() {
            write!(f, "#{}.{}", self.0.unit, self.0.local)
        } else {
            f.write_str("_")
        }
    }
}

/// The `{:?}` text of `x` with the number of every `line` and `col` field
/// and the value of every `doc` field outside a string literal left out.
/// With [`Id`]'s text, two trees that differ only in where they sit or in
/// their doc comments print alike, so a fingerprint over it keys what a check
/// reads.
pub fn unplaced(x: &impl std::fmt::Debug) -> String {
    use std::fmt::Write as _;
    let mut w = Unplaced::new(String::new(), None);
    let _ = write!(w, "{x:?}");
    w.out
}

/// [`unplaced`] with every `line` number written less `base` and every `col`
/// number kept: two trees that differ only in which line they start on,
/// `base`, write alike.
pub(crate) fn unplaced_under(x: &impl std::fmt::Debug, base: usize) -> String {
    use std::fmt::Write as _;
    let mut w = Unplaced::new(String::new(), Some(base));
    let _ = write!(w, "{x:?}");
    w.out
}

/// A writer that passes the `{:?}` text of a tree to `out` with the value of
/// every `doc` field outside a string literal left out, and the number of
/// every `line` field but 0 written less `base`, or with `base` `None` left
/// out with every `col` number. Two trees that differ only in their doc comments
/// and in which line they start on write alike under their first lines. The
/// AST has no `char` field, so a `"` always opens or closes a literal; a
/// `doc` value is `None` or `Some("..")`, so it ends at the next `,` or `}`
/// outside one; and the text ends in no number.
pub(crate) struct Unplaced<W> {
    out: W,
    base: Option<usize>,
    quoted: bool,
    escaped: bool,
    doc: bool,
    /// The `line` (`true`) or `col` number being read, and its digits so far.
    number: Option<(bool, usize)>,
    /// The last eight bytes written, the newest lowest; a byte past ASCII is
    /// `0xFF`.
    tail: u64,
}

impl<W: std::fmt::Write> Unplaced<W> {
    pub(crate) fn new(out: W, base: Option<usize>) -> Unplaced<W> {
        Unplaced {
            out,
            base,
            quoted: false,
            escaped: false,
            doc: false,
            number: None,
            tail: 0,
        }
    }

    fn ends(&self, s: &[u8]) -> bool {
        let packed = s.iter().fold(0u64, |t, b| t << 8 | *b as u64);
        self.tail & (u64::MAX >> (64 - 8 * s.len())) == packed
    }
}

impl<W: std::fmt::Write> std::fmt::Write for Unplaced<W> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            if let Some((line, n)) = &mut self.number {
                if let Some(d) = c.to_digit(10) {
                    *n = *n * 10 + d as usize;
                    continue;
                }
                match (*line, self.base) {
                    // A node the parser made up, as the binder of a `??`, is on
                    // line 0 wherever its body stands.
                    (true, Some(b)) if *n > 0 => write!(self.out, "{}", n.wrapping_sub(b))?,
                    (true, Some(_)) => self.out.write_str("made")?,
                    (false, Some(_)) => write!(self.out, "{n}")?,
                    (_, None) => {}
                }
                self.number = None;
            }
            let open = !self.quoted;
            match c {
                _ if self.escaped => self.escaped = false,
                '\\' if self.quoted => self.escaped = true,
                '"' => self.quoted = !self.quoted,
                _ => {}
            }
            if self.doc && !(open && matches!(c, ',' | '}')) {
                continue;
            }
            self.doc = false;
            self.out.write_char(c)?;
            self.tail = self.tail << 8 | if c.is_ascii() { c as u64 } else { 0xFF };
            if c == ' ' && open {
                if self.ends(b" line: ") {
                    self.number = Some((true, 0));
                } else if self.ends(b" col: ") {
                    self.number = Some((false, 0));
                }
                self.doc = self.ends(b" doc: ");
            }
        }
        Ok(())
    }
}

/// The stored rows a program's given bodies stand for: `vyrn_lower::stdrows`
/// writes and reads them, and the frontend only carries them. They follow
/// from the program's module hashes, so every two compare equal and print
/// alike, as [`crate::session::SessionRef`]s do.
#[derive(Clone, Default)]
pub struct GivenRef(pub Option<std::sync::Arc<dyn GivenRows>>);

/// What the frontend reads of the stored rows: the generation fence's row of
/// a given function. `vyrn_lower::stdrows::Given` implements it.
pub trait GivenRows: std::any::Any + Send + Sync {
    /// The fence row of the given function linked as `name`.
    fn fenced(&self, name: &str) -> Option<&crate::checker::Fenced>;
}

impl GivenRef {
    /// The fence row of the given function linked as `name`; `None` for a
    /// program no load gave a body.
    pub fn fenced(&self, name: &str) -> Option<&crate::checker::Fenced> {
        self.0.as_deref()?.fenced(name)
    }
}

impl std::fmt::Debug for GivenRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GivenRef")
    }
}

impl PartialEq for GivenRef {
    fn eq(&self, _: &GivenRef) -> bool {
        true
    }
}

/// A whole program. `main` is the entry point.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// Consumed by the loader, which links every imported module into this
    /// program; no later stage sees them.
    pub imports: Vec<ImportDecl>,
    pub type_decls: Vec<TypeDecl>,
    /// The `intrinsic type` declarations of this module's own parse; a link
    /// keeps none.
    pub intrinsic_types: Vec<IntrinsicType>,
    pub functions: Vec<Function>,
    /// The `intrinsic fn` declarations the link bound
    /// ([`Function::is_intrinsic`]); `None` for a program no link bound, which
    /// reads the compiler's copy ([`Program::intrinsics`]). No pass lowers or
    /// emits one.
    pub intrinsics: Option<Vec<Function>>,
    pub protocols: Vec<ProtocolDecl>,
    /// Comptime-only: a contract reaches the emitted program only through the
    /// `contractOf(Name)` reflection literal.
    pub contracts: Vec<ContractDecl>,
    pub impls: crate::types::Impls,
    /// Module-state bindings, root module only. Initialized once, in declaration
    /// order, before `main`.
    pub globals: Vec<GlobalDecl>,
    /// Whether a `Map` type or literal may be keyed by a type other than a
    /// built-in one. Such a key's implied `hash` ([`crate::implied`]) is
    /// found after the load has read the names a program spells, so the load
    /// reaches what it calls.
    pub keyed: bool,
    /// Each protocol this module's own parse wrote in an `any P`, as it spelled
    /// it; a link keeps none.
    pub anys: std::collections::BTreeSet<String>,
    /// The name of each intrinsic type and float type this module's own parse wrote, a map
    /// literal's `Map` included; a link keeps none.
    pub heads: std::collections::BTreeSet<&'static str>,
    /// Where the clauses write a word ([`crate::core::check::word`]), by `(line, col)`:
    /// an editor takes none of them for a declared function's name.
    pub words: Vec<(usize, usize)>,
    /// Kept out of `functions`, so a shipped binary contains no tests and the
    /// string pool and regex collection skip them. See [`NamedBlock`].
    pub tests: Vec<NamedBlock>,
    /// Kept out of `functions`, like [`Program::tests`]. `vyrn bench` lowers
    /// them to functions and a synthesized harness `main`.
    pub benches: Vec<NamedBlock>,
    /// The root module's theorems, kept out of `functions`: a theorem emits
    /// no code.
    pub theorems: Vec<Theorem>,
    /// The imported modules' theorems, each with its module: a tactic that
    /// cites one has it proved then, so no check proves one no proof cites.
    pub lemmas: Vec<Theorem>,
    /// The theorems whose two sides run, each side as a function a build may put
    /// in the place of the other. Empty but where a host emits.
    pub swaps: Vec<Swap>,
    /// The theorems each module's imports name, which its tactics cite by
    /// the name the import binds. Empty for a program no load linked.
    pub theorem_imports: std::sync::Arc<[TheoremImport]>,
    /// The module of std/logic where the link holds it, as a declaration's
    /// `module` spells it: `Some(None)` where it is the root. A type it
    /// declares exists only in proofs ([`Program::logic_only`]).
    pub logic: Option<Option<Name>>,
    /// The paths of `export module to "a", "b"`: the only modules that may import this one.
    pub module_to: std::sync::Arc<[String]>,
    /// The line of `export module to`.
    pub module_to_line: usize,
    /// The linked modules of [`crate::loader::INSTANCE_STATE`], as a
    /// declaration's `module` spells them. Each instance keeps their module
    /// state for itself, so a `--workers` handler may use it.
    pub instance_state: std::sync::Arc<[Name]>,
    /// The number of units [`Program::number`] and
    /// [`Program::number_appended`] gave.
    pub units: u32,
    /// What the program is compiled as, beyond an ordinary build.
    pub host: Host,
    /// `module key -> content hash` for every module the loader parsed into
    /// this program but the root, whose declarations name no module. The
    /// kernel's judgment memo and the checker's per-body reuse key a body on
    /// it ([`crate::movecheck::Judgments`]). Empty for a program no load
    /// linked.
    /// Ordered, because a generator program's `Debug` text keys its compiled
    /// module (`vyrn_genwasm`).
    pub module_hashes: std::collections::BTreeMap<String, String>,
    /// The projection expansions every pass over this program reads. The
    /// loader stamps the load's; a parsed program has an unshared one.
    pub expansions: std::sync::Arc<crate::project::Expansions>,
    /// How a sentence spells a declaration the loader renamed apart.
    pub spellings: std::sync::Arc<Spellings>,
    /// The linked names of `std/sorting`'s compiler-known declarations, which
    /// the loader records at the link.
    pub orders: crate::order::Names,
    /// Each function's orders over its `Order` type parameters, as it
    /// writes them: every instance of the function answers that each
    /// compares one type ([`crate::order::Order::instance`]).
    pub param_orders: std::collections::HashMap<String, Vec<crate::order::Order>>,
    /// The modules the manifest's `proved` key names, by module key (`None`
    /// for the root). Every check of a body in one must be proved.
    pub proved: std::collections::BTreeSet<Option<Name>>,
    /// The impls the project's `vyrn.lock` records its proved modules
    /// proved ([`crate::proved::ROW`]), as the protocol and the linked type
    /// key, for the types this program declares: a module the program does
    /// not load still meets a clause's bound by them.
    pub proved_impls: std::collections::BTreeSet<(String, String)>,
    /// The modules that export a `gen fn` and reflect a module, so a record
    /// one declares may annotate what a reflection lists. The link names them
    /// where the program holds an annotation.
    pub reflectors: std::collections::BTreeSet<Name>,
    /// The session of the host that analyses this program. The loader stamps
    /// the load's; a parsed program has none.
    pub session: crate::session::SessionRef,
    /// The stored rows of the [`Body::Given`] functions, read before the
    /// check, which every analysis of the program and of a host's program
    /// built from it reads; the generation fence reads a given body's row here.
    pub given: GivenRef,
    /// The modules whose unreached functions the load dropped: every `std/`
    /// module but the root. `None` where the load dropped nothing, as a
    /// generator's own load does. An emitted
    /// module runs a function of one only where an entry calls it
    /// (`vyrn_lower::World::runs`).
    pub lazy: Option<std::sync::Arc<std::collections::BTreeSet<String>>>,
    /// The first cases of its `any P` types, in order ([`crate::held::States::entered`]).
    pub entered: Box<[crate::any::Entry]>,
    /// What the load that linked the program found of each file a cache
    /// entry records, which its check's entries go on from. Empty for a
    /// program no load linked.
    pub seen: crate::loader::Seen,
    /// The std modules a stateful row of which the load could not give for
    /// want of a fresh closed entry (`loader::read_closed`): their own loads
    /// write one (`vyrn_lower::stdrows`). Empty for a program no load linked.
    pub unclosed: std::collections::BTreeSet<String>,
    /// The island types of the program's written parsers, each under its
    /// linked name. Empty for a program no load linked.
    pub islands: std::sync::Arc<[crate::gen::Island]>,
    /// The module key of each [`crate::prelude::TYPE_HOMES`] type key whose home
    /// the load linked. A declared type's home is its [`TypeDecl::module`].
    pub homes: std::collections::BTreeMap<String, String>,
}

/// What a program is compiled as, beyond an ordinary build. A flag only
/// enables names; nothing reads it to refuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Host {
    /// A generator host: the program the engine compiles to run a `gen fn`
    /// as wasm. Its functions have `is_gen` cleared, so this flag marks the
    /// whole program as generation code. `vyrn_genwasm::prepare` sets it.
    pub gen: bool,
    /// A test host: the program `vyrn test` and `vyrn bench` compile, whose
    /// functions are lifted `test` and `bench` bodies. It enables test-only
    /// names such as `assert`.
    pub test: bool,
    /// Whether the module counts how often each line runs (`vyrn test --coverage`).
    pub cover: bool,
    /// Whether no device runs a kernel, and the CPU computes each result: the module is for a
    /// page, and a host of its devices calls a foreign library no page gives
    /// (`vyrn_lower::sends::place_in_page`).
    pub no_device: bool,
}

/// A `test "name" { body }` or `bench "name" { body }` declaration.
///
/// Both are checked as a Unit-returning function body under an unspellable name
/// (`test@<index>`, `bench@<index>`), so every body analysis applies unchanged.
/// The keyword decides the [`Program`] field, and the field decides which
/// subcommand runs it. Only the root module's blocks are parsed, checked and
/// run; an imported module's are skipped unparsed ([`crate::parser::parse_imported`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedBlock {
    /// The string literal after `test` or `bench`. Unique per file.
    pub name: String,
    /// Timed under `vyrn bench`, run once under `--check`.
    pub body: Block,
    pub doc: Option<String>,
    pub line: usize,
    /// Whether annotations mark it, so its body states its plan where
    /// `std/test`'s `planning` asks for it.
    pub marked: bool,
}

/// A theorem that two calls are equal, with each side as the body of a function
/// over the theorem's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    pub theorem: Name,
    /// The theorem's module, `None` for the root.
    pub module: Option<Name>,
    pub line: usize,
    pub sides: [FnId; 2],
    /// Whether this build proved it.
    pub proved: bool,
}

impl Swap {
    /// What the name of each side ends with, after the theorem's.
    pub const ENDS: [&'static str; 2] = ["@left", "@right"];
}

/// `theorem name<T>(params) where claim { tactics }`: a statement over the
/// parameters, proved in the logic by its tactics.
#[derive(Debug, Clone, PartialEq)]
pub struct Theorem {
    pub name: Name,
    pub type_params: Vec<TypeParam>,
    /// The protocols each type parameter implements: `theorem t<K: Eq>`.
    pub type_bounds: Bounds,
    pub params: Vec<Param>,
    pub claim: Expr,
    pub tactics: Vec<TacticAt>,
    /// Whether the logic takes it with no proof: an `intrinsic theorem`,
    /// which only a std module declares.
    pub is_intrinsic: bool,
    /// Whether another module may import it, as a function's.
    pub exported: bool,
    /// The modules `export to` names; empty for every module.
    pub export_to: std::sync::Arc<[String]>,
    /// The type an impl proves a protocol's theorem of, which `Self`
    /// names; `None` for a theorem written on its own.
    pub of: Option<Type>,
    /// The protocol's module where an impl left the proof to its protocol's
    /// tactics, which cite what that module may; `None` where `module` wrote
    /// them.
    pub given_by: Option<Option<Name>>,
    /// `None` for the root module. Set by the loader.
    pub module: Option<Name>,
    pub doc: Option<String>,
    pub line: usize,
    pub col: usize,
    /// The line and column its statement ends at, before its tactics.
    pub stated: (usize, usize),
    /// The line and column its last token ends at.
    pub end: (usize, usize),
}

/// A theorem an import of `into` names: `import { name as local } from
/// "from"`, or `local` is `ns.name` under `import * as ns`. A module is spelled
/// as a declaration's `module` spells it.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct TheoremImport {
    pub into: Option<Name>,
    pub local: String,
    pub from: Option<Name>,
    pub name: String,
}

/// `theorem name { tactics }` in an impl: the proof of the theorem `name`
/// its protocol states, of the impl's type.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplProof {
    pub name: String,
    /// Whether the protocol's own tactics are the proof.
    pub given: bool,
    pub tactics: Vec<TacticAt>,
    pub line: usize,
    pub col: usize,
}

/// A tactic and where it is written: from its word to its last token's end,
/// as the lexer places tokens.
#[derive(Debug, Clone, PartialEq)]
pub struct TacticAt {
    pub tactic: Tactic,
    pub from: crate::gen::Pos,
    pub to: crate::gen::Pos,
}

/// One tactic of a theorem; each names the logic's step of the same name
/// (`vyrn_prove::Tactic`).
#[derive(Debug, Clone, PartialEq)]
pub enum Tactic {
    Intro(Vec<String>),
    Exact(Expr),
    Apply(Expr),
    Rw(Vec<Expr>),
    Simp(Vec<Expr>),
    Ring,
    Rfl,
    Omega,
    /// Closes a body's goal from its premises and their products.
    Bounds,
    Decide,
    /// `turns`: reads a loop over an array by what holds at the head of each
    /// turn.
    Turns,
    Induction(String, Vec<TacticArm>),
    /// Splits on a hypothesis by its name, or on a proposition.
    Cases(Expr, Vec<TacticArm>),
}

/// `Ctor(fields), hyps => tactics`: one constructor's arm of `induction` or
/// `cases`, its fields' names and then its induction hypotheses', written
/// from `from` to `to` as a [`TacticAt`] is.
#[derive(Debug, Clone, PartialEq)]
pub struct TacticArm {
    pub ctor: String,
    pub names: Vec<String>,
    pub tactics: Vec<TacticAt>,
    pub from: crate::gen::Pos,
    pub to: crate::gen::Pos,
}

/// The call a tagged template's hole desugars to: it boxes a scalar as a `Value`, and
/// any other type as what its `Show` renders.
pub const TAG_VALUE: &str = "@value";

/// The one call a `vyrn"..."` quote desugars to:
/// `@codeQuote(n, key, part_0, line_0, col_0, [hole, glued, indent, line, from, to,
/// part, line, col]...)`, with all `n` parts, empty ones too, and a hole between each
/// pair. A part is its text and where it starts in its module; a hole is its value,
/// `1` when it touches a word character, the text a splice writes after each
/// newline (its line's leading whitespace, then the comment prefix when it stands
/// in a comment) and its line and columns. The parser writes the call without `key`; the loader inserts
/// the module's key, the parts' author, at index 1 ([`Quote::of`] reads either).
pub const QUOTE: &str = "@codeQuote";

/// Where a quote call's arguments sit (see [`QUOTE`]).
#[derive(Clone, Copy)]
pub struct Quote {
    parts: usize,
    /// `1` once the loader inserted the key, else `0`.
    keyed: usize,
}

impl Quote {
    /// The layout of a quote call of `len` arguments whose first, its part
    /// count, is `n`, with or without its key; `None` for any other shape.
    pub fn of_count(n: i64, len: usize) -> Option<Self> {
        let parts = usize::try_from(n).ok().filter(|p| *p >= 1)?;
        let keyed = len.checked_sub(9 * parts - 5).filter(|k| *k <= 1)?;
        Some(Quote { parts, keyed })
    }

    /// The layout of the quote call `args` hold.
    pub fn of(args: &[Expr]) -> Option<Self> {
        match args.first() {
            Some(Expr::Int(n, _)) => Self::of_count(*n, args.len()),
            _ => None,
        }
    }

    /// The index of the module key, once the loader inserted it.
    pub fn key(&self) -> Option<usize> {
        (self.keyed == 1).then_some(1)
    }

    /// The number of parts; one more than the holes.
    pub fn parts(&self) -> usize {
        self.parts
    }

    /// The index of part `i`'s text; its line and column follow.
    pub fn part(&self, i: usize) -> usize {
        1 + self.keyed + 9 * i
    }

    /// The index of hole `i`'s value; glued, indent, line, from and to follow.
    pub fn hole(&self, i: usize) -> usize {
        4 + self.keyed + 9 * i
    }
}

/// The builtin generation-only types a compiled generator holds as an `i64`
/// handle into the host's code arena: `Code`, and `Name`, which only `name(s)`
/// makes. The link renames a user's own type of the name apart.
pub fn is_gen_handle(name: &str) -> bool {
    matches!(name, "Code" | "Name")
}

/// A top-level module-state binding: `let [mut] name [: Type] = init`. It lives
/// for the whole program, is shared by every function, and is never dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalDecl {
    pub name: String,
    pub mutable: bool,
    /// `None` infers the type from the initializer.
    pub ty: Option<Type>,
    /// The checker refuses a call to an extern, a protocol method or a
    /// function of the same module, and a read of a later global. A function
    /// imported from another module is legal: its module initializes first.
    pub init: Expr,
    pub doc: Option<String>,
    /// `None` for the root module. Globals are root-only; the field keeps
    /// diagnostics uniform.
    pub module: Option<Name>,
    pub line: usize,
    /// `export setting name: Type = init`: a constant whose value a build may give
    /// ([`crate::settings`]).
    pub setting: bool,
    /// Set for a program that continues another ([`crate::loader::LoadOptions::held`]).
    /// The initializer of the root's is then a placeholder ([`crate::held::State::ty`]).
    pub held: Option<Held>,
}

/// Where the value of a module-state binding comes from when a program continues another,
/// as an entry of `vyrn repl` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// The program stores it once, from `main`.
    Fresh,
    /// A program before this one stored it.
    Kept,
}

/// One imported binding: `original`, bound locally as `alias` when written
/// `original as alias`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportName {
    pub original: String,
    pub alias: Option<String>,
    /// The 1-based column `original` is spelled at; 0 for a name no source
    /// spells.
    pub col: usize,
}

impl ImportName {
    pub fn bare(name: impl Into<String>) -> Self {
        ImportName {
            original: name.into(),
            alias: None,
            col: 0,
        }
    }
    /// Returns the name this binding has in the importing module: the alias if
    /// present, else the original.
    pub fn local(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.original)
    }
}

/// One `import` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDecl {
    /// Also holds `import type { .. }` (JSON Schema); the loader dispatches on
    /// the path's extension. Empty for a namespace import.
    pub names: Vec<ImportName>,
    /// `ns` in `import * as ns from ..`. The loader folds each `ns.member` to the
    /// foreign declaration's symbol, so no later stage knows namespaces.
    pub namespace: Option<String>,
    /// Whether it is an `import type { .. }`, which names no function.
    pub types: bool,
    pub source: ImportSource,
    /// The `import` keyword's line and column.
    pub line: usize,
    pub col: usize,
    /// The source's line and column: the specifier or the generator's name.
    pub source_at: (usize, usize),
}

/// The right-hand side of `import { .. } from <source>`.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportSource {
    /// A module specifier as written: relative (`./lib`), `std/name`, a manifest
    /// alias, or a remote specifier.
    Path(String),
    /// `from gen(args...)`: the loader runs the `gen fn` at compile time on
    /// constant `args` and links the returned `String` as a module.
    Generator {
        name: String,
        args: Vec<Expr>,
        line: usize,
    },
}

/// The name a function of `impl T { .. }` links under: `T.f`, with `T` the
/// type key the block's module spells. No source spells a `.` in a function
/// name, so a plain function never takes one.
pub fn owned_name(ty: &str, f: &str) -> String {
    format!("{ty}.{f}")
}

/// The type key and the function a name [`owned_name`] wrote holds, or
/// `None` for a plain function. The dot in `where$pUser.age`, the predicate of a
/// field's rule, belongs to the type's name ([`is_synthetic`]), and the one in
/// `Show$lib.Meter$show`, an impl's member, to a type a namespace names.
pub fn owner_of(name: &str) -> Option<(&str, &str)> {
    match name.starts_with(crate::ctor::PREFIX) {
        true => None,
        false => name.rsplit_once('.').filter(|(_, f)| !f.contains('$')),
    }
}

/// The function that a call of `f` with `n` arguments calls where `f` takes
/// more: it takes those `n`, and its body passes the next parameter's default. It
/// waits for `f` where `f` waits.
/// The parser declares one for each parameter with a default, beside `f`. No
/// source spells an `@` in a name.
pub fn short_name(f: &str, n: usize) -> String {
    format!("{f}@{n}")
}

/// The function that answers what the `where` clause of `f` claims of `f` itself. The parser
/// declares it beside `f`, and nothing calls it: a build settles it.
pub fn claim_name(f: &str) -> String {
    format!("{f}@{CLAIM}")
}

const CLAIM: &str = "where";

/// The function whose clause `name` answers, where [`claim_name`] made it.
pub fn claimed(name: &str) -> Option<&str> {
    let (f, of) = name.rsplit_once('@')?;
    (!f.is_empty() && of == CLAIM).then_some(f)
}

/// The function whose defaults `name` passes or whose clause it answers, where [`short_name`]
/// or [`claim_name`] made it.
pub fn full_name(name: &str) -> Option<&str> {
    let (f, n) = name.rsplit_once('@')?;
    (!f.is_empty() && (n == CLAIM || n.bytes().all(|b| b.is_ascii_digit()))).then_some(f)
}

/// Reports whether `name` is a synthetic inline-refinement type, `Decl.field`.
/// The parser names it that way and the loader renames only the parent, so a `.`
/// marks it and a user type never holds one.
pub fn is_synthetic(name: &str) -> bool {
    name.contains('.')
}

/// The cases of a declared union of records, its parameters free.
#[derive(Debug, Clone, PartialEq)]
pub struct Cases {
    /// The members ([`crate::types::cases`]).
    pub members: Vec<Type>,
    /// Their sum, which [`crate::types::resolve`] reads the name as.
    pub sum: Type,
}

/// An `impl JsonForm for head`: a value of `head` is one of `form` in JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub head: Type,
    pub form: Type,
    /// The linked names of its members `toForm` and `ofForm`.
    pub to: String,
    pub of: String,
}

/// A named type: a refinement over a scalar (`base` with a `predicate`) or a
/// structural type such as a record or an enum.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDecl {
    pub name: String,
    pub exported: bool,
    /// As [`Function::export_to`].
    pub export_to: std::sync::Arc<[String]>,
    /// `None` for the root module. Set by the loader.
    pub module: Option<Name>,
    pub doc: Option<String>,
    pub type_params: Vec<TypeParam>,
    /// As [`Function::type_bounds`]: `K: Hashable` holds in the declaration, and
    /// each use of its name shows it.
    pub type_bounds: Bounds,
    pub base: Type,
    /// A predicate over the variable `value`.
    pub predicate: Option<Rules>,
    /// The part of the `where` clause that names only type parameters: what
    /// each use of the type holds its arguments to ([`crate::limits`]).
    pub limit: Option<Expr>,
    /// The members of the union this declaration names, each a validated
    /// scalar type, in source order; empty for any other declaration. Only
    /// `ctor::name_unions` fills it, before the checker, with `base` the
    /// members' base and `predicate` the `||` of their rules.
    pub members: Vec<Type>,
    /// The `///` docs on the fields of its outermost record and on its
    /// variants ([`TypeDecl::member_doc`]).
    pub member_docs: Vec<MemberDoc>,
    /// The annotations written on the declaration and on its members, in
    /// source order. A synthetic `Decl.field` holds none: its field's stay here.
    pub annotations: Vec<Annotation>,
    /// The fields of its outermost record that are not marked `export`: only
    /// its own module reads, writes or builds them. A declaration the
    /// compiler writes (a schema's, a codec's) has none.
    pub private_fields: Private,
    /// The part of a value that `x.length` reads in a clause: the one its
    /// `impl Length` member's result clause states the length equals, so
    /// `where value == self.data.length` gives `data.length`. `None` without
    /// such a clause. Only [`crate::ctor::measures`] sets it.
    pub measure: Option<String>,
    /// Whether a value type over a sibling field put its rule into
    /// `predicate` (`ctor::erase_values`): no build checks the rule, so a
    /// value the prover cannot show holds it is refused.
    pub proved: bool,
    /// The name its module wrote, where the link gave it another
    /// ([`TypeDecl::written`]).
    pub written: Option<String>,
    /// The cases of the union of records this declares. Only
    /// [`crate::types::decl_map`] sets it, so a program's own declarations hold
    /// `None` and none goes stale when a pass rewrites a member.
    pub sum: Option<Cases>,
    /// Whether an `impl Owned` states the release of this type. Only
    /// [`crate::types::decl_map`] sets it, as it does `sum`.
    pub released: bool,
    /// What a value of this type is in JSON, where an `impl JsonForm` states it. Only
    /// [`crate::types::decl_map`] sets it, as it does `sum`.
    pub form: Option<std::sync::Arc<Form>>,
    /// The library of another language that has the record this declares
    /// ([`crate::foreign::place`]).
    pub library: Option<String>,
    pub line: usize,
}

/// The `///` doc of the field `member` of a declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberDoc {
    pub member: String,
    pub doc: String,
}

/// The doc in `docs` of `member`.
pub fn doc_in<'a>(docs: &'a [MemberDoc], member: &str) -> Option<&'a str> {
    Some(&docs.iter().find(|d| d.member == member)?.doc)
}

/// The positions of a record's fields not marked `export`: the first 64 as
/// bits, so a declaration holds nothing on the heap for them, and any past
/// those by name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Private {
    bits: u64,
    rest: Vec<String>,
}

impl Private {
    /// Marks the field at `at`, written `name`, private.
    pub fn mark(&mut self, at: usize, name: &str) {
        match at {
            0..64 => self.bits |= 1 << at,
            _ => self.rest.push(name.to_string()),
        }
    }

    /// Whether the field at `at`, written `name`, is private.
    pub fn holds(&self, at: usize, name: &str) -> bool {
        match at {
            0..64 => self.bits & (1 << at) != 0,
            _ => self.rest.iter().any(|n| n == name),
        }
    }
}

impl TypeDecl {
    /// The name its module wrote: what JSON, a schema and a sentence say.
    pub fn written(&self) -> &str {
        self.written.as_deref().unwrap_or(&self.name)
    }

    /// Whether field `field` of the declaration's record is private to its
    /// module.
    pub fn private_field(&self, field: &str) -> bool {
        let Type::Record(fs) = &self.base else {
            return false;
        };
        (fs.iter().position(|f| f.name == field))
            .is_some_and(|i| self.private_fields.holds(i, field))
    }

    /// Whether code of `module` may name its private fields. A declaration with no module
    /// is the root's, which no module reads, or the prelude's, whose fields every module
    /// reads. Code a generator wrote reads as its own module, which a banner names.
    pub fn private_to(&self, module: Option<&str>) -> bool {
        let written = |m: Option<&str>| m.is_some_and(|m| m.contains("generated by "));
        let home = self.module.as_deref();
        home.is_none() || home == module || written(module) || written(home)
    }

    /// The first field of the declaration's record that is private to its
    /// module, if any.
    pub fn first_private_field(&self) -> Option<&str> {
        let Type::Record(fs) = &self.base else {
            return None;
        };
        (fs.iter().enumerate())
            .find(|(i, f)| self.private_fields.holds(*i, &f.name))
            .map(|(_, f)| f.name.as_str())
    }
}

/// `intrinsic type Name<T> { field: T, .. }`: a type the compiler supplies,
/// declared in the std module that is its home ([`crate::prelude::TYPE_HOMES`]).
/// Its spelling and operations stay the compiler's. Its fields, which the parser
/// skips, are its run-time layout: a test writes them into `prelude::layouts`.
#[derive(Debug, Clone, PartialEq)]
pub struct IntrinsicType {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    /// The `where` on its parameters, as [`TypeDecl::limit`] is.
    pub limit: Option<Expr>,
    pub exported: bool,
    pub doc: Option<String>,
    pub line: usize,
}

/// `@name`, `@name(args)` or `@Name { field: value }` before a type
/// declaration, a field of its outermost record, a variant, a function or a
/// parameter of one. It never changes the declaration it sits on.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    /// The field, variant or parameter it sits on; `None` for the declaration.
    pub member: Option<String>,
    /// What follows the `@`: a name ([`Expr::Var`], or [`Expr::Field`] through a
    /// namespace until the loader resolves it), a record literal
    /// ([`Expr::StructLit`]) or a call ([`Expr::Call`]).
    pub expr: Expr,
    /// Where the `@` is written.
    pub line: usize,
    pub col: usize,
    /// What the loader ran, where the name is an imported `gen fn`; `None`
    /// for a data annotation.
    pub generator: Option<AnnotationGen>,
}

/// The `gen fn` a generator annotation ran: its module's key and the names
/// of the parameters its arguments fill.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationGen {
    pub module: String,
    pub params: Vec<String>,
}

impl Annotation {
    /// The name the annotation resolves through, as the loader left it.
    pub fn name(&self) -> &str {
        match &self.expr {
            Expr::Var { name, .. } | Expr::StructLit { name, .. } | Expr::Call { name, .. } => name,
            _ => "",
        }
    }
}

impl TypeDecl {
    /// The `///` doc of the field or variant `member`.
    pub fn member_doc(&self, member: &str) -> Option<&str> {
        doc_in(&self.member_docs, member)
    }

    /// The type `value` holds in the predicate: the base of a refinement of a
    /// scalar. `None` for a declaration without a predicate or over a record.
    pub fn refined(&self) -> Option<&Type> {
        (self.predicate.is_some() && self.base.is_scalar()).then_some(&self.base)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    /// Whether it stands in memory in the order it is written, as each field of a record that
    /// another language declares ([`crate::foreign`]) does. Every other record is ordered by
    /// [`crate::layout`].
    pub placed: bool,
}

/// The text keys a type's symbols ([`crate::types::struct_key`]), so it says `placed` only of a
/// field that is.
impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("Field");
        out.field("name", &self.name).field("ty", &self.ty);
        if self.placed {
            out.field("placed", &true);
        }
        out.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnumVariant {
    pub name: String,
    /// Empty for a nullary variant.
    pub payload: Vec<Type>,
}

/// A protocol: a named set of method signatures. A type provides them with
/// `impl P for T`; a generic bounded by `<X: P>` may call them.
#[derive(Debug, Clone, PartialEq)]
pub struct ProtocolDecl {
    pub name: String,
    pub exported: bool,
    /// As [`Function::export_to`].
    pub export_to: std::sync::Arc<[String]>,
    /// `None` for the root module. Set by the loader.
    pub module: Option<Name>,
    pub doc: Option<String>,
    /// The protocols an implementer must also implement, as written:
    /// `protocol Ord: Eq` requires `Eq`, so a bound `T: Ord` grants `Eq`.
    pub requires: Vec<String>,
    /// Associated types, in declaration order. A method signature names one as
    /// a [`Type::Param`] that the implementing type binds. The type beside it
    /// is its default, `type Output = Self`: what an impl that neither binds
    /// nor shows it has, and what a bound on the protocol asks for.
    pub assoc: Vec<(String, Option<Type>)>,
    /// The associated types that are constants, `type Size: UInt32`, each with
    /// its integer type. [`ProtocolDecl::assoc`] holds their names too.
    pub sizes: Vec<(String, Type)>,
    /// Associated constants, `let SIZE: Int64`, in declaration order: each
    /// impl binds every one.
    pub consts: Vec<(String, Type)>,
    pub methods: Vec<MethodSig>,
    /// The theorems each impl proves, stated over `Self`; their tactics
    /// are empty.
    pub theorems: Vec<Theorem>,
    /// How members derive over a type's fields, for an impl that writes
    /// none: `impl Eq for P {}`.
    pub derives: Vec<Derive>,
    /// The operators its members are, `operator a < b => a.less(b)`: each as
    /// written and the call it stands for. Only the prelude's protocols state
    /// any ([`crate::prelude::OPERATORS`]).
    pub operators: Vec<(Expr, Expr)>,
    /// Whether it is the `JsonForm` of std/json/form, whatever the link calls it: its impls
    /// state the JSON of their types ([`Form`]). Only the loader sets it.
    pub json: bool,
    pub line: usize,
}

/// `derive m { .. }` in a protocol: how the member `m` folds over a record's
/// fields, or a variant's payload, for an impl that writes no members.
///
/// * `start(name, tag, count, named) => s`: the value the fold starts from; `name` is the
///   type's or the variant's name as a String, `tag` the variant's index (0 for
///   a record), `count` how many fields the fold takes, and `named` whether they
///   have names: a tuple's have none, nor does a tuple itself.
/// * `field(acc, a, b, name, at, of, named) => step`: the value after each field;
///   `acc` is the value so far, `a` the receiver's field, `b` the other
///   operand's for a member that takes one of `Self`'s type, `name` the
///   field's name, `at` its position, and `of`
///   the type's or variant's name.
/// * `stop if c`: read after each step, over the step's binders; when it
///   holds, the member returns the value so far.
/// * `finish(acc, count, named) => f`: what the member returns after the last field.
/// * `apart(a, b) => d`: for a member of two values, what it returns when
///   their variants differ, `a` and `b` their indexes.
///
/// Every binder list is optional from its end. A field whose type has one
/// value, as `kind: "circle"`, is no part of the fold.
#[derive(Debug, Clone, PartialEq)]
pub struct Derive {
    pub member: String,
    pub start: Clause,
    pub field: Clause,
    pub stop: Option<Expr>,
    pub finish: Option<Clause>,
    pub apart: Option<Clause>,
    pub line: usize,
}

/// One clause of a [`Derive`]: `(binders) => body`.
#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    pub binders: Vec<String>,
    pub body: Expr,
}

impl Derive {
    /// Adds every name the derivation's expressions spell to `out`: a derived
    /// member calls them, though no module spells its body.
    pub fn spelled<'a>(&'a self, out: &mut Vec<&'a str>) {
        let clauses = [&self.start, &self.field].into_iter();
        let clauses = clauses.chain(&self.finish).chain(&self.apart);
        for e in clauses.map(|c| &c.body).chain(&self.stop) {
            expr_spelled(e, out);
        }
    }
}

/// One method signature in a [`ProtocolDecl`]. `params` exclude the `self`
/// receiver.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodSig {
    pub name: String,
    /// Read by `vyrn doc` and LSP hover.
    pub doc: Option<String>,
    /// The receiver, `None` for a static member, which `F.wrap(x)` calls.
    pub recv: Option<Receiver>,
    /// The member's own type parameters, `map<A, B>`, and their bounds.
    pub type_params: Vec<TypeParam>,
    pub type_bounds: Bounds,
    pub params: Vec<Type>,
    /// Parallel to `params`: the names the clause and a call read.
    pub names: Vec<String>,
    /// Parallel to `params`. `movecheck` reads the discipline here, because the
    /// call site names the protocol member and cannot select the impl.
    pub param_caps: Vec<Capability>,
    /// Parallel to `params`: [`Param::effects`]. An impl member that states none
    /// has these, and one that states its own admits at least these.
    pub param_effects: Vec<Option<Vec<String>>>,
    pub ret: Type,
    /// `Some` for a projection requirement, satisfied by an impl's `places`
    /// member. The parser makes it equal to `recv`.
    pub result_cap: Option<Capability>,
    /// `where ..` after the result type, over `value`, `self` and the
    /// parameters. A prelude protocol's is read by the prelude's tables
    /// ([`crate::prelude::flows`]); a program protocol's becomes each impl
    /// member's result clause ([`crate::loader`]'s `member_clauses`).
    pub clause: Option<Rules>,
    /// The words of the `effects` clause: the most an impl's member may do. Empty without one.
    pub effects: Vec<String>,
    pub line: usize,
}

/// A protocol member's `self`. An impl demands at most its capability, and a
/// caller reads only it when the receiver is a bounded type parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Receiver {
    pub cap: Capability,
    /// `self: Self<A>` in a constructor protocol; `None` for a bare `self`,
    /// which is the impl's head.
    pub ty: Option<Type>,
}

/// The constructor a constructor protocol's member names as `Self<..>`:
/// `Self<A>` is `Type::App(Head::Param(SELF), [A])`.
pub const SELF: &str = "Self";

/// The name of [`Type::string`].
pub const STRING: &str = "String";

impl MethodSig {
    /// The capability a call demands of each argument, the receiver's first.
    pub fn caps(&self) -> Vec<Capability> {
        (self.recv.iter().map(|r| r.cap))
            .chain(self.param_caps.iter().copied())
            .collect()
    }

    /// The receiver's capability; `read` for a static member, which has none.
    pub fn recv_cap(&self) -> Capability {
        self.recv.as_ref().map_or(Capability::Read, |r| r.cap)
    }

    /// Every type the signature spells: the receiver's, each parameter's and
    /// the result's.
    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let recv = self.recv.as_mut().and_then(|r| r.ty.as_mut());
        recv.into_iter()
            .chain(self.params.iter_mut())
            .chain(std::iter::once(&mut self.ret))
    }

    /// [`MethodSig::types_mut`], to read.
    pub fn types(&self) -> impl Iterator<Item = &Type> {
        let recv = self.recv.as_ref().and_then(|r| r.ty.as_ref());
        recv.into_iter()
            .chain(self.params.iter())
            .chain(std::iter::once(&self.ret))
    }

    /// Whether the member makes its protocol a constructor protocol: it
    /// writes `Self<..>`. A bare `Self` is the implementing type.
    pub fn of_ctor(&self) -> bool {
        let writes_self = |t: &Type| {
            let mut found = false;
            crate::types::walk_type(t, &mut |x| {
                found |= matches!(x, Type::App(Head::Param(n), _) if n == SELF);
            });
            found
        };
        self.types().any(writes_self)
    }
}

impl ProtocolDecl {
    /// Whether an impl of this protocol names a constructor with one hole,
    /// `impl Mappable for Option<_>`: some member writes `Self<..>` or is
    /// static.
    pub fn is_ctor(&self) -> bool {
        self.methods.iter().any(MethodSig::of_ctor)
    }

    /// The first member that takes the value alone and answers something, by
    /// which two values of an `any P` may be compared.
    pub fn reads(&self) -> Option<&MethodSig> {
        let alone = |r: &Receiver| r.cap == Capability::Read;
        (self.methods.iter()).find(|m| {
            m.recv.as_ref().is_some_and(alone) && m.params.is_empty() && m.ret != Type::Unit
        })
    }

    /// Every type the declaration writes: its members' signatures, the types
    /// their bounds fix, and its associated types' defaults.
    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let defaults = self.assoc.iter_mut().filter_map(|(_, d)| d.as_mut());
        let members = self.methods.iter_mut().flat_map(|m| {
            let recv = m.recv.as_mut().and_then(|r| r.ty.as_mut());
            recv.into_iter()
                .chain(&mut m.params)
                .chain([&mut m.ret])
                .chain(m.type_bounds.types_mut())
        });
        defaults.chain(members)
    }

    /// Every protocol the declaration names: the ones it requires, and its
    /// members' bounds.
    pub fn bounds_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let members = self
            .methods
            .iter_mut()
            .flat_map(|m| m.type_bounds.values_mut());
        let members = members.flatten().map(|b| &mut b.protocol);
        self.requires.iter_mut().chain(members)
    }
}

/// A module contract: the exports a module may have, with their types and
/// defaults.
///
/// A contract is to a module what a [`ProtocolDecl`] is to a type. It is
/// comptime-only: `contractOf(Page)` reflects one into a `ContractInfo` record,
/// and `std/generator/contract:checkContract` compares in Vyrn code.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractDecl {
    pub name: String,
    pub exported: bool,
    /// As [`Function::export_to`].
    pub export_to: std::sync::Arc<[String]>,
    /// `None` for the root module. Set by the loader.
    pub module: Option<Name>,
    pub doc: Option<String>,
    pub members: Vec<ContractMember>,
    pub line: usize,
}

impl ContractDecl {
    /// Returns the open rule (`fn *(..) -> ..`), if any. A contract without one
    /// is closed: an export it does not name is a diagnostic.
    pub fn open_rule(&self) -> Option<&ContractMember> {
        self.members.iter().find(|m| m.is_open_rule())
    }
}

/// One member of a [`ContractDecl`]. Its type parameters are open per member:
/// `let data: Query<T>` admits any instantiation of `Query`.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractMember {
    /// The export's name, or [`OPEN_RULE_NAME`] for the open rule.
    pub name: String,
    /// Read by LSP completion and hover.
    pub doc: Option<String>,
    pub kind: ContractMemberKind,
    pub line: usize,
}

pub const OPEN_RULE_NAME: &str = "*";

impl ContractMember {
    pub fn is_open_rule(&self) -> bool {
        self.name == OPEN_RULE_NAME
    }
    /// Returns the member's default: the value a generator substitutes when the
    /// module omits the export. A function member's default is its call's
    /// value: `fn head() -> Head = noHead()`.
    pub fn default(&self) -> Option<&Expr> {
        match &self.kind {
            ContractMemberKind::Value { default, .. } | ContractMemberKind::Fn { default, .. } => {
                default.as_deref()
            }
        }
    }
    /// Whether the module may omit this export (it has a default).
    pub fn optional(&self) -> bool {
        self.default().is_some()
    }
    /// The member's type spelling, as `checkContract` compares it: a value
    /// member spells its type, a function member spells `fn(A, B) -> R`.
    pub fn spelling(&self) -> String {
        match &self.kind {
            ContractMemberKind::Value { ty, .. } => ty.to_string(),
            // The `Type::Fn` spelling, so a contract member and a stored
            // function value read alike.
            ContractMemberKind::Fn {
                params,
                ret,
                variadic: true,
                ..
            } => {
                let _ = params;
                format!("fn(..){}", ret_suffix(ret))
            }
            ContractMemberKind::Fn { params, ret, .. } => {
                Type::Fn(params.clone(), Box::new(ret.clone())).to_string()
            }
        }
    }
    /// Returns the member's type parameters, sorted. The parser marks them as
    /// [`Type::Param`].
    pub fn type_params(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |t: &Type| {
            crate::types::walk_type(t, &mut |t| {
                if let Type::Param(n) = t {
                    out.push(n.to_string());
                }
            })
        };
        match &self.kind {
            ContractMemberKind::Value { ty, .. } => push(ty),
            ContractMemberKind::Fn { params, ret, .. } => {
                for p in params {
                    push(p);
                }
                push(ret);
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Returns ` -> R`, or "" for `Unit`, as `Type::Fn`'s spelling does.
fn ret_suffix(ret: &Type) -> String {
    if *ret == Type::Unit {
        String::new()
    } else {
        format!(" -> {ret}")
    }
}

/// What a [`ContractMember`] declares.
#[derive(Debug, Clone, PartialEq)]
pub enum ContractMemberKind {
    /// `let name: Type [= default]`. A `default` makes the member optional.
    Value {
        ty: Type,
        default: Option<Box<Expr>>,
    },
    /// `fn name(params) -> Ret [= default]`. Parameter names are not part of
    /// the contract. The `default` has the RETURN type: `fn head() -> Head =
    /// noHead()` means a module without `head` has `noHead()` for its head.
    Fn {
        params: Vec<Type>,
        ret: Type,
        default: Option<Box<Expr>>,
        /// `fn *(..) -> R`: constrains the return type only and admits any
        /// arity. Legal on the open rule alone, because a named member's arity
        /// is part of what its name promises.
        variadic: bool,
    },
}

/// `impl P for T { .. }`: the methods a type provides for a protocol. Each
/// method is a [`Function`] whose first parameter is the `self` receiver.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplBlock {
    pub protocol: String,
    /// The type variables of `impl<T> P for C<T>`; empty for a concrete impl.
    /// Each method inherits them, so monomorphization specializes it per
    /// receiver instantiation.
    pub type_params: Vec<TypeParam>,
    pub type_bounds: Bounds,
    pub ty: Type,
    /// The associated types this impl binds, `type Output = T`, in declaration
    /// order. The parser has substituted each into the methods; the checker
    /// holds the methods to it. A walk over an impl's types reaches it through
    /// [`ImplBlock::types_mut`].
    pub assoc: Vec<(String, Arg)>,
    /// The associated constants this impl binds, `let SIZE: Int64 = 16`, in
    /// declaration order.
    pub consts: Vec<(String, Type, Expr)>,
    pub methods: Vec<Function>,
    /// Each member whose operand was written as an alias of another type, with the name it was
    /// flattened to by that alias ([`ImplBlock::member`]).
    pub flattened: Vec<(String, String)>,
    /// Place projections: members whose result carries a capability, such as
    /// `fn at(read self, i: Int64) -> read T`. A projection is never called,
    /// flattened into [`Program::functions`] or emitted: every access site
    /// inlines its body, so the borrow cannot outlive the access.
    ///
    /// The body ends in a [`Stmt::Return`]. The result's capability is not
    /// stored: the parser makes it equal `params[0].capability`.
    pub places: Vec<Function>,
    /// The proofs of the theorems the protocol states, by name.
    pub proofs: Vec<ImplProof>,
    /// Whether the protocol's derivation wrote `methods`: the source wrote
    /// none ([`crate::ctor`]).
    pub derived: bool,
    /// Whether no source writes the impl ([`crate::implied`]).
    pub implied: bool,
    /// `None` for the root module.
    pub module: Option<Name>,
    pub line: usize,
    /// 1-based column of the `impl` keyword, in Unicode scalar values; `0` for a
    /// synthesized block. See [`crate::diagnostics`] for the convention.
    pub col: usize,
}

/// The function a server calls for each request ([`Function::is_served`]).
pub const SERVED: &str = "handle";

impl Function {
    /// Whether this is `fn handle(req: Request) -> Response`, which makes its module a
    /// server.
    pub fn is_served(&self) -> bool {
        let named = |t: &Type, name: &str| matches!(t, Type::Named(n) if n == name);
        self.name == SERVED
            && !self.is_extern
            && matches!(&self.params[..], [p] if named(&p.ty, "Request"))
            && named(&self.ret, "Response")
    }

    /// The parameters after the receiver; none for a static member.
    pub fn operands(&self) -> &[Param] {
        match self.params.split_first() {
            Some((p, rest)) if p.name == "self" => rest,
            _ => &[],
        }
    }

    /// Whether the body is `return p` of the one parameter `p`: the function
    /// hands back what it is handed.
    pub fn returns_its_parameter(&self) -> bool {
        let ([p], Some(b)) = (&self.params[..], self.body.written()) else {
            return false;
        };
        matches!(
            &b.stmts[..],
            [Stmt::Return { value: Some(Expr::Var { name, .. }), .. }] if *name == p.name
        )
    }
}

/// Separates a target's key from its operand's in a flattened member's name,
/// `Mul$Vec3*Float64$mul` ([`ImplBlock::member`]). No type key holds it.
pub const BY: char = '*';

/// The protocol of an impl that holds the projections of a type's own `impl Model { .. }`. No
/// source spells it.
pub const OWN: &str = "@own";

/// [`OWN`] of the projections that give a place to change, `fn x(modify self) -> modify T`: the
/// named parts of the type, which read as its fields do, `v.x`.
pub const PARTS: &str = "@parts";

/// The [`ImplBlock::selector`] of an operand that is a parameter of the impl.
pub const ANY: &str = "_";

impl ImplBlock {
    /// Whether it holds the projections of a type's own `impl`, which implements no protocol.
    pub fn is_own(&self) -> bool {
        self.protocol == OWN || self.holds_parts()
    }

    /// Whether it holds the named parts of a type ([`PARTS`]).
    pub fn holds_parts(&self) -> bool {
        self.protocol == PARTS
    }

    /// The types the impl itself writes: its head's, each binding's and those its bounds
    /// fix.
    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let bindings = self.assoc.iter_mut().filter_map(|(_, t)| t.ty_mut());
        std::iter::once(&mut self.ty)
            .chain(bindings)
            .chain(self.type_bounds.types_mut())
    }

    /// Every protocol the impl names: its own, and those of its parameters' bounds.
    pub fn protocols_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let bounds = self.type_bounds.values_mut().flatten();
        std::iter::once(&mut self.protocol).chain(bounds.map(|b| &mut b.protocol))
    }

    /// Whether the impl serves the type `ty`, which has the constructor of its head: the
    /// head's parameters and its hole `_`, solved from `ty`, make it `ty`. `impl P for
    /// Array<UInt8>` serves no `Array<Int64>`.
    pub fn covers(&self, ty: &Type, decls: &dyn crate::types::Decls) -> bool {
        if self.is_whole() {
            return true;
        }
        let mut open = self.ty.clone();
        for a in open.children_mut().filter(|a| crate::types::is_hole(a)) {
            *a = Type::Param(crate::types::HOLE.into());
        }
        let mut solved = std::collections::HashMap::new();
        crate::types::solve_param(&open, ty, &mut solved);
        crate::types::same(&crate::types::substitute(&open, &solved), ty, decls)
    }

    /// Whether the head's arguments are parameters, each its own, or its hole, so that it
    /// is for every value of its constructor.
    pub fn is_whole(&self) -> bool {
        fn of_type(t: &Type) -> Option<&str> {
            match t {
                Type::Param(p) => Some(p),
                t => crate::types::is_hole(t).then_some(crate::types::HOLE),
            }
        }
        fn of_arg(a: &Arg) -> Option<&str> {
            match a {
                Arg::Const(n) => n.as_param().map(String::as_str),
                a => a.ty().and_then(of_type),
            }
        }
        fn apart<'a>(args: impl Iterator<Item = Option<&'a str>>) -> bool {
            let mut met: Vec<&str> = Vec::new();
            for a in args {
                match a {
                    Some(p) if !met.contains(&p) => met.push(p),
                    _ => return false,
                }
            }
            true
        }
        match &self.ty {
            Type::App(_, args) => apart(args.iter().map(of_arg)),
            t => apart(t.children().map(of_type)),
        }
    }

    /// Whether the impl is for every value of its constructor, whatever its
    /// arguments implement.
    pub fn is_total(&self) -> bool {
        self.is_whole() && self.type_bounds.iter().all(|(_, bs)| bs.is_empty())
    }

    /// Whether it has the static member `name`, one with no `self`.
    pub fn has_static(&self, name: &str) -> bool {
        let fixed = |m: &Function| m.params.first().is_none_or(|p| p.name != "self");
        self.methods.iter().any(|m| m.name == name && fixed(m))
    }

    /// The name its member `method` is flattened to
    /// ([`crate::types::impl_method_name`]); `None` where the target has no
    /// type key, which the checker refuses. Whoever holds the impl asks this
    /// and never builds the name from the target's type.
    pub fn member(&self, method: &str) -> Option<String> {
        if let Some((_, name)) = self.flattened.iter().find(|(m, _)| m == method) {
            return Some(name.clone());
        }
        let key = crate::types::type_key(&self.ty)?;
        let by = self.selector(method);
        Some(crate::types::member_name(
            &self.protocol,
            &key,
            by.as_deref(),
            method,
        ))
    }

    /// The key of the first operand of the member `method` whose type is not
    /// the target's, [`ANY`] for a parameter of the impl: what tells apart two
    /// impls of one protocol for one type, `impl Mul for Vec3` by a `Float64`
    /// and by a `Mat3`. `None` for a member with no such operand.
    pub fn selector(&self, method: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.selector_as(method, |key| key)
    }

    /// [`ImplBlock::selector`] with each type key read as `link` names it: a
    /// module may write one type as `M` and as `lib.Meter`.
    pub fn selector_as<'a>(
        &'a self,
        method: &str,
        link: impl Fn(std::borrow::Cow<'a, str>) -> std::borrow::Cow<'a, str>,
    ) -> Option<std::borrow::Cow<'a, str>> {
        let f = self.methods.iter().find(|m| m.name == method)?;
        let own = crate::types::type_key(&self.ty).map(&link);
        f.operands().iter().find_map(|p| match &p.ty {
            Type::Param(t) => (self.type_params.iter())
                .any(|tp| tp.name == *t)
                .then_some(ANY.into()),
            t => (crate::types::type_key(t).map(&link)).filter(|k| Some(k) != own.as_ref()),
        })
    }

    /// The type arguments under which the member `f` takes `recv` and, first
    /// after it, `operand`; `None` where it takes other types.
    pub fn takes(
        &self,
        f: &Function,
        recv: &Type,
        operand: &Type,
    ) -> Option<std::collections::HashMap<String, Bound>> {
        let first = f.operands().first()?;
        let mut solved = std::collections::HashMap::new();
        if self.type_params.is_empty() {
            return (self.ty == *recv && first.ty == *operand).then_some(solved);
        }
        crate::types::solve_param(&self.ty, recv, &mut solved);
        crate::types::solve_param(&first.ty, operand, &mut solved);
        let at = |t: &Type| crate::types::substitute(t, &solved);
        (at(&self.ty) == *recv && at(&first.ty) == *operand).then_some(solved)
    }

    /// Whether the machine supplies the impl: a built-in type's impl in its
    /// std home, with an intrinsic member or none (`impl Num for Int8 {}`),
    /// which the link drops and `prelude::BUILT_IN` states. The link refuses
    /// a program's impl for a built-in type before it drops one.
    pub fn is_built_in(&self) -> bool {
        let mut members = self.methods.iter().chain(&self.places);
        match members.next() {
            Some(f) => f.is_intrinsic || members.any(|f| f.is_intrinsic),
            // A marker impl of a built-in type, of a protocol the machine
            // knows. A source protocol's impl stays: its theorems are proved,
            // by the impl or by the protocol's own proofs.
            None => {
                self.proofs.is_empty()
                    && !self.implied
                    && crate::types::built_in_key(&self.ty).is_some()
                    && crate::prelude::protocol_named(&[], &self.protocol).is_some()
            }
        }
    }

    /// Returns the `impl` keyword's column span, or `(0, 0)` (the whole line)
    /// for a synthesized block.
    pub fn head_span(&self) -> (usize, usize) {
        match self.col {
            0 => (0, 0),
            c => (c, c + "impl".len()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: Name,
    pub exported: bool,
    /// The module specifiers of `export to "a", "b"`, as written: only those
    /// modules may import the declaration. Empty when every module may, and
    /// always empty when not `exported`.
    pub export_to: std::sync::Arc<[String]>,
    /// `None` for the root module. Set by the loader.
    pub module: Option<Name>,
    pub doc: Option<String>,
    pub type_params: Vec<TypeParam>,
    /// Bounds per type parameter: `<T: Ord>` gives `[("T", ["Ord"])]`.
    pub type_bounds: Bounds,
    pub params: Vec<Param>,
    pub ret: Type,
    /// `where ..` after the result type: a rule over `value`, the result,
    /// and the `read` parameters, which a check at every return states and
    /// every direct caller assumes ([`crate::core::check::ensures`]).
    pub ret_clause: Option<Rules>,
    /// The parts of that clause about the function itself, as a signature shows them. The
    /// function [`claim_name`] names answers them.
    pub claim: Option<Box<str>>,
    /// The bounds `where K: LawfulHash => ..` puts on the clause: it holds,
    /// and a caller assumes it, only where each parameter meets its bounds.
    /// Empty for a clause that holds at every call.
    pub clause_bounds: Bounds,
    pub body: Body,
    pub line: usize,
    /// 1-based column of the NAME, in Unicode scalar values; `0` for a
    /// synthesized function. See [`crate::diagnostics`] for the convention.
    pub col: usize,
    /// `extern fn`: a body-less import the wasm host supplies from the `vyrn`
    /// namespace. The checker skips the body analyses and enforces the extern
    /// ABI type domain.
    pub is_extern: bool,
    /// What an `extern "library" fn` calls. Set with `is_extern`, because its
    /// body is outside the program too.
    pub foreign: Option<Box<crate::foreign::Foreign>>,
    /// `export extern fn`: an ordinary function with a checked body, also
    /// exported to JS on the wasm target. Exclusive with `is_extern`; the
    /// checker enforces the extern ABI type domain on its signature.
    pub is_export_extern: bool,
    /// `gen fn`: an ordinary function that may also be an `import .. from
    /// gen(args)` target, run by the loader at compile time. The checker holds
    /// it and its transitive callees to comptime purity: no `extern`, module
    /// state, `writeFile`, `readLine`, or `args`.
    pub is_gen: bool,
    /// `mut fn`: declares that the function changes state. Nothing checks it.
    /// Reflected as `FnInfo.mutates`, which `std/web/graphql` reads as Query versus
    /// Mutation.
    pub is_mut: bool,
    /// The last parameter is [`CALLER_LINE`] of a std function: the line of
    /// the call, which no call writes. The checker types a call without it and
    /// the core passes the call's line, so a std function that fails on its
    /// caller's behalf names the caller's line. Set by the link.
    pub caller_line: bool,
    /// `intrinsic fn`: a std declaration with no body, whose call the machine
    /// supplies. The link moves it to [`Program::intrinsics`]; a call to it is
    /// typed by this signature and emitted from the emitter's one table.
    pub is_intrinsic: bool,
    /// The words of the `effects` clause after the signature, as written; empty without
    /// one. An `intrinsic fn` has these effects ([`crate::effects::declared`]), and the
    /// body of any other function has at most these.
    pub effects: Vec<String>,
    /// The annotations written on the function and on its parameters, in
    /// source order. No judgment of the body reads them.
    pub annotations: Vec<Annotation>,
    /// The cases of the `proof` block after the body; empty without one.
    pub proof: Vec<ProofCase>,
    /// The rules of a proposition declared by them, `type P(..) -> Prop =
    /// { .. }`: then the body holds a `return` of each rule's claim, in
    /// order, quantified over the rule's parameters. `None` for a function.
    pub rules: Option<Vec<PropRule>>,
}

/// A rule of a proposition: a constructor of its proofs, whose claim is the
/// statement of the function's body at its place.
#[derive(Debug, Clone, PartialEq)]
pub struct PropRule {
    pub name: String,
    pub doc: Option<String>,
    pub line: usize,
    pub col: usize,
}

/// `case name => tactics` of a function's `proof` block: the tactics that
/// close the obligation `vcgen` names `name` (`loop.keeps`, `result`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProofCase {
    pub name: String,
    pub tactics: Vec<Tactic>,
    pub line: usize,
}

/// A function's body as the load holds it.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// The parsed block, which the checker types and the core builds.
    Written(Block),
    /// A non-generic std function `vyrn check` neither parses nor types: its
    /// module's stored row stands for it (`vyrn_lower::stdrows`). It holds
    /// the names the body spells, which the link's reach follows.
    Given(GivenNames),
}

/// The names a given body spells ([`spelled`]), as its module declares them:
/// a range of its module's interface entry, which every given body of the
/// module shares, so a load allocates nothing per body.
#[derive(Debug, Clone, PartialEq)]
pub struct GivenNames {
    text: std::sync::Arc<str>,
    at: std::ops::Range<usize>,
}

impl GivenNames {
    /// What stands among the names of a body that writes `await`.
    pub const AWAIT: &str = "await";

    /// The names `text[at]` holds, each followed by one space.
    ///
    /// # Panics
    ///
    /// If `at` is no range of `text` that ends on a character boundary.
    pub fn new(text: std::sync::Arc<str>, at: std::ops::Range<usize>) -> GivenNames {
        assert!(text.get(at.clone()).is_some(), "a range of the entry");
        GivenNames { text, at }
    }

    /// Each name, in the entry's order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.text[self.at.clone()].split_terminator(' ')
    }
}

impl Body {
    /// The block, or `None` for a given body.
    pub fn written(&self) -> Option<&Block> {
        match self {
            Body::Written(b) => Some(b),
            Body::Given(_) => None,
        }
    }

    /// Pushes onto `out` every name the body spells ([`spelled`]).
    pub fn spelled<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Body::Written(b) => spelled(b, out),
            Body::Given(names) => out.extend(names.iter()),
        }
    }

    /// [`Body::written`], mutably.
    pub fn written_mut(&mut self) -> Option<&mut Block> {
        match self {
            Body::Written(b) => Some(b),
            Body::Given(_) => None,
        }
    }
}

impl Function {
    /// Whether a clause of the function writes the type parameter `p`.
    pub fn ranges(&self, p: &str) -> bool {
        let mut named = false;
        let clauses = self.params.iter().filter_map(|q| q.clause.as_ref());
        for c in clauses.chain(&self.ret_clause) {
            each_expr_in(c, &mut |e| {
                if let Expr::Call { type_args, .. } = e {
                    for t in type_args.iter().filter_map(Arg::ty) {
                        crate::types::walk_type(t, &mut |x| {
                            named |= matches!(x, Type::Param(n) | Type::Named(n) if n == p);
                        });
                    }
                }
                true
            });
        }
        named
    }

    /// Whether the type parameter `p` is fixed by no call: a clause names it, and no parameter or
    /// result type, nor a type a bound fixes, so only a clause may.
    pub fn unfixed(&self, p: &str) -> bool {
        let mut named = false;
        let written = self.params.iter().map(|q| &q.ty).chain([&self.ret]);
        for t in written.chain(self.type_bounds.types()) {
            crate::types::walk_type(t, &mut |x| {
                named |= matches!(x, Type::Param(n) | Type::Named(n) | Type::App(Head::Param(n), _) if n == p);
            });
        }
        self.type_params.iter().any(|q| q.name == p) && !named && self.ranges(p)
    }

    /// The written body of a function a host emits or runs.
    ///
    /// # Panics
    ///
    /// On a given body, which no run enters ([`crate::loader::std_given`],
    /// `loader::parse_reached`).
    pub fn block(&self) -> &Block {
        (self.body.written()).unwrap_or_else(|| panic!("`{}` is given and emitted", self.name))
    }

    /// [`Function::block`], mutably.
    ///
    /// # Panics
    ///
    /// On a given body, as [`Function::block`].
    pub fn block_mut(&mut self) -> &mut Block {
        let name = &self.name;
        (self.body.written_mut()).unwrap_or_else(|| panic!("`{name}` is given and emitted"))
    }

    /// Whether it has the form of a law: a proof, and a body of one step or
    /// none, which a load keeps with the module's declarations.
    pub fn is_law(&self) -> bool {
        !self.proof.is_empty() && (self.body.written()).is_some_and(|b| b.stmts.len() <= 1)
    }

    /// The default a short function passes ([`short_name`]), and `None` for any
    /// other function.
    pub fn passes(&self) -> Option<&Expr> {
        let short = self.is_short() && claimed(&self.name).is_none();
        match self.body.written().filter(|_| short)?.stmts.first()? {
            Stmt::Return {
                value: Some(Expr::Call { args, .. }),
                ..
            } => args.last(),
            _ => None,
        }
    }

    /// Whether [`short_name`] names the function, which no source declares.
    pub fn is_short(&self) -> bool {
        full_name(&self.name).is_some()
    }

    /// Whether the body writes `await` ([`Block::writes_await`]), so a call of
    /// the function waits, unless all it waits for is a function it is given.
    pub fn writes_await(&self) -> bool {
        match &self.body {
            Body::Written(b) => b.writes_await(),
            Body::Given(names) => names.iter().any(|n| n == GivenNames::AWAIT),
        }
    }

    /// Marks the call of a function [`short_name`] names, whose full one waits.
    pub fn mark_short(&mut self) {
        if let Some(Stmt::Return {
            value: Some(Expr::Call { mark, .. }),
            ..
        }) = self.block_mut().stmts.first_mut()
        {
            *mark = Mark::Await;
        }
    }

    /// Whether an import line may run the function: an exported `gen fn`, or
    /// what a call of one that leaves arguments out runs ([`short_name`]).
    pub fn generates(&self) -> bool {
        self.is_gen && (self.exported || full_name(&self.name).is_some())
    }

    /// Returns a function no source spells: line 0, column 0, in the root
    /// module, with no doc, type parameters or flags. A caller sets the rest
    /// with struct update.
    pub fn synth(name: impl Into<Name>, params: Vec<Param>, ret: Type, stmts: Vec<Stmt>) -> Self {
        Function {
            name: name.into(),
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            type_params: Vec::new(),
            type_bounds: Default::default(),
            params,
            ret,
            ret_clause: None,
            claim: None,
            clause_bounds: Bounds::default(),
            body: Body::Written(Block { id: Id::NEW, stmts }),
            line: 0,
            col: 0,
            is_extern: false,
            foreign: None,
            is_export_extern: false,
            is_gen: false,
            is_mut: false,
            caller_line: false,
            is_intrinsic: false,
            effects: Vec::new(),
            proof: Vec::new(),
            annotations: Vec::new(),
            rules: None,
        }
    }

    /// Whether the function is a side of a theorem ([`Swap`]), which no source declares.
    pub fn is_side(&self) -> bool {
        self.line == 0 && Swap::ENDS.iter().any(|e| self.name.ends_with(e))
    }

    /// Whether the wasm host supplies the function under the name it is spelled
    /// by, so the link may not rename it: an `extern fn`, not a C one.
    pub fn is_host_import(&self) -> bool {
        self.is_extern && self.foreign.is_none()
    }

    /// Returns the column span of the name the source wrote, or `(0, 0)` (the
    /// whole line) for a synthesized function.
    pub fn name_span(&self, sp: &Spellings) -> (usize, usize) {
        let written = sp.written(&self.name);
        let name = owner_of(written).map_or(written, |(_, f)| f);
        match self.col {
            0 => (0, 0),
            c => (c, c + name.chars().count()),
        }
    }
}

/// What a function does with a parameter, ordered by what it demands of
/// the caller: `Read < Modify < Consume`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    /// The default. The value stays usable by the caller.
    Read,
    Modify,
    /// The caller may not use the value afterward.
    Consume,
}

impl Capability {
    /// The contextual word that spells this capability.
    pub fn word(self) -> &'static str {
        match self {
            Capability::Read => "read",
            Capability::Modify => "modify",
            Capability::Consume => "consume",
        }
    }

    /// The capability a word spells, or `None`.
    pub fn from_word(word: &str) -> Option<Capability> {
        [Capability::Read, Capability::Modify, Capability::Consume]
            .into_iter()
            .find(|c| c.word() == word)
    }
}

/// A name a binding form introduces, and where the source spells it.
///
/// `col` is the 1-based column of the name in Unicode scalar values, `0` when a
/// desugar made the binder. The editor indexes a local by its position and
/// skips a binder with no column.
///
/// The line is here because a binder's line is not always its node's: a `match`
/// arm is spelled below the `match`. A `let` and a `for` variable sit on their
/// statement's line, so they carry a column only.
#[derive(Debug, Clone, PartialEq)]
pub struct Binder {
    pub name: String,
    pub line: usize,
    pub col: usize,
    pub id: Id,
}

/// What the names of the parameters begin with in the lambda that stands for a generic function
/// used as a value. No program can write it.
pub const GENERIC_VALUE: &str = "@value";

/// The generic function that the lambda of `params` and `body` stands for, where the program wrote
/// the function's name ([`GENERIC_VALUE`]).
pub fn generic_value<'a>(params: &[LambdaParam], body: &'a LambdaBody) -> Option<&'a str> {
    let stands = params.first()?.name.starts_with(GENERIC_VALUE);
    match body {
        LambdaBody::Expr(e) => match &**e {
            Expr::Call { name, .. } if stands => Some(name),
            _ => None,
        },
        LambdaBody::Block(_) => None,
    }
}

/// A lambda's parameter: a binder, and its type where the lambda writes one.
#[derive(Debug, Clone, PartialEq)]
pub struct LambdaParam {
    pub binder: Binder,
    pub ty: Option<Type>,
}

impl std::ops::Deref for LambdaParam {
    type Target = Binder;
    fn deref(&self) -> &Binder {
        &self.binder
    }
}

/// The kind of a binding, as the editor shows it. `body_scope_descent!` reports
/// it, so a reader of binding sites does not list the forms again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    /// A function parameter. No body descent reports it; a signature reader does.
    Param,
    /// A `let`, a pattern binder or a lambda parameter.
    Let { mutable: bool },
    /// A `for` loop variable.
    ForVar,
}

impl Binder {
    /// Returns a binder no source token spells.
    pub fn synthetic(name: impl Into<String>) -> Self {
        Binder {
            id: Id::NEW,
            name: name.into(),
            line: 0,
            col: 0,
        }
    }
}

impl std::ops::Deref for Binder {
    type Target = str;
    fn deref(&self) -> &str {
        &self.name
    }
}

impl std::fmt::Display for Binder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: Name,
    pub capability: Capability,
    pub ty: Type,
    /// 1-based line of the parameter's name, since a signature spans lines. `0`
    /// for a synthesized parameter.
    pub line: usize,
    /// See [`Binder::col`].
    pub col: usize,
    pub id: Id,
    /// `where ..` after the type: a rule over `value` and the parameters
    /// before it, which every call checks and the body assumes
    /// ([`crate::core::check::clauses`]).
    pub clause: Option<Rules>,
    /// The words of an `effects` clause after a `fn` type, as written: the most a
    /// function given here may do ([`crate::effects::Bound`]).
    pub effects: Option<Vec<String>>,
    /// The text of the default, which a signature shows. The value is in the
    /// body of a [`short_name`].
    pub default: Option<String>,
}

/// A constant a type or a `match` arm spells: `"GET"`, `-1`, `true`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Literal {
    /// An `Int64` or `UInt64` value, or one below both ([`Literal::fits`]).
    Int(i128),
    Bool(bool),
    Str(String),
}

impl Literal {
    /// Whether a type holds the literal: the grammar takes a `-` before any
    /// digits, and none holds less than `Int64`'s minimum.
    pub fn fits(&self) -> bool {
        !matches!(self, Literal::Int(n) if *n < i64::MIN.into())
    }

    /// The type the literal has where nothing else gives it one.
    pub fn ty(&self) -> Type {
        match self {
            Literal::Int(n) if i64::try_from(*n).is_err() => Type::IntN {
                bits: 64,
                signed: false,
            },
            Literal::Int(_) => Type::Int,
            Literal::Bool(_) => Type::Bool,
            Literal::Str(_) => Type::string(),
        }
    }

    /// The literal of type `base` that `e` spells. An `Expr::Int` holds a
    /// `UInt64`'s bits.
    pub fn of(e: &Expr, base: &Type) -> Option<Literal> {
        let unsigned = matches!(base, Type::IntN { signed: false, .. });
        match e {
            Expr::Int(n, _) if unsigned => Some(Literal::Int((*n as u64).into())),
            Expr::Int(n, _) => Some(Literal::Int((*n).into())),
            Expr::Byte(b, _) => Some(Literal::Int((*b).into())),
            Expr::Bool(b, _) => Some(Literal::Bool(*b)),
            Expr::Str(s, _) => Some(Literal::Str(s.clone())),
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } => match Literal::of(expr, base)? {
                // `Int64`'s minimum is the negation of its own bits.
                Literal::Int(n) if n == i64::MIN.into() => Some(Literal::Int(n)),
                Literal::Int(n) => Some(Literal::Int(-n)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether a value of the scalar type `base` can equal the literal.
    pub fn is_of(&self, base: &Type) -> bool {
        match (self, base) {
            (Literal::Int(n), Type::Int) => i64::try_from(*n).is_ok(),
            // Every size holds what 8 bits do.
            (Literal::Int(n), t) if let Some(signed) = t.open_int() => match signed {
                true => i8::try_from(*n).is_ok(),
                false => u8::try_from(*n).is_ok(),
            },
            (Literal::Int(n), Type::IntN { bits, signed }) => {
                let half = 1i128 << (bits - 1);
                match signed {
                    true => (-half..half).contains(n),
                    false => (0..2 * half).contains(n),
                }
            }
            (Literal::Bool(_), Type::Bool) => true,
            (Literal::Str(_), t) => t.is_string(),
            _ => false,
        }
    }

    pub fn expr(&self) -> Expr {
        match self {
            Literal::Int(n) if *n < 0 => Expr::Unary {
                op: UnOp::Neg,
                expr: Box::new(Expr::int(n.unsigned_abs() as i64)),
                line: 0,
                id: Id::NEW,
            },
            // `Expr::Int` holds a `UInt64`'s bits.
            Literal::Int(n) => Expr::int(*n as i64),
            Literal::Bool(b) => Expr::Bool(*b, Id::NEW),
            Literal::Str(s) => Expr::str(s.clone()),
        }
    }
}

impl std::fmt::Display for Literal {
    /// Writes the literal as source spells it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Literal::Int(n) => write!(f, "{n}"),
            Literal::Bool(b) => write!(f, "{b}"),
            Literal::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// The values a pattern of constants takes: `"GET"`, `-1`, `'0'..='9'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Values {
    One(Literal),
    /// The integers from the first to the second, both taken. None where the
    /// first is greater, which the checker refuses.
    Range(i128, i128),
}

impl Values {
    /// The integers from `lo` to `hi`, both taken.
    pub fn range(lo: i128, hi: i128) -> Values {
        match lo == hi {
            true => Values::One(Literal::Int(lo)),
            false => Values::Range(lo, hi),
        }
    }

    /// The first and the last integer taken; `None` for a `Bool` or a text.
    pub fn span(&self) -> Option<(i128, i128)> {
        match self {
            Values::One(Literal::Int(n)) => Some((*n, *n)),
            Values::One(_) => None,
            Values::Range(lo, hi) => Some((*lo, *hi)),
        }
    }

    /// The constants the source spells, or the last one before an end it leaves out.
    pub fn ends(&self) -> impl Iterator<Item = Literal> {
        let (first, last) = match self {
            Values::One(l) => (l.clone(), None),
            Values::Range(lo, hi) => (Literal::Int(*lo), Some(Literal::Int(*hi))),
        };
        std::iter::once(first).chain(last)
    }

    /// Whether `self` takes each value `other` does.
    pub fn covers(&self, other: &Values) -> bool {
        match (self.span(), other.span()) {
            (Some((a, b)), Some((lo, hi))) => a <= lo && hi <= b,
            _ => self == other,
        }
    }

    /// The first run of the integers from `lo` to `hi` that none of `taken` takes.
    pub fn gap<'v>(
        (lo, hi): (i128, i128),
        taken: impl Iterator<Item = &'v Values>,
    ) -> Option<Values> {
        let mut spans: Vec<(i128, i128)> = taken.filter_map(Values::span).collect();
        spans.sort_unstable();
        let mut at = lo;
        for (a, b) in spans {
            if a > at {
                return (at <= hi).then(|| Values::range(at, hi.min(a - 1)));
            }
            at = at.max(b + 1);
        }
        (at <= hi).then(|| Values::range(at, hi))
    }
}

impl std::fmt::Display for Values {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Values::One(l) => l.fmt(f),
            Values::Range(lo, hi) => write!(f, "{lo}..={hi}"),
        }
    }
}

/// A type. A validated type is a [`Type::Named`] whose [`TypeDecl`] carries the
/// predicate.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    /// `Int64`, the default integer.
    Int,
    /// A sized integer other than `Int64`; `bits` is 8, 16, 32 or 64. Arithmetic
    /// wraps at that width.
    IntN {
        bits: u8,
        signed: bool,
    },
    /// `Float64`.
    Float,
    /// Rounds to single precision at each step.
    Float32,
    Bool,
    Unit,
    /// Resolved against the program's [`TypeDecl`]s. The name is shared, so a
    /// clone of a type allocates nothing for it.
    Named(Name),
    /// `"GET"`: the values equal to the literal. `ctor::name_unions` makes each
    /// a validated type, so no pass after it meets one.
    Literal(Box<Literal>),
    /// `A | B`: a value of any member's type, so the base with the `||` of
    /// the members' rules. The checker keeps it canonical (`Checker::union`):
    /// each member a validated scalar type over one base, listed once, in
    /// source order.
    Union(Vec<Type>),
    /// Ordered named fields. Compatibility is by shape, not name.
    Record(Vec<Field>),
    /// `Omit<T, f, ...>`: record `T` without the named fields.
    Omit(Box<Type>, Vec<String>),
    /// `Pick<T, f, ...>`: record `T` with only the named fields.
    Pick(Box<Type>, Vec<String>),
    /// `Merge<A, B>`: the fields of both; `B` wins on a conflict.
    Merge(Box<Type>, Box<Type>),
    /// `Partial<T>`: record `T` with every field made an `Option`.
    Partial(Box<Type>),
    /// Ordered variants.
    Enum(Vec<EnumVariant>),
    /// A type parameter: opaque in the body, substituted at each call site.
    Param(Name),
    /// A constructor applied to arguments, such as `Box<Int64>` or
    /// `BoundedArray<Int64, 8>`. The parser builds an intrinsic head with its
    /// arguments' kinds; the checker refuses a const argument to a declaration.
    App(Head, Args),
    /// An order of `std/sorting` in its normal form (`crate::order::name`). A
    /// type argument only: no value has it.
    Order(Box<crate::order::Order>),
    /// `Elem<O>` of a type parameter `O`: the type the order compares, opaque
    /// in the body as `O` is. A substitution that makes `O` an order makes
    /// it the order's element type ([`crate::types::substitute`]).
    Elem(Box<Type>),
    /// `fn(T, U) -> R`, a function value type.
    Fn(Vec<Type>, Box<Type>),
    /// A deferred record field, `body: lazy String`, legal in field position
    /// only. At runtime it is `fn() -> T`: [`crate::types::resolve`] answers
    /// `Fn([], T)`. Construction takes a thunk; each read forces it, with no
    /// memo.
    ///
    /// Distinct from `std/web/pages`'s `lazy(..)` function; type position keeps `lazy`
    /// from becoming a keyword.
    Lazy(Box<Type>),
    /// The bottom type: only `panic(msg)` has it. `assignable(Never, _)` holds
    /// and the reverse does not, so `match x { A => panic(".."), B => 5 }` is an
    /// `Int64`. It cannot be spelled in a signature.
    Never,
    /// The type of a subexpression that failed to check, so the checker reports
    /// the next real error instead of a cascade. Assignable both ways. It never
    /// reaches codegen, because a program holding one has a diagnostic.
    Err,
}

/// What a [`Type::App`] applies: a generic declaration by its linked name, a
/// constructor the compiler supplies, or a constructor parameter (`F` of
/// `F<_>`), which a substitution replaces by a [`crate::types::Ctor`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Head {
    Decl(Name),
    Intrinsic(Intrinsic),
    Param(Name),
}

/// A constructor the compiler supplies: an inline array, applied as
/// `Name<T, N>` (the element type, then the const length), or a vector, which
/// takes the same two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Intrinsic {
    /// `Array<T, N>`: the value aggregate `[N x T]`, with no heap.
    ArrayN,
    /// `BoundedArray<T, N>`: up to `N` elements in the value itself, with no
    /// heap. Lowers to `{ i64 len, [N x T] inline }`.
    BoundedArray,
    /// `Array<T>`: a growable heap array, `{ ptr data, i64 len, i64 cap }`.
    Array,
    /// `Map<K, V>`: an insertion-ordered dictionary of key and value types.
    /// An update keeps the slot; a remove then insert moves the key to the end.
    Map,
    /// `Stream<T>`: a linear sequence: produced once and disposed exactly once, which
    /// `movecheck` checks.
    ///
    /// A type of its own so a consumed stream cannot answer `Array` methods, and
    /// so `let a: Array<T> = s` cannot launder the obligation away. Its layout
    /// is a six-word header tagged over the producers, not `Array<T>`'s.
    Stream,
    /// `Task<T>`: the handle of a task `fork f(..)` started, whose call
    /// answers `T`: the right to its result, owned by one holder and joined,
    /// cancelled or released by `std/task`. Lowers to a `ptr` to the task's block.
    Task,
    /// `Simd<T, N>`: `N` lanes of `T` as one value, with nothing to drop. Each
    /// lane-wise operation is an independent operation of `T`, so no
    /// reassociation happens.
    Simd,
    /// `SimdMask<N>`: what comparing two vectors of `N` lanes gives. Its lanes are
    /// all-ones or all-zeros and as wide as the operands'.
    SimdMask,
    /// `Int<N>`, a signed integer of `N` bits, where `N` is a parameter. At a
    /// size the machine has it is [`Type::Int`] or a [`Type::IntN`]
    /// ([`Type::sized`]).
    Int,
    /// `UInt<N>`, the unsigned [`Intrinsic::Int`].
    UInt,
    /// `Prop`: the type of a claim, the logic's sort of propositions. A
    /// function returning one is a logic function, whose body is a claim;
    /// no run-time value has it, as no run-time value has a std/logic type.
    Prop,
}

/// An argument of a [`Type::App`]: a type, an integer constant such as the
/// `8` in `BoundedArray<Int64, 8>`, or a `Bool` or variant constant. Only an
/// integer is arithmetic, so only it is a [`Norm`]; a parameter of any const
/// kind is referred to as `Const(Norm::param(..))`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Arg {
    Type(Type),
    Const(Norm),
    Bool(bool),
    /// A fieldless variant: its enum, then its name.
    Variant(String, String),
}

/// The arguments of a [`Type::App`]. Every pass copies types and few change
/// one, so a copy shares them, and a change to shared ones copies them first.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Args(Option<std::sync::Arc<[Arg]>>);

impl Args {
    pub const NONE: Args = Args(None);

    pub fn as_slice(&self) -> &[Arg] {
        self
    }
}

impl std::ops::Deref for Args {
    type Target = [Arg];
    fn deref(&self) -> &[Arg] {
        self.0.as_deref().unwrap_or_default()
    }
}

impl std::ops::DerefMut for Args {
    fn deref_mut(&mut self) -> &mut [Arg] {
        (self.0.as_mut()).map_or(&mut [], std::sync::Arc::make_mut)
    }
}

impl<'a> IntoIterator for &'a Args {
    type Item = &'a Arg;
    type IntoIter = std::slice::Iter<'a, Arg>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl From<Vec<Arg>> for Args {
    fn from(args: Vec<Arg>) -> Args {
        Args((!args.is_empty()).then(|| args.into()))
    }
}

/// One allocation, where the iterator knows its length.
impl FromIterator<Arg> for Args {
    fn from_iter<I: IntoIterator<Item = Arg>>(args: I) -> Args {
        let args: std::sync::Arc<[Arg]> = args.into_iter().collect();
        Args((!args.is_empty()).then_some(args))
    }
}

impl From<&[Arg]> for Args {
    fn from(args: &[Arg]) -> Args {
        Args((!args.is_empty()).then(|| args.into()))
    }
}

impl<const N: usize> From<[Arg; N]> for Args {
    fn from(args: [Arg; N]) -> Args {
        Args((N > 0).then(|| args.into()))
    }
}

impl std::fmt::Debug for Args {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

pub use crate::norm::Norm;
pub use crate::types::{Bound, Ctor};

impl std::fmt::Display for Arg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Arg::Type(t) => t.fmt(f),
            Arg::Const(n) => n.fmt(f),
            Arg::Bool(b) => b.fmt(f),
            Arg::Variant(_, v) => f.write_str(v),
        }
    }
}

impl Arg {
    /// Returns the type a type argument holds.
    pub fn ty(&self) -> Option<&Type> {
        match self {
            Arg::Type(t) => Some(t),
            _ => None,
        }
    }

    /// Returns the constant a const argument holds.
    pub fn norm(&self) -> Option<&Norm> {
        match self {
            Arg::Const(n) => Some(n),
            _ => None,
        }
    }

    /// Returns the type a type argument holds, to rewrite.
    pub fn ty_mut(&mut self) -> Option<&mut Type> {
        match self {
            Arg::Type(t) => Some(t),
            _ => None,
        }
    }
}

/// One bound of a type parameter: a protocol, and the type each associated
/// type it writes is fixed to. `Mul<Other = K, Output = V>` fixes two; a
/// plain `Mul` fixes none, so each is the protocol's default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bounded {
    pub protocol: String,
    pub fixes: Vec<(String, Arg)>,
}

impl Bounded {
    pub fn plain(protocol: impl Into<String>) -> Bounded {
        Bounded {
            protocol: protocol.into(),
            fixes: Vec::new(),
        }
    }

    /// The bound with each type it fixes read through `f`.
    pub fn map_types(&self, f: &dyn Fn(&Type) -> Type) -> Bounded {
        self.map_args(&|a| match a {
            Arg::Type(t) => Arg::Type(f(t)),
            a => a.clone(),
        })
    }

    /// The bound with each type and constant it fixes read through `f`.
    pub fn map_args(&self, f: &dyn Fn(&Arg) -> Arg) -> Bounded {
        Bounded {
            protocol: self.protocol.clone(),
            fixes: (self.fixes.iter().map(|(a, t)| (a.clone(), f(t)))).collect(),
        }
    }
}

impl std::fmt::Display for Bounded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.protocol)?;
        for (i, (a, t)) in self.fixes.iter().enumerate() {
            write!(f, "{}{a} = {t}", if i == 0 { "<" } else { ", " })?;
        }
        f.write_str(if self.fixes.is_empty() { "" } else { ">" })
    }
}

/// The protocol bounds of a declaration's type parameters, in source order:
/// the parameters as written, then each bound as written. A walk over it is
/// the source's order, so a diagnostic it reaches prints the same every run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bounds(Vec<(String, Vec<Bounded>)>);

impl Bounds {
    pub fn get(&self, tp: &str) -> Option<&Vec<Bounded>> {
        self.0.iter().find(|(p, _)| p == tp).map(|(_, bs)| bs)
    }

    pub fn contains_key(&self, tp: &str) -> bool {
        self.get(tp).is_some()
    }

    /// Gives `tp` the bounds `bs`, in its place if it has bounds already.
    pub fn insert(&mut self, tp: String, bs: Vec<Bounded>) {
        match self.0.iter_mut().find(|(p, _)| *p == tp) {
            Some((_, old)) => *old = bs,
            None => self.0.push((tp, bs)),
        }
    }

    /// Appends `bs` to the bounds of `tp`.
    pub fn extend(&mut self, tp: &str, bs: impl IntoIterator<Item = Bounded>) {
        match self.0.iter_mut().find(|(p, _)| p == tp) {
            Some((_, old)) => old.extend(bs),
            None => self.0.push((tp.to_string(), bs.into_iter().collect())),
        }
    }

    pub fn iter(&self) -> <&Bounds as IntoIterator>::IntoIter {
        self.into_iter()
    }

    pub fn values(&self) -> impl Iterator<Item = &Vec<Bounded>> {
        self.0.iter().map(|(_, bs)| bs)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Vec<Bounded>> {
        self.0.iter_mut().map(|(_, bs)| bs)
    }

    /// The bounds with each type they fix read through `f`; themselves where
    /// they fix none.
    pub fn map_types(&self, f: impl Fn(&Type) -> Type) -> std::borrow::Cow<'_, Bounds> {
        if self.types().next().is_none() {
            return std::borrow::Cow::Borrowed(self);
        }
        let each = |(tp, bs): &(String, Vec<Bounded>)| {
            (tp.clone(), bs.iter().map(|b| b.map_types(&f)).collect())
        };
        std::borrow::Cow::Owned(Bounds(self.0.iter().map(each).collect()))
    }

    /// The types the bounds fix associated types to.
    pub fn types(&self) -> impl Iterator<Item = &Type> {
        let fixes = self.values().flatten().flat_map(|b| &b.fixes);
        fixes.filter_map(|(_, t)| t.ty())
    }

    /// [`Bounds::types`], to rewrite.
    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let fixes = self.values_mut().flatten().flat_map(|b| &mut b.fixes);
        fixes.filter_map(|(_, t)| t.ty_mut())
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&String, &Vec<Bounded>) -> bool) {
        self.0.retain(|(p, bs)| keep(p, bs));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'a> IntoIterator for &'a Bounds {
    type Item = (&'a String, &'a Vec<Bounded>);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (String, Vec<Bounded>)>,
        fn(&'a (String, Vec<Bounded>)) -> (&'a String, &'a Vec<Bounded>),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(p, bs)| (p, bs))
    }
}

impl FromIterator<(String, Vec<Bounded>)> for Bounds {
    fn from_iter<I: IntoIterator<Item = (String, Vec<Bounded>)>>(it: I) -> Self {
        let mut b = Bounds::default();
        for (tp, bs) in it {
            b.insert(tp, bs);
        }
        b
    }
}

/// A parameter of a generic declaration: `T`, `T = Int64`, `N: UInt32`,
/// `N: UInt32 = 64` or `N: Positive`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TypeParam {
    pub name: String,
    pub kind: Kind,
    /// The argument where none is written and no argument or expected type
    /// fixes it: a type or an integer, which may name the parameters before
    /// it, a `Bool` or a variant.
    pub default: Option<Arg>,
    /// Which parameter of the impl's type this parameter of an impl stands
    /// for: 0 for `F` of `impl<F> Gpu<F>`. A call that fixes it nowhere takes
    /// that parameter's default.
    pub of: Option<usize>,
    /// The refined integer type that is a const parameter's kind, as
    /// `Positive` in `N: Positive`: every constant satisfies its predicate.
    /// The parser names it with `Kind::Type`; `ctor::refine_kinds` gives
    /// the kind.
    pub refined: Option<String>,
}

/// What a [`TypeParam`] ranges over. The parser decides it from the binder:
/// a parameter bounded by an integer type is a constant of that type, and
/// any other is a type, its bounds protocols ([`Function::type_bounds`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Kind {
    Type,
    /// The integer type the parameter's constants have.
    Const {
        bits: u8,
        signed: bool,
    },
    Bool,
    /// A fieldless enum's variants, the enum named by [`TypeParam::refined`].
    Enum,
    /// A constructor with one hole, `F` of `F<_>`: it takes one type.
    Ctor,
    /// A run-time value of this type, named by a lowerCamelCase binder of a
    /// type declaration: `xs` in `type Index<xs: Array<T>>`. Its argument is
    /// a name, and `ctor::erase_values` erases every use before the check, so
    /// no later pass sees one. A name of the type that no declaration
    /// declares is a type parameter the argument fixes, as `T` here.
    Value(Type),
}

impl Kind {
    /// The kind of a parameter bounded by `bound` alone: a constant of the
    /// integer type it names, or a type.
    pub fn of_bound(bound: &str) -> Kind {
        (crate::types::numeric_conv_target(bound).as_ref()).map_or(Kind::Type, Kind::of_type)
    }

    /// The kind whose constants have type `ty`: an integer type's, or none.
    pub fn of_type(ty: &Type) -> Kind {
        match ty {
            Type::Int => Kind::Const {
                bits: 64,
                signed: true,
            },
            Type::IntN { bits, signed } => Kind::Const {
                bits: *bits,
                signed: *signed,
            },
            _ => Kind::Type,
        }
    }

    /// Whether `n` is a constant of this kind.
    pub fn holds(&self, n: i128) -> bool {
        match *self {
            Kind::Type | Kind::Bool | Kind::Enum | Kind::Ctor | Kind::Value(_) => false,
            Kind::Const {
                bits,
                signed: false,
            } => (0..1i128 << bits).contains(&n),
            Kind::Const { bits, signed: true } => {
                (-(1i128 << (bits - 1))..1i128 << (bits - 1)).contains(&n)
            }
        }
    }
}

impl Kind {
    /// The integer type of a const kind's constants.
    pub fn int_type(&self) -> Option<Type> {
        match *self {
            Kind::Type | Kind::Bool | Kind::Enum | Kind::Ctor | Kind::Value(_) => None,
            Kind::Const {
                bits: 64,
                signed: true,
            } => Some(Type::Int),
            Kind::Const { bits, signed } => Some(Type::IntN { bits, signed }),
        }
    }
}

impl std::fmt::Display for Kind {
    /// Writes the kind as a sentence names it: a type, or a `UInt32` constant.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self, self.int_type()) {
            (Kind::Bool, _) => f.write_str("a `Bool` constant"),
            (Kind::Enum, _) => f.write_str("a variant"),
            (Kind::Ctor, _) => f.write_str("a constructor"),
            (Kind::Value(ty), _) => write!(f, "a value of `{ty}`"),
            (_, None) => f.write_str("a type"),
            (_, Some(ty)) => write!(f, "a `{ty}` constant"),
        }
    }
}

impl std::fmt::Display for TypeParam {
    /// Writes the parameter as its binder spells it: `T`, `F<_>`,
    /// `N: UInt32`, `N: UInt32 = 64` or `N: Positive`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Kind::Value(ty) = &self.kind {
            return write!(f, "{}: {ty}", self.name);
        }
        match (self.kind.int_type(), &self.default, &self.refined) {
            _ if self.kind == Kind::Ctor => write!(f, "{}<_>", self.name),
            (_, None, Some(r)) => write!(f, "{}: {r}", self.name),
            (_, Some(d), Some(r)) => write!(f, "{}: {r} = {d}", self.name),
            (None, None, _) => f.write_str(&self.name),
            (None, Some(d), _) => write!(f, "{} = {d}", self.name),
            (Some(ty), None, _) => write!(f, "{}: {ty}", self.name),
            (Some(ty), Some(d), _) => write!(f, "{}: {ty} = {d}", self.name),
        }
    }
}

impl TypeDecl {
    /// The types the declaration writes: what it stands for, then the
    /// defaults of its parameters.
    pub fn types(&self) -> impl Iterator<Item = &Type> {
        let defaults = self.type_params.iter().filter_map(|tp| tp.default.as_ref());
        std::iter::once(&self.base).chain(defaults.filter_map(Arg::ty))
    }

    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let defaults = (self.type_params.iter_mut()).filter_map(|tp| match &mut tp.default {
            Some(Arg::Type(t)) => Some(t),
            _ => None,
        });
        std::iter::once(&mut self.base).chain(defaults)
    }
}

impl TypeParam {
    /// Returns how many of `tps` a call may write: an associated
    /// constant's parameter, `B.SIZE`, takes its value from `B`'s impl.
    pub fn written(tps: &[TypeParam]) -> usize {
        tps.iter().filter(|tp| !tp.name.contains('.')).count()
    }

    /// A type parameter named `name`.
    pub fn ty(name: impl Into<String>) -> TypeParam {
        TypeParam {
            name: name.into(),
            kind: Kind::Type,
            default: None,
            of: None,
            refined: None,
        }
    }

    /// The binding that names this parameter: `T`, the constant `N`, or the
    /// constructor `F`.
    pub fn bound(&self) -> crate::types::Bound {
        use crate::types::{Bound, Ctor};
        match self.kind {
            Kind::Type => Bound::Type(Type::Param(self.name.clone().into())),
            Kind::Value(_) => Bound::Type(Type::Named(self.name.clone().into())),
            Kind::Const { .. } | Kind::Bool | Kind::Enum => {
                Bound::Const(Norm::param(self.name.clone()))
            }
            Kind::Ctor => Bound::Ctor(Ctor::param(self.name.clone())),
        }
    }
}

impl Intrinsic {
    /// The parameters the constructor takes: an inline array's element type,
    /// or a vector's lane type, then its length, a `UInt32` constant; a task's
    /// result type.
    pub fn params(self) -> &'static [TypeParam] {
        match self {
            Intrinsic::ArrayN | Intrinsic::BoundedArray | Intrinsic::Simd => {}
            Intrinsic::Array | Intrinsic::Stream | Intrinsic::Task => {
                return &Self::array_params()[..1]
            }
            Intrinsic::Int | Intrinsic::UInt | Intrinsic::SimdMask => {
                return &Self::array_params()[1..]
            }
            Intrinsic::Map => {
                static KV: std::sync::LazyLock<[TypeParam; 2]> =
                    std::sync::LazyLock::new(|| [TypeParam::ty("K"), TypeParam::ty("V")]);
                return &*KV;
            }
            _ => return &[],
        }
        Self::array_params()
    }

    fn array_params() -> &'static [TypeParam; 2] {
        static PARAMS: std::sync::OnceLock<[TypeParam; 2]> = std::sync::OnceLock::new();
        PARAMS.get_or_init(|| {
            let n = Kind::Const {
                bits: 32,
                signed: false,
            };
            [
                TypeParam::ty("T"),
                TypeParam {
                    name: "N".to_string(),
                    kind: n,
                    default: None,
                    of: None,
                    refined: None,
                },
            ]
        })
    }
}

impl Intrinsic {
    /// The owner key of the members its `impl` block declares: `Array<T, N>`
    /// keeps `Array`'s spelling and needs a key of its own, and `Int` is a type
    /// of std/logic/arithmetic.
    pub fn key(self) -> &'static str {
        match self {
            Intrinsic::ArrayN => "ArrayN",
            Intrinsic::Int => "IntN",
            Intrinsic::UInt => "UIntN",
            k => k.name(),
        }
    }
}

impl Intrinsic {
    /// The constructor as Vyrn source spells it.
    pub fn name(self) -> &'static str {
        match self {
            Intrinsic::ArrayN => "Array",
            Intrinsic::BoundedArray => "BoundedArray",
            Intrinsic::Array => "Array",
            Intrinsic::Map => "Map",
            Intrinsic::Stream => "Stream",
            Intrinsic::Task => "Task",
            Intrinsic::Simd => "Simd",
            Intrinsic::SimdMask => "SimdMask",
            Intrinsic::Int => "Int",
            Intrinsic::UInt => "UInt",
            Intrinsic::Prop => "Prop",
        }
    }

    /// Whether a value of the constructor carries the name its impls are
    /// keyed by ([`crate::types::type_key`]): a growable or small array, a
    /// `Map`, a `Stream` or a `Task`, or an inline array under its own name.
    pub fn keys_impls(self) -> bool {
        use Intrinsic::*;
        matches!(self, Array | ArrayN | BoundedArray | Map | Stream | Task)
    }
}

impl std::fmt::Display for Intrinsic {
    /// Writes the constructor as Vyrn source spells it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Type {
    pub const PROP: Type = Type::App(Head::Intrinsic(Intrinsic::Prop), Args::NONE);
}

/// The body of [`Type::children`] and [`Type::children_mut`], which differ
/// only in the reference they take: `&` or `&mut`.
macro_rules! children {
    ($t:expr, $iter:ident, $($ref_:tt)+) => {{
        let (list, args, fields, variants, boxes): (
            $($ref_)+ [Type],
            $($ref_)+ [Arg],
            $($ref_)+ [Field],
            $($ref_)+ [EnumVariant],
            [Option<$($ref_)+ Type>; 2],
        ) = match $t {
            Type::Partial(a)
            | Type::Lazy(a)
            | Type::Omit(a, _)
            | Type::Elem(a)
            | Type::Pick(a, _) => ($($ref_)+ [], $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [Some($($ref_)+ **a), None]),
            Type::Order(o) => ($($ref_)+ o.params, $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [Some($($ref_)+ o.elem), None]),
            Type::Merge(a, b) => {
                ($($ref_)+ [], $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [Some($($ref_)+ **a), Some($($ref_)+ **b)])
            }
            Type::Union(list) => (list, $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [None, None]),
            Type::App(_, args) => ($($ref_)+ [], args, $($ref_)+ [], $($ref_)+ [], [None, None]),
            Type::Record(fs) => ($($ref_)+ [], $($ref_)+ [], fs, $($ref_)+ [], [None, None]),
            Type::Enum(vs) => ($($ref_)+ [], $($ref_)+ [], $($ref_)+ [], vs, [None, None]),
            Type::Fn(params, ret) => (params, $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [Some($($ref_)+ **ret), None]),
            // No `_` arm: a new variant must say which types it holds.
            Type::Int
            | Type::IntN { .. }
            | Type::Float
            | Type::Float32
            | Type::Bool
            | Type::Unit
            | Type::Named(_)
            | Type::Literal(_)
            | Type::Param(_)
            | Type::Never
            | Type::Err => ($($ref_)+ [], $($ref_)+ [], $($ref_)+ [], $($ref_)+ [], [None, None]),
        };
        list.$iter()
            .chain(args.$iter().filter_map(|a| match a {
                Arg::Type(t) => Some(t),
                _ => None,
            }))
            .chain(fields.$iter().map(|f| $($ref_)+ f.ty))
            .chain(variants.$iter().flat_map(|v| $($ref_)+ v.payload))
            .chain(boxes.into_iter().flatten())
    }};
}

impl Type {
    /// Returns the types `self` is built from, in source order: an element,
    /// the type arguments, the fields, the variants' payloads, or a function's
    /// parameters and then its result. A leaf has none.
    /// [`crate::types::walk_type`] visits every part through it.
    pub fn children(&self) -> impl Iterator<Item = &Type> {
        children!(self, iter, &)
    }

    /// [`Type::children`], each one writable.
    pub fn children_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        children!(self, iter_mut, &mut)
    }

    /// Returns `Option<T>` as `std/option` declares it ([`crate::sums`]).
    pub fn option(t: Type) -> Type {
        crate::sums::option().of([t])
    }

    /// Returns `Result<T, E>` as `std/result` declares it.
    pub fn result(ok: Type, err: Type) -> Type {
        crate::sums::result().of([ok, err])
    }

    /// Returns the element type of an `Array`, `Array<T, N>` or `BoundedArray`,
    /// the sequences an index reads. A `Stream` is pulled, never indexed, so
    /// it answers `None`; a pass that iterates one names it beside this.
    pub fn elem(&self) -> Option<&Type> {
        match self {
            t => t.array_of().or(t.as_intrinsic().map(|(_, e, _)| e)),
        }
    }

    /// Returns the type `x.nth(i)` reads in place: an array's element or a
    /// `Map`'s key.
    pub fn nth(&self) -> Option<&Type> {
        self.elem().or(self.map_of().map(|(k, _)| k))
    }

    /// Returns the declaration `name` applied to the types `args`.
    pub fn app(name: impl Into<String>, args: impl IntoIterator<Item = Type>) -> Type {
        Type::App(
            Head::Decl(name.into().into()),
            args.into_iter().map(Arg::Type).collect(),
        )
    }

    /// Returns `Simd<lane, n>`, and `SimdMask<n>` where the lanes are `Bool`s.
    pub fn simd(lane: Type, n: usize) -> Type {
        crate::vector::with(lane, Norm::lit(n as i128))
    }

    /// Returns `Array<T, N>`, `BoundedArray<T, N>` or `Simd<T, N>`.
    pub fn inline(k: Intrinsic, elem: Type, n: usize) -> Type {
        Type::App(
            Head::Intrinsic(k),
            [Arg::Type(elem), Arg::Const(Norm::lit(n as i128))].into(),
        )
    }

    /// Returns the constructor, element and length of a type
    /// [`Type::inline`] built: one whose length is a literal, as every type
    /// of an instance's body is.
    pub fn as_inline(&self) -> Option<(Intrinsic, &Type, usize)> {
        let (k, e, n) = self.as_intrinsic()?;
        Some((k, e, n.size()?))
    }

    /// Returns the constructor, element and length of `Array<T, N>` or
    /// `BoundedArray<T, N>`, the length a literal or a const parameter.
    pub fn as_intrinsic(&self) -> Option<(Intrinsic, &Type, &Norm)> {
        match self {
            Type::App(Head::Intrinsic(k), args) => match args.as_slice() {
                [Arg::Type(e), Arg::Const(n)] => Some((*k, e, n)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the type is one of the sequences [`Type::elem`] answers for.
    pub fn is_seq(&self) -> bool {
        self.elem().is_some()
    }

    /// An integer of a size the machine has, or of a parameter's
    /// ([`Type::open_int`]).
    pub fn is_integral(&self) -> bool {
        matches!(self, Type::Int | Type::IntN { .. }) || self.open_int().is_some()
    }

    /// `Int<n>` or `UInt<n>`. `Int<64>` is `Int64`, so a type has one form and
    /// one name.
    pub fn sized(signed: bool, n: Norm) -> Type {
        match n.size() {
            Some(64) if signed => Type::Int,
            Some(bits @ (8 | 16 | 32 | 64)) => Type::IntN {
                bits: bits as u8,
                signed,
            },
            _ => {
                let k = match signed {
                    true => Intrinsic::Int,
                    false => Intrinsic::UInt,
                };
                Type::App(Head::Intrinsic(k), [Arg::Const(n)].into())
            }
        }
    }

    /// Whether `Int<N>` or `UInt<N>` is signed, where no instance has fixed `N`.
    pub fn open_int(&self) -> Option<bool> {
        match self {
            Type::App(Head::Intrinsic(Intrinsic::Int), _) => Some(true),
            Type::App(Head::Intrinsic(Intrinsic::UInt), _) => Some(false),
            _ => None,
        }
    }

    /// Whether an integer is signed, and its bits.
    pub fn int_size(&self) -> Option<(bool, Norm)> {
        match self {
            Type::Int => Some((true, Norm::lit(64))),
            Type::IntN { bits, signed } => Some((*signed, Norm::lit(i128::from(*bits)))),
            Type::App(Head::Intrinsic(k @ (Intrinsic::Int | Intrinsic::UInt)), args) => {
                Some((*k == Intrinsic::Int, args.first()?.norm()?.clone()))
            }
            _ => None,
        }
    }

    /// An integer or a float.
    pub fn is_numeric(&self) -> bool {
        self.is_integral() || matches!(self, Type::Float | Type::Float32)
    }

    /// A number, `Bool` or `String`: a value the language compares, renders and
    /// validates itself.
    pub fn is_scalar(&self) -> bool {
        self.is_numeric() || matches!(self, Type::Bool) || self.is_string()
    }

    /// Returns a SIMD type's lane count and lane type; a mask's lane is a `Bool`.
    pub fn lanes(&self) -> Option<(u8, Type)> {
        let (lane, n) = crate::vector::of(self)?;
        Some((u8::try_from(n.size()?).ok()?, lane.clone()))
    }

    /// Returns `String`, the refinement type `std/strings` declares over
    /// `Array<UInt8>` ([`crate::prelude::ambient_type`]).
    pub fn string() -> Type {
        static NAME: std::sync::OnceLock<Name> = std::sync::OnceLock::new();
        Type::Named(NAME.get_or_init(|| STRING.into()).clone())
    }

    /// Whether this is `String`. [`crate::types::resolve`] keeps the name, so
    /// a resolved type answers too.
    pub fn is_string(&self) -> bool {
        matches!(self, Type::Named(n) if n == STRING)
    }

    /// `String` or `Array<UInt8>`: one word, the address of a block of bytes,
    /// which a host boundary crosses as its bytes.
    pub fn is_bytes(&self) -> bool {
        self.is_string()
            || self.array_of()
                == Some(&Type::IntN {
                    bits: 8,
                    signed: false,
                })
    }

    /// Returns `Array<t>`.
    pub fn array(t: Type) -> Type {
        Type::App(Head::Intrinsic(Intrinsic::Array), [Arg::Type(t)].into())
    }

    /// Returns the element type of `Array<T>`, the heap array.
    pub fn array_of(&self) -> Option<&Type> {
        match self {
            Type::App(Head::Intrinsic(Intrinsic::Array), args) => args.first()?.ty(),
            _ => None,
        }
    }

    /// [`Type::array_of`], taking the type out.
    pub fn into_array(self) -> Option<Type> {
        self.array_of().cloned()
    }

    /// Returns `Map<k, v>`.
    pub fn map(k: Type, v: Type) -> Type {
        Type::App(
            Head::Intrinsic(Intrinsic::Map),
            [Arg::Type(k), Arg::Type(v)].into(),
        )
    }

    /// The name a program's use of this type is noted by in [`Program::heads`]: an intrinsic
    /// constructor's or a float's.
    pub(crate) fn called_head(&self) -> Option<&'static str> {
        match self {
            Type::App(Head::Intrinsic(i), _) => Some(i.name()),
            Type::Float => Some("Float64"),
            Type::Float32 => Some("Float32"),
            _ => None,
        }
    }

    /// Returns the key and value types of `Map<K, V>`.
    pub fn map_of(&self) -> Option<(&Type, &Type)> {
        match self {
            Type::App(Head::Intrinsic(Intrinsic::Map), args) => match args.as_slice() {
                [Arg::Type(k), Arg::Type(v)] => Some((k, v)),
                _ => None,
            },
            _ => None,
        }
    }

    /// [`Type::map_of`], taking the types out.
    pub fn into_map(self) -> Option<(Type, Type)> {
        self.map_of().map(|(k, v)| (k.clone(), v.clone()))
    }

    /// Returns `Stream<t>`.
    pub fn stream(t: Type) -> Type {
        Type::App(Head::Intrinsic(Intrinsic::Stream), [Arg::Type(t)].into())
    }

    /// Returns the element type of `Stream<T>`.
    pub fn stream_of(&self) -> Option<&Type> {
        match self {
            Type::App(Head::Intrinsic(Intrinsic::Stream), args) => args.first()?.ty(),
            _ => None,
        }
    }

    /// Returns `Task<t>`.
    pub fn task(t: Type) -> Type {
        Type::App(Head::Intrinsic(Intrinsic::Task), [Arg::Type(t)].into())
    }

    /// Returns the result type of `Task<T>`.
    pub fn task_of(&self) -> Option<&Type> {
        match self {
            Type::App(Head::Intrinsic(Intrinsic::Task), args) => args.first()?.ty(),
            _ => None,
        }
    }

    /// Returns the constructor of a type the compiler supplies.
    pub fn intrinsic(&self) -> Option<Intrinsic> {
        match self {
            Type::App(Head::Intrinsic(k), _) => Some(*k),
            _ => None,
        }
    }

    /// Every variant's name, as data for coverage tests.
    ///
    /// [`Type::variant_name`] is an exhaustive `match`, so a new variant stops
    /// the compile until it is named; this list lets a test fail when a variant
    /// has no case (PR #173). `vyrn-codegen` asserts every variant has a layout,
    /// and [`crate::codec`] that every variant has one wire verdict.
    pub const VARIANTS: &'static [&'static str] = &[
        "Int", "IntN", "Float", "Float32", "Bool", "Unit", "Named", "Literal", "Union", "Record",
        "Omit", "Pick", "Merge", "Partial", "Enum", "Param", "App", "Order", "Elem", "Fn", "Lazy",
        "Never", "Err",
    ];

    /// Returns the variant's name. The `match` fails to compile when a variant
    /// is added (see [`Type::VARIANTS`]).
    pub fn variant_name(&self) -> &'static str {
        match self {
            Type::Int => "Int",
            Type::IntN { .. } => "IntN",
            Type::Float => "Float",
            Type::Float32 => "Float32",
            Type::Bool => "Bool",
            Type::Unit => "Unit",
            Type::Named(_) => "Named",
            Type::Literal(_) => "Literal",
            Type::Union(_) => "Union",
            Type::Record(_) => "Record",
            Type::Omit(..) => "Omit",
            Type::Pick(..) => "Pick",
            Type::Merge(..) => "Merge",
            Type::Partial(_) => "Partial",
            Type::Enum(_) => "Enum",
            Type::Param(_) => "Param",
            Type::App(..) => "App",
            Type::Order(_) => "Order",
            Type::Elem(_) => "Elem",
            Type::Fn(..) => "Fn",
            Type::Lazy(_) => "Lazy",
            Type::Never => "Never",
            Type::Err => "Err",
        }
    }
}

/// The name a type parameter was written with. The checker renames a
/// callee's parameters apart as `T'n` while it solves one call, and no
/// identifier holds a `'`.
pub fn written_param(n: &str) -> &str {
    n.split_once('\'').map_or(n, |(w, _)| w)
}

/// The name of a tuple in its literal and in its pattern, where a declared record
/// has its own.
pub const TUPLE: &str = "@tuple";

/// Whether `fields` are a tuple's, `0`, `1` and so on: no identifier starts with a
/// digit.
pub fn positional(fields: &[Field]) -> bool {
    fields
        .first()
        .is_some_and(|f| f.name.starts_with(|c: char| c.is_ascii_digit()))
}

impl Type {
    /// `(A, B)`: the record of `parts` by position.
    pub fn tuple(parts: Vec<Type>) -> Type {
        let fields = parts.into_iter().enumerate();
        Type::Record(
            fields
                .map(|(i, ty)| Field {
                    name: i.to_string(),
                    ty,
                    placed: false,
                })
                .collect(),
        )
    }
}

impl std::fmt::Display for Type {
    /// Writes the type as Vyrn source spells it, by linked names. A sentence
    /// writes it through [`Speech::ty`] instead.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Said(self, None).fmt(f)
    }
}

/// A type written for a sentence: [`Type`]'s `Display`, with each declared
/// name spelled by the [`Speech`] when there is one.
pub struct Said<'a>(&'a Type, Option<&'a Speech<'a>>);

impl<'a> std::fmt::Display for Said<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let say = |t: &'a Type| Said(t, self.1);
        let name = |n: &str| match self.1 {
            Some(s) => s.name(n),
            None => n.to_string(),
        };
        match self.0 {
            Type::Int => write!(f, "Int64"),
            Type::IntN { bits, signed } => {
                write!(f, "{}Int{bits}", if *signed { "" } else { "U" })
            }
            Type::Float => write!(f, "Float64"),
            Type::Float32 => write!(f, "Float32"),
            Type::Bool => write!(f, "Bool"),
            Type::Unit => write!(f, "Unit"),
            Type::Named(n) => write!(f, "{}", name(n)),
            Type::Literal(l) => write!(f, "{l}"),
            Type::Union(ms) => {
                let ms: Vec<String> = ms.iter().map(|m| say(m).to_string()).collect();
                write!(f, "{}", ms.join(" | "))
            }
            Type::Param(n) => write!(f, "{}", written_param(n)),
            Type::Record(fields) if positional(fields) => {
                f.write_str("(")?;
                for (i, part) in fields.iter().enumerate() {
                    let sep = if i == 0 { "" } else { ", " };
                    write!(f, "{sep}{}", say(&part.ty))?;
                }
                f.write_str(")")
            }
            Type::Record(fields) => {
                write!(f, "{{ ")?;
                for (i, fld) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}: {}", fld.name, say(&fld.ty))?;
                }
                write!(f, " }}")
            }
            Type::Omit(b, keys) => write!(f, "Omit<{}, {}>", say(b), keys.join(", ")),
            Type::Pick(b, keys) => write!(f, "Pick<{}, {}>", say(b), keys.join(", ")),
            Type::Merge(a, b) => write!(f, "Merge<{}, {}>", say(a), say(b)),
            Type::Order(o) => o.write(f, &say(o.elem())),
            Type::Elem(o) => write!(f, "Elem<{}>", say(o)),
            Type::Partial(b) => write!(f, "Partial<{}>", say(b)),
            // `resolve` turns `Option<T>` and `Result<T, E>` into variant lists;
            // a diagnostic still names them as the user wrote them.
            Type::Enum(vs) => match crate::sums::of_variants(vs) {
                Some(sum) => {
                    write!(f, "{}<", sum.name)?;
                    for (i, t) in sum.args(vs).enumerate() {
                        let sep = if i == 0 { "" } else { ", " };
                        write!(f, "{sep}{}", say(t))?;
                    }
                    write!(f, ">")
                }
                _ => {
                    for (i, v) in vs.iter().enumerate() {
                        let sep = if i == 0 { "" } else { " | " };
                        write!(f, "{sep}{}", name(&v.name))?;
                    }
                    Ok(())
                }
            },
            Type::App(head, args) => {
                let aliases = self.1.map_or(&[][..], |s| &s.table.aliases);
                if let Some(t) = aliases.iter().find_map(|a| a.of(self.0)) {
                    return write!(f, "{}", Said(&t, self.1));
                }
                match head {
                    Head::Decl(n) => f.write_str(&name(n))?,
                    Head::Intrinsic(k) => write!(f, "{k}")?,
                    Head::Param(n) => f.write_str(written_param(n))?,
                }
                if args.is_empty() {
                    return Ok(());
                }
                f.write_str("<")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    match a {
                        Arg::Type(t) => write!(f, "{}", say(t))?,
                        a => write!(f, "{a}")?,
                    }
                }
                f.write_str(">")
            }
            Type::Fn(params, ret) => {
                let ps: Vec<String> = params.iter().map(|p| say(p).to_string()).collect();
                write!(f, "fn({})", ps.join(", "))?;
                if **ret != Type::Unit {
                    write!(f, " -> {}", say(ret))?;
                }
                Ok(())
            }
            Type::Lazy(inner) => write!(f, "lazy {}", say(inner)),
            Type::Never => write!(f, "Never"),
            Type::Err => write!(f, "<type error>"),
        }
    }
}

/// Every declaration whose name two modules declare, every impl method its
/// type's rename moved, and every declaration and variant of an injected
/// runtime module, keyed by its linked name: the name its module wrote, and
/// that module.
/// The loader fills it where it renames apart (`log` becomes `log__from1`, and
/// `Json` of `std/json` becomes `json$Json`).
/// A sentence reads it through a [`Speech`], so a refusal never names a
/// linked name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spellings {
    /// Linked name -> (written name, module key).
    pub decls: std::collections::BTreeMap<String, (String, String)>,
    /// The path each module wrote to import another, keyed
    /// `(importer, imported)` by module key.
    pub paths: std::collections::BTreeMap<(String, String), String>,
    /// The root module's key, which a diagnostic's `None` file means.
    pub root: String,
    /// Each alias of a record with arguments, `type Circle<T> = Ball<T, 2>`.
    pub aliases: Vec<Alias>,
}

/// An alias a sentence names a type by ([`Speech::ty`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Alias {
    pub name: String,
    pub params: Vec<TypeParam>,
    pub of: Type,
}

impl Alias {
    /// `ty` by the alias's name; `None` where the alias names another type.
    fn of(&self, ty: &Type) -> Option<Type> {
        let mut solved = Default::default();
        crate::types::solve_param(&self.of, ty, &mut solved);
        if crate::types::substitute(&self.of, &solved) != *ty {
            return None;
        }
        let args: Option<Vec<Arg>> = (self.params.iter())
            .map(|p| solved.get(&p.name)?.arg())
            .collect();
        Some(match args? {
            args if args.is_empty() => Type::Named(self.name.as_str().into()),
            args => Type::App(Head::Decl(self.name.as_str().into()), args.into()),
        })
    }
}

impl Spellings {
    /// How a sentence in module `from` spells a declaration.
    pub fn speech<'a>(&'a self, from: Option<&'a str>) -> Speech<'a> {
        Speech {
            table: self,
            from,
            qualified: Vec::new(),
        }
    }

    /// Whether `recv.name(..)`, written in `home` (`None` the root), may
    /// dispatch to a method of one of `protocols` that declares `name` while a
    /// function has the name too: `home` reaches the protocol's module, and
    /// every module reaches a prelude protocol `protocols` does not replace
    /// ([`crate::prelude::protocols`]). The
    /// form picks the declaration, so `x.len()` is the method and `len(x)` the
    /// function; a module that reaches no such protocol, std included, calls
    /// the function either way, as in its own load.
    pub fn reaches_method(
        &self,
        protocols: &[ProtocolDecl],
        home: Option<&str>,
        name: &str,
    ) -> bool {
        let home = home.unwrap_or(&self.root);
        let declares = |p: &&ProtocolDecl| {
            (p.methods.iter()).any(|m| m.name == name && m.result_cap.is_none())
        };
        crate::prelude::protocol_declares(protocols, name)
            || (protocols.iter().filter(declares))
                .any(|p| self.reaches(home, p.module.as_deref().unwrap_or(&self.root)))
    }

    /// Whether module `from` is `to` or imports it, through any chain of
    /// path imports.
    pub fn reaches(&self, from: &str, to: &str) -> bool {
        // The walk allocates; a module or its direct import answers without it.
        if from == to || (self.paths.keys()).any(|(i, t)| i == from && t == to) {
            return true;
        }
        let mut seen = std::collections::BTreeSet::from([from]);
        let mut next = vec![from];
        while let Some(m) = next.pop() {
            if m == to {
                return true;
            }
            let imported = (self.paths.keys())
                .filter(|(i, _)| i == m)
                .map(|(_, t)| t.as_str());
            next.extend(imported.filter(|t| seen.insert(t)));
        }
        false
    }

    /// The path module `from` wrote to import module `m`, else `m`'s key.
    pub fn import_path<'a>(&'a self, from: &str, m: &'a str) -> &'a str {
        let path = self.paths.get(&(from.to_string(), m.to_string()));
        path.map_or(m, String::as_str)
    }

    /// The name the declaration `linked` was written as.
    pub fn written<'a>(&'a self, linked: &'a str) -> &'a str {
        let linked = full_name(linked).unwrap_or(linked);
        self.decls.get(linked).map_or(linked, |(w, _)| w)
    }

    /// [`Spellings::unlink`] of a refusal that is one sentence.
    pub fn unlinked(&self, mut text: String) -> String {
        self.unlink(&mut text);
        text
    }

    /// Writes each linked name `text` shows as a word as its declaration was
    /// written: what a sentence built without a [`Speech`] is due.
    pub fn unlink(&self, text: &mut String) {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        let mut at = 0;
        while let Some(start) = text[at..].find(word).map(|i| at + i) {
            let end = text[start..]
                .find(|c| !word(c))
                .map_or(text.len(), |i| start + i);
            let linked = &text[start..end];
            at = end;
            if self.decls.get(linked).is_some_and(|(w, _)| w != linked) {
                let written = self.speech(None).name(linked);
                text.replace_range(start..end, &written);
                at = start + written.len();
            }
        }
    }
}

/// How one sentence spells declarations. A declaration reads as its module
/// wrote it. Where the sentence shows two declarations of one spelling, each
/// one declared outside the sentence's module adds the path the sentence's
/// module imports it by (`Cfg from "./lib/cfg"`), else its module key.
pub struct Speech<'a> {
    table: &'a Spellings,
    from: Option<&'a str>,
    qualified: Vec<String>,
}

impl<'a> Speech<'a> {
    /// `types` as the sentence's module reads them.
    pub fn reads(&self, types: &'a dyn crate::types::Decls) -> crate::types::Read<'a> {
        crate::types::Read {
            types,
            module: self.from,
        }
    }

    /// The speech for one sentence that shows `types` and the declarations
    /// `names`.
    pub fn sentence(&self, types: &[&Type], names: &[&str]) -> Speech<'a> {
        let mut shown: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        for t in types {
            crate::loader::type_heads(t, &mut |n| shown.push(n.to_string()));
        }
        shown.sort();
        shown.dedup();
        let table = self.table;
        let qualified = (shown.iter())
            .filter(|n| (shown.iter()).any(|m| m != *n && table.written(m) == table.written(n)))
            .cloned()
            .collect();
        Speech { qualified, ..*self }
    }

    /// The declaration `linked` as this sentence spells it: an impl method
    /// `Filterable$Array$filter` as `Array.filter`, with no operand's key, and
    /// a short function ([`short_name`]) as its full one.
    pub fn name(&self, linked: &str) -> String {
        let linked = full_name(linked).unwrap_or(linked);
        let written = self.table.written(linked);
        // A derived name (`derive$json$jsonEncoders$t..`) has more parts.
        let mut parts = written.split('$');
        if let (Some(p), Some(key), Some(method), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            if p.starts_with(|c: char| c.is_ascii_uppercase()) {
                let key = key.split(BY).next().unwrap_or(key);
                return format!("{key}.{method}");
            }
        }
        let from = self.from.unwrap_or(&self.table.root);
        match self.table.decls.get(linked) {
            Some((_, m)) if m.as_str() != from && self.qualified.iter().any(|q| q == linked) => {
                format!("{written} from \"{}\"", self.table.import_path(from, m))
            }
            _ => written.to_string(),
        }
    }

    /// `ty` as this sentence spells it.
    pub fn ty<'b>(&'b self, ty: &'b Type) -> Said<'b> {
        Said(ty, Some(self))
    }

    /// The `types` and the declarations `names` of one sentence, spelled.
    pub fn say<const T: usize, const N: usize>(
        &self,
        types: [&Type; T],
        names: [&str; N],
    ) -> ([String; T], [String; N]) {
        let s = self.sentence(&types, &names);
        (types.map(|t| s.ty(t).to_string()), names.map(|n| s.name(n)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub id: Id,
}

/// The step a [`Stmt::Store`] writes through: a field, at the slot of the
/// name it spells, or an element.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Field(String, Id),
    Index(Expr),
}

/// A [`Step`] borrowed from a place written as an expression (`a.f[i]`).
#[derive(Debug, Clone, Copy)]
pub enum At<'a> {
    Field(&'a str, Id),
    Index(&'a Expr),
}

impl Step {
    pub fn at(&self) -> At<'_> {
        match self {
            Step::Field(f, id) => At::Field(f, *id),
            Step::Index(e) => At::Index(e),
        }
    }
}

impl At<'_> {
    pub fn to_step(self) -> Step {
        match self {
            At::Field(f, id) => Step::Field(f.to_string(), id),
            At::Index(e) => Step::Index(e.clone()),
        }
    }
}

/// How a [`Stmt::ForIn`] goes over what it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Turns {
    /// `for x in xs`: one turn after another, each over a borrowed element.
    Borrow,
    /// `for x in consume xs`: each `x` is an owned element, and the container is dead after
    /// the loop. A loop over a temporary, such as `for o in diff(..)`, consumes without the
    /// word.
    Consume,
    /// `parallel i in run`: turns that may run at once, of a value that implements `Lanes`.
    AtOnce,
    /// `await parallel i in run`: [`Turns::AtOnce`], and a device may still run them where the
    /// statement after the loop begins. That one waits for them
    /// ([`crate::loader::TURNS_LANDED`]).
    Awaited,
}

/// The rules of a declaration's `where` clauses, which all hold: `where a where b`. They
/// read as one expression, `a && b`, so a pass that asks only what holds sees no names.
#[derive(Clone, PartialEq)]
pub struct Rules {
    /// The rules joined by `&&` from the left.
    all: Expr,
    /// The name of each rule, in order; empty for one rule without a name.
    names: Vec<Option<String>>,
    /// Set where the rules of one result have different guards.
    pub mixed: bool,
}

/// One rule of [`Rules`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhereRule<'a> {
    pub name: Option<&'a str>,
    pub holds: &'a Expr,
}

impl Rules {
    /// The rule `holds`, with the name its `where` gives it.
    pub fn one(name: Option<String>, holds: Expr) -> Rules {
        let names = name.map_or_else(Vec::new, |n| vec![Some(n)]);
        Rules {
            all: holds,
            names,
            mixed: false,
        }
    }

    /// How many rules there are, one at least.
    pub fn count(&self) -> usize {
        self.names.len().max(1)
    }

    /// These rules, then those of `more`.
    pub fn and(mut self, more: Rules) -> Rules {
        if self.names.is_empty() {
            self.names.push(None);
        }
        self.mixed |= more.mixed;
        for (name, holds) in more.into_rules() {
            self.names.push(name);
            let line = holds.line();
            self.all = Expr::Binary {
                op: BinOp::And,
                lhs: Box::new(self.all),
                rhs: Box::new(holds),
                line,
                id: Id::NEW,
            };
        }
        self
    }

    /// The rules of `first` and of `more`, where either may have none.
    pub fn join(first: Option<Rules>, more: Option<Rules>) -> Option<Rules> {
        match (first, more) {
            (Some(a), Some(b)) => Some(a.and(b)),
            (a, b) => a.or(b),
        }
    }

    /// Each rule in the order written.
    pub fn each(&self) -> Vec<WhereRule<'_>> {
        let (mut at, mut out) = (&self.all, Vec::with_capacity(self.count()));
        for k in (0..self.count()).rev() {
            let name = self.names.get(k).and_then(|n| n.as_deref());
            let holds = match at {
                Expr::Binary { lhs, rhs, .. } if k > 0 => {
                    at = lhs;
                    rhs
                }
                _ => at,
            };
            out.push(WhereRule { name, holds });
        }
        out.reverse();
        out
    }

    /// [`Rules::each`], owned.
    pub fn into_rules(self) -> Vec<(Option<String>, Expr)> {
        let count = self.count();
        let (mut at, mut names) = (self.all, self.names);
        names.resize(count, None);
        let mut out = Vec::with_capacity(count);
        while let Some(name) = names.pop() {
            at = match at {
                Expr::Binary { lhs, rhs, .. } if !names.is_empty() => {
                    out.push((name, *rhs));
                    *lhs
                }
                last => {
                    out.push((name, last));
                    break;
                }
            };
        }
        out.reverse();
        out
    }

    /// The one expression all the rules make.
    pub fn whole(self) -> Expr {
        self.all
    }

    /// The names of the rules that have one.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().flatten().map(String::as_str)
    }
}

/// One rule without a name prints as its expression, which is all it is.
impl std::fmt::Debug for Rules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.names.is_empty() {
            true => self.all.fmt(f),
            false => f
                .debug_tuple("Rules")
                .field(&self.names)
                .field(&self.all)
                .finish(),
        }
    }
}

impl From<Expr> for Rules {
    fn from(holds: Expr) -> Rules {
        Rules::one(None, holds)
    }
}

impl std::ops::Deref for Rules {
    type Target = Expr;

    fn deref(&self) -> &Expr {
        &self.all
    }
}

impl std::ops::DerefMut for Rules {
    fn deref_mut(&mut self) -> &mut Expr {
        &mut self.all
    }
}

/// A statement. `if` also has an expression form, [`Expr::IfExpr`]; `match` is
/// an [`Expr::Match`] whose position the checker reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// `let [mut] name [: Type [where clause]] = value`. The clause is a
    /// promise ([`crate::core::check::Promise`]).
    Let {
        name: String,
        mutable: bool,
        ty: Option<Type>,
        clause: Option<Rules>,
        value: Expr,
        line: usize,
        /// See [`Binder::col`].
        col: usize,
        id: Id,
    },
    /// Legal only for a `mut` binding.
    Assign {
        name: String,
        value: Expr,
        line: usize,
        id: Id,
    },
    /// `name base.. leaf = value` on a `mut` binding: the store into a field or
    /// an element, whole from the parser to the core. `base` is the path from
    /// the root to the place the leaf writes into, root first; `a[i].f = v` is
    /// `base: [Index(i)]`, `leaf: Field(f)`. The read `a[i]` is `@at(a, i)`.
    Store {
        name: String,
        base: Vec<Step>,
        leaf: Step,
        value: Expr,
        line: usize,
        id: Id,
    },
    /// `return [expr]`.
    Return {
        value: Option<Expr>,
        line: usize,
        id: Id,
    },
    /// Exits the innermost loop. Unlabeled; the checker refuses it outside a
    /// loop.
    Break { line: usize, id: Id },
    /// Skips to the innermost loop's next iteration. Unlabeled; the checker
    /// refuses it outside a loop.
    Continue { line: usize, id: Id },
    /// `if cond { .. } [else { .. }]`.
    If {
        cond: Expr,
        then_block: Block,
        else_block: Option<Block>,
        line: usize,
        id: Id,
    },
    /// `while cond where invariant { .. }`: the invariant holds at the loop's
    /// head ([`crate::core::check::Invariant`]).
    While {
        cond: Expr,
        invariant: Option<Rules>,
        body: Block,
        line: usize,
        id: Id,
    },
    /// `for var in iter { .. }` over a container or a [`BinOp::Range`], or
    /// `parallel var in iter { .. }`; `var` is immutable and scoped to the body.
    ForIn {
        var: String,
        /// See [`Binder::col`].
        col: usize,
        iter: Expr,
        body: Block,
        line: usize,
        turns: Turns,
        id: Id,
    },
    /// `drop name`: frees a heap value the compiler cannot prove dead and
    /// consumes the binding.
    Drop { name: String, line: usize, id: Id },
    /// An expression evaluated for its effects.
    Expr(Expr, Id),
    /// `region { .. }`: an arena scope. Its allocations are freed when the block
    /// exits, and the checker refuses a value that escapes it.
    ///
    /// `region in a { .. }` takes its memory from the allocator `a`: `open` is the call
    /// `open(a)` of `std/allocators`, and every allocation until the block ends comes from `a`.
    Region {
        open: Option<Box<Stmt>>,
        body: Block,
        line: usize,
        id: Id,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
    /// `p ==> q`: an implication, which only a result clause reads
    /// (`core::check::Implied`); the checker refuses it in a body.
    Implies,
    /// `a..b`: the integers from `a` to the one before `b`, which only a `for`
    /// reads. Its type is theirs.
    Range,
    /// `s =~ "pattern"`: a full regular-expression match. The pattern is a
    /// string literal, compiled to a DFA at compile time.
    Match,
    // Operands share one integer type. `Shr` is arithmetic on a signed operand
    // and logical on an unsigned one. An out-of-range shift traps, or is a
    // compile error for a constant amount.
    BitAnd, // &
    BitOr,  // |
    BitXor, // ^
    Shl,    // <<
    Shr,    // >>
}

/// An operator of one operand or two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Un(UnOp),
    Bin(BinOp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    /// `~`, within the operand's width.
    BitNot,
}

/// How a call was written.
#[derive(Debug, Clone, PartialEq)]
pub enum CallForm {
    /// `name(args)`, or a call a desugaring made.
    Plain,
    /// `recv.name(..)`: `args[0]` is the receiver, and a refusal numbers the
    /// arguments after it (#577).
    Method,
    /// `recv::P.name(..)`: a method call that means `name` as protocol `P`
    /// declares it. `P` is spelled as an impl head spells it.
    Protocol(Name),
    /// `F.name(args)`: the static member `name` of the constructor
    /// parameter `F`'s bound. `args` are the written arguments.
    Static(String),
}

/// Which parameters a call's arguments go to, where some are written with a name.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Given {
    /// Argument `i` goes to parameter `i`.
    #[default]
    InOrder,
    /// As the parser reads it: the last arguments have these names.
    Named(Box<[ArgName]>),
    /// As the checker leaves it: argument `i` goes to parameter `i`, and they
    /// run in this order, which is the written one.
    Runs(Box<[usize]>),
}

/// The name an argument is written with.
#[derive(Debug, Clone, PartialEq)]
pub struct ArgName {
    pub name: String,
    pub line: usize,
    pub id: Id,
}

impl Given {
    /// The names the last arguments are written with.
    pub fn names(&self) -> &[ArgName] {
        match self {
            Given::Named(names) => names,
            _ => &[],
        }
    }
}

/// What the word before a call says of it: nothing, `await f(..)`, which waits
/// for the call here, or `fork f(..)`, which starts it in a task of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Plain,
    Await,
    Fork,
}

impl CallForm {
    /// Whether `args[0]` is a written receiver.
    pub fn has_receiver(&self) -> bool {
        matches!(self, CallForm::Method | CallForm::Protocol(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(i64, Id),
    /// A byte literal `'c'`: an integer literal the checker defaults to `UInt8`.
    /// Backends treat it as [`Expr::Int`].
    Byte(u8, Id),
    Float(f64, Id),
    Bool(bool, Id),
    /// Already decoded.
    Str(String, Id),
    Var {
        name: String,
        line: usize,
        id: Id,
    },
    Unary {
        op: UnOp,
        expr: Box<Expr>,
        line: usize,
        id: Id,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        line: usize,
        id: Id,
    },
    /// A call. `None` is an [`Expr::Var`].
    Call {
        name: String,
        args: Vec<Expr>,
        form: CallForm,
        given: Given,
        mark: Mark,
        /// Explicit type arguments, as in `fromJson<Shape>(s)`; usually empty.
        /// The checker seeds the solve with them and infers the rest, so a
        /// partial list is legal and an over-long one is refused. Backends read
        /// them only where the arguments cannot answer.
        type_args: Vec<Arg>,
        line: usize,
        id: Id,
    },
    /// An arm is a single expression, or a block when `stmt_pos` holds.
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
        /// Set by `Stmt::Expr` and the `if let` desugar: the `match` stands
        /// directly in statement position, where a block arm is legal. Every
        /// other synthesized `match` is false.
        stmt_pos: bool,
        nest: Option<Box<Nest>>,
        line: usize,
        id: Id,
    },
    /// `if` in expression position; each branch is one expression, and an
    /// `else if` is a nested `IfExpr`. `else_branch` is `None` only when the
    /// source omits `else`, which the checker refuses, so backends may assume
    /// `Some`.
    IfExpr {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Option<Box<Expr>>,
        line: usize,
        id: Id,
    },
    /// `expr?`: unwraps an `Option` or `Result`, or returns its `None` or `Err`
    /// from the enclosing function.
    Try {
        expr: Box<Expr>,
        line: usize,
        id: Id,
    },
    /// `User { name: 1, age: 30 }`.
    StructLit {
        name: String,
        /// The alias of the record with arguments the program built it by, `Ids` of
        /// `type Ids = Page<Int64>`: the value takes the arguments the alias writes.
        alias: Option<String>,
        fields: Vec<(String, Expr)>,
        line: usize,
        id: Id,
    },
    Field {
        expr: Box<Expr>,
        field: String,
        line: usize,
        id: Id,
    },
    /// `Age?(n)`: yields `None` when the refinement fails instead of aborting.
    /// A value type writes its arguments, `Index<xs>?(i)`.
    TryConstruct {
        name: String,
        type_args: Vec<Arg>,
        args: Vec<Expr>,
        line: usize,
        id: Id,
    },
    /// `[a, b, c]`, typed `Array<T, N>`.
    ArrayLit {
        elems: Vec<Expr>,
        line: usize,
        id: Id,
    },
    /// `[:]` or `["a": 1, "b": 2]`, entries in written order. The value type
    /// comes from the expected `Map` type.
    MapLit {
        entries: Vec<(Expr, Expr)>,
        line: usize,
        id: Id,
    },
    /// `x -> expr`, `(x, y: T) -> expr` or `x -> { block }`. A parameter with
    /// no type written takes the expected `fn` type's; outer locals are
    /// captured by read.
    Lambda {
        params: Vec<LambdaParam>,
        body: LambdaBody,
        line: usize,
        /// The column of the first token. With `line` it keys the lifted
        /// function, so two lambdas on one line are two functions (#459).
        col: usize,
        id: Id,
    },
    /// `forall var: ty, body`, in a result clause only: `body` holds for every
    /// `var` of `ty`. The checker admits the frame form `fact_flow` reads.
    Forall {
        var: String,
        ty: Type,
        body: Box<Expr>,
        line: usize,
        id: Id,
    },
    /// `all(var in lo..hi, body)`, or `any(..)` where `any`, in a clause
    /// only: `body` holds for each `Int64` `var` with `lo <= var < hi`, or
    /// for one.
    Bounded {
        any: bool,
        var: String,
        lo: Box<Expr>,
        hi: Box<Expr>,
        body: Box<Expr>,
        line: usize,
        id: Id,
    },
    /// `consume place`: moves the value out; the place is dead from here.
    /// `movecheck` refuses a `place` that is not a `Var` or a
    /// `Field` chain. Backends lower it as its operand, without a copy.
    Consume {
        place: Box<Expr>,
        line: usize,
        id: Id,
    },
}

/// A lambda's body: one expression, or a block that uses `return`.
#[derive(Debug, Clone, PartialEq)]
pub enum LambdaBody {
    Expr(Box<Expr>),
    Block(Block),
}

/// A match arm's body: one expression, or a block that yields nothing. The
/// checker allows a block in statement position only.
#[derive(Debug, Clone, PartialEq)]
pub enum ArmBody {
    Expr(Expr),
    Block(Block),
}

impl ArmBody {
    /// Returns the body's expression, or `None` for a block body.
    pub fn as_expr(&self) -> Option<&Expr> {
        match self {
            ArmBody::Expr(e) => Some(e),
            ArmBody::Block(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    /// Other names of the payloads, each with the binder it stands for. Only
    /// [`crate::patterns`] gives one.
    pub alias: Vec<(Binder, String)>,
    /// Where the body stands under more than one alternative.
    pub shared: Option<Box<Shared>>,
    pub body: ArmBody,
}

/// A body written once under several alternatives: where its pattern starts, and
/// the names each alternative binds, to one type.
#[derive(Debug, Clone, PartialEq)]
pub struct Shared {
    pub at: (usize, usize),
    pub names: Vec<String>,
}

/// What a `match` made of a written pattern carries to the passes that judge it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nest {
    /// The pattern around the payload the `match` reads, `{}` in its place.
    pub within: Option<String>,
    pub fault: Option<Fault>,
    /// Whether the last arm is a `let`'s `else`, which must leave the block.
    pub leaves: bool,
}

/// A written pattern the checker refuses.
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub at: (usize, usize),
    pub width: usize,
    pub why: Why,
}

/// Why the checker refuses a written pattern.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// The name an alternative does not bind.
    Unbound(String),
    /// The name it binds twice.
    Twice(String),
    /// It holds a range with no value.
    Empty,
    /// No value reaches the pattern.
    Unreached,
    /// The cases the patterns stand for, as the refusal words the count.
    Cases(String),
}

impl MatchArm {
    pub fn new(pattern: Pattern, body: ArmBody) -> MatchArm {
        MatchArm {
            pattern,
            alias: Vec::new(),
            shared: None,
            body,
        }
    }
}

/// A pattern that names the fields it reads, `Circle { r, at: p }`: the field
/// `fields[i]` is bound by `binds[i]`. The slot starts where the name is spelled.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldPattern {
    pub name: String,
    pub fields: Vec<String>,
    pub binds: Vec<Binder>,
    pub at: Id,
}

/// A pattern in a `match` arm. A source writes [`Pattern::Variant`],
/// [`Pattern::Fields`], [`Pattern::Literals`] and [`Pattern::Wild`]; a desugar
/// builds the others.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// `Circle(r)`, `Empty`, `Some(x)`, `None`, `Ok(x)`, `Err(e)`. The scrutinee
    /// decides what the name means. The slot starts where the name is spelled.
    Variant(String, Vec<Binder>, Id),
    /// `Circle { r }`. [`crate::ctor::record_forms`] writes it as the
    /// [`Pattern::Variant`] with a `_` for each field it leaves out, so past the
    /// checker there is none.
    Fields(Box<FieldPattern>),
    /// `"GET"`, `1 | 2` or `'0'..='9'`: the constants an arm takes. The slot
    /// starts where the first is spelled.
    Literals(Vec<Values>, Id),
    /// `_`: every value no arm above takes, of a type whose values cannot be
    /// listed.
    Wild(Id),
    /// The tag-1 arm: `Some` or `Ok`. The parser's `??` desugar has no types to
    /// choose with, so it builds this and `??` inherits `match`'s drops,
    /// ownership and validation.
    Success(Binder),
    /// The tag-0 arm: `None` or `Err`. The binder takes a `Result`'s error; on
    /// an `Option` the checker binds nothing.
    Failure(Binder),
    /// Matches any value and binds nothing. The refutable-`let` and `if let`
    /// desugars place it last, because the parser cannot see the sum's
    /// cases.
    Other,
}

impl Pattern {
    /// Returns the pattern of a variant no source spells.
    pub fn variant(name: impl Into<String>, binders: Vec<Binder>) -> Pattern {
        Pattern::Variant(name.into(), binders, Id::NEW)
    }

    /// Returns the names the pattern binds, in order.
    ///
    /// A desugar's binder is `@`-prefixed, so a reader that indexes source
    /// positions must skip it.
    pub fn bindings(&self) -> Vec<&str> {
        self.binders()
            .into_iter()
            .map(|b| b.name.as_str())
            .collect()
    }

    /// The declaration the pattern names, as the source spells it or the link
    /// renames it.
    pub fn case(&self) -> Option<&String> {
        match self {
            Pattern::Variant(v, ..) => Some(v),
            Pattern::Fields(p) => Some(&p.name),
            _ => None,
        }
    }

    pub fn case_mut(&mut self) -> Option<&mut String> {
        match self {
            Pattern::Variant(v, ..) => Some(v),
            Pattern::Fields(p) => Some(&mut p.name),
            _ => None,
        }
    }

    pub fn binders(&self) -> &[Binder] {
        match self {
            Pattern::Success(b) | Pattern::Failure(b) => std::slice::from_ref(b),
            Pattern::Variant(_, binds, _) => binds,
            Pattern::Fields(p) => &p.binds,
            Pattern::Literals(..) | Pattern::Wild(_) | Pattern::Other => &[],
        }
    }

    pub fn binders_mut(&mut self) -> Vec<&mut Binder> {
        match self {
            Pattern::Success(b) | Pattern::Failure(b) => vec![b],
            Pattern::Variant(_, binds, _) => binds.iter_mut().collect(),
            Pattern::Fields(p) => p.binds.iter_mut().collect(),
            Pattern::Literals(..) | Pattern::Wild(_) | Pattern::Other => Vec::new(),
        }
    }
}

macro_rules! slot {
    ($e:expr, $($ref_:tt)+) => {
        match $e {
            Expr::Int(_, id)
            | Expr::Byte(_, id)
            | Expr::Float(_, id)
            | Expr::Bool(_, id)
            | Expr::Str(_, id)
            | Expr::Var { id, .. }
            | Expr::Unary { id, .. }
            | Expr::Binary { id, .. }
            | Expr::Call { id, .. }
            | Expr::Match { id, .. }
            | Expr::IfExpr { id, .. }
            | Expr::Try { id, .. }
            | Expr::StructLit { id, .. }
            | Expr::Field { id, .. }
            | Expr::TryConstruct { id, .. }
            | Expr::ArrayLit { id, .. }
            | Expr::MapLit { id, .. }
            | Expr::Lambda { id, .. }
            | Expr::Forall { id, .. }
            | Expr::Bounded { id, .. }
            | Expr::Consume { id, .. } => $($ref_)+ *id,
        }
    };
}

macro_rules! stmt_slot {
    ($s:expr, $($ref_:tt)+) => {
        match $s {
            Stmt::Let { id, .. }
            | Stmt::Assign { id, .. }
            | Stmt::Store { id, .. }
            | Stmt::Return { id, .. }
            | Stmt::Break { id, .. }
            | Stmt::Continue { id, .. }
            | Stmt::If { id, .. }
            | Stmt::While { id, .. }
            | Stmt::ForIn { id, .. }
            | Stmt::Drop { id, .. }
            | Stmt::Expr(_, id)
            | Stmt::Region { id, .. } => $($ref_)+ *id,
        }
    };
}

impl Expr {
    /// The expressions one of which gives the value: each branch of an `if` and each arm of a
    /// `match` that yields. None where it is neither.
    pub fn branches(&self) -> Vec<&Expr> {
        match self {
            Expr::IfExpr {
                then_branch,
                else_branch,
                ..
            } => std::iter::once(&**then_branch)
                .chain(else_branch.as_deref())
                .collect(),
            Expr::Match { arms, .. } => arms.iter().filter_map(|a| a.body.as_expr()).collect(),
            _ => Vec::new(),
        }
    }

    /// The types the node itself writes: a call's type arguments and a
    /// lambda's parameter types.
    pub fn types_mut(&mut self) -> impl Iterator<Item = &mut Type> {
        let (args, params) = match self {
            Expr::Call { type_args, .. } => (Some(type_args), None),
            Expr::Lambda { params, .. } => (None, Some(params)),
            _ => (None, None),
        };
        let args = args.into_iter().flatten().filter_map(Arg::ty_mut);
        let params = params.into_iter().flatten();
        args.chain(params.filter_map(|p| p.ty.as_mut()))
    }

    /// Returns an integer literal with no id yet.
    pub fn int(n: i64) -> Self {
        Expr::Int(n, Id::NEW)
    }

    /// Returns a string literal with no id yet.
    pub fn str(s: impl Into<String>) -> Self {
        Expr::Str(s.into(), Id::NEW)
    }

    /// Returns a name read at `line`, with no id yet.
    pub fn var(name: impl Into<String>, line: usize) -> Self {
        Expr::Var {
            name: name.into(),
            line,
            id: Id::NEW,
        }
    }

    /// Returns a call written `name(args)`, with no type arguments and no id
    /// yet.
    pub fn call(name: impl Into<String>, args: Vec<Expr>, line: usize) -> Self {
        Expr::Call {
            name: name.into(),
            args,
            form: CallForm::Plain,
            given: Given::InOrder,
            mark: Mark::Plain,
            type_args: Vec::new(),
            line,
            id: Id::NEW,
        }
    }

    /// This number or `Bool` as written, which a call passes for a parameter it
    /// leaves out, as the node `id`; `None` for any other expression.
    pub fn scalar_literal(&self, id: NodeId) -> Option<Expr> {
        Some(match self {
            Expr::Int(n, _) => Expr::Int(*n, Id::of(id)),
            Expr::Float(x, _) => Expr::Float(*x, Id::of(id)),
            Expr::Bool(b, _) => Expr::Bool(*b, Id::of(id)),
            Expr::Unary { op, expr, line, .. } if !matches!(**expr, Expr::Unary { .. }) => {
                Expr::Unary {
                    op: *op,
                    expr: Box::new(expr.scalar_literal(id)?),
                    line: *line,
                    id: Id::of(id),
                }
            }
            _ => return None,
        })
    }

    /// The order in which the `n` arguments of this call run, as indexes; empty
    /// where they run as they stand. A default runs after what is written.
    pub fn runs(&self, n: usize) -> Vec<usize> {
        let Expr::Call {
            given: Given::Runs(runs),
            ..
        } = self
        else {
            return Vec::new();
        };
        let rest = (0..n).filter(|k| !runs.contains(k));
        runs.iter().copied().chain(rest).collect()
    }

    /// Returns `expr.field`, with no id yet.
    pub fn field(expr: Expr, field: impl Into<String>, line: usize) -> Self {
        Expr::Field {
            expr: Box::new(expr),
            field: field.into(),
            line,
            id: Id::NEW,
        }
    }

    pub fn id(&self) -> NodeId {
        slot!(self, &).0
    }

    /// The line and column the expression starts at ([`Id::start`]).
    pub fn start(&self) -> (usize, usize) {
        slot!(self, &).start()
    }

    /// Sets where the expression starts, unless it has a start already.
    pub fn starts(&mut self, at: (usize, usize)) {
        slot!(self, &mut).starts(at)
    }

    /// The line and column just past the expression's last token ([`Id::end`]).
    pub fn end(&self) -> (usize, usize) {
        slot!(self, &).end()
    }

    /// The line the expression starts on and its columns there, the last one 0 where it ends on
    /// another line; `None` for one the parser did not build.
    pub fn span(&self) -> Option<(usize, usize, usize)> {
        let ((line, col), (last, end)) = (self.start(), self.end());
        (line > 0).then(|| (line, col, if last == line { end } else { 0 }))
    }

    /// Sets where the expression ends, unless it has an end already.
    pub fn ends(&mut self, at: (usize, usize)) {
        slot!(self, &mut).ends(at)
    }

    /// The 1-based column of the name this node spells, 0 for a node that spells none.
    pub fn col(&self) -> usize {
        slot!(self, &).col()
    }

    /// The two ends of `a..b`.
    pub fn as_range(&self) -> Option<(&Expr, &Expr)> {
        match self {
            Expr::Binary {
                op: BinOp::Range,
                lhs,
                rhs,
                ..
            } => Some((lhs, rhs)),
            _ => None,
        }
    }

    /// Returns `match scrutinee { arms }` at `line`, as a value, with no id yet.
    /// `(a, b)`: the record literal of `parts` by position.
    pub fn tuple(parts: Vec<Expr>, line: usize) -> Self {
        let fields = parts.into_iter().enumerate();
        Expr::StructLit {
            id: Id::NEW,
            alias: None,
            name: TUPLE.to_string(),
            fields: fields.map(|(i, e)| (i.to_string(), e)).collect(),
            line,
        }
    }

    pub fn matching(scrutinee: Expr, arms: Vec<MatchArm>, line: usize) -> Self {
        Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
            stmt_pos: false,
            nest: None,
            line,
            id: Id::NEW,
        }
    }

    /// The left side of a parsed `a ?? b`: a `match` whose success arm answers its
    /// own binder, which only the parser's desugar names [`Expr::KEPT`].
    pub fn as_or_default(&self) -> Option<&Expr> {
        match self {
            Expr::Match {
                scrutinee, arms, ..
            } if matches!(&arms[..], [MatchArm { pattern: Pattern::Success(b), .. }, _] if b.name == Self::KEPT) => {
                Some(scrutinee)
            }
            _ => None,
        }
    }

    /// [`Expr::as_or_default`], to write.
    pub fn as_or_default_mut(&mut self) -> Option<&mut Expr> {
        self.as_or_default()?;
        match self {
            Expr::Match { scrutinee, .. } => Some(scrutinee),
            _ => None,
        }
    }

    /// The binder of the value `a ?? b` keeps of `a`.
    pub const KEPT: &'static str = "@v";

    /// The pattern, scrutinee and two blocks of a parsed `if let`: a statement
    /// `match` whose last arm is [`Pattern::Other`], which no source writes.
    pub fn as_if_let(&self) -> Option<(&Pattern, &Expr, &Block, &Block)> {
        let Expr::Match {
            scrutinee,
            arms,
            stmt_pos: true,
            ..
        } = self
        else {
            return None;
        };
        match &arms[..] {
            [MatchArm {
                pattern,
                body: ArmBody::Block(then),
                ..
            }, MatchArm {
                pattern: Pattern::Other,
                body: ArmBody::Block(els),
                ..
            }] => Some((pattern, scrutinee, then, els)),
            _ => None,
        }
    }
}

impl Stmt {
    /// Returns an expression statement with no id yet.
    pub fn expr(e: Expr) -> Self {
        Stmt::Expr(e, Id::NEW)
    }

    /// Returns `let name = value` at `line`: immutable, untyped, no column, no
    /// id yet.
    pub fn let_(name: impl Into<String>, value: Expr, line: usize) -> Self {
        Stmt::Let {
            name: name.into(),
            mutable: false,
            ty: None,
            clause: None,
            value,
            line,
            col: 0,
            id: Id::NEW,
        }
    }

    /// Returns `return value` at `line`, with no id yet.
    pub fn ret(value: Expr, line: usize) -> Self {
        Stmt::Return {
            value: Some(value),
            line,
            id: Id::NEW,
        }
    }

    pub fn id(&self) -> NodeId {
        stmt_slot!(self, &).0
    }

    /// The call `x.push(v)` where the parser made this statement its store,
    /// `x = @push(x, v)`, from the name alone: the target is spelled where
    /// the receiver is. A type's own `push` stores nothing, so the check
    /// reads the statement as the call.
    pub fn stored_call(&self) -> Option<&Expr> {
        let (Stmt::Assign { value, .. } | Stmt::Store { value, .. }) = self else {
            return None;
        };
        let Expr::Call {
            form: CallForm::Method,
            args,
            ..
        } = value
        else {
            return None;
        };
        let mut root = args.first()?;
        loop {
            root = match root {
                Expr::Field { expr, .. } => expr,
                Expr::Call { name, args, .. } if name == crate::project::AT => args.first()?,
                _ => break,
            };
        }
        let at = stmt_slot!(self, &).col();
        let made =
            matches!(root, Expr::Var { line, id, .. } if *line == self.line() && id.col() == at);
        (at != 0 && made).then_some(value)
    }

    /// The line and column the statement starts at ([`Id::start`]).
    pub fn start(&self) -> (usize, usize) {
        stmt_slot!(self, &).start()
    }

    /// Sets where the statement starts, unless it has a start already.
    pub fn starts(&mut self, at: (usize, usize)) {
        stmt_slot!(self, &mut).starts(at)
    }
}

impl Block {
    pub fn id(&self) -> NodeId {
        self.id.0
    }
}

impl Param {
    /// Returns a `read` parameter no source token spells: line 0, column 0, no
    /// id yet. A caller sets another capability with struct update.
    pub fn synth(name: impl Into<Name>, ty: Type) -> Self {
        Param {
            id: Id::NEW,
            name: name.into(),
            capability: Capability::Read,
            ty,
            line: 0,
            col: 0,
            clause: None,
            effects: None,
            default: None,
        }
    }

    /// The most a function given to this parameter may do, by its `effects` clause.
    pub fn most(&self) -> Option<crate::effects::Effects> {
        self.effects.as_deref().map(crate::effects::clause)
    }

    pub fn id(&self) -> NodeId {
        self.id.0
    }
}

impl Binder {
    pub fn id(&self) -> NodeId {
        self.id.0
    }
}

/// [`Program::logic_type`] for a reader that asks for many types: what it finds
/// of a declared type is kept.
#[derive(Default)]
pub struct LogicTypes<'p> {
    program: Option<&'p Program>,
    /// The declarations by name, none in a program without std/logic, where
    /// the search looks through none.
    decls: std::collections::HashMap<&'p str, &'p TypeDecl>,
    held: std::cell::RefCell<std::collections::HashMap<&'p str, Option<String>>>,
}

impl LogicTypes<'_> {
    /// What [`Program::logic_type`] answers for `ty`.
    pub fn of(&self, ty: &Type) -> Option<String> {
        let mut found = None;
        crate::types::walk_type(ty, &mut |t| match t {
            _ if found.is_some() => {}
            t if *t == Type::PROP => found = Some(Intrinsic::Prop.name().to_string()),
            Type::Named(k) | Type::App(Head::Decl(k), _) => found = self.declared(k.as_str()),
            _ => {}
        });
        found
    }

    fn declared(&self, name: &str) -> Option<String> {
        let (&k, &d) = self.decls.get_key_value(name)?;
        if let Some(held) = self.held.borrow().get(k) {
            return held.clone();
        }
        let program = self.program?;
        let found = match program.logic_only(&d.module) {
            true => Some(k.to_string()),
            false => {
                let decl = |k: &str| self.decls.get(k).copied();
                program.logic_in(&d.base, &decl, &mut vec![k])
            }
        };
        self.held.borrow_mut().insert(k, found.clone());
        found
    }
}

impl Program {
    /// Gives [`Program::module_to`] to each export that names no importers of its own.
    pub fn narrow_exports(&mut self) {
        let functions = (self.functions.iter_mut()).map(|d| (d.exported, &mut d.export_to));
        let types = (self.type_decls.iter_mut()).map(|d| (d.exported, &mut d.export_to));
        let protocols = (self.protocols.iter_mut()).map(|d| (d.exported, &mut d.export_to));
        let contracts = (self.contracts.iter_mut()).map(|d| (d.exported, &mut d.export_to));
        let theorems = (self.theorems.iter_mut().chain(&mut self.lemmas))
            .map(|d| (d.exported, &mut d.export_to));
        for (exported, own) in (functions.chain(types).chain(protocols))
            .chain(contracts)
            .chain(theorems)
        {
            if exported && own.is_empty() {
                *own = self.module_to.clone();
            }
        }
    }

    /// Each derivation a member of this program may be spelled from: its own
    /// protocols' (an importer's memberless impl may ask for one), and a
    /// prelude protocol's where a memberless impl here asks for it.
    pub fn derivations(&self) -> impl Iterator<Item = &Derive> {
        let own = self.protocols.iter().flat_map(|p| &p.derives);
        let asked = (self.impls.iter())
            .filter(|i| i.methods.is_empty() && i.places.is_empty())
            .filter(|i| !self.protocols.iter().any(|p| p.name == i.protocol))
            .flat_map(|i| crate::prelude::derives(&i.protocol));
        own.chain(asked)
    }

    /// The protocol `id` names: the program's own below `protocols.len()`,
    /// and past it the prelude's at that offset in `prelude::PROTOCOLS`.
    pub fn protocol_of(&self, id: MethodId) -> &ProtocolDecl {
        let i = id.protocol as usize;
        match self.protocols.get(i) {
            Some(p) => p,
            None => crate::prelude::protocol(i - self.protocols.len()),
        }
    }

    /// Each protocol a [`MethodId`] may name whose name `named` keeps, with
    /// its index: the program's, then each prelude protocol the program does
    /// not replace. A prelude declaration is built only once `named` keeps it.
    pub fn every_protocol<'s>(
        &'s self,
        named: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = (u32, &'s ProtocolDecl)> {
        let n = self.protocols.len();
        let prelude = (0..crate::prelude::PROTOCOLS.len())
            .filter(move |&i| {
                let name = crate::prelude::PROTOCOLS[i].name;
                named(name) && crate::prelude::protocol_named(&self.protocols, name).is_some()
            })
            .map(move |i| ((n + i) as u32, crate::prelude::protocol(i)));
        (self.protocols.iter().enumerate())
            .map(|(i, p)| (i as u32, p))
            .chain(prelude)
    }

    /// Whether a declaration of `module` is std/logic's, so exists only in
    /// proofs.
    pub fn logic_only(&self, module: &Option<Name>) -> bool {
        self.logic.as_ref() == Some(module)
    }

    /// The name of the std/logic type `ty` holds, if any, itself or through a
    /// type the program declares over one: a value of it exists only in
    /// proofs.
    pub fn logic_type(&self, ty: &Type) -> Option<String> {
        let decl = |k: &str| self.type_decls.iter().find(|d| d.name == k);
        self.logic_in(ty, &decl, &mut Vec::new())
    }

    /// [`Program::logic_type`] for a reader that asks for many types.
    pub fn logic_types(&self) -> LogicTypes<'_> {
        let mut decls = std::collections::HashMap::<&str, &TypeDecl>::new();
        for d in self.type_decls.iter().filter(|_| self.logic.is_some()) {
            decls.entry(d.name.as_str()).or_insert(d);
        }
        LogicTypes {
            program: Some(self),
            decls,
            held: Default::default(),
        }
    }

    /// [`Program::logic_type`], past the declarations of `seen`: a recursive
    /// type names itself. `decl` finds a type's declaration.
    fn logic_in<'p>(
        &'p self,
        ty: &Type,
        decl: &dyn Fn(&str) -> Option<&'p TypeDecl>,
        seen: &mut Vec<&'p str>,
    ) -> Option<String> {
        let mut found = None;
        crate::types::walk_type(ty, &mut |t| {
            if found.is_none() && *t == Type::PROP {
                found = Some(Intrinsic::Prop.name().to_string());
            }
            if self.logic.is_none() {
                return;
            }
            if let (None, Type::Named(k) | Type::App(Head::Decl(k), _)) = (&found, t) {
                let Some(d) = decl(k) else {
                    return;
                };
                if self.logic_only(&d.module) {
                    found = Some(k.to_string());
                } else if !seen.contains(&d.name.as_str()) {
                    seen.push(d.name.as_str());
                    found = self.logic_in(&d.base, decl, seen);
                }
            }
        });
        found
    }

    /// Whether `f` is a logic function: std/logic's, or one whose signature
    /// holds a type of it. Only the logic reads its body.
    pub fn is_logic(&self, f: &Function) -> bool {
        (self.logic.is_some() && self.logic_only(&f.module))
            || std::iter::once(&f.ret)
                .chain(f.params.iter().map(|p| &p.ty))
                .any(|t| self.logic_type(t).is_some())
    }

    /// The `intrinsic fn` declarations a call resolves to: the ones the link
    /// bound, or for a program no link bound, the std declarations the
    /// compiler embeds ([`crate::prelude::intrinsics`]), so a bare file types
    /// `print` as a linked one does.
    pub fn intrinsics(&self) -> &[Function] {
        self.intrinsics
            .as_deref()
            .unwrap_or_else(|| crate::prelude::intrinsics())
    }

    /// The id of `body`: the functions, then the projections, tests,
    /// benches, module-state initializers and type-declaration checks, each
    /// in its list's order. The one numbering of source bodies; the lowering
    /// and the World take it.
    pub fn source_id(&self, body: SourceBody) -> FnId {
        let fns = self.functions.len();
        let places = fns + crate::project::all(self).count();
        let tests = places + self.tests.len();
        let benches = tests + self.benches.len();
        let globals = benches + self.globals.len();
        let (from, i) = match body {
            SourceBody::Fn(i) => (0, i),
            SourceBody::Place(i) => (fns, i),
            SourceBody::Test(i) => (places, i),
            SourceBody::Bench(i) => (tests, i),
            SourceBody::Global(i) => (benches, i),
            SourceBody::TypeDecl(i) => (globals, i),
        };
        FnId::nth(from + i as usize)
    }

    /// The name each [`Program::source_id`] is emitted and looked up under,
    /// in id order: a function's or projection's own, `test@i`, `bench@i`,
    /// `global@i` and `type@i`.
    pub fn source_names(&self) -> Vec<Name> {
        let own = self.functions.iter().map(|f| f.name.clone());
        let places = crate::project::all(self).map(|(_, f)| f.name.clone());
        let nth = |kind: &'static str, n: usize| (0..n).map(move |i| format!("{kind}@{i}").into());
        (own.chain(places))
            .chain(nth("test", self.tests.len()))
            .chain(nth("bench", self.benches.len()))
            .chain(nth("global", self.globals.len()))
            .chain(nth("type", self.type_decls.len()))
            .collect()
    }

    /// Numbers every node of the program, overwriting any id it held. The
    /// parser and the loader call it once the tree is whole; a side table
    /// built before it is stale. The expansions are keyed by node, so a program
    /// that shares a table starts an empty one: a kept entry would answer for
    /// whichever node took its number.
    pub fn number(&mut self) {
        if self.expansions.is_shared() {
            self.expansions = crate::project::Expansions::shared();
        }
        let mut units = 0;
        let mut unit = || {
            units += 1;
            Numbering::unit(units - 1)
        };
        for t in &mut self.type_decls {
            let mut n = unit();
            let anns = t.annotations.iter_mut().map(|a| &mut a.expr);
            for e in t
                .predicate
                .as_deref_mut()
                .into_iter()
                .chain(&mut t.limit)
                .chain(anns)
            {
                n.expr(e);
            }
        }
        for f in &mut self.functions {
            unit().function(f);
        }
        for i in &mut self.impls {
            for f in i.methods.iter_mut().chain(&mut i.places) {
                unit().function(f);
            }
        }
        for g in &mut self.globals {
            unit().expr(&mut g.init);
        }
        for m in self.contracts.iter_mut().flat_map(|c| &mut c.members) {
            let mut n = unit();
            if let ContractMemberKind::Value {
                default: Some(d), ..
            }
            | ContractMemberKind::Fn {
                default: Some(d), ..
            } = &mut m.kind
            {
                n.expr(d);
            }
        }
        for b in self.tests.iter_mut().chain(&mut self.benches) {
            unit().block(&mut b.body);
        }
        self.units = units;
    }

    /// Numbers `functions[from..]` as units after [`Program::units`], for a
    /// synthesis that appends functions to a numbered program.
    pub fn number_appended(&mut self, from: usize) {
        for f in &mut self.functions[from..] {
            Numbering::unit(self.units).function(f);
            self.units += 1;
        }
    }
}

/// The walk behind [`Program::number`]: numbers the nodes of one unit, and
/// gives a node with no start the start of the node around it.
pub struct Numbering(NodeId, (usize, usize));

impl Numbering {
    /// Starts unit `unit`, whose first node gets index 1.
    pub fn unit(unit: u32) -> Numbering {
        Numbering::resume(unit, 0)
    }

    /// Continues unit `unit` after its first `used` nodes.
    pub fn resume(unit: u32, used: u32) -> Numbering {
        Numbering(NodeId { unit, local: used }, (0, 0))
    }

    /// How many nodes the unit holds so far.
    pub fn used(&self) -> u32 {
        self.0.local
    }

    /// Numbers `slot` and makes its start the one its children inherit.
    /// Returns the start to restore once they are walked.
    fn next(&mut self, slot: &mut Id) -> (usize, usize) {
        self.0.local += 1;
        slot.0 = self.0;
        slot.starts(self.1);
        std::mem::replace(&mut self.1, slot.start())
    }

    /// Numbers a node without children.
    fn leaf(&mut self, slot: &mut Id) {
        self.1 = self.next(slot);
    }

    pub fn function(&mut self, f: &mut Function) {
        for p in &mut f.params {
            self.leaf(&mut p.id);
        }
        if let Body::Written(b) = &mut f.body {
            self.block(b);
        }
        for a in &mut f.annotations {
            self.expr(&mut a.expr);
        }
    }

    pub fn binders(&mut self, bs: Vec<&mut Binder>) {
        for b in bs {
            self.leaf(&mut b.id);
        }
    }

    pub fn block(&mut self, b: &mut Block) {
        let outer = self.next(&mut b.id);
        for s in &mut b.stmts {
            self.stmt(s);
        }
        self.1 = outer;
    }

    pub fn stmt(&mut self, s: &mut Stmt) {
        let outer = self.next(stmt_slot!(s, &mut));
        self.stmt_children(s);
        self.1 = outer;
    }

    fn stmt_children(&mut self, s: &mut Stmt) {
        match s {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } => self.expr(value),
            Stmt::Store {
                base, leaf, value, ..
            } => {
                for step in base.iter_mut().chain([leaf]) {
                    if let Step::Index(index) = step {
                        self.expr(index);
                    }
                }
                self.expr(value);
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Drop { .. } => {}
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.expr(cond);
                self.block(then_block);
                if let Some(b) = else_block {
                    self.block(b);
                }
            }
            Stmt::While { cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            Stmt::ForIn { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            Stmt::Expr(e, _) => self.expr(e),
            Stmt::Region { open, body, .. } => {
                if let Some(open) = open {
                    self.stmt(open);
                }
                self.block(body)
            }
        }
    }

    pub fn expr(&mut self, e: &mut Expr) {
        let outer = self.next(slot!(e, &mut));
        self.expr_children(e);
        self.1 = outer;
    }

    fn expr_children(&mut self, e: &mut Expr) {
        match e {
            Expr::Int(..)
            | Expr::Byte(..)
            | Expr::Float(..)
            | Expr::Bool(..)
            | Expr::Str(..)
            | Expr::Var { .. } => {}
            Expr::Unary { expr, .. } | Expr::Try { expr, .. } | Expr::Field { expr, .. } => {
                self.expr(expr)
            }
            Expr::Consume { place, .. } => self.expr(place),
            Expr::Forall { body, .. } => self.expr(body),
            Expr::Bounded { lo, hi, body, .. } => {
                self.expr(lo);
                self.expr(hi);
                self.expr(body);
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            Expr::Call { args, .. }
            | Expr::TryConstruct { args, .. }
            | Expr::ArrayLit { elems: args, .. } => {
                for a in args {
                    self.expr(a);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee);
                for a in arms {
                    match &mut a.pattern {
                        Pattern::Variant(_, _, at)
                        | Pattern::Literals(_, at)
                        | Pattern::Wild(at) => self.leaf(at),
                        Pattern::Fields(p) => self.leaf(&mut p.at),
                        _ => {}
                    }
                    self.binders(a.pattern.binders_mut());
                    self.binders(a.alias.iter_mut().map(|(b, _)| b).collect());
                    match &mut a.body {
                        ArmBody::Expr(x) => self.expr(x),
                        ArmBody::Block(b) => self.block(b),
                    }
                }
            }
            Expr::IfExpr {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(cond);
                self.expr(then_branch);
                if let Some(x) = else_branch {
                    self.expr(x);
                }
            }
            Expr::StructLit { fields, .. } => {
                for (_, x) in fields {
                    self.expr(x);
                }
            }
            Expr::MapLit { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            Expr::Lambda { params, body, .. } => {
                self.binders(params.iter_mut().map(|p| &mut p.binder).collect());
                match body {
                    LambdaBody::Expr(x) => self.expr(x),
                    LambdaBody::Block(b) => self.block(b),
                }
            }
        }
    }
}

impl Stmt {
    /// Returns the line the statement starts on. `Stmt::Expr` over a literal
    /// answers 0, as [`Expr::line`] does.
    pub fn line(&self) -> usize {
        match self {
            Stmt::Let { line, .. }
            | Stmt::Assign { line, .. }
            | Stmt::Store { line, .. }
            | Stmt::Return { line, .. }
            | Stmt::Break { line, id: _ }
            | Stmt::Continue { line, id: _ }
            | Stmt::If { line, .. }
            | Stmt::While { line, .. }
            | Stmt::ForIn { line, .. }
            | Stmt::Drop { line, .. }
            | Stmt::Region { line, .. } => *line,
            Stmt::Expr(e, _) => e.line(),
        }
    }
}

impl Expr {
    /// Returns the line the expression starts on, or 0 for a literal, which
    /// carries no line.
    pub fn line(&self) -> usize {
        match self {
            Expr::Int(_, _)
            | Expr::Byte(_, _)
            | Expr::Float(_, _)
            | Expr::Bool(_, _)
            | Expr::Str(_, _) => 0,
            Expr::Var { line, .. }
            | Expr::Unary { line, .. }
            | Expr::Binary { line, .. }
            | Expr::Call { line, .. }
            | Expr::Match { line, .. }
            | Expr::IfExpr { line, .. }
            | Expr::Try { line, .. }
            | Expr::StructLit { line, .. }
            | Expr::Field { line, .. }
            | Expr::TryConstruct { line, .. }
            | Expr::ArrayLit { line, .. }
            | Expr::MapLit { line, .. }
            | Expr::Consume { line, .. }
            | Expr::Forall { line, .. }
            | Expr::Bounded { line, .. }
            | Expr::Lambda { line, .. } => *line,
        }
    }

    /// Moves the expression, not its parts, to `line`, with no column or
    /// node id: text written elsewhere, such as a protocol's derivation, then
    /// reports where it is spelled out.
    pub fn move_to(&mut self, to: usize) {
        *slot!(self, &mut) = Id::NEW;
        if let Some(l) = self.line_mut() {
            *l = to;
        }
    }

    fn line_mut(&mut self) -> Option<&mut usize> {
        match self {
            Expr::Int(_, _)
            | Expr::Byte(_, _)
            | Expr::Float(_, _)
            | Expr::Bool(_, _)
            | Expr::Str(_, _) => None,
            Expr::Var { line, .. }
            | Expr::Unary { line, .. }
            | Expr::Binary { line, .. }
            | Expr::Call { line, .. }
            | Expr::Match { line, .. }
            | Expr::IfExpr { line, .. }
            | Expr::Try { line, .. }
            | Expr::StructLit { line, .. }
            | Expr::Field { line, .. }
            | Expr::TryConstruct { line, .. }
            | Expr::ArrayLit { line, .. }
            | Expr::MapLit { line, .. }
            | Expr::Consume { line, .. }
            | Expr::Forall { line, .. }
            | Expr::Bounded { line, .. }
            | Expr::Lambda { line, .. } => Some(line),
        }
    }
}

/// Defines a visitor trait and a walk over every statement and expression of a
/// `Block`, in source order, with the local names in scope at each one. It is
/// the one descent the workspace makes over a body.
///
/// The walk owns the descent and the scope stack; a reader writes only its
/// hooks. It is a macro because some readers hold a shared borrow and some a
/// unique one: the plain form carries the body's lifetime so a reader may keep
/// what it is handed, and the `mut` form assigns through a unique borrow.
///
/// * `stmt` and `expr` see a node before its children; `expr` returns `false`
///   to skip them.
/// * `after_expr` sees an expression after its children, so a substituted
///   expression is never walked again. It does not fire when `expr` skipped.
/// * `arm_pattern` sees an arm's pattern before its bindings join the scope.
/// * `SCOPED` is `false` for a reader that never reads `locals`; the walk then
///   binds no name. `shadows` narrows the names it binds to those the reader
///   asks about.
#[macro_export]
macro_rules! body_scope_descent {
    ($visit:ident, $blk:ident, $st:ident, $ex:ident) => {
        $crate::body_scope_descent!(@walk $visit, $blk, $st, $ex, ('a), ());
    };
    ($visit:ident, $blk:ident, $st:ident, $ex:ident, mut) => {
        $crate::body_scope_descent!(@walk $visit, $blk, $st, $ex, (), (mut));
    };
    (@walk $visit:ident, $blk:ident, $st:ident, $ex:ident, ($($lt:lifetime)?), ($($mut_:tt)?)) => {
        trait $visit$(<$lt>)? {
            const SCOPED: bool = true;

            /// Whether a binder of `name` joins `locals`: a reader that asks
            /// `locals` about a few names keeps only those, so a scope copies
            /// no set.
            fn shadows(&self, name: &str) -> bool {
                let _ = name;
                true
            }

            /// Sees a statement before its children. A `let`'s own name joins
            /// `locals` after it.
            fn stmt(
                &mut self,
                s: &$($lt)? $($mut_)? $crate::ast::Stmt,
                locals: &::std::collections::HashSet<String>,
            ) {
                let _ = (s, locals);
            }

            /// Sees a statement after its children.
            fn after_stmt(
                &mut self,
                s: &$($lt)? $($mut_)? $crate::ast::Stmt,
                locals: &::std::collections::HashSet<String>,
            ) {
                let _ = (s, locals);
            }

            /// Sees an expression before its children; `false` skips them.
            fn expr(
                &mut self,
                e: &$($lt)? $($mut_)? $crate::ast::Expr,
                locals: &::std::collections::HashSet<String>,
            ) -> bool {
                let _ = (e, locals);
                true
            }

            /// Sees an expression after its children; not called when `expr`
            /// skipped them.
            fn after_expr(
                &mut self,
                e: &$($lt)? $($mut_)? $crate::ast::Expr,
                locals: &::std::collections::HashSet<String>,
            ) {
                let _ = (e, locals);
            }

            /// Sees each name the body binds, at its spelled position; a
            /// desugar's binder has column 0. `declared` is `Some` only for an
            /// annotated `let`.
            fn bind(
                &mut self,
                name: &str,
                line: usize,
                col: usize,
                kind: $crate::ast::LocalKind,
                declared: Option<&$crate::ast::Type>,
            ) {
                let _ = (name, line, col, kind, declared);
            }

            /// Sees an arm's pattern, at the `match`'s line, before the arm's
            /// bindings join the scope.
            fn arm(
                &mut self,
                arm: &$($lt)? $($mut_)? $crate::ast::MatchArm,
                line: usize,
                locals: &::std::collections::HashSet<String>,
            ) {
                let _ = (arm, line, locals);
            }
        }

        fn $blk<$($lt,)? V: $visit$(<$lt>)? + ?Sized>(
            b: &$($lt)? $($mut_)? $crate::ast::Block,
            locals: &mut ::std::collections::HashSet<String>,
            v: &mut V,
        ) {
            for s in &$($mut_)? b.stmts {
                $st(s, locals, v);
            }
        }

        fn $st<$($lt,)? V: $visit$(<$lt>)? + ?Sized>(
            s: &$($lt)? $($mut_)? $crate::ast::Stmt,
            locals: &mut ::std::collections::HashSet<String>,
            v: &mut V,
        ) {
            use $crate::ast::Stmt;
            v.stmt(&$($mut_)? *s, locals);
            match s {
                Stmt::Let {
                    name,
                    value,
                    mutable,
                    ty,
                    line,
                    col,
                    ..
                } => {
                    $ex(value, locals, v);
                    v.bind(
                        name.as_str(),
                        *line,
                        *col,
                        $crate::ast::LocalKind::Let { mutable: *mutable },
                        ty.as_ref(),
                    );
                    // Shadows a like-named declaration from here on.
                    if V::SCOPED && v.shadows(name) {
                        locals.insert(name.clone());
                    }
                }
                Stmt::Assign { value, .. } => $ex(value, locals, v),
                Stmt::Store {
                    base, leaf, value, ..
                } => {
                    for step in base.into_iter().chain([leaf]) {
                        if let $crate::ast::Step::Index(index) = step {
                            $ex(index, locals, v);
                        }
                    }
                    $ex(value, locals, v);
                }
                Stmt::Return { value: Some(e), .. } => $ex(e, locals, v),
                Stmt::Return { value: None, .. } => {}
                Stmt::If {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    $ex(cond, locals, v);
                    let mut inner = locals.clone();
                    $blk(then_block, &mut inner, v);
                    if let Some(eb) = else_block {
                        let mut inner2 = locals.clone();
                        $blk(eb, &mut inner2, v);
                    }
                }
                Stmt::While { cond, body, .. } => {
                    $ex(cond, locals, v);
                    let mut inner = locals.clone();
                    $blk(body, &mut inner, v);
                }
                Stmt::ForIn {
                    var,
                    iter,
                    body,
                    line,
                    col,
                    ..
                } => {
                    $ex(iter, locals, v);
                    v.bind(var.as_str(), *line, *col, $crate::ast::LocalKind::ForVar, None);
                    let mut inner = locals.clone();
                    if V::SCOPED && v.shadows(var) {
                        inner.insert(var.clone());
                    }
                    $blk(body, &mut inner, v);
                }
                Stmt::Drop { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => {}
                Stmt::Expr(e, _) => $ex(e, locals, v),
                Stmt::Region { open, body, .. } => {
                    if let Some(open) = open {
                        $st(open, locals, v);
                    }
                    let mut inner = locals.clone();
                    $blk(body, &mut inner, v);
                }
            }
            v.after_stmt(&$($mut_)? *s, locals);
        }

        fn $ex<$($lt,)? V: $visit$(<$lt>)? + ?Sized>(
            e: &$($lt)? $($mut_)? $crate::ast::Expr,
            locals: &::std::collections::HashSet<String>,
            v: &mut V,
        ) {
            use $crate::ast::{ArmBody, Expr, LambdaBody};
            if !v.expr(&$($mut_)? *e, locals) {
                return;
            }
            match e {
                // A call's args are walked whatever the visitor made of the
                // callee, including one the namespace pass removed.
                Expr::Call { args, .. }
                | Expr::TryConstruct { args, .. }
                | Expr::ArrayLit { elems: args, .. } => {
                    for a in args {
                        $ex(a, locals, v);
                    }
                }
                Expr::StructLit { fields, .. } => {
                    for (_, val) in fields {
                        $ex(val, locals, v);
                    }
                }
                Expr::Unary { expr, .. } | Expr::Try { expr, .. } | Expr::Field { expr, .. } => {
                    $ex(expr, locals, v)
                }
                Expr::Consume { place, .. } => $ex(place, locals, v),
                Expr::Binary { lhs, rhs, .. } => {
                    $ex(lhs, locals, v);
                    $ex(rhs, locals, v);
                }
                Expr::Match {
                    scrutinee,
                    arms,
                    line,
                    ..
                } => {
                    let l = *line;
                    $ex(scrutinee, locals, v);
                    for arm in arms {
                        let mut inner = locals.clone();
                        v.arm(arm, l, &inner);
                        let named = arm.alias.iter().map(|(b, _)| b);
                        for b in arm.pattern.binders().iter().chain(named.clone()) {
                            v.bind(
                                b.name.as_str(),
                                b.line,
                                b.col,
                                $crate::ast::LocalKind::Let { mutable: false },
                                None,
                            );
                        }
                        if V::SCOPED {
                            for b in arm.pattern.binders().iter().chain(named) {
                                if v.shadows(&b.name) {
                                    inner.insert(b.name.to_string());
                                }
                            }
                        }
                        match &$($mut_)? arm.body {
                            ArmBody::Expr(e2) => $ex(e2, &inner, v),
                            ArmBody::Block(b2) => $blk(b2, &mut inner, v),
                        }
                    }
                }
                Expr::IfExpr {
                    cond,
                    then_branch,
                    else_branch,
                    ..
                } => {
                    $ex(cond, locals, v);
                    $ex(then_branch, locals, v);
                    if let Some(eb) = else_branch {
                        $ex(eb, locals, v);
                    }
                }
                Expr::MapLit { entries, .. } => {
                    for (k, val) in entries {
                        $ex(k, locals, v);
                        $ex(val, locals, v);
                    }
                }
                // A lambda's params shadow a declaration as a `let` does.
                Expr::Lambda { params, body, .. } => {
                    for p in params.iter() {
                        v.bind(
                            p.name.as_str(),
                            p.line,
                            p.col,
                            $crate::ast::LocalKind::Let { mutable: false },
                            p.ty.as_ref(),
                        );
                    }
                    let mut inner = locals.clone();
                    if V::SCOPED {
                        for p in params.iter().filter(|p| v.shadows(&p.name)) {
                            inner.insert(p.name.clone());
                        }
                    }
                    match body {
                        LambdaBody::Expr(e2) => $ex(e2, &inner, v),
                        LambdaBody::Block(b2) => $blk(b2, &mut inner, v),
                    }
                }
                // The bound name shadows a declaration as a lambda's does.
                Expr::Forall { var, body, .. } => {
                    let mut inner = locals.clone();
                    if V::SCOPED && v.shadows(var) {
                        inner.insert(var.clone());
                    }
                    $ex(body, &inner, v);
                }
                Expr::Bounded {
                    var, lo, hi, body, ..
                } => {
                    $ex(lo, locals, v);
                    $ex(hi, locals, v);
                    let mut inner = locals.clone();
                    if V::SCOPED && v.shadows(var) {
                        inner.insert(var.clone());
                    }
                    $ex(body, &inner, v);
                }
                Expr::Var { .. }
                | Expr::Int(_, _)
                | Expr::Byte(_, _)
                | Expr::Float(_, _)
                | Expr::Bool(_, _)
                | Expr::Str(_, _) => {}
            }
            v.after_expr(&$($mut_)? *e, locals);
        }
    };
}

crate::body_scope_descent!(AstVisit, ast_block, ast_stmt, ast_expr);

struct Ids<'o>(&'o mut Vec<NodeId>);

impl AstVisit<'_> for Ids<'_> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &Stmt, _: &std::collections::HashSet<String>) {
        self.0.push(s.id());
    }

    fn expr(&mut self, e: &Expr, _: &std::collections::HashSet<String>) -> bool {
        self.0.push(e.id());
        true
    }
}

/// Returns whether `b` calls, reads, stores into or drops one of `names` where
/// no parameter or earlier binding shadows it.
pub fn names_any(b: &Block, params: &[Param], names: &std::collections::HashSet<String>) -> bool {
    let mut v = Names(names, false);
    ast_block(
        b,
        &mut params.iter().map(|p| p.name.to_string()).collect(),
        &mut v,
    );
    v.1
}

/// [`names_any`] for a module-state initializer, which binds nothing around it.
pub fn expr_names_any(e: &Expr, names: &std::collections::HashSet<String>) -> bool {
    let mut v = Names(names, false);
    ast_expr(e, &std::collections::HashSet::new(), &mut v);
    v.1
}

struct Names<'n>(&'n std::collections::HashSet<String>, bool);

impl AstVisit<'_> for Names<'_> {
    fn stmt(&mut self, s: &Stmt, locals: &std::collections::HashSet<String>) {
        if let Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } = s {
            self.1 |= self.0.contains(name) && !locals.contains(name);
        }
    }

    fn expr(&mut self, e: &Expr, locals: &std::collections::HashSet<String>) -> bool {
        if let Expr::Var { name, .. } | Expr::Call { name, .. } = e {
            self.1 |= self.0.contains(name) && !locals.contains(name);
        }
        true
    }
}

struct Exprs<'o>(&'o mut dyn FnMut(&Expr, &std::collections::HashSet<String>));

impl AstVisit<'_> for Exprs<'_> {
    fn expr(&mut self, e: &Expr, locals: &std::collections::HashSet<String>) -> bool {
        (self.0)(e, locals);
        true
    }
}

/// Calls `f` on every expression in `s`, with the names `s` itself binds
/// where the expression stands.
pub fn exprs_one(s: &Stmt, f: &mut dyn FnMut(&Expr, &std::collections::HashSet<String>)) {
    ast_stmt(s, &mut std::collections::HashSet::new(), &mut Exprs(f));
}

struct Each<'f>(&'f mut dyn FnMut(&Expr) -> bool);

impl AstVisit<'_> for Each<'_> {
    const SCOPED: bool = false;

    fn expr(&mut self, e: &Expr, _: &std::collections::HashSet<String>) -> bool {
        (self.0)(e)
    }
}

impl Block {
    /// Whether the block writes `await` outside a lambda.
    pub fn writes_await(&self) -> bool {
        let mut found = false;
        each_expr(self, &mut |e| {
            found |= matches!(
                e,
                Expr::Call {
                    mark: Mark::Await,
                    ..
                }
            );
            !matches!(e, Expr::Lambda { .. })
        });
        found
    }
}

/// Calls `f` on every expression of `b` before its children, in source order.
/// `f` returns `false` to skip the expression's children.
pub fn each_expr(b: &Block, f: &mut dyn FnMut(&Expr) -> bool) {
    ast_block(b, &mut std::collections::HashSet::new(), &mut Each(f));
}

/// [`each_expr`] for `e` and its children.
pub fn each_expr_in(e: &Expr, f: &mut dyn FnMut(&Expr) -> bool) {
    ast_expr(e, &std::collections::HashSet::new(), &mut Each(f));
}

struct Binders<'f>(&'f mut dyn FnMut(&str));

impl AstVisit<'_> for Binders<'_> {
    const SCOPED: bool = false;

    fn bind(&mut self, name: &str, _: usize, _: usize, _: LocalKind, _: Option<&Type>) {
        (self.0)(name)
    }
}

struct Spelled<'a, 'o>(
    &'o mut Vec<&'a str>,
    &'o mut dyn FnMut(&'a str, &'a Expr) -> bool,
);

impl<'a> AstVisit<'a> for Spelled<'a, '_> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &'a Stmt, _: &std::collections::HashSet<String>) {
        if let Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } = s {
            self.0.push(name);
        }
        if let Stmt::Region { .. } = s {
            self.0.push(crate::loader::REGION);
        }
    }

    fn expr(&mut self, e: &'a Expr, _: &std::collections::HashSet<String>) -> bool {
        match e {
            Expr::Call {
                name,
                args,
                form: CallForm::Method,
                ..
            } if args.first().is_some_and(|recv| (self.1)(name, recv)) => {}
            // A hole of a tag may be what the tag's own type makes of it.
            Expr::Call { name, .. } if name == TAG_VALUE => {
                self.0.extend([TAG_VALUE, crate::ctor::HOLE]);
            }
            Expr::Call { name, .. } | Expr::TryConstruct { name, .. } | Expr::Var { name, .. } => {
                self.0.push(name)
            }
            Expr::Field { field, .. } => self.0.push(field),
            Expr::MapLit { .. } => self.0.push(Intrinsic::Map.name()),
            Expr::Float(..) => self.0.push("Float64"),
            Expr::Binary {
                op: BinOp::Match, ..
            } => self.0.push(crate::gen::REGEX_ISLAND),
            _ => {}
        }
        true
    }
}

/// Pushes onto `out` every name `b` spells as a callee, a variable, a field or
/// a store target, the type of a map or a float literal, `=~` and `region`. A local and a
/// field count too, so the names hold every function and module state `b`
/// reaches, before the link or after it: a namespace member `ns.f` is a field
/// until the link resolves it.
pub fn spelled<'a>(b: &'a Block, out: &mut Vec<&'a str>) {
    spelled_keyed(b, out, &mut |_, _| false);
}

/// [`spelled`], except that a method call `recv.f(..)` for which
/// `keyed(f, recv)` holds leaves `f` out: the caller reaches it by the
/// receiver's type.
pub fn spelled_keyed<'a>(
    b: &'a Block,
    out: &mut Vec<&'a str>,
    keyed: &mut dyn FnMut(&'a str, &'a Expr) -> bool,
) {
    ast_block(
        b,
        &mut std::collections::HashSet::new(),
        &mut Spelled(out, keyed),
    );
}

/// [`spelled`] for an expression.
pub fn expr_spelled<'a>(e: &'a Expr, out: &mut Vec<&'a str>) {
    ast_expr(
        e,
        &std::collections::HashSet::new(),
        &mut Spelled(out, &mut |_, _| false),
    );
}

/// Calls `f` with each binding of the local `v` in `b`: its `let` annotation,
/// and the value a `let` gives it.
pub fn each_binding_of(b: &Block, v: &str, f: &mut dyn FnMut(Option<&Type>, Option<&Expr>)) {
    let mut of = BindingsOf { v, value: None, f };
    ast_block(b, &mut std::collections::HashSet::new(), &mut of);
}

struct BindingsOf<'v, 'f, 'a> {
    v: &'v str,
    /// The value of the last `let v`, at the `let`'s position.
    value: Option<((usize, usize), &'a Expr)>,
    f: &'f mut dyn FnMut(Option<&Type>, Option<&Expr>),
}

impl<'a> AstVisit<'a> for BindingsOf<'_, '_, 'a> {
    const SCOPED: bool = false;

    fn stmt(&mut self, s: &'a Stmt, _: &std::collections::HashSet<String>) {
        if let Stmt::Let {
            name,
            value,
            line,
            col,
            ..
        } = s
        {
            if name == self.v {
                self.value = Some(((*line, *col), value));
            }
        }
    }

    fn bind(&mut self, name: &str, line: usize, col: usize, _: LocalKind, declared: Option<&Type>) {
        if name == self.v {
            let value = (self.value.take()).filter(|(at, _)| *at == (line, col));
            (self.f)(declared, value.map(|(_, e)| e));
        }
    }
}

/// Calls `f` with every name `b` binds: `let`s, loop variables, pattern binders
/// and lambda parameters.
pub fn each_binding(b: &Block, f: &mut dyn FnMut(&str)) {
    ast_block(b, &mut std::collections::HashSet::new(), &mut Binders(f));
}

/// Appends the id of every statement and expression in `e`.
pub fn node_ids(e: &Expr, out: &mut Vec<NodeId>) {
    ast_expr(e, &std::collections::HashSet::new(), &mut Ids(out));
}

// Places and mentions: questions about the shape of the AST, not rules.

/// Returns the root of a place path: `r.a[0]` gives `r`. A message names a path
/// and a borrow names its parameter, so they compare only at the root.
pub fn root_of(path: &str) -> &str {
    match path.find(['.', '[']) {
        Some(i) => &path[..i],
        None => path,
    }
}

/// Returns whether `e` reads the place `base` or a name derived from it.
///
/// A store releases what the place held unless the new value names the place:
/// `acc = acc + x` reads the old buffer. Derived names count
/// because a place desugar's write-back `t.xs = t.xs[]` hands the same buffer
/// back (`placeorder.vyrn`).
///
/// A block-bodied lambda or a block match arm answers `true` unread: `true` can
/// cost a leak, `false` a use-after-free.
pub fn mentions_place(e: &Expr, base: &str) -> bool {
    struct Mentions<'a> {
        base: &'a str,
        found: bool,
    }

    impl Mentions<'_> {
        fn derived(&self, n: &str) -> bool {
            let base = self.base;
            n == base
                || (n.len() > base.len()
                    && n.starts_with(base)
                    && matches!(n.as_bytes()[base.len()], b'.' | b'['))
        }
    }

    impl AstVisit<'_> for Mentions<'_> {
        const SCOPED: bool = false;

        fn expr(&mut self, e: &Expr, _: &std::collections::HashSet<String>) -> bool {
            match e {
                Expr::Var { name, .. } if self.derived(name) => self.found = true,
                // Unread, for the reason the doc gives.
                Expr::Lambda {
                    body: LambdaBody::Block(_),
                    ..
                } => self.found = true,
                Expr::Match { arms, .. } if arms.iter().any(|a| a.body.as_expr().is_none()) => {
                    self.found = true
                }
                _ => {}
            }
            !self.found
        }
    }

    let mut v = Mentions { base, found: false };
    ast_expr(e, &std::collections::HashSet::new(), &mut v);
    v.found
}

/// Calls `f` with the value of each `return` in `b`, if it has one, and its line.
pub fn each_return<'a>(b: &'a Block, f: &mut dyn FnMut(Option<&'a Expr>, usize)) {
    for s in &b.stmts {
        match s {
            Stmt::Return { value, line, .. } => f(value.as_ref(), *line),
            _ => sub_blocks(s).into_iter().for_each(|b| each_return(b, f)),
        }
    }
}

/// Returns the blocks nested directly in a statement.
pub fn sub_blocks(s: &Stmt) -> Vec<&Block> {
    match s {
        Stmt::If {
            then_block,
            else_block,
            ..
        } => {
            let mut v = vec![then_block];
            v.extend(else_block.as_ref());
            v
        }
        Stmt::While { body, .. } | Stmt::ForIn { body, .. } | Stmt::Region { body, .. } => {
            vec![body]
        }
        Stmt::Expr(Expr::Match { arms, .. }, _) => arms
            .iter()
            .filter_map(|a| match &a.body {
                ArmBody::Block(b) => Some(b),
                ArmBody::Expr(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Returns whether `e` calls a declared function with `args` satisfying `by`.
/// A name that starts with `@` is a builtin, which changes no binding.
pub fn calls_with(e: &Expr, by: &dyn Fn(&[Expr]) -> bool) -> bool {
    struct Calls<'f>(&'f dyn Fn(&[Expr]) -> bool, bool);

    impl AstVisit<'_> for Calls<'_> {
        const SCOPED: bool = false;

        fn expr(&mut self, e: &Expr, _: &std::collections::HashSet<String>) -> bool {
            if let Expr::Call { name, args, .. } = e {
                self.1 |= !name.starts_with('@') && (self.0)(args);
            }
            !self.1
        }
    }

    let mut v = Calls(by, false);
    ast_expr(e, &std::collections::HashSet::new(), &mut v);
    v.1
}

/// Returns the place `e` reads as `(root, path)`: `r.a.b` gives
/// `("r", "r.a.b")`. A move takes the root; a diagnostic quotes the path. `None`
/// for a non-place, which has no earlier owner to move from.
pub fn place_path(e: &Expr) -> Option<(String, String)> {
    match e {
        Expr::Var { name, .. } => Some((name.clone(), name.clone())),
        Expr::Field { expr, field, .. } => {
            let (root, path) = place_path(expr)?;
            Some((root, format!("{path}.{field}")))
        }
        // A take (`consume d.title`) is not a place: the frame cannot
        // reach its storage, so it is an owner everywhere.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_of_logic_types_answers_as_the_search() {
        let src = "type Claim = Prop
type Held = Array<Claim>
type Twice = Array<Held>
type Tree = { below: Array<Tree>, n: Int64 }
";
        let mut program = crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap();
        for (logic, held) in [(None, false), (Some(Some("std/logic".into())), true)] {
            program.logic = logic;
            let table = program.logic_types();
            let of = |name: &str| table.of(&Type::Named(name.into())).is_some();
            let found = ["Claim", "Held", "Twice", "Tree", "Absent"].map(of);
            assert_eq!(found, [held, held, held, false, false]);
            for d in &program.type_decls {
                let t = Type::Named(d.name.as_str().into());
                assert_eq!(table.of(&t), program.logic_type(&t), "{t:?}");
            }
        }
    }
}
