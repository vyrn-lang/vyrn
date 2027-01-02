//! The kernel's state at one point of its walk.
//!
//! A [`State`] is a few [`Table`]s, and a table is a tree whose nodes its
//! copies share. An `if` or a `match` walks each arm in a copy of its entry, so
//! an arm costs what it changes, not the names in scope, and a read costs the
//! same however many branches are open around it. Two states can differ only in
//! the nodes they do not share ([`State::differs`]).

use std::rc::Rc;

use vyrn_frontend::core::Name;
use vyrn_frontend::core::Spelled;
use vyrn_frontend::diagnostics::Fix;

use super::{Alias, By, Own, Sources, Taker};

/// What consumed a name, for a refusal's wording only: the line, the taker,
/// where the reader spelled the name there, and the edit that copies it
/// there, none after a prefix `consume`.
pub(super) type Taken = (usize, By, Taker, Option<Spelled>, Option<Fix>);

/// The write that ended an alias, for the refusal of a later read: the line, the
/// place written, the place the alias read and whether another task writes it
/// while the line waits.
pub(super) type Dead = (usize, String, String, bool);

/// Where a hole was taken: `(name, path, line, the edits that copy the path
/// in the take's place)`.
pub(super) type HoleTaken = (Name, String, usize, Vec<Fix>);

/// How many entries a node of a [`Table`] holds, as a power of two.
const BITS: u32 = 4;
const WIDTH: usize = 1 << BITS;

/// A node: the entries of `WIDTH` names, or the nodes below it.
#[derive(Clone, Debug)]
enum Node<V> {
    Leaf([Option<V>; WIDTH]),
    Inner([Option<Rc<Node<V>>>; WIDTH]),
}

impl<V> Node<V> {
    fn new(height: u32) -> Rc<Node<V>> {
        Rc::new(match height {
            0 => Node::Leaf(std::array::from_fn(|_| None)),
            _ => Node::Inner(std::array::from_fn(|_| None)),
        })
    }

    /// The first entry at `from` or after it, both counted from this node's
    /// first name.
    fn next(&self, height: u32, from: u32) -> Option<(u32, &V)> {
        let first = from >> (height * BITS);
        (first..WIDTH as u32).find_map(|i| match self {
            Node::Leaf(vs) => Some((i, vs[i as usize].as_ref()?)),
            Node::Inner(below) => {
                let base = i << (height * BITS);
                let node = below[i as usize].as_ref()?;
                let (n, v) = node.next(height - 1, from.saturating_sub(base))?;
                Some((base + n, v))
            }
        })
    }
}

/// An entry per name: a tree of [`Node`]s indexed by the name's digits. A copy
/// shares every node, and a write copies the nodes on its path that another
/// table shares.
#[derive(Clone, Debug)]
struct Table<V> {
    root: Option<Rc<Node<V>>>,
    /// How many levels of [`Node::Inner`] stand over the leaves.
    height: u32,
}

impl<V> Default for Table<V> {
    fn default() -> Self {
        let (root, height) = (None, 0);
        Table { root, height }
    }
}

impl<V: Clone> Table<V> {
    /// Whether the tree is high enough to hold `n`.
    fn spans(&self, n: Name) -> bool {
        u64::from(n.0) >> ((self.height + 1) * BITS) == 0
    }

    fn get(&self, n: Name) -> Option<&V> {
        let mut node = self.root.as_ref().filter(|_| self.spans(n))?;
        let mut shift = self.height * BITS;
        loop {
            let i = (n.0 >> shift) as usize % WIDTH;
            match &**node {
                Node::Leaf(vs) => return vs[i].as_ref(),
                Node::Inner(below) => node = below[i].as_ref()?,
            }
            shift -= BITS;
        }
    }

    /// Sets `n`'s entry; `None` removes it.
    fn put(&mut self, n: Name, v: Option<V>) {
        if v.is_none() && self.get(n).is_none() {
            return;
        }
        while !self.spans(n) {
            self.height += 1;
            if let Some(low) = self.root.take() {
                let mut up = [const { None }; WIDTH];
                up[0] = Some(low);
                self.root = Some(Rc::new(Node::Inner(up)));
            }
        }
        let mut height = self.height;
        let mut at = &mut self.root;
        loop {
            let node = at.get_or_insert_with(|| Node::new(height));
            let i = (n.0 >> (height * BITS)) as usize % WIDTH;
            match Rc::make_mut(node) {
                Node::Leaf(vs) => {
                    vs[i] = v;
                    return;
                }
                Node::Inner(below) => at = &mut below[i],
            }
            height -= 1;
        }
    }

    /// Every entry, ascending by name.
    fn iter(&self) -> impl Iterator<Item = (Name, &V)> {
        let from = move |n: u32| self.root.as_ref()?.next(self.height, n);
        std::iter::successors(from(0), move |(n, _)| {
            let n = n + 1;
            from(n).filter(|_| self.spans(Name(n)))
        })
        .map(|(n, v)| (Name(n), v))
    }

