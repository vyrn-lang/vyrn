//! `extern "library" fn` and `extern "library" type`: what a program calls in a
//! foreign library, and how each value crosses.
//!
//! A foreign type is a record of one private field, the pointer ([`ADDRESS`]), whose
//! name no source can spell. So a program holds, passes and drops a pointer,
//! and can neither read through it nor make one.
//!
//! [`expand`] rewrites each foreign function a module declares. The bodiless
//! function that crosses takes only scalars, byte blocks and arrays, and
//! [`Foreign`] says what each stands for; the module that
//! builds the library (`std/foreign`) writes the code that calls it from that. A Vyrn function stands around that one
//! and has the signature as written, such as one with `Option<Statement>`; the
//! module's calls reach it.

use std::fmt::Write;

use crate::ast::{Capability, Field, Function, ImplBlock, Param, Program, Stmt, Type, TypeDecl};
use crate::diagnostics::Diagnostic;
use crate::lexer::{lex, Spelling, Tok};
use crate::prelude::Role;
use crate::rules::refuse;

/// The field of a foreign type: the pointer, never 0.
const ADDRESS: &str = "c$address";

/// The library of `std/c/vyrn.von` with which
/// `std/runtime/foreign` takes what another library hands back.
pub const HOST: &str = "vyrn";

/// The module the functions [`expand`] writes call.
pub const SPEC: &str = "std/runtime/foreign";

/// The module of those around a function with `effects waits`, and the ones it has.
const WORK: (&str, [&str; 4]) = (
    "std/runtime/foreign-work",
    ["begin", "worked", "still", "ended"],
);

/// The type of [`SPEC`] that says where a text or an array of a library stands.
const KEPT: &str = "Handed";

/// What ends the name of the function that crosses. The one around it has the
/// name the program wrote.
const RAW: &str = "$c";

/// The name of the function that crosses for the declared `name`.
pub fn crossing(name: &str) -> String {
    format!("{name}{RAW}")
}

/// Whether `name` is of a function that crosses.
pub fn is_crossing(name: &str) -> bool {
    name.ends_with(RAW)
}

/// `name` as the program wrote it.
pub fn spoken(name: &str) -> &str {
    name.strip_suffix(RAW).unwrap_or(name)
}

/// The foreign function a bodiless declaration calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Foreign {
    /// The key under `libraries` in `vyrn.von`.
    pub library: String,
    /// What it calls there.
    pub callee: Callee,
    /// What each parameter stands for.
    pub args: Vec<Form>,
    pub ret: Answer,
    /// With `effects waits`, what the call answers. The function that crosses then answers the
    /// address of the work, which another thread does.
    pub waits: Option<Type>,
}

/// What a call of a library reaches.
#[derive(Debug, Clone, PartialEq)]
pub enum Callee {
    Function(String),
    /// The function `name` of the type `of`.
    Member {
        of: String,
        name: String,
    },
    /// What ends a value of this type.
    Release(String),
}

/// How a value that crosses reads in the library.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    /// A scalar.
    Value,
    /// A String.
    Text,
    /// Two parameters: 1 for the `Some` of a String, and the text.
    MaybeText,
    /// Two parameters: 1 for the `Some` of a scalar, and the scalar.
    MaybeValue,
    /// The second parameter of the two.
    Rest,
    /// An array of scalars, or of this record: the address of its elements, then how many.
    Elements { writes: bool, of: Option<String> },
    /// An array of one element, a scalar or this record: its address.
    Out(Option<String>),
    /// This record by value: an array of one.
    Record(String),
    /// A pointer to a foreign type, as an `Int64`.
    Pointer(Pointer),
    /// An array of one pointer to this foreign type: its address. With `maybe`, it may be NULL.
    PointerOut { of: String, maybe: bool },
    /// A function of the program, which the library may call until its own call ends: an array of
    /// one function value, whose address crosses. The value takes numbers alone ([`Form::Value`]
    /// one, a text its address and its length, an array and a record their address, the count
    /// and the bytes, and a pointer itself) and answers one: a text as `givenText` of [`SPEC`] does.
    Callback {
        args: Vec<(Type, Form)>,
        ret: (Type, Back),
    },
}

