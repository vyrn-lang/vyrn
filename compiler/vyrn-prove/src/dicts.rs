//! The arithmetic a type's impls give, found once per type.

use super::*;

/// A type's arithmetic: its `+`, `*` and numbers, each by the type's own
/// impl or its bound, and its universe.
#[derive(Clone, Copy)]
pub(super) struct Ops {
    pub(super) ty: ExprId,
    pub(super) level: LevelId,
    pub(super) add: ExprId,
    pub(super) mul: ExprId,
    /// Its `-`, where it proves std/logic/arithmetic's `Ring`.
    pub(super) sub: Option<ExprId>,
    pub(super) literal: ExprId,
}

/// An operation of a type `ring` and `omega` read.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Op {
    Plus,
    Minus,
    Times,
}

/// A value over the atoms: the `std.logic.arithmetic.Term` it is, or where it has a
/// difference the `Term` it adds, its `std.logic.arithmetic.Signed` and the `Term` it
/// takes away.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub(super) up: ExprId,
    pub(super) minus: Option<(ExprId, ExprId)>,
}

/// A side of an equation or an order, and the same sum as a row.
pub(super) type Side = (Shape, Sum);

/// A parameter a constant takes by the bound of its type parameter `of`: the
/// `at`th of its parameters is that type's `member`, a member of the protocol
/// at the kernel path `protocol` or the proof of its theorem.
#[derive(Clone)]
pub struct Given {
    pub at: usize,
    pub of: usize,
    pub protocol: Name,
    pub member: Name,
}

/// What each constant takes by its bounds, and the constant each type has
/// for each protocol's member and theorem.
#[derive(Default)]
pub struct Dicts {
    pub takes: std::collections::HashMap<Name, Vec<Given>>,
    pub have: std::collections::HashMap<(Name, Name, Name), Name>,
    /// The types whose entries [`Dicts::read`] added, once it added the lists.
    read: Option<Vec<Name>>,
}

/// std/logic/arithmetic's theorems that `ring` and `omega` apply by name.
pub const APPLIED: [&str; 14] = [
    "ringOf",
    "differenceOf",
    "orderOf",
    "raisedOf",
    "loweredOf",
    "atMostOf",
    "atLeastOf",
    "nextOf",
    "beforeOf",
    "meetOf",
    "trueOf",
    "falseOf",
    "notTrueOf",
    "notFalseOf",
];

impl Dicts {
    /// What `ring` and `omega` read of these entries, which [`Dicts::read`]
    /// reads back: `takes` for each entry of a list, closed by `by` and the
    /// theorems that share it, then `type` and a `has` for each member and law
    /// that type gives.
    pub fn text(&self, st: &Store) -> String {
        let mut types = std::collections::BTreeMap::<_, Vec<String>>::new();
        for ((ty, p, m), n) in &self.have {
            let [ty, p, m, n] = [ty, p, m, n].map(|n| st.show_name(*n));
            let has = types.entry(ty).or_default();
            has.push(format!("has {p} {m} {n}\n"));
        }
        let mut lists: std::collections::BTreeMap<_, Vec<String>> = Default::default();
        for (n, gs) in &self.takes {
            let n = st.show_name(*n);
            let name = n.strip_prefix(vyrn_logic::ARITH);
            if !name.is_some_and(|m| APPLIED.contains(&m.trim_start_matches('.'))) {
                continue;
            }
            let mut list = String::new();
            for g in gs {
                let (p, m) = (st.show_name(g.protocol), st.show_name(g.member));
                list.push_str(&format!("takes {} {} {p} {m}\n", g.at, g.of));
            }
            lists.entry(list).or_default().push(n);
        }
        let mut out = String::new();
        for (list, mut names) in lists {
            names.sort();
            out.push_str(&format!("{list}by {}\n", names.join(" ")));
        }
        for (ty, mut has) in types {
            has.sort();
            out.push_str(&format!("type {ty}\n{}", has.concat()));
        }
        out
    }

    /// Adds the entries `text` holds that no earlier call added, those of a
    /// type only where `named` says a theorem names it: a program pays for no
    /// type it does not use. `None` where a line is none.
    pub fn read(&mut self, text: &str, st: &mut Store, named: impl Fn(Name) -> bool) -> Option<()> {
        let listed = self.read.is_some();
        let mut read = self.read.take().unwrap_or_default();
        let mut list: Vec<Given> = Vec::new();
        let mut of = None;
        for line in text.lines() {
            let mut ws = line.split(' ');
            let mut word = || ws.next();
            match word()? {
                "takes" | "by" if listed => {}
                "takes" => list.push(Given {
                    at: word()?.parse().ok()?,
                    of: word()?.parse().ok()?,
                    protocol: st.name(word()?),
                    member: st.name(word()?),
                }),
                "by" => {
                    for n in ws {
                        self.takes.insert(st.name(n), list.clone());
                    }
                    list.clear();
                }
                "type" => {
                    let ty = st.name(word()?);
                    of = Some(ty).filter(|ty| named(*ty) && !read.contains(ty));
                    read.extend(of);
                }
                "has" => {
                    let Some(ty) = of else { continue };
                    let key = (ty, st.name(word()?), st.name(word()?));
                    let n = st.name(word()?);
                    self.have.insert(key, n);
                }
                _ => return None,
            }
        }
        self.read = Some(read);
        Some(())
    }
}
