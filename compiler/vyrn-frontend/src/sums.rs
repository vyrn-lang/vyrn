//! The sums every program names without an import, as `std/option` and
//! `std/result` declare them.
//!
//! Each declares two variants. Tag 0 is the failure and tag 1 the success, the
//! order [`crate::ast::Pattern::Failure`] and [`crate::ast::Pattern::Success`]
//! name. A value of one is a [`Type::Enum`] with the declared variant list, and
//! a variant name is unique across a program, so the names identify the
//! declaration. The compiler reads [`table::SUMS`], which a test writes from
//! the two files, because parsing them would cost every compile.

use crate::ast::{EnumVariant, Expr, Type, TypeDecl};
use crate::rules::{rule, Rule};
use std::sync::OnceLock;

mod table;

/// An ambient sum, as its home declares it.
pub struct Sum {
    /// The import specifier of its home, `std/option` for `Option`.
    pub home: &'static str,
    pub name: &'static str,
    pub params: &'static [&'static str],
    /// Each variant's name and the indices into `params` its payload holds,
    /// failure first. Each parameter fills one payload.
    pub variants: [(&'static str, &'static [usize]); 2],
}

impl Sum {
    /// The name of the tag-1 variant: `Some`, `Ok`.
    pub fn success(&self) -> &'static str {
        self.variants[1].0
    }

    /// The name of the tag-0 variant: `None`, `Err`.
    pub fn failure(&self) -> &'static str {
        self.variants[0].0
    }

    /// The sum at `args`, one per parameter in declared order.
    pub fn of(&self, args: impl IntoIterator<Item = Type>) -> Type {
        let mut slots: [Option<Type>; 2] = [None, None];
        for (slot, a) in slots.iter_mut().zip(args) {
            *slot = Some(a);
        }
        Type::Enum(
            (self.variants.iter())
                .map(|(name, payload)| EnumVariant {
                    name: name.to_string(),
                    payload: (payload.iter())
                        .map(|&p| slots[p].take().expect("each parameter fills one payload"))
                        .collect(),
                })
                .collect(),
        )
    }

    /// The sum where `variant` carries `payload` and every other parameter is
    /// `open`: what a constructor alone says of its type.
    pub fn at(&self, variant: &str, payload: Option<Type>, open: &Type) -> Type {
        let fills = (self.variants.iter())
            .find(|(name, _)| *name == variant)
            .and_then(|(_, p)| p.first().copied());
        let mut payload = payload;
        self.of((0..self.params.len()).map(|p| {
            (if fills == Some(p) {
                payload.take()
            } else {
                None
            })
            .unwrap_or_else(|| open.clone())
        }))
    }

    /// Whether `vs` is this sum at some arguments: the declared names, each
    /// with its declared payload count.
    pub fn is(&self, vs: &[EnumVariant]) -> bool {
        vs.len() == self.variants.len()
            && (vs.iter().zip(&self.variants))
                .all(|(v, (name, payload))| v.name == *name && v.payload.len() == payload.len())
    }

    /// The argument at each parameter of `vs`, a list [`Sum::is`] accepts.
    pub fn args<'a>(&'a self, vs: &'a [EnumVariant]) -> impl Iterator<Item = &'a Type> {
        (0..self.params.len()).map(move |p| {
            (self.variants.iter().zip(vs))
                .flat_map(|((_, slots), v)| slots.iter().zip(&v.payload))
                .find(|(slot, _)| **slot == p)
                .map(|(_, t)| t)
                .expect("each parameter fills one payload")
        })
    }

    /// The declaration as the home's file states it, with the sum of its
    /// cases as its base.
    pub fn decl(&self) -> &'static TypeDecl {
        &self.home().sum
    }

    /// The declarations of the home's file, the sum's cases among them.
    pub fn declared(&self) -> &'static [TypeDecl] {
        &self.home().decls
    }

    /// The home's file, parsed on the first call: a host that shows it, or a
    /// proof, not a compile, reads it.
    fn home(&self) -> &'static Home {
        static HOMES: OnceLock<[Home; 2]> = OnceLock::new();
        let homes = HOMES.get_or_init(|| SOURCES.map(parse));
        (homes.iter())
            .find(|h| h.sum.name == self.name)
            .expect("each sum's home declares it")
    }
}

/// Each home's text, as the compiler embeds it.
const SOURCES: [&str; 2] = [
    include_str!("../../../std/option.vyrn"),
    include_str!("../../../std/result.vyrn"),
];

/// What a home's file declares.
struct Home {
    /// The union, with the sum of its cases as its base.
    sum: TypeDecl,
    /// Each type as written, the union included.
    decls: Vec<TypeDecl>,
}

/// The declarations of a home's text.
fn parse(src: &str) -> Home {
    let tokens = crate::lexer::lex(src).expect("a sum's home lexes");
    let (program, errors) = crate::parser::parse_bare(tokens);
    assert!(errors.is_empty(), "a sum's home parses");
    let index = crate::types::decl_index(&program.type_decls);
    let mut unions = (program.type_decls.iter())
        .filter_map(|d| Some((d, crate::types::joined_cases(d, &index)?.sum)));
    let sum = match (unions.next(), unions.next()) {
        (Some((d, base)), None) => TypeDecl { base, ..d.clone() },
        _ => panic!("a sum's home declares one union"),
    };
    Home {
        sum,
        decls: program.type_decls,
    }
}

