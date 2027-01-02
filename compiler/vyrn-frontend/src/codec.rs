//! The JSON codec: what `toJson` and `fromJson` share at compile
//! time.
//!
//! 1. Codability: which types may cross the wire ([`encodable`],
//!    [`decodable`]), with the offender named, and the [`Wire`] form a type
//!    crosses as.
//! 2. The canonical escape ([`escape_into`]), the one table every encoder
//!    writes.
//!
//! Decode ignores unknown fields, reads an absent field or `null` as `None`,
//! parses integers exactly, and runs every `where` clause; failures
//! accumulate as `Issue`s instead of trapping.

use std::collections::HashMap;

use crate::ast::*;
use crate::consteval::{self, ConstVal};
use crate::rules::{rule, Rule};
use crate::types::{only_value, Decls};

/// Escapes a string into a JSON string body, without the quotes: `\" \\ \n
/// \t \r`, `\u00XX` for other control characters, everything else verbatim.
/// Every backend produces these exact bytes.
pub fn escape_into(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

/// What a type is on the JSON wire, once names, generic applications and record
/// transformers are resolved away.
///
/// The checker's gate ([`codable`]), the schema emitter
/// (`types::type_schema`) and the `TypeArg` builder read this one
/// answer. A record transformer is the record it computes
/// and an applied generic its substituted base, so both cross the wire.
///
/// A [`Type::Named`] is presented by each caller before it gets here, and they
/// differ: [`codable`] keeps a `seen` list to end a cycle, `type_schema` emits
/// a `$ref`, and the `TypeArg` builder gives a `where` type its own node over
/// its base.
#[derive(Debug, Clone, PartialEq)]
pub enum Wire {
    /// `Int64`: a JSON number in integer syntax.
    Int,
    /// A sized integer; its width is part of the wire contract.
    IntN {
        bits: u8,
        signed: bool,
    },
    Float,
    Float32,
    Bool,
    Str,
    /// `Option<T>`: the payload, or absent or `null`. Carries `T`.
    Option(Type),
    Array(Type),
    /// `Array<T, N>`: a JSON array of `N` elements. Another length is an Issue.
    FixedArray(Type, usize),
    /// `Map<K, V>`: a JSON object keyed by the texts of the keys, `{"7": 1}` for an
    /// integer. The decoder accepts only the text `toString` writes. Carries `K`
    /// and `V`.
    Map(Type, Type),
    Record(Vec<Field>),
    /// `Result<T, E>`: `{"Ok":..}` or `{"Err":..}`. Carries `T` and `E`.
    Result(Type, Type),
    /// A union of records, its members in the order written, and the field
    /// whose value names the member ([`crate::types::tag_field`]). With one, a
    /// value is its record; else it is `{"Circle":{..}}`, and `"Circle"` for a
    /// record with no field.
    Cases(Vec<Type>, Option<String>),
    /// A type with an `impl JsonForm`: what the impl's type `Form` is. Carries that type.
    Form(Type),
}

/// Returns the wire form of `ty`, or `Err` with the resolved type that has
/// none. `decode` picks the direction: a `lazy` field is encode-only.
pub fn wire(ty: &Type, types: &dyn Decls, decode: bool) -> Result<Wire, Type> {
    // `Validation<T>` has no wire form. It is refused by name, before
    // resolution, so the diagnostic says `Validation`.
    if is_validation(ty) {
        return Err(ty.clone());
    }
    // Which type an `any P` holds is for its members alone, and text that names
    // one could name any.
    if crate::any::of(ty).is_some() {
        return Err(ty.clone());
    }
    // A `lazy T` field encodes as `T`: the read forces the thunk. It does not
    // decode: decoded data has no computation to defer.
    if let Type::Lazy(inner) = ty {
        return if decode {
            Err(ty.clone())
        } else {
            wire(inner, types, decode)
        };
    }
    if let Some((_, form)) = crate::types::form_of(ty, types) {
        // An absent field and a value whose form is absent would read alike.
        return match crate::types::option_payload(&crate::types::resolve(&form, types)) {
            Some(_) => Err(ty.clone()),
            None => Ok(Wire::Form(form)),
        };
    }
    structure(ty, types, decode)
}

/// [`wire`] of what `ty` is built of, whatever JSON an `impl JsonForm` states for it.
pub fn structure(ty: &Type, types: &dyn Decls, decode: bool) -> Result<Wire, Type> {
    // A nested `Option` has no wire form: a double `null` has two readings. An
    // `Option` of a `Result` or a union does: neither is ever `null`.
    if let Some(inner) = crate::types::option_payload(ty) {
        if crate::types::option_payload(&crate::types::resolve(inner, types)).is_some() {
            return Err(ty.clone());
        }
    }
    let r = crate::types::resolve(ty, types);
    // A pointer means nothing outside the process, and one read from text would
    // be an address the program made.
    if crate::foreign::is_pointer(&r) {
        return Err(ty.clone());
    }
    // `resolve` answers `Enum` for both built-in sums, which keep their own wire
    // forms: an `Option` is `null` or the value, and a `Result` names its case.
    if let Some(inner) = crate::types::option_payload(&r) {
        return Ok(Wire::Option(inner.clone()));
    }
    if let Some((t, e)) = crate::types::result_payloads(&r) {
        return Ok(Wire::Result(t.clone(), e.clone()));
    }
    if let Some(ms) = crate::types::written_cases(ty, types) {
        // A member is written by its fields.
        if ms.iter().any(|m| crate::types::form_of(m, types).is_some()) {
            return Err(ty.clone());
        }
        let tag = crate::types::tag_field(&ms, types);
        // Two members of one written name, from two modules, would share a tag.
        let name = |m: &Type| crate::types::written_name(m, types).map(str::to_string);
        let mut names: Vec<_> = ms.iter().map(name).collect();
        names.sort_unstable();
        if tag.is_none() && names.windows(2).any(|w| w[0] == w[1]) {
            return Err(ty.clone());
        }
        return Ok(Wire::Cases(ms, tag));
    }
    match r {
        Type::Int => Ok(Wire::Int),
        Type::IntN { bits, signed } => Ok(Wire::IntN { bits, signed }),
        Type::Float => Ok(Wire::Float),
        Type::Float32 => Ok(Wire::Float32),
        Type::Bool => Ok(Wire::Bool),
        ref t if t.is_string() => Ok(Wire::Str),
        t if t.array_of().is_some() => Ok(Wire::Array(t.into_array().expect("an array"))),
        // A map is a JSON object, so a key is a text or a value with one text: a
        // record has none.
        ref map_ty if let Some((key, val)) = map_ty.map_of() => match wire(key, types, decode) {
            Ok(Wire::Str | Wire::Bool | Wire::Int | Wire::IntN { .. }) => {
                Ok(Wire::Map(key.clone(), val.clone()))
            }
            _ => Err(r),
        },
        Type::Record(fields) if !crate::ast::positional(&fields) => Ok(Wire::Record(fields)),
        // Everything else has no wire form: a tuple, the vectors, `Ref`, `Task`, `Stream`,
        // `BoundedArray`, `Template`, `Fn`, `Param`, `Unit`, `Never`,
        // `Err`, and an unresolved name.
        other => match other.as_inline() {
            Some((Intrinsic::ArrayN, inner, n)) => Ok(Wire::FixedArray(inner.clone(), n)),
            _ => Err(other),
        },
    }
}

/// The JSON text of the constant `e` of type `ty`, which `fromJson` reads as
/// `e`'s value. `None`
/// where `e` is no constant: a scalar [`consteval::eval`] folds, or a
/// literal, an option, a variant or a record of constants.
pub fn constant(e: &Expr, ty: &Type, types: &dyn Decls) -> Option<String> {
    let list = |xs: &mut dyn Iterator<Item = Option<String>>| -> Option<String> {
        Some(xs.collect::<Option<Vec<_>>>()?.join(","))
    };
    let object = |key: &str, value: String| format!("{{{}:{value}}}", quoted(key));
    let folded = || consteval::eval(e, &HashMap::new());
    match wire(ty, types, true).ok()? {
        Wire::IntN { signed: false, .. } => match folded()? {
            ConstVal::Int(n) => Some((n as u64).to_string()),
            _ => None,
        },
        Wire::Int | Wire::IntN { .. } | Wire::Float | Wire::Float32 | Wire::Bool | Wire::Str => {
            scalar(&folded()?)
        }
        Wire::Option(inner) => {
            let sum = crate::sums::option();
            match built(e)? {
                (n, []) if n == sum.failure() => Some("null".to_string()),
                (n, [x]) if n == sum.success() => constant(x, &inner, types),
                _ => None,
            }
        }
        Wire::Array(inner) | Wire::FixedArray(inner, _) => match e {
            Expr::ArrayLit { elems, .. } => {
                let mut xs = elems.iter().map(|x| constant(x, &inner, types));
                Some(format!("[{}]", list(&mut xs)?))
            }
            _ => None,
        },
        Wire::Map(_, value) => match e {
            Expr::MapLit { entries, .. } => {
                let mut xs = entries.iter().map(|(k, v)| {
                    let k = match consteval::eval(k, &HashMap::new())? {
                        ConstVal::Str(s) => s,
                        k => k.to_string(),
                    };
                    Some(format!("{}:{}", quoted(&k), constant(v, &value, types)?))
                });
                Some(format!("{{{}}}", list(&mut xs)?))
            }
            _ => None,
        },
        Wire::Record(fields) => record(e, &fields, types),
        Wire::Result(ok, err) => {
            let sum = crate::sums::result();
            let (name, x, ty) = match built(e)? {
                (n, [x]) if n == sum.success() => (n, x, ok),
                (n, [x]) if n == sum.failure() => (n, x, err),
                _ => return None,
            };
            Some(object(name, constant(x, &ty, types)?))
        }
        Wire::Form(_) => None,
        Wire::Cases(ms, tag) => {
            let name = match e {
                Expr::StructLit { name, .. } => name,
                _ => built(e)?.0,
            };
            let m = (ms.iter()).find(|m| crate::types::decl_name(m) == Some(name))?;
            let written = crate::types::written_name(m, types)?;
            let fields = crate::types::record_fields(m, types)?;
            let text = record(e, &fields, types)?;
            Some(match (fields.is_empty(), tag) {
                (true, _) => quoted(written),
                (false, Some(_)) => text,
                (false, None) => object(written, text),
            })
        }
    }
}

/// [`constant`] of a record of `fields`: a literal by names, or a member of a
/// union by position. A field whose type has one value takes it.
fn record(e: &Expr, fields: &[Field], types: &dyn Decls) -> Option<String> {
    let named: Vec<(&str, &Expr)> = match e {
        Expr::StructLit { fields, .. } => fields.iter().map(|(n, x)| (n.as_str(), x)).collect(),
        _ => {
            let stored = (fields.iter()).filter(|f| only_value(&f.ty, types).is_none());
            let args = built(e)?.1;
            (stored.map(|f| f.name.as_str()).zip(args)).collect()
        }
    };
    let mut out = Vec::new();
    for f in fields {
        let text = match named.iter().find(|(n, _)| *n == f.name) {
            Some((_, x)) => constant(x, &f.ty, types)?,
            None => match only_value(&f.ty, types) {
                Some(Literal::Str(s)) => quoted(&s),
                Some(Literal::Int(n)) => n.to_string(),
                Some(Literal::Bool(b)) => b.to_string(),
                None => continue,
            },
        };
        out.push(format!("{}:{text}", quoted(&f.name)));
    }
    Some(format!("{{{}}}", out.join(",")))
}

/// The JSON text of a scalar constant; `None` for a float no JSON number
/// spells.
pub fn scalar(c: &ConstVal) -> Option<String> {
    match c {
        ConstVal::Str(s) => Some(quoted(s)),
        ConstVal::Float(f) if !f.is_finite() => None,
        c => Some(c.to_string()),
    }
}

/// `s` as a JSON string.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    escape_into(s, &mut out);
    out.push('"');
    out
}

