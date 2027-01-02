//! A module's proved impls: each impl of a protocol that states theorems,
//! which the module's own check proved, recorded as stored results so that
//! a program reads them without loading the module or the logic its proofs
//! read. std's record is `std/proved.lock`, written by `VYRN_PIN=write` from
//! checking each std module and held by a gate that fails where checking the
//! source gives another (vyrn-cli `tests/all/proved.rs`). A build that needs
//! the proofs themselves loads the module then.
//!
//! A row is a module's path relative to the record's directory without
//! `.vyrn`, the protocol, the type's key and the theorems, space-joined. A key
//! says nothing of type arguments, so only an impl for each of them has a row
//! ([`ImplBlock::is_total`]).
//!
//! A project records the impls of the modules its manifest's `proved` key
//! names the same way, as rows of its `vyrn.lock` headed [`ROW`], whose type
//! column is the type's module and its written name, `module:Type`
//! (`:Type` for a built-in type). A check that proves a program writes the
//! rows of each proved module it loaded ([`record`]); a load reads them
//! ([`project_impls`]), so a program meets a bound by an impl of a module
//! it does not load.

use std::sync::OnceLock;

use crate::ast::{Bound, Function, ImplBlock, Name, Program, Type};

/// The head of a proved impl's row in a project's `vyrn.lock`.
pub const ROW: &str = "proved:";

/// std's record, as the compiler was built with it.
const STD: &str = include_str!("../../../std/proved.lock");

/// The rows of `program`'s own impls whose protocol states theorems: the
/// protocol, the type's key and the theorem names. A program that checks
/// has proved each of them.
pub fn rows(program: &Program) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for i in program
        .impls
        .iter()
        .filter(|i| i.module.is_none() && i.is_total())
    {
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
/// protocol where the program has an impl that serves it, whose own bounds it
/// meets, of a protocol that grants it, or a record says one was proved.
pub fn unmet<'b>(
    program: &Program,
    f: &Function,
    arg_of: &dyn Fn(&str) -> Option<&'b Bound>,
) -> Option<(Type, String)> {
    unmet_by(f, arg_of, &|b, ty, key| meets(program, b, ty, key))
}

/// Whether the program gives `ty`, of key `key`, the protocol `b`.
fn meets(program: &Program, b: &str, ty: &Type, key: &str) -> bool {
    let bounds = |i: &ImplBlock| {
        let mut solved = std::collections::HashMap::new();
        crate::types::solve_param(&i.ty, ty, &mut solved);
        i.type_bounds.iter().all(|(p, bs)| {
            let Some(t) = solved.get(p).and_then(|b| b.ty()) else {
                return false;
            };
            let key = crate::types::type_key(t);
            (bs.iter().map(|b| &b.protocol)).all(|b| {
                (key.as_deref()).is_some_and(|k| std_proves(b, k) || meets(program, b, t, k))
            })
        })
    };
    (program.impls.iter()).any(|i| {
        crate::types::owner_key(&i.ty).as_deref() == Some(key)
            && crate::prelude::grants(&program.protocols, &i.protocol, b)
            && i.covers(ty, &program.type_decls)
            && bounds(i)
    }) || (program.proved_impls.iter()).any(|(p, k)| p == b && k == key)
}

/// The program's own impls that the clauses of [`crate::prelude::items`] ask for:
/// what a reader without the program needs to say whether such a clause holds.
#[derive(Debug, Default)]
pub struct Walks(Vec<(String, String)>);

impl Walks {
    pub fn of(program: &Program) -> Walks {
        let mut met = Vec::new();
        for b in crate::prelude::item_bounds() {
            let own = (program.impls.iter())
                .filter(|i| i.is_total())
                .filter(|i| crate::prelude::grants(&program.protocols, &i.protocol, b))
                .filter_map(|i| crate::types::owner_key(&i.ty).map(|k| k.to_string()));
            let proved = program.proved_impls.iter().filter(|(p, _)| p == b);
            let keys = own.chain(proved.map(|(_, k)| k.to_string()));
            met.extend(keys.map(|k| (b.to_string(), k)));
        }
        Walks(met)
    }

    /// Whether a call of the builtin `internal` on a value of type `ty` answers the items
    /// a walk of the value meets.
    pub fn items(&self, internal: &str, ty: &Type) -> bool {
        let Some(f) = crate::prelude::method_decl(internal) else {
            return false;
        };
        let Type::App(_, args) = ty else {
            return false;
        };
        // The receiver binds the parameters of its impl, the last of the member's.
        let at = f.type_params.len().saturating_sub(args.len());
        let solved = f.type_params[at..].iter().zip(args);
        let solved: Vec<_> = solved
            .filter_map(|(p, a)| Some((&p.name, Bound::Type(a.ty()?.clone()))))
            .collect();
        let arg_of = |tp: &str| solved.iter().find(|(p, _)| *p == tp).map(|(_, b)| b);
        let own = |b: &str, _: &Type, key: &str| self.0.iter().any(|(p, k)| p == b && k == key);
        crate::prelude::items(internal) == Some(0) && unmet_by(f, &arg_of, &own).is_none()
    }
}

