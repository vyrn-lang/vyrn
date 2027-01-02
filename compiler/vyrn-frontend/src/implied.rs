//! Implied impls: the impl a type has without writing one. `a == b` on two
//! records compares them field by field where no `impl Eq` says otherwise.
//!
//! A type has an implied impl of a protocol that derives each of its members
//! ([`crate::ast::Derive`]) where every field implements what the derivation
//! asks of a field, and where the code that asks may read each field. It is
//! what `impl P for T {}` writes. A tuple has one by the same rule. An array
//! and a map have the impl std/types/builtins writes with a body. An impl the program
//! writes wins.
//!
//! None is implied where it might disagree with something written: for a union
//! with a case that writes its own impl, which the derivation, reading the
//! case's fields, would pass over; for a type that writes its own impl of a
//! protocol this one requires, as a hand-written `Eq` asks for its own `hash`;
//! for a protocol that states theorems, whose proof is asked for by name; and
//! for an `any P`, whose two values may hold different types.
//!
//! `Copy` needs no impl at all, as the language copies a value part by part: a
//! type has it where `x.copy()` takes the type ([`crate::declared::uncopied`]).
//!
//! The checker answers each question by [`Implied::holds`] and records the
//! impls the answer rests on; [`add`] puts them into the program, which is then
//! checked with them as if they were written.

use crate::ast::*;
use crate::prelude::Role;
use crate::types::{type_key, Decls, Impls};
use std::borrow::Cow;

/// An impl a program rests on and does not write: the protocol, and the type
/// at the arguments that asked.
pub type Ask = (String, Type);

/// The declarations an answer reads.
pub struct Implied<'a> {
    pub decls: &'a dyn Decls,
    pub impls: &'a Impls,
    pub protocols: &'a [ProtocolDecl],
    /// Whether a type parameter in scope has a bound that grants a protocol.
    pub bound: &'a dyn Fn(&str, &str) -> bool,
}

/// What each field of a type owes an implied impl of `protocol`: the
/// protocols its derivations ask of one. `None` where none is implied: the
/// protocol leaves a member underived, has none, or states a theorem.
fn needs<'a>(protocols: &'a [ProtocolDecl], protocol: &str) -> Option<Cow<'a, [&'a str]>> {
    match protocols.iter().find(|p| p.name == protocol) {
        Some(p) => of(protocols, p).map(Cow::Owned),
        None => crate::prelude::implied(protocol).map(Cow::Borrowed),
    }
}

/// [`needs`] of the declaration `p`.
pub(crate) fn of<'a>(protocols: &'a [ProtocolDecl], p: &'a ProtocolDecl) -> Option<Vec<&'a str>> {
    if p.methods.is_empty() || !p.theorems.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for m in &p.methods {
        let d = p.derives.iter().find(|d| d.member == m.name)?;
        for n in field_needs(protocols, &p.name, d) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    Some(out)
}

/// The impl of `protocol` that std/types/builtins writes with a body for the
/// built-in type `ty`: `Eq` for an array of `Eq` elements.
fn written_home(protocol: &str, ty: &Type) -> Option<&'static ImplBlock> {
    let key = type_key(ty)?;
    (crate::prelude::built_in_impls_of(protocol).iter())
        .find(|i| !i.is_built_in() && type_key(&i.ty).as_ref() == Some(&key))
}

/// The ambient sum `ty` is, `Option` or `Result`.
fn sum_of(ty: &Type) -> Option<&'static crate::sums::Sum> {
    match ty {
        Type::Enum(vs) => crate::sums::of_variants(vs),
        _ => None,
    }
}

/// The protocols a derivation asks of each field: those whose member or
/// operator its clauses use on one. `x == y` asks `Eq`, `x.toString()` `Show`.
fn field_needs<'a>(protocols: &'a [ProtocolDecl], protocol: &'a str, d: &Derive) -> Vec<&'a str> {
    let Some(field) = d.field.binders.get(1) else {
        return Vec::new();
    };
    let is_field = |e: &Expr| matches!(e, Expr::Var { name, .. } if name == field);
    let mut out: Vec<&str> = Vec::new();
    let mut need = |p: &'a str| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    let declares = |p: &str, m: &str| {
        crate::prelude::declared_or(protocols, p)
            .is_some_and(|p| p.methods.iter().any(|s| s.name == m))
    };
    for e in std::iter::once(&d.field.body).chain(&d.stop) {
        crate::project::walk_bare(&mut e.clone(), &mut |e| match e {
            Expr::Binary { op, lhs, .. } if is_field(lhs) => {
                if let Some(o) = crate::prelude::operator(Sign::Bin(*op)) {
                    need(o.protocol);
                }
            }
            Expr::Call {
                name, args, form, ..
            } if args.first().is_some_and(is_field) => {
                let form = &*form;
                let named = |p: &str| match form {
                    CallForm::Protocol(q) => q == p,
                    _ => true,
                };
                let member = crate::prelude::method_surface(name);
                let own = (named(protocol) && declares(protocol, member)).then_some(protocol);
                let any = || {
                    let mut all = (protocols.iter().map(|p| p.name.as_str()))
                        .chain(crate::prelude::PROTOCOLS.iter().map(|p| p.name));
                    all.find(|p| named(p) && declares(p, member))
                };
                if let Some(p) = own.or_else(any) {
                    need(p);
                }
            }
            _ => {}
        });
    }
    out
}

