//! A `.von` document as the value it holds, checked as the program that returns it.
//!
//! [`program`] makes the text a module, so the one checker decides the keys, the values and the
//! rules, and its diagnostics stand at their places in the document. [`read`] gives the value.
//! What the checker accepted is kept, and the next command reads that.

use crate::ast::{Expr, Program, Stmt, UnOp};
use crate::diagnostics::Diagnostic;
use crate::lexer::Tok;
use crate::loader::{resolve_spec, LoadOptions, ModuleResolver};

/// Loads and checks a module. The checker of bodies stands in the crate above this one, so
/// `vyrn_lower::read_documents` sets it, which every host calls first.
pub static CHECKED: std::sync::OnceLock<Checked> = std::sync::OnceLock::new();
type Checked =
    fn(&str, &str, &LoadOptions, &dyn ModuleResolver) -> Result<Program, Vec<Diagnostic>>;

/// The function that returns the document's value.
const VALUE: &str = "document";

/// A value a document holds. A field whose value is empty is left out, and a missing one reads as the
/// empty value of its kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
    /// `module` declares the type: the specifier the header imports it by.
    Record {
        ty: String,
        module: String,
        fields: Vec<(String, Value)>,
    },
}

impl Value {
    /// The value of the field or the key `name`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.entries()
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    /// The fields of a record, or the keys of a map.
    pub fn entries(&self) -> &[(String, Value)] {
        match self {
            Value::Map(of) | Value::Record { fields: of, .. } => of,
            _ => &[],
        }
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Value::List(items) => items,
            _ => &[],
        }
    }

    /// The text of the field `name`, if it is not empty.
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Text(s) => Some(s).filter(|s| !s.is_empty()).map(String::as_str),
            _ => None,
        }
    }

    /// The texts of the list `name`.
    pub fn texts(&self, name: &str) -> Vec<String> {
        let items = self.get(name).map_or(&[][..], Value::items);
        items
            .iter()
            .filter_map(Value::as_text)
            .map(str::to_string)
            .collect()
    }

    /// The keys of the map `name`, each with its text.
    pub fn pairs(&self, name: &str) -> Vec<(String, String)> {
        let of = self.get(name).map_or(&[][..], Value::entries);
        of.iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_text()?.to_string())))
            .collect()
    }

    pub fn flag(&self, name: &str) -> bool {
        self.get(name) == Some(&Value::Bool(true))
    }

    /// The value as words: each of a list, `key=value` of a map, and none for what is empty.
    pub fn words(&self) -> Vec<String> {
        match self {
            Value::None => Vec::new(),
            Value::Text(s) if s.is_empty() => Vec::new(),
            Value::Text(s) => vec![s.clone()],
            Value::Bool(b) => vec![b.to_string()],
            Value::Int(n) => vec![n.to_string()],
            Value::List(items) => items.iter().flat_map(Value::words).collect(),
            Value::Map(of) => (of.iter())
                .flat_map(|(k, v)| v.words().into_iter().map(move |v| format!("{k}={v}")))
                .collect(),
            Value::Record { ty, .. } => vec![ty.clone()],
        }
    }

    fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    /// The value the JSON text `json` writes, its objects as maps, for the tests of a reader.
    #[cfg(test)]
    pub fn of_json(json: &str) -> Value {
        use crate::schema::Json;
        fn of(v: Json) -> Value {
            match v {
                Json::Null => Value::None,
                Json::Bool(b) => Value::Bool(b),
                Json::Num(n) => Value::Int(n as i64),
                Json::Str(s) => Value::Text(s),
                Json::Arr(items) => Value::List(items.into_iter().map(of).collect()),
                Json::Obj(fields) => {
                    Value::Map(fields.into_iter().map(|(k, v)| (k, of(v))).collect())
                }
            }
        }
        of(crate::schema::parse_json(json).expect("JSON"))
    }

    /// Writes the value for [`Value::read`]: a letter for its kind, then its size and its parts.
    fn write(&self, out: &mut String) {
        let text = |out: &mut String, s: &str| out.push_str(&format!("{}:{s}", s.len()));
        let keyed = |out: &mut String, of: &[(String, Value)]| {
            out.push_str(&format!("{}:", of.len()));
            for (k, v) in of {
                text(out, k);
                v.write(out);
            }
        };
        match self {
            Value::None => out.push('n'),
            Value::Bool(b) => out.push(if *b { 't' } else { 'f' }),
            Value::Int(n) => out.push_str(&format!("i{n}:")),
            Value::Text(s) => {
                out.push('s');
                text(out, s);
            }
            Value::List(items) => {
                out.push_str(&format!("l{}:", items.len()));
                items.iter().for_each(|v| v.write(out));
            }
            Value::Map(of) => {
                out.push('m');
                keyed(out, of);
            }
            Value::Record { ty, module, fields } => {
                out.push('r');
                text(out, ty);
                text(out, module);
                keyed(out, fields);
            }
        }
    }

    /// Reads what [`Value::write`] wrote off the front of `at`. `None`: a damaged file.
    fn read(at: &mut &str) -> Option<Value> {
        fn number<T: std::str::FromStr>(at: &mut &str) -> Option<T> {
            let (n, rest) = at.split_once(':')?;
            *at = rest;
            n.parse().ok()
        }
        fn text(at: &mut &str) -> Option<String> {
            let n: usize = number(at)?;
            let s = at.get(..n)?;
            *at = &at[n..];
            Some(s.to_string())
        }
        fn keyed(at: &mut &str) -> Option<Vec<(String, Value)>> {
            let n: usize = number(at)?;
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                out.push((text(at)?, Value::read(at)?));
            }
            Some(out)
        }
        let kind = at.chars().next()?;
        *at = &at[kind.len_utf8()..];
        Some(match kind {
            'n' => Value::None,
            't' | 'f' => Value::Bool(kind == 't'),
            'i' => Value::Int(number(at)?),
            's' => Value::Text(text(at)?),
            'l' => {
                let n: usize = number(at)?;
                Value::List((0..n).map(|_| Value::read(at)).collect::<Option<_>>()?)
            }
            'm' => Value::Map(keyed(at)?),
            'r' => Value::Record {
                ty: text(at)?,
                module: text(at)?,
                fields: keyed(at)?,
            },
            _ => return None,
        })
    }
}

