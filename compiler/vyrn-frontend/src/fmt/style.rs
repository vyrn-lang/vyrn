//! The rules a project's `format` in `vyrn.von`.

use crate::document::Value;
use crate::manifest::glob_path;
use std::path::Path;

/// What a style does with the source's own line breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaks {
    /// They stay, and a line too long gains more.
    Keep,
    /// They go where the text fits on one line.
    Fit,
}

/// How a file is laid out, and which files are left alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    /// The column a line breaks at.
    pub width: u32,
    /// The columns of one level.
    pub indent: u32,
    /// Whether a level is a tab, which counts as `indent` columns.
    pub tabs: bool,
    pub breaks: Breaks,
    /// Whether a list on several lines ends with a `,`.
    pub trailing_comma: bool,
    /// Whether a body of one statement may share a line with its braces.
    pub short_bodies: bool,
    /// Whether the `{` after a head of several lines has a line of its own.
    pub brace_alone: bool,
    /// Whether a blank line stands around a declaration of several lines.
    pub blank_lines: bool,
    /// The most items of a list on one line, by the list's name in the grammar.
    pub most: Vec<(String, u32)>,
    /// The globs of the files the formatter leaves alone.
    pub skip: Vec<String>,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            width: 100,
            indent: 4,
            tabs: false,
            breaks: Breaks::Keep,
            trailing_comma: true,
            short_bodies: true,
            brace_alone: false,
            blank_lines: true,
            most: Vec::new(),
            skip: Vec::new(),
        }
    }
}

impl Style {
    /// Reads the value of the key `format`, whose type holds the rules for each value. A rule it
    /// does not name keeps its default.
    pub fn of(format: Option<&Value>) -> Style {
        let mut style = Style::default();
        let Some(of) = format else {
            return style;
        };
        let number = |v: &Value| match v {
            Value::Int(n) => *n as u32,
            _ => 0,
        };
        for (to, rule) in [
            (&mut style.width, "lineWidth"),
            (&mut style.indent, "indent"),
        ] {
            *to = of.get(rule).map_or(*to, number);
        }
        for (to, rule) in [
            (&mut style.tabs, "tabs"),
            (&mut style.trailing_comma, "trailingComma"),
            (&mut style.short_bodies, "shortBodies"),
            (&mut style.brace_alone, "braceOnOwnLine"),
            (&mut style.blank_lines, "blankLines"),
        ] {
            *to = of.get(rule).map_or(*to, |v| *v == Value::Bool(true));
        }
        if of.text("lineBreaks") == Some("fit") {
            style.breaks = Breaks::Fit;
        }
        let most = of.get("mostPerLine").map_or(&[][..], Value::entries);
        style.most = most
            .iter()
            .map(|(list, n)| (list.clone(), number(n)))
            .collect();
        style.skip = of.texts("skip");
        style
    }

    /// Whether `skip` names `file`, a path under the manifest's directory `dir`.
    pub fn skips(&self, file: &Path, dir: &Path) -> bool {
        let Ok(rel) = file.strip_prefix(dir) else {
            return false;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        self.skip.iter().any(|g| glob_path(g, &rel))
    }
}
