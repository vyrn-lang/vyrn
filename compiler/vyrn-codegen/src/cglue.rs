//! The C that calls a program's C libraries, one function per
//! `extern "library" fn` ([`vyrn_frontend::foreign`]).
//!
//! Each function has one shape whatever it calls, `const char* f(unsigned char*
//! memory, uint64_t* slots)`: the module's arguments in, the result in slot 0,
//! and NULL or why the call cannot be made. So a native binary and `vyrn run`,
//! which loads the same C as a shared library, need no second reading of a
//! signature.
//!
//! The C includes the library's own headers, and [`FLAGS`] make a conversion
//! that loses a value or changes a pointer an error. So clang holds each
//! declaration to the header, at the declaration's line. It cannot hold a
//! 64-bit integer an array lends or a call writes: `long` and `long long` are
//! two types of one size, and which one the header says is not in the
//! declaration, so that address crosses as `void*`.
//!
//! The module carries the C in its custom section [`SECTION`], because the
//! emitter alone knows the names its imports end with.

use std::fmt::Write;

use vyrn_frontend::ast::{Function, Type};
use vyrn_frontend::foreign::{Foreign, Form};

/// The import namespace of the C functions.
pub const IMPORTS: &str = "vyrn_c";

/// The custom section that holds the [`Row`]s, one per C function the module
/// reaches.
pub const SECTION: &str = "vyrn:c";

/// What clang takes to hold a declaration to its header.
pub const FLAGS: &[&str] = &[
    "-std=gnu2x",
    "-Werror=conversion",
    "-Werror=sign-conversion",
    "-Werror=float-conversion",
    "-Werror=int-conversion",
    "-Werror=incompatible-pointer-types",
    "-Werror=incompatible-pointer-types-discards-qualifiers",
    "-Werror=implicit-function-declaration",
    "-Wno-pointer-sign",
];

/// What stands before the library's headers: the helpers of the functions.
pub const PRELUDE: &str = include_str!("cglue.h");

/// The functions of `foreign::HOST`, which has no header.
pub const HOST: &str = "\
static int64_t vyrn_text_length(int64_t at) {\n\
    return (int64_t)strlen((const char*)(uintptr_t)at);\n\
}\n\
static void vyrn_text_copy(int64_t at, uint8_t* to, unsigned _BitInt(31) n) {\n\
    memcpy(to, (const void*)(uintptr_t)at, (size_t)n);\n\
}\n";

/// One C function of a module.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Its key under `c` in `vyrn.json`.
    pub library: String,
    /// The import's name.
    pub import: String,
    /// The module that declares it; empty for the root.
    pub module: String,
    /// Where it is declared.
    pub line: usize,
    /// The lines before the call, the call, and those after it.
    pub before: String,
    pub call: String,
    pub after: String,
}

/// The C name of the function at `k` of the rows.
pub fn symbol(k: usize) -> String {
    format!("vyrn_c_{k}")
}

impl Row {
    fn of(f: &Function, c: &Foreign) -> Row {
        let mut w = Writer::default();
        for (p, form) in f.params.iter().zip(&c.args) {
            w.arg(&p.ty, form);
        }
        let call = format!("{}({})", c.symbol, w.args.join(", "));
        let mut after = String::new();
        let value = match &c.ret {
            Form::Nothing => {
                let _ = writeln!(
                    after,
                    "_Static_assert(__builtin_types_compatible_p(__typeof__({call}), void), \
                     \"{} returns a value, and its declaration none\");",
                    c.symbol
                );
                call
            }
            Form::Text => {
                let _ = writeln!(
                    after,
                    "_Static_assert(VYRN_IS_TEXT({call}), \"{} returns no text\");",
                    c.symbol
                );
                format!("const void* r = {call}")
            }
            Form::Pointer(t) => format!("const {t}* r = {call}"),
            _ => format!("{} r = {call}", ctype(&f.ret)),
        };
        let result = match (&c.ret, &f.ret) {
            (Form::Nothing, _) => String::new(),
            // The text may lie in the copy of a String argument.
            (Form::Text, _) if c.args.contains(&Form::Text) => {
                "s[0] = (uint64_t)(uintptr_t)vyrn_keep(r);\n".into()
            }
            (Form::Text | Form::Pointer(_), _) => "s[0] = (uint64_t)(uintptr_t)r;\n".into(),
            (_, Type::Float) => "s[0] = vyrn_bits64(r);\n".into(),
            (_, Type::Float32) => "s[0] = vyrn_bits32(r);\n".into(),
            _ => "s[0] = (uint64_t)r;\n".into(),
        };
        Row {
            library: c.library.clone(),
            import: f.name.to_string(),
            module: f.module.as_ref().map(|m| m.to_string()).unwrap_or_default(),
            line: f.line,
            before: w.before,
            call: value,
            after: after + &w.after + &result,
        }
    }

    /// The function as [`symbol`] `k`, its call at its line of `file`.
    pub fn text(&self, k: usize, file: &str) -> String {
        format!(
            "VYRN_EXPORT const char* {}(unsigned char* m, uint64_t* s) {{\n(void)m;\n(void)s;\n{}#line {} {:?}\n{};\n{}return 0;\n}}\n",
            symbol(k),
            self.before,
            self.line,
            file,
            self.call,
            self.after
        )
    }
}