/// A document as a module.
struct Module {
    source: String,
    /// What its header imports from, each specifier once.
    specs: Vec<String>,
    /// Where the text goes on after its value, or is no value.
    unread: Option<(usize, usize)>,
}

/// The token after the imports `tokens` starts with.
fn after_imports(tokens: &[crate::lexer::Token]) -> usize {
    let mut at = 0;
    loop {
        match &tokens[at].tok {
            Tok::Doc(_) => at += 1,
            Tok::Import => {
                let from = tokens[at..]
                    .iter()
                    .position(|t| matches!(t.tok, Tok::Str(_)));
                at += from.map_or(tokens.len() - at - 1, |i| i + 1);
            }
            _ => return at,
        }
    }
}

/// Where the 1-based line and column stand in `text`.
fn offset(text: &str, (line, col): (usize, usize)) -> usize {
    let lines = text.split_inclusive('\n').take(line - 1);
    let start: usize = lines.map(str::len).sum();
    let chars = text[start..].char_indices().map(|(i, _)| i);
    start + chars.chain([text.len() - start]).nth(col - 1).unwrap_or(0)
}

/// The document `text` with `key: value` in the map `field` of its record, in place of an entry
/// of that key. All else stays as it is written. `None` if the document holds no record.
pub fn with_entry(text: &str, field: &str, key: &str, value: &str) -> Option<String> {
    let tokens = crate::lexer::lex(text).ok()?;
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let entry = format!("{}: {}", quoted(key), quoted(value));
    let start = |i: usize| offset(text, (tokens[i].line, tokens[i].col));
    let end = |i: usize| offset(text, tokens[i].end);
    // The items of the bracket at `open`: where each begins, and the bracket that closes it.
    let items = |open: usize| {
        let (mut depth, mut at, mut fresh) = (0usize, Vec::new(), true);
        for (i, t) in tokens.iter().enumerate().skip(open + 1) {
            match &t.tok {
                Tok::RBrace | Tok::RBracket | Tok::RParen if depth == 0 => return Some((at, i)),
                Tok::Comma if depth == 0 => {
                    fresh = true;
                    continue;
                }
                Tok::LBrace | Tok::LBracket | Tok::LParen => depth += 1,
                Tok::RBrace | Tok::RBracket | Tok::RParen => depth -= 1,
                _ => {}
            }
            if std::mem::take(&mut fresh) {
                at.push(i);
            }
        }
        None
    };
    // Puts `item` before the bracket `close`, on a line of its own where the bracket has one.
    let add = |item: &str, close: usize| {
        let last = close - 1;
        let comma = match tokens[last].tok {
            Tok::Comma | Tok::LBrace | Tok::LBracket => "",
            _ => ",",
        };
        let (at, to) = (end(last), start(close));
        let line = text[..to].rfind('\n').map_or(0, |i| i + 1);
        let own = &text[line..to];
        match own.trim().is_empty() {
            true => format!(
                "{}{comma}{}{own}    {item},\n{}",
                &text[..at],
                &text[at..line],
                &text[line..]
            ),
            false => {
                let space = if comma.is_empty() { "" } else { " " };
                format!("{}{comma}{space}{item}{}", &text[..at], &text[to..])
            }
        }
    };
    let (_, Some(top)) = crate::recognizer::layout(&tokens) else {
        return None;
    };
    let open = (top as usize..tokens.len()).find(|i| tokens[*i].tok == Tok::LBrace)?;
    let (fields, close) = items(open)?;
    let named = |i: &usize| matches!(&tokens[*i].tok, Tok::Ident(n) if n.as_str() == field);
    let Some(of) = fields.into_iter().find(named) else {
        let own = text[..start(close)].ends_with('\n');
        let map = format!("{field}: [\n        {entry},\n    ]");
        return Some(match own {
            true => add(&map, close),
            false => {
                let head = text[..start(close)].trim_end();
                let comma = if head.ends_with(['{', ',']) { "" } else { "," };
                format!("{head}{comma}\n    {map},\n{}", &text[start(close)..])
            }
        });
    };
    let (entries, close) = items(of + 2)?;
    for i in entries {
        if tokens[i].tok == Tok::Str(key.to_string()) {
            return Some(format!(
                "{}{entry}{}",
                &text[..start(i)],
                &text[end(i + 2)..]
            ));
        }
        // `[:]`, a map without entries.
        if tokens[i].tok == Tok::Colon {
            return Some(format!("{}{entry}{}", &text[..start(i)], &text[end(i)..]));
        }
    }
    Some(add(&entry, close))
}