/// A pointer to the foreign type `of` that a program hands over.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointer {
    pub of: String,
    /// It may be NULL.
    pub maybe: bool,
    /// The library may change the value behind it.
    pub writes: bool,
    /// The value is the library's from now on.
    pub given: bool,
}

/// What a library answers. `Maybe` and `Either` answer an `Int64`, 1 for the success. Each [`Back`]
/// they hold, and the one of `Always` where it is no scalar and no pointer, is written to an array
/// of one that stands after the arguments, a [`Back::Nothing`] to none.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Always(Back),
    Maybe(Back),
    Either(Back, Back),
}

/// A value that a library hands back.
#[derive(Debug, Clone, PartialEq)]
pub enum Back {
    Nothing,
    Value,
    /// A pointer to the foreign type `of`. With `owned` the program ends the value ([`release`]).
    Pointer {
        of: String,
        owned: bool,
    },
    Record(String),
    Text,
    /// An array of scalars, or of this record.
    Elements(Option<String>),
}

impl Pointer {
    /// A pointer to a value of `of`, which the library only reads.
    fn to(of: &str) -> Pointer {
        Pointer {
            of: of.to_string(),
            maybe: false,
            writes: false,
            given: false,
        }
    }
}

impl Answer {
    /// What it writes after the arguments, in order.
    pub fn places(&self) -> Vec<&Back> {
        let some = |b: &&Back| **b != Back::Nothing;
        match self {
            Answer::Always(Back::Value | Back::Pointer { .. }) => vec![],
            Answer::Always(b) | Answer::Maybe(b) => [b].into_iter().filter(some).collect(),
            Answer::Either(a, b) => [a, b].into_iter().filter(some).collect(),
        }
    }
}

impl Foreign {
    /// The declaration of `callee` in `library`, before [`expand`].
    pub fn new(library: String, callee: Callee) -> Foreign {
        Foreign {
            library,
            callee,
            args: Vec::new(),
            ret: Answer::Always(Back::Nothing),
            waits: None,
        }
    }
}

/// The declaration of the foreign type `name`.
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
            placed: false,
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
        field_defaults: crate::ast::FieldDefaults::default(),
        released: false,
        library: None,
        line,
    }
}

/// The release of a value of the foreign type `of`, whose functions `extern "library" impl` declares
/// at `line` and `col`: the library ends it.
pub fn release(library: String, of: String, (line, col): (usize, usize)) -> ImplBlock {
    let ty = Type::Named(of.as_str().into());
    let mut this = Param::synth("self", ty.clone());
    (this.capability, this.line, this.col) = (Capability::Consume, line, col);
    let callee = Callee::Release(of);
    ImplBlock {
        protocol: Role::Owned.name().into(),
        type_params: Vec::new(),
        type_bounds: Default::default(),
        ty,
        assoc: Vec::new(),
        consts: Vec::new(),
        methods: vec![Function {
            line,
            col,
            is_extern: true,
            foreign: Some(Box::new(Foreign::new(library, callee))),
            ..Function::synth(Role::Owned.member(0), vec![this], Type::Unit, Vec::new())
        }],
        flattened: Vec::new(),
        places: Vec::new(),
        proofs: Vec::new(),
        derived: false,
        implied: false,
        module: None,
        line,
        col,
    }
}

/// Makes `t`, declared as `extern "library" type T = { .. }`, a record whose fields stand in
/// memory as they are written.
pub fn place(t: &mut TypeDecl, library: String) {
    t.library = Some(library);
    if let Type::Record(fields) = &mut t.base {
        fields.iter_mut().for_each(|f| f.placed = true);
    }
}

/// Whether `fields` are those of a record another language declares ([`place`]).
pub fn is_placed(fields: &[Field]) -> bool {
    !fields.is_empty() && fields.iter().all(|f| f.placed)
}

/// Whether `base` is a foreign type's ([`type_decl`]).
pub fn is_pointer(base: &Type) -> bool {
    matches!(base, Type::Record(fields) if matches!(&fields[..], [f] if f.name == ADDRESS))
}

/// A type of a foreign signature, read in the module that declares it.
enum Shape {
    Scalar,
    Text,
    /// An array of a scalar, or of this record.
    Elements(Option<String>),
    Pointer(String),
    Record(String),
    /// A function of these parameters and this result.
    Function(Vec<Type>, Type),
}

