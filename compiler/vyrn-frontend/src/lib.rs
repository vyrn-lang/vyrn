//! Vyrn front end: the lexer, the parser, the checker, the module loader, and
//! the editor queries over a checked program.

pub mod any;
pub mod artifacts;
pub mod ast;
pub mod attempt;
pub mod audience;
pub mod bodies;
pub mod chains;
pub mod checker;
pub mod classes;
pub mod classify;
pub mod codec;
pub mod consteval;
pub mod contracts;
pub mod core;
pub mod ctor;
pub mod declared;
pub mod diagnostics;
pub mod document;
pub mod effects;
pub mod exports;
pub mod finite;
pub mod floor;
pub mod fmt;
pub mod foreign;
pub mod gen;
pub mod glyphs;
pub mod hash;
pub mod held;
pub mod implied;
pub mod imports;
pub mod laws;
pub mod layout;
pub mod lexer;
pub mod limits;
pub mod links;
pub mod loader;
pub mod manifest;
pub mod mock;
pub mod movecheck;
pub mod norm;
pub mod order;
pub mod origin;
pub mod own;
mod pack;
pub mod par;
pub mod parser;
pub mod patterns;
pub mod prelude;
pub mod prim;
pub mod prof;
pub mod project;
pub mod proved;
pub mod reader;
pub mod recognizer;
pub mod regex;
pub mod rename;
pub mod rules;
pub mod runs;
pub mod schema;
pub mod schema_reflect;
pub mod session;
pub mod settings;
pub mod spelled;
pub mod sums;
pub mod symbolmap;
pub mod symbols;
pub mod tactics;
pub mod toolpin;
pub mod trap;
pub mod types;
pub mod unparse;
pub mod validate;
pub mod vector;

pub use symbols::{
    analyze, analyze_judged, analyze_linked, at_module_scope, class_completions, class_site,
    class_token_hover, classify_at, completions, doc_links, import_spec_at, inlay_hints,
    member_completions, member_context, module_doc, open_record, prelude_document,
    record_completions, references, references_to, resolve, scope_completions, semantic_tokens,
    string_context, string_literal_completions, target_at, Analysis, CheckProof, Completion,
    CostItem, CostLine, DocExport, FnCost, Ground, InlayHint, Judge, LocalBinding, LocalKind,
    MemoryNote, ModuleDoc, PreludeDocument, RefRange, Resolution, SemKind, SemMods, SemToken, Site,
    Symbol, SymbolKind, Target, TokenInfo,
};
// Hover's type spelling, shared with the LSP's inlay hints.
pub use symbols::{type_hint_label, type_to_string};

// Contract knowledge lives here; the LSP and the CLI are adapters over it.
pub use contracts::{
    contract_completions, contract_fixes, contract_member_hover, discovered_roles, is_projection,
    load_contract, load_role_contract, role_for, roles_from_manifest, ContractCompletion,
    ContractFix, ContractMemberView, ContractShape, ContractView, Role, RoleScope,
};

// `fmt` names both the module and the function; they live in different namespaces.
pub use fmt::fmt;

/// Parses, type-checks and move-checks `source`, and returns the checked program.
///
/// # Errors
///
/// Returns the first problem rendered as `"line {N}: {message}"`. Use
/// [`diagnostics`] for every problem with its position.
pub fn check(source: &str) -> Result<ast::Program, String> {
    let diags = diagnostics(source);
    match diags.first() {
        None => {
            // `diagnostics` reported nothing, so lexing and parsing succeed.
            let tokens = lexer::lex(source).expect("diagnostics reported no lex error");
            let mut program = parser::parse(tokens).expect("diagnostics reported no parse error");
            // A `where` type's predicate is a generated constructor, so this
            // path adds the constructors too. The JSON walks need the checker's
            // record, so they stay on the linked path.
            let from = program.functions.len();
            program
                .functions
                .extend(ctor::constructors(&program.type_decls, &Default::default()));
            program.number_appended(from);
            Ok(program)
        }
        Some(d) => Err(d.render()),
    }
}

/// Lexes, parses and type-checks `source`, and returns every problem found.
///
/// A lex error is reported alone: the lexer stops at the first illegal token.
/// The parser recovers past a bad top-level declaration. Once the
/// source parses, every type error in every function is reported.
pub fn diagnostics(source: &str) -> Vec<diagnostics::Diagnostic> {
    symbols::analyze(source).diagnostics
}

