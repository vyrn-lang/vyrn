//! Symbol-query API for the LSP, over the parsed [`crate::ast::Program`] and the
//! lexer's token positions. The AST keeps only a line per node, so the name
//! columns and the cursor-to-identifier mapping come from the tokens. [`analyze`]
//! runs the whole pipeline once per document and returns diagnostics, the symbol
//! index and the identifier tokens; the LSP serves hover, go-to-definition and
//! completion from that [`Analysis`].

use crate::hash::QuickMap;

use std::borrow::Cow;

use crate::ast::{
    self, Capability, Expr, Function, GlobalDecl, Head, Intrinsic, MethodSig, Name, ProtocolDecl,
    Speech, Spellings, Stmt, Type, TypeDecl,
};
use crate::checker;
use crate::diagnostics::Diagnostic;
use crate::lexer::{self, Tok};
use crate::parser;
use crate::schema_reflect::member_text;
use crate::symbolmap::MappedSymbol;

/// Kind of a top-level symbol or a local binding (returned by [`resolve`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Type,
    /// A string an argument may be: a key of a finite string type, or a class.
    /// String completion only: it is no declaration.
    Key,
    Method,
    /// A record field. Member completion only: a field is not a standalone
    /// declaration, so it never appears in the symbol index.
    Field,
    /// A function parameter.
    Param,
    /// A `let` binding or a `for`-in loop variable, local to a function body.
    Local,
    /// A top-level module-state binding: `let [mut] name = init`.
    Global,
}

/// A top-level declaration the LSP can hover / jump to / complete.
#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// 1-based declaration line.
    pub line: usize,
    /// 1-based name column (0 = unknown; whole-line fallback).
    pub col: usize,
    /// 1-based column just past the name (exclusive); 0 = unknown.
    pub end_col: usize,
    /// Hover / signature text.
    pub detail: String,
    /// The declaration's `///` documentation (markdown), shown beneath the
    /// signature on hover. `None` without a doc comment, and for protocol
    /// method signatures, which carry no doc in the AST.
    pub doc: Option<String>,
    /// The module file this symbol was declared in: `None` for the open document,
    /// `Some(path)` for a symbol imported by [`analyze_linked`]. A foreign
    /// symbol has `col == 0`, because its columns belong to the other file.
    pub file: Option<String>,
    /// `let mut` module state; `false` for every other kind.
    pub mutable: bool,
}

/// An identifier token's source range, for cursor-to-token mapping.
#[derive(Debug, Clone)]
pub struct TokenInfo {
    pub text: String,
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
    /// For the `.` after a type's arguments, as in `Row<Int64, 4>.width()`, the
    /// index of the type's name in [`Analysis::tokens`].
    pub of: Option<usize>,
}

/// A local binding and its flavour, as the checker records them.
pub use crate::checker::{LocalBinding, LocalKind};

/// Everything the LSP needs for one document, built in a single pass.
#[derive(Debug, Clone)]
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    pub symbols: Vec<Symbol>,
    pub tokens: Vec<TokenInfo>,
    /// Local bindings (params, lets, for-variables) per function, for variable
    /// hover and go-to-definition.
    pub locals: Vec<LocalBinding>,
    /// What each identifier occurrence the check resolved names, by its
    /// `(line, col)`: the index in [`Self::locals`] of its binding, or `None`
    /// for a name past the locals. A binder names itself. [`local_at`] reads it.
    pub names: QuickMap<(usize, usize), Option<usize>>,
    /// What the check read each member on, by position.
    pub members: crate::checker::Members,
    /// The local name of each import that writes `original as local`, by the
    /// `(line, col)` of `original`.
    pub aliased: QuickMap<(usize, usize), String>,
    /// The record and the field each name of a record literal or pattern
    /// stands for beside its binding (`n` of `Line { n }`), by position.
    pub short_fields: QuickMap<(usize, usize), (String, String)>,
    /// [`crate::ast::Program::words`].
    pub words: Vec<(usize, usize)>,
    /// Sorted top-level declaration lines (functions, types, protocols, impls),
    /// which bound a function's line range when finding the enclosing function.
    pub decl_lines: Vec<usize>,
    /// The subset of [`Self::decl_lines`] that are function declarations
    /// (functions and impl methods), so a cursor inside a type or protocol decl
    /// is not taken for the preceding function.
    pub fn_lines: Vec<usize>,
    /// Whether a `where` clause of the file is about its own function
    /// ([`crate::ast::claim_name`]), which only an emitter settles.
    pub claims: bool,
    /// User protocol methods per implementing type (`impl P for T` gives `T`'s
    /// methods), for member completion on a concrete receiver. Indexed from the
    /// linked program when there is one, so imported impls count.
    pub impl_members: Vec<(Type, MethodDecl)>,
    /// Each protocol's methods, for member completion on a bounded generic
    /// receiver (`x: T` with `T: Show` offers `Show`'s methods).
    pub protocol_members: Vec<MethodDecl>,
    /// Each protocol's first member that takes the value alone and answers
    /// something, which a hover on `any P` compares by.
    pub protocols_read: Vec<(String, String)>,
    /// Per-function type-parameter bounds: `(fn decl line, type param, bound
    /// names)`, so a `Named("T")` receiver finds its protocols.
    pub type_param_bounds: Vec<(usize, String, Vec<String>)>,
    /// Record fields by declaring type name, for member completion on a record
    /// receiver and its jump. A refined field renders as written
    /// (`age: Int64 where value >= 18`).
    pub record_fields: Vec<RecordField>,
    /// The base of each declared type that is no record or union of its own: its values
    /// have the base's members too.
    pub bases: QuickMap<String, Type>,
    /// Every finite validated string type with its enumerated language, up to a
    /// cap, for string-literal completion: `t("` offers every
    /// `TransKey`. A type past the cap, infinite or not a regex is absent.
    pub finite_string_types: Vec<(String, Vec<String>)>,
    /// Top-level function name to parameter types, so string-literal completion
    /// finds the expected type at a call argument.
    pub fn_param_types: Vec<(String, Vec<Type>)>,
    /// Every sequence validated string type: an infinite
    /// space-separated sequence over a finite alphabet, such as `UtilityClasses`. Maps it to
    /// its single-token alphabet, taken from the DFA the compiler checks against,
    /// for token completion inside `class="..."` and a class call's argument.
    pub sequence_string_types: Vec<(String, Vec<String>)>,
    /// The function whose string argument is a class list, as a generator's
    /// editor companion names it in `vyrnClassCall*`. Empty when no claim's
    /// companion names one.
    pub class_call: String,
    /// The theme's stylesheet: the constant that the function a companion
    /// names in `vyrnStylesheet*` returns, so hover on a class token shows its
    /// rule or reports it safelisted. Empty when no theme is linked.
    pub class_css: String,
    /// Each impl of the open document whose members a protocol's derivation
    /// wrote: its line, and those members spelled as Vyrn source, for hover.
    pub derived: Vec<(usize, String)>,
    /// Each `import * as ns` binding and the exported symbols it reaches,
    /// so `ns.` completes and `ns.member` hovers and jumps. Filled
    /// only by [`analyze_linked`].
    pub namespaces: Vec<NamespaceInfo>,
    /// Each type with a home module the document reaches, named by its type
    /// key, with the functions the home exports: `T.` and `x.` complete them,
    /// and `T.f` and `x.f` hover and jump into the home. Filled only by
    /// [`analyze_linked`].
    pub homes: Vec<NamespaceInfo>,
    /// The origin tables of every generated module reachable from this document,
    /// for hover, completion and go-to-definition inside generator
    /// input files. Empty without a linker or without a span with an origin.
    pub origins: crate::origin::OriginMaps,
    /// Diagnostics relocated to a generator input file such as a `.vyx`.
    /// The LSP publishes them against that file's URI; they are not
    /// in [`Self::diagnostics`], which stays anchored to the open document.
    pub remapped: Vec<Diagnostic>,
    /// Every symbol the reachable generated modules map back to a declaration,
    /// with its derived wire facts. A declaration's own hover reads
    /// them: its file reaches no generator, so only a root that does knows them.
    pub symbol_maps: Vec<crate::symbolmap::MappedSymbol>,
    /// What the ownership analysis decided about every `let` in this document:
    /// reclaimed, or why not, at the cursor. Read from [`Judged::memory`],
    /// never re-derived, so it cannot disagree with the walk that decided. Empty when the checks did not run
    /// or no [`Judge`] was given.
    pub memory: Vec<MemoryNote>,
    /// What each function of this document costs, line by line: the rows of
    /// `vyrn why --cost`, read from [`Judged::cost`]. Empty when the checks did not run, found an
    /// error or no [`Judge`] was given.
    pub cost: Vec<FnCost>,
    /// The inferred contracts of this document's functions and record types,
    /// read from [`Judged::contracts`]: empty when [`Self::cost`] is.
    pub contracts: Vec<ContractNote>,
    /// The proof of each check removed in this document, by line, read from
    /// [`Judged::proofs`]: empty unless the [`Judge`] traces proofs.
    pub proofs: Vec<CheckProof>,
    /// The goals at each tactic and `case` arm of the root's theorems, read
    /// from [`Judged::goals`].
    pub goals: Vec<TacticGoals>,
    /// How the check left each theorem of the root, read from
    /// [`Judged::theorems`].
    pub theorems: Vec<TheoremNote>,
    /// The functions that wait, read from [`Judged::waits`]; a function's hover says so.
    pub waits: Vec<String>,
    /// The root's island literals, read from [`Judged::islands`]: the editor
    /// colours each with its grammar.
    pub islands: Vec<crate::gen::IslandSite>,
    /// The hash of every module the document links ([`crate::ast::Program::module_hashes`]),
    /// which stamps a saved profile with the source it ran. Empty when the checks did not run.
    pub module_hashes: std::collections::BTreeMap<String, String>,
    /// How hover, completion and type hints spell a declaration the loader
    /// renamed apart. Empty for a document no load linked.
    pub spellings: std::sync::Arc<Spellings>,
}

/// One goal of a proof in Vyrn: each hypothesis as `name: Type`, in the
/// order introduced, then the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownGoal {
    pub hyps: Vec<String>,
    pub target: String,
}

impl std::fmt::Display for ShownGoal {
    /// `h: T, k: U |- target`, the form a refusal quotes.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.hyps.is_empty() {
            true => write!(f, "|- {}", self.target),
            false => write!(f, "{} |- {}", self.hyps.join(", "), self.target),
        }
    }
}

/// How the check left one theorem of the root, for a lens above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TheoremNote {
    /// 1-based line: the theorem's own, or the impl's for one its protocol
    /// proves for it.
    pub line: usize,
    /// Its written name, `Point.sound` for one an impl proves.
    pub name: String,
    pub state: TheoremState,
    /// How many later theorems of the file cite it by name.
    pub cited: usize,
}

impl TheoremNote {
    /// What a lens above it says: proved or not, or an axiom, and how many later
    /// theorems cite it. A law an impl's protocol proves for it stands at the
    /// impl of `src`, by name.
    pub fn title(&self, src: &str) -> String {
        let state = match self.state {
            TheoremState::Proved => "\u{2713} proved",
            TheoremState::Refused => "\u{2717} not proved",
            TheoremState::Axiom => "axiom, taken with no proof",
        };
        let line = src.lines().nth(self.line - 1).unwrap_or_default();
        let of = match line.split_whitespace().any(|w| w == "theorem") {
            true => String::new(),
            false => format!(": {}", self.name.rsplit('.').next().unwrap_or_default()),
        };
        let cited = match self.cited {
            0 => String::new(),
            n => format!(" \u{b7} cited by {n}"),
        };
        format!("{state}{of}{cited}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TheoremState {
    Proved,
    Refused,
    /// An `intrinsic theorem`, which the logic takes with no proof.
    Axiom,
}

/// What a theorem's proof saw at one tactic or `case` arm, written from
/// `from` to `to` ([`crate::ast::TacticAt`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacticGoals {
    /// The goal's name, as Lean tags a case: the theorem's written name, then
    /// the constructor of each arm that holds it, as `oddSumSquare.Succ`.
    pub case: String,
    pub from: crate::gen::Pos,
    pub to: crate::gen::Pos,
    /// The goals the tactic acts on, its own first; an arm's one goal.
    pub before: Vec<ShownGoal>,
    pub after: After,
}

/// What follows a tactic or an arm ([`TacticGoals`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum After {
    /// The goals the tactic leaves, its own replaced by those it opens.
    Goals(Vec<ShownGoal>),
    /// The tactic fails on its goal.
    Fails,
    /// An arm, which no tactic follows.
    Arm,
}

/// One binding's memory answer, positioned for the editor: a
/// [`crate::own::MemoryRow`] with a position. The prose is the core's.
#[derive(Debug, Clone)]
pub struct MemoryNote {
    pub name: String,
    /// 1-based line of the `let`.
    pub line: usize,
    /// What happens to the value, in one line ([`crate::own::MemoryRow::text`]).
    pub text: String,
    /// The line where the value stops being live, when there is one: a move or
    /// a `drop`. `None` for a binding that lives to block exit.
    pub last_use: Option<usize>,
    /// What took it, for the inlay hint. `Some` exactly when `last_use` is a move.
    pub moved_into: Option<String>,
}

/// What one function of the document costs: its rows of `vyrn why --cost`, ordered by line and
/// then by verb.
#[derive(Debug, Clone)]
pub struct FnCost {
    pub name: String,
    /// 1-based line of the declaration.
    pub line: usize,
    pub lines: Vec<CostLine>,
}

/// One inferred contract a whole-body proof reads: a function's entry or result facts, or a
/// record type's invariant. `vyrn why --cost` prints it with what shows it.
#[derive(Debug, Clone)]
pub struct ContractNote {
    /// The function or type it is a contract of.
    pub name: String,
    /// 1-based line of a function's declaration; `None` for a type, whose
    /// symbol holds its line.
    pub line: Option<usize>,
    /// The facts the signature does not state, and whether they are proved.
    pub text: String,
}

/// Where a function runs, if the program hands it to a translator or such a function calls it.
#[derive(Debug, Clone)]
pub struct RunNote {
    /// The function, as its module writes it.
    pub name: String,
    /// The module that declares it; `None` for this document.
    pub file: Option<String>,
    /// 1-based line of the declaration.
    pub line: usize,
    /// The machines, as short as a lens: `GPU, CPU`.
    pub on: String,
    /// The same as a sentence, with who hands the function over or calls it, for a hover.
    pub why: String,
}

impl RunNote {
    /// Whether `r` names the function of the note, both of the same document. The note may be of
    /// an earlier text of it, so only a member, whose name may stand twice, is found by its line.
    pub fn is_of(&self, r: &Resolution) -> bool {
        r.kind == SymbolKind::Function
            && r.target_file.is_none()
            && match self.name.rsplit_once('.') {
                Some((_, member)) => self.line == r.target_line && r.name.ends_with(member),
                None => self.name == r.name,
            }
    }
}

/// What one verb does on one line of a function, in the words `vyrn why --cost` prints.
#[derive(Debug, Clone)]
pub struct CostLine {
    /// 1-based line.
    pub line: usize,
    /// The verb's key in a profile's sites (`vyrn_lower::insight::Verb::word`).
    pub verb: &'static str,
    /// Whether a run counts blocks for the row (`Verb::blocks`).
    pub blocks: bool,
    /// The deepest loop nest among the line's facts of this verb.
    pub depth: u32,
    /// The row in a few plain words, for an inlay label.
    pub label: String,
    /// The row in full, code in backticks, as `why --cost` prints it.
    pub text: String,
    /// Each noun of the row with its reason and its spans (`CostRow::cost_items`).
    pub items: Vec<CostItem>,
    /// How many facts the row joins: the sum of the counts its nouns carry.
    pub count: usize,
}

/// One noun of a [`CostLine`]: the noun in the verb's words, code in backticks, its reason
/// with the separator the verb puts before it (empty for none), and the span of each time the
/// line states it, [`crate::core::Span::NONE`] where no source expression spells it.
#[derive(Debug, Clone)]
pub struct CostItem {
    pub noun: String,
    pub reason: String,
    /// The item as a hover's line, whose title says what it does: the noun with a short
    /// reason, or what a kept check needs. Empty where the title says it all.
    pub brief: String,
    /// What the reader can write to avoid the cost.
    pub fix: Option<String>,
    pub spans: Vec<crate::core::Span>,
}

impl CostItem {
    /// The item for `n` of its sites, as `why --cost` prints it: `` `String` x2: the reason ``.
    pub fn text(&self, n: usize) -> String {
        match n {
            1 => format!("{}{}", self.noun, self.reason),
            n => format!("{} x{n}{}", self.noun, self.reason),
        }
    }
}

/// The proof of one goal of a check the compiler removed.
#[derive(Debug, Clone)]
pub struct CheckProof {
    /// The 1-based line of the check.
    pub line: usize,
    /// The expression the check guards, [`crate::core::Span::NONE`] where no source spells it.
    pub span: crate::core::Span,
    /// Whether a path reaches the check.
    pub reached: bool,
    /// The facts of the source the proof rests on.
    pub grounds: Vec<Ground>,
    /// The goal and every step, as `vyrn why --proofs` prints them.
    pub text: String,
}

/// One fact a proof rests on, over names the source writes, and what makes it true: `words`,
/// then the line where the source says it, if one does. `fact` is empty where the words say all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ground {
    pub fact: String,
    pub words: String,
    pub line: Option<usize>,
}

/// One `import * as ns` binding and the exported declarations it exposes.
/// Each member carries its file and line, like an imported
/// [`Symbol`].
#[derive(Debug, Clone)]
pub struct NamespaceInfo {
    pub name: String,
    pub members: Vec<Symbol>,
    /// The module key of the generated module the namespace names, whose source no file
    /// holds; `None` for a module on disk.
    pub generated: Option<String>,
    /// The `intrinsic type` declaration of a home named after a type the compiler
    /// supplies, which hover and go to definition on the type's name reach.
    pub decl: Option<Symbol>,
}

/// A field of a declared record type.
#[derive(Debug, Clone)]
pub struct RecordField {
    /// The declaring type's name in the linked program.
    pub of: String,
    pub completion: Completion,
    /// The field's type, so a chain `a.b.c` types `a.b` as the receiver of `c`.
    pub ty: Type,
    /// `None` where no source writes the name, as for a generation record.
    pub site: Option<Site>,
}

/// A method a protocol declares or an impl of it defines.
#[derive(Debug, Clone)]
pub struct MethodDecl {
    /// The protocol's name in the linked program.
    pub protocol: String,
    pub completion: Completion,
    /// `None` where no source writes the name, as for a derived member.
    pub site: Option<Site>,
}

/// Where a declaration's name is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// 1-based.
    pub line: usize,
    /// 1-based.
    pub col: usize,
    pub end_col: usize,
    /// As [`Resolution::target_file`].
    pub file: Option<String>,
    /// As [`Resolution::generated`].
    pub generated: Option<String>,
}

impl Site {
    /// Whether the name is written in the open document.
    fn is_here(&self) -> bool {
        self.file.is_none() && self.generated.is_none()
    }
}

/// Answer to "what is at this cursor": the declaration it resolves to.
#[derive(Debug, Clone)]
pub struct Resolution {
    pub name: String,
    pub kind: SymbolKind,
    /// Declaration location (for go-to-definition).
    pub target_line: usize,
    pub target_col: usize,
    pub target_end_col: usize,
    /// The file the declaration lives in: `None` for the open document,
    /// `Some(path)` for an imported symbol. The LSP gives no definition for a
    /// remote module key (`github:...`).
    pub target_file: Option<String>,
    /// Detail text (for hover).
    pub hover: String,
    /// The part of `hover` that is a declaration signature, which the editor
    /// shows as code. `None` when `hover` is prose.
    pub signature: Option<String>,
    /// Everything in `hover` after the signature, without the blank line that
    /// separates them. The whole of `hover` when there is no signature.
    pub doc: String,
    /// Whether a source declaration exists to jump to. `false` for a built-in
    /// method such as `push`: it has hover text but no definition site.
    pub definition: bool,
    /// The module key of the generated module that declares it, whose text no file holds;
    /// `target_file` is `None` then.
    pub generated: Option<String>,
    /// The builtin row it names, an index of [`crate::prelude::builtins`], whose declaration
    /// [`prelude_document`] writes; `target_*` are 0 then.
    pub builtin: Option<usize>,
}

/// One completion item (a top-level symbol).
#[derive(Debug, Clone)]
pub struct Completion {
    pub label: String,
    pub kind: SymbolKind,
    pub detail: String,
    /// The item's `///` documentation, when its declaration has one.
    pub doc: Option<String>,
}

/// Lexes, parses, type-checks and indexes `source` in one pass.
///
/// A lex error leaves `symbols`, `tokens` and `locals` empty, with the one lex
/// error in `diagnostics`. The parser recovers between declarations
/// and between statements, so after a parse error the partial program is still
/// indexed and hover, outline and completion keep working. The type check is
/// skipped after any parse error, so `diagnostics` then holds parse errors
/// only. [`analyze_judged`] runs the pipeline `vyrn check` runs instead.
pub fn analyze(source: &str) -> Analysis {
    analyze_inner(source, None, None, None)
}

/// Like [`analyze`], but resolves the document's imports through the module
/// loader, so a multi-file program gets real diagnostics.
///
/// Diagnostics come from the linked program. A problem inside an imported
/// module is reported at line 0 with an `in <file>: ...` prefix, so it shows
/// without being anchored to a wrong line of the open document.
pub fn analyze_linked(
    source: &str,
    root_path: &str,
    opts: &crate::loader::LoadOptions,
    resolver: &dyn crate::loader::ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Analysis {
    analyze_inner(source, Some((root_path, opts, resolver)), engine, None)
}

/// The pipeline `vyrn check` runs over a loaded program. It lives in
/// `vyrn-lower`, above this crate, which passes it in (`vyrn_lower::JUDGE`).
#[derive(Clone, Copy)]
pub struct Judge {
    /// Checks and synthesizes the program, judges ownership, and makes the
    /// floor decision the load deferred.
    pub check: fn(
        &mut crate::ast::Program,
        Option<&crate::gen::GenEngine>,
        Option<crate::floor::Pending>,
        Option<Linker<'_>>,
    ) -> Judged,
}

/// What [`analyze_linked`] links with: the root path, the load options and
/// the resolver.
pub type Linker<'a> = (
    &'a str,
    &'a crate::loader::LoadOptions,
    &'a dyn crate::loader::ModuleResolver,
);

/// What [`Judge::check`] returns.
pub struct Judged {
    /// Every diagnostic, in the order `vyrn check` prints them.
    pub diagnostics: Vec<Diagnostic>,
    /// The root module's bindings, typed.
    pub binders: crate::checker::Binders,
    /// Per function, the placer's memory rows ([`crate::own::Ownership::memory`]);
    /// empty for a program the kernel did not judge.
    pub memory: QuickMap<crate::ast::FnId, Vec<crate::own::MemoryRow>>,
    /// The cost of each function of the root file; empty for a program the kernel did not judge.
    pub cost: Vec<FnCost>,
    /// The inferred contracts of the root file's functions and record types,
    /// as `vyrn why --cost` states them; filled with [`Self::cost`].
    pub contracts: Vec<ContractNote>,
    /// The proof of each check removed in the root file, by line; empty unless the judge
    /// traces proofs.
    pub proofs: Vec<CheckProof>,
    /// The goals at each tactic and arm of the root's theorems; empty unless
    /// the judge traces goals.
    pub goals: Vec<TacticGoals>,
    /// How each of the root's theorems was left; empty where [`Self::goals`]
    /// is not traced, and for a program an earlier check refused.
    pub theorems: Vec<TheoremNote>,
    /// The linked name of each function whose effect set holds `waits`; empty for a program
    /// the kernel did not judge.
    pub waits: Vec<String>,
    /// The root's island literals ([`crate::checker::Recorded::islands`]).
    pub islands: Vec<crate::gen::IslandSite>,
}

/// Like [`analyze_linked`], but runs the pipeline `vyrn check` runs:
/// `judge`'s diagnostics, and its memory rows on hover. With no `linker`, the
/// source loads as `untitled.vyrn` in the working directory, with the default
/// std root, as `vyrn check` would load that file. `engine` runs its
/// generators.
pub fn analyze_judged(
    source: &str,
    linker: Option<Linker<'_>>,
    engine: Option<&crate::gen::GenEngine>,
    judge: &Judge,
) -> Analysis {
    let opts = crate::loader::LoadOptions {
        std_root: crate::manifest::std_root(),
        ..Default::default()
    };
    let linker = linker.unwrap_or(("untitled.vyrn", &opts, &crate::loader::DiskResolver));
    analyze_inner(source, Some(linker), engine, Some(judge))
}

/// Rewrites a foreign-file diagnostic so it shows in the root document without
/// a wrong anchor. A generated module is named as a reader sees its key.
fn adopt_foreign(mut d: Diagnostic) -> Diagnostic {
    if let Some(file) = d.file.take() {
        let file = crate::loader::shown_key(&file, None);
        d.message = format!("in {file}: {}", d.message);
        d.line = 0;
        d.col = 0;
        d.end_col = 0;
    }
    d
}

/// Appends the identifier, `.` and `::` tokens of `tokens`, and each reserved word that
/// stands where a field's name does, after a `.` or before a `:`, moved to stand at
/// 1-based `at`, then each interpolation hole's, in source order. A hole that
/// does not lex has no tokens: its refusal is the parser's.
fn token_infos(tokens: &[lexer::Token], at: (usize, usize), out: &mut Vec<TokenInfo>) {
    // The name before each open `<`, and the one whose `>` was the last token.
    let (mut open, mut closed) = (Vec::new(), None);
    for (i, t) in tokens.iter().enumerate() {
        let (line, col) = lexer::moved((t.line, t.col), at);
        let of = closed.take();
        let text = match &t.tok {
            Tok::Lt => {
                open.push(out.len().checked_sub(1));
                continue;
            }
            Tok::Gt => {
                closed = open.pop().flatten();
                continue;
            }
            Tok::Shr => {
                open.pop();
                closed = open.pop().flatten();
                continue;
            }
            Tok::Ident(s) => s.to_string(),
            Tok::Dot => ".".to_string(),
            Tok::ColonColon => "::".to_string(),
            word if let Some(name) = word.keyword_text() => {
                let after = i > 0 && tokens[i - 1].tok == Tok::Dot;
                let before = tokens.get(i + 1).is_some_and(|n| n.tok == Tok::Colon);
                if !after && !before {
                    continue;
                }
                name.to_string()
            }
            Tok::TemplateStr { exprs, .. } => {
                for hole in exprs {
                    if let Ok(inner) = lexer::lex(&hole.src) {
                        token_infos(&inner, lexer::moved((hole.line, hole.col), at), out);
                    }
                }
                continue;
            }
            _ => continue,
        };
        let end_col = col + text.chars().count();
        out.push(TokenInfo {
            text,
            line,
            col,
            end_col,
            of,
        });
    }
}

