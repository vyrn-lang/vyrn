//! What a file could import: the exports it does not name yet, with the module
//! each is imported from, and the edit that adds one to the file's imports. An
//! editor offers them in completion and as the quick fix of a refused name.

use crate::ast::{self, Spellings};
use crate::diagnostics::{Diagnostic, Fix};
use crate::lexer::{self, Tok};
use crate::loader::{is_fenced, normalize, LoadOptions, ModuleResolver};
use crate::parser;
use crate::rules::{Hole, Rule};
use crate::symbols::{function_detail, protocol_detail, type_decl_detail, SymbolKind};

/// One name a module exports to every importer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub kind: SymbolKind,
    /// The signature hover shows.
    pub detail: String,
    pub doc: Option<String>,
    /// The specifier an `import` names it by: `std/io`, `./shape`.
    pub module: String,
}

/// The functions, types and protocols that `source`, the module imported as
/// `module`, exports to every importer. Bodies are not parsed. A source that
/// does not lex exports nothing.
pub fn exports_of(module: &str, source: &str) -> Vec<Export> {
    let Ok(tokens) = lexer::lex_imported(source) else {
        return Vec::new();
    };
    let (program, ..) = parser::parse_imported(tokens, true);
    let sp = Spellings::default();
    let export = |name: &str, kind, detail, doc: &Option<String>| Export {
        name: name.to_string(),
        kind,
        detail,
        doc: doc.clone(),
        module: module.to_string(),
    };
    let functions = (program.functions.iter())
        .filter(|f| f.exported && f.export_to.is_empty())
        .filter(|f| !f.is_short() && ast::owner_of(&f.name).is_none())
        .map(|f| {
            export(
                &f.name,
                SymbolKind::Function,
                function_detail(f, &sp),
                &f.doc,
            )
        });
    let protocols = (program.protocols.iter())
        .filter(|p| p.exported && p.export_to.is_empty())
        .map(|p| export(&p.name, SymbolKind::Type, protocol_detail(p, &sp), &p.doc));
    let decls = &program.type_decls;
    let types = (decls.iter())
        .filter(|t| t.line > 0 && !ast::is_synthetic(&t.name))
        .filter(|t| t.exported && t.export_to.is_empty())
        .map(|t| {
            let detail = type_decl_detail(t, decls, &sp);
            export(&t.name, SymbolKind::Type, detail, &t.doc)
        });
    functions.chain(protocols).chain(types).collect()
}

/// [`exports_of`] each module of `std/` a program may import, in the order of
/// their names.
pub fn std_exports(opts: &LoadOptions, resolver: &dyn ModuleResolver) -> Vec<Export> {
    let Some(root) = opts.std_root.as_deref().map(normalize) else {
        return Vec::new();
    };
    let mut files = resolver.list_kinds(&root).unwrap_or_default();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Some(name) = file.strip_suffix(".vyrn") else {
            continue;
        };
        let spec = format!("std/{name}");
        // An editor companion serves the editor, and no program imports it.
        if is_fenced(&spec) || name.contains('.') {
            continue;
        }
        if let Ok(source) = resolver.read(&format!("{root}/{file}")) {
            out.extend(exports_of(&spec, &source));
        }
    }
    out
}

/// The specifier the module at `from` imports the module at `to` by, both
/// slash-separated paths below one root: `./shape`, `../lib/draw`.
pub fn relative_spec(from: &str, to: &str) -> String {
    let dirs = |path: &str| -> Vec<String> { path.split('/').map(str::to_string).collect() };
    let (mut from, to) = (dirs(from), dirs(to.strip_suffix(".vyrn").unwrap_or(to)));
    from.pop();
    let same = (from.iter().zip(&to[..to.len() - 1]))
        .take_while(|(a, b)| a == b)
        .count();
    let up = match from.len() - same {
        0 => "./".to_string(),
        n => "../".repeat(n),
    };
    up + &to[same..].join("/")
}