/// The name `e` builds a sum's value by, and its payload.
fn built(e: &Expr) -> Option<(&str, &[Expr])> {
    match e {
        Expr::Var { name, .. } => Some((name, &[])),
        Expr::Call { name, args, .. } => Some((name, args)),
        _ => None,
    }
}

/// Returns whether `ty` resolves through a head that can be cyclic, so a walk
/// over [`Wire`] must guard before re-entering it.
fn resolving_head(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Named(_)
            | Type::App(Head::Decl(_), _)
            | Type::Omit(..)
            | Type::Pick(..)
            | Type::Merge(..)
            | Type::Partial(_)
    )
}

/// Checks that `toJson` may encode `ty`, or names the first non-codable type.
/// A fixed `Array<T, N>` encodes as an ordinary array.
pub fn encodable(ty: &Type, types: &dyn Decls) -> Result<(), String> {
    codable(ty, types, Walk::Encode, &mut Vec::new())
}

/// Checks that `ty` may be a `fromJson` target, or names the first
/// non-codable type.
pub fn decodable(ty: &Type, types: &dyn Decls) -> Result<(), String> {
    codable(ty, types, Walk::Decode, &mut Vec::new())
}

/// Why the type `off` has no JSON, where more is to say than that.
pub enum Shut {
    /// Its field is private to its module.
    Private { off: String, field: String },
    /// It is a union, and its member states a form.
    FormedCase { off: String, member: String },
}