/// The text of the module that the document `text` is to the checker, each token at its own line
/// and column, for a tool that looks into it.
///
/// # Errors
///
/// What keeps the text from being one: it does not lex, or it has no header or no value.
pub fn module_text(
    text: &str,
    path: &str,
    opts: &LoadOptions,
    files: &dyn ModuleResolver,
) -> Result<String, Diagnostic> {
    program(text, path, opts, files).map(|m| m.source)
}

/// The place of the first number among `tokens` that is not plain decimal or that no type holds,
/// and what is wrong. The tokens stand in the order of `text`, so one walk over it finds them all.
fn odd_number(text: &str, tokens: &[crate::lexer::Token]) -> Option<(usize, usize, &'static str)> {
    let mut lines = text.split('\n').enumerate();
    let mut line = (0, "");
    // The byte and the column where the walk stands in `line`.
    let mut at = (0, 1);
    for (i, t) in tokens.iter().enumerate() {
        if !matches!(t.tok, Tok::Int(_) | Tok::Float(_)) {
            continue;
        }
        while line.0 < t.line {
            let (i, l) = lines.next()?;
            line = (i + 1, l);
            at = (0, 1);
        }
        let mut to = |col: usize| {
            let rest = line.1[at.0..].chars();
            at.0 += rest.take(col - at.1).map(char::len_utf8).sum::<usize>();
            at.1 = col;
            at.0
        };
        let from = to(t.col);
        let number = &line.1[from..to(t.end.1)];
        let digits = number
            .bytes()
            .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b));
        let zero = number.len() > 1 && number.starts_with('0') && !number.starts_with("0.");
        if !digits || zero {
            let why = "a document writes a number in decimal, with no zero before it and no `_`";
            return Some((t.line, t.col, why));
        }
        // The lexer keeps an integer's bits, so the sign would turn a large one into another.
        let negative = i > 0 && tokens[i - 1].tok == Tok::Minus;
        let held = match t.tok {
            Tok::Int(_) => !negative || number.parse::<u64>().is_ok_and(|n| n <= 1 << 63),
            _ => number.parse::<f64>().is_ok_and(f64::is_finite),
        };
        if !held {
            return Some((t.line, t.col, "no type holds this number"));
        }
    }
    None
}