    /// Adds every name either table has an entry for in a node they do not
    /// share: any other name reads alike in both.
    fn unshared(&self, other: &Table<V>, out: &mut Vec<Name>) {
        type Side<'a, V> = (Option<&'a Rc<Node<V>>>, u32);
        fn walk<V>(a: Side<V>, b: Side<V>, base: u32, out: &mut Vec<Name>) {
            let alike = match (a.0, b.0) {
                (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                (None, None) => true,
                _ => false,
            };
            if alike {
                return;
            }
            // The part `i` of a side at `height`: a lower tree is the first part
            // of a tree as high as the other.
            let height = a.1.max(b.1);
            fn part<V>(s: Side<'_, V>, height: u32, i: usize) -> Side<'_, V> {
                if s.1 < height {
                    return (s.0.filter(|_| i == 0), s.1);
                }
                match s.0.map(|n| &**n) {
                    Some(Node::Inner(below)) => (below[i].as_ref(), height - 1),
                    _ => (None, height - 1),
                }
            }
            let has = |s: Side<V>, i: usize| match s.0.map(|n| &**n) {
                Some(Node::Leaf(vs)) => vs[i].is_some(),
                _ => false,
            };
            for i in 0..WIDTH {
                let n = base + ((i as u32) << (height * BITS));
                match height {
                    0 if has(a, i) || has(b, i) => out.push(Name(n)),
                    0 => {}
                    _ => walk(part(a, height, i), part(b, height, i), n, out),
                }
            }
        }
        let (a, b) = (self.root.as_ref(), other.root.as_ref());
        walk((a, self.height), (b, other.height), 0, out);
    }
}

/// The facts at one point of the walk: every owned name's [`Own`], what took
/// it, its holes, the aliases and the dead aliases, plus whether the path has
/// ended.
#[derive(Clone, Debug, Default)]
pub(super) struct State {
    /// Every name not [`Own::Gone`]: gone is absence, static is
    /// [`Own::Static`].
    held: Table<Own>,
    /// What consumed each name.
    taker: Table<Rc<Taken>>,
    /// The sub-places taken out of each held name, sorted.
    holes: Table<Rc<Vec<String>>>,
    /// Where each name's holes were taken, in order. Wording only.
    taken_at: Table<Rc<Vec<HoleTaken>>>,
    /// For an alias whose place was written. A later read is refused.
    dead: Table<Rc<Dead>>,
    /// What each alias reads, set by the `let` that reads the place or the
    /// store that rebinds a borrow's binding.
    alias: Table<Rc<Sources>>,
    /// The path returned, broke, continued or trapped: it reaches no join.
    pub(super) ended: bool,
}

/// The names `tables` lists, ascending, each once.
fn touched(tables: impl FnOnce(&mut Vec<Name>)) -> Vec<Name> {
    let mut out = Vec::new();
    tables(&mut out);
    out.sort_unstable();
    out.dedup();
    out
}

impl State {
    pub(super) fn own(&self, n: Name) -> Own {
        self.held.get(n).copied().unwrap_or(Own::Gone)
    }

    pub(super) fn set_own(&mut self, n: Name, o: Own) {
        if self.own(n) != o {
            self.held.put(n, (o != Own::Gone).then_some(o));
        }
    }

    /// The names not gone, ascending, which is creation order.
    pub(super) fn live(&self) -> impl Iterator<Item = Name> + '_ {
        self.held.iter().map(|(n, _)| n)
    }

    pub(super) fn taker(&self, n: Name) -> Option<&Taken> {
        self.taker.get(n).map(|t| &**t)
    }

    pub(super) fn set_taker(&mut self, n: Name, t: Option<Taken>) {
        if t.is_some() || self.taker(n).is_some() {
            self.taker.put(n, t.map(Rc::new));
        }
    }

    /// The holes taken out of `n`, sorted.
    pub(super) fn holes(&self, n: Name) -> &[String] {
        self.holes.get(n).map_or(&[], |hs| hs.as_slice())
    }

    pub(super) fn add_hole(&mut self, n: Name, path: String) {
        let mut hs = self.holes(n).to_vec();
        hs.push(path);
        hs.sort();
        self.holes.put(n, Some(Rc::new(hs)));
    }

    /// Keeps the holes of `n` that `keep` accepts.
    pub(super) fn keep_holes(&mut self, n: Name, keep: impl Fn(&str) -> bool) {
        if self.holes(n).iter().all(|h| keep(h)) {
            return;
        }
        let hs: Vec<String> = (self.holes(n).iter())
            .filter(|h| keep(h))
            .cloned()
            .collect();
        self.holes.put(n, (!hs.is_empty()).then(|| Rc::new(hs)));
    }

