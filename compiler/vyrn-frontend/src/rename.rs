//! Cross-boundary rename. A procedure in `server/api/pastes.vyrn` is also
//! spelled `pastesCreate` by `client()`, `rpcHandlePastesCreate` by `rpc()`,
//! and re-exported by `http()`; none of those files imports it directly. The
//! symbol map names every generated symbol whose origin is the declaration, and
//! each gets a new name derived the way its generator derives it.
//!
//! Only sources are edited: generated modules regenerate on the next load, so
//! the new generated names are predicted, not observed. The caller finds the
//! references ([`crate::references_to`]) in every file that names the
//! declaration; this module says what each becomes. Out of reach: external
//! HTTP clients of the moved wire path. A generated name that cannot be
//! derived refuses the whole rename ([`derive_generated`]).

use crate::lexer::KEYWORDS;
use crate::symbolmap::{same_file, MappedSymbol};
use crate::{Analysis, RefRange, SymbolKind};

/// The declaration a rename request resolves to.
pub struct Target {
    /// The declaring file, as a slash path.
    pub file: String,
    /// The declaration as the symbol map names it: `Sq.twice` for a method.
    pub decl: String,
    /// The name as the source writes it: `twice`.
    pub name: String,
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
}

/// The declaration under the cursor, or the reason there is nothing to rename.
///
/// Only a top-level declaration of the open document, at its own name: renaming
/// from a use would have to re-derive the declaration in every candidate file.
pub fn target_at(
    analysis: &Analysis,
    file: &str,
    line: usize,
    col: usize,
) -> Result<Target, String> {
    // An imported name or a generated stub resolves here too; refuse it by name.
    if let Some(foreign) = analysis
        .tokens
        .iter()
        .find(|t| t.line == line && col >= t.col && col < t.end_col)
    {
        if analysis
            .symbols
            .iter()
            .any(|s| s.name == foreign.text && s.file.is_some())
            && !analysis
                .symbols
                .iter()
                .any(|s| s.name == foreign.text && s.file.is_none())
        {
            return Err(format!(
                "`{}` is not declared in this file \u{2014} rename the declaration it stands for, and \
                 this use follows",
                foreign.text
            ));
        }
    }
    let decl = analysis
        .symbols
        .iter()
        .find(|s| {
            s.file.is_none() && s.line == line && s.col > 0 && col >= s.col && col <= s.end_col
        })
        .ok_or_else(|| {
            "there is no declaration here to rename \u{2014} put the cursor on a top-level \
             declaration's own name"
                .to_string()
        })?;
    match decl.kind {
        SymbolKind::Function | SymbolKind::Type | SymbolKind::Global => {}
        _ => {
            return Err(format!(
                "`{}` is not a renameable declaration (renaming reaches functions, types and \
                 module state)",
                decl.name
            ))
        }
    }
    Ok(Target {
        file: file.to_string(),
        name: (analysis.tokens.iter())
            .find(|t| (t.line, t.col) == (decl.line, decl.col))
            .map_or_else(|| decl.name.clone(), |t| t.text.clone()),
        decl: decl.name.clone(),
        line: decl.line,
        col: decl.col,
        end_col: decl.end_col,
    })
}

/// Whether `name` is a bare ASCII identifier and no keyword, the only thing a
/// rename may write: every edit replaces a token span as text.
fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_') && !KEYWORDS.contains(&name)
}

/// `create` -> `Create`, as the generators' `toAsciiUpperFirst` in `std/strings`:
/// a non-ASCII first letter stays as it is.
fn cap_first(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// The name a generated symbol takes once its declaration is renamed.
///
/// Every generator that emits a map names a symbol either as the declaration or
/// as a nonempty prefix plus `cap_first` of it (`pastesCreate`,
/// `rpcHandlePastesCreate`, `PathCreate`); the prefix is kept.
///
/// `None` for any other shape, which refuses the rename.
fn derive_generated(generated: &str, old: &str, new: &str) -> Option<String> {
    if generated == old {
        return Some(new.to_string());
    }
    let prefix = generated.strip_suffix(&cap_first(old))?;
    if prefix.is_empty() {
        return None;
    }
    Some(format!("{prefix}{}", cap_first(new)))
}

/// The generated symbols among `maps` that stand for `target`.
///
/// Map entries match on the declaration's `(decl, file)`, never its line: the
/// map's line is baked when the root last generated, and an edit above the
/// declaration moves the live line. A module cannot declare two same-named
/// top-level items, so the name is unambiguous.
fn derived<'a>(
    target: &'a Target,
    maps: &'a [MappedSymbol],
) -> impl Iterator<Item = &'a MappedSymbol> {
    (maps.iter()).filter(|m| m.decl == target.decl && same_file(&m.file, &target.file))
}