impl Shut {
    /// What `toJson` or `fromJson`, which `shown` names, says. `does` is what the call does
    /// with a type.
    pub fn rule(self, shown: &str, does: &str) -> Rule {
        match self {
            Shut::Private { off, field } => rule!(JsonPrivateField, shown, does, off, field),
            Shut::FormedCase { off, member } => rule!(JsonFormInUnion, shown, does, off, member),
        }
    }

    /// The same as a clause of a generator's sentence.
    pub fn clause(&self) -> String {
        match self {
            Shut::Private { off, field } => format!(
                "the field `{field}` of `{off}` is private to its module, so `export` it or \
                 write `impl JsonForm for {off}`"
            ),
            Shut::FormedCase { off, member } => {
                format!("the case `{member}` of `{off}` has an `impl JsonForm`")
            }
        }
    }
}

/// The first [`Shut`] type in `ty`.
pub fn shut(ty: &Type, types: &dyn Decls) -> Option<Shut> {
    let (mut work, mut seen) = (vec![ty.clone()], Vec::new());
    while let Some(t) = work.pop() {
        let mut named = Vec::new();
        crate::types::walk_type(&t, &mut |t| {
            if matches!(t, Type::Named(_) | Type::App(Head::Decl(_), _)) && !seen.contains(t) {
                named.push(t.clone());
            }
        });
        for t in named {
            let Some(d) = crate::types::decl_name(&t).and_then(|n| types.decl(n)) else {
                continue;
            };
            let off = d.written().to_string();
            if let Some(d) = crate::types::hides(&t, types) {
                return Some(Shut::Private {
                    off: d.written().to_string(),
                    field: d.first_private_field()?.to_string(),
                });
            }
            let cases = crate::types::written_cases(&t, types).unwrap_or_default();
            let formed = |m: &&Type| crate::types::form_of(m, types).is_some();
            if let Some(m) = cases.iter().find(formed) {
                let member = crate::types::written_name(m, types)?.to_string();
                return Some(Shut::FormedCase { off, member });
            }
            work.push(match crate::types::form_of(&t, types) {
                Some((_, form)) => form,
                None => d.base.clone(),
            });
            seen.push(t);
        }
    }
    None
}

