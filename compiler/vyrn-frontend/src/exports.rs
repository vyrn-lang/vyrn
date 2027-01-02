//! An artifact that is a package of another language: what its entry exports to another language.
//!
//! A program of that language calls functions of numbers alone. [`of`] writes the root of a second
//! load, a module that imports what the entry exports and has one such function for each of its
//! functions. The module that declares the artifact's record (`std/foreign`) writes the other side from the
//! [`Export`]s.
//!
//! The numbers of an argument are those of its [`Form`]: a `Value` is itself, and a `Text` its
//! address and its length. An `Elements` is the address, the count of elements and their bytes, a
//! `Record` is an array of one, and each `Maybe` has 1 or 0 before it. A scalar that a function
//! always answers comes back as it is, and any other result goes to `handed` of
//! [`crate::foreign::SPEC`], with whether it is the one of `Ok` or `Some`. Then the function
//! answers nothing.

use std::fmt::Write;

use crate::ast::{Capability, Function, Program, Type, TypeDecl};
use crate::diagnostics::Diagnostic;
use crate::foreign::{Answer, Back, Form, SPEC};
use crate::loader::{spoken, LoadOptions};
use crate::rules::{refuse, Hole, Rule};
use crate::types::{decl_name, record_fields, represented, resolve, Decls};

/// What the name of each function of the written root starts with.
pub const SYMBOL: &str = "__vyrn_export_";

/// The name of the function at `k` in the written root.
pub fn symbol(k: usize) -> String {
    format!("{SYMBOL}{k}")
}

/// Whether `program` has module state that may change. A call that fails may leave it half changed,
/// so it is lost then.
pub fn keeps_state(program: &Program) -> bool {
    program.globals.iter().any(|g| g.mutable)
}

/// A function that another language calls.
#[derive(Debug, Clone)]
pub struct Export {
    pub name: String,
    pub doc: Option<String>,
    /// Each parameter: its name, its type with no rule, and how it crosses.
    pub params: Vec<(String, Type, Form)>,
    pub result: Answer,
    /// The type of each part of `result`, with no rule.
    pub parts: Vec<Type>,
}

/// What an entry exports, and the root that calls it.
pub struct Exports {
    pub functions: Vec<Export>,
    /// The records that cross, by the names their modules wrote.
    pub records: Vec<(String, Type)>,
    pub root: String,
}

