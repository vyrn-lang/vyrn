//! Find all references: the files of a project that may name a declaration, and
//! the places in each that do. A rename edits the same places.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use lsp_types::{Location, ReferenceParams, Url};
use vyrn_frontend::links::Links;
use vyrn_frontend::rules::{Hole, Rule};
use vyrn_frontend::{analyze_linked, references_to, target_at, Analysis, RefRange, Target};

use crate::Server;

/// The most files one search analyzes.
const MAX_FILES: usize = 512;

/// The references a search found, by file.
pub type Found = Vec<(Url, Vec<RefRange>)>;

/// `textDocument/references`: every place the project names what the cursor
/// names, `None` where it names nothing, and the warning of [`in_project`].
pub fn handle(
    server: &mut Server,
    params: serde_json::Value,
) -> Result<(Option<Vec<Location>>, Option<String>), String> {
    let p: ReferenceParams = serde_json::from_value(params).map_err(|e| e.to_string())?;
    let at = &p.text_document_position;
    let uri = &at.text_document.uri;
    let text = crate::doc_text(server, uri).ok_or("this document is not open")?;
    let (line, col) = crate::to_frontend(&text, &at.position);
    let Some(target) = target_under(server, uri, line, col) else {
        return Ok((None, None));
    };
    let (found, unread) = match &target {
        Target::Declared(site) if site.file.is_some() => {
            let file = site.file.clone().unwrap_or_default();
            let name = declared_name(server, &file, site.line, site.col)
                .ok_or_else(|| format!("`{file}` declares this name and cannot be read"))?;
            let decl = vyrn_frontend::rename::Target {
                file,
                decl: name.clone(),
                name,
                line: site.line,
                col: site.col,
                end_col: site.end_col,
            };
            let maps = crate::all_mapped_symbols(server, &decl.file);
            let names = vyrn_frontend::rename::spellings(&decl, &maps);
            in_project(server, &decl.file, uri, &target, &names)?
        }
        _ => {
            let here = crate::document_references(server, uri, line, col);
            (vec![(uri.clone(), here)], None)
        }
    };
    let declaration = p.context.include_declaration;
    let mut out = Vec::new();
    for (uri, refs) in found {
        let text = crate::doc_text(server, &uri).unwrap_or_default();
        let lines = crate::Lines::of(&text);
        let shown = refs.iter().filter(|r| declaration || !r.write);
        out.extend(shown.map(|r| Location {
            uri: uri.clone(),
            range: crate::lsp_range(&lines, r.line, r.col, r.end_col),
        }));
    }
    Ok((Some(out), unread))
}

/// What the cursor names, a declaration under its own file; in a generator
/// input, what the generated module names there.
fn target_under(server: &Server, uri: &Url, line: usize, col: usize) -> Option<Target> {
    if crate::is_vyrn_uri(uri) {
        let (analysis, _) = crate::lookup(server, uri)?;
        let target = target_at(&analysis, line, col)?;
        return Some(match crate::uri_path(uri) {
            Some(path) => target.from(&path),
            None => target,
        });
    }
    let fwd = crate::input_forward(server, uri, line, col)?;
    target_at(&fwd.synth.analysis, fwd.line, fwd.col)
}

/// The identifier `file` spells at the 1-based `(line, col)`.
fn declared_name(server: &Server, file: &str, line: usize, col: usize) -> Option<String> {
    let text = crate::doc_text(server, &Url::from_file_path(file).ok()?)?;
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let line = text.lines().nth(line.checked_sub(1)?)?;
    let name: String = line
        .chars()
        .skip(col.checked_sub(1)?)
        .take_while(word)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The references to `target`, which `decl` declares, in every file of the
/// project of `decl` and of the project of `asked`: those whose text holds one
/// of `names` and whose imports reach `decl`. The second value names the first
/// of them that does not load, where the receiver of a member has no type, so
/// some of its references may be missing.
///
/// # Errors
///
/// Refuses where more than [`MAX_FILES`] files may name it.
pub fn in_project(
    server: &mut Server,
    decl: &str,
    asked: &Url,
    target: &Target,
    names: &[&str],
) -> Result<(Found, Option<String>), String> {
    let overlays = crate::overlays_of(server);
    let (opts, files, ..) = crate::load_context(&server.session, asked, &overlays)
        .ok_or("this document has no file path")?;
    let mut links = Links::new(&opts, &files);
    let mut found: Vec<(Url, String, String)> = Vec::new();
    for path in sources(decl, asked) {
        let Ok(uri) = Url::from_file_path(&path) else {
            continue;
        };
        let Some(text) = crate::doc_text(server, &uri) else {
            continue;
        };
        let path = path.to_string_lossy().replace('\\', "/");
        if mentions(&text, names) && (!path.ends_with(".vyrn") || links.may_link(&path, decl)) {
            found.push((uri, path, text));
        }
    }
    if found.len() > MAX_FILES {
        return Err(format!(
            "{} files mention `{}`, and one search reads at most {MAX_FILES}",
            found.len(),
            names[0]
        ));
    }
    let mut out = Vec::new();
    let mut unread = None;
    for (uri, path, text) in found {
        let mut refs = Vec::new();
        let mut code = Some(text);
        if !path.ends_with(".vyrn") {
            crate::ensure_input_owner(server, &uri);
            refs = in_generated(server, &uri, target, names);
            code = crate::input_view(server, &uri).map(|v| v.code);
            if let Some(code) = &code {
                links.read_as(&path, code);
            }
        }
        if let Some(code) = code.filter(|c| mentions(c, names) && links.may_link(&path, decl)) {
            let mut a = linked(server, &uri, &path, &code, &overlays);
            // A generator input may name what its form supplies, such as a
            // page's `Loading`, and import nothing: each such name is imported
            // below the code, where it moves no position.
            let mut code = code;
            while !path.ends_with(".vyrn") && a.module_hashes.is_empty() {
                let supplied = supplied_imports(&a, &code);
                if supplied.is_empty() {
                    break;
                }
                code.push_str(&supplied);
                a = linked(server, &uri, &path, &code, &overlays);
            }
            if a.module_hashes.is_empty() {
                let why = a.diagnostics.first().map_or("", |d| d.message.as_str());
                unread.get_or_insert(format!(
                    "`{path}` mentions `{}` and does not load: {why}",
                    names[0]
                ));
            }
            refs.extend(references_to(&a, &path, target, names));
        }
        refs.sort_by_key(|r| (r.line, r.col));
        refs.dedup_by_key(|r| (r.line, r.col));
        if !refs.is_empty() {
            out.push((uri, refs));
        }
    }
    Ok((out, unread))
}

/// Whether `text` holds one of `names` as a whole word.
fn mentions(text: &str, names: &[&str]) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| names.contains(&word))
}

