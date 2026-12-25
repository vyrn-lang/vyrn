//! The editor's side of a rename: which project files may hold a reference, and
//! the edit in the protocol's shape. [`vyrn_frontend::rename`] decides what moves.

use std::collections::HashMap;

use lsp_types::{Position, PrepareRenameResponse, Range, TextEdit, Url, WorkspaceEdit};
use vyrn_frontend::loader::{LoadOptions, ModuleResolver};
use vyrn_frontend::rename::{edits, NameEdit, Source, Target};
use vyrn_frontend::symbolmap::MappedSymbol;
use vyrn_frontend::Analysis;

/// The most project files a rename will read. Higher than the owner probe's
/// cap: a rename runs once per refactor, and a miss breaks the build.
const MAX_RENAME_FILES: usize = 512;

/// The editor's pre-flight: the range the rename will replace, seeded with the
/// current name, so a refusal arrives before the user types a new name.
///
/// `source` is the declaring file's text, to convert char columns to UTF-16.
pub fn prepare(target: &Target, source: &str) -> PrepareRenameResponse {
    let line_text = crate::line_of_text(source, target.line - 1);
    PrepareRenameResponse::RangeWithPlaceholder {
        range: Range {
            start: Position {
                line: (target.line - 1) as u32,
                character: crate::char_col_to_utf16(line_text, target.col - 1),
            },
            end: Position {
                line: (target.line - 1) as u32,
                character: crate::char_col_to_utf16(line_text, target.end_col - 1),
            },
        },
        placeholder: target.name.clone(),
    }
}

/// The project-wide edit that renames `target` to `new`, the declaring file under
/// `decl_uri`. `files` reads the project with every open buffer in place of its
/// file. `view` reads a generator input's Vyrn, `None` for a file no generator
/// claims.
#[allow(clippy::too_many_arguments)]
pub fn workspace_edit(
    target: &Target,
    new: &str,
    maps: &[MappedSymbol],
    decl_analysis: &Analysis,
    decl_uri: &Url,
    opts: &LoadOptions,
    files: &dyn ModuleResolver,
    view: &dyn Fn(&Url) -> Option<String>,
) -> Result<WorkspaceEdit, String> {
    let sources = |names: &[&str]| candidates(&target.file, names, files, view);
    let found = edits(target, new, maps, decl_analysis, opts, files, &sources)?;
    let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
    for (path, edits) in found {
        let uri = match path == target.file {
            true => decl_uri.clone(),
            false => match Url::from_file_path(&path) {
                Ok(uri) => uri,
                Err(()) => continue,
            },
        };
        let text = files.read(&path)?;
        changes.insert(uri, edits.iter().map(|e| text_edit(&text, e)).collect());
    }
    Ok(WorkspaceEdit {
        changes: (!changes.is_empty()).then_some(changes),
        ..Default::default()
    })
}

/// One replacement, from a frontend 1-based char span in `file_text`, sent as
/// UTF-16 code units.
fn text_edit(file_text: &str, e: &NameEdit) -> TextEdit {
    let l = (e.line - 1) as u32;
    let line_text = crate::line_of_text(file_text, l as usize);
    TextEdit {
        range: Range {
            start: Position {
                line: l,
                character: crate::char_col_to_utf16(line_text, e.col - 1),
            },
            end: Position {
                line: l,
                character: crate::char_col_to_utf16(line_text, e.end_col - 1),
            },
        },
        new_text: e.new.clone(),
    }
}

/// Every project source a rename might touch: the files under the declaration's
/// app root whose text contains one of `names`, since a reference is a token of
/// that spelling. A `.vyrn` file is its own body; any other file contributes its
/// generator's view, and is no candidate without one.
///
/// The cap is a refusal, not a truncation, and counts only those files: a root
/// of any size is walked, but a file that names the declaration and was never
/// read is a call site the rename never rewrites.
fn candidates(
    decl_file: &str,
    names: &[&str],
    files: &dyn ModuleResolver,
    view: &dyn Fn(&Url) -> Option<String>,
) -> Result<Vec<Source>, String> {
    let decl = std::path::Path::new(decl_file);
    let Some(dir) = decl.parent() else {
        return Ok(Vec::new());
    };
    let root = vyrn_frontend::manifest::app_root(dir);
    let mut paths = Vec::new();
    crate::collect_sources(&root, None, 0, usize::MAX, &[], &mut paths);
    let mut out = Vec::new();
    for path in paths {
        let slash = path.to_string_lossy().replace('\\', "/");
        let Ok(text) = files.read(&slash) else {
            continue;
        };
        if !names.iter().any(|w| text.contains(w)) {
            continue;
        }
        let Ok(uri) = Url::from_file_path(&path) else {
            continue;
        };
        let body = if slash.ends_with(".vyrn") {
            text
        } else {
            match view(&uri) {
                Some(body) => body,
                None => continue,
            }
        };
        out.push(Source { path: slash, body });
    }
    if out.len() > MAX_RENAME_FILES {
        return Err(format!(
            "more than {MAX_RENAME_FILES} source files under {} mention `{}` \u{2014} \
             rename cannot promise to reach every call site, so it has changed nothing",
            root.display(),
            names[0]
        ));
    }
    Ok(out)
}
