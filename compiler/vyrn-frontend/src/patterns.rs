//! Turns the patterns a source writes into the flat `match`es every later pass reads.
//!
//! A written pattern is a [`Pat`]: a variant over patterns, a binder, or
//! alternatives. A [`MatchArm`] tests one variant and binds its payloads, so
//! [`flat`] tells the payloads of nested patterns apart with a `match` on each
//! one's binder: `Some(Circle(r)) => a, None => b` is
//! `Some(@0) => match @0 { Circle(r) => a }, None => b`. The arms are tried in
//! the source's order, and a value is read once.
//!
//! No type is known here and none is needed: a variant's name is unique in its
//! enum, so two patterns test one variant where their last names are equal. The
//! core asks of each `match` this makes whether its arms take every variant, as
//! of one the source wrote. A binder or `_` never stands for the variants a
//! `match` leaves out, so a missing one is refused by name.
//!
//! A body whose alternatives end in several leaves is written at each.

use crate::ast::*;
use std::collections::BTreeSet;

/// A pattern as the source writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Pat {
    /// A variant's name, dotted where a namespace spells it, over its payloads.
    /// The slot starts where the name is spelled.
    Variant(String, Vec<Pat>, Id),
    /// A name for the value, or `_`.
    Bind(Binder),
    /// The patterns between `|`.
    Any(Vec<Pat>),
}

impl Pat {
    /// Returns the pattern an arm tests as it stands: a variant over binders.
    pub fn as_flat(&self) -> Option<Pattern> {
        let Pat::Variant(name, kids, at) = self else {
            return None;
        };
        let binds = kids.iter().map(|k| match k {
            Pat::Bind(b) => Some(b.clone()),
            _ => None,
        });
        Some(Pattern::Variant(
            name.clone(),
            binds.collect::<Option<_>>()?,
            *at,
        ))
    }

    /// Returns the patterns with no alternative that `self` stands for, in order.
    fn alternatives(&self) -> Vec<Pat> {
        match self {
            Pat::Bind(_) => vec![self.clone()],
            Pat::Any(ps) => ps.iter().flat_map(Pat::alternatives).collect(),
            Pat::Variant(name, kids, at) => {
                let mut heads = vec![Vec::new()];
                for k in kids {
                    let ends = k.alternatives();
                    heads = (heads.iter())
                        .flat_map(|h: &Vec<Pat>| {
                            ends.iter().map(|e| [h.clone(), vec![e.clone()]].concat())
                        })
                        .collect();
                }
                (heads.into_iter())
                    .map(|kids| Pat::Variant(name.clone(), kids, *at))
                    .collect()
            }
        }
    }

    /// Adds the names `self` binds to `out`.
    fn names<'p>(&'p self, out: &mut BTreeSet<&'p str>) {
        match self {
            Pat::Bind(b) if b.name == "_" => {}
            Pat::Bind(b) => drop(out.insert(&b.name)),
            Pat::Variant(_, ps, _) | Pat::Any(ps) => ps.iter().for_each(|p| p.names(out)),
        }
    }

    /// Whether `self` holds alternatives.
    pub fn has_alternatives(&self) -> bool {
        match self {
            Pat::Bind(_) => false,
            Pat::Any(_) => true,
            Pat::Variant(_, ps, _) => ps.iter().any(Pat::has_alternatives),
        }
    }

    /// The refusal of `self`, at the name it starts with.
    fn fault(&self, unbound: Option<String>) -> Fault {
        let (at, name) = match self {
            Pat::Variant(name, _, at) => (at.start(), name),
            Pat::Bind(b) => ((b.line, b.col), &b.name),
            Pat::Any(ps) => return ps[0].fault(unbound),
        };
        let width = name.chars().count();
        Fault { at, width, unbound }
    }
}

/// One alternative of an arm on the way to its leaf.
#[derive(Clone)]
struct Row {
    /// The parts of the scrutinee not tested yet, each by the binder that names it
    /// (empty for the scrutinee itself), with the variant it must be.
    tests: Vec<(String, Pat)>,
    alias: Vec<(Binder, String)>,
    /// The arm, or `None` for the `else` of an `if let`, which takes what is left.
    arm: Option<usize>,
    /// The alternative's place among every arm's.
    index: usize,
}

