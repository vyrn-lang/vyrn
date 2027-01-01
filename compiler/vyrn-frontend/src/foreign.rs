//! `extern "library" fn` and `extern "library" type`: what a program calls in a
//! C library, and how each value crosses.
//!
//! A C type is a record of one private field, the pointer ([`ADDRESS`]), whose
//! name no source can spell. So a program holds, passes and drops a pointer,
//! and can neither read through it nor make one.
//!
//! [`expand`] rewrites each C function a module declares. The bodiless
//! function that crosses takes only scalars, byte blocks and arrays, and
//! [`Foreign`] says what each stands for in C; `vyrn_codegen::cglue` writes
//! the C that calls the library from it. A Vyrn function stands around that one
//! and has the signature as written, such as one with `Option<Statement>`; the
//! module's calls reach it.

use std::fmt::Write;

use crate::ast::{Capability, Field, Function, Param, Program, Type, TypeDecl};
use crate::diagnostics::Diagnostic;
use crate::lexer::{lex, Spelling, Tok};
use crate::rules::refuse;

/// The field of a C type: the pointer, never 0.
const ADDRESS: &str = "c$address";

/// The library whose functions `vyrn_codegen::cglue` writes itself: how
/// `std/runtime/c` reads the text a library hands back. Only std names it.
pub const HOST: &str = "vyrn";

/// The module the functions [`expand`] writes call.
pub const SPEC: &str = "std/runtime/c";

/// What ends the name of the function that crosses. The one around it has the
/// name the program wrote.
const RAW: &str = "$c";

/// `name` as the program wrote it.
pub fn spoken(name: &str) -> &str {
    name.strip_suffix(RAW).unwrap_or(name)
}

/// The C function a bodiless declaration calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Foreign {
    /// The key under `c` in `vyrn.json`.
    pub library: String,
    /// The function's name in C.
    pub symbol: String,
    /// What each parameter stands for in C.
    pub args: Vec<Form>,
    pub ret: Form,
}

/// How a value that crosses reads in C.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    /// No value.
    Nothing,
    /// A scalar.
    Value,
    /// A String as a NUL-terminated copy, or a result that is one.
    Text,
    /// Bytes that end in a NUL, or none for NULL.
    MaybeText,
    /// An array: the address of its elements, then how many.
    Elements { writes: bool },
    /// An array of one element: its address.
    Out,
    /// A pointer to this C type, as an `Int64`.
    Pointer(String),
    /// An array of one pointer to this C type: its address.
    PointerOut(String),
}

impl Foreign {
    /// The declaration `extern "library" fn symbol`, before [`expand`].
    pub fn new(library: String, symbol: &str) -> Foreign {
        Foreign {
            library,
            symbol: symbol.to_string(),
            args: Vec::new(),
            ret: Form::Nothing,
        }
    }
}

/// The declaration of the C type `name`.
pub fn type_decl(name: String, line: usize) -> TypeDecl {
    let mut private_fields = crate::ast::Private::default();
    private_fields.mark(0, ADDRESS);
    TypeDecl {
        name,
        exported: false,
        export_to: Default::default(),
        module: None,
        doc: None,
        type_params: Vec::new(),
        type_bounds: Default::default(),
        base: Type::Record(vec![Field {
            name: ADDRESS.to_string(),
            ty: Type::Int,
        }]),
        predicate: None,
        members: Vec::new(),
        member_docs: Vec::new(),
        annotations: Vec::new(),
        private_fields,
        measure: None,
        proved: false,
        written: None,
        sum: None,
        limit: None,
        released: false,
        line,
    }
}

/// Whether `base` is a C type's ([`type_decl`]).
pub fn is_pointer(base: &Type) -> bool {
    matches!(base, Type::Record(fields) if matches!(&fields[..], [f] if f.name == ADDRESS))
}

/// A type of a C signature, read in the module that declares it.
enum Shape {
    Scalar,
    Text,
    Bytes,
    /// An array of the scalar.
    Numbers,
    Pointer(String),
}