/// The exports of `program`, whose root is the entry. The root it writes has the key `to`.
///
/// # Errors
///
/// The exported functions whose types have no form in another language.
pub fn of(program: &Program, to: &str, opts: &LoadOptions) -> Result<Exports, Vec<Diagnostic>> {
    let types = &program.type_decls;
    let mut w = Writer {
        types,
        names: &program.spellings,
        entry: &program.spellings.root,
        to,
        opts,
        used: Vec::new(),
        records: Vec::new(),
        imports: String::new(),
        text: String::new(),
    };
    let (mut functions, mut errors) = (Vec::new(), Vec::new());
    for f in &program.functions {
        if f.module.is_some() || !f.exported || f.is_gen {
            continue;
        }
        match w.function(f, functions.len()) {
            Ok(e) => functions.push(e),
            Err(d) => errors.push(d),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    // The last one frees an argument of a call that failed before its function ran.
    let freed = w.call("freed", "at");
    let last = symbol(functions.len());
    let _ = writeln!(w.text, "export extern fn {last}(at: Int64) {{ {freed} }}");
    let records = w.records.iter().map(|n| {
        let d = types.decl(n).expect("a record that crosses is declared");
        (d.written().to_string(), Type::Named(n.as_str().into()))
    });
    Ok(Exports {
        functions,
        records: records.collect(),
        root: format!("{}fn main() -> Int64 {{ return 0 }}\n{}", w.imports, w.text),
    })
}

/// The refusals of the exported functions of `program` that wait, which `diags` of the written root
/// name: another language has nothing that could run the other tasks meanwhile.
pub fn waiting(program: &Program, diags: &[Diagnostic]) -> Vec<Diagnostic> {
    let waits = |f: &&Function| {
        let names = [&*f.name, program.spellings.written(&f.name)];
        diags.iter().any(|d| match &d.rule {
            Some(Rule::AwaitMissing {
                callee: Hole::Decl(c),
            }) => names.contains(&c.as_str()),
            _ => false,
        })
    };
    let own = program.functions.iter().filter(|f| f.module.is_none());
    own.filter(waits)
        .map(|f| {
            let what = "a function that waits";
            refuse!("check", f.line, f.col, ExportShape, func = f.name, what)
        })
        .collect()
}

struct Writer<'a> {
    types: &'a Vec<TypeDecl>,
    names: &'a crate::ast::Spellings,
    entry: &'a str,
    to: &'a str,
    opts: &'a LoadOptions,
    /// The functions of [`SPEC`] the text imports.
    used: Vec<&'static str>,
    /// The linked names of the records that cross, each after those its fields hold. The text
    /// has `T0` for the first, and `R0` for it with no rule if it has one.
    records: Vec<String>,
    imports: String,
    text: String,
}

/// What a type is in another language.
enum Shape {
    Scalar(Type),
    Text,
    Elements(Type),
    /// The record at this place of [`Writer::records`].
    Record(usize),
    Records(usize),
}

impl Writer<'_> {
    fn function(&mut self, f: &Function, k: usize) -> Result<Export, Diagnostic> {
        let refused =
            |what: &str| refuse!("check", f.line, f.col, ExportShape, func = f.name, what);
        if !f.type_params.is_empty() {
            return Err(refused("a type parameter"));
        }
        let form = |ty: &Type| refuse!("check", f.line, f.col, ExportForm, func = f.name, ty);
        let (mut takes, mut gives, mut before) = (Vec::new(), Vec::new(), String::new());
        let mut params = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            if p.capability == Capability::Modify {
                return Err(refused("a `modify` parameter"));
            }
            let (inner, maybe) = self.optional(&p.ty);
            let shape = self.shape(&inner).ok_or_else(|| form(&p.ty))?;
            let mut number = |ty: &Type, of: &str| {
                takes.push(format!("{of}{i}: {ty}"));
                format!("{of}{i}")
            };
            let there = maybe.then(|| number(&Type::Int, "is"));
            let (value, ty, crosses) = match shape {
                Shape::Scalar(ty) => {
                    let form = if maybe { Form::MaybeValue } else { Form::Value };
                    (number(&ty, "n"), ty, form)
                }
                Shape::Text => {
                    let (at, n) = (number(&Type::Int, "at"), number(&Type::Int, "n"));
                    let form = if maybe { Form::MaybeText } else { Form::Text };
                    (self.call("textAt", &format!("{at}, {n}")), inner, form)
                }
                _ if maybe => return Err(form(&p.ty)),
                array => {
                    let (at, n) = (number(&Type::Int, "at"), number(&Type::Int, "n"));
                    let at = format!("{at}, {n}, {}", number(&Type::Int, "size"));
                    let (of, value, form) = match &array {
                        Shape::Elements(e) => {
                            let form = Form::Elements {
                                writes: false,
                                of: None,
                            };
                            (e.to_string(), self.call("lent", &at), form)
                        }
                        Shape::Record(r) | Shape::Records(r) => {
                            let value = match self.ruled(*r) {
                                true => self.call("lentAs", &format!("{at}, made{r}")),
                                false => self.call("lent", &at),
                            };
                            let of = self.written(*r);
                            let form = match array {
                                Shape::Record(_) => Form::Record(of),
                                _ => Form::Elements {
                                    writes: false,
                                    of: Some(of),
                                },
                            };
                            (format!("T{r}"), value, form)
                        }
                        _ => unreachable!("the others stand above"),
                    };
                    let _ = writeln!(before, "    let v{i}: Array<{of}> = {value}");
                    let value = match form {
                        Form::Record(_) => format!("v{i}[0]"),
                        _ => format!("v{i}"),
                    };
                    (value, resolve(&inner, self.types), form)
                }
            };
            gives.push(match there {
                Some(there) => format!("if {there} == 1 {{ Some({value}) }} else {{ None }}"),
                None => value,
            });
            params.push((p.name.to_string(), ty, crosses));
        }
        let (result, parts, ret, after) = self.result(&f.ret).ok_or_else(|| form(&f.ret))?;
        let name = format!("f{k}");
        // The link may have another name for it, where two modules have one.
        let written = self.names.written(&f.name).to_string();
        self.import(&written, self.entry, &name);
        let call = format!("{name}({})", gives.join(", "));
        let shown = self.call("shown", "");
        let body = match result {
            Answer::Always(Back::Nothing) => format!("    {call}\n    {shown}\n"),
            _ => format!("    let r = {call}\n    {shown}\n{after}"),
        };
        let arrow = ret.map(|ty| format!(" -> {ty}")).unwrap_or_default();
        let _ = writeln!(
            self.text,
            "export extern fn {}({}){arrow} {{\n{before}{body}}}",
            symbol(k),
            takes.join(", "),
        );
        Ok(Export {
            name: written,
            doc: f.doc.clone(),
            params,
            result,
            parts,
        })
    }

    /// How the result `ty` crosses, the types of its parts, what the function returns, and the
    /// source that hands `r` over.
    #[allow(clippy::type_complexity)]
    fn result(&mut self, ty: &Type) -> Option<(Answer, Vec<Type>, Option<Type>, String)> {
        let (inner, maybe) = self.optional(ty);
        if maybe {
            let (back, of, text) = self.back(&inner, true)?;
            let text = format!("    if let Some(x) = r {{\n{text}    }}\n");
            return Some((Answer::Maybe(back), vec![of], None, text));
        }
        let whole = resolve(ty, self.types);
        let sum = crate::sums::result();
        if let Type::Enum(vs) = &whole {
            if sum.is(vs) {
                let args: Vec<&Type> = sum.args(vs).collect();
                let (ok, good, yes) = self.back(args[0], true)?;
                let (err, bad, no) = self.back(args[1], false)?;
                let text = format!(
                    "    match r {{\n        Ok(x) => {{\n{yes}        }}\n        Err(x) => {{\n{no}        }}\n    }}\n"
                );
                return Some((Answer::Either(ok, err), vec![good, bad], None, text));
            }
        }
        if *ty == Type::Unit {
            let back = Answer::Always(Back::Nothing);
            return Some((back, vec![Type::Unit], None, String::new()));
        }
        if let Some(Shape::Scalar(of)) = self.shape(ty) {
            let back = Answer::Always(Back::Value);
            return Some((back, vec![of.clone()], Some(of), "    return r\n".into()));
        }
        let (back, of, text) = self.back(ty, true)?;
        let text = format!("    let x = r\n{text}");
        Some((Answer::Always(back), vec![of], None, text))
    }

    /// One part of a result, its type, and the source that hands `x` over.
    fn back(&mut self, ty: &Type, good: bool) -> Option<(Back, Type, String)> {
        let of = resolve(ty, self.types);
        let one = |w: &mut Self, ty: &str| {
            let call = w.call("handOne", &format!("{good}, one"));
            format!("    let one: Array<{ty}, 1> = [x]\n    {call}\n")
        };
        let all = format!("{good}, x");
        Some(match self.shape(ty)? {
            Shape::Scalar(of) => {
                let text = one(self, &of.to_string());
                (Back::Value, of, text)
            }
            Shape::Text => (
                Back::Text,
                of,
                format!("    {}\n", self.call("handText", &all)),
            ),
            Shape::Elements(e) => {
                let text = format!("    {}\n", self.call("handAll", &all));
                (Back::Elements(None), e, text)
            }
            Shape::Record(r) => {
                let text = one(self, &format!("T{r}"));
                (Back::Record(self.written(r)), of, text)
            }
            Shape::Records(r) => {
                let text = format!("    {}\n", self.call("handAll", &all));
                (Back::Elements(Some(self.written(r))), of, text)
            }
        })
    }

    /// A call of the function `name` of [`SPEC`].
    fn call(&mut self, name: &'static str, args: &str) -> String {
        if !self.used.contains(&name) {
            self.used.push(name);
            let _ = writeln!(self.imports, "import {{ {name} }} from \"{SPEC}\"");
        }
        format!("{name}({args})")
    }

    /// Imports `name` of the module `from` as `alias`.
    fn import(&mut self, name: &str, from: &str, alias: &str) {
        let from = spoken(self.to, from, self.opts);
        let _ = writeln!(
            self.imports,
            "import {{ {name} as {alias} }} from \"{from}\""
        );
    }

    /// The type in the `Option` that `ty` is, or `ty`, and whether it is one.
    fn optional(&self, ty: &Type) -> (Type, bool) {
        let sum = crate::sums::option();
        match resolve(ty, self.types) {
            Type::Enum(vs) if sum.is(&vs) => {
                let of = sum.args(&vs).next().cloned();
                (of.unwrap_or_else(|| ty.clone()), true)
            }
            _ => (ty.clone(), false),
        }
    }

    fn shape(&mut self, ty: &Type) -> Option<Shape> {
        let whole = resolve(ty, self.types);
        if whole.is_string() {
            return Some(Shape::Text);
        }
        if whole.is_scalar() {
            return Some(Shape::Scalar(whole));
        }
        if let Some(e) = whole.array_of() {
            let of = resolve(e, self.types);
            // A rule of an element would hold for the numbers only if each was checked.
            return match of.is_numeric() && of == *e {
                true => Some(Shape::Elements(of)),
                false => self.record(e).map(Shape::Records),
            };
        }
        self.record(ty).map(Shape::Record)
    }

    /// The place of the record `ty` in [`Writer::records`], after those its fields hold.
    fn record(&mut self, ty: &Type) -> Option<usize> {
        let Type::Named(name) = ty else { return None };
        if let Some(at) = self.records.iter().position(|r| *r == **name) {
            return Some(at);
        }
        let types = self.types;
        let (d, fields) = (types.decl(name)?, record_fields(ty, types)?);
        let open = |f: &crate::ast::Field| !d.private_field(&f.name);
        if fields.is_empty() || !d.type_params.is_empty() || !fields.iter().all(open) {
            return None;
        }
        // Two modules may each have a record of one name, and a package has one.
        let same = |r: &String| types.decl(r).is_some_and(|o| o.written() == d.written());
        if !d.exported || self.records.iter().any(same) {
            return None;
        }
        let (mut raw, mut made) = (Vec::new(), Vec::new());
        for f in fields.iter() {
            let whole = represented(&f.ty, types);
            let (n, plain) = (&f.name, format!("r.{}", f.name));
            let (ty, value) = match whole.as_inline() {
                _ if whole.is_scalar() && !whole.is_string() => (whole.to_string(), plain),
                Some((crate::ast::Intrinsic::ArrayN, e, count)) if count > 0 => {
                    if !e.is_numeric() && *e != Type::Bool {
                        return None;
                    }
                    (whole.to_string(), plain)
                }
                _ => {
                    let k = self.record(&f.ty)?;
                    match self.ruled(k) {
                        true => (format!("R{k}"), format!("made{k}({plain})")),
                        false => (format!("T{k}"), plain),
                    }
                }
            };
            raw.push(format!("{n}: {ty}"));
            made.push(format!("{n}: {value}"));
        }
        let k = self.records.len();
        self.records.push(name.to_string());
        let from = d.module.as_ref().map_or(self.entry, |m| m.as_str());
        self.import(d.written(), from, &format!("T{k}"));
        if self.ruled(k) {
            let _ = writeln!(
                self.text,
                "type R{k} = {{ {} }}\nfn made{k}(r: R{k}) -> T{k} {{ return T{k} {{ {} }} }}",
                raw.join(", "),
                made.join(", ")
            );
        }
        Some(k)
    }

    fn written(&self, record: usize) -> String {
        let d = self.types.decl(&self.records[record]);
        d.map_or_else(String::new, |d| d.written().to_string())
    }

    /// Whether the record has a rule, or a part of it has one.
    fn ruled(&self, record: usize) -> bool {
        has_rule(
            &Type::Named(self.records[record].as_str().into()),
            self.types,
        )
    }
}

fn has_rule(ty: &Type, types: &dyn Decls) -> bool {
    let d = decl_name(ty).and_then(|n| types.decl(n));
    let inner = |d: &TypeDecl| match &d.base {
        Type::Record(fields) => fields.iter().any(|f| has_rule(&f.ty, types)),
        t => has_rule(t, types),
    };
    d.is_some_and(|d| d.predicate.is_some() || inner(d))
}