    pub(super) fn hole_taken(&mut self, at: HoleTaken) {
        let n = at.0;
        let mut all = self.taken_at.get(n).map_or_else(Vec::new, |t| t.to_vec());
        all.push(at);
        self.taken_at.put(n, Some(Rc::new(all)));
    }

    /// The last take of the hole `path` in `n`.
    pub(super) fn hole_take(&self, n: Name, path: &str) -> Option<&HoleTaken> {
        (self.taken_at.get(n)?.iter().rev()).find(|(_, p, ..)| p == path)
    }

    pub(super) fn dead(&self, n: Name) -> Option<&Dead> {
        self.dead.get(n).map(|d| &**d)
    }

    pub(super) fn set_dead(&mut self, n: Name, d: Option<Dead>) {
        if d.is_some() || self.dead(n).is_some() {
            self.dead.put(n, d.map(Rc::new));
        }
    }

    /// The place `n` reads; of several, the first edge's, which a refusal names.
    pub(super) fn alias(&self, n: Name) -> Option<&Alias> {
        self.reads(n).map(|r| &r.first)
    }

    /// Every place `n` may read.
    pub(super) fn reads(&self, n: Name) -> Option<&Sources> {
        self.alias.get(n).map(|a| &**a)
    }

    pub(super) fn set_alias(&mut self, n: Name, reads: Option<Sources>) {
        if reads.is_some() || self.alias(n).is_some() {
            self.alias.put(n, reads.map(Rc::new));
        }
    }

    /// Adds to `n` each place it reads in `other` that no place it reads here
    /// covers. A loop only extends a path, so its walk ends. Returns whether one
    /// was added.
    fn add_reads(&mut self, n: Name, other: &State) -> bool {
        let Some(theirs) = other.reads(n) else {
            return false;
        };
        let Some(ours) = self.reads(n) else {
            self.set_alias(n, Some(theirs.clone()));
            return true;
        };
        let held =
            |a: &&Alias| (ours.iter()).any(|b| b.root == a.root && super::covers(b.at(), a.at()));
        let new: Vec<Alias> = theirs.iter().filter(|a| !held(a)).cloned().collect();
        if new.is_empty() {
            return false;
        }
        let mut reads = ours.clone();
        reads.more.extend(new);
        if reads.first.unnamed {
            if let Some(named) = reads.more.iter_mut().find(|a| !a.unnamed) {
                std::mem::swap(&mut reads.first, named);
            }
        }
        self.set_alias(n, Some(reads));
        true
    }

    /// Every alias and a place it reads, ascending by alias.
    pub(super) fn aliases(&self) -> impl Iterator<Item = (Name, &Alias)> {
        (self.alias.iter()).flat_map(|(n, reads)| reads.iter().map(move |a| (n, a)))
    }

    /// Every name whose facts differ between `self` and `other`, ascending:
    /// its [`Own`], whether a taker took it, or its holes. A name both states
    /// have alike agrees at a join and a back edge, and changes nothing at a
    /// join or an edge.
    pub(super) fn differs(&self, other: &State) -> Vec<Name> {
        let mut out = touched(|out| {
            self.held.unshared(&other.held, out);
            self.taker.unshared(&other.taker, out);
            self.holes.unshared(&other.holes, out);
        });
        out.retain(|n| {
            self.own(*n) != other.own(*n)
                || self.taker(*n).is_some() != other.taker(*n).is_some()
                || self.holes(*n) != other.holes(*n)
        });
        out
    }

    /// Adds every place an alias reads in `other` and every dead alias: one
    /// ended or bound on any edge of a join is so after it.
    pub(super) fn merge_aliases(&mut self, other: &State) {
        for n in touched(|out| self.dead.unshared(&other.dead, out)) {
            if let (None, Some(d)) = (self.dead(n), other.dead(n)) {
                let d = d.clone();
                self.set_dead(n, Some(d));
            }
        }
        for n in touched(|out| self.alias.unshared(&other.alias, out)) {
            self.add_reads(n, other);
        }
    }

    /// Widens a loop's entry by the back edge `at`: `Static` to `Held`, an alias
    /// ended there stays ended, and an alias of the entry reads what it reads
    /// there. Returns whether anything changed.
    pub(super) fn widen(&mut self, at: &State) -> bool {
        let mut changed = false;
        for n in touched(|out| self.held.unshared(&at.held, out)) {
            if self.own(n) == Own::Static && at.own(n) == Own::Held {
                self.set_own(n, Own::Held);
                changed = true;
            }
        }
        for n in touched(|out| self.dead.unshared(&at.dead, out)) {
            if let (None, Some(d)) = (self.dead(n), at.dead(n)) {
                let d = d.clone();
                self.set_dead(n, Some(d));
                changed = true;
            }
        }
        for n in touched(|out| self.alias.unshared(&at.alias, out)) {
            changed |= self.alias(n).is_some() && self.add_reads(n, at);
        }
        changed
    }
}
