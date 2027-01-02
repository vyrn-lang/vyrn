//! What a module says of the functions of other languages it calls, one [`Row`] per
//! `extern "library" fn` ([`vyrn_frontend::foreign`]), and the steps that build their libraries.
//!
//! `vyrn run` loads the code as a shared library and calls each function in one shape,
//! `const char* f(unsigned char* memory, uint64_t* slots)`: the module's arguments in, the
//! result in slot 0, and NULL or why the call cannot be made. A native program is linked with
//! one that takes the memory and then the import's own arguments, each whole one as 64 bits.
//!
//! The emitter writes the rows into the custom section [`SECTION`], because it
//! alone knows the names its imports end with. `vyrn` hands them to the module
//! that `vyrn.json` names for the library (`std/foreign`), and adds its answers
//! as the section [`BUILT`].

use std::fmt::Write;

use vyrn_frontend::ast::{Arg, Expr, Function, Id, Param, Program, Type};
use vyrn_frontend::exports::Exports;
use vyrn_frontend::foreign::{Answer, Back, Callee, Foreign, Form};
use vyrn_frontend::layout;
use vyrn_frontend::manifest::Library;
use vyrn_frontend::types::{decl_name, record_fields, represented, Decls};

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
    /// What it calls there ([`callee_expr`]).
    callee: Vec<String>,
    /// How each argument crosses, and then the result ([`word`]).
    forms: Vec<String>,
    /// Whether another thread makes the call.
    pub waits: bool,
}

/// The name of the function at `k` of the rows.
pub fn symbol(k: usize) -> String {
    format!("{IMPORTS}_{k}")
}

fn scalar(ty: &Type) -> String {
    match ty {
        Type::Int => "i64".to_string(),
        Type::IntN { bits, signed } => format!("{}{bits}", if *signed { 'i' } else { 'u' }),
        Type::Float => "f64".into(),
        Type::Float32 => "f32".into(),
        Type::Bool => "bool".into(),
        t => unreachable!("`foreign::expand` lets no {t} cross"),
    }
}

/// Adds the record `name`, what `place` holds, to `out`, after the records that its fields hold:
/// its name, its size, the line and the module that declare it and, for each field, the name, the
/// kind, the place and how many stand there, 0 for one that is no array.
fn lay_out(out: &mut Vec<Vec<String>>, name: &str, ty: &Type, types: &dyn Decls) {
    if out.iter().any(|r| r[0] == name) {
        return;
    }
    let (size, decl) = (layout::bytes_of(ty, types), decl_name(ty));
    let decl = decl.and_then(|n| types.decl(n));
    let (line, module) = decl.map_or((0, None), |d| (d.line, d.module.as_ref()));
    let mut words = vec![
        name.to_string(),
        size.unwrap_or_default().to_string(),
        line.to_string(),
        module.map(|m| m.to_string()).unwrap_or_default(),
    ];
    let ty = &*represented(ty, types);
    let fields = record_fields(ty, types).unwrap_or_default();
    let places = layout::shape_of(ty, types).layout().map(|l| l.fields);
    let order = layout::in_layout_order(&fields, types);
    for ((f, _), place) in order.iter().zip(places.iter().flatten()) {
        let plain = represented(&f.ty, types);
        let (kind, count) = match (record_fields(&plain, types), plain.as_inline()) {
            (Some(_), _) => {
                let of = decl_name(&f.ty)
                    .and_then(|n| types.decl(n))
                    .map_or_else(|| f.ty.to_string(), |d| d.written().to_string());
                lay_out(out, &of, &f.ty, types);
                (format!("record:{of}"), 0)
            }
            (_, Some((_, e, n))) => (scalar(e), n),
            _ => (scalar(&plain), 0),
        };
        words.extend([f.name.clone(), kind, place.to_string(), count.to_string()]);
    }
    out.push(words);
}

/// The records of `library` that the modules of `program` that `of` takes declare, each after those its fields hold, in the words
/// of [`lay_out`]. Code of the library that no call names may use one too.
pub fn records(library: &str, program: &Program, of: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let types = &program.type_decls;
    for t in (types.iter()).filter(|t| t.library.as_deref() == Some(library)) {
        if !of(t.module.as_deref().unwrap_or_default()) {
            continue;
        }
        let ty = Type::Named(t.name.as_str().into());
        lay_out(&mut out, t.written(), &ty, types);
    }
    out
}

