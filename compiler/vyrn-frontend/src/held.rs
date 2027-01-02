//! The module state a program takes over from the programs before it, as an entry of
//! `vyrn repl` does.
//!
//! The name a declaration links under depends on the other modules of the program
//! ([`crate::ast::Spellings`]), so what one program leaves for the next names each
//! declaration by its module and its written name instead: its [`Names::key`].

use crate::any::Entry;
use crate::ast::{Held, Program, Type};
use crate::hash::QuickMap;
use crate::loader::type_heads_mut;
use crate::prelude::{built_in, Role};

/// One binding of the next program.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub held: Held,
    /// The type of a binding of the root, by key ([`Names::carried`]). Its initializer is
    /// then a placeholder that no program runs.
    pub ty: Option<Type>,
}

/// What a program holds.
#[derive(Debug, Clone, Default)]
pub struct States {
    /// Each binding, by key.
    pub state: QuickMap<String, State>,
    /// Each type a value of which entered an `any P`, with `P`, by key and in case order: a
    /// held value names its case by position.
    pub entered: Vec<Entry>,
}

impl States {
    /// Whether a binding's type holds a `Map` the parser would count as
    /// [`Program::keyed`]: the root spells no type of a binding it takes over.
    pub(crate) fn keyed(&self) -> bool {
        let mut keyed = false;
        for ty in self.state.values().filter_map(|s| s.ty.as_ref()) {
            crate::types::walk_type(ty, &mut |t| {
                let key = t.map_of().map(|(k, _)| k);
                keyed |= key.is_some_and(|k| !built_in(Role::Hashable.name(), k));
            });
        }
        keyed
    }
}

/// The declarations of one program, by linked name and by key.
#[derive(Debug, Default)]
pub struct Names {
    keys: QuickMap<String, String>,
    linked: QuickMap<String, String>,
}

impl Names {
    pub fn of(p: &Program) -> Names {
        let mut out = Names::default();
        let types = p.type_decls.iter().map(|d| (&*d.name, &d.module));
        let protocols = p.protocols.iter().map(|d| (&*d.name, &d.module));
        let state = p.globals.iter().map(|g| (&*g.name, &g.module));
        for (linked, module) in types.chain(protocols).chain(state) {
            let module = module.as_deref().unwrap_or_default();
            // `\0` is in no path and no name.
            let key = format!("{module}\0{}", p.spellings.written(linked));
            out.linked.insert(key.clone(), linked.to_string());
            out.keys.insert(linked.to_string(), key);
        }
        out
    }

    /// The key of the declaration `linked`.
    pub fn key<'a>(&'a self, linked: &'a str) -> &'a str {
        self.keys.get(linked).map_or(linked, String::as_str)
    }

    /// `ty` with each declaration it names as its key.
    pub fn carried(&self, ty: &Type) -> Type {
        named(ty, &self.keys)
    }

    /// The type [`Names::carried`] made, as this program links it.
    pub fn taken(&self, ty: &Type) -> Type {
        named(ty, &self.linked)
    }
}

fn named(ty: &Type, by: &QuickMap<String, String>) -> Type {
    let mut ty = ty.clone();
    type_heads_mut(&mut ty, &mut |n| {
        if let Some(to) = by.get(n.as_str()) {
            *n = to.as_str().into();
        }
    });
    ty
}

/// Each type that enters an `any P` of the checked `p` ([`States::entered`]).
pub fn entered(p: &Program, names: &Names) -> Vec<Entry> {
    let types = crate::types::decl_map(p);
    let mut out = Vec::new();
    for d in &p.type_decls {
        let (Some(protocol), Type::Union(cases)) = (crate::any::protocol(&d.name), &d.base) else {
            continue;
        };
        let held = cases.iter().filter_map(|c| crate::any::held(c, &types));
        out.extend(held.map(|ty| (names.key(protocol).to_string(), names.carried(ty))));
    }
    out
}

/// The key of the root's binding `name`.
pub fn root_key(name: &str) -> String {
    format!("\0{name}")
}

/// Marks the bindings of the linked `p` that `states` holds.
pub(crate) fn mark(p: &mut Program, states: &States) {
    if states.state.is_empty() {
        return;
    }
    let names = Names::of(p);
    p.entered = (states.entered.iter())
        .map(|(protocol, ty)| {
            let linked = names.linked.get(protocol).unwrap_or(protocol);
            (linked.clone(), names.taken(ty))
        })
        .collect();
    for g in &mut p.globals {
        let Some(s) = states.state.get(names.key(&g.name)) else {
            continue;
        };
        g.held = Some(s.held);
        if let Some(ty) = &s.ty {
            g.ty = Some(names.taken(ty));
        }
    }
}
