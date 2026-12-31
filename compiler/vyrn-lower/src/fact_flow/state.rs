//! What holds at one point of a body, and what a write, a copy and a branch do to it.

use super::*;

/// A term of an order atom: a value's name, the last element of an array
/// name, or the element an `Option` a [`Flow::Truncate`] bound holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Term {
    Val(Name),
    Last(Name),
    Taken(Name),
}

impl Term {
    pub(crate) fn names(self, n: Name) -> bool {
        self.names_any(&|m| m == n)
    }

    /// Whether the term's name is one `f` picks.
    pub(crate) fn names_any(self, f: &dyn Fn(Name) -> bool) -> bool {
        match self {
            Term::Val(m) | Term::Last(m) | Term::Taken(m) => f(m),
        }
    }
}

/// `lo <= hi`, or `lo < hi` where `strict`, under the canonical order
/// `order` ([`Judge::atom`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Atom {
    pub(crate) lo: Term,
    pub(crate) hi: Term,
    pub(crate) strict: bool,
    pub(crate) order: usize,
}

/// A fact an array holds: the order predicate [`Laws::words`] holds at
/// `word`, at the order `order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Held {
    pub(crate) word: usize,
    pub(crate) order: usize,
}

/// The kind of row that dropped a fact, for a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Write {
    Push,
    Store,
    Call,
}