/// An import line, after `code`, for each name `a` refuses because one module
/// of the link declares it and `code` does not import it.
fn supplied_imports(a: &Analysis, code: &str) -> String {
    let mut lines: Vec<String> = (a.diagnostics.iter())
        .filter_map(|d| match d.rule.as_ref()? {
            Rule::NotImported {
                name: Hole::Text(name),
                def_module: Hole::Text(module),
                ..
            }
            | Rule::MemberNotImported {
                protocol: Hole::Text(name),
                module: Hole::Text(module),
                ..
            } => Some(format!("\nimport {{ {name} }} from \"{module}\"")),
            _ => None,
        })
        .filter(|line| !line.contains('`') && !code.contains(line))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines.concat()
}

/// The files the search reads: every one under the project roots of `decl` and
/// of `asked`.
fn sources(decl: &str, asked: &Url) -> Vec<PathBuf> {
    let asked = crate::file_path(asked);
    let homes = [Some(PathBuf::from(decl)), asked];
    let mut roots: Vec<PathBuf> = (homes.iter().flatten())
        .filter_map(|f| f.parent())
        .map(vyrn_frontend::manifest::app_root)
        .collect();
    roots.dedup();
    let mut out: Vec<PathBuf> = Vec::new();
    for root in &roots {
        crate::collect_sources(root, None, 0, usize::MAX, &[], &mut out);
    }
    // One root may hold the other.
    let mut seen = std::collections::HashSet::new();
    out.retain(|p: &PathBuf| seen.insert(p.clone()) && !is_binary(p));
    out
}

/// Whether `path` names a file no program is written in, so its bytes are not
/// read to look for a name.
fn is_binary(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "wasm" | "woff" | "woff2"
    )
}

/// The analysis of `code` as the root module `path`: the server's own for an
/// open document, else one that types it and judges nothing. The Vyrn of a
/// generator input is read outside the project's audiences: the program that
/// links it is its owner's, which has one.
fn linked(
    server: &Server,
    uri: &Url,
    path: &str,
    code: &str,
    overlays: &HashMap<String, String>,
) -> Rc<Analysis> {
    let module = crate::is_vyrn_uri(uri);
    if let Some((a, _)) = (module && server.docs.contains_key(uri))
        .then(|| crate::lookup(server, uri))
        .flatten()
    {
        return a;
    }
    let Some((mut opts, files, ..)) = crate::load_context(&server.session, uri, overlays) else {
        return Rc::new(vyrn_frontend::analyze(code));
    };
    if !module {
        opts.audience = None;
    }
    let engine = crate::engine();
    Rc::new(analyze_linked(code, path, &opts, &files, Some(&*engine)))
}

/// The references in the expressions that the generated module of the input
/// `uri` copies from it.
fn in_generated(server: &Server, uri: &Url, target: &Target, names: &[&str]) -> Vec<RefRange> {
    let mut seen: HashMap<String, Vec<RefRange>> = HashMap::new();
    crate::input_back_map(
        server,
        uri,
        |_, line| mentions(line, names),
        |sp, out| {
            let of = seen.entry(sp.synth.banner.clone()).or_insert_with(|| {
                references_to(&sp.synth.analysis, &sp.synth.banner, target, names)
            });
            out.extend(sp.held(of));
        },
        |r| (r.line, r.col),
    )
}