/// The types a module declares of its libraries, by name.
struct Declared {
    pointers: Vec<String>,
    records: Vec<(String, Vec<Field>)>,
    /// The pointers whose values a library ends: those with an `extern impl` ([`release`]).
    owned: Vec<String>,
}

impl Declared {
    fn of(program: &Program, errors: &mut Vec<Diagnostic>) -> Declared {
        let mut out = Declared {
            pointers: Vec::new(),
            records: Vec::new(),
            owned: (program.impls.iter().filter(|i| ends(i)))
                .map(|i| i.ty.to_string())
                .collect(),
        };
        // A field's record stands before the record, so none holds itself.
        for t in &program.type_decls {
            match &t.base {
                b if is_pointer(b) => {
                    // The address of a value that nothing ends is the module's own matter.
                    if t.exported && !out.owned.contains(&t.name) {
                        errors.push(refuse!("check", t.line, 0, ForeignExport));
                    }
                    out.pointers.push(t.name.clone())
                }
                Type::Record(fields) if is_placed(fields) => {
                    for f in fields.iter().filter(|f| !out.holds(&f.ty)) {
                        let (record, field) = (&t.name, &f.name);
                        // A field's rule is a type of its own, named so.
                        let ruled = crate::ast::owned_name(record, field);
                        errors.push(match &f.ty {
                            Type::Named(n) if **n == *ruled => {
                                refuse!("check", t.line, 0, ForeignFieldRule, record, field)
                            }
                            ty => {
                                refuse!("check", t.line, 0, ForeignFieldType, record, field, ty)
                            }
                        });
                    }
                    out.records.push((t.name.clone(), fields.clone()));
                }
                _ => {}
            }
        }
        out
    }

    fn record(&self, ty: &Type) -> Option<&(String, Vec<Field>)> {
        match ty {
            Type::Named(n) => self.records.iter().find(|(r, _)| *r == **n),
            _ => None,
        }
    }

    /// Whether a record of another language has a field of type `ty`.
    fn holds(&self, ty: &Type) -> bool {
        ty.is_scalar() && !ty.is_string() || fixed(ty).is_some() || self.record(ty).is_some()
    }
}

/// The element and the length of a fixed array of scalars.
fn fixed(ty: &Type) -> Option<(&Type, usize)> {
    match ty.as_inline() {
        Some((crate::ast::Intrinsic::ArrayN, e, n)) if e.is_scalar() && !e.is_string() && n > 0 => {
            Some((e, n))
        }
        _ => None,
    }
}

/// How many bytes the scalar `ty` takes.
fn bytes(ty: &Type) -> u32 {
    match ty {
        Type::Bool => 1,
        Type::IntN { bits, .. } => u32::from(*bits) / 8,
        Type::Float32 => 4,
        _ => 8,
    }
}

fn scalar_zero(ty: &Type) -> &'static str {
    match ty {
        Type::Bool => "false",
        Type::Float | Type::Float32 => "0.0",
        _ => "0",
    }
}

/// The type in the `Option` that `ty` is, or `ty`, and whether it is one.
fn optional(ty: &Type) -> (&Type, bool) {
    let option = crate::sums::option();
    match ty {
        Type::Enum(vs) if option.is(vs) => (option.args(vs).next().unwrap_or(ty), true),
        _ => (ty, false),
    }
}

/// What `ty` is in another language.
fn shape(ty: &Type, types: &Declared) -> Option<Shape> {
    Some(match ty {
        t if t.is_string() => Shape::Text,
        t if t.is_scalar() => Shape::Scalar,
        Type::Fn(args, ret) => Shape::Function(args.clone(), (**ret).clone()),
        Type::Named(n) if types.pointers.iter().any(|p| *p == **n) => Shape::Pointer(n.to_string()),
        Type::Named(n) if types.record(ty).is_some() => Shape::Record(n.to_string()),
        t => {
            let e = t.array_of()?;
            match types.record(e) {
                Some((r, _)) => Shape::Elements(Some(r.clone())),
                None => e.is_numeric().then_some(Shape::Elements(None))?,
            }
        }
    })
}

