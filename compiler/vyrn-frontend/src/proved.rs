//! A module's proved impls: each impl of a protocol that states theorems,
//! which the module's own check proved, recorded as stored results so that
//! a program reads them without loading the module or the logic its proofs
//! read. std's record is `std/proved.lock`, written by `VYRN_PIN=write` from
//! checking each std module and held by a gate that fails where checking the
//! source gives another (vyrn-cli `tests/all/proved.rs`). A build that needs
//! the proofs themselves loads the module then.
//!
//! A row is a module's path relative to the record's directory without
//! `.vyrn`, the protocol, the type's key and the theorems, space-joined.

use std::sync::OnceLock;

use crate::ast::{Bound, Function, Program, Type};

/// std's record, as the compiler was built with it.
const STD: &str = include_str!("../../../std/proved.lock");

/// The rows of `program`'s own impls whose protocol states theorems: the
/// protocol, the type's key and the theorem names. A program that checks
/// has proved each of them.
pub fn rows(program: &Program) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for i in program.impls.iter().filter(|i| i.module.is_none()) {
        let Some(p) = program.protocols.iter().find(|p| p.name == i.protocol) else {
            continue;
        };
        let Some(key) = crate::types::owner_key(&i.ty) else {
            continue;
        };
        if p.theorems.is_empty() {
            continue;
        }
        let written = |n: &str| program.spellings.written(n).to_string();
        let theorems: Vec<String> = p
            .theorems
            .iter()
            .map(|t| written(t.name.as_str()))
            .collect();
        out.push((written(&p.name), written(&key), theorems.join(" ")));
    }
    out
}

/// Whether std's record holds an impl of `protocol` for the type keyed
/// `key`. Read once, on the first ask.
pub fn std_proves(protocol: &str, key: &str) -> bool {
    std_rows().iter().any(|(p, k)| *p == protocol && *k == key)
}

/// Whether std's record holds an impl of `protocol`: std declares it, and a
/// clause in a module that does not import it may name it as a bound.
pub fn std_protocol(protocol: &str) -> bool {
    std_rows().iter().any(|(p, _)| *p == protocol)
}

fn std_rows() -> &'static [(&'static str, &'static str)] {
    static ROWS: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    ROWS.get_or_init(|| {
        (STD.lines())
            .filter_map(|l| {
                let mut cols = l.split('\t');
                let (_, p, k) = (cols.next()?, cols.next()?, cols.next()?);
                Some((p, k))
            })
            .collect()
    })
}

/// The first bound of `f`'s clause the type arguments `arg_of` gives do not meet,
/// as the type and the protocol; `None` where each is met. A type meets a
/// protocol where the program has an impl for it of a protocol that grants
/// it, or std's record says std proved one.
pub fn unmet<'b>(
    program: &Program,
    f: &Function,
    arg_of: &dyn Fn(&str) -> Option<&'b Bound>,
) -> Option<(Type, String)> {
    for (tp, bs) in f.clause_bounds.iter() {
        let ty = arg_of(tp).and_then(|b| b.ty());
        let ty = ty
            .cloned()
            .unwrap_or_else(|| Type::Param(tp.as_str().into()));
        let key = crate::types::type_key(&ty);
        for b in bs {
            let met = key.as_deref().is_some_and(|key| {
                (program.impls.iter()).any(|i| {
                    crate::types::owner_key(&i.ty).as_deref() == Some(key)
                        && crate::prelude::grants(&program.protocols, &i.protocol, b)
                }) || std_proves(b, key)
            });
            if !met {
                return Some((ty, b.clone()));
            }
        }
    }
    None
}