/// A function's C as its arguments are read.
#[derive(Default)]
struct Writer {
    slot: usize,
    before: String,
    args: Vec<String>,
    after: String,
}

impl Writer {
    fn arg(&mut self, ty: &Type, form: &Form) {
        let (i, s) = (self.args.len(), self.slot);
        self.slot += slots(form);
        let elem = ty.array_of().map(ctype).unwrap_or("void");
        // `long` or `long long`: the declaration does not say.
        let elem = match elem {
            "int64_t" | "uint64_t" => "void",
            e => e,
        };
        let at = format!("(m + (uint32_t)s[{s}])");
        let mut line = |text: String| {
            self.before.push_str(&text);
            self.before.push('\n');
        };
        let arg = match form {
            Form::Nothing => String::new(),
            Form::Value => {
                line(match ty {
                    Type::Float => format!("double p{i} = vyrn_double(s[{s}]);"),
                    Type::Float32 => format!("float p{i} = vyrn_float(s[{s}]);"),
                    Type::Bool => format!("_Bool p{i} = s[{s}] != 0;"),
                    _ => format!("{0} p{i} = ({0})s[{s}];", ctype(ty)),
                });
                format!("p{i}")
            }
            Form::Text => {
                line(format!("char b{i}[256];"));
                line(format!(
                    "const char* p{i} __attribute__((cleanup(vyrn_drop_text))) ="
                ));
                line(format!("    vyrn_text({at}, s[{}], b{i});", s + 1));
                line(format!("if (!p{i}) return VYRN_MEMORY;"));
                format!("p{i}")
            }
            Form::MaybeText => {
                line(format!(
                    "const char* p{i} = s[{}] ? (const char*){at} : 0;",
                    s + 1
                ));
                format!("p{i}")
            }
            Form::Elements { writes } => {
                let c = if *writes { "" } else { "const " };
                line(format!("if (s[{}] > 0x7fffffff) return VYRN_LONG;", s + 1));
                line(format!("{c}{elem}* p{i} = ({c}{elem}*){at};"));
                line(format!(
                    "unsigned _BitInt(31) n{i} = (unsigned _BitInt(31))s[{}];",
                    s + 1
                ));
                format!("p{i}, n{i}")
            }
            Form::Out => {
                line(format!("{elem}* p{i} = ({elem}*){at};"));
                format!("p{i}")
            }
            Form::Pointer(t) => {
                line(format!("{t}* p{i} = ({t}*)(uintptr_t)s[{s}];"));
                format!("p{i}")
            }
            Form::PointerOut(t) => {
                line(format!("uint64_t* a{i} = (uint64_t*){at};"));
                line(format!("{t}* p{i} = ({t}*)(uintptr_t)*a{i};"));
                let _ = writeln!(self.after, "*a{i} = (uint64_t)(uintptr_t)p{i};");
                format!("&p{i}")
            }
        };
        self.args.push(arg);
    }
}

/// How many slots an argument takes: `direct::extern_abi_sig` in values.
fn slots(form: &Form) -> usize {
    match form {
        Form::Nothing => 0,
        Form::Value | Form::Pointer(_) => 1,
        _ => 2,
    }
}

/// The C type of a scalar.
fn ctype(ty: &Type) -> &'static str {
    match ty {
        Type::Int => "int64_t",
        Type::IntN { bits, signed } => match (bits, signed) {
            (8, true) => "int8_t",
            (8, false) => "uint8_t",
            (16, true) => "int16_t",
            (16, false) => "uint16_t",
            (32, true) => "int32_t",
            (32, false) => "uint32_t",
            (_, true) => "int64_t",
            (_, false) => "uint64_t",
        },
        Type::Float => "double",
        Type::Float32 => "float",
        Type::Bool => "_Bool",
        t => unreachable!("`foreign::expand` lets no {t} cross"),
    }
}

/// The part of [`SECTION`] that says what the import of `f` calls.
pub fn row(f: &Function, c: &Foreign) -> Vec<u8> {
    let r = Row::of(f, c);
    let line = r.line.to_string();
    let mut out = String::new();
    for part in [
        &r.library, &r.import, &r.module, &line, &r.before, &r.call, &r.after,
    ] {
        let _ = write!(out, "{}:{part}", part.len());
    }
    out.into_bytes()
}

/// The rows of a [`SECTION`] payload; `None` when it is none.
pub fn rows(payload: &str) -> Option<Vec<Row>> {
    let (mut parts, mut rest) = (Vec::new(), payload);
    while !rest.is_empty() {
        let (n, tail) = rest.split_once(':')?;
        let n: usize = n.parse().ok()?;
        parts.push(tail.get(..n)?);
        rest = tail.get(n..)?;
    }
    (parts.chunks(7))
        .map(|p| {
            let [library, import, module, line, before, call, after] = *p else {
                return None;
            };
            Some(Row {
                library: library.into(),
                import: import.into(),
                module: module.into(),
                line: line.parse().ok()?,
                before: before.into(),
                call: call.into(),
                after: after.into(),
            })
        })
        .collect()
}