struct Tree<'a> {
    bodies: &'a [ArmBody],
    els: Option<&'a Block>,
    /// Per arm, where it has more than one alternative.
    shared: Vec<Option<Box<Shared>>>,
    reached: Vec<bool>,
    parts: usize,
    line: usize,
}

/// The arms of `arms`, and the `match` they belong to, or of an `if let` with the
/// `else` `els`. `line` is the construct's.
pub fn flat(
    arms: Vec<(Pat, ArmBody)>,
    els: Option<Block>,
    line: usize,
) -> (Vec<MatchArm>, Option<Box<Nest>>) {
    let last = |els| MatchArm::new(Pattern::Other, ArmBody::Block(els));
    if let Some(flat) = arms
        .iter()
        .map(|(p, _)| p.as_flat())
        .collect::<Option<Vec<_>>>()
    {
        let arms =
            (flat.into_iter().zip(arms)).map(|(pattern, (_, body))| MatchArm::new(pattern, body));
        return (arms.chain(els.map(last)).collect(), None);
    }
    let (pats, bodies): (Vec<Pat>, Vec<ArmBody>) = arms.into_iter().unzip();
    let mut rows = Vec::new();
    let mut ends_of: Vec<Pat> = Vec::new();
    let mut shared = Vec::new();
    let mut fault = None;
    for (i, p) in pats.iter().enumerate() {
        let ends = p.alternatives();
        let mut names = BTreeSet::new();
        ends[0].names(&mut names);
        for e in &ends {
            let mut own = BTreeSet::new();
            e.names(&mut own);
            if let Some(name) = names.symmetric_difference(&own).next() {
                fault = fault.or(Some(e.fault(Some(name.to_string()))));
            }
            rows.push(Row {
                tests: vec![(String::new(), e.clone())],
                alias: Vec::new(),
                arm: Some(i),
                index: rows.len(),
            });
            ends_of.push(e.clone());
        }
        shared.push((ends.len() > 1).then(|| {
            let names = names.iter().map(|n| n.to_string()).collect();
            let at = p.fault(None).at;
            Box::new(Shared { at, names })
        }));
    }
    let mut tree = Tree {
        reached: vec![false; rows.len()],
        bodies: &bodies,
        els: els.as_ref(),
        shared,
        parts: 0,
        line,
    };
    if els.is_some() {
        rows.push(Row {
            tests: Vec::new(),
            alias: Vec::new(),
            arm: None,
            index: rows.len(),
        });
    }
    let arms = tree.arms(&rows, "", "@");
    let dead = tree.reached.iter().position(|r| !r);
    let fault = fault.or(dead.map(|i| ends_of[i].fault(None)));
    let nest = Nest {
        fault,
        ..Nest::default()
    };
    (arms, Some(Box::new(nest)))
}