/// Numbers `program`, which changed after its check, and writes each call in it as the one it
/// resolves to. The check writes the calls in the place an array literal stands for
/// ([`project::Expansions::from_items`]) and not those in the literal, whose place the new
/// numbers drop, so a program with such a literal resolves its calls again.
pub fn number_again(program: &mut ast::Program) {
    let literals = program.expansions.has_arrays();
    program.number();
    if literals {
        let record = checker::record(program);
        loader::resolve_owned_calls(program, &record);
    }
}

/// Type-checks `program` and synthesizes what its builtins need into it, with
/// `engine` running the generator of each `toJson` and `fromJson` site in a load
/// through `linker`, the load that linked `program` ([`gen::derive`]). Its
/// options name the generator runs that enclose the check. With no `linker`,
/// such a site fails.
/// Returns the check's diagnostics, the refused set, the root's bindings
/// ([`checker::check_accum_with_sites`]) and the record of every body,
/// synthesized ones included, for the judgments to hold. The record is `None`
/// where an appended signature widens a capability, so a reader checks again.
/// The judgments that follow are `vyrn_lower::check_and_synthesize`'s.
///
/// An ordinary load and a generator re-loaded as its own root both
/// call it, so neither misses the synthesis. The synthesis sits here because
/// only here has the checker just typed every `toJson` site while no
/// backend has built its function table from the program yet.
pub fn check_and_synthesize(
    program: &mut ast::Program,
    engine: Option<&gen::GenEngine>,
    linker: Option<symbols::Linker<'_>>,
) -> (
    Vec<diagnostics::Diagnostic>,
    Option<crate::hash::QuickSet<String>>,
    checker::Binders,
    Option<checker::Recorded>,
) {
    let check_span = prof::phase("check");
    let mut unordered = ctor::before_check(program);
    unordered.extend(
        (order::name(program).into_iter())
            .map(|(line, r)| diagnostics::Diagnostic::refusal(line, 0, "check", r)),
    );
    let ((mut diags, derived, mut refused), binders, record) =
        checker::check_accum_with_sites(program);
    if let Some((_, opts, resolver)) = linker {
        loader::name_std_homes(&mut diags, opts, resolver);
    }
    // Every pass after the check sees a dot call as the call it resolved to.
    loader::resolve_owned_calls(program, &record);
    diags.splice(0..0, unordered);
    let mut record = Some(record);
    // What a `toJson` or `fromJson` generator writes joins the program and is checked
    // against it, so the second check's answers stand. The `where`
    // constructors join with it: `fromJson`'s decoders call the predicates.
    if diags.is_empty() && !derived.is_empty() {
        match gen::derive(program, &derived, engine, linker) {
            Ok((fns, decls)) => {
                let at = program.functions.len();
                program.functions.extend(fns);
                program.type_decls.extend(decls);
                ctor::record_forms(program, at);
                ctor::name_unions(program);
                let asked = ctor::asked(&program.functions[at..]);
                program
                    .functions
                    .extend(ctor::constructors(&program.type_decls, &asked));
                // Parsed apart, so numbered from 1: renumbered, or their ids
                // would key the second check's types over the program's own.
                program.number_appended(at);
                let again;
                let tail;
                ((diags, again, refused), tail) =
                    checker::check_appended(program, at, record.as_ref());
                if let Some(rec) = record.as_mut() {
                    rec.extend(tail);
                }
                if diags.is_empty() && !again.is_empty() {
                    diags.push(rules::refuse!("check", 0, 0, DeriveWroteDerive));
                }
            }
            Err(d) => diags.push(d),
        }
    }
    // Each string literal that crosses into an island type is read with its
    // grammar, after the check, as the derive generators run.
    if diags.is_empty() {
        if let Some(sites) = record.as_ref().map(|r| &r.islands[..]) {
            diags.extend(gen::island_verdicts(sites, engine, linker));
        }
    }
    drop(check_span);
    let synth_span = prof::phase("synthesize");
    let from = program.functions.len();
    if diags.is_empty() {
        // One constructor per `where` type, unless the generated join added it.
        let have: crate::hash::QuickSet<&str> =
            program.functions.iter().map(|f| f.name.as_str()).collect();
        let fresh: Vec<_> = ctor::constructors(&program.type_decls, &Default::default())
            .into_iter()
            .filter(|f| !have.contains(f.name.as_str()))
            .collect();
        program.functions.extend(fresh);
    }
    program.number_appended(from);
    // The constructors are typed for the record alone: they are generated
    // from declarations that checked.
    if program.functions.len() > from {
        let (_, tail) = checker::check_appended(program, from, None);
        if let Some(rec) = record.as_mut() {
            rec.extend(tail);
        }
    }
    drop(synth_span);
    (diags, refused, binders, record)
}
