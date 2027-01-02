//! What a function still reads of its parameters once it may have waited.
//!
//! Other tasks run while a call waits, so a borrow of `let mut` module state ends at
//! the call. A callee that reads the argument only before its first wait has read it
//! before another task runs, so the state may be lent to it. [`held`] reads that off a
//! frame, and `effects::judge` joins it over the calls a frame hands its parameters to.

use std::collections::BTreeSet;
use vyrn_frontend::ast::{Capability, Type};
use vyrn_frontend::core::{
    rows, Arg, Body, Callee, Ctor, Name, Op, Place, Rhs, St, Target, Use, Val,
};
use vyrn_frontend::declared::Owned;
use vyrn_frontend::effects::{Handed, Held, Kept, Lent, Slot};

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

/// What becomes of each function the frame `b` is lent, and what its calls lend. `calls`
/// lists each call that gives its callee functions, as a place in `Walked::calls`.
///
/// A lambda given to a parameter lends what it captures, and the callee's copy of the
/// function copies that too. No rule of the callee's own sees it, because its parameter's
/// type names no capture.
pub(crate) fn kept(b: &Body, calls: &[(usize, &[Target])], own: &Owned) -> (Vec<Kept>, Vec<Lent>) {
    let function = |n: &Name| matches!(b.names[n.index()].ty, Type::Fn(..));
    let mut lent = Vec::new();
    if own.releases_any() {
        for (call, targets) in calls {
            for (at, t) in targets.iter().enumerate() {
                let Target::Lambda(_, held, ..) = t else {
                    continue;
                };
                let owned = held.iter().find_map(|(_, ty)| own.uncopied(ty));
                lent.extend(owned.map(|ty| Lent {
                    call: *call,
                    function: at,
                    ty,
                }));
            }
        }
    }
    let mut out = Vec::new();
    let params = b.params.iter().filter(|p| function(p));
    for (at, p) in params.enumerate() {
        if b.names[p.index()].borrow_kind.is_none() {
            continue;
        }
        let source = &b.names[p.index()].source;
        // A second name for the parameter holds the same function.
        let mut same = vec![*p];
        let mut copied = false;
        for (s, _) in rows(&b.stmts) {
            let St::Let(n, rhs) = s else { continue };
            if let Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)) = rhs {
                if same.contains(m) {
                    same.push(*n);
                }
            }
            let held = |v: &Val| matches!(v, Val::Name(n) if same.contains(n));
            copied |= match rhs {
                Rhs::Call {
                    callee,
                    args,
                    kind: Callee::Builtin | Callee::Reserved,
                    ..
                } if callee == crate::core::COPY => {
                    matches!(args.first(), Some((Arg::Val(v), _)) if held(v))
                }
                Rhs::Prim(Op::Closure(_), vs, _) | Rhs::Make(Ctor::Closure(_), vs) => {
                    b.names[n.index()].closure_reads.is_some() && vs.iter().any(held)
                }
                _ => false,
            };
        }
        let mut into = Vec::new();
        for (call, targets) in calls {
            for (to, t) in targets.iter().enumerate() {
                let (given, wrapped) = match t {
                    Target::Param(n, _) => (same.contains(n), false),
                    Target::Lambda(_, held, ..) => (held.iter().any(|(n, _)| n == source), true),
                    Target::Fn(_) | Target::Value(_) => (false, false),
                };
                if given {
                    into.push(Handed {
                        call: *call,
                        function: to,
                        wrapped,
                    });
                }
            }
        }
        if copied || !into.is_empty() {
            out.push(Kept {
                function: at,
                own: copied,
                into,
            });
        }
    }
    (out, lent)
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
