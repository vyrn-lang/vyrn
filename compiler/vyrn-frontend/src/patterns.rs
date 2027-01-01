//! Turns the patterns a source writes into the flat `match`es every later pass reads.
//!
//! A written pattern is a [`Pat`]: a variant over patterns, a binder, or
//! alternatives. A [`MatchArm`] tests one variant and binds its payloads, so
//! [`Arms::finish`] tells the payloads of nested patterns apart with a `match` on each
//! one's binder: `Some(Circle(r)) => a, None => b` is
//! `Some(@0) => match @0 { Circle(r) => a }, None => b`. The arms are tried in
//! the source's order, and a value is read once.
//!
//! No type is known here and none is needed: a variant's name is unique in its
//! enum, so two patterns test one variant where their last names are equal, and
//! `a.Dup` and `b.Dup` are the records of two modules that one union holds. The
//! core asks of each `match` this makes whether its arms take every variant, as
//! of one the source wrote. A binder or `_` never stands for the variants a
//! `match` leaves out, so a missing one is refused by name.
//!
//! A body whose alternatives end in several leaves is written at each. Payloads
//! multiply: `W(A | B, A | B)` stands for four cases, and two arms that each name a
//! payload the other leaves open meet in a leaf more. So the cases are counted, a
//! nested `match` that a copied body holds with every copy, and past [`CASES`] the
//! arms are refused and not written.

use crate::ast::*;
use std::collections::BTreeSet;

/// The most cases the patterns of one `match` may stand for.
///
/// Every later pass reads the leaves, so this bounds what a line of source costs
/// them: a `match` at the limit checks in 0.1 s.
pub const CASES: usize = 1024;

/// A pattern as the source writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Pat {
    /// A variant's name, dotted where a namespace spells it, over its payloads.
    /// The slot starts where the name is spelled.
    Variant(String, Vec<Pat>, Id),
    /// A record's name over the fields it reads, each with its pattern.
    Fields(String, Vec<(String, Pat)>, Id),
    /// A constant the value equals, or a range of them. The slot starts where it
    /// is spelled.
    Literal(Values, Id),
    /// A name for the value, or `_`.
    Bind(Binder),
    /// The patterns between `|`.
    Any(Vec<Pat>),
}

/// The pattern of one arm.
#[derive(Debug)]
pub enum Written {
    /// A variant over binders, which an arm tests as it stands.
    Flat(String, Vec<Binder>, Id),
    Nested(Pat),
}

impl Written {
    pub fn into_pat(self) -> Pat {
        match self {
            Written::Flat(name, binds, at) => {
                Pat::Variant(name, binds.into_iter().map(Pat::Bind).collect(), at)
            }
            Written::Nested(p) => p,
        }
    }

    /// The variant it names, with how many payloads it writes; `None` for
    /// alternatives.
    pub fn variant(&self) -> Option<(&str, usize)> {
        match self {
            Written::Flat(name, binds, _) => Some((name, binds.len())),
            Written::Nested(Pat::Variant(name, kids, _)) => Some((name, kids.len())),
            Written::Nested(Pat::Fields(name, kids, _)) => Some((name, kids.len())),
            Written::Nested(_) => None,
        }
    }

    /// The refusal of the first name it binds twice, or of a range with no value.
    pub fn fault(&self) -> Option<Fault> {
        let mut seen = Vec::new();
        let again = match self {
            Written::Flat(_, binds, _) => binds.iter().find(|b| b.again(&mut seen)),
            Written::Nested(p) => p.again(&mut seen),
        };
        let twice = again.map(|b| Pat::Bind(b.clone()).fault(Why::Twice(b.name.clone())));
        twice.or_else(|| match self {
            Written::Flat(..) => None,
            Written::Nested(p) => p.empty().map(|p| p.fault(Why::Empty)),
        })
    }

    /// Whether it holds alternatives.
    pub fn has_alternatives(&self) -> bool {
        matches!(self, Written::Nested(p) if p.has_alternatives())
    }
}

/// The arms of a `match` as they are read. They are the flat `match`'s own until
/// one is nested, so a `match` with none costs what its arms do.
pub struct Arms {
    flat: Vec<MatchArm>,
    nested: Vec<(Pat, ArmBody)>,
    /// How many cases each body holds, up to the last that holds one.
    inner: Vec<usize>,
    /// The refusal of the first pattern that has one alone.
    fault: Option<Fault>,
}