/// The spellings a reference to `target` may have in a source: its own name,
/// then each a generator derived.
pub fn spellings<'a>(target: &'a Target, maps: &'a [MappedSymbol]) -> Vec<&'a str> {
    let mut out = vec![target.name.as_str()];
    for m in derived(target, maps) {
        if !out.contains(&m.name.as_str()) {
            out.push(&m.name);
        }
    }
    out
}

/// One replacement: the 1-based char columns `[col, end_col)` of `line` become
/// `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEdit {
    pub line: usize,
    pub col: usize,
    pub end_col: usize,
    pub new: String,
}

impl NameEdit {
    fn of(r: &RefRange, new: &str) -> NameEdit {
        NameEdit {
            line: r.line,
            col: r.col,
            end_col: r.end_col,
            new: new.to_string(),
        }
    }
}

/// The edits that rename `target` to `new`, per file, from the references each
/// file holds. A local alias keeps its name.
pub fn edits<F: Clone>(
    target: &Target,
    new: &str,
    maps: &[MappedSymbol],
    found: &[(F, Vec<RefRange>)],
) -> Result<Vec<(F, Vec<NameEdit>)>, String> {
    if !valid_identifier(new) {
        return Err(format!("`{new}` is not a valid identifier"));
    }
    if new == target.name {
        return Ok(Vec::new());
    }
    let mut names = vec![(target.name.as_str(), new.to_string())];
    for m in derived(target, maps) {
        let name = derive_generated(&m.name, &target.name, new).ok_or_else(|| {
            format!(
                "`{}` is generated as `{}`, whose new name this rename cannot derive \u{2014} \
                 rename it by hand, or the generated call sites would break silently",
                target.name, m.name
            )
        })?;
        names.push((&m.name, name));
    }
    let edit = |r: &RefRange| {
        let (_, new) = names.iter().find(|(old, _)| *old == r.name)?;
        Some(NameEdit::of(r, new))
    };
    Ok((found.iter())
        .map(|(path, refs)| (path.clone(), refs.iter().filter_map(edit).collect()))
        .filter(|(_, edits): &(F, Vec<NameEdit>)| !edits.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::{LoadOptions, MapResolver};
    use crate::{analyze, analyze_linked, references_to};

    /// The lines of `src`, read as `main.vyrn` beside `files`, that name what
    /// the 1-based position of `files[0]` declares.
    fn lines_naming(src: &str, files: &[(&str, &str)], at: (usize, usize)) -> Vec<usize> {
        let (path, text) = files[0];
        let read = |path: &str, text: &str| {
            let all = files.iter().map(|(p, t)| (p.to_string(), t.to_string()));
            let files = MapResolver(all.collect());
            analyze_linked(text, path, &LoadOptions::default(), &files, None)
        };
        let decl = crate::target_at(&read(path, text), at.0, at.1).expect("a declaration");
        let name = target_at(&read(path, text), path, at.0, at.1)
            .expect("it renames")
            .name;
        let refs = references_to(
            &read("main.vyrn", src),
            "main.vyrn",
            &decl.from(path),
            &[&name],
        );
        refs.iter().map(|r| r.line).collect()
    }

    #[test]
    fn a_generated_name_keeps_its_prefix_and_swaps_the_declaration_it_stands_for() {
        // The three prefixed shapes std/web/rpc and std/web/routes emit.
        assert_eq!(
            derive_generated("pastesCreate", "create", "add").as_deref(),
            Some("pastesAdd")
        );
        assert_eq!(
            derive_generated("rpcHandlePastesCreate", "create", "add").as_deref(),
            Some("rpcHandlePastesAdd")
        );
        assert_eq!(
            derive_generated("PathCreate", "create", "add").as_deref(),
            Some("PathAdd")
        );
        // A same-named stub (`http()`, `rpcInProcess`) and a re-emitted type.
        assert_eq!(
            derive_generated("create", "create", "add").as_deref(),
            Some("add")
        );
        assert_eq!(
            derive_generated("PasteList", "PasteList", "Pastes").as_deref(),
            Some("Pastes")
        );
    }

    #[test]
    fn a_non_ascii_first_letter_is_kept_as_the_generators_keep_it() {
        assert_eq!(
            derive_generated("Path\u{e4}rger", "\u{e4}rger", "add").as_deref(),
            Some("PathAdd")
        );
    }

    #[test]
    fn a_name_the_derivation_does_not_model_refuses_rather_than_guessing() {
        assert_eq!(derive_generated("somethingElse", "create", "add"), None);
        // An empty prefix names no generator.
        assert_eq!(derive_generated("Create", "create", "add"), None);
    }

    #[test]
    fn only_a_bare_identifier_may_be_written() {
        assert!(valid_identifier("recent"));
        assert!(valid_identifier("_x9"));
        assert!(!valid_identifier(""));
        assert!(!valid_identifier("9lives"));
        assert!(!valid_identifier("two words"));
        assert!(!valid_identifier("has-dash"));
        assert!(!valid_identifier("while"));
        assert!(valid_identifier("file"), "a contextual word is a name");
    }

    const API: &str = "export fn recent() -> Int64 {\n    return 1\n}\n";

    /// A comment, a longer identifier, a string and a local never move.
    #[test]
    fn an_importing_modules_references_are_names_and_not_text() {
        let src = "import { recent } from \"./api\"\n\
// recent is mentioned here\n\
fn recentRows(recent: Int64) -> Int64 {\n    return recent\n}\n\
fn use() -> Int64 {\n    let s = \"recent\"\n    return recent()\n}\n";
        assert_eq!(lines_naming(src, &[("api.vyrn", API)], (1, 11)), [1, 8]);
    }

    /// Two modules declare the name: only the qualifier of the declaring one
    /// reaches it.
    #[test]
    fn a_qualified_reference_needs_its_own_receiver() {
        let src = "import * as store from \"./store\"\n\
import * as other from \"./other\"\n\
fn f() -> Int64 {\n    let n = other.recent()\n    return n + store.recent()\n}\n";
        let files = [("store.vyrn", API), ("other.vyrn", API)];
        assert_eq!(lines_naming(src, &files, (1, 11)), [5]);
    }

    /// An import's `original` names the declaration, and each use of its local
    /// name does; only the first is rewritten.
    #[test]
    fn an_alias_is_a_reference_and_keeps_its_name() {
        let src = "import { recent as latest } from \"./api\"\n\
fn f() -> Int64 {\n    return latest()\n}\n";
        assert_eq!(lines_naming(src, &[("api.vyrn", API)], (1, 11)), [1, 1, 3]);
        let target = Target {
            file: "api.vyrn".into(),
            decl: "recent".into(),
            name: "recent".into(),
            line: 1,
            col: 11,
            end_col: 17,
        };
        let at = |name: &str, col| RefRange {
            name: name.into(),
            line: 1,
            col,
            end_col: col + name.len(),
            write: false,
        };
        let found = [(
            "main.vyrn".to_string(),
            vec![at("recent", 10), at("latest", 20)],
        )];
        let edits = edits(&target, "newest", &[], &found).expect("it renames");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].1.iter().map(|e| e.col).collect::<Vec<_>>(), [10]);
    }

    /// A rename of a protocol reaches the protocol a call names, `t::Area`,
    /// and leaves the method name after it.
    #[test]
    fn a_protocol_rename_reaches_the_protocol_a_call_names() {
        let src = "protocol Area {\n    fn area(read self) -> Int64\n}\n\
type Square = { side: Int64 }\n\
impl Area for Square {\n    fn area(read self) -> Int64 {\n        return self.side\n    }\n}\n\
fn main() -> Int64 {\n    let t = Square { side: 2 }\n    return t::Area.area()\n}\n";
        let a = analyze(src);
        let target = target_at(&a, "main.vyrn", 1, 10).expect("the protocol renames");
        assert_eq!(target.name, "Area");
        let refs = crate::references(&a, 1, 10);
        let at: Vec<(usize, usize)> = refs.iter().map(|r| (r.line, r.col)).collect();
        assert_eq!(at, [(1, 10), (5, 6), (12, 15)], "{refs:?}");
    }
}