/// Text to insert at a 1-based line and char column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insert {
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// The edit that makes `source` import `name` from `module`: the name joins the
/// list that imports from it, else a new line goes under the last import, or
/// above the first declaration of a file with none. `None` when `source`
/// imports the name already or does not lex.
pub fn import_edit(source: &str, name: &str, module: &str) -> Option<Insert> {
    let tokens = lexer::lex(source).ok()?;
    let line = format!("import {{ {name} }} from \"{module}\"\n");
    // The lists `import { a, b } from "m"`: each one's names and the token before its `}`.
    let mut last = None;
    let mut home = None;
    let mut i = 0;
    while i < tokens.len() {
        if !is_word(&tokens[i].tok, "import") {
            i += 1;
            continue;
        }
        let listed = matches!(tokens.get(i + 1).map(|t| &t.tok), Some(Tok::LBrace));
        // A name of the list may be `from` too.
        let from = match listed {
            true => 1 + (i..tokens.len()).find(|&k| tokens[k].tok == Tok::RBrace)?,
            false => (i..tokens.len()).find(|&k| is_word(&tokens[k].tok, "from"))?,
        };
        let source_at = tokens.get(from + 1)?;
        last = Some(source_at.end.0);
        if listed && matches!(&source_at.tok, Tok::Str(s) if s == module) {
            let list = &tokens[i + 2..from.saturating_sub(1)];
            if list.iter().any(|t| is_word(&t.tok, name)) {
                return None;
            }
            home = tokens.get(from.checked_sub(2)?);
        }
        i = from + 1;
    }
    if let Some(end) = home {
        let text = match end.tok {
            Tok::Comma | Tok::LBrace => format!(" {name}"),
            _ => format!(", {name}"),
        };
        return Some(Insert {
            line: end.end.0,
            col: end.end.1,
            text,
        });
    }
    let at = |line, text| Insert { line, col: 1, text };
    Some(match last {
        Some(l) if source.lines().count() > l => at(l + 1, line),
        // The import is the last line, and may have no newline.
        Some(l) => Insert {
            line: l,
            col: source.lines().nth(l - 1)?.chars().count() + 1,
            text: format!("\n{}", line.trim_end()),
        },
        None => at(first_line(&tokens), line + "\n"),
    })
}

fn is_word(tok: &Tok, word: &str) -> bool {
    match tok {
        Tok::Ident(w) => &**w == word,
        tok => tok.keyword_text() == Some(word),
    }
}

/// The line of the first declaration, or of the `///` block it carries. A block
/// that a blank line parts from it is the file's own, and stays above.
fn first_line(tokens: &[lexer::Token]) -> usize {
    let mut start = 1;
    let mut end = 0;
    for t in tokens {
        match t.tok {
            Tok::Doc(_) if end > 0 && t.line == end + 1 => end = t.line,
            Tok::Doc(_) => (start, end) = (t.line, t.line),
            _ if end > 0 && t.line == end + 1 => return start,
            _ => return t.line,
        }
    }
    start
}