/// Checks that `anyValue` can make a `ty`, or names the first type it cannot make: what
/// [`decodable`] admits, and a tuple.
pub fn makeable(ty: &Type, types: &dyn Decls) -> Result<(), String> {
    codable(ty, types, Walk::Make, &mut Vec::new())
}

/// What [`codable`] asks of a type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    Encode,
    Decode,
    Make,
}

/// The gate, as a walk over [`Wire`]: it asks only whether every leaf has a
/// wire form. The diagnostic stays here: a refusal names the user's spelling,
/// so a named type re-badges a structural refusal, and a `Result`'s payload names
/// its case.
fn codable(ty: &Type, types: &dyn Decls, walk: Walk, seen: &mut Vec<String>) -> Result<(), String> {
    let display = type_display(ty);
    if is_validation(ty) {
        return Err("Validation".to_string());
    }
    // A decoder builds the record and an encoder reads each field, for the module that asks.
    if walk != Walk::Make && crate::types::hides(ty, types).is_some() {
        return Err(display);
    }
    // A type that resolves through a name can be self-referential
    // (`type Node = { kids: Array<Node> }`), so the walk guards on the spelling
    // it re-enters. `Named` also re-badges the refusal. `String` names no
    // declaration a program holds and is the wire's string.
    if let (Type::Named(n), false) = (ty, ty.is_string()) {
        if seen.iter().any(|s| s == n) {
            return Ok(()); // break the cycle
        }
        if types.decl(n).is_none() {
            return Err(n.to_string());
        }
        seen.push(n.to_string());
        let r = codable_wire(ty, &display, types, walk, seen);
        seen.pop();
        // Keep the variant or the member that a sum's refusal names; re-badge any
        // other refusal with the user's name.
        return r.map_err(|e| match crate::types::is_union(ty, types) {
            true => e,
            false => n.to_string(),
        });
    }
    if resolving_head(ty) {
        let key = ty.to_string();
        if seen.iter().any(|s| s == &key) {
            return Ok(());
        }
        seen.push(key);
        let r = codable_wire(ty, &display, types, walk, seen);
        seen.pop();
        return r.map_err(|_| display);
    }
    codable_wire(ty, &display, types, walk, seen)
}