/// The `Shape` of `std/foreign` that [`lay_out`] wrote.
fn shape_expr(words: &[String], root: &str) -> Expr {
    let number = |w: &str| Expr::int(w.parse().unwrap_or_default());
    let members = words[4..].chunks_exact(4).map(|m| {
        record(
            "Member",
            vec![
                ("name", Expr::Str(m[0].clone(), Id::NEW)),
                ("kind", kind_expr(&m[1])),
                ("at", number(&m[2])),
                ("count", number(&m[3])),
            ],
        )
    });
    record(
        "Shape",
        vec![
            ("name", Expr::Str(words[0].clone(), Id::NEW)),
            ("file", Expr::Str(file(&words[3], root).into(), Id::NEW)),
            ("line", number(&words[2])),
            ("size", number(&words[1])),
            ("members", list(members)),
        ],
    )
}

/// The element of an array or of the array of one that a place crosses as.
fn element(ty: &Type) -> Option<&Type> {
    ty.array_of().or_else(|| Some(ty.as_inline()?.1))
}

/// How `form`, a value of type `ty`, crosses: the record of `std/foreign` and its fields.
/// `None` for the second of two parameters. `callbacks` are those of [`callbacks`].
fn word(ty: &Type, form: &Form, callbacks: &[Type]) -> Option<String> {
    Some(match form {
        Form::Value => format!("Scalar {}", scalar(ty)),
        Form::Text => "LentText".into(),
        Form::MaybeText => "MaybeText".into(),
        Form::MaybeValue => format!("MaybeScalar {}", scalar(ty)),
        Form::Rest => return None,
        Form::Elements { writes, of } => format!("Elements {} {writes}", kind(ty, of)),
        Form::Out(of) => format!("Place {}", kind(ty, of)),
        Form::Record(r) => format!("Whole {r}"),
        Form::Pointer(p) => {
            format!(
                "ForeignPointer {} {} {} {}",
                p.of, p.maybe, p.writes, p.given
            )
        }
        Form::PointerOut { of, maybe } => format!("PointerPlace {of} {maybe}"),
        Form::Callback { args, ret } => {
            let number = callbacks.iter().position(|c| Some(c) == element(ty))?;
            let mut out = format!("Callback {number}");
            for (ty, form) in args {
                let _ = write!(out, "|{}", word(ty, form, callbacks)?);
            }
            let _ = write!(out, "|{}", back_word(&ret.1, &ret.0));
            out
        }
    })
}

/// The record `of`, or what the array `ty` holds.
fn kind(ty: &Type, of: &Option<String>) -> String {
    match of {
        Some(r) => format!("record:{r}"),
        None => scalar(element(ty).expect("an array crosses")),
    }
}

/// The type of what the place `ty`, an array of one, takes: for an array, of its elements, which
/// the type of the place names.
fn back_of<'a>(back: &Back, ty: &'a Type) -> &'a Type {
    let place = element(ty).unwrap_or(ty);
    match (back, place) {
        (Back::Elements(_), Type::App(_, args)) => args.first().and_then(Arg::ty).unwrap_or(ty),
        _ => place,
    }
}

/// How `back` crosses, in the words of [`word`]: `ty` is its type, or for an array of its elements.
fn back_word(back: &Back, ty: &Type) -> String {
    match back {
        Back::Nothing => "Nothing".into(),
        Back::Value => format!("Scalar {}", scalar(ty)),
        Back::Pointer { of, owned } => format!("ReturnedPointer {of} {owned}"),
        Back::Record(r) => format!("Whole {r}"),
        Back::Text => "KeptText".into(),
        Back::Elements(Some(r)) => format!("KeptElements record:{r}"),
        Back::Elements(None) => format!("KeptElements {}", scalar(ty)),
    }
}