fn analyze_inner(
    source: &str,
    linker: Option<Linker<'_>>,
    engine: Option<&crate::gen::GenEngine>,
    judge: Option<&Judge>,
) -> Analysis {
    let tokens = match lexer::lex(source) {
        Ok(t) => t,
        Err(d) => return empty_analysis(vec![d]),
    };
    // Cache identifier tokens, for cursor mapping and for each declaration
    // name's column, plus `.` and `::` tokens: [`member_completions`] finds the
    // receiver before a `.foo` or `::P` through them. No name is `.` or `::`, so
    // they do not affect [`resolve`] or the name-column search. An
    // interpolation hole's tokens stand where the hole does, so hover,
    // completion and colour reach into `"\{t.name}"`.
    let mut tok_info: Vec<TokenInfo> = Vec::new();
    token_infos(&tokens, (1, 1), &mut tok_info);
    // First column of each keyword or operator token, per line, captured before
    // the parser takes `tokens`. [`pin_diagnostics`] pins a line-only diagnostic
    // to the keyword it is about.
    let mut kw_cols: crate::hash::QuickMap<usize, crate::hash::QuickMap<String, (usize, usize)>> =
        crate::hash::QuickMap::default();
    for t in tokens.iter() {
        if let Some(text) = keyword_text(&t.tok) {
            let width = text.chars().count();
            kw_cols
                .entry(t.line)
                .or_default()
                .entry(text)
                .or_insert((t.col, t.col + width));
        }
    }

    let braced = braced_names(&tokens);

    let (program, parse_errors) = parser::parse_accum(tokens);
    // After a parse error the partial program still feeds the index below, but
    // the type and ownership checks are skipped: on a partial AST they would
    // only cascade into bogus diagnostics.
    let parse_failed = !parse_errors.is_empty();
    let mut diags: Vec<Diagnostic> = parse_errors;

    // With a linker, check the linked program, as `vyrn check` does; the
    // parsed root still feeds the index. `pending` is the floor decision the
    // load leaves to the judge. `None` means the check was skipped or the link
    // failed, with its diagnostics already in `diags`. `remapped` holds the
    // diagnostics that belong to a generator input file.
    let mut origins = crate::origin::OriginMaps::default();
    let mut graph: crate::loader::ModuleGraph = Vec::new();
    let mut remapped: Vec<Diagnostic> = Vec::new();
    let mut pending = None;
    let mut checked: Option<crate::ast::Program> = if parse_failed {
        None
    } else {
        match &linker {
            Some((root_path, opts, resolver)) => {
                let (loaded, o, load_warnings, g, p) =
                    crate::loader::load_with_origins(source, root_path, opts, *resolver, engine);
                pending = p;
                graph = g;
                // The origin maps come back even from a failed load,
                // so a `.vyx` whose template stopped lexing still gets its squiggle.
                origins = o;
                // A generator's warning is already positioned in its input file,
                // so it routes like a remapped error.
                for d in load_warnings {
                    if d.from_generated {
                        remapped.push(d);
                    } else {
                        diags.push(adopt_foreign(d));
                    }
                }
                match loaded {
                    Ok(linked) => Some(linked),
                    Err(load_diags) => {
                        // The loader already remapped failures inside a generated
                        // module onto their input file, so those go to `remapped`
                        // and land in the buffer the user is typing in.
                        for d in load_diags {
                            if d.from_generated {
                                remapped.push(d);
                            } else {
                                diags.push(adopt_foreign(d));
                            }
                        }
                        None
                    }
                }
            }
            None => Some(program.clone()),
        }
    };
    // The check returns the diagnostics and every binding it made in the root
    // module, typed, so an unannotated `let x = 5` hovers as `let x: Int64`.
    let mut memory = QuickMap::default();
    let mut cost = Vec::new();
    let mut contracts = Vec::new();
    let mut waits = Vec::new();
    let mut islands = Vec::new();
    let mut proofs = Vec::new();
    let mut goals = Vec::new();
    let mut theorems = Vec::new();
    let locals = match &mut checked {
        Some(prog) => {
            let cs = crate::prof::phase("check: the analysis's own");
            let rooted = (linker.as_ref())
                .map(|(path, _, resolver)| crate::loader::WithRoot::new(path, source, *resolver));
            let linker =
                (linker.zip(rooted.as_ref())).map(|((path, opts, _), r)| (path, opts, r as _));
            let (checked_diags, binders) = checker::with_uses(|| match judge {
                Some(judge) => {
                    let judged = (judge.check)(prog, engine, pending, linker);
                    memory = judged.memory;
                    cost = judged.cost;
                    contracts = judged.contracts;
                    proofs = judged.proofs;
                    goals = judged.goals;
                    theorems = judged.theorems;
                    waits = judged.waits;
                    islands = judged.islands;
                    (judged.diagnostics, judged.binders)
                }
                None => {
                    let refused = crate::ctor::before_check(prog);
                    let (mut diags, binders) = checker::check_accum_recording(prog);
                    diags.splice(0..0, refused);
                    (diags, binders)
                }
            });
            drop(cs);
            // A diagnostic at an origin-governed line of a generated module moves
            // to its input file and is set aside for that file's URI.
            // Everything else shows in the root at line 0.
            for mut d in checked_diags {
                if !origins.is_empty() && origins.remap(&mut d) {
                    remapped.push(d);
                } else {
                    diags.push(adopt_foreign(d));
                }
            }
            binders
        }
        // A parse error stops the check; the recovered statements still bind
        // names the reader hovers, untyped.
        None => checker::Binders {
            locals: checker::local_index(&program, &Default::default()),
            ..Default::default()
        },
    };
    let names = name_index(&locals.locals, locals.uses);
    let (locals, mut members) = (locals.locals, locals.members);
    let short_fields = (members.fields.iter())
        .filter(|(at, (_, f))| braced.get(at) == Some(f))
        .map(|(at, f)| (*at, f.clone()))
        .collect();
    members.fields = field_labels(members.fields, &tok_info);
    pin_diagnostics(&mut diags, &kw_cols, &tok_info);

    // The symbol map every generated module bakes in, so a symbol
    // that stands for a declaration resolves to it: file, line, doc and wire
    // facts. A module with no map costs a failed substring search.
    let origin_index = match linker {
        Some((_, _, resolver)) if !graph.is_empty() => OriginIndex::build(&graph, resolver),
        _ => OriginIndex::default(),
    };

    let spellings = checked
        .as_ref()
        .map(|p| p.spellings.clone())
        .unwrap_or_default();
    let aliased = (program.imports.iter())
        .flat_map(|i| i.names.iter().map(move |n| (i.line, n)))
        .filter_map(|(line, n)| {
            let local = n.alias.clone()?;
            let at = (tok_info.iter())
                .find(|t| t.line >= line && t.col == n.col && t.text == n.original)?;
            Some(((at.line, at.col), local))
        })
        .collect();
    let decl_lines = decl_lines(&program);
    let fn_lines = fn_lines(&program);
    let claims =
        (program.functions.iter()).any(|f| f.module.is_none() && ast::claimed(&f.name).is_some());
    let mut symbols = index_symbols(&program, &tok_info, &spellings);
    // Declarations the root imports, indexed from each module's own parse with
    // their file, so hover and go-to-definition reach the imported module.
    // A program the link or the check refuses still imports them.
    let imported = index_imported_symbols(&program, &graph, linker, &origin_index);
    symbols.extend(imported);
    // Namespace bindings and their exports; needs the linker to map
    // each namespace import to its module.
    let namespaces = index_namespaces(&graph, &program, linker, &origin_index);
    let homes = index_homes(checked.as_ref(), source, &tok_info, linker);

    // Member tables for `.foo` completion. Impls and protocols come from the
    // linked program when there is one, since impls are global; bounds come from
    // the root's functions, the only bodies with a cursor.
    let member_src = checked.as_ref().unwrap_or(&program);
    // Each declaring module is lexed once, for its members' name tokens: the root's
    // text, a generated module's, or what the resolver reads.
    let mut lexed: QuickMap<Option<&str>, Vec<lexer::Token>> = QuickMap::default();
    let gen_of = |module: Option<&str>| module.and_then(|m| generated_text(&graph, m));
    let lex_module = |module: Option<&str>| {
        let text = match (module, &linker) {
            (None, _) => Some(std::borrow::Cow::Borrowed(source)),
            (Some(m), Some((_, _, resolver))) => module_text(m, *resolver, gen_of(module)),
            (Some(_), None) => None,
        };
        (text.and_then(|t| lexer::lex(&t).ok())).unwrap_or_default()
    };
    let site_in = |module: Option<&str>, (line, col, end_col)| {
        let gen = gen_of(module);
        Site {
            line,
            col,
            end_col,
            file: module.filter(|_| gen.is_none()).map(str::to_string),
            generated: gen.and(module).map(str::to_string),
        }
    };
    let mut impl_members = Vec::new();
    for imp in &member_src.impls {
        let module = imp.module.as_deref();
        let tokens = lexed.entry(module).or_insert_with(|| lex_module(module));
        for m in own_projections(imp).filter(|_| !imp.holds_parts()) {
            let (_, name) = ast::owner_of(&m.name).expect("an owned name");
            let at = word_on_line(tokens, name, m.line);
            let decl = MethodDecl {
                protocol: imp.protocol.clone(),
                completion: Completion {
                    label: name.to_string(),
                    kind: SymbolKind::Method,
                    detail: projection_detail(&m, &spellings),
                    doc: m.doc.clone(),
                },
                site: at.map(|at| site_in(module, at)),
            };
            impl_members.push((imp.ty.clone(), decl));
        }
        for m in &imp.methods {
            let doc = m
                .doc
                .clone()
                .or_else(|| signature_doc(&member_src.protocols, &imp.protocol, &m.name));
            let at = (!imp.derived).then(|| word_on_line(tokens, &m.name, m.line));
            let decl = MethodDecl {
                protocol: imp.protocol.clone(),
                completion: Completion {
                    label: m.name.to_string(),
                    kind: SymbolKind::Method,
                    detail: function_detail(m, &spellings),
                    doc,
                },
                site: at.flatten().map(|at| site_in(module, at)),
            };
            impl_members.push((imp.ty.clone(), decl));
        }
    }
    let mut protocol_members = Vec::new();
    let protocols_read = (member_src.protocols.iter())
        .filter_map(|p| Some((p.name.clone(), p.reads()?.name.clone())))
        .collect();
    for p in &member_src.protocols {
        let module = p.module.as_deref();
        let tokens = lexed.entry(module).or_insert_with(|| lex_module(module));
        for m in &p.methods {
            protocol_members.push(MethodDecl {
                protocol: p.name.clone(),
                completion: Completion {
                    label: m.name.clone(),
                    kind: SymbolKind::Method,
                    detail: method_sig_detail(m, &spellings),
                    doc: m.doc.clone(),
                },
                site: word_on_line(tokens, &m.name, m.line).map(|at| site_in(module, at)),
            });
        }
    }
    let type_param_bounds = program
        .functions
        .iter()
        .chain(program.impls.iter().flat_map(|i| i.methods.iter()))
        .flat_map(|f| {
            f.type_bounds.iter().map(|(tp, bs)| {
                let names = bs.iter().map(|b| b.protocol.clone()).collect();
                (f.line, tp.clone(), names)
            })
        })
        .collect();
    let based = |t: &&ast::TypeDecl| !matches!(t.base, Type::Record(_) | Type::Union(_));
    let bases = (member_src.type_decls.iter().filter(based))
        .map(|t| (t.name.clone(), t.base.clone()))
        .collect();
    let mut record_fields = Vec::new();
    for t in &member_src.type_decls {
        // Skip synthetic inline-refinement decls (`User.age`); the parent record
        // holds the fields.
        if ast::is_synthetic(&t.name) {
            continue;
        }
        if let Type::Record(fields) = &t.base {
            let module = t.module.as_deref();
            let tokens = lexed.entry(module).or_insert_with(|| lex_module(module));
            let names = (t.line > 0)
                .then(|| record_field_names(tokens, t.line))
                .unwrap_or_default();
            for f in fields {
                record_fields.push(RecordField {
                    of: t.name.clone(),
                    ty: f.ty.clone(),
                    site: (names.iter())
                        .find(|(n, _)| *n == f.name)
                        .map(|(_, at)| site_in(module, *at)),
                    completion: Completion {
                        label: f.name.clone(),
                        kind: SymbolKind::Field,
                        detail: {
                            let say = signature_speech(&spellings, &[&f.ty], &[]);
                            member_text(
                                t,
                                f,
                                |n| member_src.type_decls.iter().find(|d| d.name == n),
                                &|t| say.ty(t).to_string(),
                            )
                        },
                        doc: t.member_doc(&f.name).map(str::to_string),
                    },
                });
            }
        }
    }
    // A named part reads as a field does.
    let parts = member_src.impls.iter().filter(|i| i.holds_parts());
    for (imp, f) in parts.flat_map(|i| i.places.iter().map(move |f| (i, f))) {
        let Some(of) = declared_name(&imp.ty) else {
            continue;
        };
        let module = imp.module.as_deref();
        let tokens = lexed.entry(module).or_insert_with(|| lex_module(module));
        let say = signature_speech(&spellings, &[&f.ret], &[]);
        record_fields.push(RecordField {
            of: of.to_string(),
            ty: f.ret.clone(),
            site: word_on_line(tokens, &f.name, f.line).map(|at| site_in(module, at)),
            completion: Completion {
                label: f.name.to_string(),
                kind: SymbolKind::Field,
                detail: format!("{}: {}", f.name, say.ty(&f.ret)),
                doc: f.doc.clone(),
            },
        });
    }

    // Enumerate each finite string type's language once, up to the cap,
    // and record top-level fn parameter types, for string-literal
    // completion.
    const STRING_COMPLETION_CAP: usize = 1000;
    let mut finite_string_types = Vec::new();
    for t in &member_src.type_decls {
        if ast::is_synthetic(&t.name) {
            continue;
        }
        if let Some(domain) = crate::finite::enumerate_type(t, STRING_COMPLETION_CAP) {
            finite_string_types.push((t.name.clone(), domain));
        }
    }
    let fn_param_types = member_src
        .functions
        .iter()
        .map(|f| {
            (
                f.name.to_string(),
                f.params.iter().map(|p| p.ty.clone()).collect(),
            )
        })
        .collect();

    // The token alphabet of each sequence string type, for class
    // token completion. The cap is higher than the finite path's: a realistic
    // theme's alphabet runs to a couple of thousand tokens.
    const CLASS_ALPHABET_CAP: usize = 8192;
    let mut sequence_string_types = Vec::new();
    for t in &member_src.type_decls {
        if ast::is_synthetic(&t.name) {
            continue;
        }
        if let Some(alphabet) = crate::finite::enumerate_alphabet(t, CLASS_ALPHABET_CAP) {
            sequence_string_types.push((t.name.clone(), alphabet));
        }
    }
    // The class call and the stylesheet come from the companions of the
    // root's claims, asked only when a sequence type is present, so a program
    // without a theme runs no companion.
    let ask = |prefix: &str| match linker {
        Some((root, opts, resolver)) if !sequence_string_types.is_empty() => {
            let answers =
                crate::audience::companion_answers(root, &program, prefix, opts, resolver, engine);
            (answers.into_iter().map(|(_, answer)| answer))
                .find(|answer| !answer.is_empty())
                .unwrap_or_default()
        }
        _ => String::new(),
    };
    let class_call = ask("vyrnClassCall");
    let class_css = string_constant(member_src, &ask("vyrnStylesheet")).unwrap_or_default();

    // Memory notes only when the checks ran and found no error: the analysis
    // reads a program the checker approved. `remapped` counts too, because a
    // type error at an origin-governed line leaves `diags` empty, and
    // the lowering refuses a body typed `<type error>`.
    let errored =
        |d: &crate::diagnostics::Diagnostic| d.severity == crate::diagnostics::Severity::Error;
    let clean = !diags.iter().any(errored) && !remapped.iter().any(errored);
    let memory = match &checked {
        Some(prog) if clean => memory_notes(prog, &memory),
        _ => Vec::new(),
    };
    let module_hashes = (checked.as_ref())
        .map(|p| p.module_hashes.clone())
        .unwrap_or_default();
    if !clean {
        cost.clear();
        contracts.clear();
    }

    let derived = (checked
        .iter()
        .flat_map(|p| p.impls.iter().map(move |i| (p, i))))
    .filter(|(_, i)| i.derived && i.module.is_none())
    .map(|(p, i)| {
        let members: Vec<String> = (i.methods.iter())
            .map(|m| crate::unparse::function(m, &p.spellings))
            .collect();
        (i.line, members.join("\n\n"))
    })
    .collect();
    Analysis {
        derived,
        diagnostics: diags,
        memory,
        cost,
        contracts,
        proofs,
        goals,
        theorems,
        waits,
        islands,
        module_hashes,
        symbols,
        tokens: tok_info,
        locals,
        names,
        members,
        aliased,
        short_fields,
        words: program.words,
        decl_lines,
        fn_lines,
        claims,
        impl_members,
        protocol_members,
        protocols_read,
        type_param_bounds,
        record_fields,
        bases,
        finite_string_types,
        fn_param_types,
        sequence_string_types,
        class_call,
        class_css,
        namespaces,
        homes,
        origins,
        remapped,
        symbol_maps: origin_index.all,
        spellings,
    }
}

/// [`Analysis::names`] from the bindings and the check's record of uses. A use
/// of a binding the index skips (a `test` body's) gets no row.
fn name_index(
    locals: &[LocalBinding],
    uses: checker::Uses,
) -> QuickMap<(usize, usize), Option<usize>> {
    let at: QuickMap<(usize, usize), usize> = (locals.iter().enumerate())
        .map(|(i, b)| ((b.line, b.col), i))
        .collect();
    let mut out: QuickMap<_, _> = (uses.into_iter())
        .filter_map(|(k, to)| match to {
            Some(p) => Some((k, Some(*at.get(&p)?))),
            None => Some((k, None)),
        })
        .collect();
    out.extend(at.into_iter().map(|(k, i)| (k, Some(i))));
    out
}

/// Each name of `tokens` that stands alone between commas in braces, by
/// position: the ones a record literal or pattern gives as `{ n }`.
fn braced_names(tokens: &[lexer::Token]) -> QuickMap<(usize, usize), String> {
    let mut open = Vec::new();
    let mut out = QuickMap::default();
    for (i, t) in tokens.iter().enumerate() {
        match &t.tok {
            Tok::LBrace | Tok::LParen | Tok::LBracket => open.push(t.tok == Tok::LBrace),
            Tok::RBrace | Tok::RParen | Tok::RBracket => {
                open.pop();
            }
            Tok::Ident(name) if open.last() == Some(&true) => {
                let (before, after) = (i.checked_sub(1).map(|i| &tokens[i].tok), tokens.get(i + 1));
                if matches!(before, Some(Tok::LBrace | Tok::Comma))
                    && after.is_some_and(|t| matches!(t.tok, Tok::RBrace | Tok::Comma))
                {
                    out.insert((t.line, t.col), name.to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// `fields` keyed by the field's own name token among `tokens`: the one before
/// the value or the binder, where it spells the field. A field that stands
/// for itself (`Line { n }`) or that a pattern takes by place has none.
fn field_labels(
    fields: QuickMap<(usize, usize), (String, String)>,
    tokens: &[TokenInfo],
) -> QuickMap<(usize, usize), (String, String)> {
    let mut starts: Vec<_> = fields.into_iter().collect();
    starts.sort();
    let mut before = 0;
    let mut out = QuickMap::default();
    let mut ordered: Vec<&TokenInfo> = tokens.iter().collect();
    ordered.sort_by_key(|t| (t.line, t.col));
    for (at, field) in starts {
        while ordered.get(before).is_some_and(|t| (t.line, t.col) < at) {
            before += 1;
        }
        let label = before.checked_sub(1).map(|i| ordered[i]);
        if let Some(t) = label.filter(|t| t.text == field.1) {
            out.insert((t.line, t.col), field);
        }
    }
    out
}

/// Every `let` in the root module, with what the ownership analysis decided.
/// A function with no `module` tag belongs to this document, the filter
/// the hover reads.
fn memory_notes(
    program: &crate::ast::Program,
    memory: &QuickMap<crate::ast::FnId, Vec<crate::own::MemoryRow>>,
) -> Vec<MemoryNote> {
    let mut out = Vec::new();
    for (i, f) in program.functions.iter().enumerate() {
        if f.module.is_some() || f.is_extern || f.is_short() {
            continue;
        }
        let Some(notes) = memory.get(&crate::ast::FnId::nth(i)) else {
            continue;
        };
        for n in notes {
            // A binding whose type owns no heap has nothing to reclaim, so the
            // hover says nothing about it.
            if matches!(n.bucket, crate::own::Bucket::Leaked { heap: false, .. }) {
                continue;
            }
            out.push(MemoryNote {
                name: n.name.clone(),
                line: n.line,
                text: n.text.clone(),
                last_use: n.last_use,
                moved_into: n.moved_into.clone(),
            });
        }
    }
    out
}

/// An `Analysis` with everything but `diagnostics` empty (a lex failure).
fn empty_analysis(diagnostics: Vec<Diagnostic>) -> Analysis {
    Analysis {
        diagnostics,
        symbols: Vec::new(),
        tokens: Vec::new(),
        locals: Vec::new(),
        names: QuickMap::default(),
        decl_lines: Vec::new(),
        fn_lines: Vec::new(),
        claims: false,
        members: Default::default(),
        aliased: QuickMap::default(),
        short_fields: QuickMap::default(),
        words: Vec::new(),
        impl_members: Vec::new(),
        protocol_members: Vec::new(),
        protocols_read: Vec::new(),
        type_param_bounds: Vec::new(),
        record_fields: Vec::new(),
        bases: QuickMap::default(),
        finite_string_types: Vec::new(),
        fn_param_types: Vec::new(),
        sequence_string_types: Vec::new(),
        class_call: String::new(),
        class_css: String::new(),
        derived: Vec::new(),
        namespaces: Vec::new(),
        homes: Vec::new(),
        origins: crate::origin::OriginMaps::default(),
        remapped: Vec::new(),
        symbol_maps: Vec::new(),
        memory: Vec::new(),
        cost: Vec::new(),
        contracts: Vec::new(),
        proofs: Vec::new(),
        goals: Vec::new(),
        theorems: Vec::new(),
        waits: Vec::new(),
        islands: Vec::new(),
        module_hashes: Default::default(),
        spellings: Default::default(),
    }
}

/// The source text of a keyword or operator token, or `None` for an identifier
/// or a literal. Reads [`lexer::token_name_and_text`], the table the `lex()`
/// builtin reads.
fn keyword_text(t: &Tok) -> Option<String> {
    match crate::lexer::token_name_and_text(t) {
        (kind, text) if kind == "keyword" || kind == "punct" => Some(text),
        _ => None,
    }
}

/// The text inside each backtick-quoted span of `msg`, in order:
/// `` `match` is missing variant `B` `` gives `["match", "B"]`. The first one
/// on the diagnostic's line is the pin target.
fn backtick_tokens(msg: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = msg;
    while let Some(open) = rest.find('`') {
        rest = &rest[open + 1..];
        if let Some(close) = rest.find('`') {
            out.push(&rest[..close]);
            rest = &rest[close + 1..];
        } else {
            break;
        }
    }
    out
}

/// Pins line-only checker and move-check diagnostics (`col == 0`) to the token
/// they are about, so the LSP does not squiggle the whole line.
///
/// Nearly every such message backtick-quotes its keyword or name. For each
/// quoted token, this looks for its column on the diagnostic's line: first
/// among identifiers, then among keywords and operators, then the root of a
/// quoted path (`b.xs[0]`). With no match the diagnostic stays line-only. Only
/// positions change, never message text.
fn pin_diagnostics(
    diags: &mut [Diagnostic],
    kw_cols: &crate::hash::QuickMap<usize, crate::hash::QuickMap<String, (usize, usize)>>,
    tok_info: &[TokenInfo],
) {
    for d in diags.iter_mut() {
        // Lex and parse diagnostics carry their own span. A judgment that knows
        // only where its name or keyword starts spans the token there.
        if d.col != 0 {
            if d.end_col == 0 && !matches!(d.stage, "lex" | "parse") {
                let name = tok_info.iter().find(|t| t.line == d.line && t.col == d.col);
                let kw = (kw_cols.get(&d.line).into_iter().flat_map(|k| k.values()))
                    .find(|(col, _)| *col == d.col);
                d.end_col = name.map(|t| t.end_col).or(kw.map(|k| k.1)).unwrap_or(0);
            }
            continue;
        }
        for target in backtick_tokens(&d.message) {
            // Identifier path: a user name on this line.
            if let Some(t) = tok_info
                .iter()
                .find(|t| t.line == d.line && t.text == target)
            {
                d.col = t.col;
                d.end_col = t.end_col;
                break;
            }
            // Keyword or operator path. Reserved words are never identifiers, so
            // the identifier path cannot have matched them.
            if let Some(&(col, end_col)) = kw_cols.get(&d.line).and_then(|kws| kws.get(target)) {
                d.col = col;
                d.end_col = end_col;
                break;
            }
            // A path is not a token. The kernel words its refusals about places
            // and calls (`f(..)`), and the checker about applied types
            // (`F<_>`), so the pin is the root, which is a token on the line. At the
            // declaration of `P.member` the line has only the member.
            let root = &target[..target.find(['.', '[', '(', '<']).unwrap_or(target.len())];
            let member = target.rsplit_once('.').map_or("", |(_, m)| m);
            for part in [root, member].iter().filter(|p| **p != target) {
                if let Some(t) = tok_info
                    .iter()
                    .find(|t| t.line == d.line && t.text == *part)
                {
                    d.col = t.col;
                    d.end_col = t.end_col;
                    break;
                }
            }
            if d.col != 0 {
                break;
            }
        }
    }
}

/// What an identifier token names, in the one order hover, colour and
/// references read: a local binding ([`local_at`]), a namespace's member, a
/// member the caller finds, a namespace, a top-level symbol. Builtins come
/// after, in each caller.
enum Named<'a, M> {
    Local(&'a LocalBinding),
    /// `ns.member`, after an unshadowed namespace. Before top-level symbols, so
    /// a same-named declaration does not capture a qualified member.
    NsMember(&'a NamespaceInfo, &'a Symbol),
    /// A declared record's field, where it is declared, read, written or
    /// given in a record literal or pattern.
    Field(&'a RecordField),
    /// A protocol's or an impl's method, where it is declared or called.
    Method(&'a MethodDecl),
    /// The parameter an argument's name names, where no local of this document is it.
    Argument(&'a crate::checker::Argument),
    Member(M),
    Namespace(&'a NamespaceInfo),
    Symbol(&'a Symbol),
}

/// The first [`Named`] answer for `tok`. A member position (`recv.tok`) names
/// a member, never a local or a top-level symbol. `member` is the caller's
/// rule for a member no source declares, asked after the declared ones.
fn resolve_token<'a, M>(
    analysis: &'a Analysis,
    tok: &TokenInfo,
    member: impl FnOnce() -> Option<M>,
) -> Option<Named<'a, M>> {
    if analysis.words.contains(&(tok.line, tok.col)) {
        return None;
    }
    if let Some(a) = analysis.members.args.get(&(tok.line, tok.col)) {
        let here = |b: &&LocalBinding| a.site == Some((None, (b.line, b.col)));
        let local = analysis.locals.iter().find(here);
        return Some(local.map_or(Named::Argument(a), Named::Local));
    }
    if !is_member_position(analysis, tok) {
        // `n` in `Line { n: n }` labels the field, whatever local has the name.
        let at = (tok.line, tok.col);
        let label = analysis.members.fields.contains_key(&at);
        if let Some(b) = local_at(analysis, tok).filter(|b| !label || (b.line, b.col) == at) {
            return Some(Named::Local(b));
        }
        if let Some(d) = declared_here(analysis, tok) {
            return Some(d);
        }
    }
    if let Some(recv) = receiver_before_dot(analysis, tok.line, tok.col) {
        let ns = (analysis.namespaces.iter().chain(&analysis.homes)).find(|n| n.name == recv.text);
        if let (None, Some(ns)) = (local_at(analysis, recv), ns) {
            if let Some(m) = ns.members.iter().find(|m| m.name == tok.text) {
                return Some(Named::NsMember(ns, m));
            }
        }
    }
    if is_member_position(analysis, tok) {
        return declared_member(analysis, tok).or_else(|| Some(Named::Member(member()?)));
    }
    if let Some(ns) = analysis.namespaces.iter().find(|n| n.name == tok.text) {
        return Some(Named::Namespace(ns));
    }
    let home = analysis.homes.iter().find(|h| h.name == tok.text);
    if let Some(decl) = home.and_then(|h| h.decl.as_ref()) {
        return Some(Named::Symbol(decl));
    }
    top_symbol(analysis, &tok.text).map(Named::Symbol)
}

/// The declaration whose name `tok` itself writes, the field `tok` labels in a
/// record literal or pattern, or what the import `tok as local` takes.
fn declared_here<'a, M>(analysis: &'a Analysis, tok: &TokenInfo) -> Option<Named<'a, M>> {
    if let Some(local) = analysis.aliased.get(&(tok.line, tok.col)) {
        return top_symbol(analysis, local).map(Named::Symbol);
    }
    let at = |s: &Option<Site>| {
        (s.as_ref()).is_some_and(|s| s.is_here() && (s.line, s.col) == (tok.line, tok.col))
    };
    let label = analysis.members.fields.get(&(tok.line, tok.col));
    let field = (analysis.record_fields.iter()).find(|f| match label {
        Some((of, name)) => f.of == *of && f.completion.label == *name,
        None => at(&f.site),
    });
    let method = || {
        (analysis.impl_members.iter().map(|(_, m)| m))
            .chain(&analysis.protocol_members)
            .find(|m| at(&m.site))
    };
    let symbol = || {
        (analysis.symbols.iter())
            .find(|s| s.file.is_none() && (s.line, s.col) == (tok.line, tok.col))
    };
    (field.map(Named::Field))
        .or_else(|| method().map(Named::Method))
        .or_else(|| symbol().map(Named::Symbol))
}

/// The member `tok` names on its receiver: a field of a declared record, a
/// function of the type's home, a method of an impl for the type, or one of a
/// protocol its bound names. `x::P.m` names the member of `P`.
fn declared_member<'a, M>(analysis: &'a Analysis, tok: &TokenInfo) -> Option<Named<'a, M>> {
    let named = |m: &&MethodDecl| m.completion.label == tok.text;
    if let Some(p) = protocol_qualifier(analysis, tok.line, tok.col) {
        let of = |m: &&MethodDecl| m.protocol == p.text;
        let mut members = analysis.protocol_members.iter().filter(named);
        return members.find(of).map(Named::Method);
    }
    let ty = resolve_receiver_type(analysis, tok.line, tok.col)?;
    member_of(analysis, &ty, tok)
        .or_else(|| member_of(analysis, analysis.bases.get(declared_name(&ty)?)?, tok))
}

/// The member `tok` names on a receiver of `ty` itself, no base of it.
fn member_of<'a, M>(analysis: &'a Analysis, ty: &Type, tok: &TokenInfo) -> Option<Named<'a, M>> {
    let named = |m: &&MethodDecl| m.completion.label == tok.text;
    let field = declared_name(ty).and_then(|n| {
        (analysis.record_fields.iter()).find(|f| f.of == n && f.completion.label == tok.text)
    });
    if let Some(f) = field {
        return Some(Named::Field(f));
    }
    let key = crate::types::home_key(ty);
    let home = analysis
        .homes
        .iter()
        .find(|h| Some(&*h.name) == key.as_deref());
    if let Some((h, m)) =
        home.and_then(|h| Some((h, h.members.iter().find(|m| m.name == tok.text)?)))
    {
        return Some(Named::NsMember(h, m));
    }
    let mut methods = bound_members(analysis, ty, tok.line).chain(impl_members_of(analysis, ty));
    methods.find(named).map(Named::Method)
}

/// The methods every impl for `ty` defines. A generic type's impl answers for
/// each of its instances.
fn impl_members_of<'a, 't>(
    analysis: &'a Analysis,
    ty: &'t Type,
) -> impl Iterator<Item = &'a MethodDecl> + use<'a, 't> {
    let key = crate::types::type_key(ty);
    (analysis.impl_members.iter())
        .filter(move |(t, _)| t == ty || key.is_some() && crate::types::type_key(t) == key)
        .map(|(_, m)| m)
}

/// The methods the bounds of the type parameter `ty` name, in the function
/// that holds `line` (`x: T` in `fn f<T: Show>` has `Show`'s), and `P`'s for an
/// `any P`.
fn bound_members<'a, 't>(
    analysis: &'a Analysis,
    ty: &'t Type,
    line: usize,
) -> impl Iterator<Item = &'a MethodDecl> + use<'a, 't> {
    // `Named` is matched with `Param` because the two render alike.
    let param = match ty {
        Type::Named(n) | Type::Param(n) | Type::App(Head::Param(n), _) => Some(n),
        _ => None,
    };
    let any = param.and_then(|n| crate::any::protocol(n));
    let in_fn = enclosing_fn_line(analysis, line);
    let bounds: Vec<&String> = (analysis.type_param_bounds.iter())
        .filter(|(at, tp, _)| Some(*at) == in_fn && param.is_some_and(|p| tp == p))
        .flat_map(|(.., bounds)| bounds)
        .collect();
    (analysis.protocol_members.iter())
        .filter(move |m| any == Some(m.protocol.as_str()) || bounds.contains(&&m.protocol))
}

/// The top-level symbol named `name`. One of the open document (`file: None`)
/// shadows an imported one; among candidates the latest declaration wins. A
/// prelude type ([`prelude_symbols`]) answers last.
fn top_symbol<'a>(analysis: &'a Analysis, name: &str) -> Option<&'a Symbol> {
    (analysis.symbols.iter())
        .filter(|s| s.name == name)
        .max_by_key(|s| (s.file.is_none(), s.line))
        .or_else(|| prelude_symbols().iter().find(|s| s.name == name))
}