/// The document `text` as a module, every token of it at its own line and column. A type that
/// the value names and the header does not comes from the first module of the header that
/// exports it.
fn program(
    text: &str,
    path: &str,
    opts: &LoadOptions,
    files: &dyn ModuleResolver,
) -> Result<Module, Diagnostic> {
    let tokens = crate::lexer::lex(text)?;
    let error = |line, col, why: &str| Diagnostic::error(line, col, "parse", why.to_string());
    let (_, read) = crate::recognizer::layout(&tokens);
    // What the grammar does not read stands in the module too, so the parser says where it is wrong.
    let value = read.map_or_else(|| after_imports(&tokens), |v| v as usize);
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
    for (i, t) in tokens.iter().enumerate().skip(value) {
        let before = i.checked_sub(1).map(|i| &tokens[i]);
        let apart = before.is_some_and(|b| b.tok == Tok::Minus && b.end != (t.line, t.col));
        let called = before.is_some_and(|b| matches!(b.tok, Tok::Ident(_)));
        let why = match t.tok {
            Tok::Int(_) | Tok::Float(_) if apart => {
                "a document writes the `-` of a number right before it"
            }
            Tok::LParen if !called => "a document writes a value with no parentheses around it",
            _ => continue,
        };
        return Err(error(t.line, t.col, why));
    }
    if let Some((line, col, why)) = odd_number(text, &tokens[value..]) {
        return Err(error(line, col, why));
    }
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
                    let key = resolve_spec(s, path, opts).ok()?;
                    files.read(&key).ok()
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
    let (head, rest) = text.split_at(offset(text, last.end));
    let at = offset(text, (tokens[value].line, tokens[value].col)) - head.len();
    // A doc comment has no place before an expression.
    let between = rest[..at].replace("///", "// ");
    let source = format!(
        "{head} {adds}export fn {VALUE}() -> {ty} {{ return{between}{}\n}}",
        &rest[at..]
    );
    let specs = specs.into_iter().map(str::to_string).collect();
    let unread = read
        .is_none()
        .then(|| (tokens[value].line, tokens[value].col));
    Ok(Module {
        source,
        specs,
        unread,
    })
}

/// The name the kept value of `text` has. It holds the stamp of each module of the header, so a
/// change of one reads the document again. `None` keeps nothing: a module that is not std's may
/// import another that changes.
fn kept(text: &str, path: &str, opts: &LoadOptions, files: &dyn ModuleResolver) -> Option<String> {
    let mut all = text.to_string();
    let header = text
        .lines()
        .take_while(|l| !l.starts_with(|c: char| c.is_ascii_uppercase()));
    let froms = header
        .filter(|l| !l.starts_with('/'))
        .flat_map(|l| l.split(" from \"").skip(1));
    for spec in froms.filter_map(|s| s.split('"').next()) {
        if !spec.starts_with("std/") {
            return None;
        }
        let file = resolve_spec(spec, path, opts).ok()?;
        all.push_str(&format!("\n{file} {}", files.stamp(&file)?.0));
    }
    let hash = crate::hash::sha256_hex(all.as_bytes());
    Some(format!("document-{hash}"))
}

