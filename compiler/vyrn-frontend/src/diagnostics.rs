//! Structured diagnostics. Every stage (lex, parse, check, movecheck) reports a
//! [`Diagnostic`] with a position, a severity, its stage and a message;
//! [`Diagnostic::render`] gives the `"line {N}: {message}"` string the CLI and
//! the tests expect, and the LSP reads the ranges.

/// How serious a diagnostic is.
///
/// An `Error` fails the load; a `Warning` rides a load that succeeded.
/// Errors travel in the `Err` arm of `vyrn_lower::load` and warnings
/// beside the program, so a warning never changes an exit code or a byte of
/// output.
use crate::rules::Rule;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// A problem found in a Vyrn source, with position and provenance.
///
/// Every position is 1-based and counted in Unicode scalar values (`char`s),
/// as the lexer numbers them; the LSP adapter subtracts one. LSP defaults to
/// UTF-16 units, which differ only after a character outside the Basic
/// Multilingual Plane on the same line; one convention for every stage is
/// worth that.
///
/// `col` and `end_col` are `0` when a stage knows only the line (the range is
/// the whole line); an `end_col` of `0` otherwise means a single character.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    /// The module the problem is in, when it is not the root. `None`
    /// means the file being compiled.
    pub file: Option<String>,
    /// 1-based source line.
    pub line: usize,
    /// 1-based start column, or `0` for the whole line.
    pub col: usize,
    /// 1-based inclusive end column, or `0` for the whole line or one character.
    pub end_col: usize,
    pub severity: Severity,
    /// `"lex"` | `"parse"` | `"check"` | `"movecheck"`.
    pub stage: &'static str,
    pub message: String,
    /// The row of `rules.rs` that states this diagnostic, if any; `message` is
    /// its rendering, then a fix line for each of `more`.
    pub rule: Option<Rule>,
    /// The ways out a site chose by its own state, under the rule's own.
    pub more: Vec<Rule>,
    /// The edits among the ways out that a program can apply, by position.
    /// A way out whose position is unknown has no entry here, only its line in
    /// the menu.
    pub fixes: Vec<Fix>,
    /// A secondary note: the generated location of a diagnostic
    /// remapped to its origin file, or why an origin directive could not be
    /// followed.
    pub note: Option<String>,
    /// Set once [`crate::origin::OriginMaps::remap`] moved this diagnostic out of
    /// a generated module onto the input file it came from.
    /// `file` then names a real file, and the LSP publishes against its URI.
    pub from_generated: bool,
}

impl Diagnostic {
    /// Builds an error for `stage` at `(line, col)` from text written outside the
    /// frontend; `col == 0` means the whole line. The frontend's own sentences are
    /// [`Rule`]s: see [`Diagnostic::refusal`].
    pub fn error(line: usize, col: usize, stage: &'static str, message: String) -> Self {
        Diagnostic {
            file: None,
            line,
            col,
            end_col: 0,
            severity: Severity::Error,
            stage,
            message,
            rule: None,
            more: Vec::new(),
            fixes: Vec::new(),
            note: None,
            from_generated: false,
        }
    }

    /// Builds the error that states `rule` for `stage` at `(line, col)`.
    pub fn refusal(line: usize, col: usize, stage: &'static str, rule: Rule) -> Self {
        Diagnostic::refusal_with(line, col, stage, rule, Vec::new())
    }

    /// Builds the error that states `rule` for `stage` at `(line, col)`, with
    /// `more` ways out under the row's own.
    pub fn refusal_with(
        line: usize,
        col: usize,
        stage: &'static str,
        rule: Rule,
        more: Vec<Rule>,
    ) -> Self {
        let message = menu(rule.render(), more.iter().map(Rule::render));
        Diagnostic {
            rule: Some(rule),
            more,
            ..Diagnostic::error(line, col, stage, message)
        }
    }

    /// Builds a warning for `stage` at `(line, col)`: advice about a program that
    /// compiled, printed without touching an exit code.
    pub fn warning(line: usize, col: usize, stage: &'static str, message: String) -> Self {
        Diagnostic {
            severity: Severity::Warning,
            ..Diagnostic::error(line, col, stage, message)
        }
    }

    /// Builds the warning that states `rule` for `stage` at `(line, col)`.
    pub fn advice(line: usize, col: usize, stage: &'static str, rule: Rule) -> Self {
        Diagnostic {
            severity: Severity::Warning,
            ..Diagnostic::refusal(line, col, stage, rule)
        }
    }

