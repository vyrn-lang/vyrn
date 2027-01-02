//! What a type's written name means where the compiler supplies the type. The
//! grammar reads every type name by one rule, so this table alone holds the names, and a
//! wrong number of arguments is refused as it is for a declared type.

use crate::ast::{Arg, Head, Intrinsic, Kind, Literal, Type};
use crate::rules::{rule, Rule};
use crate::types::numeric_conv_target;

/// How a name and its arguments make a type.
enum Form {
    /// A type without arguments.
    Is(fn() -> Type),
    /// The constructor among these that takes as many arguments as are written.
    Of(&'static [Intrinsic]),
    /// A transformer of one type.
    One(fn(Box<Type>) -> Type),
    /// A transformer of two types.
    Two(fn(Box<Type>, Box<Type>) -> Type),
    /// A transformer of a record and at least one of its fields.
    Fields(fn(Box<Type>, Vec<String>) -> Type),
}

use Form::{Fields, Is, Of, One, Two};

/// Each name but a number type's ([`numeric_conv_target`]), a sum's ([`crate::sums`]), and
/// `Int` and `UInt`, which a module may declare.
const FORMS: &[(&str, Form)] = &[
    ("Bool", Is(|| Type::Bool)),
    ("String", Is(Type::string)),
    ("Unit", Is(|| Type::Unit)),
    ("Prop", Is(|| Type::PROP)),
    ("Array", Of(&[Intrinsic::Array, Intrinsic::ArrayN])),
    ("BoundedArray", Of(&[Intrinsic::BoundedArray])),
    ("Map", Of(&[Intrinsic::Map])),
    ("Stream", Of(&[Intrinsic::Stream])),
    ("Task", Of(&[Intrinsic::Task])),
    ("Simd", Of(&[Intrinsic::Simd])),
    ("SimdMask", Of(&[Intrinsic::SimdMask])),
    ("Omit", Fields(Type::Omit)),
    ("Pick", Fields(Type::Pick)),
    ("Merge", Two(Type::Merge)),
    ("Partial", One(Type::Partial)),
    // Records are immutable, so `Readonly<T>` is `T`.
    ("Readonly", One(|t| *t)),
];

/// The number types' names, which [`numeric_conv_target`] reads.
const NUMBERS: [&str; 10] = [
    "Int64", "Int32", "Int16", "Int8", "UInt64", "UInt32", "UInt16", "UInt8", "Float64", "Float32",
];

/// Every name that means a type the compiler supplies, in any module.
pub fn names() -> impl Iterator<Item = &'static str> {
    (NUMBERS.into_iter())
        .chain(FORMS.iter().map(|(n, _)| *n))
        .chain(crate::sums::all().iter().map(|s| s.name))
}

fn form(name: &str) -> Option<&'static Form> {
    FORMS.iter().find(|(n, _)| *n == name).map(|(_, f)| f)
}

/// Whether `name` means a type the compiler supplies, in any module.
pub fn is_built_in(name: &str) -> bool {
    form(name).is_some()
        || numeric_conv_target(name).is_some()
        || crate::sums::named(name).is_some()
}

/// Whether `a` stands where a type does: a constant there is the literal type of its value.
fn is_type(a: &Arg) -> bool {
    match a {
        Arg::Type(_) | Arg::Bool(_) => true,
        Arg::Const(n) => n.constant().is_some(),
        _ => false,
    }
}

fn is_name(a: &Arg) -> bool {
    matches!(a, Arg::Type(Type::Named(_) | Type::Param(_)))
}

fn take(a: &mut Arg) -> Arg {
    std::mem::replace(a, Arg::Bool(false))
}

/// The type an argument [`is_type`] holds of stands for.
fn take_type(a: &mut Arg) -> Type {
    match take(a) {
        Arg::Type(t) => t,
        Arg::Bool(b) => Type::Literal(Box::new(Literal::Bool(b))),
        Arg::Const(n) => {
            let n = n.constant().expect("a literal's constant");
            Type::Literal(Box::new(Literal::Int(n)))
        }
        a => unreachable!("`{a}` stands for no type"),
    }
}

