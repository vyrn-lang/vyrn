//! What a module says of the functions of other languages it calls, one [`Row`] per
//! `extern "library" fn` ([`vyrn_frontend::foreign`]), and the steps that build their libraries.
//!
//! Each function has one shape whatever it calls, `const char* f(unsigned char*
//! memory, uint64_t* slots)`: the module's arguments in, the result in slot 0,
//! and NULL or why the call cannot be made. So a native binary and `vyrn run`,
//! which loads the same code as a shared library, need no second reading of a
//! signature.
//!
//! The emitter writes the rows into the custom section [`SECTION`], because it
//! alone knows the names its imports end with. `vyrn` hands them to the module
//! that `vyrn.json` names for the library (`std/foreign`), and adds its answers
//! as the section [`BUILT`].

use std::fmt::Write;

use vyrn_frontend::ast::{Expr, Function, Id, Type};
use vyrn_frontend::foreign::{spoken, Foreign, Form};
use vyrn_frontend::manifest::Library;

use crate::fncode::{list, record};

/// The import namespace of the functions.
pub const IMPORTS: &str = "vyrn_foreign";

/// The custom section that holds the [`Row`]s, one per function the module reaches.
pub const SECTION: &str = "vyrn:foreign";

/// The custom section that holds the [`Built`] of each library.
pub const BUILT: &str = "vyrn:built";

/// A function of another language that a module calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Its key under `libraries` in `vyrn.json`.
    pub library: String,
    /// The import's name.
    pub import: String,
    /// The module that declares it; empty for the root.
    pub module: String,
    /// Where it is declared.
    pub line: usize,
    /// How each argument crosses, and then the result ([`word`]).
    forms: Vec<String>,
}

/// The name of the function at `k` of the rows.
pub fn symbol(k: usize) -> String {
    format!("{IMPORTS}_{k}")
}

/// How `form`, a value of type `ty`, crosses: the record of `std/foreign` and its fields.
fn word(ty: &Type, form: &Form) -> String {
    let scalar = |ty: &Type| match ty {
        Type::Int => "i64".to_string(),
        Type::IntN { bits, signed } => format!("{}{bits}", if *signed { 'i' } else { 'u' }),
        Type::Float => "f64".into(),
        Type::Float32 => "f32".into(),
        Type::Bool => "bool".into(),
        t => unreachable!("`foreign::expand` lets no {t} cross"),
    };
    let element = || scalar(ty.array_of().expect("an array crosses"));
    match form {
        Form::Nothing => "Nothing".into(),
        Form::Value => format!("Scalar {}", scalar(ty)),
        Form::Text => "Text".into(),
        Form::MaybeText => "MaybeText".into(),
        Form::Elements { writes } => format!("Elements {} {writes}", element()),
        Form::Out => format!("Place {}", element()),
        Form::Pointer(t) => format!("Pointer {t}"),
        Form::PointerOut(t) => format!("PointerPlace {t}"),
    }
}

/// The value of `std/foreign` that [`word`] wrote as `word`.
fn form_expr(word: &str) -> Expr {
    let mut parts = word.split(' ');
    let name = parts.next().unwrap_or_default();
    let fields = match (name, parts.next(), parts.next()) {
        ("Pointer" | "PointerPlace", Some(of), _) => vec![("of", Expr::Str(of.into(), Id::NEW))],
        (_, Some(kind), Some(writes)) => {
            vec![
                ("kind", kind_expr(kind)),
                ("written", Expr::Bool(writes == "true", Id::NEW)),
            ]
        }
        (_, Some(kind), None) => vec![("kind", kind_expr(kind))],
        _ => vec![],
    };
    record(name, fields)
}

fn kind_expr(kind: &str) -> Expr {
    let bits = |b: &str| ("bits", Expr::int(b.parse().unwrap_or(64)));
    match kind.split_at(1) {
        ("f", b) => record("FloatKind", vec![bits(b)]),
        ("b", _) => record("BoolKind", vec![]),
        (sign, b) => record(
            "IntKind",
            vec![bits(b), ("signed", Expr::Bool(sign == "i", Id::NEW))],
        ),
    }
}

/// The part of [`SECTION`] that says what the import of `f` calls.
pub fn row(f: &Function, c: &Foreign) -> Vec<u8> {
    let module = f.module.as_ref().map(|m| m.to_string()).unwrap_or_default();
    let mut words: Vec<String> = (f.params.iter().zip(&c.args))
        .map(|(p, form)| word(&p.ty, form))
        .collect();
    words.push(word(&f.ret, &c.ret));
    let mut out = String::new();
    for p in [
        &c.library,
        &f.name.to_string(),
        &module,
        &f.line.to_string(),
    ] {
        part(&mut out, p);
    }
    parts(&mut out, &words);
    out.into_bytes()
}