/// `codable` after the cycle guard: asks [`wire`] what the type is and
/// recurses on what it carries. `display` is the user's spelling of `ty`,
/// lost after resolution.
fn codable_wire(
    ty: &Type,
    display: &str,
    types: &dyn Decls,
    walk: Walk,
    seen: &mut Vec<String>,
) -> Result<(), String> {
    // A tuple has no wire form, and its parts are values.
    if walk == Walk::Make {
        if let Type::Record(fields) = crate::types::resolve(ty, types) {
            if crate::ast::positional(&fields) {
                return (fields.iter()).try_for_each(|f| codable(&f.ty, types, walk, seen));
            }
        }
    }
    let of = match walk {
        Walk::Make => structure,
        _ => wire,
    };
    match of(ty, types, walk != Walk::Encode) {
        Err(_) => Err(display.to_string()),
        Ok(
            Wire::Int | Wire::IntN { .. } | Wire::Float | Wire::Float32 | Wire::Bool | Wire::Str,
        ) => Ok(()),
        Ok(
            Wire::Option(inner)
            | Wire::Array(inner)
            | Wire::FixedArray(inner, _)
            | Wire::Map(_, inner)
            | Wire::Form(inner),
        ) => codable(&inner, types, walk, seen),
        Ok(Wire::Record(fields)) => {
            for f in &fields {
                codable(&f.ty, types, walk, seen)?;
            }
            Ok(())
        }
        // The refusal names the case (`Task<Int64> (payload of variant `Ok`)`).
        Ok(Wire::Result(ok, err)) => {
            let sum = crate::sums::result();
            for (case, p) in [(sum.success(), ok), (sum.failure(), err)] {
                codable(&p, types, walk, seen).map_err(|_| payload_offender(&p, case))?;
            }
            Ok(())
        }
        Ok(Wire::Cases(ms, _)) => {
            for m in &ms {
                codable(m, types, walk, seen)?;
            }
            Ok(())
        }
    }
}