impl Tree<'_> {
    /// The arms of the `match` on `part` that tells `rows` apart there. The first
    /// row tests it. `seen` spells what is known of the scrutinee, a part not tested
    /// yet as its name and `@`.
    fn arms(&mut self, rows: &[Row], part: &str, seen: &str) -> Vec<MatchArm> {
        let test = |r: &Row| match r.tests.iter().find(|(p, _)| p == part) {
            Some((_, Pat::Variant(name, kids, at))) => Some((name.clone(), kids.clone(), *at)),
            _ => None,
        };
        let key = |r: &Row| test(r).map(|(n, k, _)| (last(&n).to_string(), k.len()));
        let mut heads = Vec::new();
        for r in rows {
            if let Some(k) = key(r).filter(|k| !heads.contains(k)) {
                heads.push(k);
            }
        }
        let mut out = Vec::new();
        for head in heads {
            let taken: Vec<&Row> = (rows.iter())
                .filter(|r| key(r).is_none_or(|k| k == head))
                .collect();
            let (name, _, at) = (taken.iter().find_map(|r| test(r))).expect("a row tests the head");
            let mut next: Vec<Row> = taken.iter().map(|r| (*r).clone()).collect();
            let mut binds = Vec::new();
            for i in 0..head.1 {
                let kids: Vec<Option<Pat>> = (taken.iter())
                    .map(|r| test(r).map(|(_, k, _)| k[i].clone()))
                    .collect();
                binds.push(self.payload(&kids, &mut next));
            }
            let slots = binds.iter().map(|b| match b.name.starts_with('@') {
                true => format!("{}@", b.name),
                false => "_".to_string(),
            });
            let slots = slots.collect::<Vec<_>>().join(", ");
            let made = match head.1 {
                0 => head.0,
                _ => format!("{}({slots})", head.0),
            };
            let seen = seen.replacen(&format!("{part}@"), &made, 1);
            for r in &mut next {
                r.tests.retain(|(p, _)| p != part);
            }
            out.push(self.arm(Pattern::Variant(name, binds, at), &next, &seen));
        }
        if self.els.is_some() {
            let rest: Vec<Row> = rows.iter().filter(|r| key(r).is_none()).cloned().collect();
            out.push(self.arm(Pattern::Other, &rest, seen));
        }
        out
    }

    /// The binder of a payload where each row of `next` writes the pattern of `kids`
    /// at its place. It is the source's where every row writes one name and no
    /// `else` may run under it. A made one has each row's name as an alias, so a
    /// body sees its own names alone.
    fn payload(&mut self, kids: &[Option<Pat>], next: &mut [Row]) -> Binder {
        if let (None, Some(Some(Pat::Bind(b)))) = (self.els, kids.first()) {
            let same = |k: &Option<Pat>| matches!(k, Some(Pat::Bind(o)) if o.name == b.name);
            if kids.iter().all(same) {
                return b.clone();
            }
        }
        let name = format!("@{}", self.parts);
        self.parts += 1;
        for (r, k) in next.iter_mut().zip(kids) {
            match k {
                Some(Pat::Bind(b)) if b.name != "_" => r.alias.push((b.clone(), name.clone())),
                Some(p @ Pat::Variant(..)) => r.tests.push((name.clone(), p.clone())),
                _ => {}
            }
        }
        Binder::synthetic(name)
    }

    /// The arm that runs where `rows` are left: the first one's body, or a `match`
    /// on the first part it still tests.
    fn arm(&mut self, pattern: Pattern, rows: &[Row], seen: &str) -> MatchArm {
        let first = &rows[0];
        let Some((part, _)) = first.tests.first() else {
            let Some(arm) = first.arm else {
                let els = self.els.expect("only an `else` has no arm");
                return MatchArm::new(pattern, ArmBody::Block(els.clone()));
            };
            self.reached[first.index] = true;
            return MatchArm {
                pattern,
                alias: first.alias.clone(),
                shared: self.shared[arm].clone(),
                body: self.bodies[arm].clone(),
            };
        };
        let arms = self.arms(rows, part, seen);
        let nested = Expr::Match {
            id: Id::NEW,
            scrutinee: Box::new(Expr::var(part.clone(), self.line)),
            stmt_pos: self.els.is_some(),
            nest: Some(Box::new(Nest {
                within: Some(within(seen, part)),
                ..Nest::default()
            })),
            arms,
            line: self.line,
        };
        let body = match self.els {
            None => ArmBody::Expr(nested),
            Some(_) => ArmBody::Block(Block {
                id: Id::NEW,
                stmts: vec![Stmt::expr(nested)],
            }),
        };
        MatchArm::new(pattern, body)
    }
}

/// The pattern `seen` spells around `part`, `{}` in its place and `_` in that of
/// every other part not tested yet.
fn within(seen: &str, part: &str) -> String {
    let seen = seen.replacen(&format!("{part}@"), "{}", 1);
    let mut parts = seen.split('@');
    let mut out = parts.next().unwrap_or_default().to_string();
    while let (Some(_), Some(after)) = (parts.next(), parts.next()) {
        out.push('_');
        out.push_str(after);
    }
    out
}

/// The variant a dotted name ends in.
fn last(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