/// The names whose import would answer the refusal `d`, each with its module.
/// The rule names the module where it knows it, and `exports` are searched for
/// a name no module of the program declares.
pub fn missing_imports(d: &Diagnostic, exports: &[Export]) -> Vec<(String, String)> {
    let text = |h: &Hole| match h {
        Hole::Text(s) | Hole::Decl(s) => s.clone(),
        _ => String::new(),
    };
    match &d.rule {
        Some(
            Rule::GoneModule { name, module }
            | Rule::VariantNotImported { name, module, .. }
            | Rule::NotImported {
                name,
                def_module: module,
                ..
            }
            | Rule::NotImportedList {
                name, list: module, ..
            },
        ) => vec![(text(name), text(module))],
        Some(Rule::UnknownFunction { name } | Rule::UnknownType { n: name }) => {
            let name = text(name);
            (exports.iter())
                .filter(|e| e.name == name)
                .map(|e| (name.clone(), e.module.clone()))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// One quick fix: a title and the edits it makes, each
/// `(line, col, end col, new text)` on one line, columns 1-based.
pub struct QuickFix {
    pub title: String,
    pub edits: Vec<(usize, usize, usize, String)>,
}

/// The quick fixes of `d` in `source`: the edits the refusal carries, and the
/// import of a name `exports` knows, which are asked for only when no module of
/// the program declares the name.
pub fn quick_fixes(
    d: &Diagnostic,
    source: &str,
    exports: impl FnOnce() -> Vec<Export>,
) -> Vec<QuickFix> {
    let mut out = Vec::new();
    if d.file.is_some() {
        return out;
    }
    if let Some(first) = d.fixes.first() {
        let title = match first {
            Fix::Copy { .. } => "Copy the value",
            Fix::Unconsume { .. } => "Remove `consume`",
        };
        let edits = d.fixes.iter().map(|f| {
            let (line, col, delete, insert) = f.edit();
            (line, col, col + delete, insert.to_string())
        });
        out.push(QuickFix {
            title: title.to_string(),
            edits: edits.collect(),
        });
    }
    let unknown = matches!(
        d.rule,
        Some(Rule::UnknownFunction { .. } | Rule::UnknownType { .. })
    );
    let known = if unknown { exports() } else { Vec::new() };
    for (name, module) in missing_imports(d, &known) {
        if let Some(e) = import_edit(source, &name, &module) {
            out.push(QuickFix {
                title: format!("Import `{name}` from \"{module}\""),
                edits: vec![(e.line, e.col, e.col, e.text)],
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_import(source: &str, name: &str, module: &str) -> Option<String> {
        let e = import_edit(source, name, module)?;
        let mut lines: Vec<String> = source.split('\n').map(str::to_string).collect();
        let row = &mut lines[e.line - 1];
        let at = (row.char_indices().nth(e.col - 1)).map_or(row.len(), |(i, _)| i);
        row.insert_str(at, &e.text);
        Some(lines.join("\n"))
    }

    #[test]
    fn a_name_joins_the_list_of_its_module() {
        let got = with_import("import { print } from \"std/io\"\n", "readLine", "std/io");
        assert_eq!(
            got.as_deref(),
            Some("import { print, readLine } from \"std/io\"\n")
        );
        let many = "import {\n    a,\n    b,\n} from \"./x\"\nfn f() {}\n";
        assert_eq!(
            with_import(many, "c", "./x").as_deref(),
            Some("import {\n    a,\n    b, c\n} from \"./x\"\nfn f() {}\n")
        );
        assert_eq!(
            with_import("import { a as b } from \"m\"\n", "c", "m").as_deref(),
            Some("import { a as b, c } from \"m\"\n")
        );
    }

    #[test]
    fn a_new_module_goes_under_the_last_import() {
        assert_eq!(
            with_import("import { a } from \"m\"\n\nfn f() {}\n", "b", "n").as_deref(),
            Some("import { a } from \"m\"\nimport { b } from \"n\"\n\nfn f() {}\n")
        );
        assert_eq!(
            with_import("import { a } from \"m\"", "b", "n").as_deref(),
            Some("import { a } from \"m\"\nimport { b } from \"n\"")
        );
    }

    #[test]
    fn a_file_without_imports_gets_one_above_its_first_declaration() {
        let line = "import { b } from \"n\"\n\n";
        for (head, tail) in [
            ("", "fn f() {}\n"),
            ("", "/// Of f.\nfn f() {}\n"),
            ("/// Of the file.\n\n", "/// Of f.\n/// More.\nfn f() {}\n"),
            ("// a comment\n", "fn f() {}\n"),
        ] {
            assert_eq!(
                with_import(&format!("{head}{tail}"), "b", "n"),
                Some(format!("{head}{line}{tail}"))
            );
        }
    }

    #[test]
    fn an_imported_name_needs_no_edit() {
        assert_eq!(import_edit("import { a } from \"m\"\n", "a", "m"), None);
        assert_eq!(import_edit("let s = \"open\n", "a", "m"), None);
    }

    #[test]
    fn a_specifier_is_relative_to_the_importing_file() {
        assert_eq!(relative_spec("main.vyrn", "shape.vyrn"), "./shape");
        assert_eq!(relative_spec("a/b/main.vyrn", "a/x.vyrn"), "../x");
        assert_eq!(relative_spec("a/main.vyrn", "b/c/x.vyrn"), "../b/c/x");
        assert_eq!(relative_spec("main.vyrn", "lib/x.vyrn"), "./lib/x");
    }

    #[test]
    fn only_what_every_module_may_import_is_an_export() {
        let source = "/// Doubles.\nexport fn twice(x: Int64) -> Int64 { return x * 2 }\n\
                      fn own() {}\nexport type Point = { x: Int64 }\n\
                      export to \"./y\" fn near() {}\n";
        let got = exports_of("./x", source);
        let names: Vec<&str> = got.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["twice", "Point"]);
        assert_eq!(got[0].doc.as_deref(), Some("Doubles."));
        assert_eq!(got[0].module, "./x");
    }
}