    /// Where the rule names two types and they are cases of one union
    /// ([`crate::types::other_case`]), adds the fix that names the union, and
    /// where one holds an `any P`, the way into or out of it.
    /// [`Diagnostic::speak`] spells it.
    pub fn name_union(&mut self, decls: &Vec<crate::ast::TypeDecl>) {
        let types = self.rule.as_ref().map(Rule::types).unwrap_or_default();
        let [a, b] = types[..] else {
            return;
        };
        if let Some(way) = crate::any::way(a, b) {
            self.more.push(way);
            return;
        }
        if let Some(u) = crate::types::other_case(
            a,
            b,
            &crate::types::Read {
                types: decls,
                module: self.file.as_deref(),
            },
        ) {
            let union = crate::rules::DeclName(&u.name);
            (self.more).push(crate::rules::rule!(OtherCase, union, a, b));
        }
    }

    /// Renders the rule's sentence again, as `spellings` spell it in the
    /// diagnostic's module. A name a rule holds as text, and one in a diagnostic
    /// without a rule, reads as written ([`crate::ast::Spellings::unlink`]).
    pub fn speak(&mut self, spellings: &crate::ast::Spellings) {
        if let Some(rule) = &self.rule {
            let speech = spellings.speech(self.file.as_deref());
            let more = self.more.iter().map(|r| r.render_in(&speech));
            self.message = menu(rule.render_in(&speech), more);
        }
        spellings.unlink(&mut self.message);
    }

    /// The file a reader sees the diagnostic in, `root` when it names none, as
    /// [`crate::loader::shown_key`] spells it under `std_root`: no printed line
    /// holds a control byte or the machine's std directory.
    pub fn shown_file(&self, root: &str, std_root: Option<&str>) -> String {
        crate::loader::shown_key(self.file.as_deref().unwrap_or(root), std_root)
    }

    /// Places the diagnostic in `file`; `None` means the root module.
    pub fn in_file(self, file: Option<impl Into<String>>) -> Self {
        let file = file.map(Into::into);
        Diagnostic { file, ..self }
    }

    /// Narrows the diagnostic to the 1-based columns `col..=end_col`.
    pub fn at(self, col: usize, end_col: usize) -> Self {
        Diagnostic {
            col,
            end_col,
            ..self
        }
    }

    /// Adds the edits `fixes` that a program can apply.
    pub fn with_fixes(self, fixes: Vec<Fix>) -> Self {
        Diagnostic { fixes, ..self }
    }

    pub fn with_note(self, note: String) -> Self {
        Diagnostic {
            note: Some(note),
            ..self
        }
    }

    /// The message as its sentence and the ways out [`menu`] put under it.
    pub fn sentence_and_ways(&self) -> (&str, Vec<&str>) {
        let line = format!("\n  {FIX}");
        let mut parts = self.message.split(line.as_str());
        (parts.next().unwrap_or_default(), parts.collect())
    }

    /// Renders `"line {N}: {message}"`, independent of the columns so the CLI
    /// output and the tests stay stable.
    pub fn render(&self) -> String {
        format!("line {}: {}", self.line, self.message)
    }
}

/// An edit that resolves a diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Insert `.copy()` at the 1-based `(line, col)`: the column just past the
    /// end of the path whose value is taken.
    Copy { line: usize, col: usize },
    /// Delete `len` characters at the 1-based `(line, col)`: the `consume `
    /// before a place that a [`Fix::Copy`] now copies, since `consume p.f.copy()`
    /// is refused.
    Unconsume { line: usize, col: usize, len: usize },
}

impl Fix {
    /// The edit as `(line, col, characters deleted, text inserted)`.
    pub fn edit(self) -> (usize, usize, usize, &'static str) {
        match self {
            Fix::Copy { line, col } => (line, col, 0, ".copy()"),
            Fix::Unconsume { line, col, len } => (line, col, len, ""),
        }
    }
}

/// Opens a fix line under a refusal's sentence.
const FIX: &str = "fix: ";

/// Appends one `  fix: ...` line per way out of `sentence`, in order.
pub fn menu(sentence: String, fixes: impl IntoIterator<Item = impl std::fmt::Display>) -> String {
    let mut message = sentence;
    for f in fixes {
        message.push_str(&format!("\n  {FIX}{f}"));
    }
    message
}