impl Arms {
    pub fn with_capacity(arms: usize) -> Arms {
        Arms {
            flat: Vec::with_capacity(arms),
            nested: Vec::new(),
            inner: Vec::new(),
            fault: None,
        }
    }

    /// Adds an arm whose body holds `cases` cases.
    pub fn push(&mut self, pattern: Written, body: ArmBody, cases: usize) {
        self.holds(self.flat.len() + self.nested.len(), cases);
        self.fault = self.fault.take().or_else(|| pattern.fault());
        match pattern {
            Written::Flat(name, binds, at) if self.nested.is_empty() => {
                let pattern = Pattern::Variant(name, binds, at);
                self.flat.push(MatchArm::new(pattern, body));
            }
            p => {
                for a in self.flat.drain(..) {
                    let Pattern::Variant(name, binds, at) = a.pattern else {
                        unreachable!("a written arm tests a variant");
                    };
                    let pat = Written::Flat(name, binds, at).into_pat();
                    self.nested.push((pat, a.body));
                }
                self.nested.push((p.into_pat(), body));
            }
        }
    }

    fn holds(&mut self, body: usize, cases: usize) {
        if cases > 0 {
            self.inner.resize(body, 0);
            self.inner.push(cases);
        }
    }

    /// The arms, and the `match` they belong to, or of an `if let` with the `else`
    /// `els` and the cases it holds. `line` is the construct's, and `cases` the
    /// count this construct adds to.
    pub fn finish(
        mut self,
        els: Option<(Block, usize)>,
        line: usize,
        cases: &mut usize,
    ) -> (Vec<MatchArm>, Option<Box<Nest>>) {
        // Literals and `_` are read as nested ones, and tested as they stand.
        let stands = |(p, _): &(Pat, ArmBody)| p.as_flat();
        if let Some(flat) = self.nested.iter().map(stands).collect::<Option<Vec<_>>>() {
            let bodies = self.nested.drain(..).map(|(_, b)| b);
            (self.flat).extend(
                flat.into_iter()
                    .zip(bodies)
                    .map(|(p, b)| MatchArm::new(p, b)),
            );
            self.flat.extend(els.map(|(b, _)| last_arm(b)));
            let nest = self.fault.map(|fault| {
                Box::new(Nest {
                    fault: Some(fault),
                    ..Nest::default()
                })
            });
            return (self.flat, nest);
        }
        let bodies = self.nested.len();
        self.holds(bodies, els.as_ref().map_or(0, |e| e.1));
        self.inner.resize(bodies + 1, 0);
        let (arms, mut nest) = flat(self.nested, els.map(|e| e.0), &self.inner, line, cases);
        if let (Some(n), Some(fault)) = (&mut nest, self.fault) {
            n.fault = Some(fault);
        }
        (arms, nest)
    }
}

/// The arm of an `else`.
fn last_arm(els: Block) -> MatchArm {
    MatchArm::new(Pattern::Other, ArmBody::Block(els))
}

impl Pat {
    /// How many patterns [`Pat::alternatives`] returns.
    fn count(&self) -> u128 {
        match self {
            Pat::Bind(_) | Pat::Literal(..) => 1,
            Pat::Any(ps) => (ps.iter()).fold(0, |n, p| n.saturating_add(p.count())),
            Pat::Variant(_, ps, _) => (ps.iter()).fold(1, |n, p| n.saturating_mul(p.count())),
            Pat::Fields(_, ps, _) => (ps.iter()).fold(1, |n, (_, p)| n.saturating_mul(p.count())),
        }
    }

