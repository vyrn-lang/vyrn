//! Build settings: `export setting lowest: Level = Trace` declares a constant whose value a
//! build may give, by `--set std/log.lowest=Warn` or `vyrn.json`.
//!
//! A given value replaces the default in the text of the module that declares the setting
//! ([`Settings::apply`]), before anything reads the module. So the check, a generator and
//! every cache, whose keys hash that text, read one value, and nothing after the load knows
//! that a build gave it.

use crate::ast::{Expr, GlobalDecl, Type, TypeDecl, UnOp};
use crate::lexer::Tok;
use crate::loader::{resolve_spec, LoadOptions, ModuleResolver};
use crate::manifest::real_path;

/// The values a build gives, by the module that declares each setting.
#[derive(Debug, Clone, Default)]
pub struct Settings(Vec<Given>);

/// The values given to one module: its key, its file where it is one, and each setting's
/// name and value.
#[derive(Debug, Clone)]
struct Given {
    key: String,
    file: Option<String>,
    values: Vec<(String, String)>,
}

impl Settings {
    /// The settings `given` names, each `module.name` and a value, where a later one wins. A
    /// module is written as an import in `root`, the project's directory, writes it, and a
    /// file of the project may leave out `./`.
    ///
    /// # Errors
    ///
    /// No such module or setting, or a value its type does not hold.
    pub fn new(
        given: &[(String, String)],
        root: &str,
        opts: &LoadOptions,
        resolver: &dyn ModuleResolver,
    ) -> Result<Settings, String> {
        let mut out = Settings::default();
        let importer = match root {
            "" => "vyrn.json".to_string(),
            dir => format!("{dir}/vyrn.json"),
        };
        for (at, value) in given {
            let Some((spec, name)) = at.rsplit_once('.').filter(|(s, _)| !s.is_empty()) else {
                return Err(format!(
                    "`{at}` names no setting: write its module and its name, as in `std/log.lowest`"
                ));
            };
            let read = |spec: &str| {
                let key = resolve_spec(spec, &importer, opts)?;
                resolver.read(&key).map(|text| (key, text))
            };
            let (key, text) = read(spec)
                .or_else(|e| read(&format!("./{spec}")).map_err(|_| e))
                .map_err(|e| format!("no module `{spec}` for the setting `{at}`: {e}"))?;
            fits(&text, at, spec, name, value)?;
            let i = (out.0.iter().position(|g| g.key == key)).unwrap_or_else(|| {
                out.0.push(Given {
                    file: real_path(&key),
                    key,
                    values: Vec::new(),
                });
                out.0.len() - 1
            });
            let values = &mut out.0[i].values;
            values.retain(|(n, _)| n != name);
            values.push((name.to_string(), value.clone()));
        }
        Ok(out)
    }

    fn of(&self, key: &str) -> Option<&Given> {
        let file = || real_path(key);
        (self.0.iter())
            .find(|g| g.key == key)
            .or_else(|| self.0.iter().find(|g| g.file.is_some() && g.file == file()))
    }

    /// Whether a value is given to a setting of the module `key`, so its text is not its
    /// file's.
    pub fn change(&self, key: &str) -> bool {
        self.of(key).is_some()
    }

    /// The `text` of the module `key` with each value given to it in place of the default.
    pub fn apply(&self, key: &str, mut text: String) -> String {
        for (name, value) in self.of(key).into_iter().flat_map(|g| &g.values) {
            if let Some(at) = default_of(&text, name) {
                text.replace_range(at, value);
            }
        }
        text
    }
}