/// How `answer` crosses, its parts after it: `ret` is the function's type and `places` the types
/// of the parameters it is written to.
fn answer_words(answer: &Answer, ret: &Type, places: &[Param]) -> String {
    let mut places = places.iter();
    let mut part = |b: &Back| {
        let direct = matches!(answer, Answer::Always(Back::Value | Back::Pointer { .. }));
        let ty = match direct || *b == Back::Nothing {
            true => ret,
            false => back_of(b, &places.next().expect("each part has a place").ty),
        };
        let word = back_word(b, ty);
        format!("|{word}")
    };
    match answer {
        Answer::Always(b) => format!("Always{}", part(b)),
        Answer::Maybe(b) => format!("Maybe{}", part(b)),
        Answer::Either(a, b) => format!("Either{}{}", part(a), part(b)),
    }
}

/// The value of `std/foreign` that [`word`] or [`answer_words`] wrote as `word`.
fn form_expr(word: &str) -> Expr {
    let mut parts = word.split('|');
    let head = parts.next().unwrap_or_default();
    let mut of: Vec<Expr> = parts.map(form_expr).collect();
    if let Some(number) = head.strip_prefix("Callback ") {
        let result = of.pop().expect("a function has a result");
        return record(
            "Callback",
            vec![
                ("number", Expr::int(number.parse().unwrap_or_default())),
                ("args", list(of.into_iter())),
                ("result", result),
            ],
        );
    }
    if !of.is_empty() {
        let names = if of.len() == 1 {
            &["of"][..]
        } else {
            &["ok", "err"]
        };
        return record(head, names.iter().copied().zip(of).collect());
    }
    let mut words = head.split(' ');
    let name = words.next().unwrap_or_default();
    let fields: &[&str] = match name {
        "ForeignPointer" => &["of", "maybe", "written", "given"],
        "PointerPlace" => &["of", "maybe"],
        "ReturnedPointer" => &["of", "owned"],
        "Whole" => &["of"],
        _ => &["kind", "written"],
    };
    let value = |(f, w): (&&'static str, &str)| {
        let value = match *f {
            "of" => Expr::Str(w.into(), Id::NEW),
            "kind" => kind_expr(w),
            _ => Expr::Bool(w == "true", Id::NEW),
        };
        (*f, value)
    };
    record(name, fields.iter().zip(words).map(value).collect())
}

