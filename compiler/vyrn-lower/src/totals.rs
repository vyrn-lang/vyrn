//! What the turns of a `parallel` loop may share: an integer that a turn only adds to, or joins
//! by `&`, `|` or `^`. Integers wrap, so such updates give one value in any order, and no turn
//! sees what another added.

use std::collections::BTreeSet;
use vyrn_frontend::hash::QuickMap;

use crate::lanes::{asks_where, bound, each_place, meet, path, written, Path, Reads};
use vyrn_frontend::ast::{Arg, BinOp, Head, Intrinsic, Type};
use vyrn_frontend::core::{rows, Lit, Name, NameInfo, Op, Place, Rhs, St, Use, Val};
use vyrn_frontend::norm::Norm;
use vyrn_frontend::prelude::LENGTH;

/// An integer from outside a loop, or each element of an array of them, that the turns only
/// update, by `op` with a value from elsewhere.
#[derive(Clone)]
pub struct Total {
    pub at: Path,
    /// `Add`, also for `-`, `BitAnd`, `BitOr` or `BitXor`.
    pub op: BinOp,
    /// Whether the integers are the elements of the array at the path.
    pub elements: bool,
    /// The number every update joins, if it is one.
    with: Option<i64>,
}

impl Total {
    /// Whether each update gives an integer one value, as `x | 1` does. Threads may then
    /// update it at once: each reads the value from before or that one, and stores that one.
    pub fn steady(&self) -> bool {
        self.with.is_some() && matches!(self.op, BinOp::BitAnd | BinOp::BitOr)
    }
}

/// The rows that update a total once.
struct Update {
    /// The total's number.
    of: usize,
    /// The name the store stores, and the one that holds the old value, if a row reads it.
    stored: Name,
    old: Option<Name>,
}

/// The totals of the loop over `body`.
pub fn totals(names: &[NameInfo], reads: &Reads, body: &[St]) -> Vec<Total> {
    find(names, reads, body).0
}

fn find(names: &[NameInfo], reads: &Reads, body: &[St]) -> (Vec<Total>, Vec<Update>) {
    let turn = Turn::of(reads, body);
    let (mut found, mut updates) = (Vec::new(), Vec::new());
    for (s, _) in rows(body) {
        turn.update(s, &mut found, &mut updates);
    }
    if found.is_empty() {
        return (found, updates);
    }
    let other = turn.touched(names, &found, &updates, body);
    let kept: Vec<usize> = (0..found.len()).filter(|i| !other[*i]).collect();
    updates.retain_mut(|u| {
        let at = kept.iter().position(|k| *k == u.of);
        u.of = at.unwrap_or(0);
        at.is_some()
    });
    (
        kept.into_iter().map(|i| found[i].clone()).collect(),
        updates,
    )
}

/// The names of a loop's body.
struct Turn<'a> {
    reads: &'a Reads,
    inner: BTreeSet<Name>,
    /// How many rows use each name, what binds it, and those a row changes.
    uses: QuickMap<Name, usize>,
    lets: QuickMap<Name, &'a Rhs>,
    stored: BTreeSet<Name>,
}

