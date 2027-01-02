//! `any P`: a value of any type with an impl of the protocol `P`.
//!
//! It is a union of records the compiler writes: one case `T as any P`, a
//! record of one `value: T`, for each type `T` the program puts into an
//! `any P`, and an impl of `P`, and of each protocol `P` requires, whose
//! members match on the case and call `T`'s own ([`crate::ctor::forwarded`]).
//! So layout, ownership, copies and effects have no rule for it.
//!
//! Only a check knows which types those are. [`declare`] adds the union with no
//! case, the checker records each value that enters one
//! ([`crate::types::Decls::enters`]), and [`close`] adds the cases, after which
//! the program is checked again. A program that writes no `any` is checked
//! once.
//!
//! `any P<A = T>` fixes the type `A` of `P`, which a call on it then gives. The
//! parser writes it as `any P<A>` applied to `T`, so each walk over types meets
//! `T`, and [`declare`] folds it into the one name `any P<A = T>`, whose impl
//! holds what it fixes.

use crate::ast::*;
use crate::rules::{rule, Hole, Rule};
use crate::types::Decls;

/// The word before the protocol, and the start of the type's name: no other
/// type's name holds a space.
const WORD: &str = "any ";

/// The field of a case that holds the value.
pub const VALUE: &str = "value";

/// The name of the type `any P`.
pub fn name(protocol: &str) -> String {
    format!("{WORD}{protocol}")
}

/// The protocol `P` of the type name `any P` or `any P<A = T>`.
pub fn protocol(name: &str) -> Option<&str> {
    written(name).map(bare)
}

/// What stands after `any` in the type name: `P<A = T>` of `any P<A = T>`.
pub fn written(name: &str) -> Option<&str> {
    name.strip_prefix(WORD)
}

/// `P` of `P<A = T>`.
pub(crate) fn bare(written: &str) -> &str {
    written.split('<').next().unwrap_or(written)
}

/// `name` with the protocol `to` in place of its own.
pub(crate) fn renamed(name: &str, to: &str) -> String {
    let written = written(name).unwrap_or_default();
    format!("{WORD}{to}{}", &written[bare(written).len()..])
}

/// The type `any P<A = T>` as the parser writes it, of the protocol `P` and
/// what it fixes.
pub(crate) fn fixed(protocol: &str, fixes: Vec<(String, Arg)>) -> Type {
    if fixes.is_empty() {
        return Type::Named(name(protocol).into());
    }
    let (names, args): (Vec<String>, Vec<Arg>) = fixes.into_iter().unzip();
    let head = format!("{WORD}{protocol}<{}>", names.join(", "));
    Type::App(Head::Decl(head.into()), args.into())
}

/// What the type `t` fixes where [`fixed`] wrote it.
fn fixes(t: &Type) -> Option<Vec<(String, Arg)>> {
    let Type::App(Head::Decl(n), args) = t else {
        return None;
    };
    let names = written(n)?.split_once('<')?.1.strip_suffix('>')?;
    let names = names.split(", ").map(str::to_string);
    Some(names.zip(args.iter().cloned()).collect())
}

/// The case an `any P` holds while a member that changes it waits.
pub(crate) fn empty(written: &str) -> String {
    format!("nothing as {WORD}{written}")
}

/// Whether `name` is the case [`empty`] names.
pub(crate) fn is_empty(name: &str) -> bool {
    name.starts_with("nothing as any ")
}

/// Whether `name` is the linked name of a member of an `any P`, which runs the
/// member of the type the value holds.
pub fn is_member(name: &str) -> bool {
    name.split('$')
        .nth(1)
        .is_some_and(|key| protocol(key).is_some())
}

/// The protocol `P` where `ty` is `any P`.
pub fn of(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) => protocol(n),
        _ => None,
    }
}

/// What stands after `any` where `ty` is `any P` or `any P<A = T>`.
pub fn written_of(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) => written(n),
        _ => None,
    }
}

/// The name of the case of `any P` that holds a value of `ty`.
pub(crate) fn case_name(ty: &Type, protocol: &str) -> String {
    format!("{ty} as {WORD}{protocol}")
}