/// Whether `i` is a [`release`] that [`expand`] has not written yet.
fn ends(i: &ImplBlock) -> bool {
    i.methods.first().is_some_and(|m| m.foreign.is_some())
}

/// Rewrites each foreign function `program` declares: the one that crosses, and the
/// function around it, which is as good a function value as any.
pub fn expand(program: &mut Program) -> Vec<Diagnostic> {
    let placed = |t: &TypeDecl| matches!(&t.base, Type::Record(fields) if is_placed(fields));
    if !program.functions.iter().any(|f| f.foreign.is_some())
        && !(program.type_decls.iter()).any(|t| placed(t) || is_pointer(&t.base))
        && !program.impls.iter().any(ends)
    {
        return Vec::new();
    }
    let mut errors = Vec::new();
    let types = Declared::of(program, &mut errors);
    let mut around = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for f in &mut program.functions {
        if f.foreign.is_none() {
            continue;
        }
        match Around::of(f, &types) {
            Ok(a) => around.push(a.finish(f, &mut used)),
            Err(d) => errors.push(d),
        }
    }
    for i in program.impls.iter().filter(|i| ends(i)) {
        let of = i.ty.to_string();
        if !types.pointers.contains(&of) && !types.records.iter().any(|(r, _)| *r == of) {
            errors.push(refuse!("check", i.line, i.col, ForeignImpl, of));
        }
    }
    // The program holds a record itself, so nothing ends one.
    (program.impls).retain(|i| !ends(i) || types.pointers.contains(&i.ty.to_string()));
    for m in (program.impls.iter_mut())
        .filter(|i| ends(i))
        .map(|i| &mut i.methods[0])
    {
        let (mut raw, of) = (m.clone(), m.params[0].ty.to_string());
        *m = Around::release(&of).finish(&mut raw, &mut used);
        program.functions.push(raw);
    }
    program.functions.extend(around);
    let (work, spec): (Vec<_>, Vec<_>) =
        used.into_iter().partition(|u| WORK.1.contains(&u.as_str()));
    for (names, module) in [(spec, SPEC), (work, WORK.0)] {
        if !names.is_empty() {
            program.imports.push(import(&names, module));
        }
    }
    errors
}