impl<'a> Turn<'a> {
    fn of(reads: &'a Reads, body: &'a [St]) -> Turn<'a> {
        let mut t = Turn {
            reads,
            inner: bound(body),
            uses: QuickMap::default(),
            lets: QuickMap::default(),
            stored: BTreeSet::new(),
        };
        for (s, _) in rows(body) {
            s.operands(&mut |v, u| {
                if let (Val::Name(n), true) = (v, u != Use::Bind) {
                    *t.uses.entry(*n).or_default() += 1;
                }
            });
            if let St::Let(n, rhs) = s {
                t.lets.insert(*n, rhs);
            }
            written(s, &mut |p| {
                let (at, _) = path(reads, p).unzip();
                t.stored.extend(at.map(|at| at.0).or(p.root()));
            });
        }
        t
    }

    fn once(&self, n: Name) -> bool {
        self.uses.get(&n) == Some(&1)
    }

    /// Whether `a` and `b` hold one value: an index is computed where it is used, so
    /// `xs[i % 2] = xs[i % 2] + 1` computes it twice.
    fn same(&self, a: &Val, b: &Val) -> bool {
        let made = |v: &Val| match v {
            Val::Name(n) => self.lets.get(n).copied(),
            _ => None,
        };
        let kept = |v: &Val| !matches!(v, Val::Name(n) if self.stored.contains(n));
        if a == b && kept(a) {
            return true;
        }
        // An inlined call gives its parameter a name of its own.
        for (x, y) in [(a, b), (b, a)] {
            if let Some(Rhs::Val(v)) = made(x).filter(|_| kept(x)) {
                return self.same(v, y);
            }
        }
        match (made(a), made(b)) {
            (Some(Rhs::Prim(o, xs, t)), Some(Rhs::Prim(p, ys, u))) => {
                (o, t, xs.len()) == (p, u, ys.len())
                    && xs.iter().zip(ys).all(|(x, y)| self.same(x, y))
            }
            (Some(Rhs::Read(p)), Some(Rhs::Read(q))) => {
                let mut fixed = p == q && path(self.reads, p).is_some();
                let mut p = p;
                while let Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) = p {
                    if let Place::Elem(_, i) | Place::Key(_, i) = p {
                        fixed &= kept(i);
                    }
                    p = b;
                }
                let at = path(self.reads, p);
                fixed && at.is_some_and(|(at, _)| !self.stored.contains(&at.0))
            }
            _ => false,
        }
    }

    /// The path of the integer `p` from outside the loop, and the index of the element it is of
    /// the array there.
    fn place<'p>(&'p self, p: &'p Place) -> Option<(Path, Option<&'p Val>)> {
        let (base, at) = match p {
            Place::Elem(b, i) => (&**b, Some(i)),
            Place::Key(..) => return None,
            p => (p, None),
        };
        match path(self.reads, base)? {
            (to, None) if !self.inner.contains(&to.0) => Some((to, at)),
            _ => None,
        }
    }

    /// Notes the update that the store `s` ends, if it is one.
    fn update(&self, s: &St, found: &mut Vec<Total>, updates: &mut Vec<Update>) {
        let St::Store { place, value, .. } = s else {
            return;
        };
        let Val::Name(v) = value else { return };
        let Some((at, index)) = self.place(place).filter(|_| self.once(*v)) else {
            return;
        };
        let Some(Rhs::Prim(Op::Bin(op), vs, Some(Type::Int | Type::IntN { .. }))) =
            self.lets.get(v)
        else {
            return;
        };
        let (op, either) = match op {
            BinOp::Sub => (BinOp::Add, 1),
            BinOp::Add | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => (*op, 2),
            _ => return,
        };
        let old = vs.iter().take(either).find_map(|v| {
            let Val::Name(n) = v else { return None };
            if Place::Name(*n) == *place {
                return Some(None);
            }
            let read = match self.lets.get(n)? {
                Rhs::Read(p) if self.once(*n) => p,
                _ => return None,
            };
            let (there, i) = self.place(read)?;
            let one = match (i, index) {
                (Some(i), Some(j)) => self.same(i, j),
                (i, j) => i.is_none() && j.is_none(),
            };
            (there == at && one).then_some(Some(*n))
        });
        let Some(old) = old else { return };
        let elements = index.is_some();
        let with = vs.iter().find_map(|v| match v {
            Val::Lit(Lit::Int(n)) => Some(*n),
            _ => None,
        });
        let of = found.iter().position(|t| t.at == at).unwrap_or_else(|| {
            found.push(Total {
                at,
                op,
                elements,
                with,
            });
            found.len() - 1
        });
        if found[of].with != with {
            found[of].with = None;
        }
        if (found[of].op, found[of].elements) == (op, elements) {
            let stored = *v;
            updates.push(Update { of, stored, old });
        }
    }

    /// Of each of `found`, whether a row of `body` that is none of `updates` reads or writes it.
    fn touched(
        &self,
        names: &[NameInfo],
        found: &[Total],
        updates: &[Update],
        body: &[St],
    ) -> Vec<bool> {
        let borrows = |n: Name| names[n.index()].borrow || names[n.index()].heap;
        let mut other = vec![false; found.len()];
        let mut touch = |at: &Path, but: Option<usize>| {
            for (i, t) in found.iter().enumerate() {
                other[i] |= meet(&t.at, at) && but != Some(i);
            }
        };
        for (s, _) in rows(body) {
            // A row that asks where an array is reads none of its elements.
            if asks_where(self.reads, s).is_some() {
                continue;
            }
            let of = |n: Name| updates.iter().find(|u| u.stored == n || u.old == Some(n));
            // The total a row of its update reads or writes, and the operand of `total + x`
            // that is the total itself.
            let (own, mut itself) = match s {
                St::Store {
                    value: Val::Name(v),
                    ..
                } => (of(*v).map(|u| u.of), None),
                St::Let(n, Rhs::Read(_)) => (of(*n).map(|u| u.of), None),
                St::Let(n, _) => (None, of(*n).filter(|u| u.old.is_none()).map(|u| u.of)),
                _ => (None, None),
            };
            each_place(s, &mut |p| {
                if matches!(s, St::Let(n, Rhs::Read(_)) if borrows(*n)) {
                    return;
                }
                if let Place::Field(b, name) = p {
                    // No update changes a length.
                    let whole = path(self.reads, b).is_some_and(|(at, i)| {
                        i.is_none() && found.iter().any(|t| t.elements && t.at == at)
                    });
                    if name == LENGTH && whole {
                        return;
                    }
                }
                if let Some((at, _)) = path(self.reads, p) {
                    touch(&at, own);
                }
            });
            s.operands(&mut |v, u| {
                let Val::Name(n) = v else { return };
                if matches!(u, Use::Bind | Use::Root)
                    || (self.reads.contains_key(n) && !borrows(*n))
                {
                    return;
                }
                let Some((at, _)) = path(self.reads, &Place::Name(*n)) else {
                    return;
                };
                let own = itself.filter(|i| found[*i].at == at);
                if own.is_some() {
                    itself = None;
                }
                touch(&at, own);
            });
        }
        other
    }
}