/// The bytes of `text` that write the default of the setting `name`.
fn default_of(text: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let tokens = crate::lexer::lex(text).ok()?;
    let word = |t: &Tok, w: &str| matches!(t, Tok::Ident(n) if n == w);
    let at = tokens.windows(3).position(|w| {
        word(&w[0].tok, "setting") && word(&w[1].tok, name) && w[2].tok == Tok::Colon
    })?;
    let from = at + tokens[at..].iter().position(|t| t.tok == Tok::Eq)? + 1;
    let mut last = from + usize::from(tokens[from].tok == Tok::Minus);
    if (tokens.get(last + 1..last + 3))
        .is_some_and(|w| w[0].tok == Tok::LBrace && w[1].tok == Tok::RBrace)
    {
        last += 2;
    }
    let first = &tokens[from];
    let offset = |(line, col): (usize, usize)| {
        let start: usize = text
            .split_inclusive('\n')
            .take(line - 1)
            .map(str::len)
            .sum();
        let chars = text[start..].char_indices().map(|(i, _)| i);
        start + chars.chain([text.len() - start]).nth(col - 1).unwrap_or(0)
    };
    Some(offset((first.line, first.col))..offset(tokens.get(last)?.end))
}

/// Refuses a `value` the setting `name` of the module `text` does not hold. A union another
/// module declares is left to the check, which knows its members.
fn fits(text: &str, at: &str, spec: &str, name: &str, value: &str) -> Result<(), String> {
    let list = |ns: &[String]| {
        let ns: Vec<String> = ns.iter().map(|n| format!("`{n}`")).collect();
        ns.join(", ")
    };
    let program = match crate::lexer::lex(text) {
        Ok(tokens) => crate::parser::parse_accum(tokens).0,
        Err(e) => return Err(format!("`{spec}` does not parse: {}", e.message)),
    };
    let settings: Vec<&GlobalDecl> = program.globals.iter().filter(|g| g.setting).collect();
    let Some(ty) = (settings.iter().find(|g| g.name == name)).and_then(|g| g.ty.as_ref()) else {
        let known: Vec<String> = settings.iter().map(|g| g.name.clone()).collect();
        return Err(match known.is_empty() {
            true => format!("`{spec}` declares no setting, so `{at}` sets nothing"),
            false => format!("`{spec}` has no setting `{name}`, only {}", list(&known)),
        });
    };
    let refuse = |of: String| Err(format!("`{at}` is {of}, not `{value}`"));
    if *ty == Type::Bool {
        return match value {
            "true" | "false" => Ok(()),
            _ => refuse("`true` or `false`".to_string()),
        };
    }
    if ty.is_integral() {
        // Written as the language writes it: `+5` parses here and not in the module.
        return match value.parse::<i128>() {
            Ok(n) if n.to_string() == value => Ok(()),
            _ => refuse("an integer".to_string()),
        };
    }
    let members = (program.type_decls.iter())
        .find(|d| matches!(ty, Type::Named(n) if n.as_str() == d.name))
        .and_then(members);
    match members {
        Some(ms) if !ms.iter().any(|m| m == value) => refuse(format!("one of {}", list(&ms))),
        // One name, so a value never writes other code into the module.
        None if !value.chars().all(|c| c.is_alphanumeric() || c == '_') || value.is_empty() => {
            refuse("a name".to_string())
        }
        _ => Ok(()),
    }
}

/// The names of the members of the union `d`.
fn members(d: &TypeDecl) -> Option<Vec<String>> {
    match &d.base {
        Type::Union(ms) => (ms.iter())
            .map(|m| match m {
                Type::Named(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// Whether a setting may have the type `ty`: a `Bool`, an integer, or a union whose members
/// have no fields.
pub fn settable(ty: &Type, decl: &dyn Fn(&str) -> Option<Type>) -> bool {
    let Type::Named(n) = ty else {
        return *ty == Type::Bool || ty.is_integral();
    };
    let empty = |t: &Type| {
        matches!(t, Type::Named(m)
            if matches!(decl(m), Some(Type::Record(fs)) if fs.is_empty()))
    };
    match decl(n) {
        Some(Type::Union(ms)) => ms.iter().all(empty),
        Some(Type::Enum(vs)) => vs.iter().all(|v| v.payload.is_empty()),
        _ => false,
    }
}

/// Whether `e` is written as a value a build could give.
pub fn constant(e: &Expr) -> bool {
    match e {
        Expr::Int(..) | Expr::Bool(..) | Expr::Var { .. } => true,
        Expr::StructLit { fields, .. } => fields.is_empty(),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => matches!(&**expr, Expr::Int(..)),
        _ => false,
    }
}