/// The `Callee` of `std/foreign` that a row says in `words`.
fn callee_expr(words: &[String]) -> Expr {
    let names: &[&'static str] = match words[0].as_str() {
        "Release" => &["of"],
        "MemberFunction" => &["name", "of"],
        _ => &["name"],
    };
    let text = |(n, w): (&&'static str, &String)| (*n, Expr::Str(w.clone(), Id::NEW));
    record(&words[0], names.iter().zip(&words[1..]).map(text).collect())
}

fn kind_expr(kind: &str) -> Expr {
    let bits = |b: &str| ("bits", Expr::int(b.parse().unwrap_or(64)));
    if let Some(of) = kind.strip_prefix("record:") {
        return record("RecordKind", vec![("of", Expr::Str(of.into(), Id::NEW))]);
    }
    match kind.split_at(1) {
        ("f", b) => record("FloatKind", vec![bits(b)]),
        ("b", _) => record("BoolKind", vec![]),
        (sign, b) => record(
            "IntKind",
            vec![bits(b), ("signed", Expr::Bool(sign == "i", Id::NEW))],
        ),
    }
}

/// The file of `module`, which is empty for the root.
fn file<'a>(module: &'a str, root: &'a str) -> &'a str {
    match module {
        "" => root,
        m => m,
    }
}

/// The types of the function values that `program` lends to libraries, each with its number as
/// its place. The module exports what calls one under [`callback_export`].
pub fn callbacks(program: &Program) -> Vec<Type> {
    let mut out = Vec::new();
    for f in program.functions.iter().filter(|f| f.foreign.is_some()) {
        for e in f.params.iter().filter_map(|p| Some(p.ty.as_inline()?.1)) {
            if matches!(e, Type::Fn(..)) && !out.contains(e) {
                out.push(e.clone());
            }
        }
    }
    out
}

/// The export that calls a function value of the type `number` of [`callbacks`]: it takes the
/// address of the value and then the arguments.
pub fn callback_export(number: usize) -> String {
    format!("__vyrn_callback_{number}")
}

/// The part of [`SECTION`] that says what the import of `f` calls.
pub fn row(f: &Function, c: &Foreign, callbacks: &[Type]) -> Vec<u8> {
    let module = f.module.as_ref().map(|m| m.to_string()).unwrap_or_default();
    let args = f.params.iter().zip(&c.args);
    let mut words: Vec<String> = (args.clone().enumerate())
        .filter_map(|(i, (p, form))| match form {
            // The scalar stands after the word that says whether there is one.
            Form::MaybeValue => word(&f.params[i + 1].ty, form, callbacks),
            _ => word(&p.ty, form, callbacks),
        })
        .collect();
    let places = &f.params[c.args.len()..];
    words.push(answer_words(
        &c.ret,
        c.waits.as_ref().unwrap_or(&f.ret),
        places,
    ));
    let callee: Vec<String> = match &c.callee {
        Callee::Function(name) => vec!["FreeFunction".into(), name.clone()],
        Callee::Member { of, name } => vec!["MemberFunction".into(), name.clone(), of.clone()],
        Callee::Release(of) => vec!["Release".into(), of.clone()],
    };
    let mut out = String::new();
    for p in [
        &c.library,
        &f.name.to_string(),
        &module,
        &f.line.to_string(),
    ] {
        part(&mut out, p);
    }
    parts(&mut out, &callee);
    parts(&mut out, &words);
    part(&mut out, if c.waits.is_some() { "waits" } else { "" });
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

    fn row(&mut self) -> Option<Row> {
        Some(Row {
            library: self.one()?.into(),
            import: self.one()?.into(),
            module: self.one()?.into(),
            line: self.one()?.parse().ok()?,
            callee: self.many()?,
            forms: self.many()?,
            waits: !self.one()?.is_empty(),
        })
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
    Parts(payload).all(Parts::row)
}

/// `payload`, one of [`SECTION`], without the functions that `calls` names and those of
/// `std/runtime/foreign`, which a library in the module has.
///
/// # Errors
///
/// A payload that is none.
pub fn without(payload: &str, calls: &[(String, String)]) -> Result<String, String> {
    let (mut left, mut out) = (Parts(payload), String::new());
    while !left.0.is_empty() {
        let from = left.0;
        let row = left.row();
        let row = row.ok_or_else(|| format!("the module's `{SECTION}` section is malformed"))?;
        let held = calls.iter().any(|(import, _)| *import == row.import);
        if !held && row.library != vyrn_frontend::foreign::HOST {
            out.push_str(&from[..from.len() - left.0.len()]);
        }
    }
    Ok(out)
}

/// The `ForeignLibrary` of `std/foreign` for `lib` and the functions of it in `calls`, each with
/// its place in the module's rows. `root` is the program's root file, and `project` the folder of
/// its project. `loaded` says that `vyrn run` loads the library. `host` is what it is built for.
pub fn library_expr(
    lib: &Library,
    calls: &[(usize, &Row)],
    records: &[Vec<String>],
    (root, project): (&str, &str),
    (host, loaded): (&str, bool),
) -> Expr {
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
        record(
            "ForeignCall",
            vec![
                ("callee", callee_expr(&r.callee)),
                ("entry", text(&symbol(*k))),
                ("file", text(file(&r.module, root))),
                ("line", Expr::int(r.line as i64)),
                ("args", list(args.iter().map(|a| form_expr(a)))),
                ("result", form_expr(result)),
                ("waits", Expr::Bool(r.waits, Id::NEW)),
            ],
        )
    });
    record(
        "ForeignLibrary",
        vec![
            ("name", text(&lib.name)),
            ("host", text(host)),
            ("project", text(project)),
            ("loaded", Expr::Bool(loaded, Id::NEW)),
            ("settings", list(settings)),
            ("records", list(records.iter().map(|r| shape_expr(r, root)))),
            ("calls", list(calls)),
        ],
    )
}