/// The import of `names` of `module`, each under a name no source spells.
fn import(names: &[String], module: &str) -> crate::ast::ImportDecl {
    crate::ast::ImportDecl {
        names: (names.iter())
            .map(|n| crate::ast::ImportName {
                original: n.to_string(),
                alias: Some(format!("c${n}")),
                col: 0,
            })
            .collect(),
        namespace: None,
        source: crate::ast::ImportSource::Path(module.to_string()),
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
    answer: Option<Answer>,
    before: String,
    call: Vec<String>,
    after: String,
    result: String,
    words: Vec<String>,
}

impl Around {
    fn of(f: &Function, types: &Declared) -> Result<Around, Diagnostic> {
        let mut a = Around::default();
        if !f.effects.is_empty() {
            if f.effects != ["waits"] {
                return Err(refuse!(
                    "check",
                    f.line,
                    f.col,
                    ForeignEffects,
                    func = f.name
                ));
            }
            let lends = |p: &&Param| matches!(p.ty, Type::Fn(..));
            if let Some(p) = f.params.iter().find(lends) {
                return Err(refuse!(
                    "check",
                    p.line,
                    p.col,
                    ForeignWaitsFunction,
                    func = f.name,
                    param = p.name
                ));
            }
        }
        for (i, p) in f.params.iter().enumerate() {
            a.param(f, i, p, types)?;
        }
        a.returns(f, types)?;
        Ok(a)
    }

    /// The release of `self`. A value that was given away has the address 0.
    fn release(of: &str) -> Around {
        let mut a = Around::default();
        a.local(
            0,
            Type::Int,
            false,
            "self.c_address",
            Form::Pointer(Pointer {
                given: true,
                ..Pointer::to(of)
            }),
        );
        a.before.push_str("if c_a0 == 0 { return }\n");
        a
    }

    /// How the text writes the program's name `w`.
    fn word(&mut self, w: &str) -> String {
        if w == "self" {
            return w.to_string();
        }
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
        let spelled = ty.to_string().replace("c$", "c_");
        let _ = writeln!(self.before, "let mut c_a{i}: {spelled} = {value}");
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
        types: &Declared,
    ) -> Result<(), Diagnostic> {
        let name = &p.name;
        let refused = |rule| Diagnostic::refusal(p.line, p.col, "check", rule);
        let of = |ty: &Type| ty.clone();
        let no_form = || {
            refused(crate::rules::rule!(
                ForeignParamType,
                func = f.name,
                param = name,
                ty = of(&p.ty)
            ))
        };
        let (inner, option) = optional(&p.ty);
        let shape = shape(inner, types).ok_or_else(no_form)?;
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
        // A value type's rule would not see what the library wrote, and no scalar here
        // is one: `shape` reads the type as written.
        match (shape, option, modify) {
            (Shape::Text, _, true) => {
                return Err(refused(crate::rules::rule!(
                    ForeignModify,
                    func = f.name,
                    param = name,
                    ty = of(&p.ty)
                )))
            }
            (Shape::Scalar, true, true)
            | (Shape::Elements(_), true, _)
            | (Shape::Record(_), true, _) => return Err(no_form()),
            (Shape::Function(args, ret), false, false) => {
                self.callback(i, word, &args, &ret, types)
                    .ok_or_else(no_form)?;
            }
            (Shape::Function(..), ..) => return Err(no_form()),
            (Shape::Scalar, false, false) => self.as_is(p, Form::Value),
            (Shape::Scalar, false, true) => {
                self.local(i, one(&p.ty), true, &format!("[{word}]"), Form::Out(None));
                let _ = writeln!(self.after, "{word} = c_a{i}[0]");
            }
            (Shape::Text, false, false) => self.as_is(p, Form::Text),
            (Shape::Scalar | Shape::Text, true, false) => {
                let (zero, form) = match inner.is_string() {
                    true => ("\"\"", Form::MaybeText),
                    false => (scalar_zero(inner), Form::MaybeValue),
                };
                let there = format!("match {word} {{ Some(_) => 1, None => 0 }}");
                self.local(i, Type::Int, false, &there, form);
                let value = format!("match {word} {{ Some(c_v) => c_v.copy(), None => {zero} }}");
                self.local(i + f.params.len(), inner.clone(), false, &value, Form::Rest);
            }
            (Shape::Record(r), false, _) => {
                let form = match modify {
                    true => Form::Out(Some(r)),
                    false => Form::Record(r),
                };
                let value = format!("[{word}]");
                self.local(i, one(&p.ty), modify, &value, form);
                if modify {
                    let _ = writeln!(self.after, "{word} = c_a{i}[0]");
                }
            }
            (Shape::Elements(of), false, writes) => self.as_is(p, Form::Elements { writes, of }),
            (Shape::Pointer(t), _, _) => {
                let owned = types.owned.contains(&t);
                // The value that a library ends is replaced in place, or not at all.
                if owned && option && modify {
                    return Err(no_form());
                }
                let given = owned && p.capability == Capability::Consume;
                let address = match option {
                    _ if given => "0".to_string(),
                    true => format!("match {word} {{ Some(c_v) => c_v.c_address, None => 0 }}"),
                    false => format!("{word}.c_address"),
                };
                if owned || !modify {
                    let form = Form::Pointer(Pointer {
                        maybe: option,
                        writes: modify,
                        given,
                        ..Pointer::to(&t)
                    });
                    self.local(i, Type::Int, false, &address, form);
                }
                if given {
                    // The release of a value with the address 0 does nothing.
                    let take = |v: &str| {
                        format!(
                            "let mut c_o{i} = {v}\nc_a{i} = c_o{i}.c_address\nc_o{i}.c_address = 0"
                        )
                    };
                    let _ = match option {
                        true => writeln!(
                            self.before,
                            "if let Some(c_v) = {word} {{\n{}\n}}",
                            take("c_v")
                        ),
                        false => writeln!(self.before, "{}", take(word)),
                    };
                }
                if owned || !modify {
                    return Ok(());
                }
                let form = Form::PointerOut {
                    of: t.clone(),
                    maybe: option,
                };
                self.local(i, one(&Type::Int), true, &format!("[{address}]"), form);
                let value = self.made(&t, option, &format!("c_a{i}[0]"));
                let _ = writeln!(self.after, "{word} = {value}");
            }
        }
        Ok(())
    }

    /// The function `word`, the parameter `i`, crosses in a function that takes and answers
    /// numbers ([`Form::Callback`]). `None` if one of its types does not cross so.
    fn callback(
        &mut self,
        i: usize,
        word: &str,
        args: &[Type],
        ret: &Type,
        types: &Declared,
    ) -> Option<()> {
        let (mut takes, mut names, mut given) = (Vec::new(), Vec::new(), Vec::new());
        let (mut forms, mut before, mut after) = (Vec::new(), String::new(), String::new());
        for (k, ty) in args.iter().enumerate() {
            let mut number = |ty: &Type, of: &str| {
                takes.push(ty.clone());
                names.push(format!("c_{of}{k}"));
                format!("c_{of}{k}")
            };
            let value = format!("c_v{k}");
            let (ty, maybe) = optional(ty);
            let shape = shape(ty, types)?;
            if maybe && !matches!(shape, Shape::Pointer(_)) {
                return None;
            }
            match shape {
                Shape::Scalar => {
                    given.push(number(ty, "n"));
                    forms.push((ty.clone(), Form::Value));
                }
                Shape::Text => {
                    let (at, n) = (number(&Type::Int, "n"), number(&Type::Int, "m"));
                    let _ = writeln!(before, "let {value} = c_lentText({at}, {n})");
                    given.push(value);
                    forms.push((ty.clone(), Form::Text));
                }
                Shape::Elements(of) => {
                    let at = number(&Type::Int, "n");
                    let (n, size) = (number(&Type::Int, "m"), number(&Type::Int, "k"));
                    let e = match &of {
                        Some(r) => self.word(r),
                        None => ty.array_of()?.to_string(),
                    };
                    let _ = writeln!(
                        before,
                        "let {value}: Array<{e}> = c_lent({at}, {n}, {size})"
                    );
                    given.push(value);
                    forms.push((ty.clone(), Form::Elements { writes: false, of }));
                }
                Shape::Record(r) => {
                    let at = number(&Type::Int, "n");
                    let (n, size) = (number(&Type::Int, "m"), number(&Type::Int, "k"));
                    let of = self.word(&ty.to_string());
                    let _ = writeln!(
                        before,
                        "let {value}: Array<{of}> = c_lent({at}, {n}, {size})"
                    );
                    given.push(format!("{value}[0]"));
                    forms.push((ty.clone(), Form::Record(r)));
                }
                Shape::Pointer(t) => {
                    let at = number(&Type::Int, "n");
                    let made = self.made(&t, maybe, &at);
                    let of = self.word(&t);
                    let _ = match maybe {
                        true => writeln!(before, "let {value}: Option<{of}> = {made}"),
                        false => writeln!(before, "let mut {value} = {made}"),
                    };
                    // The library ends the value, so its release here does nothing.
                    if types.owned.contains(&t) {
                        let _ = match maybe {
                            true => writeln!(
                                after,
                                "if let Some(c_w) = {value} {{\nlet mut c_z = c_w\nc_z.c_address = 0\n}}"
                            ),
                            false => writeln!(after, "{value}.c_address = 0"),
                        };
                    }
                    given.push(value);
                    let to = Pointer {
                        maybe,
                        ..Pointer::to(&t)
                    };
                    forms.push((ty.clone(), Form::Pointer(to)));
                }
                Shape::Function(..) => return None,
            }
        }
        let call = format!("{word}({})", given.join(", "));
        let (back, raw, first, last) = match (ret, shape(ret, types)) {
            (Type::Unit, _) => (Back::Nothing, Type::Unit, call, ""),
            (_, Some(Shape::Scalar)) => (
                Back::Value,
                ret.clone(),
                format!("let c_r = {call}"),
                "return c_r",
            ),
            (_, Some(Shape::Text)) => (
                Back::Text,
                Type::Int,
                format!("let c_r = {call}"),
                "return c_givenText(c_r)",
            ),
            _ => return None,
        };
        let ty = one(&Type::Fn(takes, Box::new(raw)));
        let value = format!(
            "[({}) -> {{\n{before}{first}\n{after}{last}\n}}]",
            names.join(", ")
        );
        self.local(
            i,
            ty,
            false,
            &value,
            Form::Callback {
                args: forms,
                ret: (ret.clone(), back),
            },
        );
        Some(())
    }

    /// The source of a value of `ty`, a type [`Declared::holds`], that is all zeros.
    fn zero(&mut self, ty: &Type, types: &Declared) -> String {
        if let Some((e, n)) = fixed(ty) {
            return format!("[{}]", vec![scalar_zero(e); n].join(", "));
        }
        let Some((name, fields)) = types.record(ty) else {
            return scalar_zero(ty).to_string();
        };
        let fields: Vec<String> = (fields.iter())
            .map(|f| format!("{}: {}", self.word(&f.name), self.zero(&f.ty, types)))
            .collect();
        format!("{} {{ {} }}", self.word(name), fields.join(", "))
    }

    /// The value of the foreign type `t` at `address`, or an `Option` of one, `None` for 0.
    fn made(&mut self, t: &str, option: bool, address: &str) -> String {
        let t = self.word(t);
        match option {
            true => format!(
                "if {address} == 0 {{ None }} else {{ Some({t} {{ c_address: {address} }}) }}"
            ),
            false => format!("{t} {{ c_address: {address} }}"),
        }
    }

    /// The form of `ty`, one of the values that `f` answers, and the source of the value, which
    /// is read from the place `c_a<i>`, or from `c_r` for one that needs none.
    fn back(
        &mut self,
        f: &Function,
        ty: &Type,
        i: usize,
        direct: bool,
        types: &Declared,
    ) -> Result<(Back, String), Diagnostic> {
        let there = match direct {
            true => "c_r".to_string(),
            false => format!("c_a{i}[0]"),
        };
        let kept = |e: Type| Type::app(format!("c${KEPT}"), [e]);
        let (back, place, start, value) = match (ty, shape(ty, types)) {
            (Type::Unit, _) => return Ok((Back::Nothing, "()".into())),
            (_, None) => {
                return Err(refuse!(
                    "check",
                    f.line,
                    f.col,
                    ForeignReturnType,
                    func = f.name,
                    ty = f.ret
                ))
            }
            (_, Some(Shape::Scalar)) => (Back::Value, ty.clone(), scalar_zero(ty).into(), there),
            (_, Some(Shape::Pointer(t))) => {
                let value = self.made(&t, false, &there);
                let owned = types.owned.contains(&t);
                (Back::Pointer { of: t, owned }, Type::Int, "0".into(), value)
            }
            (_, Some(Shape::Record(r))) => {
                (Back::Record(r), ty.clone(), self.zero(ty, types), there)
            }
            (_, Some(Shape::Function(..))) => {
                return Err(refuse!(
                    "check",
                    f.line,
                    f.col,
                    ForeignReturnType,
                    func = f.name,
                    ty = f.ret
                ))
            }
            (_, Some(Shape::Text)) => {
                let value = format!("c_takenText({there}, \"{}\")", f.name);
                (Back::Text, kept(byte()), "c_nothingKept()".into(), value)
            }
            (_, Some(Shape::Elements(of))) => {
                let e = ty.array_of().cloned().unwrap_or(Type::Unit);
                let value = format!("c_taken({there})");
                (Back::Elements(of), kept(e), "c_nothingKept()".into(), value)
            }
        };
        if !direct {
            self.local(i, one(&place), true, &format!("[{start}]"), Form::Rest);
            self.args.pop();
        }
        Ok((back, value))
    }

    fn returns(&mut self, f: &Function, types: &Declared) -> Result<(), Diagnostic> {
        let (sum, n) = (crate::sums::result(), 2 * f.params.len());
        let (inner, option) = optional(&f.ret);
        let (answer, ret, result) = match &f.ret {
            Type::Enum(vs) if sum.is(vs) => {
                let args: Vec<&Type> = sum.args(vs).collect();
                let (ok, good) = self.back(f, args[0], n, false, types)?;
                let (err, bad) = self.back(f, args[1], n + 1, false, types)?;
                let value = format!("if c_r == 1 {{ Ok({good}) }} else {{ Err({bad}) }}");
                (Answer::Either(ok, err), Type::Int, value)
            }
            _ if option => {
                let (some, value) = self.back(f, inner, n, false, types)?;
                let value = format!("if c_r == 1 {{ Some({value}) }} else {{ None }}");
                (Answer::Maybe(some), Type::Int, value)
            }
            ty => {
                let form = shape(ty, types);
                let direct = matches!(form, Some(Shape::Scalar | Shape::Pointer(_)));
                let (back, value) = self.back(f, ty, n, direct, types)?;
                let ret = match form {
                    Some(Shape::Scalar) => ty.clone(),
                    Some(Shape::Pointer(_)) => Type::Int,
                    _ => Type::Unit,
                };
                (Answer::Always(back), ret, value)
            }
        };
        if f.ret != Type::Unit {
            self.result = result;
        }
        (self.ret, self.answer) = (Some(ret), Some(answer));
        Ok(())
    }

    /// Makes `f` the function that crosses, and answers the one around it.
    /// `used` collects the functions of [`SPEC`] it calls.
    fn finish(self, f: &mut Function, used: &mut Vec<String>) -> Function {
        let ret = self.ret.unwrap_or(Type::Unit);
        if let Some(c) = &mut f.foreign {
            c.args = self.args;
            c.ret = self.answer.unwrap_or(Answer::Always(Back::Nothing));
            c.waits = (!f.effects.is_empty()).then(|| ret.clone());
        }
        let raw = match &f.foreign.as_ref().map(|c| &c.callee) {
            Some(Callee::Member { of, name }) => format!("{of}${name}{RAW}"),
            Some(Callee::Release(of)) => format!("{of}$release{RAW}"),
            _ => crossing(&f.name),
        };
        let waits = !std::mem::take(&mut f.effects).is_empty();
        let mut text = String::from("{\n");
        if waits {
            text.push_str("await c_begin()\n");
        }
        text.push_str(&self.before);
        let call = format!("c_call({})", self.call.join(", "));
        let _ = match (&ret, waits) {
            (ty, true) => {
                let (ty, size) = match ty {
                    Type::Unit => (&Type::Int, 8),
                    ty => (ty, bytes(ty)),
                };
                writeln!(
                    text,
                    "let c_j = {call}\nlet c_r: {ty} = await c_worked(c_j, {size})"
                )
            }
            (Type::Unit, _) => writeln!(text, "{call}"),
            _ => writeln!(text, "let c_r = {call}"),
        };
        text.push_str(&self.after);
        if waits {
            // What is lent stays until the library is done.
            for x in &self.call {
                let _ = writeln!(text, "c_still({x})");
            }
        }
        let _ = match (self.result.as_str(), waits) {
            ("", true) => writeln!(text, "await c_ended()"),
            ("", false) => Ok(()),
            (r, true) => writeln!(text, "let c_v = {r}\nawait c_ended()\nreturn c_v"),
            (r, false) => writeln!(text, "return {r}"),
        };
        text.push('}');
        let name = std::mem::replace(&mut f.name, raw.as_str().into());
        let mut body = block(&text, f.line, &raw, &self.words, used);
        // `c_v` has the type as the program wrote it, which the text can't spell.
        for s in &mut body.stmts {
            match s {
                Stmt::Let { name, ty, .. } if name == "c$v" => *ty = Some(f.ret.clone()),
                _ => {}
            }
        }
        let written = Function {
            foreign: None,
            is_extern: false,
            name,
            body: crate::ast::Body::Written(body),
            ..f.clone()
        };
        f.params = self.params;
        f.ret = if waits { Type::Int } else { ret };
        f.doc = None;
        f.col = 0;
        written
    }
}

/// `Array<ty, 1>`, which crosses as the address of its element and needs no allocation.
fn one(ty: &Type) -> Type {
    Type::inline(crate::ast::Intrinsic::ArrayN, ty.clone(), 1)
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
/// name `c$x`, `c_call` is `raw`, and [`KEPT`] and any other `c_x(` are of [`SPEC`].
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
                if (called || rest == KEPT) && !used.iter().any(|u| u == rest) {
                    used.push(rest.to_string());
                }
                format!("c${rest}")
            }
        });
    }
    crate::parser::body(tokens, &Default::default(), &[])
        .unwrap_or_else(|d| unreachable!("{text}: {:?}", d.first().map(|d| &d.message)))
}