fn is_tuple(ty: &Type) -> bool {
    matches!(ty, Type::Record(fs) if positional(fs))
}

/// A declaration of the tuples of `n` parts, `(T0, T1)`, with no name.
fn tuple_decl(n: usize) -> TypeDecl {
    let params: Vec<TypeParam> = (0..n).map(|i| TypeParam::ty(format!("T{i}"))).collect();
    let part = |p: &TypeParam| Type::Param(p.name.clone().into());
    let base = Type::tuple(params.iter().map(part).collect());
    TypeDecl {
        base,
        type_params: params,
        ..crate::ctor::refinement(String::new(), Type::Unit, None, Vec::new())
    }
}

/// Whether the record `ty` names has a field that the module `here` may not read.
pub fn hidden(ty: &Type, here: &Option<Name>, decls: &dyn Decls) -> bool {
    let owner = crate::types::decl_name(ty).and_then(|n| decls.decl(n));
    owner.is_some_and(|d| {
        d.module.is_some() && d.module != *here && d.first_private_field().is_some()
    })
}

/// Whether a type that resolves to `base` may have an implied impl: it holds
/// fields, elements or entries. Asked first, because it reads no declaration.
pub fn may(base: &Type) -> bool {
    matches!(base, Type::Record(_) | Type::Enum(_) | Type::Union(_))
        || base.elem().is_some()
        || base.map_of().is_some()
}

impl Implied<'_> {
    /// Whether `ty` implements `protocol`, by an impl the program or
    /// std/types/builtins writes or by an implied one, for code in the module
    /// `here`. Each implied impl the answer rests on is added to `asks`, which
    /// a `false` leaves with entries that mean nothing.
    pub fn holds(
        &self,
        protocol: &str,
        ty: &Type,
        here: &Option<Name>,
        asks: &mut Vec<Ask>,
    ) -> bool {
        self.at(protocol, ty, here, asks)
    }

    /// Whether the arguments `ty` gives the parameters of `imp` meet their
    /// bounds.
    fn fits(&self, imp: &ImplBlock, ty: &Type, here: &Option<Name>, asks: &mut Vec<Ask>) -> bool {
        let mut solved = std::collections::HashMap::new();
        crate::types::solve_param(&imp.ty, ty, &mut solved);
        imp.type_bounds
            .iter()
            .all(|(p, bounds)| match solved.get(p) {
                Some(crate::types::Bound::Type(t)) => {
                    (bounds.iter()).all(|b| self.at(&b.protocol, t, here, asks))
                }
                _ => true,
            })
    }

    fn at(&self, protocol: &str, ty: &Type, here: &Option<Name>, asks: &mut Vec<Ask>) -> bool {
        let base = crate::types::resolved(ty, self.decls);
        if let Type::Param(p) = &*base {
            return (self.bound)(p, protocol);
        }
        // A copy runs through the parts, also of a built-in container.
        let copies = protocol == Role::Copy.name();
        if !copies && crate::prelude::built_in(protocol, &base) {
            return true;
        }
        for t in [ty, &*base] {
            if let Some(imp) = (self.impls.get(protocol, t, self.decls)).filter(|i| !i.implied) {
                return self.fits(imp, t, here, asks);
            }
        }
        // A constructor has one impl of a protocol, so one written for other
        // arguments leaves `ty` with none.
        let written = |t| type_key(t).is_some_and(|k| self.impls.declares(protocol, &k));
        if !copies && written(ty) && self.impls.get(protocol, ty, self.decls).is_none() {
            return false;
        }
        if copies {
            let declares = |r: Role, t: &Type| self.impls.get(r.name(), t, self.decls).is_some();
            return crate::declared::uncopied(ty, self.decls, &declares).is_none();
        }
        if let Some(imp) = written_home(protocol, &base) {
            asks.push((protocol.to_string(), base.clone().into_owned()));
            return self.fits(imp, &base, here, asks);
        }
        // Which type an `any P` holds is for `P`'s members alone, and what a
        // pointer of a foreign library means is for the library.
        if crate::any::of(ty).is_some() || crate::foreign::is_pointer(&base) {
            return false;
        }
        let Some(needs) = needs(self.protocols, protocol) else {
            return false;
        };
        let parts = |fields: &[&Type], asks: &mut Vec<Ask>| {
            (fields.iter()).all(|t| (needs.iter()).all(|n| self.at(n, t, here, asks)))
        };
        // An ambient sum's cases are public records of its parameters.
        if let Some(sum) = sum_of(&base) {
            let Type::Enum(vs) = &*base else {
                unreachable!("a sum is an enum")
            };
            asks.push((protocol.to_string(), base.clone().into_owned()));
            return parts(&sum.args(vs).collect::<Vec<_>>(), asks);
        }
        let named = crate::types::decl_name(ty).and_then(|n| self.decls.decl(n));
        if named.is_none() && !is_tuple(ty) {
            return false;
        }
        let cases = match &*base {
            Type::Record(_) => vec![ty.clone()],
            _ => crate::types::written_cases(ty, self.decls).unwrap_or_default(),
        };
        // The derivation reads a case's fields, so it would pass over the
        // members a case writes itself, or a union it came in by.
        let writes = |case: &Type| {
            let own = self.impls.get(protocol, case, self.decls);
            own.is_some_and(|i| !i.derived)
        };
        // A protocol speaks of what it requires: equal values hash alike. The
        // derivation reads the fields, so it agrees with a derived `Eq` alone.
        let apart = |r: &str| {
            let own = self.impls.get(r, ty, self.decls);
            own.is_some_and(|i| !i.derived)
        };
        if cases.is_empty()
            || cases.iter().any(|c| hidden(c, here, self.decls))
            || crate::types::under_union(ty, self.decls, &writes).is_some()
            || crate::prelude::required(self.protocols, protocol).any(apart)
        {
            return false;
        }
        // A type inside itself has the impl its other fields give it.
        if asks.iter().any(|(p, t)| p == protocol && t == ty) {
            return true;
        }
        asks.push((protocol.to_string(), ty.clone()));
        // The code that asks reads every field under `ty` through it, so it
        // must be one that may.
        let fields: Vec<Field> = (cases.iter())
            .flat_map(|c| crate::types::case_fields(c, self.decls))
            .collect();
        let fields: Vec<&Type> = fields.iter().map(|f| &f.ty).collect();
        parts(&fields, asks)
            && crate::prelude::required(self.protocols, protocol)
                .all(|r| self.at(r, ty, here, asks))
    }
}