/// The value of the document `text` at `path`.
///
/// # Errors
///
/// What the checker refuses, each at its place in the document.
pub fn read(
    text: &str,
    path: &str,
    opts: &LoadOptions,
    files: &dyn ModuleResolver,
) -> Result<Value, Vec<Diagnostic>> {
    let key = kept(text, path, opts, files);
    if let Some(v) = (key.as_deref().and_then(|k| files.gen_cache_get(k)))
        .and_then(|t| Value::read(&mut t.as_str()))
    {
        return Ok(v);
    }
    let module = program(text, path, opts, files).map_err(|d| vec![d])?;
    let checked = CHECKED.get().expect("the host called `read_documents`");
    let program = checked(&module.source, path, opts, files)?;
    if let Some((line, col)) = module.unread {
        let why = "a document is its imports and then one value";
        return Err(vec![Diagnostic::error(line, col, "parse", why.to_string())]);
    }
    let of = Of {
        specs: (module.specs.into_iter())
            .filter_map(|s| Some((resolve_spec(&s, path, opts).ok()?, s)))
            .collect(),
        program: &program,
    };
    let body = (program.functions.iter().find(|f| f.name == VALUE)).and_then(|f| f.body.written());
    let value = match body.and_then(|b| b.stmts.first()) {
        Some(Stmt::Return { value: Some(v), .. }) => of.value(v),
        _ => Err((1, 1)),
    };
    let value = value.map_err(|(line, col)| {
        let why =
            "a document holds values as they are written: a number, a text, a list, a map or a \
                   record, and nothing that is computed";
        vec![Diagnostic::error(line, col, "parse", why.to_string())]
    })?;
    if let Some(key) = key {
        let mut text = String::new();
        value.write(&mut text);
        files.gen_cache_put(&key, &text);
    }
    Ok(value)
}

/// Whether the field value `e` reads as a field that is missing does ([`Value`]), so that no
/// command reads the many defaults of a project file that says little. `Some([])` is not one.
fn says_nothing(e: &Expr) -> bool {
    match e {
        Expr::Str(s, _) => s.is_empty(),
        Expr::ArrayLit { elems, .. } => elems.is_empty(),
        Expr::MapLit { entries, .. } => entries.is_empty(),
        Expr::Var { name, .. } => name == crate::sums::option().failure(),
        Expr::StructLit { fields, .. } => {
            !fields.is_empty() && fields.iter().all(|(_, v)| says_nothing(v))
        }
        _ => false,
    }
}

/// The program of a document, and the specifier of each module its header imports, by the
/// module's file.
struct Of<'a> {
    program: &'a Program,
    specs: Vec<(String, String)>,
}

