//! A `.von` document as the value it holds, checked as the program that returns it.
//!
//! [`program`] makes the text a module, so the one checker decides the keys, the values and the
//! rules, and its diagnostics stand at their places in the document. [`read`] gives the value.
//! What the checker accepted is kept under the hash of the text, and the next command reads that.

use crate::ast::{Expr, Program, Stmt};
use crate::diagnostics::Diagnostic;
use crate::lexer::Tok;
use crate::loader::{DiskResolver, LoadOptions, ModuleResolver};
use crate::schema::Json;

/// Loads and checks a module, in the crate above this one. Every host sets it.
pub static CHECKED: std::sync::OnceLock<Checked> = std::sync::OnceLock::new();
type Checked = fn(&str, &str, &LoadOptions) -> Result<Program, Vec<Diagnostic>>;

/// The function that returns the document's value.
const VALUE: &str = "document";

/// The member of a converted record that names its type, and the module that declares it.
pub const TYPE: &str = "@type";
pub const MODULE: &str = "@module";

/// The document `text` as a module, every token of it at its own line and column. A type that
/// the value names and the header does not comes from the first module of the header that
/// exports it.
fn program(text: &str, path: &str, opts: &LoadOptions) -> Result<(String, bool), Diagnostic> {
    let tokens = crate::lexer::lex(text)?;
    let error = |line, col, why: &str| Diagnostic::error(line, col, "parse", why.to_string());
    let (_, Some(value)) = crate::recognizer::layout(&tokens) else {
        let t = (tokens.iter()).find(|t| !matches!(t.tok, Tok::Doc(_)));
        let (line, col) = t.map_or((1, 1), |t| (t.line, t.col));
        return Err(error(
            line,
            col,
            "a document is its imports and then one value",
        ));
    };
    let value = value as usize;
    let word = |i: usize| match tokens.get(i).map(|t| &t.tok) {
        Some(Tok::Ident(n)) => Some(n.as_str()),
        _ => None,
    };
    let Some(ty) = word(value) else {
        let t = &tokens[value];
        return Err(error(
            t.line,
            t.col,
            "the value of a document is a record, such as `Project { .. }`",
        ));
    };
    let header = &tokens[..value];
    let specs: Vec<&str> = header
        .iter()
        .filter_map(|t| match &t.tok {
            Tok::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let mut named: Vec<&str> = (0..value).filter_map(word).collect();
    let mut adds = String::new();
    let mut texts: Vec<Option<String>> = Vec::new();
    for i in value..tokens.len() {
        let built = matches!(tokens.get(i + 1).map(|t| &t.tok), Some(Tok::LBrace));
        let Some(n) = word(i).filter(|n| built && !named.contains(n)) else {
            continue;
        };
        if texts.is_empty() {
            texts = (specs.iter())
                .map(|s| {
                    let key = crate::loader::resolve_spec(s, path, opts).ok()?;
                    DiskResolver.read(&key).ok()
                })
                .collect();
        }
        let of = format!("export type {n} ");
        let from = texts
            .iter()
            .position(|t| t.as_ref().is_some_and(|t| t.contains(&of)));
        if let Some(k) = from {
            adds.push_str(&format!("import {{ {n} }} from \"{}\" ", specs[k]));
        }
        named.push(n);
    }
    let Some(last) = header.iter().rfind(|t| matches!(t.tok, Tok::Str(_))) else {
        let t = &tokens[value];
        return Err(error(
            t.line,
            t.col,
            "a document starts with the type of its value: `import type { Project } from \"std/project\"`",
        ));
    };
    let offset = |(line, col): (usize, usize)| {
        let start: usize = text
            .split_inclusive('\n')
            .take(line - 1)
            .map(str::len)
            .sum();
        let chars = text[start..].char_indices().map(|(i, _)| i);
        start + chars.chain([text.len() - start]).nth(col - 1).unwrap_or(0)
    };
    let (head, rest) = text.split_at(offset(last.end));
    let at = offset((tokens[value].line, tokens[value].col)) - head.len();
    // A doc comment has no place before an expression.
    let between = rest[..at].replace("///", "// ");
    let fixed = (specs.iter()).all(|s| s.starts_with("std/"));
    Ok((
        format!(
            "{head} {adds}export fn {VALUE}() -> {ty} {{ return{between}{}\n}}",
            &rest[at..]
        ),
        fixed,
    ))
}

/// The value of the document `text` at `path`.
///
/// # Errors
///
/// What the checker refuses, each at its place in the document.
pub fn read(text: &str, path: &str) -> Result<Json, Vec<Diagnostic>> {
    let key = format!("document-{}", crate::hash::sha256_hex(text.as_bytes()));
    let cached = std::env::var_os("VYRN_NO_DOCUMENT_CACHE").is_none();
    if let Some(v) = (cached
        .then(|| crate::manifest::gen_cache_get(&key))
        .flatten())
    .and_then(|t| crate::schema::parse_json(&t).ok())
    {
        return Ok(v);
    }
    let opts = LoadOptions {
        std_root: crate::manifest::std_root(),
        ..LoadOptions::default()
    };
    let (source, fixed) = program(text, path, &opts).map_err(|d| vec![d])?;
    let checked = CHECKED.get().expect("the host set the check");
    let program = checked(&source, path, &opts)?;
    let value = (program.functions.iter().find(|f| f.name == VALUE))
        .and_then(|f| f.body.written()?.stmts.first())
        .and_then(|s| match s {
            Stmt::Return { value: Some(v), .. } => Some(json(v, &program)),
            _ => None,
        });
    let value = value.flatten().ok_or_else(|| {
        vec![Diagnostic::error(
            1,
            1,
            "parse",
            "a document holds literals alone".to_string(),
        )]
    })?;
    if cached && fixed {
        crate::manifest::gen_cache_put(&key, &spelled(&value));
    }
    Ok(value)
}

/// The value the literal `e` writes, or `None` for what is no literal.
fn json(e: &Expr, program: &Program) -> Option<Json> {
    Some(match e {
        Expr::Int(n, ..) => Json::Num(n.to_string().parse().ok()?),
        Expr::Bool(b, ..) => Json::Bool(*b),
        Expr::Str(s, ..) => Json::Str(s.clone()),
        Expr::Var { name, .. } if name == "None" => Json::Null,
        Expr::Call { name, args, .. } if name == "Some" => json(args.first()?, program)?,
        Expr::ArrayLit { elems, .. } => Json::Arr(
            elems
                .iter()
                .map(|e| json(e, program))
                .collect::<Option<_>>()?,
        ),
        Expr::MapLit { entries, .. } => Json::Obj(
            (entries.iter())
                .map(|(k, v)| match k {
                    Expr::Str(k, ..) => Some((k.clone(), json(v, program)?)),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        ),
        Expr::StructLit { name, fields, .. } => {
            let decl = program.type_decls.iter().find(|d| d.name == *name)?;
            let own = decl.written.as_ref().unwrap_or(&decl.name);
            let module = decl.module.as_ref().map_or("", |m| m.as_ref());
            let head = [(TYPE, own.as_str()), (MODULE, module)];
            let head = head.map(|(k, v)| Some((k.to_string(), Json::Str(v.to_string()))));
            let fields = fields
                .iter()
                .map(|(f, v)| Some((f.clone(), json(v, program)?)));
            Json::Obj(head.into_iter().chain(fields).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

/// `v` as JSON text.
fn spelled(v: &Json) -> String {
    let text = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                c if (c as u32) < 32 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out + "\""
    };
    match v {
        Json::Null => "null".to_string(),
        Json::Bool(b) => b.to_string(),
        Json::Num(n) => n.to_string(),
        Json::Str(s) => text(s),
        Json::Arr(items) => format!(
            "[{}]",
            items.iter().map(spelled).collect::<Vec<_>>().join(",")
        ),
        Json::Obj(fields) => {
            let of = |(k, v): &(String, Json)| format!("{}:{}", text(k), spelled(v));
            format!(
                "{{{}}}",
                fields.iter().map(of).collect::<Vec<_>>().join(",")
            )
        }
    }
}

/// TRIAL: the value of a `Project` in the shape the readers of `vyrn.json` take.
pub fn manifest(v: Json) -> Json {
    fn bare(v: Json) -> Json {
        match v {
            Json::Obj(fs) => Json::Obj(
                (fs.into_iter())
                    .filter(|(k, _)| !k.starts_with('@'))
                    .map(|(k, v)| (k, bare(v)))
                    .filter(|(_, v)| match v {
                        Json::Str(s) => !s.is_empty(),
                        Json::Arr(a) => !a.is_empty(),
                        Json::Obj(o) => !o.is_empty(),
                        Json::Null => false,
                        _ => true,
                    })
                    .collect(),
            ),
            Json::Arr(a) => Json::Arr(a.into_iter().map(bare).collect()),
            v => v,
        }
    }
    let take = |fs: &mut Vec<(String, Json)>, k: &str| {
        let i = fs.iter().position(|(f, _)| f == k)?;
        Some(fs.remove(i).1)
    };
    let Json::Obj(mut top) = v else { return v };
    for (key, v) in &mut top {
        let Json::Obj(of) = v else {
            if let (true, Json::Arr(items)) = (key == "languages", v) {
                for l in items {
                    let Json::Obj(l) = l else { continue };
                    let module = take(l, "module").filter(|m| m.as_str() != Some(""));
                    *l = match bare(Json::Obj(std::mem::take(l))) {
                        Json::Obj(l) => l,
                        _ => Vec::new(),
                    };
                    l.push(("module".into(), module.unwrap_or(Json::Null)));
                }
            }
            continue;
        };
        match key.as_str() {
            "libraries" => {
                for (_, lib) in of {
                    let Json::Obj(fs) = lib else { continue };
                    let module = take(fs, MODULE).unwrap_or(Json::Null);
                    let module = module.as_str().unwrap_or("");
                    let by = match module.rfind("/std/") {
                        Some(i) => &module[i + 1..],
                        None => module,
                    };
                    let by = by.trim_end_matches(".vyrn").to_string();
                    fs.push(("by".into(), Json::Str(by)));
                }
            }
            "roles" => {
                for (_, role) in of {
                    let Json::Obj(fs) = role else { continue };
                    let (m, c) = (take(fs, "module"), take(fs, "contract"));
                    let text = |v: &Option<Json>| {
                        v.as_ref().and_then(Json::as_str).unwrap_or("").to_string()
                    };
                    let spec = Json::Str(format!("{}:{}", text(&m), text(&c)));
                    match take(fs, "except") {
                        Some(e @ Json::Arr(_)) => {
                            fs.extend([("contract".into(), spec), ("except".into(), e)])
                        }
                        _ => *role = spec,
                    }
                }
            }
            "format" => {
                if let Some(Json::Bool(true)) = take(of, "tabs") {
                    take(of, "indent");
                    of.push(("indent".into(), Json::Str("tab".into())));
                }
            }
            _ => {}
        }
    }
    if let Some(Json::Obj(build)) = top.iter_mut().find(|(k, _)| k == "build").map(|(_, v)| v) {
        if let Some(p) = take(build, "processor") {
            top.push(("nativeTarget".into(), p));
        }
    }
    let langs = take(&mut top, "languages");
    let Json::Obj(mut top) = bare(Json::Obj(top)) else {
        unreachable!()
    };
    if let Some(l @ Json::Arr(_)) = langs {
        top.push(("languages".into(), l));
    }
    Json::Obj(top)
}