/// What `ty` is in C, and whether it is an `Option` of that.
fn shape(ty: &Type, pointers: &[String]) -> Option<(Shape, bool)> {
    let (inner, option) = match ty {
        Type::Enum(vs) if crate::sums::option().is(vs) => {
            (crate::sums::option().args(vs).next()?, true)
        }
        _ => (ty, false),
    };
    let shape = match inner {
        t if t.is_string() => Shape::Text,
        t if t.is_scalar() && !option => Shape::Scalar,
        t if t.is_bytes() => Shape::Bytes,
        Type::Named(n) if pointers.iter().any(|p| *p == **n) => Shape::Pointer(n.to_string()),
        t if !option => {
            let e = t.clone().into_array()?;
            e.is_numeric().then_some(Shape::Numbers)?
        }
        _ => return None,
    };
    Some((shape, option))
}

/// Rewrites each C function `program` declares: the one that crosses, and the
/// function around it, which is as good a function value as any.
pub fn expand(program: &mut Program) -> Vec<Diagnostic> {
    if !program.functions.iter().any(|f| f.foreign.is_some()) {
        return Vec::new();
    }
    let pointers: Vec<String> = (program.type_decls.iter())
        .filter(|t| is_pointer(&t.base))
        .map(|t| t.name.clone())
        .collect();
    let mut errors = Vec::new();
    let mut around = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for f in &mut program.functions {
        if f.foreign.is_none() {
            continue;
        }
        match Around::of(f, &pointers) {
            Ok(a) => around.push(a.finish(f, &mut used)),
            Err(d) => errors.push(d),
        }
    }
    program.functions.extend(around);
    if !used.is_empty() {
        program.imports.push(import(&used));
    }
    errors
}

/// The import of `names` of [`SPEC`], each under a name no source spells.
fn import(names: &[String]) -> crate::ast::ImportDecl {
    crate::ast::ImportDecl {
        names: (names.iter())
            .map(|n| crate::ast::ImportName {
                original: n.to_string(),
                alias: Some(format!("c${n}")),
                col: 0,
            })
            .collect(),
        namespace: None,
        source: crate::ast::ImportSource::Path(SPEC.to_string()),
        line: 0,
        col: 0,
        source_at: (0, 0),
    }
}

/// The function around the one that crosses, as it is written: Vyrn source in
/// which `c_x` is a name no program spells. A name of the program's own stands
/// there by its place in `words`, so none is taken for one of those.
#[derive(Default)]
struct Around {
    /// The parameters that cross and what each stands for.
    params: Vec<Param>,
    args: Vec<Form>,
    ret: Option<Type>,
    ret_form: Option<Form>,
    before: String,
    call: Vec<String>,
    after: String,
    result: String,
    words: Vec<String>,
}

impl Around {
    fn of(f: &Function, pointers: &[String]) -> Result<Around, Diagnostic> {
        let mut a = Around::default();
        for (i, p) in f.params.iter().enumerate() {
            a.param(f, i, p, pointers)?;
        }
        a.returns(f, pointers)?;
        Ok(a)
    }

    /// How the text writes the program's name `w`.
    fn word(&mut self, w: &str) -> String {
        self.words.push(w.to_string());
        format!("{WORD}{}", self.words.len() - 1)
    }

    /// The parameter as it stands crosses as `form`.
    fn as_is(&mut self, p: &Param, form: Form) {
        self.params.push(Param {
            clause: None,
            ..p.clone()
        });
        self.args.push(form);
        let name = self.word(&p.name);
        self.call.push(name);
    }

    /// The local `c_a<i>`, which `value` starts, crosses as `form`.
    fn local(&mut self, i: usize, ty: Type, modify: bool, value: &str, form: Form) {
        let _ = writeln!(self.before, "let mut c_a{i}: {ty} = {value}");
        self.params.push(Param {
            capability: match modify {
                true => Capability::Modify,
                false => Capability::Read,
            },
            ..Param::synth(format!("c$a{i}"), ty)
        });
        self.args.push(form);
        self.call.push(format!("c_a{i}"));
    }