/// A module's code for one kind of machine, as `MachineCode` of `std/foreign` says.
pub struct Machine {
    pub processor: &'static str,
    pub system: &'static str,
    pub code: Vec<u8>,
    /// The host functions it calls.
    pub calls: Vec<String>,
}

impl Machine {
    fn expr(&self) -> Expr {
        let text = |s: &str| Expr::Str(s.into(), Id::NEW);
        let mut words = String::with_capacity(self.code.len() * 3);
        for w in self.code.chunks(8) {
            let mut all = [0; 8];
            all[..w.len()].copy_from_slice(w);
            let _ = writeln!(words, ".quad 0x{:x}", u64::from_le_bytes(all));
        }
        record(
            "MachineCode",
            vec![
                ("processor", text(self.processor)),
                ("system", text(self.system)),
                ("text", text(&words)),
                ("calls", list(self.calls.iter().map(|c| text(c)))),
            ],
        )
    }
}

/// The `ExportedLibrary` of `std/foreign` for the artifact `name`, whose entry `program` is, in the
/// file `root` as the project names it. `state` says whether it has state that may change.
pub fn exported_expr(
    (name, root): (&str, &str),
    (program, state): (&Program, bool),
    exports: &Exports,
    code: &[Machine],
) -> Expr {
    let text = |s: &str| Expr::Str(s.into(), Id::NEW);
    let mut records = Vec::new();
    for (name, ty) in &exports.records {
        lay_out(&mut records, name, ty, &program.type_decls);
    }
    let functions = exports.functions.iter().map(|f| {
        let params = f.params.iter().map(|(name, ty, form)| {
            let crosses = word(ty, form, &[]).expect("a parameter has one form");
            record(
                "Parameter",
                vec![("name", text(name)), ("argument", form_expr(&crosses))],
            )
        });
        let part = |b: &Back, k: usize| form_expr(&back_word(b, &f.parts[k]));
        let result = match &f.result {
            Answer::Always(b) => record("Always", vec![("of", part(b, 0))]),
            Answer::Maybe(b) => record("Maybe", vec![("of", part(b, 0))]),
            Answer::Either(a, b) => record("Either", vec![("ok", part(a, 0)), ("err", part(b, 1))]),
        };
        record(
            "ExportedFunction",
            vec![
                ("name", text(&f.name)),
                ("doc", text(f.doc.as_deref().unwrap_or_default())),
                ("params", list(params)),
                ("result", result),
            ],
        )
    });
    record(
        "ExportedLibrary",
        vec![
            ("name", text(name)),
            ("file", text(root)),
            ("state", Expr::Bool(state, Id::NEW)),
            ("records", list(records.iter().map(|r| shape_expr(r, root)))),
            ("functions", list(functions)),
            ("code", list(code.iter().map(Machine::expr))),
        ],
    )
}

/// The files that the module of an artifact's `by` writes in its `answer`, each a name and the text.
///
/// # Errors
///
/// Why the module refuses the library.
pub fn written(answer: &str) -> Result<Vec<(String, String)>, String> {
    if let Some(why) = answer.strip_prefix('-') {
        return Err(why.to_string());
    }
    let files = answer.strip_prefix('+').and_then(|a| Parts(a).many());
    files
        .map(pairs)
        .ok_or_else(|| "its module answered no files".into())
}

/// One run of a tool, as `std/foreign` says.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub tool: String,
    pub args: Vec<String>,
    /// More arguments for a build that may not use the network.
    pub offline: Vec<String>,
    /// The files written for the tool, each a name and the text.
    pub files: Vec<(String, String)>,
    /// The files that the tool writes and the project keeps, each a name and the path there.
    pub kept: Vec<(String, String)>,
    /// What to say if the tool refuses, each a text in its output and the advice.
    pub advice: Vec<(String, String)>,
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

/// The names and values of a list that holds one after the other.
fn pairs(items: Vec<String>) -> Vec<(String, String)> {
    let mut items = items.into_iter();
    std::iter::from_fn(|| Some((items.next()?, items.next()?))).collect()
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
                args: p.many()?,
                offline: p.many()?,
                files: pairs(p.many()?),
                kept: pairs(p.many()?),
                advice: pairs(p.many()?),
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