impl Write {
    pub(super) fn word(self) -> &'static str {
        match self {
            Write::Push => "push",
            Write::Store => "store",
            Write::Call => "call",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct State {
    pub(crate) dead: bool,
    pub(crate) held: BTreeMap<Name, BTreeSet<Held>>,
    /// Arrays known empty: each atom about the last element of one holds.
    pub(crate) empty: BTreeSet<Name>,
    /// Arrays known to hold at most one element, a superset of `empty`: each
    /// holds every fact.
    pub(crate) single: BTreeSet<Name>,
    /// Arrays known nonempty: a chain of atoms passes through the last
    /// element of one, never of an array that may be empty.
    pub(crate) full: BTreeSet<Name>,
    pub(crate) atoms: BTreeSet<Atom>,
    /// Per Bool name, the atoms its truth and its falsehood give.
    pub(crate) conds: BTreeMap<Name, [Vec<Atom>; 2]>,
    /// Per Bool name and answer, the facts of arrays that answer gives: of the
    /// call of an order predicate its truth, and of a test joined by `&&` or
    /// `||` what each part says ([`Walk::told`]).
    pub(crate) tells: BTreeMap<(Name, bool), BTreeSet<(Name, Held)>>,
    /// Per Bool name bound to `!c`, the name `c`: a branch on one is a branch
    /// on the other with its sides exchanged.
    pub(crate) nots: BTreeMap<Name, Name>,
    /// The Bool names bound to a literal, which the short side of `&&` or
    /// `||` binds.
    pub(crate) bools: BTreeMap<Name, bool>,
    /// Per `Option` name a [`Flow::Truncate`] bound, the array it shortened,
    /// the tag of `Some`, and whether the array was known empty, so `Some`
    /// is dead.
    pub(crate) taken: BTreeMap<Name, (Name, u64, bool)>,
    /// Per array, the row that last dropped one of its facts, and its line.
    pub(super) lost: BTreeMap<Name, (Write, usize)>,
    /// The opaque atoms that hold, over the body's names.
    pub(super) opaque: Vec<Opaque>,
    /// Each frame of the body's own result clause that keeps every key
    /// (`forall j: K, f(s, j) == f(old(s), j)`) and still holds here: its
    /// atom over the body's names, and the position of the key.
    pub(super) same: Vec<(Opaque, usize)>,
    /// What holds of every element of an array: the atom with the array where
    /// an element goes, and that argument's position. A read of an element
    /// states the atom of the element.
    pub(super) each: Vec<(Opaque, usize)>,
    /// The name each name is another name of (`let n = m`, as a `for` over
    /// `m` binds), while neither is written.
    pub(super) alias: BTreeMap<Name, Name>,
    /// The parameters that hold their value of the entry.
    pub(super) entry: BTreeSet<Name>,
    /// Each array that has every key of an atom as an element: `forall j,
    /// atom(j) ==> any(i in 0..xs.length, xs[i] == j)`.
    pub(super) covers: Vec<(Keyed, Name)>,
    /// What holds of every element of an array a loop over it has read
    /// before the turn, as [`State::each`] states it of every element.
    pub(super) seen: Vec<(Opaque, usize)>,
    /// What holds at each key where an atom of the parameters' values at the
    /// entry holds: `forall j, from(j) ==> to(j)`.
    pub(super) carried: Vec<(Keyed, Keyed)>,
    /// Whether an opaque atom that holds here is false, so the row never
    /// runs: a join takes the opaque atoms of the other side alone.
    pub(super) void: bool,
    /// Each opaque atom a write dropped and nothing stated again, with the
    /// row and its line: a use that needs it is refused there.
    pub(super) broken: Vec<(Opaque, Write, usize)>,
    /// Per Bool name a call of a declared function bound, the opaque atoms
    /// its truth and its falsehood give.
    pub(super) said: BTreeMap<Name, [Vec<Opaque>; 2]>,
    /// Per name a call of a declared function bound to an enum, the opaque
    /// atoms its clause states on each variant (`value == C(y) ==> q`), by
    /// the variant's name, which the arm that binds the variant holds.
    pub(super) variants: BTreeMap<Name, BTreeMap<String, Vec<Opaque>>>,
}

impl State {
    pub(super) fn dead() -> State {
        State {
            dead: true,
            ..State::default()
        }
    }

    /// Forgets everything about `n`, which the row rebinds.
    pub(super) fn kill(&mut self, n: Name) {
        self.held.remove(&n);
        self.empty.remove(&n);
        self.single.remove(&n);
        self.full.remove(&n);
        self.atoms.retain(|a| !a.lo.names(n) && !a.hi.names(n));
        self.conds.remove(&n);
        let about = |c: &[Atom]| c.iter().any(|a| a.lo.names(n) || a.hi.names(n));
        self.conds.retain(|_, [yes, no]| !about(yes) && !about(no));
        self.tells.retain(|(c, _), _| *c != n);
        self.untell(n);
        self.nots.retain(|c, of| *c != n && *of != n);
        self.bools.remove(&n);
        self.taken.retain(|t, (xs, _, _)| *t != n && *xs != n);
        self.lost.remove(&n);
        self.forget(n);
        self.broken.retain(|(o, _, _)| !o.reads(n));
        self.said.remove(&n);
        self.variants.remove(&n);
    }

    /// Drops what an answer gives of the array `n`.
    pub(super) fn untell(&mut self, n: Name) {
        self.tells.retain(|_, facts| {
            facts.retain(|(xs, _)| *xs != n);
            !facts.is_empty()
        });
    }

    /// Drops every opaque atom that reads `n`.
    fn forget(&mut self, n: Name) {
        self.opaque.retain(|o| !o.reads(n));
        self.same.retain(|(o, _)| !o.reads(n));
        self.each.retain(|(o, _)| !o.reads(n));
        self.alias.retain(|a, b| *a != n && *b != n);
        self.entry.remove(&n);
        self.covers.retain(|(k, xs)| !k.atom.reads(n) && *xs != n);
        self.seen.retain(|(o, _)| !o.reads(n));
        self.carried.retain(|(_, to)| !to.atom.reads(n));
        let about = |c: &[Opaque]| c.iter().any(|o| o.reads(n));
        self.said.retain(|_, sides| {
            sides.iter_mut().for_each(|s| s.retain(|o| !o.reads(n)));
            sides.iter().any(|s| !s.is_empty())
        });
        self.variants
            .retain(|_, on| on.values().all(|atoms| !about(atoms)));
    }

    /// States each atom of `atoms`, which hold on one variant: an atom
    /// `xs.length == 0` also leaves `xs` empty.
    pub(super) fn holds(&mut self, atoms: &[Opaque]) {
        for o in atoms {
            if let Some(xs) = emptied(o) {
                self.empty.insert(xs);
                self.single.insert(xs);
            }
            self.state(o.clone());
        }
    }

    /// Whether the opaque atom `o` holds: it is stated, or the state is dead.
    pub(super) fn shows(&self, o: &Opaque) -> bool {
        self.dead || self.void || self.opaque.contains(o)
    }

    /// States the opaque atom `o`.
    pub(super) fn state(&mut self, o: Opaque) {
        self.broken.retain(|(b, _, _)| *b != o);
        if !self.opaque.contains(&o) {
            self.opaque.push(o);
        }
    }

    /// `from` with each name replaced by the one it is another name of.
    pub(super) fn source_of(&self, from: &Keyed) -> Option<Keyed> {
        from.map(&|k| {
            let n = Name(k as u32);
            let n = self.alias.get(&n).copied().unwrap_or(n);
            Some(Operand::of(Val::Name(n)))
        })
        .filter(|k| k != from)
    }

    /// Adds to `out` what follows from `forall j, from(j) ==> to(j)`: `to` at
    /// each key where the state holds `from`, but for a key or an array one
    /// of `taken` names, and at each key a parameter had at the entry.
    pub(super) fn follow(&self, from: &Keyed, to: &Keyed, taken: &[Name], out: &mut State) {
        let moved = |j: &Element| taken.iter().any(|n| j.reads(*n));
        for j in self.opaque.iter().filter_map(|o| from.key_of(o)) {
            if !moved(j) {
                add(&mut out.opaque, [to.at(j)]);
            }
        }
        // The array stands where the element goes, so `to` has it at its own
        // key.
        for (o, _) in self.each.iter().filter(|(_, key)| *key == from.key) {
            if let Some(xs) = from.key_of(o).filter(|xs| !moved(xs)) {
                add(&mut out.each, [(to.at(xs), to.key)]);
            }
        }
        let names = from.names().unwrap_or_default();
        if !names.is_empty() && names.iter().all(|n| self.entry.contains(n)) {
            add(&mut out.carried, [(from.clone(), to.clone())]);
        }
        for (first, _) in self.carried.iter().filter(|(_, k)| k == from) {
            add(&mut out.carried, [(first.clone(), to.clone())]);
        }
    }

    /// After the walk `w`, which read every element of its array: what each
    /// turn showed of its element holds of every element, so at each key of
    /// an atom that has its keys there.
    pub(super) fn walked(&mut self, w: &Walk) {
        let (of, seen): (Vec<_>, Vec<_>) =
            (std::mem::take(&mut self.seen).into_iter()).partition(|(o, key)| w.of(o, *key));
        self.seen = seen;
        let mut out = State::default();
        for (from, _) in self.covers.iter().filter(|(_, xs)| *xs == w.xs) {
            for (o, key) in &of {
                self.follow(from, &Keyed::of(o, *key), &[], &mut out);
            }
        }
        add(&mut self.each, of);
        self.learn(out);
    }

    /// Adds the opaque atoms and what holds at each key of `o`.
    pub(super) fn learn(&mut self, o: State) {
        o.opaque.into_iter().for_each(|o| self.state(o));
        add(&mut self.each, o.each);
        add(&mut self.seen, o.seen);
        add(&mut self.covers, o.covers);
        add(&mut self.carried, o.carried);
    }

    /// Takes the opaque atoms of `o`, a state of a row that runs, for its own
    /// of a row that never does.
    pub(super) fn atoms_of(&mut self, o: &State) {
        self.opaque = o.opaque.clone();
        self.same = o.same.clone();
        self.each = o.each.clone();
        self.alias = o.alias.clone();
        self.entry = o.entry.clone();
        self.covers = o.covers.clone();
        self.seen = o.seen.clone();
        self.carried = o.carried.clone();
        self.broken = o.broken.clone();
        self.said = o.said.clone();
        self.variants = o.variants.clone();
        self.void = false;
    }

    /// Forgets everything about `n`, which the row on `line` gives another
    /// value or a part of one, recording the facts and the opaque atoms it
    /// drops.
    pub(super) fn lose(&mut self, n: Name, write: Write, line: usize) {
        let held = self.held.get(&n).is_some_and(|h| !h.is_empty()) || self.single.contains(&n);
        let lost = match held {
            true => Some((write, line)),
            false => self.lost.get(&n).copied(),
        };
        self.changed(n, write, line);
        let broken = std::mem::take(&mut self.broken);
        self.kill(n);
        self.broken = broken;
        self.lost.extend(lost.map(|l| (n, l)));
    }

    /// Drops each opaque atom that reads `n`, which the row on `line` writes.
    pub(super) fn changed(&mut self, n: Name, write: Write, line: usize) {
        let gone: Vec<Opaque> = self.opaque.iter().filter(|o| o.reads(n)).cloned().collect();
        self.forget(n);
        self.broken
            .extend(gone.into_iter().map(|o| (o, write, line)));
    }

    /// `to`, a fresh name, takes what the state knows of `from`.
    pub(super) fn copy(&mut self, from: Name, to: Name) {
        if let Some(h) = self.held.get(&from).cloned() {
            self.held.insert(to, h);
        }
        if self.empty.contains(&from) {
            self.empty.insert(to);
        }
        if self.single.contains(&from) {
            self.single.insert(to);
        }
        if self.full.contains(&from) {
            self.full.insert(to);
        }
        if let Some(l) = self.lost.get(&from).copied() {
            self.lost.insert(to, l);
        }
        if let Some(c) = self.conds.get(&from).cloned() {
            self.conds.insert(to, c);
        }
        for b in [true, false] {
            if let Some(t) = self.tells.get(&(from, b)).cloned() {
                self.tells.insert((to, b), t);
            }
        }
        if let Some(b) = self.bools.get(&from).copied() {
            self.bools.insert(to, b);
        }
        if let Some(c) = self.nots.get(&from).copied() {
            self.nots.insert(to, c);
        }
        let swap = |t: Term| match t {
            Term::Val(m) if m == from => Term::Val(to),
            Term::Last(m) if m == from => Term::Last(to),
            t => t,
        };
        let more: Vec<Atom> = (self.atoms.iter())
            .filter(|a| a.lo.names(from) || a.hi.names(from))
            .map(|a| Atom {
                lo: swap(a.lo),
                hi: swap(a.hi),
                ..*a
            })
            .collect();
        self.atoms.extend(more);
        let by = |k: usize| {
            Some(Val::Name(if k == from.index() {
                to
            } else {
                Name(k as u32)
            }))
        };
        let more: Vec<Opaque> = (self.opaque.iter())
            .filter(|o| o.reads(from))
            .filter_map(|o| o.with(&by))
            .collect();
        more.into_iter().for_each(|o| self.state(o));
        let more: Vec<(Opaque, usize)> = (self.each.iter())
            .filter(|(o, _)| o.reads(from))
            .filter_map(|(o, key)| Some((o.with(&by)?, *key)))
            .collect();
        self.each.extend(more);
        let more: Vec<(Keyed, Name)> = (self.covers.iter())
            .filter(|(_, xs)| *xs == from)
            .map(|(k, _)| (k.clone(), to))
            .collect();
        self.covers.extend(more);
        let by = |k: usize| by(k).map(Operand::of);
        let more: Vec<(Keyed, Keyed)> = (self.carried.iter())
            .filter(|(_, k)| k.atom.reads(from))
            .filter_map(|(f, k)| Some((f.clone(), k.map(&by)?)))
            .collect();
        self.carried.extend(more);
        if let Some(c) = self.said.get(&from).cloned() {
            self.said.insert(to, c);
        }
    }

    /// Every atom about `from` made about `to`.
    pub(super) fn rename(&mut self, from: Term, to: Term) {
        let swap = |t: Term| if t == from { to } else { t };
        self.atoms = (self.atoms.iter())
            .map(|a| Atom {
                lo: swap(a.lo),
                hi: swap(a.hi),
                ..*a
            })
            .collect();
    }

    /// Whether the atom holds: it is stated, chains from stated atoms, or is
    /// about the last element of an array the state knows empty.
    pub(super) fn proves(&self, a: Atom) -> bool {
        let vacuous = |t: Term| matches!(t, Term::Last(m) if self.empty.contains(&m));
        if self.dead || vacuous(a.lo) || vacuous(a.hi) || (a.lo == a.hi && !a.strict) {
            return true;
        }
        // A chain from `lo` to `hi`, strict where one step is.
        let mut seen: BTreeSet<(Term, bool)> = BTreeSet::new();
        let mut todo = vec![(a.lo, false)];
        while let Some((t, strict)) = todo.pop() {
            if t == a.hi && (strict || !a.strict) {
                return true;
            }
            // A guard that may fail makes its atoms vacuous: no chain
            // passes through the last of an array that may be empty, or
            // through what a pop may not have taken.
            let through = match t {
                Term::Val(_) => true,
                Term::Last(m) => self.full.contains(&m),
                Term::Taken(_) => false,
            };
            if (t != a.lo && !through) || !seen.insert((t, strict)) {
                continue;
            }
            for x in self
                .atoms
                .iter()
                .filter(|x| x.order == a.order && x.lo == t)
            {
                todo.push((x.hi, strict || x.strict));
            }
        }
        false
    }
}