/// Adds the impl of each of `asks` that `program` holds none of. Returns
/// whether it added one; [`crate::ctor::derive_members`] writes its members.
pub fn add(program: &mut Program, asks: &[Ask]) -> bool {
    let from = program.functions.len();
    let mut added = false;
    for (protocol, ty) in asks {
        let Some(key) = type_key(ty) else { continue };
        if program.impls.declares(protocol, &key) {
            continue;
        }
        added = true;
        if let Some(home) = written_home(protocol, ty) {
            let mut imp = home.clone();
            imp.implied = true;
            // Its lines are std's, so the editor reads none of them as the program's.
            let module = Some(Name::from(crate::prelude::BUILT_IN_HOME));
            imp.module = module.clone();
            for m in &mut imp.methods {
                m.module = module.clone();
            }
            let own = imp.methods.iter().map(|m| Function {
                name: imp.member(&m.name).expect("its target has a key").into(),
                ..m.clone()
            });
            program.functions.extend(own);
            program.impls.push(imp);
            continue;
        }
        let sum = sum_of(ty);
        let tuple = match ty {
            Type::Record(fs) if positional(fs) => Some(tuple_decl(fs.len())),
            _ => None,
        };
        let td = match (sum, &tuple) {
            (Some(sum), _) => sum.decl(),
            (None, Some(td)) => td,
            (None, None) => match program.type_decls.iter().find(|d| d.name == *key) {
                Some(td) => td,
                None => continue,
            },
        };
        let params = || td.type_params.iter().filter_map(|p| p.bound().arg());
        let name = Name::from(td.name.as_str());
        let head = match sum {
            Some(sum) => sum.of(params().filter_map(|a| a.ty().cloned())),
            None if tuple.is_some() => td.base.clone(),
            None if td.type_params.is_empty() => Type::Named(name),
            None => Type::App(Head::Decl(name), params().collect()),
        };
        let needs = needs(&program.protocols, protocol).unwrap_or_default();
        // The head needs the type's own bounds.
        let mut type_bounds = td.type_bounds.clone();
        for p in td.type_params.iter().filter(|p| p.kind == Kind::Type) {
            type_bounds.extend(&p.name, needs.iter().map(|n| Bounded::plain(*n)));
        }
        let imp = ImplBlock {
            protocol: protocol.clone(),
            type_params: td.type_params.clone(),
            type_bounds,
            ty: head,
            assoc: Vec::new(),
            consts: Vec::new(),
            methods: Vec::new(),
            flattened: Vec::new(),
            places: Vec::new(),
            proofs: Vec::new(),
            derived: true,
            implied: true,
            module: td.module.clone(),
            line: td.line,
            col: 0,
        };
        program.impls.push(imp);
    }
    program.number_appended(from);
    added
}