/// [`unmet`], where `own` says whether the program itself gives a type the protocol.
fn unmet_by<'b>(
    f: &Function,
    arg_of: &dyn Fn(&str) -> Option<&'b Bound>,
    own: &dyn Fn(&str, &Type, &str) -> bool,
) -> Option<(Type, String)> {
    for (tp, bs) in f.clause_bounds.iter() {
        let ty = arg_of(tp).and_then(|b| b.ty());
        let ty = ty
            .cloned()
            .unwrap_or_else(|| Type::Param(tp.as_str().into()));
        let key = crate::types::type_key(&ty);
        for b in bs.iter().map(|b| &b.protocol) {
            let met = (key.as_deref()).is_some_and(|key| std_proves(b, key) || own(b, &ty, key));
            if !met {
                return Some((ty, b.clone()));
            }
        }
    }
    None
}

/// The rows a project's lock `text` holds: the impl's module, the protocol,
/// the type's module (empty for a built-in type) and its written name.
fn project_rows(text: &str) -> impl Iterator<Item = (&str, &str, &str, &str)> {
    text.lines().filter_map(|l| {
        let mut cols = l.strip_prefix(ROW)?.split('\t');
        let (m, p, t) = (cols.next()?, cols.next()?, cols.next()?);
        let (tm, tn) = t.split_once(':')?;
        Some((m, p, tm, tn))
    })
}

/// The impls a project's lock `text` records, as the protocol and the
/// linked key of the type `program` declares under the row's module and
/// name; `rel` names a module key relative to the project. A row about a
/// type the program does not declare is left out.
pub fn project_impls(
    program: &Program,
    text: &str,
    rel: &dyn Fn(&Option<Name>) -> Option<String>,
) -> std::collections::BTreeSet<(String, String)> {
    let mut out = std::collections::BTreeSet::new();
    for (_, p, tm, tn) in project_rows(text) {
        let key = match tm {
            "" => Some(tn.to_string()),
            _ => (program.type_decls.iter())
                .find(|d| {
                    program.spellings.written(&d.name) == tn
                        && rel(&d.module).as_deref() == Some(tm)
                })
                .map(|d| d.name.to_string()),
        };
        if let Some(k) = key {
            out.insert((p.to_string(), k));
        }
    }
    out
}

/// The rows of `program`'s impls in its proved modules whose protocol
/// states theorems, in the project lock's form, by module: a program that
/// checks has proved each. `rel` names a module key relative to the
/// project, `None` outside it.
fn module_rows(
    program: &Program,
    rel: &dyn Fn(&Option<Name>) -> Option<String>,
) -> Vec<(String, String)> {
    let written = |n: &str| program.spellings.written(n).to_string();
    let mut out = Vec::new();
    for m in &program.proved {
        let Some(module) = rel(m) else { continue };
        let mut rows = String::new();
        for i in program
            .impls
            .iter()
            .filter(|i| i.module == *m && i.is_total())
        {
            let Some(p) = program.protocols.iter().find(|p| p.name == i.protocol) else {
                continue;
            };
            let Some(key) = crate::types::owner_key(&i.ty) else {
                continue;
            };
            if p.theorems.is_empty() {
                continue;
            }
            let decl = program.type_decls.iter().find(|d| d.name == *key);
            let ty = match decl {
                Some(d) => match rel(&d.module) {
                    Some(tm) => format!("{tm}:{}", written(&d.name)),
                    None => continue,
                },
                None => format!(":{}", written(&key)),
            };
            let theorems: Vec<String> = (p.theorems.iter())
                .map(|t| written(t.name.as_str()))
                .collect();
            let protocol = written(&p.name);
            let theorems = theorems.join(" ");
            rows.push_str(&format!("{ROW}{module}\t{protocol}\t{ty}\t{theorems}\n"));
        }
        out.push((module, rows));
    }
    out
}

/// Writes into the project lock at `path` the rows of each proved module
/// `program` loaded, in place of its recorded ones, where they differ. Only
/// a check that proved `program` calls it.
///
/// # Errors
///
/// The lock cannot be read, locked or written.
pub fn record(
    program: &Program,
    path: &str,
    rel: &dyn Fn(&Option<Name>) -> Option<String>,
) -> Result<(), String> {
    let now = module_rows(program, rel);
    if now.is_empty() {
        return Ok(());
    }
    let file = std::path::Path::new(path);
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let ours = |l: &str| {
        let m = l.strip_prefix(ROW).and_then(|r| r.split('\t').next());
        m.is_some_and(|m| now.iter().any(|(n, _)| n == m))
    };
    let mut out: String = (text.lines())
        .filter(|l| !ours(l))
        .flat_map(|l| [l, "\n"])
        .collect();
    now.iter().for_each(|(_, rows)| out.push_str(rows));
    if out == text {
        return Ok(());
    }
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty());
    let _held = crate::manifest::lock_project_files(dir.unwrap_or(std::path::Path::new(".")))?;
    let why = |e: std::io::Error| format!("{path}: {e}");
    crate::manifest::write_whole(file, out.as_bytes()).map_err(why)
}