/// Whether `name` is a [`case_name`].
pub(crate) fn is_case(name: &str) -> bool {
    name.contains(" as any ")
}

/// The case of `to` that holds a value of `from`; `None` where `to` is no
/// `any P`, or no value of `from` enters it.
pub fn case(from: &Type, to: &Type, types: &dyn Decls) -> Option<String> {
    let name = case_name(from, written_of(to)?);
    types.decl(&name).is_some().then_some(name)
}

/// The type of the value the case `m` of an `any P` holds; `None` where `m` is
/// no such case.
pub fn held<'a>(m: &Type, types: &'a dyn Decls) -> Option<&'a Type> {
    let Type::Named(n) = m else { return None };
    is_case(n).then_some(())?;
    match &types.decl(n)?.base {
        Type::Record(fs) => fs.first().map(|f| &f.ty),
        _ => None,
    }
}

/// The way to a place of type `to` for a value of `from` that does not fit it,
/// where either is an `any P` or holds one.
pub(crate) fn way(to: &Type, from: &Type) -> Option<Rule> {
    if to == from {
        return None;
    }
    if let Some(p) = written_of(to) {
        return Some(match from {
            Type::Param(t) => rule!(AnyOfParam, p, t),
            ty if p != bare(p) => {
                let fixed = &p[bare(p).len() + 1..p.len() - 1];
                rule!(AnyByFixed, p, protocol = bare(p), fixed, ty)
            }
            ty => rule!(AnyByImpl, p, ty),
        });
    }
    if let Some(p) = of(from) {
        let any = written_of(from).unwrap_or(p);
        return Some(rule!(AnyStays, p, any));
    }
    let mut inside = None;
    crate::types::walk_type(to, &mut |t| {
        inside = inside.take().or(written_of(t).map(str::to_string))
    });
    let p = inside?;
    let head = |t| crate::types::applied(t).map(|(h, _)| h);
    (head(to) == head(from)).then(|| rule!(AnyInside, p, to))
}

/// The protocol of an `any P` that a value of `ty` is or holds.
pub fn inside(ty: &Type, types: &dyn Decls) -> Option<String> {
    let (mut work, mut seen) = (vec![ty.clone()], Vec::new());
    while let Some(t) = work.pop() {
        let mut named = Vec::new();
        let mut found = None;
        crate::types::walk_type(&t, &mut |t| match t {
            t if of(t).is_some() => found = written_of(t).map(str::to_string),
            Type::Named(n) | Type::App(Head::Decl(n), _) => named.push(n.to_string()),
            _ => {}
        });
        if found.is_some() {
            return found;
        }
        for n in named {
            if let (false, Some(d)) = (seen.contains(&n), types.decl(&n)) {
                work.push(d.base.clone());
                seen.push(n);
            }
        }
    }
    None
}

/// What an editor says of `any p`, where `reads` is a member of `p` that answers
/// for the value alone and `equal` says the program writes `impl Eq for any p`.
pub fn about(p: &str, reads: Option<&str>, equal: bool) -> String {
    let compared = match (equal, reads) {
        (true, _) => format!("`==` and `!=` run `impl Eq for any {p}`."),
        (false, reads) => {
            let member = match reads {
                Some(m) => format!("compare what `{p}` declares, `a.{m}() == b.{m}()`"),
                None => format!("compare what `{p}` declares"),
            };
            format!(
                "`==` is refused: two of them may hold values of different types. Instead, {member}, \
                 or write `impl Eq for any {p}`."
            )
        }
    };
    format!(
        "`any {p}` holds a value of any type with an `impl {p}`, and has the members of `{p}` \
         and no others.\n\n{compared}\n\nA `match` cannot ask which type it holds, and it has no JSON \
         form. Where you know every type, a union has all three: `type U = A | B`."
    )
}

/// A value that enters an `any P`: what stands after `any`, and the value's type.
pub type Entry = (String, Type);