/// Returns whether `ty` is spelled `Validation` or `Validation<..>`.
fn is_validation(ty: &Type) -> bool {
    match ty {
        Type::Named(n) => n == "Validation",
        Type::App(Head::Decl(n), _) => n == "Validation",
        _ => false,
    }
}

/// Returns the refusal for a non-codable payload of a `Result`:
/// `<type> (payload of variant `Name`)`.
fn payload_offender(p: &Type, variant: &str) -> String {
    format!("{} (payload of variant `{}`)", type_display(p), variant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// One inhabitant of every variant of [`Type`], kept complete by
    /// [`Type::VARIANTS`] and [`Type::variant_name`].
    fn seed_per_variant() -> Vec<Type> {
        let b = |t: Type| Box::new(t);
        vec![
            Type::Int,
            Type::IntN {
                bits: 8,
                signed: false,
            },
            Type::Float,
            Type::Float32,
            Type::simd(Type::Float32, 4),
            Type::simd(crate::types::INT32, 4),
            Type::simd(Type::Float, 2),
            Type::simd(Type::Bool, 4),
            Type::simd(Type::Bool, 2),
            Type::Bool,
            Type::string(),
            Type::Unit,
            Type::Named("R".into()),
            Type::Literal(Box::new(crate::ast::Literal::Int(404))),
            Type::Union(vec![Type::Named("R".into())]),
            Type::Record(vec![Field {
                name: "a".into(),
                ty: Type::Int,
                placed: false,
            }]),
            Type::Omit(b(Type::Named("R".into())), vec!["b".into()]),
            Type::Pick(b(Type::Named("R".into())), vec!["a".into()]),
            Type::Merge(b(Type::Named("R".into())), b(Type::Named("R".into()))),
            Type::Partial(b(Type::Named("R".into()))),
            Type::Enum(vec![EnumVariant {
                name: "A".into(),
                payload: vec![Type::Int],
            }]),
            Type::Param("T".into()),
            Type::app("Box", [Type::Int]),
            Type::array(Type::Int),
            Type::inline(Intrinsic::ArrayN, Type::Int, 4),
            Type::inline(Intrinsic::BoundedArray, Type::Int, 4),
            Type::map(Type::string(), Type::Int),
            Type::stream(Type::Int),
            Type::task(Type::Int),
            Type::Fn(vec![Type::Int], b(Type::Unit)),
            Type::Lazy(b(Type::Int)),
            Type::Never,
            Type::Err,
            Type::Order(Box::new(
                crate::order::Order::asc(Type::Int, &[], &HashMap::<String, TypeDecl>::new())
                    .expect("an integer orders by its value"),
            )),
            Type::Elem(b(Type::Param("O".into()))),
        ]
    }

    fn seed_types() -> HashMap<String, TypeDecl> {
        let d = |name: &str, base: Type, params: Vec<String>| TypeDecl {
            proved: false,
            type_bounds: Default::default(),
            written: None,
            sum: None,
            limit: None,
            released: false,
            form: None,
            library: None,
            name: name.to_string(),
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            type_params: params.into_iter().map(TypeParam::ty).collect(),
            base,
            predicate: None,
            members: Vec::new(),
            annotations: Vec::new(),
            member_docs: Vec::new(),
            private_fields: Default::default(),
            measure: None,
            line: 0,
        };
        let mut m = HashMap::new();
        m.insert(
            "R".to_string(),
            d(
                "R",
                Type::Record(vec![
                    Field {
                        name: "a".into(),
                        ty: Type::Int,
                        placed: false,
                    },
                    Field {
                        name: "b".into(),
                        ty: Type::string(),
                        placed: false,
                    },
                ]),
                vec![],
            ),
        );
        m.insert(
            "Box".to_string(),
            d(
                "Box",
                Type::Record(vec![Field {
                    name: "value".into(),
                    ty: Type::Param("T".into()),
                    placed: false,
                }]),
                vec!["T".into()],
            ),
        );
        m
    }

    /// Every variant of [`Type`], and a few thousand trees built from them, gets
    /// a wire verdict in both directions without a panic, and the gate never
    /// admits what [`wire`] refuses.
    ///
    /// The cases derive from the type enum: [`Type::variant_name`] is exhaustive,
    /// so a new variant stops this file compiling, and [`Type::VARIANTS`] fails a
    /// variant with no seed.
    #[test]
    fn every_type_variant_has_one_wire_verdict() {
        let types = seed_types();
        let seeds = seed_per_variant();
        let seeded: std::collections::BTreeSet<&str> =
            seeds.iter().map(|t| t.variant_name()).collect();
        for v in Type::VARIANTS {
            assert!(seeded.contains(v), "no wire seed for Type::{v}");
        }
        assert!(
            seeded.iter().all(|s| Type::VARIANTS.contains(s)),
            "a seed names a variant Type::VARIANTS does not list"
        );

        // Every container over every seed, and every ordered pair through the
        // two-argument constructors.
        let mut all = seeds.clone();
        for t in &seeds {
            let b = || Box::new(t.clone());
            all.extend([
                Type::option(t.clone()),
                Type::array(t.clone()),
                Type::inline(Intrinsic::ArrayN, t.clone(), 3),
                Type::Lazy(b()),
                Type::map(Type::string(), t.clone()),
                Type::Record(vec![Field {
                    name: "f".into(),
                    ty: t.clone(),
                    placed: false,
                }]),
                Type::Enum(vec![EnumVariant {
                    name: "V".into(),
                    payload: vec![t.clone()],
                }]),
            ]);
        }
        let pairs: Vec<Type> = all[..12].to_vec();
        for a in &pairs {
            for c in &pairs {
                all.push(Type::result(a.clone(), c.clone()));
                all.push(Type::option(Type::result(a.clone(), c.clone())));
            }
        }
        assert!(all.len() > 500, "coverage shrank to {}", all.len());

        for ty in &all {
            for decode in [false, true] {
                let _ = wire(ty, &types, decode);
                // The gate refuses exactly when the leaf it walks to has no wire form.
                let walk = if decode { Walk::Decode } else { Walk::Encode };
                let gate = codable(ty, &types, walk, &mut Vec::new());
                if gate.is_ok() {
                    assert!(
                        wire(ty, &types, decode).is_ok(),
                        "the gate admits {ty} ({}) but it has no wire form",
                        if decode { "decode" } else { "encode" }
                    );
                }
            }
        }
    }

    /// A record transformer and an applied generic cross the wire as records.
    #[test]
    fn a_resolved_shape_crosses_the_wire() {
        let types = seed_types();
        for ty in [
            Type::app("Box", [Type::Int]),
            Type::Omit(Box::new(Type::Named("R".into())), vec!["b".into()]),
            Type::Pick(Box::new(Type::Named("R".into())), vec!["a".into()]),
            Type::Merge(
                Box::new(Type::Named("R".into())),
                Box::new(Type::Named("R".into())),
            ),
            Type::Partial(Box::new(Type::Named("R".into()))),
        ] {
            assert!(encodable(&ty, &types).is_ok(), "{ty} does not encode");
            assert!(decodable(&ty, &types).is_ok(), "{ty} does not decode");
            assert!(
                matches!(wire(&ty, &types, false), Ok(Wire::Record(_))),
                "{ty} is not a record on the wire"
            );
        }
    }

    /// A nested `Option` is refused through an alias too:
    /// `type MaybeInt = Option<Int64>` must not make `Some(None)` and `None` both
    /// write `null`.
    #[test]
    fn a_nested_option_is_refused_through_an_alias() {
        let mut types = seed_types();
        types.insert(
            "MaybeInt".to_string(),
            TypeDecl {
                proved: false,
                type_bounds: Default::default(),
                written: None,
                sum: None,
                limit: None,
                released: false,
                form: None,
                library: None,
                name: "MaybeInt".to_string(),
                exported: false,
                export_to: Default::default(),
                module: None,
                doc: None,
                type_params: Vec::new(),
                base: Type::option(Type::Int),
                predicate: None,
                members: Vec::new(),
                annotations: Vec::new(),
                member_docs: Vec::new(),
                private_fields: Default::default(),
                measure: None,
                line: 0,
            },
        );
        let aliased = Type::option(Type::Named("MaybeInt".into()));
        let bare = Type::option(Type::option(Type::Int));
        for ty in [&aliased, &bare] {
            assert!(encodable(ty, &types).is_err(), "{ty} encodes");
            assert!(decodable(ty, &types).is_err(), "{ty} decodes");
            assert!(wire(ty, &types, false).is_err(), "{ty} has a wire form");
        }
        // A single `Option` through the alias is fine.
        assert!(encodable(&Type::Named("MaybeInt".into()), &types).is_ok());
    }

    /// A self-referential type terminates through every resolving head, not only
    /// a name: `Partial<L>` of `type L = { next: L }` must not walk forever.
    #[test]
    fn a_cyclic_type_terminates_through_every_resolving_head() {
        let mut types = seed_types();
        types.insert(
            "L".to_string(),
            TypeDecl {
                proved: false,
                type_bounds: Default::default(),
                written: None,
                sum: None,
                limit: None,
                released: false,
                form: None,
                library: None,
                name: "L".to_string(),
                exported: false,
                export_to: Default::default(),
                module: None,
                doc: None,
                type_params: Vec::new(),
                base: Type::Record(vec![Field {
                    name: "next".into(),
                    ty: Type::array(Type::Named("L".into())),
                    placed: false,
                }]),
                predicate: None,
                members: Vec::new(),
                annotations: Vec::new(),
                member_docs: Vec::new(),
                private_fields: Default::default(),
                measure: None,
                line: 0,
            },
        );
        for ty in [
            Type::Named("L".into()),
            Type::Partial(Box::new(Type::Named("L".into()))),
            Type::Pick(Box::new(Type::Named("L".into())), vec!["next".into()]),
        ] {
            assert!(encodable(&ty, &types).is_ok(), "{ty} does not encode");
        }
    }

    /// A `Map<K, V>` of a key with one text is codable exactly when `V` is.
    #[test]
    fn map_codability_follows_the_value_type() {
        let types = HashMap::new();
        let ok = Type::map(Type::string(), Type::Int);
        assert!(encodable(&ok, &types).is_ok());
        assert!(decodable(&ok, &types).is_ok());

        let small = Type::IntN {
            bits: 8,
            signed: false,
        };
        for key in [Type::Int, small, Type::Bool] {
            let ok = Type::map(key, Type::Int);
            assert!(encodable(&ok, &types).is_ok() && decodable(&ok, &types).is_ok());
        }
        let list = Type::map(Type::array(Type::Int), Type::Int);
        assert!(encodable(&list, &types).is_err());

        let nested = Type::map(Type::string(), Type::array(Type::Int));
        assert!(encodable(&nested, &types).is_ok());
        assert!(decodable(&nested, &types).is_ok());

        // A non-codable value type (a stored `fn`) makes the map non-codable, and
        // names the offender.
        let bad = Type::map(
            Type::string(),
            Type::Fn(vec![Type::Int], Box::new(Type::Unit)),
        );
        assert_eq!(encodable(&bad, &types).unwrap_err(), "fn(Int64)");
    }
}

/// Returns the user-facing spelling of a type for a codability refusal.
fn type_display(ty: &Type) -> String {
    if let Some((Intrinsic::ArrayN, inner, n)) = ty.as_inline() {
        return format!("Array<{}, {}>", type_display(inner), n);
    }
    match ty {
        Type::Named(n) => n.to_string(),
        // The two built-in sums, read through their payloads, however the sum was
        // built.
        _ if crate::types::result_payloads(ty).is_some() => crate::sums::result().name.to_string(),
        _ if crate::types::option_payload(ty).is_some() => format!(
            "{}<{}>",
            crate::sums::option().name,
            type_display(crate::types::option_payload(ty).expect("an Option payload"))
        ),
        Type::Unit => "Unit".to_string(),
        other => format!("{other}"),
    }
}