/// `Option`: the sum whose failure carries nothing.
pub fn option() -> &'static Sum {
    let [a, b] = &table::SUMS;
    if a.variants[0].1.is_empty() {
        a
    } else {
        b
    }
}

/// `Result`: the sum whose failure carries the error.
pub fn result() -> &'static Sum {
    let [a, b] = &table::SUMS;
    if a.variants[0].1.is_empty() {
        b
    } else {
        a
    }
}

/// Both sums.
pub fn all() -> &'static [Sum] {
    &table::SUMS
}

/// The sum `vs` is, if any.
pub fn of_variants(vs: &[EnumVariant]) -> Option<&'static Sum> {
    all().iter().find(|s| s.is(vs))
}

/// The sum declared as `name`.
pub fn named(name: &str) -> Option<&'static Sum> {
    all().iter().find(|s| s.name == name)
}

/// The sum whose home declares the type `name`: the sum itself or a case.
pub fn homing(name: &str) -> Option<&'static Sum> {
    named(name).or_else(|| of_variant(name))
}

/// The refusal of the type name `n`, which no declaration answers. A case of an
/// ambient sum is one: its home's declaration enters no program.
pub fn unknown_type(n: &str) -> Rule {
    match of_variant(n) {
        Some(sum) => rule!(CaseOfSum, n, sum = sum.name),
        None => rule!(UnknownType, n),
    }
}

/// The sum that declares the variant `name`.
pub fn of_variant(name: &str) -> Option<&'static Sum> {
    all()
        .iter()
        .find(|s| s.variants.iter().any(|(v, _)| *v == name))
}

/// Whether `name` is a variant of a sum that carries nothing: `None`.
pub fn nullary(name: &str) -> bool {
    (all().iter()).any(|s| s.variants.iter().any(|(v, p)| *v == name && p.is_empty()))
}

/// `Some(e)`, as a written call.
pub fn some(e: Expr) -> Expr {
    Expr::call(option().success(), vec![e], 0)
}

/// `None`, as a written name.
pub fn none() -> Expr {
    Expr::var(option().failure(), 0)
}

/// The names the module `spec` declares, if it is a sum's home: the type and
/// its variants. An import of them binds nothing, because every program names
/// them already.
pub fn exports(spec: &str) -> Option<impl Iterator<Item = &'static str>> {
    let s = all().iter().find(|s| s.home == spec)?;
    Some(std::iter::once(s.name).chain(s.variants.iter().map(|(v, _)| *v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`table::SUMS`] is the two files' declarations: two variants, each
    /// payload one parameter, each parameter in one payload.
    #[test]
    fn the_sum_table_is_fresh() {
        let mut fresh = String::from(HEADER);
        for (home, src) in ["std/option", "std/result"].into_iter().zip(SOURCES) {
            let d = parse(src);
            let Type::Enum(vs) = &d.sum.base else {
                panic!("{home} declares a union");
            };
            assert_eq!(vs.len(), 2, "{home} declares two variants");
            let slot = |t: &Type| match t {
                Type::Param(p) => d.sum.type_params.iter().position(|q| q.name == *p),
                _ => None,
            };
            let variants: Vec<String> = (vs.iter())
                .map(|v| {
                    let at: Vec<usize> = (v.payload.iter())
                        .map(|t| slot(t).expect("a payload is a parameter"))
                        .collect();
                    format!("({:?}, &{at:?})", v.name)
                })
                .collect();
            let mut filled: Vec<usize> = (vs.iter())
                .flat_map(|v| v.payload.iter().filter_map(slot))
                .collect();
            filled.sort_unstable();
            assert_eq!(filled, (0..d.sum.type_params.len()).collect::<Vec<_>>());
            fresh += &format!(
                "    Sum {{ home: {home:?}, name: {:?}, params: &{:?}, variants: [{}] }},\n",
                d.sum.name,
                d.sum
                    .type_params
                    .iter()
                    .map(|p| &p.name)
                    .collect::<Vec<_>>(),
                variants.join(", ")
            );
        }
        fresh += "];\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/sums/table.rs");
        match std::env::var("VYRN_PIN").as_deref() {
            Ok("write") => std::fs::write(&path, &fresh).expect("the table writes"),
            _ => assert_eq!(
                std::fs::read_to_string(&path).ok(),
                Some(fresh),
                "VYRN_PIN=write rewrites it"
            ),
        }
        assert_eq!(option().success(), "Some");
        assert_eq!(result().failure(), "Err");
        assert_eq!(Type::option(Type::Int).to_string(), "Option<Int64>");
    }

    const HEADER: &str = "// Written by sums::tests::the_sum_table_is_fresh from std/option.vyrn and\n// std/result.vyrn. Do not edit: the test fails when this file differs from a\n// fresh run, and VYRN_PIN=write rewrites it.\n\nuse super::Sum;\n\n#[rustfmt::skip]\npub static SUMS: [Sum; 2] = [\n";
}