fn part(out: &mut String, s: &str) {
    let _ = write!(out, "{}:{s}", s.len());
}

fn parts(out: &mut String, items: &[String]) {
    part(out, &items.len().to_string());
    items.iter().for_each(|i| part(out, i));
}

/// Reads what [`part`] and [`parts`] write.
struct Parts<'a>(&'a str);

impl<'a> Parts<'a> {
    fn one(&mut self) -> Option<&'a str> {
        let (n, tail) = self.0.split_once(':')?;
        let n: usize = n.parse().ok()?;
        self.0 = tail.get(n..)?;
        tail.get(..n)
    }

    fn many(&mut self) -> Option<Vec<String>> {
        let n: usize = self.one()?.parse().ok()?;
        (0..n).map(|_| Some(self.one()?.to_string())).collect()
    }

    /// What `each` reads until the text ends.
    fn all<T>(mut self, mut each: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut out = Vec::new();
        while !self.0.is_empty() {
            out.push(each(&mut self)?);
        }
        Some(out)
    }
}

/// The rows of a [`SECTION`] payload; `None` when it is none.
pub fn rows(payload: &str) -> Option<Vec<Row>> {
    Parts(payload).all(|p| {
        Some(Row {
            library: p.one()?.into(),
            import: p.one()?.into(),
            module: p.one()?.into(),
            line: p.one()?.parse().ok()?,
            forms: p.many()?,
        })
    })
}

/// The `ForeignLibrary` of `std/foreign` for `lib` and the functions of it in `calls`, each with
/// its place in the module's rows. `root` is the program's root file.
pub fn library_expr(lib: &Library, calls: &[(usize, &Row)], root: &str) -> Expr {
    let text = |s: &str| Expr::Str(s.into(), Id::NEW);
    let settings = lib.settings.iter().map(|s| {
        record(
            "Setting",
            vec![
                ("name", text(&s.name)),
                ("values", list(s.values.iter().map(|v| text(v)))),
                ("folder", text(&s.folder)),
            ],
        )
    });
    let calls = calls.iter().map(|(k, r)| {
        let (result, args) = r.forms.split_last().expect("a row ends with its result");
        let file = if r.module.is_empty() { root } else { &r.module };
        record(
            "Call",
            vec![
                ("name", text(spoken(&r.import))),
                ("entry", text(&symbol(*k))),
                ("file", text(file)),
                ("line", Expr::int(r.line as i64)),
                ("args", list(args.iter().map(|a| form_expr(a)))),
                ("result", form_expr(result)),
            ],
        )
    });
    record(
        "ForeignLibrary",
        vec![
            ("name", text(&lib.name)),
            ("host", text(std::env::consts::OS)),
            ("settings", list(settings)),
            ("calls", list(calls)),
        ],
    )
}

/// One run of a tool, as `std/foreign` says.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub tool: String,
    pub kind: String,
    pub text: String,
    pub args: Vec<String>,
}

/// How a library is built: its steps, and what the linker takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub library: String,
    pub steps: Vec<Step>,
    pub link: Vec<String>,
}

/// The part of [`BUILT`] that holds the `answer` of the module that builds `library`.
///
/// # Errors
///
/// Why the module refuses the library.
pub fn built_part(library: &str, answer: &str) -> Result<String, String> {
    if let Some(why) = answer.strip_prefix('-') {
        return Err(why.to_string());
    }
    let mut out = String::new();
    part(&mut out, library);
    out.push_str(answer.strip_prefix('+').unwrap_or(answer));
    match built(&out) {
        Some(_) => Ok(out),
        None => Err(format!("its module answered `{answer}`")),
    }
}

/// The libraries of a [`BUILT`] payload; `None` when it is none.
pub fn built(payload: &str) -> Option<Vec<Built>> {
    Parts(payload).all(|p| {
        let library = p.one()?.to_string();
        let mut steps = Vec::new();
        loop {
            let tool = p.one()?.to_string();
            if tool.is_empty() {
                break;
            }
            steps.push(Step {
                tool,
                kind: p.one()?.into(),
                text: p.one()?.into(),
                args: p.many()?,
            });
        }
        let link = p.many()?;
        Some(Built {
            library,
            steps,
            link,
        })
    })
}