/// The type `name<args>` means, made of the arguments themselves. `None`, with `args` as
/// they were, where the compiler supplies no type of that name or it takes other arguments
/// ([`misapplied`] says which).
pub fn written(name: &str, args: &mut [Arg]) -> Option<Type> {
    if args.is_empty() {
        if let Some(t) = numeric_conv_target(name) {
            return Some(t);
        }
    }
    let Some(form) = form(name) else {
        let sum = crate::sums::named(name)?;
        return (sum.params.len() == args.len() && args.iter().all(is_type))
            .then(|| sum.of(args.iter_mut().map(take_type)));
    };
    match (form, args) {
        (Is(t), []) => Some(t()),
        (One(t), [a]) if is_type(a) => Some(t(Box::new(take_type(a)))),
        (Two(t), [a, b]) if is_type(a) && is_type(b) => {
            Some(t(Box::new(take_type(a)), Box::new(take_type(b))))
        }
        (Fields(t), [a, keys @ ..])
            if !keys.is_empty() && is_type(a) && keys.iter().all(is_name) =>
        {
            let keys = keys.iter().map(Arg::to_string).collect();
            Some(t(Box::new(take_type(a)), keys))
        }
        (Of(ks), args) => {
            let k = ks.iter().find(|k| k.params().len() == args.len())?;
            let of_type = |i: usize| k.params()[i].kind == Kind::Type;
            if !(args.iter().enumerate()).all(|(i, a)| !of_type(i) || is_type(a)) {
                return None;
            }
            let args = (args.iter_mut().enumerate()).map(|(i, a)| match of_type(i) {
                true => Arg::Type(take_type(a)),
                false => take(a),
            });
            Some(Type::App(Head::Intrinsic(*k), args.collect()))
        }
        _ => None,
    }
}

/// Why [`written`] gave no type for a name the compiler supplies, or `None` for another
/// name.
pub(crate) fn misapplied(name: &str, args: &[Arg]) -> Option<Rule> {
    if !is_built_in(name) {
        return None;
    }
    let counts: Vec<usize> = match form(name) {
        Some(Is(_)) => vec![0],
        Some(One(_)) => vec![1],
        Some(Two(_)) => vec![2],
        Some(Fields(_)) => vec![2],
        Some(Of(ks)) => ks.iter().map(|k| k.params().len()).collect(),
        None => vec![crate::sums::named(name).map_or(0, |s| s.params.len())],
    };
    let open = matches!(form(name), Some(Fields(_)));
    let got = args.len();
    if args.is_empty() {
        return Some(rule!(GenericNeedsArgs, n = name));
    }
    if !counts.contains(&got) && !(open && got > 2) {
        let counts: Vec<String> = counts.iter().map(usize::to_string).collect();
        let want = format!(
            "{}{}",
            if open { "at least " } else { "" },
            counts.join(" or ")
        );
        return Some(rule!(TypeArity, name, want, got));
    }
    // The count is right, so an argument is of another kind: a key that is no name, or a
    // constant that names a parameter where a type stands.
    let i = match open {
        true if is_type(&args[0]) => 1 + args[1..].iter().position(|a| !is_name(a))?,
        _ => args.iter().position(|a| !is_type(a))?,
    };
    let (got, want) = match open && i > 0 {
        true => (format!("`{}`", args[i]), "a field's name".to_string()),
        false => ("a constant".to_string(), Kind::Type.to_string()),
    };
    Some(rule!(KindMismatch, name, i = i + 1, got, want))
}

/// Why the type `name<args>`, which no declaration answers, is refused.
pub fn refused(name: &str, args: &[Arg]) -> Rule {
    misapplied(name, args).unwrap_or_else(|| crate::sums::unknown_type(name))
}