/// A total that is no element, and the array of one element that holds it during the loop.
pub struct Cell {
    pub place: Place,
    pub array: Name,
    pub ty: Type,
}

/// Puts each total of the loop over `body` that is no element into an array of one element, so
/// that a thread and a device share every total by one rule. It leaves the totals of the names
/// before the one numbered `since`. `make` makes a name from a spelling
/// and a type.
pub fn cells(
    names: &mut Vec<NameInfo>,
    reads: &Reads,
    params: &[Name],
    body: &mut Vec<St>,
    since: usize,
    make: &mut dyn FnMut(&mut Vec<NameInfo>, String, Type) -> Name,
) -> Vec<Cell> {
    let (found, updates) = find(names, reads, body);
    if found.iter().all(|t| t.elements) {
        return Vec::new();
    }
    // A borrow whose place is unknown here may lead to a field.
    let inner = bound(body);
    let mut far = false;
    for (s, _) in rows(body) {
        s.operands(&mut |v, _| {
            if let Val::Name(n) = v {
                let known = inner.contains(n) || reads.contains_key(n) || params.contains(n);
                far |= names[n.index()].borrow && !known;
            }
        });
    }
    let held: Vec<Option<Cell>> = (found.iter().enumerate())
        .map(|(i, t)| {
            if t.elements || t.at.0.index() < since || (far && !t.at.1.is_empty()) {
                return None;
            }
            let stored = updates.iter().find(|u| u.of == i)?.stored;
            let ty = names[stored.index()].ty.clone();
            let place = (t.at.1.iter()).fold(Place::Name(t.at.0), |p, f| {
                Place::Field(Box::new(p), f.clone())
            });
            let mut said = names[t.at.0.index()].source.clone();
            for f in &t.at.1 {
                said = format!("{said}.{f}");
            }
            let args = vec![Arg::Type(ty.clone()), Arg::Const(Norm::lit(1))];
            let one = Type::App(Head::Intrinsic(Intrinsic::ArrayN), args.into());
            let array = make(names, said, one);
            Some(Cell { place, array, ty })
        })
        .collect();
    let of = |n: Name| {
        let u = updates.iter().find(|u| u.stored == n || u.old == Some(n))?;
        Some((u, held[u.of].as_ref()?))
    };
    move_into(body, &of, &mut |ty| make(names, "@total".into(), ty));
    held.into_iter().flatten().collect()
}

/// The element that holds the total of `c`.
pub fn element(c: &Cell) -> Place {
    Place::Elem(Box::new(Place::Name(c.array)), Val::Lit(Lit::Int(0)))
}

/// Rewrites the updates in `ss` that `of` names the [`Cell`] of.
fn move_into<'a>(
    ss: &mut Vec<St>,
    of: &dyn Fn(Name) -> Option<(&'a Update, &'a Cell)>,
    make: &mut dyn FnMut(Type) -> Name,
) {
    let mut i = 0;
    while i < ss.len() {
        let mut before = None;
        match &mut ss[i] {
            St::Store {
                place,
                value: Val::Name(v),
                ..
            } => {
                if let Some((_, c)) = of(*v) {
                    *place = element(c);
                }
            }
            St::Let(n, Rhs::Read(p)) => {
                if let Some((_, c)) = of(*n) {
                    *p = element(c);
                }
            }
            St::Let(n, Rhs::Prim(_, vs, _)) => {
                if let Some((u, c)) = of(*n).filter(|(u, _)| u.old.is_none()) {
                    debug_assert!(u.stored == *n);
                    let old = make(c.ty.clone());
                    let own =
                        |v: &&mut Val| matches!(v, Val::Name(n) if Place::Name(*n) == c.place);
                    if let Some(v) = vs.iter_mut().find(own) {
                        *v = Val::Name(old);
                    }
                    before = Some(St::Let(old, Rhs::Read(element(c))));
                }
            }
            _ => {}
        }
        if let Some(read) = before {
            ss.insert(i, read);
            i += 1;
        }
        for l in ss[i].lists_mut() {
            move_into(l, of, make);
        }
        i += 1;
    }
}
