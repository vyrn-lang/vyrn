//! The editor's side of a rename: the edit in the protocol's shape.
//! [`vyrn_frontend::rename`] decides what each reference becomes.

use std::collections::HashMap;

use lsp_types::{Position, PrepareRenameResponse, Range, TextEdit, Url, WorkspaceEdit};
use vyrn_frontend::rename::{edits, NameEdit, Target};
use vyrn_frontend::symbolmap::MappedSymbol;
use vyrn_frontend::RefRange;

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

/// The edit that renames `target` to `new` over the references `found` in each
/// file, whose text `text_of` reads.
pub fn workspace_edit(
    target: &Target,
    new: &str,
    maps: &[MappedSymbol],
    found: &[(Url, Vec<RefRange>)],
    text_of: impl Fn(&Url) -> Option<String>,
) -> Result<WorkspaceEdit, String> {
    let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
    for (uri, edits) in edits(target, new, maps, found)? {
        let text = text_of(&uri).ok_or_else(|| format!("`{uri}` cannot be read"))?;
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