/// Resolves a 1-based `(line, col)` cursor to the declaration it names, in
/// [`resolve_token`]'s order. Its member is the `.`-completion entry of that
/// name on a typed receiver, so hover and completion agree. Then come
/// builtins, which hover with `definition: false` because they have no source.
pub fn resolve(analysis: &Analysis, line: usize, col: usize) -> Option<Resolution> {
    // The identifier token covering the cursor (`col` in `[col, end_col)`).
    let tok = analysis
        .tokens
        .iter()
        .find(|t| t.line == line && col >= t.col && col < t.end_col)?;
    let member = || {
        (member_completions(analysis, tok.line, tok.col).into_iter()).find(|c| c.label == tok.text)
    };
    let at = |s: &Symbol, h: Hover| Resolution {
        name: s.name.clone(),
        kind: s.kind,
        target_line: s.line,
        target_col: s.col,
        target_end_col: s.end_col,
        target_file: s.file.clone(),
        hover: h.text,
        signature: h.signature,
        doc: h.doc,
        definition: true,
        generated: None,
        builtin: None,
    };
    let nowhere = |name: &str, kind, h: Hover| Resolution {
        name: name.to_string(),
        kind,
        target_line: 0,
        target_col: 0,
        target_end_col: 0,
        target_file: None,
        hover: h.text,
        signature: h.signature,
        doc: h.doc,
        definition: false,
        generated: None,
        builtin: None,
    };
    let row = |row: Option<usize>, r: Resolution| Resolution {
        definition: row.is_some(),
        builtin: row,
        ..r
    };
    let placed = |site: &Option<Site>, c: &Completion| {
        let r = nowhere(&c.label, c.kind, member_hover(c));
        match site {
            Some(s) => Resolution {
                target_line: s.line,
                target_col: s.col,
                target_end_col: s.end_col,
                target_file: s.file.clone(),
                generated: s.generated.clone(),
                definition: true,
                ..r
            },
            None => r,
        }
    };
    match resolve_token(analysis, tok, member) {
        Some(Named::Local(b)) => Some(local_resolution(analysis, b)),
        Some(Named::NsMember(ns, m)) => {
            // A home's function names its type already: `fn Int64.parse(..)`.
            let home = analysis.homes.iter().any(|h| std::ptr::eq(h, ns));
            let via = (!home).then(|| format!("\u{2014} via namespace `{}`", ns.name));
            let hover = hover_of(&m.detail, &[doc_piece(&m.doc), via.as_deref()]);
            Some(Resolution {
                // With neither a file nor a generated module, it stands in this document.
                definition: true,
                // A member an origin map places in a file jumps there.
                generated: ns.generated.clone().filter(|_| m.file.is_none()),
                ..at(m, hover)
            })
        }
        Some(Named::Field(f)) => Some(placed(&f.site, &f.completion)),
        Some(Named::Method(m)) => Some(placed(&m.site, &m.completion)),
        Some(Named::Argument(a)) => {
            let detail = format!("{}: {}", a.name, type_to_string(&a.ty, &analysis.spellings));
            let r = nowhere(&a.name, SymbolKind::Param, hover_of(&detail, &[]));
            let Some((Some(file), (line, col))) = &a.site else {
                return Some(r);
            };
            // No file holds the text of a generated module.
            let generated = crate::loader::generated_importer(file).is_some();
            Some(Resolution {
                target_line: *line,
                target_col: *col,
                target_end_col: col + a.name.chars().count(),
                target_file: (!generated).then(|| file.to_string()),
                generated: generated.then(|| file.to_string()),
                definition: true,
                ..r
            })
        }
        Some(Named::Member(c)) => {
            let at = builtin_methods().find(|(m, _)| m.name == c.label && m.detail == c.detail);
            let hover = member_hover(&c);
            let r = nowhere(&c.label, c.kind, hover);
            Some(row(at.map(|(m, _)| m.row), r))
        }
        // The namespace binding itself, a compile-time name, not a value: its hover lists
        // each member's signature, and a generated one's definition is its module's first line.
        Some(Named::Namespace(ns)) => {
            let members: Vec<&str> = ns.members.iter().map(|m| m.detail.as_str()).collect();
            let doc = format!("namespace `{}` (a compile-time name, not a value)", ns.name);
            let signature = (!members.is_empty()).then(|| members.join("\n"));
            let hover = Hover {
                text: signature
                    .iter()
                    .chain([&doc])
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                signature,
                doc,
            };
            Some(Resolution {
                target_line: 1,
                definition: ns.generated.is_some(),
                generated: ns.generated.clone(),
                ..nowhere(&ns.name, SymbolKind::Type, hover)
            })
        }
        Some(Named::Symbol(s)) => {
            let any = any_at(analysis, tok).map(|p| about_any(analysis, &p));
            let waits = (s.kind == SymbolKind::Function && analysis.waits.contains(&s.name))
                .then_some("waits: each call of it is marked `await`");
            let tail = [doc_piece(&s.doc), waits, any.as_deref()];
            Some(at(s, hover_of(&s.detail, &tail)))
        }
        None if tok.text == "any" && any_at(analysis, tok).is_some() => {
            let p = any_at(analysis, tok)?;
            let name = crate::any::name(analysis.spellings.written(&p));
            let about = doc_links(&about_any(analysis, &p), |_| None);
            let hover = Hover {
                text: about.clone(),
                signature: None,
                doc: about,
            };
            Some(nowhere(&name, SymbolKind::Type, hover))
        }
        // A built-in method or function name (`push`, `info`, `len`), then a
        // built-in function by its contract (`print`), then the ambient
        // `Result` and `Option` and their constructors, imported or not.
        None => match builtin_method(&tok.text) {
            Some(b) => Some(row(
                Some(b.row),
                nowhere(
                    b.name,
                    SymbolKind::Method,
                    hover_of(&b.detail, &[Some(&b.doc)]),
                ),
            )),
            None => match crate::prelude::row_of(&tok.text) {
                Some(at) => {
                    let b = &crate::prelude::builtins()[at];
                    let hover = hover_of(&row_declaration(b, &analysis.spellings), &[]);
                    Some(row(
                        Some(at),
                        nowhere(&tok.text, SymbolKind::Function, hover),
                    ))
                }
                None => match crate::prelude::intrinsics()
                    .iter()
                    .find(|f| f.name == tok.text)
                {
                    Some(f) => {
                        let detail = function_detail(f, &analysis.spellings);
                        let hover = hover_of(&detail, &[doc_piece(&f.doc)]);
                        Some(nowhere(&tok.text, SymbolKind::Function, hover))
                    }
                    None => sum_symbol(&tok.text, &analysis.spellings)
                        .or_else(|| word_type(&tok.text))
                        .map(|(detail, doc)| {
                            let hover = hover_of(&detail, &[doc_piece(&doc)]);
                            nowhere(&tok.text, SymbolKind::Type, hover)
                        }),
                },
            },
        },
    }
}

/// The hover of a member.
fn member_hover(c: &Completion) -> Hover {
    hover_of(&c.detail, &[doc_piece(&c.doc)])
}

/// The declaration a receiver of type `ty` takes its fields from, an instance's
/// included (`SyntaxError<Row>`); `None` for a type no declaration names.
fn declared_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) | Type::App(Head::Decl(n), _) => Some(n),
        _ => None,
    }
}

/// The read-only document of the builtin rows, [`crate::prelude::builtins`] in table order.
/// Each row is its hover as `///` lines, a line naming each Vyrn function it routes to,
/// and its [`row_declaration`].
pub struct PreludeDocument {
    pub text: String,
    /// Each row's name in its declaration, as `(line, col, end_col)`, 1-based, by row index.
    pub rows: Vec<(usize, usize, usize)>,
}

/// Writes the [`PreludeDocument`]. A route names its function's file under `std_root`,
/// read through `resolver`, and `link` spells that file and 1-based line as the
/// editor's link. A route whose function no file declares is named without a link.
pub fn prelude_document(
    std_root: Option<&str>,
    resolver: &dyn crate::loader::ModuleResolver,
    link: &dyn Fn(&str, usize) -> Option<String>,
) -> PreludeDocument {
    let sp = Spellings::default();
    let mut lines =
        vec!["// The builtins: a declaration per row of the compiler's table.".to_string()];
    let mut rows = Vec::new();
    for b in crate::prelude::builtins() {
        lines.push(String::new());
        lines.extend(row_says(b).map(|(_, doc)| format!("/// {doc}")));
        if let Some(route) = b.gen_route {
            let at = route_site(route, std_root, resolver).and_then(|(f, l)| link(&f, l));
            let at = at.map(|l| format!(" at {l}")).unwrap_or_default();
            lines.push(format!("/// A generator runs `{route}`{at}"));
        }
        let decl = row_declaration(b, &sp);
        let col = decl
            .find(b.name)
            .map_or(0, |c| decl[..c].chars().count() + 1);
        let end = if col == 0 {
            0
        } else {
            col + b.name.chars().count()
        };
        rows.push((lines.len() + 1, col, end));
        lines.push(decl);
    }
    lines.push(String::new());
    PreludeDocument {
        text: lines.join("\n"),
        rows,
    }
}

/// The file under `std_root` and the 1-based line of the function a route such as
/// `runtime$readLineV` names: the runtime module ([`crate::loader::RT_MODULES`]) whose
/// prefix it carries, and the function its rest names.
fn route_site(
    route: &str,
    std_root: Option<&str>,
    resolver: &dyn crate::loader::ModuleResolver,
) -> Option<(String, usize)> {
    let (prefix, name) = route.split_at(route.find('$')? + 1);
    let rt = (crate::loader::RT_MODULES.iter()).find(|rt| rt.prefix == prefix)?;
    let file = format!("{}/{}.vyrn", std_root?, rt.spec.strip_prefix("std/")?);
    let line = (declared(&file, resolver, None)?.program.functions.iter())
        .find(|f| f.name == name)?
        .line;
    Some((file, line))
}

/// A builtin row's declaration: its contract, else the operand and result types it is
/// typed at, else its bare name.
fn row_declaration(b: &crate::prelude::Builtin, sp: &Spellings) -> String {
    match (&b.sig, &b.typed) {
        (Some(f), _) => function_detail(f, sp),
        (None, Some(t)) => {
            let params: Vec<String> = t.params.iter().map(|p| type_to_string(p, sp)).collect();
            let ret = type_to_string(&t.ret, sp);
            format!("fn {}({}) -> {ret}", b.name, params.join(", "))
        }
        (None, None) => format!("fn {}", b.name),
    }
}

/// What the editor says of the row `b`: its signature and its doc.
fn row_says(b: &crate::prelude::Builtin) -> Option<(String, &'static str)> {
    let sp = Spellings::default();
    Some(match b.says? {
        crate::prelude::Says::Words(doc) => (row_declaration(b, &sp), doc),
        crate::prelude::Says::Member(role, i) => {
            let m = role.declares(i);
            (method_sig_detail(m, &sp), m.doc.as_deref().unwrap_or(""))
        }
    })
}

/// The declaration of an ambient sum ([`crate::sums`]) or of one of its cases
/// named `name`: its detail and its doc.
///
/// A type of the machine that states its parameters answers with its declaration.
fn sum_symbol(name: &str, sp: &Spellings) -> Option<(String, Option<String>)> {
    if let Some(d) = crate::prelude::stated_text(name) {
        return Some((format!("type {d}"), None));
    }
    let all = crate::sums::homing(name)?.declared();
    let decl = all.iter().find(|d| d.name == name)?;
    Some((type_decl_detail(decl, all, sp), decl.doc.clone()))
}

/// A type the grammar spells and no module declares, its detail and its doc:
/// `Bool`, `Unit` and the integers of 8 and 16 bits, each with its range.
fn word_type(name: &str) -> Option<(String, Option<String>)> {
    let range = |bits: u8, signed: bool| {
        let (low, high) = match signed {
            true => (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1),
            false => (0, (1i64 << bits) - 1),
        };
        let doc = format!("A whole number from {low} to {high}.");
        (Type::IntN { bits, signed }, doc)
    };
    let words = [
        (Type::Bool, "`true` or `false`.".to_string()),
        (
            Type::Unit,
            "The result of a function that returns no value.".to_string(),
        ),
        range(8, true),
        range(8, false),
        range(16, true),
        range(16, false),
    ];
    let (_, doc) = words.into_iter().find(|(t, _)| t.to_string() == name)?;
    Some((format!("type {name}"), Some(doc)))
}

/// The function whose line range contains `cursor_line`, if any. The range is
/// `[fn_line, next_decl_line)`, so a cursor in a later type or protocol decl is
/// not attributed to the preceding function.
fn enclosing_fn_line(analysis: &Analysis, cursor_line: usize) -> Option<usize> {
    // The segment the cursor falls in: the greatest decl line at or before it.
    let seg_start = analysis
        .decl_lines
        .iter()
        .rev()
        .find(|&&l| l <= cursor_line)
        .copied()?;
    // The segment is a function exactly when its decl line is a function line.
    analysis
        .fn_lines
        .iter()
        .any(|&l| l == seg_start)
        .then_some(seg_start)
}

/// Whether the 1-based `(line, col)` cursor sits at module scope in `source`,
/// outside every brace-delimited body.
///
/// Contract members `head` and `data` complete only where a declaration can go.
/// The answer is the brace depth of the tokens before the cursor:
/// one lex, no parse, so it works per keystroke on a buffer that does not parse.
pub fn at_module_scope(source: &str, line: usize, col: usize) -> bool {
    let Ok(tokens) = lexer::lex(source) else {
        // A buffer that does not lex has no reliable structure; offer nothing extra.
        return false;
    };
    let mut depth: i64 = 0;
    for t in &tokens {
        if (t.line, t.col) >= (line, col) {
            break;
        }
        match t.tok {
            Tok::LBrace => depth += 1,
            Tok::RBrace => depth -= 1,
            _ => {}
        }
    }
    depth <= 0
}

/// All top-level symbols as completion items. The client filters by the prefix
/// typed; there is no scope-aware filtering.
pub fn completions(analysis: &Analysis) -> Vec<Completion> {
    let mut out: Vec<Completion> = analysis
        .symbols
        .iter()
        .map(|s| Completion {
            label: s.name.clone(),
            kind: s.kind,
            detail: s.detail.clone(),
            doc: s.doc.clone(),
        })
        .collect();
    // The ambient sums and their cases are always in scope.
    for sum in crate::sums::all() {
        let decls = sum.declared();
        out.extend(decls.iter().map(|d| Completion {
            label: d.name.clone(),
            kind: SymbolKind::Type,
            detail: type_decl_detail(d, decls, &analysis.spellings),
            doc: d.doc.clone(),
        }));
    }
    // A builtin a call names bare (`toJson`, `appPath`), by the contract hover
    // shows.
    for b in crate::prelude::builtins() {
        if let (Some(f), false) = (&b.sig, b.name.starts_with('@')) {
            out.push(Completion {
                label: b.name.to_string(),
                kind: SymbolKind::Function,
                detail: function_detail(f, &analysis.spellings),
                doc: None,
            });
        }
    }
    out
}

/// [`completions`] plus the locals in scope on 1-based `line`: each
/// parameter, `let` and loop variable of the enclosing function declared at or
/// before it, the latest of each name. Blind to where a block ends, as
/// [`local_at`] is.
pub fn scope_completions(analysis: &Analysis, line: usize) -> Vec<Completion> {
    let mut out = completions(analysis);
    let Some(fn_line) = enclosing_fn_line(analysis, line) else {
        return out;
    };
    let mut seen = crate::hash::QuickSet::default();
    for b in analysis.locals.iter().rev() {
        if b.fn_line == fn_line && b.line <= line && seen.insert(b.name.as_str()) {
            out.push(Completion {
                label: b.name.clone(),
                kind: match b.kind {
                    LocalKind::Param => SymbolKind::Param,
                    LocalKind::Let { .. } | LocalKind::ForVar => SymbolKind::Local,
                },
                detail: local_detail(b, &analysis.spellings),
                doc: None,
            });
        }
    }
    out
}

/// Whether the 1-based `(line, col)` cursor of `source` follows a `.` or a `::`
/// and an optional partial name: the line scan that routes completion to
/// [`member_completions`]. The receiver must be on the same line.
pub fn member_context(source: &str, line: usize, col: usize) -> bool {
    let Some(line_text) = source.lines().nth(line.saturating_sub(1)) else {
        return false;
    };
    // `col` counts chars, so walk chars, not bytes.
    let chars: Vec<char> = line_text.chars().collect();
    let mut i = col.saturating_sub(2);
    // Skip the partial member name; identifiers are Unicode, as in the lexer.
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
        if i == 0 {
            return false;
        }
        i -= 1;
    }
    while i < chars.len() && chars[i] == ' ' {
        if i == 0 {
            return false;
        }
        i -= 1;
    }
    i < chars.len() && (chars[i] == '.' || (chars[i] == ':' && i > 0 && chars[i - 1] == ':'))
}

/// A record literal with the cursor at the start of one of its fields.
pub struct OpenRecord {
    name: String,
    /// The fields it gives elsewhere.
    given: std::collections::HashSet<String>,
    /// The source without the field that is being typed. A half of one does not parse, and a
    /// program that does not parse links no module, so its types are unknown.
    pub without: String,
}