    fn param(
        &mut self,
        f: &Function,
        i: usize,
        p: &Param,
        pointers: &[String],
    ) -> Result<(), Diagnostic> {
        let name = &p.name;
        let refused = |rule| Diagnostic::refusal(p.line, p.col, "check", rule);
        let of = |ty: &Type| ty.clone();
        let Some((shape, option)) = shape(&p.ty, pointers) else {
            return Err(refused(crate::rules::rule!(
                ForeignParamType,
                func = f.name,
                param = name,
                ty = of(&p.ty)
            )));
        };
        let modify = p.capability == Capability::Modify;
        if p.capability == Capability::Consume
            && !matches!(shape, Shape::Pointer(_) | Shape::Scalar)
        {
            return Err(refused(crate::rules::rule!(
                ForeignConsume,
                func = f.name,
                param = name
            )));
        }
        let word = &self.word(&p.name);
        // A value type's rule would not see what C wrote, and no scalar here
        // is one: `shape` reads the type as written.
        match (shape, option, modify) {
            (Shape::Text, _, true) | (Shape::Bytes, true, true) => {
                return Err(refused(crate::rules::rule!(
                    ForeignModify,
                    func = f.name,
                    param = name,
                    ty = of(&p.ty)
                )))
            }
            (Shape::Bytes, true, false) => {
                return Err(refused(crate::rules::rule!(
                    ForeignParamType,
                    func = f.name,
                    param = name,
                    ty = of(&p.ty)
                )))
            }
            (Shape::Scalar, _, false) => self.as_is(p, Form::Value),
            (Shape::Scalar, _, true) => {
                self.local(
                    i,
                    Type::array(p.ty.clone()),
                    true,
                    &format!("[{word}]"),
                    Form::Out,
                );
                let _ = writeln!(self.after, "{word} = c_a{i}[0]");
            }
            (Shape::Text, false, false) => {
                let _ = writeln!(self.before, "c_textForC({word}, \"{}\")", f.name);
                self.as_is(p, Form::Text)
            }
            (Shape::Text, true, false) => {
                let value = format!(
                    "match {word} {{ Some(c_v) => c_bytesForC(c_v, \"{}\"), None => [] }}",
                    f.name
                );
                self.local(i, Type::array(byte()), false, &value, Form::MaybeText);
            }
            (Shape::Bytes | Shape::Numbers, _, _) => {
                self.as_is(p, Form::Elements { writes: modify })
            }
            (Shape::Pointer(t), _, _) => {
                let address = match option {
                    true => format!("match {word} {{ Some(c_v) => c_v.c_address, None => 0 }}"),
                    false => format!("{word}.c_address"),
                };
                if !modify {
                    self.local(i, Type::Int, false, &address, Form::Pointer(t));
                    return Ok(());
                }
                let value = format!("[{address}]");
                self.local(
                    i,
                    Type::array(Type::Int),
                    true,
                    &value,
                    Form::PointerOut(t.clone()),
                );
                let value = self.made(&t, option, &format!("c_a{i}[0]"), f);
                let _ = writeln!(self.after, "{word} = {value}");
            }
        }
        Ok(())
    }

    /// The value of the C type `t` at `address`, or an `Option` of one. A NULL
    /// where the signature promises a pointer ends the program.
    fn made(&mut self, t: &str, option: bool, address: &str, f: &Function) -> String {
        let t = self.word(t);
        match option {
            true => format!(
                "if {address} == 0 {{ None }} else {{ Some({t} {{ c_address: {address} }}) }}"
            ),
            false => format!(
                "{t} {{ c_address: c_needPointer({address}, \"{}\") }}",
                f.name
            ),
        }
    }

