//! What a function still reads of its parameters once it may have waited.
//!
//! Other tasks run while a call waits, so a borrow of `let mut` module state ends at
//! the call. A callee that reads the argument only before its first wait has read it
//! before another task runs, so the state may be lent to it. [`held`] reads that off a
//! frame, and `effects::judge` joins it over the calls a frame hands its parameters to.

use std::collections::BTreeSet;
use vyrn_frontend::ast::{Capability, Type};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Name, Place, Rhs, St, Target, Use, Val};
use vyrn_frontend::effects::{Held, Slot};

/// What the frame `b` does with each parameter, in order. Empty for a frame that marks
/// no `await`: it ends before another task runs. `call_at` is the place in
/// `Walked::calls` of each marked call, in the order of its rows.
pub(crate) fn held(b: &Body, call_at: &[usize]) -> Vec<Held> {
    if call_at.is_empty() {
        return Vec::new();
    }
    let mut w = Scan {
        b,
        from: vec![BTreeSet::new(); b.names.len()],
        out: (b.params.iter())
            .map(|p| Held {
                function: matches!(b.names[p.index()].ty, Type::Fn(..)),
                late: false,
                into: Vec::new(),
            })
            .collect(),
        call_at: call_at.iter(),
        grew: true,
    };
    for (i, p) in b.params.iter().enumerate() {
        w.from[p.index()].insert(i);
    }
    // A turn of a loop may read what the turn before it bound. Each round but the last
    // gives a name one more parameter, and both are finite.
    while std::mem::take(&mut w.grew) {
        w.call_at = call_at.iter();
        w.out.iter_mut().for_each(|h| h.into.clear());
        w.list(&b.stmts, false);
    }
    w.out
}

/// The argument `i` of a call row as its callee takes it. A row lists the arguments of
/// no function parameter a target binds, and after them what each target captures
/// ([`crate::core::in_order`]).
pub(crate) fn slot(targets: &[Target], args: usize, i: usize) -> Slot {
    if targets.is_empty() {
        return Slot::At(i);
    }
    let own = args - targets.iter().map(crate::core::forwards).sum::<usize>();
    let Some(mut rest) = i.checked_sub(own) else {
        return Slot::Value(i);
    };
    for (t, target) in targets.iter().enumerate() {
        match rest.checked_sub(crate::core::forwards(target)) {
            Some(r) => rest = r,
            None => return Slot::Function(t),
        }
    }
    Slot::Function(targets.len())
}

/// The index of the parameter of `params` that takes `slot`.
pub(crate) fn taken(mut functions: impl Iterator<Item = bool>, slot: Slot) -> Option<usize> {
    match slot {
        Slot::At(i) => functions.nth(i).map(|_| i),
        Slot::Value(i) => (functions.enumerate().filter(|(_, f)| !f).nth(i)).map(|(k, _)| k),
        Slot::Function(i) => (functions.enumerate().filter(|(_, f)| *f).nth(i)).map(|(k, _)| k),
    }
}

struct Scan<'a> {
    b: &'a Body,
    /// Per name, the parameters whose storage its value may reach.
    from: Vec<BTreeSet<usize>>,
    out: Vec<Held>,
    call_at: std::slice::Iter<'a, usize>,
    grew: bool,
}

impl Scan<'_> {
    /// Reads `ss`, entered after a wait where `waited` holds. Answers whether a row
    /// after them may come after a wait.
    fn list(&mut self, ss: &[St], mut waited: bool) -> bool {
        for s in ss {
            waited = self.row(s, waited);
        }
        match ss.last() {
            Some(St::Return { .. } | St::Trap | St::Break { .. } | St::Continue { .. }) => false,
            _ => waited,
        }
    }

    fn row(&mut self, s: &St, waited: bool) -> bool {
        let mut read = BTreeSet::new();
        s.operands(&mut |v, u| {
            if let (Val::Name(n), false) = (v, matches!(u, Use::Bind | Use::Release)) {
                read.extend(&self.from[n.index()]);
            }
        });
        if waited {
            self.late(&read);
        }
        match s {
            St::Let(n, rhs) => {
                let waits = self.call(rhs, waited);
                // The result of a call is its caller's own, or a borrow.
                let info = &self.b.names[n.index()];
                let reaches = info.borrow || info.heap && !matches!(rhs, Rhs::Call { .. });
                if reaches || matches!(info.ty, Type::Fn(..)) {
                    self.reach(*n, &read);
                }
                waited || waits
            }
            St::Do { rhs, .. } => self.call(rhs, waited) || waited,
            St::Store { place, .. } => {
                if let Some(n) = place.root() {
                    self.reach(n, &read);
                }
                waited
            }
            St::If { then, els, .. } => {
                let (a, b) = (self.list(then, waited), self.list(els, waited));
                a || b
            }
            St::Switch { arms, .. } => {
                let mut after = false;
                for a in arms {
                    for n in &a.binds {
                        self.reach(*n, &read);
                    }
                    after |= self.list(&a.body, waited);
                }
                after || waited && arms.is_empty()
            }
            St::Block { body, .. } => self.list(body, waited),
            St::Loop { body, .. } => {
                let waits = waited || rows(body).any(|(s, _)| s.awaits().is_some());
                self.list(body, waits);
                waits
            }
            _ => waited,
        }
    }

    /// Reads the call `r` makes, if it is one. Answers whether it may wait.
    fn call(&mut self, r: &Rhs, waited: bool) -> bool {
        let Rhs::Call {
            awaits: Some(_),
            args,
            kind,
            targets,
            ..
        } = r
        else {
            return false;
        };
        let Some(&at) = self.call_at.next() else {
            return true;
        };
        // The function a value holds runs across its own wait.
        if let Callee::Value(n) = kind {
            let all = self.from[n.index()].clone();
            self.late(&all);
        }
        if waited {
            return true;
        }
        for (i, (a, cap)) in args.iter().enumerate() {
            let n = match a {
                Arg::Val(Val::Name(n)) => Some(*n),
                Arg::Val(Val::Lit(_)) => None,
                Arg::Place(p) => Place::root(p),
            };
            // A value the callee owns is no longer the caller's storage.
            if let (Some(n), true) = (n, *cap != Capability::Consume) {
                self.hand(n, (at, slot(targets, args.len(), i)));
            }
        }
        for (t, target) in targets.iter().enumerate() {
            if let Target::Param(n, _) = target {
                self.hand(*n, (at, Slot::Function(t)));
            }
        }
        true
    }

    fn hand(&mut self, n: Name, to: (usize, Slot)) {
        for p in &self.from[n.index()] {
            self.out[*p].into.push(to);
        }
    }

    fn late(&mut self, ps: &BTreeSet<usize>) {
        for p in ps {
            self.out[*p].late = true;
        }
    }

    fn reach(&mut self, n: Name, ps: &BTreeSet<usize>) {
        let to = &mut self.from[n.index()];
        let had = to.len();
        to.extend(ps);
        self.grew |= to.len() != had;
    }
}