/// The record literal around the 1-based `(line, col)` cursor of `source`, where the cursor
/// stands at the start of a field. `None` anywhere else.
pub fn open_record(source: &str, line: usize, col: usize) -> Option<OpenRecord> {
    let tokens = crate::lexer::lex(source).ok()?;
    let mut before = tokens.partition_point(|t| (t.line, t.col) < (line, col));
    // The part of a name that is typed already.
    if before > 0 && matches!(tokens[before - 1].tok, Tok::Ident(_)) {
        before -= usize::from(tokens[before - 1].end >= (line, col));
    }
    let starts = |t: &Tok| matches!(t, Tok::LBrace | Tok::Comma);
    if before == 0 || !starts(&tokens[before - 1].tok) {
        return None;
    }
    // The bracket the cursor stands in.
    let mut depth = 0;
    let open = (0..before).rev().find(|&i| match tokens[i].tok {
        Tok::RBrace | Tok::RBracket | Tok::RParen => {
            depth += 1;
            false
        }
        Tok::LBrace | Tok::LBracket | Tok::LParen if depth == 0 => true,
        Tok::LBrace | Tok::LBracket | Tok::LParen => {
            depth -= 1;
            false
        }
        _ => false,
    })?;
    let Tok::Ident(name) = &tokens[open.checked_sub(1)?].tok else {
        return None;
    };
    // `-> Point {` opens a body, as `impl Show for Point {` does.
    let led = open.checked_sub(2).map(|i| &tokens[i].tok);
    if tokens[open].tok != Tok::LBrace || matches!(led, Some(Tok::Arrow | Tok::For)) {
        return None;
    }
    let mut given = std::collections::HashSet::new();
    for (i, t) in tokens.iter().enumerate().skip(open + 1) {
        match &t.tok {
            Tok::LBrace | Tok::LBracket | Tok::LParen => depth += 1,
            Tok::RBrace | Tok::RBracket | Tok::RParen if depth == 0 => break,
            Tok::RBrace | Tok::RBracket | Tok::RParen => depth -= 1,
            Tok::Ident(n) if depth == 0 && starts(&tokens[i - 1].tok) && i != before => {
                given.insert(n.to_string());
            }
            _ => {}
        }
    }
    let mut without: Vec<String> = source.split('\n').map(str::to_string).collect();
    let comma = usize::from(
        tokens[before + 1..]
            .first()
            .is_some_and(|t| t.tok == Tok::Comma),
    );
    for t in tokens[before..]
        .iter()
        .take(1 + comma)
        .filter(|_| matches!(tokens[before].tok, Tok::Ident(_)))
    {
        let of = &mut without[t.line - 1];
        *of = (of.chars().enumerate())
            .map(|(i, c)| {
                if (t.col..t.end.1).contains(&(i + 1)) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
    }
    Some(OpenRecord {
        name: name.to_string(),
        given,
        without: without.join("\n"),
    })
}

/// The fields that `record` can still give.
pub fn record_completions(analysis: &Analysis, record: &OpenRecord) -> Vec<Completion> {
    let written = |f: &RecordField| {
        let decl = analysis.spellings.decls.get(&f.of);
        decl.map_or(&f.of, |d| &d.0) == &record.name
    };
    (analysis.record_fields.iter())
        .filter(|f| written(f) && !record.given.contains(&f.completion.label))
        .map(|f| f.completion.clone())
        .collect()
}

/// Whether the 1-based `(line, col)` cursor of `source` stands in string text on
/// its line: inside a `"`, outside any `\{..}` hole of it. A per-line scan to
/// route completion; the completion functions re-lex.
pub fn string_context(source: &str, line: usize, col: usize) -> bool {
    let Some(line_text) = source.lines().nth(line.saturating_sub(1)) else {
        return false;
    };
    let mut in_str = false;
    let mut escaped = false;
    // The brace depth each open hole started at, innermost last.
    let mut holes: Vec<usize> = Vec::new();
    let mut depth = 0;
    for ch in line_text.chars().take(col.saturating_sub(1)) {
        if in_str {
            if escaped {
                escaped = false;
                if ch == '{' {
                    holes.push(depth);
                    in_str = false;
                }
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' if holes.last() == Some(&depth) => {
                holes.pop();
                in_str = true;
            }
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    in_str
}

/// Completions for a `.foo` member access at a cursor on or after a `.`.
///
/// The receiver is the identifier before the dot. A namespace offers its
/// exports. A typed local offers the builtin methods of its type, the `length`
/// or `byteLength` field, a record's fields, the methods of every matching
/// `impl P for T`, and for a bounded generic receiver each bound protocol's
/// methods, as the checker dispatches. After `x::` it offers the protocols
/// `x`'s type implements or is bounded by, and after `x::P.` the methods `P`
/// declares. Empty when the receiver cannot be typed: not a simple
/// identifier, not in the local index, or of unknown type.
pub fn member_completions(analysis: &Analysis, line: usize, col: usize) -> Vec<Completion> {
    if let Some(recv) = protocol_link(analysis, line, col) {
        return receiver_protocols(analysis, recv, line);
    }
    if let Some(p) = protocol_qualifier(analysis, line, col) {
        return (analysis.protocol_members.iter())
            .filter(|m| m.protocol == p.text)
            .map(|m| m.completion.clone())
            .collect();
    }
    // A receiver naming an unshadowed namespace offers that module's exports.
    if let Some(recv) = receiver_before_dot(analysis, line, col) {
        if local_at(analysis, recv).is_none() {
            let recv = &recv.text;
            if let Some(nsi) = analysis.namespaces.iter().find(|n| &n.name == recv) {
                return nsi
                    .members
                    .iter()
                    .map(|s| Completion {
                        label: s.name.clone(),
                        kind: s.kind,
                        detail: format!("{}\n\n\u{2014} via namespace `{}`", s.detail, recv),
                        doc: s.doc.clone(),
                    })
                    .collect();
            }
            if let Some(home) = analysis.homes.iter().find(|n| &n.name == recv) {
                return home.members.iter().map(home_completion).collect();
            }
        }
    }
    // A receiver that cannot be typed has nothing to suggest.
    let ty = match resolve_receiver_type(analysis, line, col) {
        Some(t) => t,
        None => return Vec::new(),
    };
    let mut out = members_of(analysis, &ty, line);
    // A type without a member of its own answers with its base's.
    if let Some(base) = declared_name(&ty).and_then(|n| analysis.bases.get(n)) {
        let own: crate::hash::QuickSet<String> = out.iter().map(|c| c.label.clone()).collect();
        let of_base = members_of(analysis, base, line).into_iter();
        out.extend(of_base.filter(|c| !own.contains(&c.label)));
    }
    out
}

/// The members of a value of `ty` itself, no base of it.
fn members_of(analysis: &Analysis, ty: &Type, line: usize) -> Vec<Completion> {
    let mut out: Vec<Completion> = builtin_methods_for(ty)
        .iter()
        .map(|b| Completion {
            label: b.name.to_string(),
            kind: SymbolKind::Method,
            detail: b.detail.to_string(),
            doc: Some(b.doc.to_string()),
        })
        .collect();
    // The lengths, which a field reads.
    use crate::prelude::Role;
    let map = matches!(ty, Type::App(Head::Intrinsic(Intrinsic::Map), _));
    let lengths = [
        (ty.is_seq() || map, Role::Length, 0),
        // `String` has no `.length`; `.charCount()` counts scalars.
        (ty.is_string(), Role::Bytes, 1),
    ];
    for (_, role, i) in lengths.into_iter().filter(|l| l.0) {
        let m = role.declares(i);
        out.push(Completion {
            label: m.name.clone(),
            kind: SymbolKind::Field,
            detail: format!(
                "{}: {}",
                m.name,
                type_to_string(&m.ret, &analysis.spellings)
            ),
            doc: m.doc.clone(),
        });
    }
    // A named record receiver offers its declaration's fields; an inline
    // structural receiver offers its own.
    match ty {
        Type::Record(fields) => {
            for f in fields {
                out.push(Completion {
                    label: f.name.clone(),
                    kind: SymbolKind::Field,
                    detail: format!("{}: {}", f.name, type_to_string(&f.ty, &analysis.spellings)),
                    doc: None,
                });
            }
        }
        _ => {
            let n = declared_name(ty);
            let fields = analysis
                .record_fields
                .iter()
                .filter(|f| Some(f.of.as_str()) == n);
            out.extend(fields.map(|f| f.completion.clone()));
        }
    }
    // The functions of the home of the receiver's type, which `x.f()` reaches.
    if let Some(key) = crate::types::home_key(ty) {
        let home = analysis.homes.iter().find(|h| h.name == key);
        out.extend(
            home.into_iter()
                .flat_map(|h| h.members.iter().map(home_completion)),
        );
    }
    let methods = impl_members_of(analysis, ty).chain(bound_members(analysis, ty, line));
    // An `any P` has `P`'s members, and an impl of `P` that repeats them.
    let mut seen = crate::hash::QuickSet::default();
    out.extend(
        methods
            .filter(|m| seen.insert((&m.protocol, &m.completion.label)))
            .map(|m| m.completion.clone()),
    );
    out
}

/// The completion of a home's function.
fn home_completion(s: &Symbol) -> Completion {
    Completion {
        label: s.name.clone(),
        kind: s.kind,
        detail: s.detail.clone(),
        doc: s.doc.clone(),
    }
}

/// Completions for the content of a string literal whose expected type is a
/// finite validated string type: `t("` offers every key. Empty when
/// the cursor is not in such a string, or the type is past the cap or infinite.
///
/// The expected type comes from the token stream: a direct argument of a call
/// to a known top-level function, by comma position, or the initializer of an
/// annotated `let name: T = "..."`.
pub fn string_literal_completions(
    analysis: &Analysis,
    source: &str,
    line: usize,
    col: usize,
) -> Vec<Completion> {
    let Some(ty_name) = expected_string_type(analysis, source, line, col) else {
        return Vec::new();
    };
    let Some((_, domain)) = analysis
        .finite_string_types
        .iter()
        .find(|(n, _)| n == &ty_name)
    else {
        return Vec::new();
    };
    domain
        .iter()
        .map(|k| Completion {
            label: k.clone(),
            kind: SymbolKind::Key,
            detail: format!("{ty_name} \u{2014} a key of this finite string type"),
            doc: None,
        })
        .collect()
}

/// Completions for a string argument of [`Analysis::class_call`] whose
/// expected type is a sequence string type such as `UtilityClasses`: the theme's whole
/// token alphabet. The caller filters by the token under the cursor. `None`
/// when the string is not such an argument; the caller then tries
/// [`string_literal_completions`].
pub fn class_completions(
    analysis: &Analysis,
    source: &str,
    line: usize,
    col: usize,
) -> Option<Vec<Completion>> {
    // Gate on the class call, not on the parameter's declared type: a linked
    // module lowers the `UtilityClasses` alias to its `String` base.
    if !class_call_arg(analysis, source, line, col) {
        return None;
    }
    let (ty_name, alphabet) = sequence_type_at(analysis, source, line, col)?;
    Some(
        alphabet
            .iter()
            .map(|c| Completion {
                label: c.clone(),
                kind: SymbolKind::Key,
                detail: format!("{ty_name} \u{2014} theme utility/safelist class"),
                doc: None,
            })
            .collect(),
    )
}

/// The class word under the cursor, `""` before one is typed, when the cursor
/// is in a string literal [`class_call_arg`] accepts; `None` anywhere else.
pub fn class_site(analysis: &Analysis, source: &str, line: usize, col: usize) -> Option<String> {
    class_call_arg(analysis, source, line, col)
        .then(|| class_token_at(source, line, col).unwrap_or_default())
}

/// Whether the string literal under the cursor lies in the arguments of a call
/// of [`Analysis::class_call`] or of the `Cls` attribute, bare or as the last
/// segment of `ns.<call>`, at any depth: a `.vyx` `:class` expression such as
/// `pick(on, "p-2")` reaches the call as its argument.
fn class_call_arg(analysis: &Analysis, source: &str, line: usize, col: usize) -> bool {
    let Ok(toks) = lexer::lex(source) else {
        return false;
    };
    let Some(str_idx) = toks.iter().position(|t| {
        if t.line != line {
            return false;
        }
        if let Tok::Str(s) = &t.tok {
            let start = t.col;
            let end = t.col + s.chars().count() + 2;
            col >= start && col <= end
        } else {
            false
        }
    }) else {
        return false;
    };
    let mut depth = 0i32;
    let mut i = str_idx;
    while i > 0 {
        i -= 1;
        match &toks[i].tok {
            Tok::RParen => depth += 1,
            Tok::LParen if depth == 0 => {
                if i >= 1
                    && matches!(&toks[i - 1].tok, Tok::Ident(c) if *c == analysis.class_call || c == "Cls")
                {
                    return true;
                }
            }
            Tok::LParen => depth -= 1,
            _ => {}
        }
    }
    false
}

/// The sequence string type at the cursor's class call argument: the one named
/// by the call's declared parameter type when that resolves, so two themes do
/// not blur, else the first enumerated theme. A linked module lowers `UtilityClasses` to
/// `String`, so the fallback is often the only answer.
fn sequence_type_at(
    analysis: &Analysis,
    source: &str,
    line: usize,
    col: usize,
) -> Option<(String, Vec<String>)> {
    let declared = expected_string_type(analysis, source, line, col);
    analysis
        .sequence_string_types
        .iter()
        .find(|(n, _)| Some(n) == declared.as_ref())
        .or_else(|| analysis.sequence_string_types.first())
        .cloned()
}

/// Hover for the class token under the cursor in a class call's string: the
/// CSS rule [`Analysis::class_css`] holds for a utility, or "safelisted" for a
/// safelist entry, whose rules the host adds from the app's sheets. `None` when
/// the cursor is not on a class token of a linked theme.
pub fn class_token_hover(
    analysis: &Analysis,
    source: &str,
    line: usize,
    col: usize,
) -> Option<String> {
    if !class_call_arg(analysis, source, line, col) {
        return None;
    }
    let (ty_name, alphabet) = sequence_type_at(analysis, source, line, col)?;
    let token = class_token_at(source, line, col)?;
    if !alphabet.iter().any(|c| c == &token) {
        return None;
    }
    Some(match css_rule_for(&analysis.class_css, &token) {
        Some(rule) => {
            format!("**`{token}`** \u{2014} `{ty_name}` utility class\n\n```css\n{rule}\n```")
        }
        None => format!("**`{token}`** \u{2014} safelisted (app-styled)"),
    })
}

/// The whitespace-delimited token containing the 1-based cursor `col` on `line`:
/// the class word the user is typing.
fn class_token_at(source: &str, line: usize, col: usize) -> Option<String> {
    let line_text = source.lines().nth(line.saturating_sub(1))?;
    let chars: Vec<char> = line_text.chars().collect();
    // 0-based index of the char the cursor sits just after.
    let mut start = col.saturating_sub(1);
    if start > chars.len() {
        start = chars.len();
    }
    let is_word = |c: char| !c.is_whitespace() && c != '"' && c != '\'';
    // Walk left to the token start.
    let mut lo = start;
    while lo > 0 && is_word(chars[lo - 1]) {
        lo -= 1;
    }
    // Walk right to the token end.
    let mut hi = start;
    while hi < chars.len() && is_word(chars[hi]) {
        hi += 1;
    }
    if lo == hi {
        return None;
    }
    Some(chars[lo..hi].iter().collect())
}

/// The CSS rule `css()` emits for `class`, from the captured stylesheet, as the
/// whole `.<selector> {...}` text; `None` for a safelisted name.
fn css_rule_for(css: &str, class: &str) -> Option<String> {
    if css.is_empty() {
        return None;
    }
    let escaped: String = class
        .chars()
        .flat_map(|c| if c == ':' { vec!['\\', ':'] } else { vec![c] })
        .collect();
    // A variant rule escapes the selector's `:` (`.md\:hover\:bg-x :hover {...}`),
    // so match the escaped selector with its leading `.`.
    let selector = format!(".{escaped}");
    // Only where the next char does not extend the class: `.p-2` is not `.p-20`.
    let mut from = 0usize;
    while let Some(rel) = css[from..].find(&selector) {
        let at = from + rel;
        let after = css[at + selector.len()..].chars().next();
        if !matches!(after, Some(c) if c.is_ascii_alphanumeric() || c == '-') {
            let open = css[at..].find('{')?;
            let close = css[at + open..].find('}')?;
            return Some(css[at..at + open + close + 1].trim().to_string());
        }
        from = at + selector.len();
    }
    None
}

/// The string the zero-parameter function `name` of `program` returns, when its
/// body is a single `return "<literal>"`.
fn string_constant(program: &ast::Program, name: &str) -> Option<String> {
    let f = program
        .functions
        .iter()
        .find(|f| f.name == name && f.params.is_empty())?;
    for stmt in &f.body.written()?.stmts {
        if let Stmt::Return {
            value: Some(Expr::Str(s, _)),
            ..
        } = stmt
        {
            return Some(s.clone());
        }
    }
    None
}

/// The validated string type expected at the string literal under the cursor,
/// when it is a call argument or an annotated `let`. Re-lexes `source`, because
/// the cached index lacks the literal, `(`, `,`, `:` and `let` tokens.
fn expected_string_type(
    analysis: &Analysis,
    source: &str,
    line: usize,
    col: usize,
) -> Option<String> {
    let toks = lexer::lex(source).ok()?;
    // The string-literal token containing the cursor. Its span is the rendered
    // length plus two quotes, exact for unescaped ASCII keys.
    let str_idx = toks.iter().position(|t| {
        if t.line != line {
            return false;
        }
        if let Tok::Str(s) = &t.tok {
            let start = t.col;
            let end = t.col + s.chars().count() + 2; // + the two quotes
            col >= start && col <= end
        } else {
            false
        }
    })?;

    // Case A: `let name: T = "..."`, so the three tokens before the string are
    // `: T =`.
    if str_idx >= 3 && toks[str_idx - 1].tok == Tok::Eq && toks[str_idx - 3].tok == Tok::Colon {
        if let Tok::Ident(tn) = &toks[str_idx - 2].tok {
            return Some(tn.to_string());
        }
    }

    // Case B: a call argument. Scan left to the enclosing `(`, counting top-level
    // commas for the argument index; the callee is the identifier before `(`.
    let mut depth = 0i32;
    let mut arg_index = 0usize;
    let mut i = str_idx;
    while i > 0 {
        i -= 1;
        match &toks[i].tok {
            Tok::RParen => depth += 1,
            Tok::LParen => {
                if depth == 0 {
                    if i >= 1 {
                        if let Tok::Ident(callee) = &toks[i - 1].tok {
                            let params = analysis
                                .fn_param_types
                                .iter()
                                .find(|(n, _)| *callee == *n)
                                .map(|(_, p)| p)?;
                            if let Some(Type::Named(tn)) = params.get(arg_index) {
                                return Some(tn.to_string());
                            }
                        }
                    }
                    return None;
                }
                depth -= 1;
            }
            Tok::Comma if depth == 0 => arg_index += 1,
            _ => {}
        }
    }
    None
}

/// The identifier before the nearest dot at or before the cursor on `line`: the
/// receiver of a `.foo` access (namespaces use it too).
fn receiver_before_dot(analysis: &Analysis, line: usize, col: usize) -> Option<&TokenInfo> {
    let dot = analysis
        .tokens
        .iter()
        .filter(|t| t.line == line && t.text == "." && t.col <= col)
        .max_by_key(|t| t.col)?;
    if let Some(name) = dot.of {
        return analysis.tokens.get(name);
    }
    let recv = analysis
        .tokens
        .iter()
        .filter(|t| t.line == line && t.text != "." && t.end_col <= dot.col)
        .max_by_key(|t| t.end_col)?;
    Some(recv)
}

/// The token just before `t` on its line.
fn token_before<'a>(analysis: &'a Analysis, t: &TokenInfo) -> Option<&'a TokenInfo> {
    (analysis.tokens.iter())
        .filter(|u| u.line == t.line && u.end_col <= t.col)
        .max_by_key(|u| u.end_col)
}

/// The receiver of the `::` the cursor completes after: `x` in `x::|` or
/// `x::Pa|`.
fn protocol_link(analysis: &Analysis, line: usize, col: usize) -> Option<&TokenInfo> {
    let link = (analysis.tokens.iter())
        .filter(|t| t.line == line && (t.text == "." || t.text == "::") && t.col <= col)
        .max_by_key(|t| t.col)?;
    (link.text == "::").then(|| token_before(analysis, link))?
}

/// The protocol `P` of `x::P.` before the cursor's member name.
fn protocol_qualifier(analysis: &Analysis, line: usize, col: usize) -> Option<&TokenInfo> {
    let p = receiver_before_dot(analysis, line, col)?;
    (token_before(analysis, p)?.text == "::").then_some(p)
}

/// The protocols `recv`'s type implements, then those its bound names, each
/// once, in declaration order.
fn receiver_protocols(analysis: &Analysis, recv: &TokenInfo, line: usize) -> Vec<Completion> {
    let Some(ty) = local_at(analysis, recv).and_then(|b| b.ty.clone()) else {
        return Vec::new();
    };
    let mut names: Vec<&str> = (analysis.impl_members.iter())
        .filter(|(t, m)| *t == ty && m.protocol != ast::OWN)
        .map(|(_, m)| m.protocol.as_str())
        .collect();
    if let (Type::Named(n) | Type::Param(n) | Type::App(Head::Param(n), _), Some(fl)) =
        (&ty, enclosing_fn_line(analysis, line))
    {
        for (l, tp, bounds) in &analysis.type_param_bounds {
            if *l == fl && tp == n {
                names.extend(bounds.iter().map(String::as_str));
            }
        }
    }
    let mut seen = crate::hash::QuickSet::default();
    names.retain(|n| seen.insert(*n));
    (names.into_iter())
        .filter_map(|n| top_symbol(analysis, n).filter(|s| s.kind == SymbolKind::Type))
        .map(|s| Completion {
            label: s.name.clone(),
            kind: s.kind,
            detail: s.detail.clone(),
            doc: s.doc.clone(),
        })
        .collect()
}

/// The type of the receiver before the dot at the cursor: what the check read
/// the member on ([`Analysis::members`]), or, in a buffer it did not type,
/// what the receiver's local and its fields say.
fn resolve_receiver_type(analysis: &Analysis, line: usize, col: usize) -> Option<Type> {
    let at = |t: &&TokenInfo| t.line == line && (t.col..=t.end_col).contains(&col);
    let read = |t: &TokenInfo| analysis.members.on.get(&(t.line, t.col));
    if let Some(ty) = analysis.tokens.iter().filter(at).find_map(read) {
        return Some(ty.clone());
    }
    let recv = receiver_before_dot(analysis, line, col)?;
    if !is_member_position(analysis, recv) {
        return local_at(analysis, recv)?.ty.clone();
    }
    // A field receiver (`a.b` in `a.b.c`) takes its declared type; the
    // recursion ends because each receiver sits left of the one before.
    let outer = resolve_receiver_type(analysis, recv.line, recv.col)?;
    let n = declared_name(&outer)?;
    (analysis.record_fields.iter())
        .find(|f| f.of == n && f.completion.label == recv.text)
        .map(|f| f.ty.clone())
}

/// The local binding the identifier `tok` names. The check's record answers
/// ([`Analysis::names`]). A token it has no row for, in a buffer that does
/// not parse or a statement that did not type, takes the latest same-named
/// binding at or before its line in its function, blind to where a block ends.
fn local_at<'a>(analysis: &'a Analysis, tok: &TokenInfo) -> Option<&'a LocalBinding> {
    if let Some(named) = analysis.names.get(&(tok.line, tok.col)) {
        return named.map(|i| &analysis.locals[i]);
    }
    let fn_line = enclosing_fn_line(analysis, tok.line)?;
    (analysis.locals.iter())
        .filter(|b| b.fn_line == fn_line && b.name == tok.text && b.line <= tok.line)
        .max_by_key(|b| b.line)
}

/// Every top-level declaration line, sorted. It bounds a variant name search to
/// its `type` declaration and a function's range to the next declaration.
fn decl_lines(program: &ast::Program) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for f in &program.functions {
        v.push(f.line);
    }
    for t in &program.type_decls {
        v.push(t.line);
    }
    for t in &program.intrinsic_types {
        v.push(t.line);
    }
    for p in &program.protocols {
        v.push(p.line);
    }
    for i in &program.impls {
        v.push(i.line);
    }
    for g in &program.globals {
        v.push(g.line);
    }
    v.sort_unstable();
    v
}

/// The subset of [`decl_lines`] that hold locals: functions, impl methods and
/// refinements, whose predicate binds `value`. A protocol method has no body,
/// so it holds no locals.
fn fn_lines(program: &ast::Program) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for f in &program.functions {
        v.push(f.line);
    }
    for imp in &program.impls {
        for m in &imp.methods {
            v.push(m.line);
        }
    }
    v.extend(checker::refinements(program).map(|(line, _)| line));
    v.sort_unstable();
    v
}

/// The column range of the first identifier `name` on `line`; `(0, 0)` if none.
fn name_col_on_line(tok_info: &[TokenInfo], name: &str, line: usize) -> (usize, usize) {
    tok_info
        .iter()
        .find(|t| t.text == name && t.line == line)
        .map(|t| (t.col, t.end_col))
        .unwrap_or((0, 0))
}

/// The first word `name` on `line` of `tokens`, as `(line, col, end_col)`.
fn word_on_line(tokens: &[lexer::Token], name: &str, line: usize) -> Option<(usize, usize, usize)> {
    let from = tokens.partition_point(|t| t.line < line);
    (tokens[from..].iter())
        .take_while(|t| t.line == line)
        .find(|t| matches!(&t.tok, Tok::Ident(n) if n.as_str() == name))
        .map(|t| (t.line, t.col, t.end.1))
}

/// The name token of each field of the record the declaration on `line` writes, as
/// `(name, (line, col, end_col))`: a word followed by `:` one bracket deep inside the
/// first `{` after the declaration's `=`.
fn record_field_names(
    tokens: &[lexer::Token],
    line: usize,
) -> Vec<(String, (usize, usize, usize))> {
    let start = (tokens.iter())
        .position(|t| t.line >= line && t.tok == Tok::Eq)
        .and_then(|eq| Some(eq + tokens[eq..].iter().position(|t| t.tok == Tok::LBrace)?));
    let Some(start) = start else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        match t.tok {
            Tok::LBrace | Tok::LParen | Tok::LBracket => depth += 1,
            Tok::RBrace | Tok::RParen | Tok::RBracket => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        let word = match &t.tok {
            Tok::Ident(n) => Some(n.as_str()),
            other => other.keyword_text(),
        };
        let typed = tokens.get(i + 1).is_some_and(|n| n.tok == Tok::Colon);
        if let (Some(name), 1, true) = (word, depth, typed) {
            out.push((name.to_string(), (t.line, t.col, t.end.1)));
        }
    }
    out
}

/// What a [`Decl`] declares, so an index takes the kinds it shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Function,
    Global,
    ImplMethod,
    Protocol,
    Type,
    Test,
    Bench,
}

/// One declaration as a [`Symbol`] at column 0 with no `file`, and the
/// members an index takes with it: a protocol's methods.
struct Decl {
    of: Of,
    sym: Symbol,
    members: Vec<Symbol>,
}

/// The declarations of `program` that `keep` admits, given their kind, name
/// and `export`, in outline order: functions, module state, impl
/// methods, protocols, types, tests, benches. A parser-injected type (line 0)
/// and a synthetic refinement type (`User.age`) are not declarations. `keep`
/// runs before any detail is rendered, so an index pays only for what it shows.
fn decl_symbols(
    program: &ast::Program,
    sp: &Spellings,
    keep: impl Fn(Of, &str, bool) -> bool,
) -> Vec<Decl> {
    let sym = |name: &str, kind, line, detail, doc: Option<String>| Symbol {
        name: name.to_string(),
        kind,
        line,
        col: 0,
        end_col: 0,
        detail,
        doc,
        file: None,
        mutable: false,
    };
    let one = |of, sym| Decl {
        of,
        sym,
        members: Vec::new(),
    };
    let mut out = Vec::new();
    for f in &program.functions {
        if !f.is_short() && keep(Of::Function, &f.name, f.exported) {
            let detail = function_detail(f, sp);
            out.push(one(
                Of::Function,
                sym(
                    &f.name,
                    SymbolKind::Function,
                    f.line,
                    detail,
                    claim_doc(f, sp, f.doc.clone()),
                ),
            ));
        }
    }
    for m in program.impls.iter().flat_map(own_projections) {
        if keep(Of::Function, &m.name, false) {
            let detail = projection_detail(&m, sp);
            let sym = sym(&m.name, SymbolKind::Function, m.line, detail, m.doc.clone());
            out.push(one(Of::Function, sym));
        }
    }
    for g in &program.globals {
        if keep(Of::Global, &g.name, false) {
            let mut s = sym(
                &g.name,
                SymbolKind::Global,
                g.line,
                global_detail(g, sp),
                g.doc.clone(),
            );
            s.mutable = g.mutable;
            out.push(one(Of::Global, s));
        }
    }
    for imp in &program.impls {
        for m in imp
            .methods
            .iter()
            .filter(|m| keep(Of::ImplMethod, &m.name, false))
        {
            let doc = (m.doc.clone())
                .or_else(|| signature_doc(&program.protocols, &imp.protocol, &m.name));
            let detail = function_detail(m, sp);
            let doc = claim_doc(m, sp, doc);
            out.push(one(
                Of::ImplMethod,
                sym(&m.name, SymbolKind::Method, m.line, detail, doc),
            ));
        }
    }
    for p in &program.protocols {
        if keep(Of::Protocol, &p.name, p.exported) {
            let detail = protocol_detail(p, sp);
            let mut d = one(
                Of::Protocol,
                sym(&p.name, SymbolKind::Type, p.line, detail, p.doc.clone()),
            );
            d.members = (p.methods.iter())
                .map(|m| {
                    sym(
                        &m.name,
                        SymbolKind::Method,
                        m.line,
                        method_sig_detail(m, sp),
                        m.doc.clone(),
                    )
                })
                .collect();
            out.push(d);
        }
    }
    for t in &program.type_decls {
        if t.line == 0 || ast::is_synthetic(&t.name) || !keep(Of::Type, &t.name, t.exported) {
            continue;
        }
        let detail = type_decl_detail(t, &program.type_decls, sp);
        let d = one(
            Of::Type,
            sym(&t.name, SymbolKind::Type, t.line, detail, t.doc.clone()),
        );
        out.push(d);
    }
    for t in &program.intrinsic_types {
        if keep(Of::Type, &t.name, t.exported) {
            // That the compiler supplies it changes nothing for one who uses it.
            let detail = match crate::prelude::stated_text(&t.name) {
                Some(d) => format!("type {d}"),
                None => {
                    let say = signature_speech(sp, &[], &[&t.name]);
                    format!(
                        "type {}{}",
                        t.name,
                        binder(&t.type_params, &Default::default(), &say)
                    )
                }
            };
            let s = sym(&t.name, SymbolKind::Type, t.line, detail, t.doc.clone());
            out.push(one(Of::Type, s));
        }
    }
    for (of, word, blocks) in [
        (Of::Test, "test", &program.tests),
        (Of::Bench, "bench", &program.benches),
    ] {
        for b in blocks.iter().filter(|b| keep(of, &b.name, false)) {
            let detail = format!("{word} {:?}", b.name);
            out.push(one(
                of,
                sym(&b.name, SymbolKind::Method, b.line, detail, b.doc.clone()),
            ));
        }
    }
    out
}

/// The root's declarations, each at its name token ([`place`]).
fn index_symbols(program: &ast::Program, tok_info: &[TokenInfo], sp: &Spellings) -> Vec<Symbol> {
    let mut out = Vec::new();
    for mut d in decl_symbols(program, sp, |_, _, _| true) {
        place(&mut d, tok_info);
        out.push(d.sym);
        out.extend(d.members);
    }
    out
}

/// The prelude's types and their variants, each at its name in
/// [`crate::prelude::source`] with [`crate::prelude::FILE`] as its file, so
/// `Issue` hovers and jumps as an imported type does. They stay out of
/// [`Analysis::symbols`], so no outline or completion lists them; only
/// [`top_symbol`] reads them. Built once per process.
fn prelude_symbols() -> &'static [Symbol] {
    static SYMBOLS: std::sync::OnceLock<Vec<Symbol>> = std::sync::OnceLock::new();
    SYMBOLS.get_or_init(|| {
        let Ok(lexed) = lexer::lex(crate::prelude::source()) else {
            return Vec::new();
        };
        let mut tokens = Vec::new();
        token_infos(&lexed, (1, 1), &mut tokens);
        let program = parser::parse_imported(lexed, true).0;
        let sp = Spellings::default();
        let mut out = Vec::new();
        for mut d in decl_symbols(&program, &sp, |of, _, _| of == Of::Type) {
            place(&mut d, &tokens);
            let file = Some(crate::prelude::FILE.to_string());
            out.push(Symbol {
                file: file.clone(),
                ..d.sym
            });
            out.extend(d.members.into_iter().map(|m| Symbol {
                file: file.clone(),
                ..m
            }));
        }
        out
    })
}

/// Moves `d` and its members to their name tokens among `tokens`, the
/// identifiers of the module that declares them. A test or bench anchors at its
/// keyword, because its name is a string. Called before an alias renames
/// the symbol.
fn place(d: &mut Decl, tokens: &[TokenInfo]) {
    let s = &mut d.sym;
    let anchor = match d.of {
        Of::Test => "test",
        Of::Bench => "bench",
        Of::Function => ast::owner_of(&s.name).map_or(s.name.as_str(), |(_, f)| f),
        _ => &s.name,
    };
    (s.col, s.end_col) = name_col_on_line(tokens, anchor, s.line);
    for m in &mut d.members {
        (m.col, m.end_col) = name_col_on_line(tokens, &m.name, m.line);
    }
}

