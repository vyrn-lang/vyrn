//! The rules of a project's `"format"` in `vyrn.json`.

use crate::manifest::{glob_path, json_kind, object};
use crate::recognizer::LISTS;
use crate::schema::Json;
use std::path::Path;

/// What a style does with the source's own line breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaks {
    /// They stay, and a line too long gains more.
    Keep,
    /// They go where the text fits on one line.
    Fit,
}

/// Where a condition that takes several lines breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parts {
    /// Before each of its parts.
    Each,
    /// Where the next part does not fit.
    Fill,
    /// Before a part about another name than the one before it.
    Subject,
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
    pub parts: Parts,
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
            parts: Parts::Each,
            trailing_comma: true,
            short_bodies: true,
            brace_alone: false,
            blank_lines: true,
            most: Vec::new(),
            skip: Vec::new(),
        }
    }
}

/// The names `names` in a sentence.
fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let all: Vec<String> = names.into_iter().map(|n| format!("`{n}`")).collect();
    all.join(", ")
}

fn whole(v: &Json, at: &str, least: u32) -> Result<u32, String> {
    match v {
        Json::Num(n) if n.fract() == 0.0 && *n >= f64::from(least) && *n <= f64::from(u16::MAX) => {
            Ok(*n as u32)
        }
        Json::Num(n) => Err(format!(
            "`{at}` must be a whole number from {least} to {}, found {n}",
            u16::MAX
        )),
        other => Err(format!(
            "`{at}` must be a number, found {}",
            json_kind(other)
        )),
    }
}

fn truth(v: &Json, at: &str) -> Result<bool, String> {
    match v {
        Json::Bool(b) => Ok(*b),
        other => Err(format!(
            "`{at}` must be true or false, found {}",
            json_kind(other)
        )),
    }
}

impl Style {
    /// Reads the value of the key `format`. A rule it does not name keeps its default.
    pub fn of(format: Option<&Json>) -> Result<Style, String> {
        const RULES: &[&str] = &[
            "lineWidth",
            "indent",
            "lineBreaks",
            "trailingComma",
            "shortBodies",
            "braceOnOwnLine",
            "blankLines",
            "mostPerLine",
            "skip",
        ];
        let mut style = Style::default();
        let Some(format) = format else {
            return Ok(style);
        };
        for (rule, v) in object(format, "format", " of formatting rules")? {
            let at = format!("format.{rule}");
            match rule.as_str() {
                "lineWidth" => style.width = whole(v, &at, 1)?,
                "indent" => match v {
                    Json::Str(s) if s == "tab" => style.tabs = true,
                    Json::Str(s) => {
                        return Err(format!("`{at}` must be a number or \"tab\", found \"{s}\""))
                    }
                    n => style.indent = whole(n, &at, 0)?,
                },
                "lineBreaks" => {
                    style.breaks = match v {
                        Json::Str(s) if s == "keep" => Breaks::Keep,
                        Json::Str(s) if s == "fit" => Breaks::Fit,
                        Json::Str(s) => {
                            return Err(format!(
                                "`{at}` must be \"keep\" or \"fit\", found \"{s}\""
                            ))
                        }
                        other => {
                            return Err(format!(
                                "`{at}` must be \"keep\" or \"fit\", found {}",
                                json_kind(other)
                            ))
                        }
                    }
                }
                "trailingComma" => style.trailing_comma = truth(v, &at)?,
                "shortBodies" => style.short_bodies = truth(v, &at)?,
                "braceOnOwnLine" => style.brace_alone = truth(v, &at)?,
                "blankLines" => style.blank_lines = truth(v, &at)?,
                "mostPerLine" => {
                    for (list, n) in object(v, &at, " of numbers")? {
                        if !LISTS.contains(&list.as_str()) {
                            return Err(format!(
                                "`{at}.{list}` names no list (expected one of: {})",
                                listed(LISTS.iter().copied())
                            ));
                        }
                        let n = whole(n, &format!("{at}.{list}"), 1)?;
                        style.most.push((list.clone(), n));
                    }
                }
                "skip" => {
                    let Json::Arr(globs) = v else {
                        return Err(format!(
                            "`{at}` must be an array of glob strings, found {}",
                            json_kind(v)
                        ));
                    };
                    for g in globs {
                        let Json::Str(g) = g else {
                            return Err(format!(
                                "`{at}` must be an array of glob strings, found {} in it",
                                json_kind(g)
                            ));
                        };
                        style.skip.push(g.clone());
                    }
                }
                _ => {
                    return Err(format!(
                        "`{at}` is no formatting rule (expected one of: {})",
                        listed(RULES.iter().copied())
                    ))
                }
            }
        }
        Ok(style)
    }

    /// Reads the style out of the manifest text `json`.
    pub fn of_manifest(json: &str) -> Result<Style, String> {
        let doc = crate::schema::parse_json(json).map_err(|e| format!("not valid JSON: {e}"))?;
        Style::of(doc.get("format"))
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