/// Declares each `any P` that `program` writes, with no case, and its impls,
/// whose members [`crate::ctor`] writes. Returns what it refuses, by line.
pub(crate) fn declare(program: &mut Program) -> Vec<(usize, Rule)> {
    let mut refused = Vec::new();
    // A name for one, `type Shape = any Area`, is `any Area` where it is written.
    let named: Vec<(Name, Type)> = (program.type_decls.iter())
        .filter(|d| d.predicate.is_none() && d.type_params.is_empty())
        .filter(|d| of(&d.base).is_some() || fixes(&d.base).is_some())
        .map(|d| (d.name.as_str().into(), d.base.clone()))
        .collect();
    let mut found: Vec<Found> = Vec::new();
    crate::ctor::each_written_type(program, &mut |t, line| {
        settle(t, line, &named, &mut found, &mut refused);
        if let Type::Union(ms) = t {
            if let Some(p) = ms
                .iter()
                .find_map(|m| protocol(crate::types::decl_name(m)?))
            {
                refused.push((line, rule!(AnyInUnion, p)));
            }
        }
    });
    for Found { any, fixes, line } in found {
        if program.type_decls.iter().any(|d| of_decl(d) == Some(&any)) {
            continue;
        }
        let p = bare(&any).to_string();
        let held = held_protocols(&program.protocols, &p, &fixes);
        let assoc = (crate::prelude::declared_or(&program.protocols, &p).into_iter())
            .flat_map(|d| d.assoc.iter().map(|(a, _)| a));
        let strange = fixes.iter().find(|(f, _)| assoc.clone().all(|a| a != f));
        let left: Vec<&String> = assoc
            .filter(|a| fixes.iter().all(|(f, _)| f != *a))
            .collect();
        match &held {
            Err(None) => refused.push((line, rule!(AnyNoProtocol, p))),
            _ if strange.is_some() => {
                let a = strange.map(|(a, _)| a.clone()).unwrap_or_default();
                refused.push((line, rule!(AnyFixesNone, p, a)));
            }
            _ if !left.is_empty() => {
                let a = (left.iter()).map(|a| format!("`{a}`")).collect::<Vec<_>>();
                let to = (left.iter())
                    .map(|a| format!("{a} = .."))
                    .collect::<Vec<_>>();
                let (a, to) = (a.join(" and "), to.join(", "));
                refused.push((line, rule!(AnyLeaves, p, a, to)));
            }
            Err(Some((q, why))) => {
                let through = match *q == p {
                    true => String::new(),
                    false => format!("`{p}` requires `{q}`, and "),
                };
                refused.push((line, rule!(AnyUnfit, p, through, why = why.clone())));
            }
            Ok(_) => {}
        }
        let whole = strange.is_none() && left.is_empty();
        program
            .type_decls
            .push(decl(name(&any), Type::Union(Vec::new()), line));
        for protocol in held.ok().filter(|_| whole).unwrap_or_default() {
            program.impls.push(ImplBlock {
                assoc: match protocol == p {
                    true => fixes.clone(),
                    false => Vec::new(),
                },
                protocol,
                type_params: Vec::new(),
                type_bounds: Bounds::default(),
                ty: Type::Named(name(&any).into()),
                consts: Vec::new(),
                methods: Vec::new(),
                flattened: Vec::new(),
                places: Vec::new(),
                proofs: Vec::new(),
                derived: true,
                implied: false,
                module: None,
                line,
                col: 0,
            });
        }
    }
    refused
}

/// An `any P` the program writes: what stands after `any`, what it fixes, and
/// its first line.
struct Found {
    any: String,
    fixes: Vec<(String, Arg)>,
    line: usize,
}