/// Indexes the declarations the root imports, each read from its declaring
/// module's own parse ([`declared`]), so what the link kept never shows. Only
/// names the root's imports bring into scope are indexed, with an imported
/// protocol's methods, each at its name token
/// in the module's text ([`place`]); `file` names the source module.
/// `graph` is the load's, which resolves each root import to its module.
fn index_imported_symbols(
    root: &ast::Program,
    graph: &crate::loader::ModuleGraph,
    linker: Option<Linker<'_>>,
    origins: &OriginIndex,
) -> Vec<Symbol> {
    let Some((root_path, _, resolver)) = linker else {
        return Vec::new();
    };
    let root_key = crate::loader::normalize(root_path);
    let Some((_, targets, _)) = graph.iter().find(|(k, _, _)| *k == root_key) else {
        return Vec::new();
    };
    // Each imported original name mapped to the local name the root uses (the
    // alias, or the original). A symbol is keyed by the local name, to line up
    // with the root's tokens, and an alias notes its original in hover.
    let mut out = Vec::new();
    let mut original_of: crate::hash::QuickMap<String, String> = crate::hash::QuickMap::default();
    for (imp, target) in root.imports.iter().zip(targets) {
        if imp.names.is_empty() {
            continue;
        }
        let gen = generated_text(graph, target);
        let Some(Declared { program, tokens }) = declared(target, resolver, gen) else {
            continue;
        };
        let own = graph.iter().find(|(k, _, _)| k == target);
        let sp = declared_spellings(
            (&root_key, root, targets),
            (target, &program, own.map_or(&[][..], |(_, t, _)| t)),
        );
        let local_of = |name: &str| imp.names.iter().find(|n| n.original == name);
        let keep = |of, name: &str, exported| {
            exported
                && matches!(of, Of::Function | Of::Protocol | Of::Type)
                && local_of(name).is_some()
        };
        for mut d in decl_symbols(&program, &sp, keep) {
            place(&mut d, &tokens);
            let mut s = d.sym;
            let local = local_of(&s.name).expect("`keep` admitted it").local();
            if local != s.name {
                s.detail = format!("{}\n\n\u{2014} alias of `{}`", s.detail, s.name);
            }
            original_of.insert(local.to_string(), s.name.clone());
            s.name = local.to_string();
            s.file = Some(target.clone());
            out.push(s);
            out.extend(d.members.into_iter().map(|m| Symbol {
                file: Some(target.clone()),
                ..m
            }));
        }
    }

    // A name imported from a generated module carries a banner as its file.
    // Where the module's map claims the symbol, it stands for a real
    // declaration, looked up by original name, since the map is keyed
    // by what the generator emitted.
    for s in &mut out {
        if let Some(module) = s.file.clone() {
            let generated = original_of.get(&s.name).unwrap_or(&s.name).clone();
            origins.apply(&module, &generated, s);
        }
    }

    out
}

/// Indexes the document's `import * as ns` bindings and the exported
/// declarations each exposes. Each target is parsed on its own, so members show
/// original names, not the loader's collision renames, with their real lines.
fn index_namespaces(
    graph: &crate::loader::ModuleGraph,
    root: &ast::Program,
    linker: Option<Linker<'_>>,
    origins: &OriginIndex,
) -> Vec<NamespaceInfo> {
    let Some((root_path, opts, resolver)) = linker else {
        return Vec::new();
    };
    if !root.imports.iter().any(|i| i.namespace.is_some()) {
        return Vec::new();
    }
    // The root's resolved import targets in `root.imports` order, with each
    // module's generated source: a namespace may name a generated module whose
    // banner key no resolver can read. The graph is the one `analyze_inner`'s
    // load built; rebuilding it would run a second load per keystroke.
    let root_key = crate::loader::normalize(root_path);
    let Some((_, targets, _)) = graph.iter().find(|(k, _, _)| *k == root_key) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (imp, target) in root.imports.iter().zip(targets) {
        if let Some(ns) = &imp.namespace {
            let gen = generated_text(graph, target);
            let mut members = namespace_members(target, (&root_key, opts), resolver, gen);
            members.retain(|m| ast::owner_of(&m.name).is_none());
            for m in &mut members {
                let generated = m.name.clone();
                origins.apply(target, &generated, m);
            }
            out.push(NamespaceInfo {
                name: ns.clone(),
                members,
                generated: gen.map(|_| target.clone()),
                decl: None,
            });
        }
    }
    out
}

/// The home of every [`crate::prelude::TYPE_HOMES`] type, read even where no
/// mention linked it, and of each declared type the document's tokens spell,
/// with the functions of the type's `impl T` blocks under their short names
/// and the declaration of a type the compiler supplies. A document with no file
/// is read from its `source`, and its members carry no file either.
fn index_homes(
    linked: Option<&ast::Program>,
    source: &str,
    tokens: &[TokenInfo],
    linker: Option<Linker<'_>>,
) -> Vec<NamespaceInfo> {
    let (Some(linked), Some((root_path, opts, resolver))) = (linked, linker) else {
        return Vec::new();
    };
    let root_key = crate::loader::normalize(root_path);
    let primitive = (crate::prelude::TYPE_HOMES.iter()).filter_map(|(t, spec)| {
        Some((
            t.to_string(),
            crate::loader::resolve_spec(spec, &root_key, opts).ok()?,
            true,
        ))
    });
    let spelled = |n: &str| tokens.iter().any(|t| t.text == n);
    let declared = (linked.type_decls.iter())
        .filter(|t| t.line != 0 && spelled(&t.name))
        .map(|t| {
            (
                t.name.clone(),
                t.module
                    .as_ref()
                    .map_or_else(|| root_key.clone(), Name::to_string),
                false,
            )
        });
    let mut read: QuickMap<String, Vec<Symbol>> = QuickMap::default();
    let mut out = Vec::new();
    for (name, key, intrinsic) in primitive.chain(declared) {
        let all = read.entry(key.clone()).or_insert_with(|| {
            let own = (key == root_key && resolver.read(&key).is_err()).then_some(source);
            namespace_members(&key, (&root_key, opts), resolver, own)
        });
        let decl = (all.iter()).find(|s| intrinsic && s.kind == SymbolKind::Type && s.name == name);
        out.push(NamespaceInfo {
            members: (all.iter())
                .filter(|s| s.kind == SymbolKind::Function)
                .filter_map(|s| match ast::owner_of(&s.name) {
                    Some((t, f)) if t == name => Some(Symbol {
                        name: f.to_string(),
                        ..s.clone()
                    }),
                    _ => None,
                })
                .collect(),
            decl: decl.cloned(),
            name,
            generated: None,
        });
    }
    out
}

/// The exported declarations of `target` that `importer`, a module key read
/// under its load options, may import, as [`Symbol`]s parsed from the target's
/// own source, so a collision rename in the linked program never shows. An
/// unreadable target without `gen_source` yields none.
///
/// `gen_source` is the generated text when `target` is a generated module. Its
/// members hover, with docs, but carry no `file`: there is nothing on disk to
/// jump to.
fn namespace_members(
    target: &str,
    (importer, opts): (&str, &crate::loader::LoadOptions),
    resolver: &dyn crate::loader::ModuleResolver,
    gen_source: Option<&str>,
) -> Vec<Symbol> {
    let Some(Declared { program, tokens }) = declared(target, resolver, gen_source) else {
        return Vec::new();
    };
    let file = gen_source.is_none().then(|| target.to_string());
    let mut real_paths = crate::hash::QuickMap::default();
    let qualified = (program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), &f.export_to)))
    .chain(
        program
            .protocols
            .iter()
            .map(|p| (p.name.as_str(), &p.export_to)),
    )
    .chain(
        program
            .type_decls
            .iter()
            .map(|t| (t.name.as_str(), &t.export_to)),
    );
    let judged = || crate::loader::Judged::document(importer);
    let shut_out: crate::hash::QuickSet<&str> = qualified
        .filter(|(_, to)| !crate::loader::admits(to, target, judged(), opts, &mut real_paths))
        .map(|(name, _)| name)
        .collect();
    let exported = |of, name: &str, exported| {
        (exported || (of == Of::Function && ast::owner_of(name).is_some()))
            && matches!(of, Of::Function | Of::Protocol | Of::Type)
            && !shut_out.contains(name)
    };
    let mut out = Vec::new();
    for mut d in decl_symbols(&program, &Spellings::default(), exported) {
        place(&mut d, &tokens);
        out.push(Symbol {
            file: file.clone(),
            ..d.sym
        });
        // A protocol's methods are not reached through the namespace.
        if d.of == Of::Type {
            out.extend(d.members.into_iter().map(|m| Symbol {
                file: file.clone(),
                ..m
            }));
        }
    }
    out
}

/// How a hover in `root` spells the declarations of `target`'s own parse, each
/// module given with its parse and its import targets in the load's graph
/// order. A type `target` declares is its own; an import, under its local
/// name, is the name it imported from the module the graph resolved; any other
/// name, a builtin's, stays bare. `paths` holds what `root` wrote to import each
/// module, which the [`Speech`] adds to a name two shown types share.
fn declared_spellings(
    (root_key, root, root_targets): (&str, &ast::Program, &[String]),
    (target, program, targets): (&str, &ast::Program, &[String]),
) -> Spellings {
    let mut sp = Spellings {
        root: root_key.to_string(),
        ..Spellings::default()
    };
    for (imp, key) in root.imports.iter().zip(root_targets) {
        if let ast::ImportSource::Path(path) = &imp.source {
            (sp.paths).insert((root_key.to_string(), key.clone()), path.clone());
        }
    }
    for t in &program.type_decls {
        (sp.decls).insert(t.name.clone(), (t.name.clone(), target.to_string()));
    }
    for (imp, key) in program.imports.iter().zip(targets) {
        for n in &imp.names {
            (sp.decls).insert(n.local().to_string(), (n.original.clone(), key.clone()));
        }
    }
    sp
}

/// A module's own parse, bodies skimmed, with the identifier tokens of its
/// text, which [`place`] reads.
struct Declared {
    program: ast::Program,
    tokens: Vec<TokenInfo>,
}

/// The declarations of `target` as its [`module_text`] writes them.
/// `None` for a target with no text or one that does not lex.
fn declared(
    target: &str,
    resolver: &dyn crate::loader::ModuleResolver,
    gen_source: Option<&str>,
) -> Option<Declared> {
    let text = module_text(target, resolver, gen_source)?;
    let lexed = lexer::lex(&text).ok()?;
    let mut tokens = Vec::new();
    token_infos(&lexed, (1, 1), &mut tokens);
    let program = parser::parse_imported(lexed, true).0;
    Some(Declared { program, tokens })
}

/// The source of `target`: `gen_source` when it is a generated module, else what
/// `resolver` reads. `None` for a target neither holds.
fn module_text<'a>(
    target: &str,
    resolver: &dyn crate::loader::ModuleResolver,
    gen_source: Option<&'a str>,
) -> Option<std::borrow::Cow<'a, str>> {
    match gen_source {
        Some(g) => Some(g.into()),
        None => resolver.read(target).ok().map(Into::into),
    }
}

/// The text of the generated module `key` of the load's `graph`; `None` for a module on
/// disk.
fn generated_text<'a>(graph: &'a crate::loader::ModuleGraph, key: &str) -> Option<&'a str> {
    let (_, _, gen) = graph.iter().find(|(k, _, _)| k == key)?;
    gen.as_ref().map(|g| g.source.as_str())
}

/// The symbol maps of every generated module the linked program reached,
/// plus the `///` on each declaration they name.
///
/// A generated stub has no source file or doc of its own; its "file" is a
/// banner. The map supplies both. Docs are read once per origin file: a
/// client's stubs come from a few api modules, and `client()` is server-blind,
/// so those modules are not in the linked program.
#[derive(Default)]
pub(crate) struct OriginIndex {
    /// Generated module banner to its mapped symbols, by generated name.
    maps: crate::hash::QuickMap<String, crate::hash::QuickMap<String, MappedSymbol>>,
    /// `(origin file, declaration name)` to its `///`.
    docs: crate::hash::QuickMap<(String, String), String>,
    /// Every mapped symbol, flattened, as [`Analysis::symbol_maps`] exposes it.
    all: Vec<MappedSymbol>,
}

impl OriginIndex {
    fn build(
        graph: &crate::loader::ModuleGraph,
        resolver: &dyn crate::loader::ModuleResolver,
    ) -> Self {
        let mut out = OriginIndex::default();
        for (key, _, gen) in graph {
            let Some(src) = gen else { continue };
            let syms = crate::symbolmap::read(&src.source);
            if syms.is_empty() {
                continue;
            }
            let mut by_name = crate::hash::QuickMap::default();
            for s in syms {
                out.all.push(s.clone());
                by_name.insert(s.name.clone(), s);
            }
            out.maps.insert(key.clone(), by_name);
        }
        let mut files: Vec<&str> = out.all.iter().map(|s| s.file.as_str()).collect();
        files.sort_unstable();
        files.dedup();
        for file in files {
            let Ok(text) = resolver.read(file) else {
                continue;
            };
            let Ok(tokens) = lexer::lex(&text) else {
                continue;
            };
            let (program, _) = parser::parse_accum(tokens);
            for f in &program.functions {
                if let Some(d) = &f.doc {
                    out.docs
                        .insert((file.to_string(), f.name.to_string()), d.clone());
                }
            }
            for t in &program.type_decls {
                if let Some(d) = &t.doc {
                    out.docs
                        .insert((file.to_string(), t.name.clone()), d.clone());
                }
            }
        }
        out
    }

    fn get(&self, module: &str, name: &str) -> Option<&MappedSymbol> {
        self.maps.get(module)?.get(name)
    }

    /// Rewrites a generated module's [`Symbol`] to stand for the declaration it
    /// was generated from: the jump target, the borrowed doc, and the wire facts.
    fn apply(&self, module: &str, generated_name: &str, sym: &mut Symbol) {
        let Some(m) = self.get(module, generated_name) else {
            return;
        };
        sym.line = m.line;
        sym.col = m.col;
        sym.end_col = if m.col == 0 {
            0
        } else {
            m.col + m.decl.chars().count()
        };
        sym.file = Some(m.file.clone());
        // The note goes in the doc, not the detail, so a hover reads signature,
        // then the declaration's own doc, then where it is and what it is
        // mounted at.
        let borrowed = sym
            .doc
            .clone()
            .or_else(|| self.docs.get(&(m.file.clone(), m.decl.clone())).cloned());
        sym.doc = Some(match borrowed {
            Some(d) => format!("{}\n\n{}", d.trim_end(), origin_note(m)),
            None => origin_note(m),
        });
    }
}

/// The hover lines a mapped symbol adds: its derived wire facts, and where the
/// declaration it stands for is written.
pub(crate) fn origin_note(m: &MappedSymbol) -> String {
    let mut out = String::new();
    if let Some(route) = m.route_line() {
        out.push_str(&route);
        out.push_str("\n\n");
    }
    let at = if m.line == 0 {
        short_path(&m.file)
    } else {
        format!("{}:{}", short_path(&m.file), m.line)
    };
    out.push_str(&format!("\u{2014} generated from `{}` in {at}", m.decl));
    out
}

/// The last three segments of a module path, so a hover fits on a line.
///
// ponytail: three segments fits `<app>/server/api/x.vyrn`; a project-relative
// path needs the project root threaded down here.
pub(crate) fn short_path(file: &str) -> String {
    let parts: Vec<&str> = file.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 3 {
        return file.to_string();
    }
    format!("\u{2026}/{}", parts[parts.len() - 3..].join("/"))
}

/// A hover, and the part of it the editor shows as code.
struct Hover {
    text: String,
    signature: Option<String>,
    doc: String,
}

/// A declaration's `///` doc (markdown, verbatim) as a hover paragraph; `None`
/// when it has none.
fn doc_piece(doc: &Option<String>) -> Option<&str> {
    doc.as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(str::trim_end)
}

/// The hover of a declaration: `detail`, then each `tail` paragraph, blank-line
/// separated. The first paragraph of `detail` is its signature.
fn hover_of(detail: &str, tail: &[Option<&str>]) -> Hover {
    let (signature, more) = match detail.split_once("\n\n") {
        Some((head, more)) => (head, Some(more)),
        None => (detail, None),
    };
    // A hover has nowhere to link to, so a doc link reads as its code span.
    let tail = tail.iter().flatten().map(|t| doc_links(t, |_| None));
    let doc: Vec<String> = more.map(str::to_string).into_iter().chain(tail).collect();
    let doc = doc.join("\n\n");
    Hover {
        text: match doc.is_empty() {
            true => signature.to_string(),
            false => format!("{signature}\n\n{doc}"),
        },
        signature: Some(signature.to_string()),
        doc,
    }
}

/// The hover text: the signature, then the declaration's `///` doc.
fn with_doc(detail: &str, doc: &Option<String>) -> String {
    hover_of(detail, &[doc_piece(doc)]).text
}

/// The declaration of the user type `name`, shown beneath a value's
/// hover: its one-line declaration and doc, never a recursive
/// expansion. `None` for a builtin or a type the root does not import.
fn type_structure(analysis: &Analysis, name: &str) -> Option<String> {
    if let Some(p) = crate::any::protocol(name) {
        return Some(about_any(analysis, p));
    }
    let sym = analysis
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Type && s.name == name)
        .max_by_key(|s| (s.file.is_none(), s.line))?;
    // Only a structural declaration adds information a value's hover lacks; a
    // protocol is not a value's type.
    if !sym.detail.starts_with("type ") {
        return None;
    }
    Some(with_doc(&format!("```vyrn\n{}\n```", sym.detail), &sym.doc))
}

/// What hover says of the type `any p` ([`crate::any::about`]).
fn about_any(analysis: &Analysis, p: &str) -> String {
    let ty = Type::Named(crate::any::name(p).into());
    let equal = (analysis.impl_members.iter())
        .any(|(t, m)| *t == ty && m.protocol == crate::prelude::Role::Eq.name());
    let reads = (analysis.protocols_read.iter())
        .find(|(of, _)| of == p)
        .map(|(_, m)| m.as_str());
    crate::any::about(analysis.spellings.written(p), reads, equal)
}

/// The protocol `P` of the `any P` that `tok` is a word of.
fn any_at(analysis: &Analysis, tok: &TokenInfo) -> Option<String> {
    let after = |t: &TokenInfo| {
        (analysis.tokens.iter())
            .filter(|u| u.line == t.line && u.col > t.col)
            .min_by_key(|u| u.col)
    };
    let word = match tok.text == "any" {
        true => tok,
        false => {
            let mut t = token_before(analysis, tok)?;
            while t.text == "." {
                t = token_before(analysis, token_before(analysis, t)?)?;
            }
            (t.text == "any").then_some(t)?
        }
    };
    let mut p = after(word)?;
    while let Some(dot) = after(p).filter(|t| t.text == ".") {
        p = after(dot)?;
    }
    let linked = |n: &&String| analysis.spellings.written(n) == p.text;
    (analysis.protocol_members.iter().map(|m| &m.protocol))
        .find(linked)
        .cloned()
}

/// The user type a binding's hover expands: its named type, or the element type
/// of an array or map of one.
fn structural_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) => Some(n.as_str()),
        ref map_ty if let Some((_, v)) = map_ty.map_of() => structural_name(v),
        Type::App(Head::Intrinsic(_), _) => ty.elem().and_then(structural_name),
        _ => None,
    }
}

fn local_resolution(analysis: &Analysis, b: &LocalBinding) -> Resolution {
    let structure =
        (b.ty.as_ref().and_then(structural_name)).and_then(|n| type_structure(analysis, n));
    // Bindings of one shape can have opposite memory outcomes, and the source
    // does not say which. Matched on the declaration line, so it is this binding.
    let memory = (analysis.memory.iter())
        .find(|m| m.name == b.name && m.line == b.line)
        .map(|m| format!("memory: {}", m.text));
    let detail = local_detail(b, &analysis.spellings);
    let h = hover_of(&detail, &[structure.as_deref(), memory.as_deref()]);
    Resolution {
        name: b.name.clone(),
        kind: match b.kind {
            LocalKind::Param => SymbolKind::Param,
            LocalKind::Let { .. } | LocalKind::ForVar => SymbolKind::Local,
        },
        target_line: b.line,
        target_col: b.col,
        target_end_col: b.end_col,
        target_file: None,
        hover: h.text,
        signature: h.signature,
        doc: h.doc,
        definition: true,
        generated: None,
        builtin: None,
    }
}

/// How hover spells one signature: declarations as their module wrote them,
/// with the module's import path where the signature shows two of one
/// spelling. `types` and `names` are what the signature shows.
fn signature_speech<'a>(sp: &'a Spellings, types: &[&Type], names: &[&str]) -> Speech<'a> {
    sp.speech(None).sentence(types, names)
}

/// Hover text for a local binding: `name: Type` for a param, `let [mut] name:
/// Type` for a let, `for name: Type` for a loop variable; no type when none is
/// known.
fn local_detail(b: &LocalBinding, sp: &Spellings) -> String {
    let ty = |t: &Type| type_to_string(t, sp);
    match b.kind {
        LocalKind::Param => format!("{}: {}", b.name, ty(b.ty.as_ref().unwrap())),
        LocalKind::Let { mutable } => match (&b.ty, mutable) {
            (Some(t), true) => format!("let mut {}: {}", b.name, ty(t)),
            (Some(t), false) => format!("let {}: {}", b.name, ty(t)),
            (None, true) => format!("let mut {}", b.name),
            (None, false) => format!("let {}", b.name),
        },
        LocalKind::ForVar => match &b.ty {
            Some(t) => format!("for {}: {}", b.name, ty(t)),
            None => format!("for {}", b.name),
        },
    }
}

/// ` = { Rule(x: T) where claim, .. }` of a proposition declared by its
/// rules, each claim in the body's `return` at its rule's place.
fn rules_detail(f: &Function, rules: &[crate::ast::PropRule], sp: &Spellings) -> String {
    let claims = f.body.written().map_or(&[][..], |b| &b.stmts);
    let shown = rules.iter().zip(claims).map(|(rule, stmt)| {
        let mut over = Vec::new();
        let mut claim = match stmt {
            Stmt::Return { value, .. } => value.as_ref(),
            _ => None,
        };
        while let Some(Expr::Forall { var, ty, body, .. }) = claim {
            over.push(format!("{var}: {}", type_to_string(ty, sp)));
            claim = Some(body);
        }
        let over = match over.is_empty() {
            true => String::new(),
            false => format!("({})", over.join(", ")),
        };
        let claim = (claim.map(|e| crate::unparse::claim(e, sp))).unwrap_or_default();
        format!(" {}{over} where {claim}", rule.name)
    });
    format!(" = {{{} }}", shown.collect::<Vec<_>>().join(","))
}

/// `doc` and what each part of the clause of `f` is about, where a part is about `f` itself.
fn claim_doc(f: &Function, sp: &Spellings, doc: Option<String>) -> Option<String> {
    let Some(own) = &f.claim else {
        return doc;
    };
    let mut out = doc.map_or(String::new(), |d| d + "\n\n");
    let name = sp.written(&f.name);
    out += &format!("`{own}` is about `{name}` itself. The compiler checks it, and no call does.");
    if let Some(e) = &f.ret_clause {
        let value = crate::checker::pred_summary(e);
        out += &format!(" `{value}` is about the result.");
    }
    Some(out)
}

pub(crate) fn function_detail(f: &Function, sp: &Spellings) -> String {
    member_detail(f, sp, "")
}

/// [`function_detail`] of a projection of [`own_projections`].
fn projection_detail(f: &Function, sp: &Spellings) -> String {
    let writes = f.params[0].capability == ast::Capability::Modify;
    member_detail(f, sp, if writes { "modify " } else { "read " })
}

/// The projections `imp` holds where it is a type's own `impl`, under the names the type's
/// other functions have: `Model.parts`.
fn own_projections(imp: &ast::ImplBlock) -> impl Iterator<Item = Function> + '_ {
    let key = crate::types::owner_key(&imp.ty).unwrap_or_default();
    (imp.places.iter().filter(|_| imp.is_own())).map(move |f| Function {
        name: ast::owned_name(&key, &f.name).into(),
        ..f.clone()
    })
}