    fn returns(&mut self, f: &Function, pointers: &[String]) -> Result<(), Diagnostic> {
        if f.ret == Type::Unit {
            (self.ret, self.ret_form) = (Some(Type::Unit), Some(Form::Nothing));
            return Ok(());
        }
        let symbol = &f.name;
        let (form, result) = match shape(&f.ret, pointers) {
            Some((Shape::Scalar, _)) => {
                (self.ret, self.ret_form) = (Some(f.ret.clone()), Some(Form::Value));
                self.result = "return c_r".to_string();
                return Ok(());
            }
            Some((Shape::Text, true)) => (Form::Text, "c_textFromC(c_r)".to_string()),
            Some((Shape::Text, false)) => {
                (Form::Text, format!("c_needTextFromC(c_r, \"{symbol}\")"))
            }
            Some((Shape::Bytes, true)) => (Form::Text, "c_bytesFromC(c_r)".to_string()),
            Some((Shape::Bytes, false)) => {
                (Form::Text, format!("c_needBytesFromC(c_r, \"{symbol}\")"))
            }
            Some((Shape::Pointer(t), option)) => {
                let r = self.made(&t, option, "c_r", f);
                (Form::Pointer(t), r)
            }
            Some((Shape::Numbers, _)) | None => {
                return Err(refuse!(
                    "check",
                    f.line,
                    f.col,
                    ForeignReturnType,
                    func = f.name,
                    ty = f.ret
                ))
            }
        };
        (self.ret, self.ret_form) = (Some(Type::Int), Some(form));
        self.result = format!("return {result}");
        Ok(())
    }

    /// Makes `f` the function that crosses, and answers the one around it.
    /// `used` collects the functions of [`SPEC`] it calls.
    fn finish(self, f: &mut Function, used: &mut Vec<String>) -> Function {
        let ret = self.ret.unwrap_or(Type::Unit);
        if let Some(c) = &mut f.foreign {
            c.args = self.args;
            c.ret = self.ret_form.unwrap_or(Form::Nothing);
        }
        let raw = format!("{}{RAW}", f.name);
        let call = format!("c_call({})", self.call.join(", "));
        let first = match ret {
            Type::Unit => call,
            _ => format!("let c_r = {call}"),
        };
        let text = format!(
            "{{\n{}{first}\n{}{}\n}}",
            self.before, self.after, self.result
        );
        let name = std::mem::replace(&mut f.name, raw.as_str().into());
        let body = block(&text, f.line, &raw, &self.words, used);
        let written = Function {
            foreign: None,
            is_extern: false,
            name,
            body: crate::ast::Body::Written(body),
            ..f.clone()
        };
        f.params = self.params;
        f.ret = ret;
        f.doc = None;
        f.col = 0;
        written
    }
}

/// `UInt8`.
fn byte() -> Type {
    Type::IntN {
        bits: 8,
        signed: false,
    }
}

/// What [`Around::word`] writes before a place in `words`.
const WORD: &str = "c_word";

/// Parses `text`, every token at `line`. `c_word3` is `words[3]`, `c_x` is the
/// name `c$x`, `c_call` is `raw`, and any other `c_x(` calls the function `x` of
/// [`SPEC`].
fn block(
    text: &str,
    line: usize,
    raw: &str,
    words: &[String],
    used: &mut Vec<String>,
) -> crate::ast::Block {
    let mut tokens = lex(text).unwrap_or_else(|d| unreachable!("{text}: {}", d.message));
    for i in 0..tokens.len() {
        let called = matches!(tokens.get(i + 1), Some(t) if t.tok == Tok::LParen);
        let t = &mut tokens[i];
        (t.line, t.end) = (line, (line, 0));
        t.col = 0;
        let Tok::Ident(w) = &mut t.tok else { continue };
        if let Some(own) = (w.strip_prefix(WORD)).and_then(|k| words.get(k.parse::<usize>().ok()?))
        {
            *w = Spelling::Own(own.clone());
            continue;
        }
        let Some(rest) = w.strip_prefix("c_") else {
            continue;
        };
        *w = Spelling::Own(match rest {
            "call" => raw.to_string(),
            _ => {
                if called && !used.iter().any(|u| u == rest) {
                    used.push(rest.to_string());
                }
                format!("c${rest}")
            }
        });
    }
    crate::parser::body(tokens, &Default::default(), &[])
        .unwrap_or_else(|d| unreachable!("{text}: {:?}", d.first().map(|d| &d.message)))
}