/// Folds `t` into the one name of its `any P` where it is one, after each type
/// it fixes, and adds it to `found`. `named` are the names given to one.
fn settle(
    t: &mut Type,
    line: usize,
    named: &[(Name, Type)],
    found: &mut Vec<Found>,
    refused: &mut Vec<(usize, Rule)>,
) {
    if let Type::Named(n) = t {
        if let Some((_, any)) = named.iter().find(|(name, _)| name == n) {
            *t = any.clone();
        }
    }
    let mut fixes = fixes(t).unwrap_or_default();
    if !fixes.is_empty() {
        let p = decl_head(t)
            .and_then(protocol)
            .unwrap_or_default()
            .to_string();
        for (_, arg) in &mut fixes {
            if let Arg::Type(of) = arg {
                settle_inside(of, line, named, found, refused);
            }
        }
        let said: Vec<String> = fixes.iter().map(|(a, to)| format!("{a} = {to}")).collect();
        let said = said.join(", ");
        let open = |(_, a): &(String, Arg)| match a {
            Arg::Type(t) => crate::types::mentions_param(t),
            _ => false,
        };
        if fixes.iter().any(open) {
            refused.push((line, rule!(AnyFixesParam, p, said)));
            *t = Type::Err;
            return;
        }
        *t = Type::Named(name(&format!("{p}<{said}>")).into());
    }
    let Some(any) = written_of(t) else { return };
    if found.iter().all(|f| f.any != any) {
        let any = any.to_string();
        found.push(Found { any, fixes, line });
    }
}

/// [`settle`] of each type in `t`, outermost first.
fn settle_inside(
    t: &mut Type,
    line: usize,
    named: &[(Name, Type)],
    found: &mut Vec<Found>,
    refused: &mut Vec<(usize, Rule)>,
) {
    crate::types::walk_type_mut(t, &mut |t| settle(t, line, named, found, refused));
}

fn decl_head(t: &Type) -> Option<&str> {
    match t {
        Type::App(Head::Decl(n), _) => Some(n),
        _ => None,
    }
}

fn of_decl(d: &TypeDecl) -> Option<&str> {
    written(&d.name)
}

/// `p` and each protocol it requires, where each member of each can be called
/// on a value whose type is not known, where `fixes` is what the type fixes of
/// `p`. Otherwise the protocol that has one that
/// cannot, and why; `None` where there is no protocol `p`.
#[allow(clippy::type_complexity)]
fn held_protocols(
    declared: &[ProtocolDecl],
    p: &str,
    fixes: &[(String, Arg)],
) -> Result<Vec<String>, Option<(String, Hole)>> {
    let mut out = vec![p.to_string()];
    let mut i = 0;
    while let Some(q) = out.get(i).cloned() {
        let decl = crate::prelude::declared_or(declared, &q).ok_or(None)?;
        let fixed = if i == 0 { fixes } else { &[] };
        crate::ctor::forwards(decl, fixed).map_err(|why| Some((q.clone(), why)))?;
        for r in crate::prelude::required(declared, &q) {
            if !out.iter().any(|o| o == r) {
                out.push(r.to_string());
            }
        }
        i += 1;
    }
    Ok(out)
}

fn decl(name: String, base: Type, line: usize) -> TypeDecl {
    TypeDecl {
        line,
        base,
        ..crate::ctor::refinement(name, Type::Unit, None, Vec::new())
    }
}

/// Adds a case for each of `entries` that `program` holds none of and whose
/// `any P` it writes. Returns whether it added one, so the program must be
/// checked again.
pub(crate) fn close(program: &mut Program, entries: &[Entry]) -> bool {
    // The record's order is the check's, which runs on every thread.
    let mut fresh: Vec<(String, &Type, &str)> = (entries.iter())
        .map(|(p, ty)| (case_name(ty, p), ty, p.as_str()))
        .filter(|(n, _, p)| {
            let mut decls = program.type_decls.iter();
            decls.clone().all(|d| d.name != *n) && decls.any(|d| of_decl(d) == Some(p))
        })
        .collect();
    fresh.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    fresh.dedup_by(|a, b| a.0 == b.0);
    for (case, ty, p) in &fresh {
        let Some(d) = (program.type_decls.iter_mut()).find(|d| of_decl(d) == Some(p)) else {
            continue;
        };
        if let Type::Union(ms) = &mut d.base {
            ms.push(Type::Named(case.as_str().into()));
        }
        let line = d.line;
        let value = Field {
            name: VALUE.into(),
            ty: (*ty).clone(),
            placed: false,
        };
        program
            .type_decls
            .push(decl(case.clone(), Type::Record(vec![value]), line));
    }
    if !fresh.is_empty() {
        crate::ctor::forward_again(program);
    }
    !fresh.is_empty()
}