    /// Returns the pattern an arm tests as it stands: a variant over binders,
    /// literals, or `_`.
    pub fn as_flat(&self) -> Option<Pattern> {
        let bind = |p: &Pat| match p {
            Pat::Bind(b) => Some(b.clone()),
            _ => None,
        };
        let (name, kids, at) = match self {
            Pat::Variant(name, kids, at) => (name, kids, at),
            Pat::Fields(name, kids, at) => {
                let binds = kids.iter().map(|(_, k)| bind(k)).collect::<Option<_>>()?;
                return Some(fields(name, kids.iter().map(|(f, _)| f), binds, *at));
            }
            Pat::Literal(l, at) => return Some(Pattern::Literals(vec![l.clone()], *at)),
            Pat::Bind(b) => return (b.name == "_").then_some(Pattern::Wild(b.id)),
            Pat::Any(ps) => {
                let mut all = Vec::new();
                for p in ps {
                    let Pat::Literal(l, _) = p else { return None };
                    all.push(l.clone());
                }
                let Pat::Literal(_, at) = &ps[0] else {
                    return None;
                };
                return Some(Pattern::Literals(all, *at));
            }
        };
        let binds = kids.iter().map(bind).collect::<Option<_>>()?;
        Some(Pattern::Variant(name.clone(), binds, *at))
    }

    /// Returns the patterns with no alternative that `self` stands for, in order.
    fn alternatives(&self) -> Vec<Pat> {
        match self {
            Pat::Bind(_) | Pat::Literal(..) => vec![self.clone()],
            Pat::Any(ps) => ps.iter().flat_map(Pat::alternatives).collect(),
            Pat::Variant(name, kids, at) => (product(kids.iter()).into_iter())
                .map(|kids| Pat::Variant(name.clone(), kids, *at))
                .collect(),
            Pat::Fields(name, kids, at) => (product(kids.iter().map(|(_, k)| k)).into_iter())
                .map(|ends| {
                    let kids = kids.iter().map(|(f, _)| f.clone()).zip(ends).collect();
                    Pat::Fields(name.clone(), kids, *at)
                })
                .collect(),
        }
    }

    /// Adds the names `self` binds to `out`.
    fn names<'p>(&'p self, out: &mut BTreeSet<&'p str>) {
        match self {
            Pat::Literal(..) => {}
            Pat::Bind(b) if b.name == "_" => {}
            Pat::Bind(b) => drop(out.insert(&b.name)),
            Pat::Variant(_, ps, _) | Pat::Any(ps) => ps.iter().for_each(|p| p.names(out)),
            Pat::Fields(_, ps, _) => ps.iter().for_each(|(_, p)| p.names(out)),
        }
    }

    /// The first binder whose name is in `seen`, which gains the names before it. An
    /// alternative binds the names of the others, so the first stands for all.
    fn again<'p>(&'p self, seen: &mut Vec<&'p str>) -> Option<&'p Binder> {
        match self {
            Pat::Literal(..) => None,
            Pat::Bind(b) => b.again(seen).then_some(b),
            Pat::Variant(_, ps, _) => ps.iter().find_map(|p| p.again(seen)),
            Pat::Fields(_, ps, _) => ps.iter().find_map(|(_, p)| p.again(seen)),
            Pat::Any(ps) => ps[0].again(seen),
        }
    }

    /// The first range with no value.
    fn empty(&self) -> Option<&Pat> {
        match self {
            Pat::Literal(Values::Range(lo, hi), _) => (lo > hi).then_some(self),
            Pat::Bind(_) | Pat::Literal(..) => None,
            Pat::Variant(_, ps, _) | Pat::Any(ps) => ps.iter().find_map(Pat::empty),
            Pat::Fields(_, ps, _) => ps.iter().find_map(|(_, p)| p.empty()),
        }
    }

    /// Whether `self` holds alternatives.
    pub fn has_alternatives(&self) -> bool {
        match self {
            Pat::Bind(_) | Pat::Literal(..) => false,
            Pat::Any(_) => true,
            Pat::Variant(_, ps, _) => ps.iter().any(Pat::has_alternatives),
            Pat::Fields(_, ps, _) => ps.iter().any(|(_, p)| p.has_alternatives()),
        }
    }

    /// The refusal of `self`, at the name it starts with.
    fn fault(&self, why: Why) -> Fault {
        let (at, name) = match self {
            Pat::Variant(name, _, at) if name == TUPLE => (at.start(), &"(".to_string()),
            Pat::Variant(name, _, at) | Pat::Fields(name, _, at) => (at.start(), name),
            Pat::Literal(l, at) => (at.start(), &l.to_string()),
            Pat::Bind(b) => ((b.line, b.col), &b.name),
            Pat::Any(ps) => return ps[0].fault(why),
        };
        let width = name.chars().count();
        Fault { at, width, why }
    }
}