impl Of<'_> {
    /// The value the literal `e` writes, or the place of what is no literal.
    fn value(&self, e: &Expr) -> Result<Value, (usize, usize)> {
        let all = |items: &[Expr]| {
            items
                .iter()
                .map(|e| self.value(e))
                .collect::<Result<_, _>>()
        };
        Ok(match e {
            Expr::Int(n, _) => Value::Int(*n),
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } if matches!(**expr, Expr::Int(..)) => match &**expr {
                Expr::Int(n, _) => Value::Int(n.wrapping_neg()),
                _ => unreachable!("matched above"),
            },
            Expr::Float(x, _) => Value::Text(x.to_string()),
            Expr::Bool(b, _) => Value::Bool(*b),
            Expr::Str(s, _) => Value::Text(s.clone()),
            Expr::Var { name, .. } if name == crate::sums::option().failure() => Value::None,
            Expr::Var { name, .. } => self.record(name, &[]).ok_or(e.start())?,
            Expr::Call { name, args, .. } if name == crate::sums::option().success() => {
                self.value(args.first().ok_or(e.start())?)?
            }
            Expr::ArrayLit { elems, .. } => Value::List(all(elems)?),
            Expr::MapLit { entries, .. } => Value::Map(
                (entries.iter())
                    .map(|(k, v)| match k {
                        Expr::Str(k, _) => Ok((k.clone(), self.value(v)?)),
                        k => Err(k.start()),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Expr::StructLit { name, fields, .. } => {
                let mut record = self.record(name, fields).ok_or(e.start())?;
                if let Value::Record { fields: of, .. } = &mut record {
                    for (f, v) in fields.iter().filter(|(_, v)| !says_nothing(v)) {
                        of.push((f.clone(), self.value(v)?));
                    }
                }
                record
            }
            _ => return Err(e.start()),
        })
    }

    /// A record of the declared type `name`, without its fields.
    fn record(&self, name: &str, fields: &[(String, Expr)]) -> Option<Value> {
        let decl = self.program.type_decls.iter().find(|d| d.name == name)?;
        let file = decl.module.as_ref().map_or("", |m| m.as_ref());
        let spec = self.specs.iter().find(|(f, _)| f == file);
        Some(Value::Record {
            ty: decl.written.as_ref().unwrap_or(&decl.name).clone(),
            module: spec.map_or(file, |(_, s)| s).to_string(),
            fields: Vec::with_capacity(fields.len()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "import type { Project } from \"std/project\"\n\n";

    /// Adds `"k": "v"` to the dependencies of `value`.
    fn added(value: &str) -> String {
        let text = format!("{HEAD}{value}\n");
        let out = with_entry(&text, "dependencies", "k", "v").expect("a record");
        out.strip_prefix(HEAD).expect("the header").to_string()
    }

    #[test]
    fn an_entry_goes_last_and_the_comments_stay() {
        assert_eq!(
            added("Project {\n    dependencies: [\n        // one\n        \"a\": \"b\" // last\n    ],\n}"),
            "Project {\n    dependencies: [\n        // one\n        \"a\": \"b\", // last\n        \"k\": \"v\",\n    ],\n}\n"
        );
    }

    #[test]
    fn an_entry_of_the_same_key_is_replaced() {
        assert_eq!(
            added("Project { dependencies: [\"k\": \"old\", \"b\": \"c\"] }"),
            "Project { dependencies: [\"k\": \"v\", \"b\": \"c\"] }\n"
        );
    }

    #[test]
    fn an_empty_map_takes_its_first_entry() {
        assert_eq!(
            added("Project { dependencies: [:] }"),
            "Project { dependencies: [\"k\": \"v\"] }\n"
        );
    }

    #[test]
    fn a_record_without_the_map_gains_it() {
        let map = "    dependencies: [\n        \"k\": \"v\",\n    ],\n}\n";
        assert_eq!(added("Project {}"), format!("Project {{\n{map}"));
        assert_eq!(
            added("Project {\n    main: \"m.vyrn\" // here\n}"),
            format!("Project {{\n    main: \"m.vyrn\", // here\n{map}")
        );
        assert_eq!(
            added("Project { main: \"m.vyrn\" }"),
            format!("Project {{ main: \"m.vyrn\",\n{map}")
        );
    }

    #[test]
    fn a_kept_value_reads_back() {
        let v = Value::Record {
            ty: "é".into(),
            module: "std/project".into(),
            fields: vec![
                ("a".into(), Value::List(vec![Value::Int(-3), Value::None])),
                (
                    "b".into(),
                    Value::Map(vec![("x:1".into(), Value::Text("ü\"".into()))]),
                ),
                ("c".into(), Value::Bool(true)),
            ],
        };
        let mut text = String::new();
        v.write(&mut text);
        assert_eq!(Value::read(&mut text.as_str()), Some(v));
        assert_eq!(Value::read(&mut &text[..text.len() - 1]), None);
    }
}