/// [`function_detail`] with `lends` before the result's type.
fn member_detail(f: &Function, sp: &Spellings, lends: &str) -> String {
    let mut types: Vec<&Type> = f.params.iter().map(|p| &p.ty).collect();
    types.push(&f.ret);
    let say = signature_speech(sp, &types, &[&f.name]);
    // A capability shows where it was written: before the type of a parameter
    // (`iss: modify Array<Issue>`), before `self` for a receiver
    // (`modify self: Tally`). It is the call's whole contract. The receiver
    // keeps its type, which the source never states.
    let params = f
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let word = match p.capability {
                Capability::Read => "",
                Capability::Modify => "modify ",
                Capability::Consume => "consume ",
            };
            let ty = say.ty(&p.ty).to_string();
            // A clause is part of the contract: the call checks it.
            let rule = (p.clause.as_ref())
                .map(crate::checker::rules_summary)
                .unwrap_or_default();
            let most = effects_clause(p.effects.as_deref().unwrap_or_default());
            if i == 0 && p.name == "self" {
                format!("{word}self: {ty}")
            } else {
                let default = p
                    .default
                    .as_ref()
                    .map_or(String::new(), |d| format!(" = {d}"));
                format!("{}: {word}{ty}{most}{rule}{default}", p.name)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let tp = binder(&f.type_params, &f.type_bounds, &say);
    // `extern fn`, `export extern fn` and `mut fn` show
    // their markers: the boundary crossing and its direction, and what makes a
    // procedure a Mutation.
    let kw = if f.rules.is_some() {
        "type"
    } else if f.is_export_extern {
        "export extern fn"
    } else if f.is_extern {
        "extern fn"
    } else if f.is_mut {
        "mut fn"
    } else {
        "fn"
    };
    // The members of `UInt<N>` are declared on the type a reader writes, not on its key.
    let name = match (f.params.first(), crate::ast::owner_of(&f.name)) {
        (Some(p), Some((_, member))) if p.name == "self" && p.ty.open_int().is_some() => {
            format!("{}.{member}", say.ty(&p.ty))
        }
        _ => say.name(&f.name).to_string(),
    };
    let own = f.claim.as_ref().map(|own| format!(" where {own}"));
    let rules = (f.ret_clause.as_ref()).map(crate::checker::rules_summary);
    let ensures = match (own, rules) {
        (Some(own), Some(rules)) => Some(own + &rules),
        (own, rules) => own.or(rules),
    };
    let ensures = ensures
        .or_else(|| Some(rules_detail(f, f.rules.as_deref()?, sp)))
        .unwrap_or_default();
    format!(
        "{} {}{}({}) -> {lends}{}{ensures}{}",
        kw,
        name,
        tp,
        params,
        say.ty(&f.ret).to_string(),
        effects_clause(&f.effects)
    )
}

/// Hover text for a module-state binding, such as
/// `let mut hits: Int64`. The type is the annotation, else inferred from a
/// literal initializer, else omitted.
fn global_detail(g: &GlobalDecl, sp: &Spellings) -> String {
    let kw = if g.mutable { "let mut" } else { "let" };
    let ty = g.ty.clone().or_else(|| infer_literal_type(&g.init));
    match ty {
        Some(t) => {
            let say = signature_speech(sp, &[&t], &[&g.name]);
            format!("{} {}: {}", kw, say.name(&g.name), say.ty(&t).to_string())
        }
        None => format!(
            "{} {}",
            kw,
            signature_speech(sp, &[], &[&g.name]).name(&g.name)
        ),
    }
}

/// A type for a literal initializer, for hover only; the checker is
/// authoritative. Covers scalars and homogeneous array literals of scalars.
fn infer_literal_type(e: &Expr) -> Option<Type> {
    match e {
        Expr::Int(_, _) => Some(Type::Int),
        // A byte literal defaults to `UInt8`.
        Expr::Byte(_, _) => Some(Type::IntN {
            bits: 8,
            signed: false,
        }),
        Expr::Float(_, _) => Some(Type::Float),
        Expr::Bool(_, _) => Some(Type::Bool),
        Expr::Str(_, _) => Some(Type::string()),
        Expr::Unary { expr, .. } => infer_literal_type(expr),
        Expr::ArrayLit { elems, .. } => elems
            .first()
            .and_then(infer_literal_type)
            .map(|t| Type::array(t)),
        _ => None,
    }
}

/// The `///` on the protocol signature that `method` implements, if any. It
/// documents every implementation, so hover and completion borrow it for an
/// impl method without its own doc.
fn signature_doc(protocols: &[ProtocolDecl], protocol: &str, method: &str) -> Option<String> {
    protocols
        .iter()
        .find(|p| p.name == protocol)
        .and_then(|p| p.methods.iter().find(|m| m.name == method))
        .and_then(|m| m.doc.clone())
}

/// The signature of a protocol method as `say` spells it, each parameter by
/// name where the declaration keeps one, as [`function_detail`] writes it. Capabilities show, because they
/// are the call's whole discipline.
fn method_sig(m: &MethodSig, say: &Speech) -> String {
    let cap = |c: Capability, t: String| match c {
        Capability::Read => t,
        Capability::Modify => format!("modify {t}"),
        Capability::Consume => format!("consume {t}"),
    };
    let mut ps: Vec<String> = (m.recv.iter())
        .map(|r| {
            let ty =
                r.ty.as_ref()
                    .map(|t| format!("self: {}", say.ty(t).to_string()));
            cap(r.cap, ty.unwrap_or_else(|| "self".to_string()))
        })
        .collect();
    ps.extend(m.params.iter().enumerate().map(|(i, t)| {
        let most = effects_clause(m.param_effects[i].as_deref().unwrap_or_default());
        let name = (m.names.get(i)).map_or_else(String::new, |n| format!("{n}: "));
        let held = m.param_caps.get(i).copied().unwrap_or(Capability::Read);
        format!("{name}{}", cap(held, format!("{}{most}", say.ty(t))))
    }));
    format!(
        "fn {}{}({}) -> {}{}",
        m.name,
        binder(&m.type_params, &m.type_bounds, say),
        ps.join(", "),
        say.ty(&m.ret).to_string(),
        effects_clause(&m.effects)
    )
}

/// An `effects` clause after the signature or type it bounds; empty for none.
fn effects_clause(words: &[String]) -> String {
    match words.is_empty() {
        true => String::new(),
        false => format!(" effects {}", words.join(" + ")),
    }
}

fn method_types(m: &MethodSig) -> impl Iterator<Item = &Type> {
    m.types()
}

fn method_sig_detail(m: &MethodSig, sp: &Spellings) -> String {
    let types: Vec<&Type> = method_types(m).collect();
    method_sig(m, &signature_speech(sp, &types, &[]))
}

/// The statement of `t`, a theorem `source` declares, as written there but on
/// one line, without its proof.
fn theorem_detail(t: &ast::Theorem, source: &str) -> String {
    let axiom = if t.is_intrinsic { "intrinsic " } else { "" };
    let mut out = format!("{axiom}theorem ");
    let lines = source.lines().enumerate().skip(t.line - 1);
    for (i, line) in lines.take(t.stated.0 + 1 - t.line) {
        let from = if i + 1 == t.line { t.col - 1 } else { 0 };
        let to = if i + 1 == t.stated.0 {
            t.stated.1 - 1
        } else {
            usize::MAX
        };
        let part: String = line.chars().take(to).skip(from).collect();
        let part = part.trim();
        if !out.ends_with([' ', '(']) && !part.starts_with(')') {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

pub(crate) fn protocol_detail(p: &ProtocolDecl, sp: &Spellings) -> String {
    let types: Vec<&Type> = p.methods.iter().flat_map(method_types).collect();
    let say = signature_speech(sp, &types, &[&p.name]);
    let ms = (p.methods.iter())
        .map(|m| method_sig(m, &say))
        .collect::<Vec<_>>()
        .join("; ");
    let name = say.name(&p.name);
    if ms.is_empty() {
        format!("protocol {name}")
    } else {
        format!("protocol {name} {{ {ms} }}")
    }
}

/// `<K: Hashable + Ord, V = Int64>`, each parameter with its bounds in `bounds` and
/// its default, or nothing for a declaration without parameters.
fn binder(params: &[ast::TypeParam], bounds: &ast::Bounds, say: &Speech) -> String {
    if params.is_empty() {
        return String::new();
    }
    let bound = |b: &ast::Bounded| {
        let fixes = (b.fixes.iter())
            .map(|(a, t)| match t.ty() {
                Some(ty) => format!("{a} = {}", say.ty(ty)),
                None => format!("{a} = {t}"),
            })
            .collect::<Vec<_>>();
        match fixes.is_empty() {
            true => say.name(&b.protocol).to_string(),
            false => format!("{}<{}>", say.name(&b.protocol), fixes.join(", ")),
        }
    };
    let ps: Vec<String> = (params.iter())
        .map(|p| match bounds.get(&p.name) {
            Some(bs) if !bs.is_empty() => {
                let bs: Vec<String> = bs.iter().map(bound).collect();
                let default = (p.default.as_ref()).map_or(String::new(), |d| format!(" = {d}"));
                format!("{}: {}{default}", p.name, bs.join(" + "))
            }
            _ => p.to_string(),
        })
        .collect();
    format!("<{}>", ps.join(", "))
}

pub(crate) fn type_decl_detail(t: &TypeDecl, all: &[TypeDecl], sp: &Spellings) -> String {
    // An alias is not what it names: `type Circle<T> = Ball<T, 2>`.
    let others;
    let sp = match sp.aliases.iter().any(|a| a.name == t.name) {
        true => {
            let mut without = sp.clone();
            without.aliases.retain(|a| a.name != t.name);
            others = without;
            &others
        }
        false => sp,
    };
    let say = signature_speech(sp, &[&t.base], &[&t.name]);
    let name = format!(
        "{}{}",
        say.name(&t.name),
        binder(&t.type_params, &t.type_bounds, &say)
    );
    // The part of the `where` that limits the parameters shows for every type.
    let limit = (t.limit.as_ref())
        .map(|l| format!(" where {}", crate::checker::pred_summary(l)))
        .unwrap_or_default();
    match &t.base {
        Type::Record(fields) => {
            let fs = fields
                .iter()
                .map(|f| {
                    member_text(t, f, |n| all.iter().find(|d| d.name == n), &|t| {
                        say.ty(t).to_string()
                    })
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("type {name} = {{ {fs} }}{limit}")
        }
        _ => {
            let s = say.ty(&t.base).to_string();
            match &t.predicate {
                Some(p) => format!("type {name} = {s}{}", crate::checker::rules_summary(p)),
                None => format!("type {name} = {s}"),
            }
        }
    }
}

/// Each documented field of `t`, as `vyrn doc` heads it, with its
/// doc.
fn member_doc_lines(t: &TypeDecl, all: &[TypeDecl]) -> Vec<(String, String)> {
    let written = |t: &Type| t.to_string();
    let find = |n: &str| all.iter().find(|d| d.name == n);
    let members: Vec<(&str, String)> = match &t.base {
        Type::Record(fields) => (fields.iter())
            .map(|f| (f.name.as_str(), member_text(t, f, find, &written)))
            .collect(),
        _ => Vec::new(),
    };
    (members.into_iter())
        .filter_map(|(n, text)| Some((text, t.member_doc(n)?.to_string())))
        .collect()
}

/// The user-facing spelling of a type, as hover writes it: each declaration as
/// its module wrote it (`sp`). Public because the LSP's inlay type hints render
/// the same string, so a hint and a hover agree.
pub fn type_to_string(ty: &Type, sp: &Spellings) -> String {
    signature_speech(sp, &[ty], &[]).ty(ty).to_string()
}

/// One exported declaration to document: its signature line, as hover
/// renders it, and its `///` block verbatim.
#[derive(Debug, Clone)]
pub struct DocExport {
    pub name: String,
    pub kind: SymbolKind,
    /// 1-based declaration line, the sort key.
    pub line: usize,
    /// The rendered signature: `fn route(req: Request) -> Response`,
    /// `type Paste = { .. }`, `protocol Show { fn toString(self) -> String }`.
    pub signature: String,
    /// The declaration's `///` documentation (markdown), verbatim.
    pub doc: Option<String>,
    /// `(signature, doc)` per protocol method that carries a `///` block, for
    /// an undocumented one adds nothing the protocol's signature does not say,
    /// then per theorem the protocol states, its doc empty where it has none.
    /// Empty for everything else.
    pub members: Vec<(String, String)>,
}

/// Rewrites each ``[`name`]`` link of a `///` doc to what `link` answers for
/// `name`, or to the code span `` `name` `` where it answers `None`. A link
/// that already names its target, ``[`name`](url)``, stays as written.
pub fn doc_links(doc: &str, link: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(doc.len());
    let mut rest = doc;
    while let Some(at) = rest.find("[`") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 2..];
        match tail.find("`]") {
            Some(end) if !tail[..end].contains('`') && !tail[end + 2..].starts_with('(') => {
                let name = &tail[..end];
                match link(name) {
                    Some(l) => out.push_str(&l),
                    None => out.push_str(&format!("`{name}`")),
                }
                rest = &tail[end + 2..];
            }
            _ => {
                out.push_str("[`");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A module's documentation model for `vyrn doc`: the detached
/// file-header `///` block, then every export in declaration order. Built from
/// the parse alone, so a module with unresolved imports still documents.
#[derive(Debug, Clone)]
pub struct ModuleDoc {
    /// The leading `///` block, when a blank line detaches it from the first
    /// declaration.
    pub header_doc: Option<String>,
    pub exports: Vec<DocExport>,
}

/// The module-header doc: the first run of `///` lines at the top of the file,
/// only when a blank line detaches it from what follows or nothing follows. A
/// block directly above a declaration belongs to it. Mirrors the parser's
/// `take_docs` rule.
fn module_header_doc(tokens: &[lexer::Token]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut last_line = 0usize;
    for t in tokens {
        match &t.tok {
            lexer::Tok::Doc(s) => {
                // A gap inside the leading run closes the first block, which is
                // then detached: the header.
                if !lines.is_empty() && t.line > last_line + 1 {
                    return Some(lines.join("\n"));
                }
                lines.push(s.clone());
                last_line = t.line;
            }
            lexer::Tok::Eof => break,
            _ => {
                if lines.is_empty() {
                    return None; // code or an import leads the file: no header
                }
                // The header only when a blank line detaches it from this first
                // real token.
                return if t.line > last_line + 1 {
                    Some(lines.join("\n"))
                } else {
                    None
                };
            }
        }
    }
    // The file is nothing but a leading `///` block.
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// Builds the documentation model for one module's source: every
/// exported function, protocol and type and every impl of a prelude
/// constructor protocol, with its hover signature and `///`
/// block, sorted by declaration line. An `export to` declaration is not on the
/// page: only the modules it names may import it. The parse recovers, as in
/// the LSP.
pub fn module_doc(source: &str) -> ModuleDoc {
    let Ok(tokens) = lexer::lex(source) else {
        return ModuleDoc {
            header_doc: None,
            exports: Vec::new(),
        };
    };
    let header_doc = module_header_doc(&tokens);
    let (program, _errs) = parser::parse_accum(tokens);
    let mut exports: Vec<DocExport> = Vec::new();
    // A type's own function (`String.join`) is public with its type.
    let public = |f: &Function| match ast::owner_of(&f.name) {
        Some((owner, _)) => (program.type_decls.iter())
            .all(|t| t.name != owner || (t.exported && t.export_to.is_empty())),
        None => f.exported && f.export_to.is_empty(),
    };
    for f in program.functions.iter().filter(|f| !f.is_short()) {
        if public(f) {
            exports.push(DocExport {
                name: f.name.to_string(),
                kind: SymbolKind::Function,
                line: f.line,
                signature: function_detail(f, &Spellings::default()),
                doc: f.doc.clone(),
                members: Vec::new(),
            });
        }
    }
    for f in program
        .impls
        .iter()
        .flat_map(own_projections)
        .filter(public)
    {
        exports.push(DocExport {
            name: f.name.to_string(),
            kind: SymbolKind::Function,
            line: f.line,
            signature: projection_detail(&f, &Spellings::default()),
            doc: f.doc.clone(),
            members: Vec::new(),
        });
    }
    // The home of a built-in type documents the members std/types/builtins' impls
    // give it (`Array.push`), after its own.
    for f in crate::prelude::home_built_in_methods(&program.intrinsic_types) {
        exports.push(DocExport {
            name: f.name.to_string(),
            kind: SymbolKind::Function,
            line: usize::MAX,
            signature: function_detail(&f, &Spellings::default()),
            doc: f.doc.clone(),
            members: Vec::new(),
        });
    }
    for p in &program.protocols {
        if p.exported && p.export_to.is_empty() {
            exports.push(DocExport {
                name: p.name.clone(),
                kind: SymbolKind::Type,
                line: p.line,
                signature: protocol_detail(p, &Spellings::default()),
                doc: p.doc.clone(),
                members: p
                    .methods
                    .iter()
                    .filter_map(|m| {
                        m.doc
                            .clone()
                            .map(|d| (method_sig_detail(m, &Spellings::default()), d))
                    })
                    // A law shows without a doc: no signature above holds it.
                    .chain(p.theorems.iter().map(|t| {
                        let doc = t.doc.clone().unwrap_or_default();
                        (theorem_detail(t, source), doc)
                    }))
                    .collect(),
            });
        }
    }
    for t in &program.theorems {
        if t.exported && t.export_to.is_empty() {
            exports.push(DocExport {
                name: t.name.to_string(),
                kind: SymbolKind::Function,
                line: t.line,
                signature: theorem_detail(t, source),
                doc: t.doc.clone(),
                members: Vec::new(),
            });
        }
    }
    // An impl of a prelude constructor protocol (`impl Mappable for Array<_>`)
    // is one entry, its members' signatures and docs under it.
    let ctor = |p: &str| {
        crate::prelude::protocol_named(&[], p).is_some_and(|i| crate::prelude::PROTOCOLS[i].ctor)
    };
    for imp in program.impls.iter().filter(|i| ctor(&i.protocol)) {
        let spellings = Spellings::default();
        let binder = binder(
            &imp.type_params,
            &imp.type_bounds,
            &signature_speech(&spellings, &[], &[]),
        );
        let members = (imp.methods.iter())
            .filter_map(|m| Some((function_detail(m, &Spellings::default()), m.doc.clone()?)));
        exports.push(DocExport {
            name: format!("{} for {}", imp.protocol, imp.ty),
            kind: SymbolKind::Type,
            line: imp.line,
            signature: format!("impl{binder} {} for {}", imp.protocol, imp.ty),
            doc: None,
            members: members.collect(),
        });
    }
    for t in &program.type_decls {
        // Skip synthetic decls: line-0 records and dotted inline-refinement types.
        if t.line == 0 || ast::is_synthetic(&t.name) || !t.exported || !t.export_to.is_empty() {
            continue;
        }
        exports.push(DocExport {
            name: t.name.clone(),
            kind: SymbolKind::Type,
            line: t.line,
            signature: type_decl_detail(t, &program.type_decls, &Spellings::default()),
            doc: t.doc.clone(),
            members: member_doc_lines(t, &program.type_decls),
        });
    }
    // A type of the machine, where its declaration says more than its name.
    for t in program.intrinsic_types.iter().filter(|t| t.exported) {
        if let Some(d) = crate::prelude::stated_text(&t.name) {
            exports.push(DocExport {
                name: t.name.clone(),
                kind: SymbolKind::Type,
                line: t.line,
                signature: format!("type {d}"),
                doc: t.doc.clone(),
                members: Vec::new(),
            });
        }
    }
    // Declaration order; a tie (synthetic only) falls back to the name.
    exports.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.name.cmp(&b.name)));
    ModuleDoc {
        header_doc,
        exports,
    }
}

/// The kind an identifier resolves to for semantic highlighting. The
/// server maps it one to one onto the LSP's standard token types, so a function
/// call colours apart from a variable, which TextMate cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemKind {
    /// An `import * as ns` binding, or a `ns.` qualifier.
    Namespace,
    /// A type name, imported ones included.
    Type,
    /// A function parameter.
    Parameter,
    /// A `let` or `for` local, or module state.
    Variable,
    /// A record field accessed as a member.
    Property,
    /// A function: definition, call or import.
    Function,
    /// A protocol or builtin method.
    Method,
    /// A compiler builtin free function (`toJson`, `bytes`, `print`), coloured
    /// apart from user calls.
    Macro,
}

/// Semantic-token modifiers; the server encodes them as an LSP bitset.
/// `declaration` marks the defining occurrence, `readonly` a non-`mut` binding,
/// `default_library` std and builtins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SemMods {
    pub declaration: bool,
    pub readonly: bool,
    pub default_library: bool,
    /// The occurrence where the binding's value stops being live: the move or
    /// `drop` that takes it. Locals only.
    pub last_use: bool,
}

/// One classified identifier occurrence: its 1-based position, its character
/// length, its [`SemKind`] and its [`SemMods`].
#[derive(Debug, Clone)]
pub struct SemToken {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub kind: SemKind,
    pub mods: SemMods,
}

/// Whether `name` is a builtin free function, coloured `macro` apart from user
/// functions: a row with a contract, no method spelling and no lending. The
/// `x.method()` builtins are [`builtin_method`]'s.
fn is_macro_builtin(name: &str) -> bool {
    crate::prelude::builtin(name).is_some_and(|b| b.sig.is_some() && !b.name.starts_with('@'))
        && !crate::prelude::lends(name)
}

fn sem_of_symbol_kind(k: SymbolKind) -> SemKind {
    match k {
        SymbolKind::Function => SemKind::Function,
        SymbolKind::Type => SemKind::Type,
        SymbolKind::Method => SemKind::Method,
        SymbolKind::Field | SymbolKind::Key => SemKind::Property,
        SymbolKind::Param => SemKind::Parameter,
        SymbolKind::Local => SemKind::Variable,
        SymbolKind::Global => SemKind::Variable,
    }
}

/// Whether an imported symbol's file is a std module, which earns the
/// `defaultLibrary` modifier.
fn is_std_file(file: &Option<String>) -> bool {
    file.as_deref()
        .is_some_and(|f| f.contains("/std/") || f.starts_with("std/"))
}

/// Classifies every identifier in the document for semantic highlighting, from
/// the built [`Analysis`] without a reparse. An import specifier takes its
/// declaration's kind, as go-to-definition resolves it. A token that resolves to
/// nothing (a keyword, an unknown name) is left to the TextMate grammar.
pub fn semantic_tokens(analysis: &Analysis) -> Vec<SemToken> {
    let mut out = Vec::new();
    for t in &analysis.tokens {
        if t.text == "." {
            continue;
        }
        if let Some((kind, mods)) = classify_token(analysis, t) {
            out.push(SemToken {
                line: t.line,
                col: t.col,
                len: t.end_col.saturating_sub(t.col),
                kind,
                mods,
            });
        }
    }
    out
}

/// One inlay hint: a label the editor draws inside the line, without editing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    /// 1-based position the label is drawn at.
    pub line: usize,
    pub col: usize,
    pub label: String,
}

/// Move hints for a document: at the occurrence that moves a value, a label
/// `moved into f(..)` says where it went. A move is the one memory event with
/// its own source position. A move the source writes as `consume x` has no
/// hint: the line says it. Pure over the cached [`Analysis`].
pub fn inlay_hints(analysis: &Analysis) -> Vec<InlayHint> {
    let mut out = Vec::new();
    for m in &analysis.memory {
        let (Some(at), Some(into)) = (m.last_use, m.moved_into.as_ref()) else {
            continue;
        };
        // Anchor at the last occurrence of the name on the move line, since the
        // move is the last use (`pack(a, g(a))` moves the second `a`), skipping
        // member positions. If the source moved on since the analysis, no hint.
        let Some(tok) = analysis
            .tokens
            .iter()
            .filter(|t| t.line == at && t.text == m.name && !is_member_position(analysis, t))
            .last()
        else {
            continue;
        };
        let written = (analysis.tokens.iter())
            .filter(|t| t.line == at && t.end_col <= tok.col)
            .last()
            .is_some_and(|t| t.text == "consume");
        if written {
            continue;
        }
        // `into` is worded for a diagnostic, with backticks; a hint drawn in the
        // code has none.
        out.push(InlayHint {
            line: at,
            col: tok.end_col,
            label: format!("moved into {}", into.replace('`', "")),
        });
    }
    out.sort_by_key(|h| (h.line, h.col));
    out.dedup();
    out
}

/// The `: Type` label a binding earns on the author's own `line`, or `None`
/// when the analysis gives it no type, or a part of it is refused, or the source already says it: an
/// annotation, or an initializer on `line` that shows it.
///
/// `end_col` is the 1-based column just past the name in `line`. The spelling is
/// hover's renderer, [`type_to_string`].
pub fn type_hint_label(
    b: &LocalBinding,
    spellings: &Spellings,
    line: &str,
    end_col: usize,
) -> Option<String> {
    // Only `let`s and `for` variables can hide a type.
    if !matches!(b.kind, LocalKind::Let { .. } | LocalKind::ForVar) {
        return None;
    }
    let label = type_to_string(b.ty.as_ref()?, spellings);
    let unknown = label.contains(&Type::Err.to_string());
    if b.annotated || unknown || init_shows_type(line, end_col, &label) {
        return None;
    }
    Some(label)
}

/// Whether the initializer after a binding's name already says its type.
/// `end_col` is the 1-based char column just past the name, `ty` the rendered
/// type. True for:
///
/// * a literal, which is its own evidence (`3`, `"s"`, `true`, `[1, 2]`);
/// * an initializer that opens with the type's own name (`Outer { .. }`,
///   `Color.Red`).
///
/// Anything else hides the type. In doubt the answer is false: a hint too many
/// is noise, a hint too few is the feature not working.
fn init_shows_type(line: &str, end_col: usize, ty: &str) -> bool {
    let rest: String = line.chars().skip(end_col.saturating_sub(1)).collect();
    let rest = rest.trim_start();
    // The binding's `=` is the first one after its name, so a comparison inside
    // the initializer (`a == b`) cannot be mistaken for it.
    let Some((_, init)) = rest.split_once('=') else {
        // A `for` variable: its element type is never written.
        return false;
    };
    let init = init.trim_start();
    let mut chars = init.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_digit() || matches!(first, '"' | '\'' | '[' | '`') {
        return true;
    }
    if first == '-' && chars.next().is_some_and(|c| c.is_ascii_digit()) {
        return true;
    }
    let word: String = init
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    // `Slots<Int64>` is spelled by a `Slots { .. }`; the head is what a source
    // line can carry.
    let head = ty.split(['<', ' ']).next().unwrap_or(ty);
    word == "true" || word == "false" || word == head
}

/// Classifies the identifier token covering 1-based `(line, col)`, if any. The
/// `.vyx` forward-mapper classifies template tokens with it. It follows
/// [`resolve`]'s precedence, so a colour agrees with hover.
pub fn classify_at(analysis: &Analysis, line: usize, col: usize) -> Option<(SemKind, SemMods)> {
    let tok = analysis
        .tokens
        .iter()
        .find(|t| t.text != "." && t.line == line && col >= t.col && col < t.end_col)?;
    classify_token(analysis, tok)
}

/// One place a declaration is named. `write` marks the declaration itself;
/// every use is a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefRange {
    /// The name as written: an alias, or one a generator derived.
    pub name: String,
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
    pub write: bool,
}

/// Whether `tok` sits in member position, directly after a `.` on its line
/// (`recv.tok`). Such a token names a member, not a binding of that name.
///
/// The test is the preceding token, not a zero-gap column check: `u . age` is
/// the same member access as `u.age`.
fn is_member_position(analysis: &Analysis, tok: &TokenInfo) -> bool {
    let mut prev_dot = false;
    for t in &analysis.tokens {
        if t.line == tok.line && t.col == tok.col && t.end_col == tok.end_col {
            return prev_dot;
        }
        prev_dot = t.text == "." && t.line == tok.line;
    }
    false
}

/// What an identifier stands for: two that [`target_at`] answers alike are
/// references to one thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A binding of the document, by the position of its name.
    Local(usize, usize),
    /// A namespace the document imports.
    Namespace(String),
    /// A declaration. An impl's method is its protocol's: a call through the
    /// bound names both, and one name changes for all of them.
    Declared(Site),
    /// The member `.1` no source declares, on the receiver spelled `.0`.
    Builtin(String, String),
}

impl Target {
    /// The same target as another document names it, `file` being this one's.
    pub fn from(self, file: &str) -> Target {
        match self {
            Target::Declared(s) if s.is_here() => Target::Declared(Site {
                file: Some(file.to_string()),
                ..s
            }),
            other => other,
        }
    }
}

/// What the identifier at the 1-based `(line, col)` stands for, resolved as
/// [`resolve`] resolves it. `None` where it names nothing, or a builtin.
pub fn target_at(analysis: &Analysis, line: usize, col: usize) -> Option<Target> {
    let mut names = analysis.tokens.iter().filter(|t| is_name(t));
    let tok = names.find(|t| t.line == line && col >= t.col && col < t.end_col)?;
    target_of(analysis, tok)
}

/// Whether `t` is an identifier, not a `.` or a `::`.
fn is_name(t: &TokenInfo) -> bool {
    t.text != "." && t.text != "::"
}

fn target_of(analysis: &Analysis, tok: &TokenInfo) -> Option<Target> {
    let symbol = |s: &Symbol, generated: Option<&String>| Site {
        line: s.line,
        col: s.col,
        end_col: s.end_col,
        file: s.file.clone(),
        generated: generated.filter(|_| s.file.is_none()).cloned(),
    };
    let site = match resolve_token(analysis, tok, || Some(()))? {
        Named::Local(b) => return Some(Target::Local(b.line, b.col)),
        Named::Argument(_) => return None,
        Named::Namespace(n) => return Some(Target::Namespace(n.name.clone())),
        Named::Member(()) => {
            let recv = receiver_before_dot(analysis, tok.line, tok.col)?;
            return Some(Target::Builtin(recv.text.clone(), tok.text.clone()));
        }
        Named::NsMember(ns, m) => symbol(m, ns.generated.as_ref()),
        Named::Symbol(s) => symbol(s, None),
        Named::Field(f) => f.site.clone()?,
        Named::Method(m) => m.site.clone()?,
    };
    let method = (analysis.impl_members.iter()).find(|(_, m)| m.site.as_ref() == Some(&site));
    let declared = method.and_then(|(_, m)| {
        (analysis.protocol_members.iter())
            .find(|p| p.protocol == m.protocol && p.completion.label == m.completion.label)?
            .site
            .clone()
    });
    Some(Target::Declared(declared.unwrap_or(site)))
}

/// Every place `analysis`'s document, whose path is `file`, names `target`, in
/// order. `names` are the spellings to look at: the declaration's, and each a
/// generator derived from it. The document's own aliases join them.
pub fn references_to(
    analysis: &Analysis,
    file: &str,
    target: &Target,
    names: &[&str],
) -> Vec<RefRange> {
    let aliases = (analysis.aliased.iter())
        .filter(|(at, _)| target_at(analysis, at.0, at.1).is_some_and(|n| n.from(file) == *target))
        .map(|(_, local)| local.as_str());
    let names: Vec<&str> = names.iter().copied().chain(aliases).collect();
    let spelled = |t: &&TokenInfo| names.contains(&t.text.as_str());
    let short = |t: &TokenInfo| {
        let (of, name) = analysis.short_fields.get(&(t.line, t.col))?;
        let mut fields = analysis.record_fields.iter();
        let f = fields.find(|f| f.of == *of && f.completion.label == *name)?;
        Some(Target::Declared(f.site.clone()?))
    };
    let names_it = |n: Option<Target>| n.is_some_and(|n| n.from(file) == *target);
    let mut refs: Vec<RefRange> = (analysis.tokens.iter().filter(spelled))
        .filter(|t| names_it(target_of(analysis, t)) || names_it(short(t)))
        .map(|t| RefRange {
            name: t.text.clone(),
            line: t.line,
            col: t.col,
            end_col: t.end_col,
            write: declares(analysis, t),
        })
        .collect();
    refs.sort_by_key(|r| (r.line, r.col));
    refs.dedup_by_key(|r| (r.line, r.col));
    refs
}

/// Whether `tok` is where the document declares what it names.
fn declares(analysis: &Analysis, tok: &TokenInfo) -> bool {
    let at = (tok.line, tok.col);
    let site = |s: &Option<Site>| {
        s.as_ref()
            .is_some_and(|s| s.is_here() && (s.line, s.col) == at)
    };
    match resolve_token(analysis, tok, || None::<()>) {
        Some(Named::Local(b)) => (b.line, b.col) == at,
        Some(Named::Symbol(s)) => s.file.is_none() && (s.line, s.col) == at,
        Some(Named::Field(f)) => site(&f.site),
        Some(Named::Method(m)) => site(&m.site),
        _ => false,
    }
}

/// The references in the document to what the 1-based `(line, col)` cursor
/// names. Empty means nothing resolves here; the server sends an empty list,
/// so the editor does not fall back to word-matching.
pub fn references(analysis: &Analysis, line: usize, col: usize) -> Vec<RefRange> {
    let mut names = analysis.tokens.iter().filter(|t| is_name(t));
    let tok = names.find(|t| t.line == line && col >= t.col && col < t.end_col);
    let named = tok.and_then(|t| Some((t, target_of(analysis, t)?)));
    named.map_or_else(Vec::new, |(t, target)| {
        references_to(analysis, "", &target.from(""), &[&t.text])
    })
}

/// The specifier text and its 1-based column range on `line`, quotes
/// excluded, when the 1-based `(line, col)` cursor is inside an import's
/// source string: a plain specifier (`"./store"`) or a string argument of a
/// generator import (`i18n("../strings")`). `None` elsewhere. An import can
/// span lines, so the string belongs to an import when the greatest
/// import-or-declaration line at or above it is an import.
pub fn import_spec_at(
    source: &str,
    line: usize,
    col: usize,
) -> Option<(String, std::ops::Range<usize>)> {
    let toks = lexer::lex(source).ok()?;
    // The string-literal token whose span contains the cursor.
    let (str_line, spec, cols) = toks.iter().find_map(|t| {
        if t.line != line {
            return None;
        }
        if let Tok::Str(s) = &t.tok {
            let start = t.col;
            let end = t.col + s.chars().count() + 2; // + the two quotes
            if col >= start && col <= end {
                return Some((t.line, s.clone(), start + 1..end - 1));
            }
        }
        None
    })?;

    let (program, _errs) = parser::parse_accum(toks);
    // Statement-start lines: every top-level declaration and every import. The
    // greatest one at or above the string's line owns it.
    let mut stmt_lines: Vec<(usize, bool)> = decl_lines(&program)
        .into_iter()
        .map(|l| (l, false))
        .collect();
    for imp in &program.imports {
        stmt_lines.push((imp.line, true));
    }
    stmt_lines.sort_by_key(|(l, _)| *l);
    let is_import = stmt_lines
        .iter()
        .rev()
        .find(|(l, _)| *l <= str_line)
        .map(|(_, is_imp)| *is_imp)
        .unwrap_or(false);
    is_import.then_some((spec, cols))
}

/// Resolves an identifier token to a [`SemKind`] and [`SemMods`] in
/// [`resolve_token`]'s order. Its member is a record field on a typed local
/// receiver, a `property`, as member completion finds it. Builtins come last:
/// free functions colour `macro`, an ambient sum and its cases `type`,
/// method builtins (`push`, `info`) `method`.
fn classify_token(analysis: &Analysis, tok: &TokenInfo) -> Option<(SemKind, SemMods)> {
    let field = || match resolve_receiver_type(analysis, tok.line, tok.col)? {
        Type::Record(fields) => (fields.iter().any(|f| f.name == tok.text)).then_some(()),
        _ => None,
    };
    let plain = SemMods::default();
    match resolve_token(analysis, tok, field) {
        Some(Named::Local(b)) => {
            let kind = match b.kind {
                LocalKind::Param => SemKind::Parameter,
                LocalKind::Let { .. } | LocalKind::ForVar => SemKind::Variable,
            };
            let declaration = b.line == tok.line && b.col == tok.col;
            // The occurrence where an owning value stops being live, a move or a
            // `drop`, is marked so a reader need not infer it.
            let last_use = !declaration
                && (analysis.memory.iter())
                    .any(|m| m.name == b.name && m.line == b.line && m.last_use == Some(tok.line));
            let mods = SemMods {
                declaration,
                readonly: matches!(
                    b.kind,
                    LocalKind::Let { mutable: false } | LocalKind::ForVar
                ),
                default_library: false,
                last_use,
            };
            Some((kind, mods))
        }
        Some(Named::NsMember(_, m)) => {
            let mods = SemMods {
                default_library: is_std_file(&m.file),
                ..plain
            };
            Some((sem_of_symbol_kind(m.kind), mods))
        }
        Some(Named::Field(_) | Named::Member(())) => Some((SemKind::Property, plain)),
        Some(Named::Argument(_)) => Some((SemKind::Parameter, plain)),
        Some(Named::Method(m)) => {
            let site = m.site.as_ref();
            let mods = SemMods {
                declaration: site
                    .is_some_and(|s| s.is_here() && (s.line, s.col) == (tok.line, tok.col)),
                default_library: site.is_some_and(|s| is_std_file(&s.file)),
                ..plain
            };
            Some((SemKind::Method, mods))
        }
        Some(Named::Namespace(_)) => Some((SemKind::Namespace, plain)),
        // Import specifiers get their real kind here, since imported decls are
        // indexed with their file.
        Some(Named::Symbol(s)) => {
            let mods = SemMods {
                declaration: s.file.is_none() && s.line == tok.line && s.col == tok.col,
                readonly: s.kind == SymbolKind::Global && !s.mutable,
                default_library: is_std_file(&s.file),
                last_use: false,
            };
            Some((sem_of_symbol_kind(s.kind), mods))
        }
        None if is_macro_builtin(&tok.text) => Some((SemKind::Macro, mods_default_lib())),
        None if crate::sums::homing(&tok.text).is_some() => {
            Some((SemKind::Type, mods_default_lib()))
        }
        None if builtin_method(&tok.text).is_some() => Some((SemKind::Method, mods_default_lib())),
        None => None,
    }
}

/// `SemMods` with only `default_library` set, the builtin shape.
fn mods_default_lib() -> SemMods {
    SemMods {
        declaration: false,
        readonly: false,
        default_library: true,
        last_use: false,
    }
}

/// A built-in method or function the checker handles inline, such as
/// `Array.push`: a [`crate::prelude::Builtin`] row with hover
/// text, named by its method spelling. It has no definition site.
#[derive(Clone)]
struct BuiltinMethod {
    name: &'static str,
    detail: Cow<'static, str>,
    doc: &'static str,
    /// Its index in [`crate::prelude::builtins`].
    row: usize,
}

/// The receivers a [`BuiltinMethod`] is offered on: the type its home
/// declares it on, or the shapes a row with hover text names.
#[derive(Clone, Copy)]
enum On {
    Owner(&'static str),
    Shapes(&'static [crate::prelude::Shape]),
}

/// Every builtin method a home declares ([`crate::prelude::METHODS`]), then
/// every row with hover text, in the table's order.
fn builtin_methods() -> impl Iterator<Item = (BuiltinMethod, On)> {
    let declared = crate::prelude::METHODS.iter().map(|m| {
        let b = BuiltinMethod {
            name: m.name,
            detail: m.detail.into(),
            doc: m.doc,
            row: m.row,
        };
        (b, On::Owner(m.owner))
    });
    let rows = (crate::prelude::builtins().iter().enumerate()).filter_map(|(row, b)| {
        let (detail, doc) = row_says(b)?;
        let m = BuiltinMethod {
            name: crate::prelude::method_surface(b.name),
            detail: detail.into(),
            doc,
            row,
        };
        Some((m, On::Shapes(b.on)))
    });
    declared.chain(rows)
}

/// Hover text for a built-in call name, if `name` is one: [`resolve`]'s last
/// fallback.
fn builtin_method(name: &str) -> Option<BuiltinMethod> {
    builtin_methods().map(|(m, _)| m).find(|m| m.name == name)
}

/// The built-in methods valid on a receiver of type `ty`, for
/// [`member_completions`].
fn builtin_methods_for(ty: &Type) -> Vec<BuiltinMethod> {
    let (owner, shape) = (crate::prelude::owner_key(ty), crate::prelude::Shape::of(ty));
    // `UInt<N>` declares the methods of `UInt8`, whose text names `UInt8`.
    let sizes = (ty.int_size()).map(|(signed, _)| Type::sized(signed, ast::Norm::param("N")));
    let family = sizes.as_ref().and_then(crate::types::built_in_key);
    builtin_methods()
        .filter_map(|(m, on)| match (on, &sizes) {
            (On::Owner(o), Some(open)) if family == Some(o) && ty.open_int().is_none() => {
                let detail = m.detail.replace("<N: UInt32>", "");
                let detail = detail.replace(&open.to_string(), &ty.to_string()).into();
                Some(BuiltinMethod { detail, ..m })
            }
            (On::Owner(o), _) => (owner == Some(o) || family == Some(o)).then_some(m),
            (On::Shapes(on), _) => shape.is_some_and(|s| on.contains(&s)).then_some(m),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry says something: a blank hover reads as a broken editor.
    #[test]
    fn every_builtin_method_entry_describes_itself() {
        for (b, _) in builtin_methods() {
            assert!(
                b.doc.len() > 10 && b.doc.ends_with('.'),
                "`{}` has no readable doc: {:?}",
                b.name,
                b.doc
            );
        }
    }

    /// A sequence (`UtilityClasses`) string type's alphabet is enumerated;
    /// `class_completions` offers it at the class call's argument, and
    /// `class_token_hover` shows the utility's CSS or "safelisted". A linked
    /// analysis takes the call and the stylesheet from a companion; this one
    /// is given them.
    #[test]
    fn tw_alphabet_completion_and_hover() {
        let src = "type UtilityClass = String where value =~ \"(a-1|a-2|flex)\"\n\
                   type UtilityClasses = String where value =~ \"(a-1|a-2|flex)( (a-1|a-2|flex))*\"\n\
                   fn cls(c: UtilityClasses) -> Int64 { return 0 }\n\
                   fn css() -> String { return \".a-1 {color:red}\\n.flex {display:flex}\" }\n\
                   fn main() -> Int64 { return cls(\"flex a-1\") }\n";
        let mut a = analyze(src);
        a.class_call = "cls".into();
        let program = parser::parse_accum(lexer::lex(src).unwrap()).0;
        a.class_css = string_constant(&program, "css").expect("the stylesheet");
        // The alphabet is enumerated, in any order.
        let (_, alpha) = a
            .sequence_string_types
            .iter()
            .find(|(n, _)| n == "UtilityClasses")
            .expect("UtilityClasses seq");
        for m in ["a-1", "a-2", "flex"] {
            assert!(alpha.iter().any(|s| s == m), "alphabet has {m}: {alpha:?}");
        }
        // A finite type is not a sequence type; the whole-domain path owns it.
        assert!(!a
            .sequence_string_types
            .iter()
            .any(|(n, _)| n == "UtilityClass"));

        // `return cls("flex a-1")` is on line 5.
        let line = 5;
        let col = src.lines().nth(4).unwrap().find("flex a-1").unwrap() + 1 + 1; // inside 'flex'
        let items = class_completions(&a, src, line, col).expect("class completions");
        assert!(items.iter().any(|c| c.label == "flex"));
        assert!(items.iter().any(|c| c.label == "a-2"));

        // Hover on `flex` shows its CSS rule; on `a-1`, its rule too.
        let hv = class_token_hover(&a, src, line, col).expect("hover on class token");
        assert!(hv.contains("display:flex"), "utility CSS: {hv}");
        let col_a1 = src.lines().nth(4).unwrap().find("a-1\")").unwrap() + 1 + 1;
        let hv2 = class_token_hover(&a, src, line, col_a1).expect("hover a-1");
        assert!(hv2.contains("color:red"), "a-1 rule: {hv2}");
    }

    /// `css_rule_for` finds base and variant rules, and `.p-2` is not satisfied
    /// by `.p-20`.
    #[test]
    fn css_rule_lookup() {
        let css = ".p-2 {padding:0.5rem}\n.p-20 {padding:5rem}\n\
                   .md\\:hover\\:bg-x:hover {background:#000}";
        assert_eq!(
            css_rule_for(css, "p-2").as_deref(),
            Some(".p-2 {padding:0.5rem}")
        );
        assert_eq!(
            css_rule_for(css, "p-20").as_deref(),
            Some(".p-20 {padding:5rem}")
        );
        assert_eq!(
            css_rule_for(css, "md:hover:bg-x").as_deref(),
            Some(".md\\:hover\\:bg-x:hover {background:#000}")
        );
        assert_eq!(css_rule_for(css, "missing"), None);
    }

    #[test]
    fn module_state_is_indexed_with_hover_detail() {
        // Globals are in the symbol index. The annotated one shows its
        // type; the unannotated one infers it from its literal.
        let src = "let mut hits = 0\n\
                   let banner: String = \"hi\"\n\
                   fn main() -> Int64 { return hits }";
        let a = analyze(src);
        let hits = a
            .symbols
            .iter()
            .find(|s| s.name == "hits")
            .expect("hits symbol");
        assert_eq!(hits.kind, SymbolKind::Global);
        assert_eq!(hits.detail, "let mut hits: Int64");
        assert_eq!(hits.line, 1);
        assert!(hits.col > 0, "has a name column for go-to-def");

        let banner = a
            .symbols
            .iter()
            .find(|s| s.name == "banner")
            .expect("banner symbol");
        assert_eq!(banner.kind, SymbolKind::Global);
        assert_eq!(banner.detail, "let banner: String");
    }

    #[test]
    fn tests_appear_in_the_symbol_index() {
        // A `test "name"` block is in the outline as a Method with a
        // `test "name"` detail, on its declaration line.
        let src = "test \"adds up\" { assert(1 + 1 == 2) }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        let t = a
            .symbols
            .iter()
            .find(|s| s.name == "adds up")
            .expect("test symbol");
        assert_eq!(t.kind, SymbolKind::Method);
        assert_eq!(t.detail, "test \"adds up\"");
        assert_eq!(t.line, 1);
        assert!(t.col > 0, "anchored at the `test` keyword for go-to");
    }

    #[test]
    fn benches_appear_in_the_symbol_index() {
        // A `bench "name"` block is in the outline like a test.
        let src = "bench \"hot path\" { blackBox(1) }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        let b = a
            .symbols
            .iter()
            .find(|s| s.name == "hot path")
            .expect("bench symbol");
        assert_eq!(b.kind, SymbolKind::Method);
        assert_eq!(b.detail, "bench \"hot path\"");
        assert_eq!(b.line, 1);
        assert!(b.col > 0, "anchored at the `bench` keyword for go-to");
    }

    #[test]
    fn analyze_linked_indexes_an_aliased_import() {
        // An aliased import is indexed under the local name, hover notes its
        // original, and go-to-def points at the foreign decl.
        use crate::loader::{LoadOptions, MapResolver};
        let files: crate::hash::QuickMap<String, String> = [(
            "api.vyrn".to_string(),
            "export fn getUser(id: Int64) -> Int64 { return id }".to_string(),
        )]
        .into_iter()
        .collect();
        let resolver = MapResolver(files);
        let root = "import { getUser as fetchUser } from \"./api\"\n\
                    fn main() -> Int64 { return fetchUser(1) }";
        let a = analyze_linked(root, "main.vyrn", &LoadOptions::default(), &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        let sym = a
            .symbols
            .iter()
            .find(|s| s.name == "fetchUser" && s.file.is_some())
            .expect("aliased import indexed under the local name");
        assert!(
            sym.detail.contains("alias of `getUser`"),
            "hover detail: {}",
            sym.detail
        );
        assert_eq!(
            sym.file.as_deref(),
            Some("api.vyrn"),
            "go-to-def jumps to the source module"
        );
        // The original name is not indexed as an imported symbol.
        assert!(
            !a.symbols
                .iter()
                .any(|s| s.name == "getUser" && s.file.is_some()),
            "original name is hidden by the alias"
        );
    }

    #[test]
    fn an_imported_name_indexes_the_module_it_came_from() {
        // `z` imports another module's `pick`, so the linker renames one of
        // the two; the root's `pick` is still `n`'s.
        use crate::loader::{LoadOptions, MapResolver};
        let files = [
            (
                "n.vyrn",
                "/// N pick.\nexport fn pick() -> Int64 { return 1 }",
            ),
            (
                "m.vyrn",
                "/// M pick.\nexport fn pick() -> Int64 { return 2 }",
            ),
            (
                "z.vyrn",
                "import * as nn from \"./n\"\nimport { pick } from \"./m\"\n\
                 export fn zed() -> Int64 { return nn.pick() * 10 + pick() }",
            ),
        ];
        let files = files.map(|(k, v)| (k.to_string(), v.to_string()));
        let resolver = MapResolver(files.into_iter().collect());
        let root = "import { pick } from \"./n\"\nimport { zed } from \"./z\"\n\
                    fn main() -> Int64 { return pick() + zed() }";
        let a = analyze_linked(root, "main.vyrn", &LoadOptions::default(), &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        let pick = |s: &&Symbol| s.name == "pick" && s.file.is_some();
        let picks: Vec<_> = (a.symbols.iter().filter(pick))
            .map(|s| (s.file.as_deref(), s.doc.as_deref(), &*s.detail))
            .collect();
        let detail = "fn pick() -> Int64";
        assert_eq!(picks, [(Some("n.vyrn"), Some("N pick."), detail)]);
    }

    #[test]
    fn a_name_after_a_block_is_the_outer_binding() {
        let src = "fn helper() -> Int64 { return 7 }\n\
                   fn main() -> Int64 {\n\
                   let mut x = 1\n\
                   if x > 0 {\n\
                   let x = \"s\"\n\
                   let helper = 3\n\
                   print(x)\n\
                   print(\"\\{helper}\")\n\
                   }\n\
                   x = x + helper()\n\
                   return x\n\
                   }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        for col in [1, 5] {
            let r = resolve(&a, 10, col).expect("`x` resolves");
            assert_eq!((r.kind, r.target_line), (SymbolKind::Local, 3), "col {col}");
        }
        let r = resolve(&a, 10, 9).expect("`helper` resolves");
        assert_eq!((r.kind, r.target_line), (SymbolKind::Function, 1));
    }

    #[test]
    fn an_imported_impl_binds_nothing_in_the_root() {
        use crate::loader::{LoadOptions, MapResolver};
        let api = "export type Box = { export n: Int64 }\n\
                   protocol Size {\n\
                   fn size(self) -> Int64\n\
                   }\n\
                   impl Size for Box {\n\
                   fn size(self) -> Int64 {\n\
                   let stray = self.n\n\
                   return stray\n\
                   }\n\
                   }";
        let resolver = MapResolver(
            [("api.vyrn".to_string(), api.to_string())]
                .into_iter()
                .collect(),
        );
        let root = "import { Box } from \"./api\"\nfn main() -> Int64 { return 0 }";
        let a = analyze_linked(root, "main.vyrn", &LoadOptions::default(), &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        assert!(
            !a.locals.iter().any(|b| b.name == "stray"),
            "{:?}",
            a.locals
        );
    }

    #[test]
    fn a_types_impl_completes_hovers_and_jumps_after_the_type_and_a_value() {
        use crate::loader::{LoadOptions, MapResolver};
        let api = "export type Box = { export n: Int64 }\n\
                   impl Box {\n\
                   fn area(self) -> Int64 { return self.n }\n\
                   }";
        let resolver = MapResolver(
            [("api.vyrn".to_string(), api.to_string())]
                .into_iter()
                .collect(),
        );
        let root = "import { Box } from \"./api\"\n\
                    fn main() -> Int64 {\n\
                    \x20   let b = Box { n: 1 }\n\
                    \x20   return b.area() + Box.area(b)\n\
                    }";
        let a = analyze_linked(root, "main.vyrn", &LoadOptions::default(), &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        for col in [14, 27] {
            let labels: Vec<String> = (member_completions(&a, 4, col).into_iter())
                .map(|c| c.label)
                .collect();
            assert!(labels.iter().any(|l| l == "area"), "col {col}: {labels:?}");
            let r = resolve(&a, 4, col).expect("`area` resolves");
            assert_eq!(
                (r.target_file.as_deref(), r.target_line),
                (Some("api.vyrn"), 3)
            );
        }
    }

    #[test]
    fn a_narrowed_type_has_its_own_members_and_its_bases() {
        use crate::loader::LoadOptions;
        let root = "protocol Label { fn label(self) -> String }\n\
                    impl Label for String { fn label(self) -> String { return \"\" } }\n\
                    type Tone = String where value =~ \"soft|solid\"\n\
                    impl Tone { fn trim(self) -> String { return \"\" } }\n\
                    fn main() -> Int64 {\n\
                    \x20   let c: Tone = \"soft\"\n\
                    \x20   return if c.startsWith(\"s\") { c.byteLength } else { 0 }\n\
                    }";
        let opts = LoadOptions {
            std_root: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../../std").into()),
            ..Default::default()
        };
        let resolver = crate::loader::DiskResolver;
        let a = analyze_linked(root, "main.vyrn", &opts, &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);
        let labels: Vec<String> = (member_completions(&a, 7, 19).into_iter())
            .map(|c| c.label)
            .collect();
        for want in ["startsWith", "replace", "byteLength", "label", "trim"] {
            let n = labels.iter().filter(|l| *l == want).count();
            assert_eq!(n, 1, "{want}: {labels:?}");
        }
        assert!(resolve(&a, 7, 19).is_some(), "`startsWith` has a hover");
    }

    #[test]
    fn a_namespace_offers_an_export_to_member_only_to_a_module_it_names() {
        use crate::loader::{LoadOptions, MapResolver};
        let api = "export to \"./friend\" fn inner() -> Int64 { return 1 }\n\
                   export fn outer() -> Int64 { return 2 }";
        let resolver = MapResolver(
            [("api.vyrn".to_string(), api.to_string())]
                .into_iter()
                .collect(),
        );
        let root = "import * as api from \"./api\"\nfn main() -> Int64 { return api.outer() }";
        let members = |path: &str| {
            let a = analyze_linked(root, path, &LoadOptions::default(), &resolver, None);
            let ns = a
                .namespaces
                .into_iter()
                .find(|n| n.name == "api")
                .expect("indexed");
            ns.members.into_iter().map(|m| m.name).collect::<Vec<_>>()
        };
        assert_eq!(members("main.vyrn"), ["outer"]);
        assert_eq!(members("friend.vyrn"), ["inner", "outer"]);
    }

    #[test]
    fn analyze_linked_indexes_namespace_members() {
        // `import * as ns` indexes the module's exports for `ns.` completion and
        // `ns.member` hover and go-to-definition.
        use crate::loader::{LoadOptions, MapResolver};
        let files: crate::hash::QuickMap<String, String> = [(
            "api.vyrn".to_string(),
            "export type User = { export id: Int64 }\n\
             export fn getUser(id: Int64) -> User { return User { id: id } }"
                .to_string(),
        )]
        .into_iter()
        .collect();
        let resolver = MapResolver(files);
        let root = "import * as api from \"./api\"\n\
                    fn main() -> Int64 { let u = api.getUser(1) return u.id }";
        let a = analyze_linked(root, "main.vyrn", &LoadOptions::default(), &resolver, None);
        assert!(a.diagnostics.is_empty(), "diags: {:?}", a.diagnostics);

        // The namespace binding and its members are recorded.
        let nsi = a
            .namespaces
            .iter()
            .find(|n| n.name == "api")
            .expect("namespace `api` indexed");
        assert!(
            nsi.members.iter().any(|m| m.name == "getUser"),
            "getUser member"
        );
        assert!(nsi.members.iter().any(|m| m.name == "User"), "User member");

        // Columns are 1-based; line 2 is the `fn main` body.
        let body = root.lines().nth(1).unwrap();
        let getuser_col = body.find("getUser").unwrap() + 1;

        // Completion at the `getUser` member position offers the module's exports.
        let comps = member_completions(&a, 2, getuser_col);
        assert!(
            comps.iter().any(|c| c.label == "getUser"),
            "completions: {comps:?}"
        );
        assert!(
            comps
                .iter()
                .all(|c| c.detail.contains("via namespace `api`")),
            "via-namespace note"
        );

        // Go-to-definition on the `getUser` in `api.getUser` jumps into api.vyrn.
        let r = resolve(&a, 2, getuser_col).expect("resolve api.getUser");
        assert_eq!(r.name, "getUser");
        assert_eq!(
            r.target_file.as_deref(),
            Some("api.vyrn"),
            "cross-file go-to-def"
        );
        assert!(
            r.hover.contains("via namespace `api`"),
            "hover note: {}",
            r.hover
        );

        // Hovering the `api` binding shows the namespace hover (not a value).
        let acol = body.find("api.").unwrap() + 1;
        let rn = resolve(&a, 2, acol).expect("resolve namespace name");
        assert!(
            rn.hover.contains("namespace `api`"),
            "namespace hover: {}",
            rn.hover
        );
    }

    #[test]
    fn map_receiver_completes_its_method_surface() {
        // `.` on a Map-typed local offers `has`/`remove`/`keys` and `length`.
        let src = "fn main() -> Int64 {\n\
                   let mut m: Map<String, Int64> = [:]\n\
                   let x = m.has(\"a\")\n\
                   return 0 }";
        let a = analyze(src);
        let line = src.lines().nth(2).unwrap();
        // Cursor just after `m.` (1-based column).
        let col = line.find("m.").unwrap() + 3;
        let comps = member_completions(&a, 3, col);
        let labels: Vec<&str> = comps.iter().map(|c| c.label.as_str()).collect();
        for want in ["has", "remove", "keys", "length"] {
            assert!(labels.contains(&want), "expected `{want}` in {labels:?}");
        }
        // Array-only shrinking ops are NOT offered on a Map.
        assert!(
            !labels.contains(&"pop"),
            "map must not offer `pop`: {labels:?}"
        );
    }

    /// `copy` completes on a receiver that owns heap, and its hover
    /// states the rule.
    #[test]
    fn copy_completes_and_hovers_on_an_owning_receiver() {
        let src = "fn main() -> Int64 {\n\
                   let s = \"a\" + \"b\"\n\
                   let t = s.copy()\n\
                   return t.byteLength }";
        let a = analyze(src);
        let line = src.lines().nth(2).unwrap();
        let col = line.find("s.").unwrap() + 3;
        let labels: Vec<String> = member_completions(&a, 3, col)
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert!(labels.iter().any(|l| l == "copy"), "{labels:?}");
        let hover = builtin_method("copy").expect("`copy` hovers").doc;
        assert!(
            hover.contains("A second value equal to this one"),
            "{hover}"
        );
        // A scalar receiver does not offer it: there it is the identity.
        let scalar = "fn main() -> Int64 {\n\
                      let n = 5\n\
                      let m = n.toString()\n\
                      return 0 }";
        let a2 = analyze(scalar);
        let l2 = scalar.lines().nth(2).unwrap();
        let c2 = l2.find("n.").unwrap() + 3;
        let labels2: Vec<String> = member_completions(&a2, 3, c2)
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert!(!labels2.iter().any(|l| l == "copy"), "{labels2:?}");
    }

    /// The hover of what the compiler supplies, a length, a member and a type, is its
    /// signature as code and its doc as prose under it.
    #[test]
    fn a_builtin_hovers_as_a_signature_and_a_sentence() {
        let src = "fn f(s: String, xs: Array<Int64>, m: Map<String, Int64>) -> Bool {\n\
                   return s.byteLength == xs.length && m.has(s)\n\
                   }\n";
        let a = analyze(src);
        let line = src.lines().nth(1).unwrap();
        for (word, code, doc) in [
            ("byteLength", "byteLength: Int64", "How many bytes"),
            ("length", "length: Int64", "How many elements"),
            ("has", "fn has(self, k: Key) -> Bool", "Whether the map has"),
        ] {
            let col = line.find(&format!(".{word}")).unwrap() + 2;
            let r = resolve(&a, 2, col).expect(word);
            assert_eq!(r.signature.as_deref(), Some(code));
            assert!(r.doc.starts_with(doc) && !r.doc.contains('\n'), "{}", r.doc);
        }
        let byte = resolve(&analyze("fn f(b: UInt8) -> Int16 { return 0 }\n"), 1, 9);
        assert_eq!(byte.expect("UInt8").doc, "A whole number from 0 to 255.");
    }

    /// `UInt<N>` declares `clz` once; each size is offered it under its own name.
    #[test]
    fn an_integer_is_offered_its_methods_by_its_own_name() {
        for (ty, at) in [("Int64", ""), ("UInt8", ""), ("UInt<N>", "<N: UInt32>")] {
            let src = format!("fn f{at}(n: {ty}) -> {ty} {{\n    return n.clz()\n}}\n");
            let found = member_completions(&analyze(&src), 2, 14);
            let clz = found.iter().find(|c| c.label == "clz").expect("offered");
            let want = format!("fn {ty}.clz{at}(self: {ty}) -> {ty}");
            assert_eq!(clz.detail, want);
        }
    }

    const TRANSKEY: &str =
        "type TransKey = String where value =~ \"nav\\\\.(home|about)\\\\.label\"\n";

    #[test]
    fn finite_string_type_is_enumerated_in_analysis() {
        let a = analyze(&format!("{TRANSKEY}fn main() -> Int64 {{ return 0 }}"));
        let (_, domain) = a
            .finite_string_types
            .iter()
            .find(|(n, _)| n == "TransKey")
            .expect("TransKey enumerated");
        assert_eq!(
            domain,
            &vec!["nav.about.label".to_string(), "nav.home.label".to_string()]
        );
    }

    #[test]
    fn string_literal_completion_at_a_call_argument() {
        let src = format!(
            "{TRANSKEY}fn t(key: TransKey) -> Int64 {{ return 0 }}\n\
             fn main() -> Int64 {{ return t(\"\") }}"
        );
        // The `""` opens at col 31 on line 3; the cursor is at col 32.
        let items = string_literal_completions(&analyze(&src), &src, 3, 32);
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["nav.about.label", "nav.home.label"]);
    }

    #[test]
    fn string_literal_completion_at_an_annotated_let() {
        let src = format!("{TRANSKEY}fn main() -> Int64 {{ let k: TransKey = \"\"  return 0 }}");
        // Line 2: the `""` opens at col 40.
        let items = string_literal_completions(&analyze(&src), &src, 2, 41);
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["nav.about.label", "nav.home.label"]);
    }

    #[test]
    fn over_cap_or_infinite_type_offers_nothing() {
        // An infinite regex string type is never enumerated, so it offers no
        // completions.
        let src = "type Any = String where value =~ \"[a-z]+\"\n\
                   fn f(x: Any) -> Int64 { return 0 }\n\
                   fn main() -> Int64 { return f(\"\") }";
        let a = analyze(src);
        assert!(a.finite_string_types.iter().all(|(n, _)| n != "Any"));
        assert!(string_literal_completions(&a, src, 3, 32).is_empty());
    }

    #[test]
    fn string_literal_completion_outside_a_typed_context_is_empty() {
        // A plain `String` argument has no finite domain.
        let src = format!(
            "{TRANSKEY}fn g(s: String) -> Int64 {{ return 0 }}\n\
             fn main() -> Int64 {{ return g(\"\") }}"
        );
        assert!(string_literal_completions(&analyze(&src), &src, 3, 32).is_empty());
    }

    #[test]
    fn module_doc_lists_only_exports_in_declaration_order() {
        let src = "export fn b() -> Int64 { return 0 }\n\
                   fn priv() -> Int64 { return 0 }\n\
                   export type A = { x: Int64 }\n";
        let d = module_doc(src);
        let names: Vec<&str> = d.exports.iter().map(|e| e.name.as_str()).collect();
        // `priv` is not exported; the order follows source lines.
        assert_eq!(names, ["b", "A"]);
        assert_eq!(d.exports[0].signature, "fn b() -> Int64");
        assert_eq!(d.exports[1].signature, "type A = { x: Int64 }");
    }

    #[test]
    fn module_doc_leaves_out_what_only_named_modules_import() {
        let src = "export to \"./a\" type W = { x: Int64 }\n\
                   impl W { fn open(self) -> Int64 { return self.x } }\n";
        let d = module_doc(src);
        assert!(d.exports.is_empty());
        let d = module_doc(&src.replace("export to \"./a\"", "export"));
        assert_eq!(d.exports.len(), 2);
    }

    #[test]
    fn module_doc_states_each_exported_theorem_and_each_law() {
        let src = "theorem hidden(a: Nat) where a == a { rfl }\n\
                   /// The proof.\n\
                   export theorem flip<T: Eq>(a: T, b: T)\n\
                   where (a == b)\n  ==> b == a { simp }\n\
                   export protocol P: Eq {\n\
                   theorem same(a: Self) where a.eq(a) == true\n\
                   }\n";
        let d = module_doc(src);
        let said: Vec<&str> = d.exports.iter().map(|e| e.signature.as_str()).collect();
        assert_eq!(
            said,
            [
                "theorem flip<T: Eq>(a: T, b: T) where (a == b) ==> b == a",
                "protocol P"
            ]
        );
        assert_eq!(d.exports[0].doc.as_deref(), Some("The proof."));
        let law = "theorem same(a: Self) where a.eq(a) == true".to_string();
        assert_eq!(d.exports[1].members, [(law, String::new())]);
    }

    #[test]
    fn module_doc_leaves_out_an_export_to_declaration() {
        let src = "export to \"./editor\" fn helper() -> Int64 { return 0 }\n\
                   export fn api() -> Int64 { return 0 }\n";
        let names: Vec<String> = module_doc(src)
            .exports
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["api"]);
    }

    #[test]
    fn a_mut_fn_shows_its_marker_in_the_signature() {
        // The marker decides whether a projection calls the procedure a
        // mutation, so hover and `vyrn doc` show it.
        let src = "export mut fn create(x: Int64) -> Int64 { return x }\n\
                   export fn read() -> Int64 { return 0 }\n";
        let d = module_doc(src);
        assert_eq!(d.exports[0].signature, "mut fn create(x: Int64) -> Int64");
        assert_eq!(d.exports[1].signature, "fn read() -> Int64");
    }

    #[test]
    fn a_result_clause_shows_in_the_signature() {
        // A caller assumes the clause, so hover, completion and `vyrn doc`
        // show it after the result type.
        let src = "export fn clamp(n: Int64, hi: Int64) -> Int64 where value <= hi { return 0 }\n";
        let d = module_doc(src);
        assert_eq!(
            d.exports[0].signature,
            "fn clamp(n: Int64, hi: Int64) -> Int64 where value <= hi"
        );
    }

    #[test]
    fn module_doc_attaches_a_declaration_doc_but_not_a_detached_one() {
        // A `///` directly above a decl attaches; one split off by a blank line
        // does not, so `area` carries no doc.
        let src = "/// attaches to foo\n\
                   export fn foo() -> Int64 { return 0 }\n\
                   \n\
                   /// detached from area by a blank line\n\
                   \n\
                   export fn area() -> Int64 { return 0 }\n";
        let d = module_doc(src);
        assert_eq!(d.exports[0].doc.as_deref(), Some("attaches to foo"));
        assert_eq!(d.exports[1].doc, None);
    }

    #[test]
    fn module_doc_carries_documented_protocol_methods_only() {
        let src = "/// the protocol\n\
                   export protocol P {\n\
                   /// what show does\n\
                   fn show(self) -> String\n\
                   fn debug(self) -> String\n\
                   }\n";
        let d = module_doc(src);
        assert_eq!(d.exports[0].doc.as_deref(), Some("the protocol"));
        assert_eq!(
            d.exports[0].members,
            vec![(
                "fn show(self) -> String".to_string(),
                "what show does".to_string()
            )]
        );
    }

    /// A proposition reads as its declaration, each rule with its whole claim.
    #[test]
    fn a_proposition_shows_its_rules() {
        let src = "import { Nat, Zero, Succ } from \"std/logic\"\n\
                   /// what it says\n\
                   export type R(a: Nat, b: Nat) -> Prop = {\n\
                   Here(n: Nat) where R(n, n),\n\
                   Next(m: Nat, n: Nat) where R(m, n) ==> !(m == n) ==> R(m, Succ(n)),\n\
                   All where (forall x: Nat, R(x, x)) ==> R(Zero, Zero),\n\
                   }\n";
        let d = module_doc(src);
        assert_eq!(d.exports[0].doc.as_deref(), Some("what it says"));
        assert_eq!(
            d.exports[0].signature,
            "type R(a: Nat, b: Nat) -> Prop = { Here(n: Nat) where R(n, n), \
             Next(m: Nat, n: Nat) where R(m, n) ==> (!(m == n)) ==> R(m, Succ(n)), \
             All where (forall x: Nat, R(x, x)) ==> R(Zero, Zero) }"
        );
    }

    /// A protocol method's symbol carries its `///`, as a free function's does.
    #[test]
    fn a_protocol_method_symbol_carries_its_doc() {
        let src = "export protocol P {\n\
                   /// what show does\n\
                   fn show(self) -> String\n\
                   }\n";
        let a = analyze(src);
        let m = a.symbols.iter().find(|s| s.name == "show").unwrap();
        assert_eq!(m.kind, SymbolKind::Method);
        assert_eq!(m.doc.as_deref(), Some("what show does"));
    }

    /// A call site (`r.show()`) resolves through the impl, which has no `///`;
    /// the hover shows the protocol signature's doc.
    #[test]
    fn hovering_a_method_call_shows_the_protocol_signatures_doc() {
        let src = "type R = { x: Int64 }\n\
protocol P {\n\
/// what show does\n\
fn show(self) -> String\n\
}\n\
impl P for R {\n\
fn show(self) -> String { return \"r\" }\n\
}\n\
fn main() -> Int64 {\n\
let r = R { x: 1 }\n\
let s = r.show()\n\
return 0\n\
}\n";
        let a = analyze(src);
        let r = resolve(&a, 11, 11).expect("show at (11,11) should resolve");
        assert_eq!(r.hover, "fn show(self: R) -> String\n\nwhat show does");
        // Go-to-definition still lands on the impl, not the signature.
        assert_eq!(r.target_line, 7);
    }

    /// A projection of a type's own `impl` completes, hovers and is documented as its other
    /// functions are.
    #[test]
    fn a_projection_of_a_type_is_one_of_its_functions() {
        let src = "export type Parts = { size: Int64 }\n\
export type Model = { inner: Parts }\n\
impl Model {\n\
/// the parts\n\
fn parts(self) -> read Parts { return self.inner }\n\
}\n\
fn main() -> Int64 {\n\
let m = Model { inner: Parts { size: 1 } }\n\
return m.parts().size\n\
}\n";
        let want = "fn Model.parts(self: Model) -> read Parts";
        let a = analyze(src);
        let r = resolve(&a, 9, 11).expect("parts at (9,11) resolves");
        assert_eq!(r.hover, format!("{want}\n\nthe parts"));
        assert_eq!(r.target_line, 5);
        let found = member_completions(&a, 9, 10);
        let found = found.iter().filter(|c| c.label == "parts");
        assert_eq!(found.map(|c| &c.detail).collect::<Vec<_>>(), [want]);
        let doc = module_doc(src);
        assert!(doc.exports.iter().any(|e| e.signature == want));
    }

    #[test]
    fn module_doc_header_is_the_detached_leading_block() {
        // A leading block split from the first decl by a blank line is the file
        // header; without the gap it belongs to the declaration.
        let detached = "/// file header\n\
                        /// second line\n\
                        \n\
                        export fn f() -> Int64 { return 0 }\n";
        let d = module_doc(detached);
        assert_eq!(d.header_doc.as_deref(), Some("file header\nsecond line"));
        assert_eq!(d.exports[0].doc, None);

        let attached = "/// belongs to f\n\
                        export fn f() -> Int64 { return 0 }\n";
        let d = module_doc(attached);
        assert_eq!(d.header_doc, None);
        assert_eq!(d.exports[0].doc.as_deref(), Some("belongs to f"));
    }

    #[test]
    fn module_doc_preserves_a_fenced_block_verbatim() {
        let src = "/// A diagram.\n\
                   ///\n\
                   /// ```mermaid\n\
                   /// flowchart LR\n\
                   ///   a --> b\n\
                   /// ```\n\
                   export fn f() -> Int64 { return 0 }\n";
        let d = module_doc(src);
        assert_eq!(
            d.exports[0].doc.as_deref(),
            Some("A diagram.\n\n```mermaid\nflowchart LR\n  a --> b\n```")
        );
    }

    /// One body with every memory outcome a binding can have.
    const MEM_SRC: &str = r#"fn take(s: consume String) -> Int64 { return 1 }
fn main() -> Int64 {
    let a = "x" + "y"
    let n = take(a)
    let b = "p" + "q"
    let c = b.copy()
    drop c
    print(b)
    return n
}
"#;

    /// `MEM_SRC`'s memory answers, as the core states them. This crate installs
    /// no placer, so the tests here check only the adapter: given these answers,
    /// what the editor shows. `vyrn-lsp`'s suite and `tests/all/memory.rs` check
    /// the answers end to end.
    fn mem_notes() -> Vec<MemoryNote> {
        vec![
            MemoryNote {
                name: "a".into(),
                line: 3,
                text: "moved at line 4 into `take(..)`".into(),
                last_use: Some(4),
                moved_into: Some("`take(..)`".into()),
            },
            MemoryNote {
                name: "b".into(),
                line: 5,
                text: "reclaimed at block exit \u{2014} freeing the array buffer".into(),
                last_use: None,
                moved_into: None,
            },
            MemoryNote {
                name: "c".into(),
                line: 6,
                text: "reclaimed by `drop` at line 7".into(),
                last_use: Some(7),
                moved_into: None,
            },
        ]
    }

    /// `MEM_SRC` analysed, with the core's answers filled in.
    fn mem_analysis() -> Analysis {
        let mut a = analyze(MEM_SRC);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        a.memory = mem_notes();
        a
    }

    #[test]
    fn a_waiting_function_hovers_as_waiting() {
        let mut a =
            analyze("fn pause() {\n}\nfn main() -> Int64 {\n    pause()\n    return 0\n}\n");
        a.waits = vec!["pause".to_string()];
        let r = resolve(&a, 4, 5).expect("pause resolves");
        assert!(
            r.hover.contains("waits: each call of it is marked `await`"),
            "{}",
            r.hover
        );
    }

    #[test]
    fn an_any_protocol_hovers_with_its_limits_and_completes_its_members() {
        let src = "\
protocol Area {
    /// The covered surface.
    fn area(self) -> Int64
}
type Dot = { n: Int64 }
impl Area for Dot { fn area(self) -> Int64 { return self.n } }
fn total(shape: any Area) -> Int64 {
    return shape.area()
}
fn main() -> Int64 {
    let shapes: Array<any Area> = [Dot { n: 1 }]
    return total(Dot { n: 2 }) + shapes.length
}
";
        let refused = "`==` is refused: two of them may hold values of different types. Instead, \
                       compare what `Area` declares, `a.area() == b.area()`, or write \
                       `impl Eq for any Area`.";
        let a = analyze(src);
        // The word, the protocol after it, a value and a list of them.
        for (line, col) in [(7, 17), (7, 21), (8, 12), (11, 9)] {
            let r = resolve(&a, line, col).expect("resolves");
            assert!(r.hover.contains(refused), "{line}:{col}: {}", r.hover);
            assert!(r.hover.contains("it has no JSON form"), "{}", r.hover);
        }
        // The protocol's own name jumps to it; elsewhere it says nothing of `any`.
        assert_eq!(resolve(&a, 7, 21).expect("resolves").target_line, 1);
        assert!(!resolve(&a, 6, 6).expect("resolves").hover.contains("any"));
        let members = member_completions(&a, 8, 18);
        assert_eq!(members.iter().filter(|c| c.label == "area").count(), 1);

        let eq = "impl Eq for any Area {\n    fn eq(self, other: any Area) -> Bool \
                  { return self.area() == other.area() }\n}\n";
        let r = analyze(&format!("{src}{eq}"));
        let r = resolve(&r, 7, 17).expect("resolves");
        assert!(
            r.hover
                .contains("`==` and `!=` run `impl Eq for any Area`."),
            "{}",
            r.hover
        );
    }

    #[test]
    fn a_binding_hover_carries_its_memory_answer() {
        let a = mem_analysis();
        // The `a` in `let a = ..` on line 3.
        let r = resolve(&a, 3, 9).expect("a resolves");
        assert!(
            r.hover.contains("memory: moved at line 4 into `take(..)`"),
            "{}",
            r.hover
        );
    }

    #[test]
    fn a_join_of_validated_types_hovers_as_their_union() {
        let a = analyze(
            "type Port = Int64 where value >= 1
type Age = Int64 where value >= 18
             fn main() -> Int64 {
    let x = if true { Port(1) } else { Age(30) }
    return x
}
",
        );
        let r = resolve(&a, 4, 9).expect("x resolves");
        assert!(r.hover.contains("x: Port | Age"), "{}", r.hover);
    }

    #[test]
    fn a_written_union_hovers_as_written() {
        let a = analyze(
            "type Port = Int64 where value >= 1
type Age = Int64 where value >= 18
fn main() -> Int64 {
    let y: Port | Age = 20
    return y
}
",
        );
        let r = resolve(&a, 4, 9).expect("y resolves");
        assert!(r.hover.contains("y: Port | Age"), "{}", r.hover);
    }

    #[test]
    fn a_type_hovers_with_the_limit_of_its_declaration() {
        let a = analyze(
            "type Ring<T, N: UInt32> = { v: Array<T, N> } where sizeOf<T>() * N <= 64
fn f(r: Ring<Int8, 4>, v: Simd<Float32, 4>, n: Int<8>) -> Int64 {
    return 0
}
",
        );
        for (col, limit) in [
            (9, "where sizeOf<T>() * N <= 64"),
            (27, "where sizeOf<T>() * N == 16 || "),
            (48, "where N == 8 || N == 16 || "),
        ] {
            let r = resolve(&a, 2, col).expect("a type resolves");
            assert!(r.hover.contains(limit), "{col}: {}", r.hover);
        }
    }

    #[test]
    fn a_move_gets_an_inlay_hint_where_the_value_goes() {
        let a = mem_analysis();
        let hints = inlay_hints(&a);
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!(hints[0].line, 4);
        assert_eq!(hints[0].label, "moved into take(..)");
    }

    #[test]
    fn the_last_use_of_an_owning_binding_is_marked() {
        let a = mem_analysis();
        let marked: Vec<(usize, usize)> = semantic_tokens(&a)
            .into_iter()
            .filter(|t| t.mods.last_use)
            .map(|t| (t.line, t.col))
            .collect();
        // The `a` handed to `take` (line 4) and the `c` a `drop` takes (line 7).
        // A declaration is never the last use, and `b` lives to block exit.
        assert_eq!(marked.len(), 2, "{marked:?}");
        assert_eq!(marked[0].0, 4);
        assert_eq!(marked[1].0, 7);
    }

    #[test]
    fn a_document_that_does_not_check_gets_no_memory_answer() {
        // No memory answer for a body the checker refused.
        let a = analyze("fn main() -> Int64 { let s = nope() return 0 }");
        assert!(!a.diagnostics.is_empty());
        assert!(a.memory.is_empty());
    }

    #[test]
    fn a_member_token_hover_and_classify_answer_for_the_field_not_a_local() {
        // `u.age` is a field access although a local `age` shadows the name, so
        // hover and classification answer for the field.
        let src = "type User = { export age: Int64 }\n\
                   fn f(u: User) -> Int64 {\n\
                   \x20   let age = 3\n\
                   \x20   return u.age\n\
                   }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        // Line 4, cursor on `age` in `u.age`.
        let col = src.lines().nth(3).unwrap().find("u.age").unwrap() + 1 + 2;
        let r = resolve(&a, 4, col).expect("field access resolves");
        assert_eq!(r.kind, SymbolKind::Field, "{}", r.hover);
        assert!(
            !r.hover.starts_with("let age"),
            "member captured by the same-named local: {}",
            r.hover
        );
        // Classification agrees: Property, not Variable.
        let (kind, _) = classify_at(&a, 4, col).expect("classifies");
        assert_eq!(kind, SemKind::Property);
        // Control: a plain use of the local still resolves to it.
        let lcol = src.lines().nth(2).unwrap().find("age").unwrap() + 1;
        let r = resolve(&a, 3, lcol).expect("local resolves");
        assert_eq!(r.kind, SymbolKind::Local);
    }

    #[test]
    fn a_reserved_word_that_names_a_field_resolves_to_it() {
        let src = "type A = { type: Int64 }\n\
                   fn f(a: A) -> Int64 { return a.type }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let col = src.lines().nth(1).unwrap().find("a.type").unwrap() + 3;
        let r = resolve(&a, 2, col).expect("the field resolves");
        assert_eq!(r.kind, SymbolKind::Field, "{}", r.hover);
        let kind = |line, col| classify_at(&a, line, col).map(|c| c.0);
        assert_eq!(kind(2, col), Some(SemKind::Property));
        assert_eq!(kind(1, 12), Some(SemKind::Property));
    }

    /// A field's and a variant's `///` show where each is used.
    #[test]
    fn a_member_shows_its_own_doc() {
        let src = "type User = {\n    /// In years.\n    age: Int64,\n}\n\
                   /// Loud.\ntype High = {}\ntype Low = {}\ntype Tone = High | Low\n\
                   fn f(u: User) -> Int64 { return u.age }\n\
                   fn g() -> Tone { return High }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        for (line, at, doc) in [(9, "age }", "In years."), (10, "High", "Loud.")] {
            let col = src.lines().nth(line - 1).unwrap().find(at).unwrap() + 1;
            let r = resolve(&a, line, col).expect("resolves");
            assert!(r.hover.contains(doc), "{}", r.hover);
        }
    }

    /// The name before an argument is the parameter of the call, whatever local or
    /// function has the same name.
    #[test]
    fn an_argument_name_is_the_parameter_it_names() {
        let src = "fn size(wide: Int64, high: Int64 = 2) -> Int64 { return wide * high }\n\
                   fn wide() -> Int64 { return 3 }\n\
                   fn main() -> Int64 {\n    let high = 5\n\
                   return size(high: high, wide: wide())\n}";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let text = src.lines().nth(4).unwrap();
        let of = |at: &str| {
            let col = text.find(at).unwrap() + 1;
            let r = resolve(&a, 5, col).expect("resolves");
            (r.target_line, r.target_col, r.hover)
        };
        let named = of("high: high");
        assert_eq!((named.0, named.1), (1, 22), "{}", named.2);
        assert!(named.2.starts_with("high: Int64"), "{}", named.2);
        assert_eq!(of("high,").0, 4);
        assert_eq!(of("wide: ").1, 9);
        assert_eq!(of("wide()").0, 2);
        let kind = |at: &str| classify_at(&a, 5, text.find(at).unwrap() + 1).unwrap().0;
        assert_eq!(kind("wide: "), SemKind::Parameter);
        assert_eq!(references(&a, 1, 9).len(), 3);
        assert_eq!(references(&a, 2, 4).len(), 2);
    }

    /// `u . age` with spaces is the same member access, so it classifies as the
    /// field too: the test is that the preceding token is a dot.
    #[test]
    fn a_spaced_member_access_is_still_member_position() {
        let src = "type User = { export age: Int64 }\n\
                   fn f(u: User) -> Int64 {\n\
                   \x20   let age = 3\n\
                   \x20   return u . age\n\
                   }\n\
                   fn main() -> Int64 { return 0 }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        // Line 4, cursor on the `age` spelled after `u . `.
        let col = src.lines().nth(3).unwrap().find(". age").unwrap() + 3;
        let r = resolve(&a, 4, col).expect("spaced access resolves");
        assert_eq!(r.kind, SymbolKind::Field, "{}", r.hover);
        let (kind, _) = classify_at(&a, 4, col).expect("classifies");
        assert_eq!(kind, SemKind::Property);
    }

    #[test]
    fn match_arm_binders_are_indexed_as_locals() {
        // The arm's `m` is its own binding: hover on its use answers for the
        // payload binder, not the outer `m: String`.
        let src = "fn f(o: Option<Int64>, m: String) -> Int64 {\n\
                   \x20   return match o {\n\
                   \x20       Some(m) => m + 1,\n\
                   \x20       None => 0\n\
                   \x20   }\n\
                   }";
        let a = analyze(src);
        // Line 3, cursor on the arm body's `m`.
        let col = src.lines().nth(2).unwrap().find("=> m").unwrap() + 3 + 1;
        let r = resolve(&a, 3, col).expect("arm use resolves");
        assert!(
            r.hover.starts_with("let m") && !r.hover.contains("String"),
            "arm binder captured by the outer param: {}",
            r.hover
        );
        // The binder anchors at its pattern spelling, so go-to-def lands there.
        assert_eq!(r.target_line, 3);
    }

    /// The `Ok(e)` binder anchors at its own pattern spelling, never at a
    /// same-named use in an earlier arm's body (`0 - e`).
    #[test]
    fn an_arm_binder_anchors_at_its_own_pattern_not_an_earlier_arm_use() {
        let src = "fn main() -> Int64 {\n\
                   \x20   let r: Result<Int64, Int64> = Ok(2)\n\
                   \x20   return match r { Err(e) => 0 - e, Ok(e) => e + 1 }\n\
                   }";
        let a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let mut cols: Vec<usize> = a
            .locals
            .iter()
            .filter(|b| b.name == "e")
            .map(|b| b.col)
            .collect();
        cols.sort();
        // Line 3 spells `e` four times; only the two pattern payloads bind.
        let l2 = src.lines().nth(2).unwrap();
        assert_eq!(
            cols,
            vec![l2.find("Err(").unwrap() + 5, l2.find("Ok(").unwrap() + 4]
        );
    }

    #[test]
    fn lambda_params_are_indexed_as_locals() {
        let src = "fn twice(f: fn(Int64) -> Int64, v: Int64) -> Int64 {\n\
                   \x20   return f(f(v))\n\
                   }\n\
                   fn main() -> Int64 {\n\
                   \x20   let x = 1\n\
                   \x20   return twice(x -> x + 1, x)\n\
                   }";
        let a = analyze(src);
        // The lambda body's `x` resolves to the lambda's own param on line 6,
        // not the outer `let x` on line 5.
        let l6 = src.lines().nth(5).unwrap();
        let col = l6.find("x -> x").unwrap() + 5 + 1;
        let r = resolve(&a, 6, col).expect("lambda body use resolves");
        assert_eq!(r.target_line, 6, "{}", r.hover);
    }

    #[test]
    fn class_completions_pick_the_declared_theme_not_the_first() {
        // Two sequence types are enumerated; the call declares `TwB`, so the
        // answers come from it, not from the first.
        let src = "type TwA = String where value =~ \"(red|blue)( (red|blue))*\"\n\
                   type TwB = String where value =~ \"(cat|dog)( (cat|dog))*\"\n\
                   fn cls(c: TwB) -> Int64 { return 0 }\n\
                   fn css() -> String { return \".dog{color:brown}\" }\n\
                   fn main() -> Int64 { return cls(\"dog\") }\n";
        let mut a = analyze(src);
        a.class_call = "cls".into();
        a.class_css = ".dog{color:brown}".into();
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let line = 5;
        let col = src.lines().nth(4).unwrap().find("\"dog\"").unwrap() + 2;
        let items = class_completions(&a, src, line, col).expect("completions");
        assert!(items.iter().any(|c| c.label == "dog"), "{items:?}");
        assert!(!items.iter().any(|c| c.label == "red"), "{items:?}");
        // Hover names the type it answered from.
        let hv = class_token_hover(&a, src, line, col).expect("hover");
        assert!(hv.contains("`TwB`"), "{hv}");
    }

    #[test]
    fn a_move_hint_anchors_at_the_taking_occurrence_on_a_double_use_line() {
        // Both uses of `a` are on line 4; the move is the last one, inside
        // `take`, so the hint lands after it.
        let src = "fn take(s: consume String) -> Int64 { return 1 }\n\
                   fn main() -> Int64 {\n\
                   \x20   let a = \"x\" + \"y\"\n\
                   \x20   print(a); take(a)\n\
                   \x20   return 0\n\
                   }";
        let mut a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        a.memory = vec![MemoryNote {
            name: "a".into(),
            line: 3,
            text: "moved at line 4 into `take(..)`".into(),
            last_use: Some(4),
            moved_into: Some("`take(..)`".into()),
        }];
        let hints = inlay_hints(&a);
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!(hints[0].line, 4);
        let l4 = src.lines().nth(3).unwrap();
        // end_col of the last `a` on the line.
        let expected_col = l4.rfind('a').unwrap() + 2;
        assert_eq!(hints[0].col, expected_col, "{hints:?}");
    }

    #[test]
    fn a_move_the_source_writes_as_consume_has_no_hint() {
        let src = "fn take(s: consume String) -> Int64 { return 1 }\n\
                   fn main() -> Int64 {\n\
                   \x20   let a = \"x\" + \"y\"\n\
                   \x20   return take(consume a)\n\
                   }";
        let mut a = analyze(src);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        a.memory = vec![MemoryNote {
            name: "a".into(),
            line: 3,
            text: "moved at line 4 into `take(..)`".into(),
            last_use: Some(4),
            moved_into: Some("`take(..)`".into()),
        }];
        assert_eq!(inlay_hints(&a), Vec::new());
    }
}