impl Binder {
    /// Whether `seen` holds the name; it gains one that it does not.
    fn again<'b>(&'b self, seen: &mut Vec<&'b str>) -> bool {
        let named = self.name != "_";
        if named && seen.contains(&self.name.as_str()) {
            return true;
        }
        seen.extend(named.then_some(self.name.as_str()));
        false
    }
}

/// Every choice of one alternative of each of `kids`, in order.
fn product<'p>(kids: impl Iterator<Item = &'p Pat>) -> Vec<Vec<Pat>> {
    let mut all = vec![Vec::new()];
    for k in kids {
        let ends = k.alternatives();
        all = (all.iter())
            .flat_map(|h: &Vec<Pat>| ends.iter().map(|e| [h.clone(), vec![e.clone()]].concat()))
            .collect();
    }
    all
}

/// The pattern of `name` that binds each of `fields` by the binder at its place.
fn fields<'p>(
    name: &str,
    fields: impl Iterator<Item = &'p String>,
    binds: Vec<Binder>,
    at: Id,
) -> Pattern {
    Pattern::Fields(Box::new(FieldPattern {
        name: name.to_string(),
        fields: fields.cloned().collect(),
        binds,
        at,
    }))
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

/// What a row tests a part for: two rows go on together where theirs are equal.
#[derive(Clone)]
enum Head {
    /// A variant's name, and how many payloads it is written over.
    Variant(String, usize),
    /// A record's name, whose rows each name the fields they read.
    Fields(String),
    Literal(Values),
    /// Runs of integers whose rows are the same, where a row names a range.
    Runs(Vec<Values>),
}

impl Head {
    /// Whether a row that tests for `row` goes on under `self`.
    fn takes(&self, row: &Head) -> bool {
        match (self, row) {
            (Head::Runs(runs), Head::Literal(r)) => r.covers(&runs[0]),
            _ => self == row,
        }
    }
}

/// The heads of rows that test for `tests`, where a range may hold a part of
/// another: the integers between two ends go to the same rows, and the runs that
/// go to the same rows are one head. The heads stand in the order of their first row.
fn cells(tests: &[Values]) -> Vec<Head> {
    let spans: Vec<(i128, i128)> = tests.iter().filter_map(Values::span).collect();
    let mut cuts: Vec<i128> = spans.iter().flat_map(|(lo, hi)| [*lo, hi + 1]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut cells: Vec<(Vec<usize>, Vec<Values>)> = Vec::new();
    for w in cuts.windows(2) {
        let run = Values::range(w[0], w[1] - 1);
        let rows: Vec<usize> = (0..tests.len())
            .filter(|i| tests[*i].covers(&run))
            .collect();
        match cells.iter_mut().find(|(r, _)| *r == rows) {
            _ if rows.is_empty() => {}
            Some((_, runs)) => runs.push(run),
            None => cells.push((rows, vec![run])),
        }
    }
    cells.sort_by(|a, b| a.0.cmp(&b.0));
    cells
        .into_iter()
        .map(|(_, runs)| Head::Runs(runs))
        .collect()
}

/// `a.Dup` and `b.Dup` are records of two modules; a bare `Dup` beside one of
/// them is the same as it.
impl PartialEq for Head {
    fn eq(&self, other: &Head) -> bool {
        let bare = |s: &str| !s.contains('.');
        let same = |a: &str, b: &str| a == b || last(a) == last(b) && (bare(a) || bare(b));
        match (self, other) {
            (Head::Variant(a, n), Head::Variant(b, m)) => n == m && same(a, b),
            (Head::Fields(a), Head::Fields(b)) => same(a, b),
            (Head::Literal(a), Head::Literal(b)) => a == b,
            _ => false,
        }
    }
}

struct Tree<'a> {
    bodies: &'a [ArmBody],
    els: Option<&'a Block>,
    /// The cases inside each body, the `else` last, and the leaves it is written at.
    inner: &'a [usize],
    leaves: Vec<usize>,
    /// The cases so far: a leaf, and what a copied body holds. The first copy
    /// counts with the second, so a body written once costs its leaf alone.
    cases: usize,
    /// Per arm, where it has more than one alternative.
    shared: Vec<Option<Box<Shared>>>,
    reached: Vec<bool>,
    parts: usize,
    line: usize,
}

/// What [`Arms::finish`] returns of arms with a nested pattern. `inner` is how many
/// cases each body holds, the `else` last.
fn flat(
    arms: Vec<(Pat, ArmBody)>,
    els: Option<Block>,
    inner: &[usize],
    line: usize,
    cases: &mut usize,
) -> (Vec<MatchArm>, Option<Box<Nest>>) {
    let (pats, bodies): (Vec<Pat>, Vec<ArmBody>) = arms.into_iter().unzip();
    let over = |count: String, els: Option<Block>| {
        let fault = Some(pats[0].fault(Why::Cases(count)));
        let nest = Nest {
            fault,
            ..Nest::default()
        };
        (
            els.map(last_arm).into_iter().collect(),
            Some(Box::new(nest)),
        )
    };
    let count = (pats.iter()).fold(0u128, |n, p| n.saturating_add(p.count()));
    if count > CASES as u128 {
        return over(count.to_string(), els);
    }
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
                fault = fault.or(Some(e.fault(Why::Unbound(name.to_string()))));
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
            let at = p.fault(Why::Unreached).at;
            Box::new(Shared { at, names })
        }));
    }
    let mut tree = Tree {
        reached: vec![false; rows.len()],
        bodies: &bodies,
        els: els.as_ref(),
        inner,
        leaves: vec![0; inner.len()],
        cases: 0,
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
    if tree.cases > CASES {
        return over(format!("more than {CASES}"), els);
    }
    *cases += tree.cases;
    let dead = tree.reached.iter().position(|r| !r);
    let fault = fault.or(dead.map(|i| ends_of[i].fault(Why::Unreached)));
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
        let test = |r: &Row| (r.tests.iter().find(|(p, _)| p == part)).map(|(_, p)| p.clone());
        let key = |r: &Row| match r.tests.iter().find(|(p, _)| p == part)? {
            (_, Pat::Variant(n, k, _)) => Some(Head::Variant(n.to_string(), k.len())),
            (_, Pat::Fields(n, ..)) => Some(Head::Fields(n.to_string())),
            (_, Pat::Literal(l, _)) => Some(Head::Literal(l.clone())),
            _ => None,
        };
        let mut heads = Vec::new();
        for r in rows {
            if let Some(k) = key(r).filter(|k| !heads.contains(k)) {
                heads.push(k);
            }
        }
        if (heads.iter()).any(|h| matches!(h, Head::Literal(Values::Range(..)))) {
            let one = |h: Head| match h {
                Head::Literal(l) => Some(l),
                _ => None,
            };
            heads = cells(&heads.into_iter().filter_map(one).collect::<Vec<_>>());
        }
        // The values a literal leaves over are the rows' that name none. An
        // enum's variants can be listed, so there a row stands under each.
        let open = heads
            .iter()
            .any(|h| matches!(h, Head::Literal(_) | Head::Runs(_)));
        let mut out = Vec::new();
        for head in heads {
            let taken: Vec<&Row> = (rows.iter())
                .filter(|r| key(r).is_none_or(|k| head.takes(&k)))
                .collect();
            let first = (taken.iter().find_map(|r| test(r))).expect("a row tests the head");
            let mut next: Vec<Row> = taken.iter().map(|r| (*r).clone()).collect();
            let slot = |b: &Binder| match b.name.starts_with('@') {
                true => format!("{}@", b.name),
                false => "_".to_string(),
            };
            let (made, pattern) = match first {
                Pat::Variant(name, kids, at) => {
                    let mut binds = Vec::new();
                    for i in 0..kids.len() {
                        let kid = |r: &&Row| match test(r)? {
                            Pat::Variant(_, k, _) => Some(k[i].clone()),
                            _ => None,
                        };
                        let kids: Vec<Option<Pat>> = taken.iter().map(kid).collect();
                        binds.push(self.payload(&kids, &mut next));
                    }
                    let slots = binds.iter().map(slot).collect::<Vec<_>>().join(", ");
                    let made = match binds.is_empty() {
                        true => last(&name).to_string(),
                        false if name == TUPLE => format!("({slots})"),
                        false => format!("{}({slots})", last(&name)),
                    };
                    (made, Pattern::Variant(name, binds, at))
                }
                Pat::Fields(name, _, at) => {
                    // The fields any row reads: one it leaves out is any value.
                    let reads = |r: &&Row| match test(r) {
                        Some(Pat::Fields(_, k, _)) => k,
                        _ => Vec::new(),
                    };
                    let rows: Vec<Vec<(String, Pat)>> = taken.iter().map(reads).collect();
                    let mut read: Vec<&String> = Vec::new();
                    for (f, _) in rows.iter().flatten() {
                        if !read.contains(&f) {
                            read.push(f);
                        }
                    }
                    let mut binds = Vec::new();
                    for f in &read {
                        let kid = |r: &Vec<(String, Pat)>| {
                            r.iter().find(|(g, _)| g == *f).map(|(_, k)| k.clone())
                        };
                        let kids: Vec<Option<Pat>> = rows.iter().map(kid).collect();
                        binds.push(self.payload(&kids, &mut next));
                    }
                    let slots = read.iter().zip(&binds);
                    let slots = slots.map(|(f, b)| format!("{f}: {}", slot(b)));
                    let slots = slots.collect::<Vec<_>>().join(", ");
                    let made = format!("{} {{ {slots} }}", last(&name));
                    (made, fields(&name, read.into_iter(), binds, at))
                }
                Pat::Literal(_, at) => {
                    let ls = match head {
                        Head::Literal(l) => vec![l],
                        Head::Runs(runs) => runs,
                        _ => unreachable!("a literal's head is one"),
                    };
                    (spelled(&ls), Pattern::Literals(ls, at))
                }
                Pat::Bind(_) | Pat::Any(_) => unreachable!("a row's test has a head"),
            };
            let seen = seen.replacen(&format!("{part}@"), &made, 1);
            for r in &mut next {
                r.tests.retain(|(p, _)| p != part);
            }
            out.push(self.arm(pattern, &next, &seen));
        }
        let rest: Vec<Row> = rows.iter().filter(|r| key(r).is_none()).cloned().collect();
        if self.els.is_some() || open && !rest.is_empty() {
            let last = match self.els {
                Some(_) => Pattern::Other,
                None => Pattern::Wild(Id::NEW),
            };
            out.push(self.arm(last, &rest, seen));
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
        let any = |k: &Option<Pat>| match k {
            Some(Pat::Bind(b)) => b.name == "_",
            _ => k.is_none(),
        };
        if kids.iter().all(any) {
            return Binder::synthetic("_");
        }
        let name = format!("@{}", self.parts);
        self.parts += 1;
        for (r, k) in next.iter_mut().zip(kids) {
            match k {
                Some(Pat::Bind(b)) if b.name != "_" => r.alias.push((b.clone(), name.clone())),
                Some(p @ (Pat::Variant(..) | Pat::Fields(..) | Pat::Literal(..))) => {
                    r.tests.push((name.clone(), p.clone()))
                }
                _ => {}
            }
        }
        Binder::synthetic(name)
    }

    /// The arm that runs where `rows` are left: the first one's body, or a `match`
    /// on the first part it still tests.
    fn arm(&mut self, pattern: Pattern, rows: &[Row], seen: &str) -> MatchArm {
        let first = &rows[0];
        if self.cases > CASES {
            let stmts = Vec::new();
            return MatchArm::new(pattern, ArmBody::Block(Block { id: Id::NEW, stmts }));
        }
        let Some((part, _)) = first.tests.first() else {
            let body = first.arm.unwrap_or(self.bodies.len());
            let copies = [0, 2, 1][self.leaves[body].min(2)];
            self.leaves[body] += 1;
            self.cases += 1 + copies * self.inner[body];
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

/// The constants of one arm as source spells them.
pub fn spelled(ls: &[Values]) -> String {
    match ls {
        [l] => l.to_string(),
        _ => (ls.iter().map(Values::to_string).collect::<Vec<_>>()).join(" | "),
    }
}

/// The variant a dotted name ends in.
fn last(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
